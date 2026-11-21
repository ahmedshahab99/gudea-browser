//! Crash-safe append-only key-value engine.
//!
//! **Status: Implemented and tested.**
//!
//! # On-disk format
//!
//! A KV log file is a header (`GUDEAKV1`, 8 bytes) followed by a sequence of
//! length-prefixed records. Every record is:
//!
//! ```text
//! [u32 body_len][u32 checksum][body]
//! body := [u8 tag][u32 key_len][key][value]   (tag 0 = PUT, 1 = TOMBSTONE)
//! ```
//!
//! `checksum` is FNV-1a (32-bit) over `body` (see [`crate::checksum`]).
//! Deletes are **tombstone** records (tag 1, empty value) so the log is fully
//! self-describing when replayed.
//!
//! # Crash model (documented, honest)
//!
//! * Each record is issued to the OS as a single `write` on an append-only
//!   handle. A crash mid-record leaves a **torn record**.
//! * Recovery (`open`) replays records from the start and **stops at the
//!   first invalid record** — truncated body, body that runs past EOF, or
//!   checksum mismatch — then truncates the file back to the last good
//!   record. Everything after the first damaged record is discarded; there is
//!   no resynchronization scan (append-only records carry no framing magic).
//!   In practice this discards exactly the torn tail of the log.
//! * The in-memory index is rebuilt on every `open` by replaying the log.
//!
//! # Durability semantics (what is durable when)
//!
//! * `put`/`delete` update the in-memory index immediately and append to the
//!   OS file. They survive a *process* crash (the bytes reached the OS), but
//!   a *machine* crash or power loss may lose anything not yet synced.
//! * [`KvEngine::flush`] (alias [`KvEngine::commit`]) calls `sync_data`; after
//!   it returns `Ok`, every record written before it is durable insofar as
//!   the OS and disk honour `fsync`. `commit` is **not** a multi-operation
//!   transaction: atomicity is per record only. Multi-record transactions
//!   are **Planned**.
//! * [`KvEngine::compact`] writes live records to a fresh `*.compact` file,
//!   syncs it, then swaps it in with `std::fs::rename` (temp + rename
//!   durability). A crash during compaction leaves either the old log or the
//!   new one, never a mix. Directory fsync is best-effort and is skipped on
//!   Windows (documented limitation).
//! * Recovery truncation uses a second write-capable handle because Windows
//!   denies `set_len` on an append-only handle (verified in tests).
//!
//! # Memory profile
//!
//! Values are kept in memory in the index (profile-scale data). This is a
//! deliberate, documented choice, not an oversight.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::checksum::fnv1a32;

/// File magic identifying a GUDEA KV log.
pub const MAGIC: &[u8; 8] = b"GUDEAKV1";

const TAG_PUT: u8 = 0;
const TAG_TOMBSTONE: u8 = 1;

/// The engine surface shared by disk and memory (private-mode) stores.
///
/// [`crate::history`], [`crate::bookmarks`] and [`crate::downloads`] are
/// generic over this trait, so the same store code runs against the durable
/// [`KvEngine`] or the memory-only [`crate::memory::MemoryKv`].
pub trait KvStore {
    /// Fetch a value by key.
    fn get(&self, key: &[u8]) -> Option<Vec<u8>>;
    /// Insert or replace a key.
    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()>;
    /// Remove a key; `Ok(true)` if it existed. Writes a tombstone on disk.
    fn delete(&mut self, key: &[u8]) -> io::Result<bool>;
    /// All keys starting with `prefix`, in ascending byte order.
    fn keys_with_prefix(&self, prefix: &[u8]) -> Vec<Vec<u8>>;
    /// Make everything written so far durable. No-op for memory engines.
    fn flush(&mut self) -> io::Result<()>;
    /// `true` when the engine is memory-only and never touches the disk.
    ///
    /// Privacy Capsules use this to verify a session cannot persist data.
    fn is_private(&self) -> bool {
        false
    }
}

/// Append-only, crash-safe key-value engine backed by a single log file.
pub struct KvEngine {
    path: PathBuf,
    file: File,
    index: BTreeMap<Vec<u8>, Vec<u8>>,
    truncated_tail: bool,
}

impl KvEngine {
    /// Open (or create) the log at `path`, rebuilding the in-memory index.
    ///
    /// Returns an error if an existing file does not start with [`MAGIC`].
    /// Torn/truncated tail records are discarded (see the module docs) and
    /// the file is truncated back to the last intact record.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
        }
        let fresh = !path.exists() || fs::metadata(&path)?.len() == 0;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(&path)?;
        let mut index = BTreeMap::new();
        let mut truncated_tail = false;

        if fresh {
            file.write_all(MAGIC)?;
            file.sync_data()?;
        } else {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)?;
            if buf.len() < MAGIC.len() || &buf[..MAGIC.len()] != MAGIC {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a GUDEA KV log (bad magic)",
                ));
            }
            let mut pos = MAGIC.len();
            let mut last_good = MAGIC.len();
            while pos + 8 <= buf.len() {
                let body_len =
                    u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
                let checksum =
                    u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap());
                let body_start = pos + 8;
                let body_end = match body_start.checked_add(body_len) {
                    Some(end) if end <= buf.len() => end,
                    _ => break, // truncated body: torn tail
                };
                let body = &buf[body_start..body_end];
                if fnv1a32(body) != checksum {
                    break; // corrupt record: discard it and everything after
                }
                match decode_record(body) {
                    Some((key, value)) => match value {
                        Some(v) => {
                            index.insert(key, v);
                        }
                        None => {
                            index.remove(&key);
                        }
                    },
                    None => break,
                }
                pos = body_end;
                last_good = pos;
            }
            if last_good != buf.len() {
                // Truncate through a dedicated write-capable handle: on
                // Windows, `set_len` is denied on an append-only handle.
                let trunc = OpenOptions::new().write(true).open(&path)?;
                trunc.set_len(last_good as u64)?;
                trunc.sync_data()?;
                truncated_tail = true;
            }
        }

        Ok(KvEngine {
            path,
            file,
            index,
            truncated_tail,
        })
    }

    /// `true` when the last [`KvEngine::open`] discarded a torn or corrupt
    /// tail record and truncated the log.
    pub fn recovered_truncated_tail(&self) -> bool {
        self.truncated_tail
    }

    /// Path of the backing log file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrow the value for `key`, if present.
    pub fn get(&self, key: &[u8]) -> Option<&[u8]> {
        self.index.get(key).map(|v| v.as_slice())
    }

    /// `true` if `key` currently exists.
    pub fn contains_key(&self, key: &[u8]) -> bool {
        self.index.contains_key(key)
    }

    /// Number of live keys.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// `true` if the engine holds no keys.
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// All keys starting with `prefix`, in ascending byte order.
    pub fn keys_with_prefix(&self, prefix: &[u8]) -> Vec<Vec<u8>> {
        self.index
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect()
    }

    /// Append `key`/`value` and update the index.
    ///
    /// Durable for process crashes immediately; use [`KvEngine::flush`] to
    /// make it durable against machine crashes.
    pub fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        let record = encode_record(key, Some(value));
        self.file.write_all(&record)?;
        self.index.insert(key.to_vec(), value.to_vec());
        Ok(())
    }

    /// Append a tombstone for `key` and drop it from the index.
    ///
    /// Returns `Ok(true)` if the key existed. A delete of a missing key
    /// writes nothing.
    pub fn delete(&mut self, key: &[u8]) -> io::Result<bool> {
        if self.index.remove(key).is_none() {
            return Ok(false);
        }
        let record = encode_record(key, None);
        self.file.write_all(&record)?;
        Ok(true)
    }

    /// Sync all appended records to stable storage.
    ///
    /// After `Ok` is returned, every prior [`KvEngine::put`]/[`KvEngine::delete`]
    /// is durable insofar as the OS honours `fsync`. See the module docs for
    /// the exact crash semantics — this is not a multi-record transaction.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()?;
        self.file.sync_data()
    }

    /// Alias of [`KvEngine::flush`], for call sites that read better as a
    /// commit. Per-record atomicity only; see module docs.
    pub fn commit(&mut self) -> io::Result<()> {
        self.flush()
    }

    /// Rewrite all live records into a fresh log file and atomically swap it
    /// in via `std::fs::rename` (temp + rename durability). Tombstones and
    /// superseded values are dropped; live data is preserved exactly.
    ///
    /// A crash mid-compaction leaves either the complete old log or the
    /// complete new log. Directory fsync is best-effort (skipped on Windows).
    pub fn compact(&mut self) -> io::Result<()> {
        let mut os = self.path.as_os_str().to_owned();
        os.push(".compact");
        let tmp = PathBuf::from(os);
        {
            let mut out = File::create(&tmp)?;
            out.write_all(MAGIC)?;
            for (k, v) in &self.index {
                out.write_all(&encode_record(k, Some(v)))?;
            }
            out.sync_data()?;
        }
        // Reopen the fresh file for appends and drop the old handle before
        // the rename so the swap also works on Windows (no open handle on
        // the destination).
        let replacement = OpenOptions::new().read(true).append(true).open(&tmp)?;
        let old = std::mem::replace(&mut self.file, replacement);
        drop(old);
        fs::rename(&tmp, &self.path)?;
        sync_dir(&self.path);
        self.truncated_tail = false;
        Ok(())
    }
}

impl KvStore for KvEngine {
    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.index.get(key).cloned()
    }

    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        KvEngine::put(self, key, value)
    }

    fn delete(&mut self, key: &[u8]) -> io::Result<bool> {
        KvEngine::delete(self, key)
    }

    fn keys_with_prefix(&self, prefix: &[u8]) -> Vec<Vec<u8>> {
        KvEngine::keys_with_prefix(self, prefix)
    }

    fn flush(&mut self) -> io::Result<()> {
        KvEngine::flush(self)
    }

    fn is_private(&self) -> bool {
        false
    }
}

/// Encode one full record (`body_len`, `checksum`, body).
fn encode_record(key: &[u8], value: Option<&[u8]>) -> Vec<u8> {
    let mut body = Vec::with_capacity(9 + key.len() + value.map_or(0, |v| v.len()));
    body.push(if value.is_some() {
        TAG_PUT
    } else {
        TAG_TOMBSTONE
    });
    body.extend_from_slice(&(key.len() as u32).to_le_bytes());
    body.extend_from_slice(key);
    if let Some(v) = value {
        body.extend_from_slice(v);
    }
    let mut record = Vec::with_capacity(8 + body.len());
    record.extend_from_slice(&(body.len() as u32).to_le_bytes());
    record.extend_from_slice(&fnv1a32(&body).to_le_bytes());
    record.extend_from_slice(&body);
    record
}

/// Decode a record body into `(key, value)`; `None` value means tombstone.
fn decode_record(body: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let tag = *body.first()?;
    if tag != TAG_PUT && tag != TAG_TOMBSTONE {
        return None;
    }
    let key_len = u32::from_le_bytes(body.get(1..5)?.try_into().ok()?) as usize;
    let key_end = 5usize.checked_add(key_len)?;
    let key = body.get(5..key_end)?.to_vec();
    let value = if tag == TAG_PUT {
        Some(body.get(key_end..)?.to_vec())
    } else {
        None
    };
    Some((key, value))
}

/// Best-effort directory sync so a rename survives power loss (Unix).
/// Opening a directory handle fails on Windows, where this is a no-op.
fn sync_dir(path: &Path) {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            if let Ok(handle) = File::open(dir) {
                let _ = handle.sync_all();
            }
        }
    }
}
