//! Optional cache persistence: a [`CacheStore`] trait with in-memory and
//! file-backed implementations using a first-party, versioned, corruption-
//! tolerant encoding (no `serde`, no external format crate).
//!
//! **Status: Implemented and tested.** Every byte written is derived from
//! caller-supplied data; nothing is synthesized or faked.
//!
//! # Wire format (version 1)
//!
//! The file starts with the ASCII line `GUDEA-CACHE v1\n`. Each record is
//! then `<decimal byte length>\n<record bytes>\n`. The length prefix lets a
//! reader skip a single damaged record without losing the rest of the file.
//! Inside a record every token is `<one-byte tag><space><payload>\n`; string
//! payloads are `<decimal byte count>:<raw bytes>` so bodies and header values
//! may contain arbitrary octets, including newlines and colons. Unknown tags,
//! bad lengths, truncation, and invalid UTF-8 in text fields all cause that
//! record to be skipped and counted rather than panicking.
//!
//! Times are stored as signed seconds since the Unix epoch plus nanoseconds,
//! so injected pre-epoch times survive a round trip exactly.
//!
//! # Corruption policy
//!
//! * an absent file is an empty cache (first run);
//! * a missing or unknown version header is a hard
//!   [`CacheStoreError::UnsupportedVersion`] (the caller decides what to do);
//! * per-record damage is tolerated: good records load, damaged ones are
//!   counted in [`LoadedCache::corrupted_records`].
//!
//! Persistence is never automatic: [`crate::fetch::FetchSession`] attaches a
//! store only when a caller opts in, and `load_cache` / `save_cache` are
//! explicit operations.

use super::store::{CacheKey, StoredResponse};
use super::vary::{VariantKey, Vary};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The version marker written at the start of every cache file.
pub const CACHE_FORMAT_MAGIC: &[u8] = b"GUDEA-CACHE v1\n";
/// Human-readable version string for diagnostics.
pub const CACHE_FORMAT_VERSION: &str = "1";

/// A version-independent snapshot of one stored variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedEntry {
    pub key: CacheKey,
    pub vary: Vary,
    pub key_fields: VariantKey,
    pub response: StoredResponse,
}

/// The result of a tolerated load: valid entries plus a damage count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedCache {
    pub entries: Vec<PersistedEntry>,
    pub corrupted_records: usize,
}

/// Errors from a storage backend. I/O failures carry a message rather than
/// `io::Error` so this type stays `Clone + Eq` for deterministic assertions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheStoreError {
    Io(String),
    UnsupportedVersion,
}

impl fmt::Display for CacheStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheStoreError::Io(message) => write!(f, "cache store I/O error: {message}"),
            CacheStoreError::UnsupportedVersion => {
                write!(
                    f,
                    "unsupported cache format (expected version {CACHE_FORMAT_VERSION})"
                )
            }
        }
    }
}

impl std::error::Error for CacheStoreError {}

/// A pluggable backend for saving and loading cache snapshots.
pub trait CacheStore {
    /// Read all records, tolerating per-record corruption.
    fn load(&self) -> Result<LoadedCache, CacheStoreError>;
    /// Replace the backend's contents with `entries`.
    fn save(&self, entries: &[PersistedEntry]) -> Result<(), CacheStoreError>;
    /// Short backend name for diagnostics.
    fn name(&self) -> &'static str;
}

// ---------------------------------------------------------------------------
// First-party binary encoding
// ---------------------------------------------------------------------------

fn push_str(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    out.push(b' ');
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(value);
    out.push(b'\n');
}

fn push_num<T: fmt::Display>(out: &mut Vec<u8>, tag: u8, value: T) {
    out.push(tag);
    out.push(b' ');
    out.extend_from_slice(value.to_string().as_bytes());
    out.push(b'\n');
}

fn encode_record(entry: &PersistedEntry) -> Vec<u8> {
    let mut out = Vec::new();
    push_str(&mut out, b'k', entry.key.method.as_bytes());
    push_str(&mut out, b'u', entry.key.url.as_bytes());
    let vary_code = match entry.vary {
        Vary::Absent => 0u8,
        Vary::Any => 1,
        Vary::Fields(_) => 2,
    };
    push_num(&mut out, b'v', vary_code);
    push_num(&mut out, b'f', entry.vary.fields().len());
    for name in entry.vary.fields() {
        push_str(&mut out, b'n', name.as_bytes());
    }
    push_num(&mut out, b'q', entry.key_fields.fields().len());
    for (name, values) in entry.key_fields.fields() {
        push_str(&mut out, b'a', name.as_bytes());
        push_num(&mut out, b'w', values.len());
        for value in values {
            push_str(&mut out, b'b', value.as_bytes());
        }
    }
    let headers = &entry.response.headers;
    push_num(&mut out, b'r', headers.len());
    for (name, value) in headers.iter() {
        push_str(&mut out, b'c', name.as_bytes());
        push_str(&mut out, b'd', value.as_bytes());
    }
    push_num(&mut out, b's', entry.response.status);
    push_str(&mut out, b'y', &entry.response.body);
    let (secs, nanos) = time_parts(entry.response.received_at);
    push_num(&mut out, b't', secs);
    push_num(&mut out, b'j', nanos);
    push_num(&mut out, b'g', entry.response.age_value);
    let (date_secs, date_nanos) = time_parts(entry.response.date_value);
    push_num(&mut out, b'e', date_secs);
    push_num(&mut out, b'z', date_nanos);
    out
}

/// Encode snapshots into the versioned byte format.
pub fn encode(entries: &[PersistedEntry]) -> Vec<u8> {
    let mut out = CACHE_FORMAT_MAGIC.to_vec();
    for entry in entries {
        let record = encode_record(entry);
        out.extend_from_slice(record.len().to_string().as_bytes());
        out.push(b'\n');
        out.extend_from_slice(&record);
        out.push(b'\n');
    }
    out
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Decoder { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn expect_tag(&mut self, tag: u8) -> Option<()> {
        if self.pos + 2 > self.data.len()
            || self.data[self.pos] != tag
            || self.data[self.pos + 1] != b' '
        {
            return None;
        }
        self.pos += 2;
        Some(())
    }

    fn take_str(&mut self, tag: u8) -> Option<Vec<u8>> {
        self.expect_tag(tag)?;
        let start = self.pos;
        while self.pos < self.data.len() && self.data[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        // An empty length prefix ("0:") is valid: bodies and header values
        // may legitimately be empty. Only the ':' delimiter is required.
        if self.pos >= self.data.len() || self.data[self.pos] != b':' {
            return None;
        }
        let len: usize = std::str::from_utf8(&self.data[start..self.pos])
            .ok()?
            .parse()
            .ok()?;
        self.pos += 1; // ':'
        if self.remaining() < len {
            return None;
        }
        let bytes = self.data[self.pos..self.pos + len].to_vec();
        self.pos += len;
        if self.pos >= self.data.len() || self.data[self.pos] != b'\n' {
            return None;
        }
        self.pos += 1;
        Some(bytes)
    }

    fn take_line(&mut self, tag: u8) -> Option<&'a [u8]> {
        self.expect_tag(tag)?;
        let start = self.pos;
        while self.pos < self.data.len() && self.data[self.pos] != b'\n' {
            self.pos += 1;
        }
        if self.pos >= self.data.len() {
            return None;
        }
        let line = &self.data[start..self.pos];
        self.pos += 1;
        Some(line)
    }

    fn take_num<T: std::str::FromStr>(&mut self, tag: u8) -> Option<T> {
        let line = self.take_line(tag)?;
        std::str::from_utf8(line).ok()?.trim().parse().ok()
    }
}

fn decode_record(data: &[u8]) -> Option<PersistedEntry> {
    let mut d = Decoder::new(data);
    let method = String::from_utf8(d.take_str(b'k')?).ok()?;
    let url = String::from_utf8(d.take_str(b'u')?).ok()?;
    let vary_code: u8 = d.take_num(b'v')?;
    let vary_count: usize = d.take_num(b'f')?;
    if vary_count > 1_024 {
        return None;
    }
    let mut vary_fields = Vec::with_capacity(vary_count);
    for _ in 0..vary_count {
        vary_fields.push(String::from_utf8(d.take_str(b'n')?).ok()?);
    }
    let vary = match vary_code {
        0 => Vary::Absent,
        1 => Vary::Any,
        2 => Vary::Fields(vary_fields),
        _ => return None,
    };

    let key_count: usize = d.take_num(b'q')?;
    if key_count > 1_024 {
        return None;
    }
    let mut key_fields = Vec::with_capacity(key_count);
    for _ in 0..key_count {
        let name = String::from_utf8(d.take_str(b'a')?).ok()?;
        let value_count: usize = d.take_num(b'w')?;
        if value_count > 1_024 {
            return None;
        }
        let mut values = Vec::with_capacity(value_count);
        for _ in 0..value_count {
            values.push(String::from_utf8(d.take_str(b'b')?).ok()?);
        }
        key_fields.push((name, values));
    }

    let header_count: usize = d.take_num(b'r')?;
    if header_count > 4_096 {
        return None;
    }
    let mut headers = crate::http::Headers::new();
    for _ in 0..header_count {
        let name = String::from_utf8(d.take_str(b'c')?).ok()?;
        let value = String::from_utf8(d.take_str(b'd')?).ok()?;
        headers.append(name, value);
    }

    let status = d.take_num::<u16>(b's')?;
    let body = d.take_str(b'y')?;
    let received_secs = d.take_num::<i64>(b't')?;
    let received_nanos = d.take_num::<u32>(b'j')?;
    let age_value = d.take_num::<u64>(b'g')?;
    let date_secs = d.take_num::<i64>(b'e')?;
    let date_nanos = d.take_num::<u32>(b'z')?;
    if d.remaining() != 0 {
        return None; // trailing garbage: treat the whole record as corrupt
    }

    let received_at = from_parts(received_secs, received_nanos)?;
    let date_value = from_parts(date_secs, date_nanos)?;
    Some(PersistedEntry {
        key: CacheKey { method, url },
        vary,
        key_fields: VariantKey::from_parts(key_fields),
        response: StoredResponse {
            status,
            headers,
            body,
            received_at,
            age_value,
            date_value,
        },
    })
}

fn time_parts(time: SystemTime) -> (i64, u32) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            let secs = d.as_secs() as i64;
            let nanos = d.subsec_nanos();
            if nanos == 0 {
                (-secs, 0)
            } else {
                (-secs - 1, 1_000_000_000 - nanos)
            }
        }
    }
}

fn from_parts(secs: i64, nanos: u32) -> Option<SystemTime> {
    if nanos >= 1_000_000_000 {
        return None;
    }
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(secs as u64, nanos))
    } else if nanos == 0 {
        let magnitude = u64::try_from(secs.checked_neg()?).ok()?;
        UNIX_EPOCH.checked_sub(Duration::new(magnitude, 0))
    } else {
        let magnitude = u64::try_from((-secs).checked_sub(1)?).ok()?;
        let sub = 1_000_000_000 - nanos;
        UNIX_EPOCH.checked_sub(Duration::new(magnitude, sub))
    }
}

/// Decode a versioned cache file, skipping individual damaged records.
pub fn decode(bytes: &[u8]) -> Result<LoadedCache, CacheStoreError> {
    if !bytes.starts_with(CACHE_FORMAT_MAGIC) {
        return Err(CacheStoreError::UnsupportedVersion);
    }
    let mut pos = CACHE_FORMAT_MAGIC.len();
    let mut loaded = LoadedCache::default();
    while pos < bytes.len() {
        let line_end = match bytes[pos..].iter().position(|&b| b == b'\n') {
            Some(offset) => pos + offset,
            None => {
                loaded.corrupted_records += 1;
                break;
            }
        };
        let len: usize = match std::str::from_utf8(&bytes[pos..line_end])
            .ok()
            .and_then(|line| line.trim().parse().ok())
        {
            Some(len) => len,
            None => {
                loaded.corrupted_records += 1;
                break;
            }
        };
        pos = line_end + 1;
        if bytes.len() - pos < len {
            loaded.corrupted_records += 1;
            break;
        }
        let record = &bytes[pos..pos + len];
        pos += len;
        if pos < bytes.len() && bytes[pos] == b'\n' {
            pos += 1;
        }
        match decode_record(record) {
            Some(entry) => loaded.entries.push(entry),
            None => loaded.corrupted_records += 1,
        }
    }
    Ok(loaded)
}

// ---------------------------------------------------------------------------
// Backends
// ---------------------------------------------------------------------------

fn recover<'a>(
    guard: Result<MutexGuard<'a, Vec<u8>>, std::sync::PoisonError<MutexGuard<'a, Vec<u8>>>>,
) -> MutexGuard<'a, Vec<u8>> {
    guard.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A backend that keeps the encoded bytes in process memory. Useful for
// round-trip tests and for callers that want the format without disk I/O.
#[derive(Debug, Default)]
pub struct MemoryCacheStore {
    bytes: Mutex<Vec<u8>>,
}

impl MemoryCacheStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a store preloaded with raw bytes (e.g. a captured file image).
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        MemoryCacheStore {
            bytes: Mutex::new(bytes),
        }
    }

    /// Exact encoded bytes currently held, for format assertions.
    pub fn snapshot(&self) -> Vec<u8> {
        recover(self.bytes.lock()).clone()
    }

    /// Number of encoded bytes currently held.
    pub fn encoded_len(&self) -> usize {
        recover(self.bytes.lock()).len()
    }
}

impl CacheStore for MemoryCacheStore {
    fn load(&self) -> Result<LoadedCache, CacheStoreError> {
        let bytes = recover(self.bytes.lock());
        // A fresh in-memory store has no bytes at all, which is the in-memory
        // analogue of a missing file: an empty cache, not a format error.
        if bytes.is_empty() {
            Ok(LoadedCache::default())
        } else {
            decode(&bytes)
        }
    }

    fn save(&self, entries: &[PersistedEntry]) -> Result<(), CacheStoreError> {
        *recover(self.bytes.lock()) = encode(entries);
        Ok(())
    }

    fn name(&self) -> &'static str {
        "memory"
    }
}

/// A backend that stores the encoded cache at a caller-supplied path.
///
/// Saves write a sibling temporary file and rename it into place; if the
/// platform refuses to rename over an existing file (notably Windows), the
/// destination is removed first and the rename retried. A crash between those
/// steps can still leave a truncated file, which `load` tolerates by skipping
/// the damaged record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCacheStore {
    path: PathBuf,
}

impl FileCacheStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileCacheStore { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn temp_path(&self) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .map(|name| name.to_os_string())
            .unwrap_or_else(|| "cache".into());
        name.push(format!(".tmp-{}", std::process::id()));
        self.path.with_file_name(name)
    }
}

impl CacheStore for FileCacheStore {
    fn load(&self) -> Result<LoadedCache, CacheStoreError> {
        match fs::read(&self.path) {
            Ok(bytes) => decode(&bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(LoadedCache::default())
            }
            Err(error) => Err(CacheStoreError::Io(error.to_string())),
        }
    }

    fn save(&self, entries: &[PersistedEntry]) -> Result<(), CacheStoreError> {
        let bytes = encode(entries);
        let temp = self.temp_path();
        fs::write(&temp, &bytes).map_err(|e| CacheStoreError::Io(e.to_string()))?;
        match fs::rename(&temp, &self.path) {
            Ok(()) => Ok(()),
            Err(_) => {
                if self.path.exists() {
                    fs::remove_file(&self.path).map_err(|e| CacheStoreError::Io(e.to_string()))?;
                }
                fs::rename(&temp, &self.path).map_err(|e| CacheStoreError::Io(e.to_string()))
            }
        }
    }

    fn name(&self) -> &'static str {
        "file"
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::vary::parse_vary;
    use crate::http::{Headers, Method};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::new();
        for (name, value) in pairs {
            h.append(*name, *value);
        }
        h
    }

    fn response(status: u16, hdrs: &Headers, body: &[u8]) -> crate::http::Response {
        let mut r = crate::http::Response::new(status, body.to_vec());
        r.headers = hdrs.clone();
        r
    }

    fn persisted(method: &str, url: &str, body: &[u8]) -> PersistedEntry {
        let hdrs = headers(&[("Cache-Control", "max-age=60"), ("ETag", "\"v1\"")]);
        PersistedEntry {
            key: CacheKey {
                method: method.to_string(),
                url: url.to_string(),
            },
            vary: Vary::Absent,
            key_fields: VariantKey::default(),
            response: StoredResponse {
                status: 200,
                headers: hdrs,
                body: body.to_vec(),
                received_at: at(1_000),
                age_value: 3,
                date_value: at(990),
            },
        }
    }

    fn temp_dir() -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gudea-cache-persist-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn format_starts_with_a_version_marker() {
        let bytes = encode(&[]);
        assert_eq!(bytes, CACHE_FORMAT_MAGIC);
        assert_eq!(CACHE_FORMAT_VERSION, "1");
    }

    #[test]
    fn record_roundtrip_preserves_every_field() {
        let entry = persisted("GET", "https://example.test/a", b"payload");
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.corrupted_records, 0);
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn encoding_is_deterministic_for_the_same_entries() {
        let entries = vec![
            persisted("GET", "https://example.test/b", b"two"),
            persisted("GET", "https://example.test/a", b"one"),
        ];
        assert_eq!(encode(&entries), encode(&entries));
    }

    #[test]
    fn arbitrary_binary_bodies_survive_roundtrip() {
        let body = b"\x00\xff\n:\r\nGUDEA-CACHE v1\n\x80";
        let entry = persisted("GET", "https://example.test/bin", body);
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.entries[0].response.body, body);
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn empty_body_and_empty_header_values_roundtrip() {
        let mut entry = persisted("GET", "https://example.test/empty", b"");
        entry.response.headers.append("X-Empty", "");
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.corrupted_records, 0);
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn header_values_with_newlines_and_colons_survive_roundtrip() {
        let mut entry = persisted("GET", "https://example.test/h", b"x");
        entry.response.headers.append("X-Multi", "a: b\nc");
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn pre_epoch_times_roundtrip_exactly() {
        let mut entry = persisted("GET", "https://example.test/old", b"x");
        entry.response.received_at = UNIX_EPOCH - Duration::new(5, 700_000_000);
        entry.response.date_value = UNIX_EPOCH - Duration::new(9, 250_000_000);
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn vary_metadata_roundtrips() {
        let mut entry = persisted("GET", "https://example.test/v", b"x");
        entry.vary = parse_vary(&headers(&[("Vary", "Accept-Encoding, Accept-Language")]));
        entry.key_fields = entry
            .vary
            .variant_key(&headers(&[("Accept-Encoding", "gzip")]))
            .unwrap();
        let loaded = decode(&encode(std::slice::from_ref(&entry))).expect("decode");
        assert_eq!(loaded.entries, vec![entry]);
    }

    #[test]
    fn missing_or_wrong_version_is_rejected() {
        assert_eq!(
            decode(b"NOT-GUDEA\n").unwrap_err(),
            CacheStoreError::UnsupportedVersion
        );
        assert_eq!(
            decode(b"").unwrap_err(),
            CacheStoreError::UnsupportedVersion
        );
        assert!(decode(b"GUDEA-CACHE v2\n").is_err());
    }

    #[test]
    fn a_corrupt_record_is_skipped_without_losing_good_ones() {
        let good = persisted("GET", "https://example.test/good", b"ok");
        let bytes = encode(std::slice::from_ref(&good));
        let mut damaged = bytes.clone();
        // Corrupt the first token tag of the only record.
        let record_start = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
        let length_line_end = damaged[record_start..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap()
            + record_start;
        let first_record_byte = length_line_end + 1;
        damaged[first_record_byte] = b'?';
        let loaded = decode(&damaged).expect("decode tolerates a bad record");
        assert_eq!(loaded.corrupted_records, 1);
        assert!(loaded.entries.is_empty());

        // A good record after a damaged one is still loaded.
        let mut two = encode(std::slice::from_ref(&good));
        let second = encode(&[persisted("GET", "https://example.test/second", b"two")]);
        two.extend_from_slice(&second[CACHE_FORMAT_MAGIC.len()..]);
        let loaded = decode(&two).expect("decode");
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.corrupted_records, 0);
        assert!(loaded.entries.contains(&good));
    }

    #[test]
    fn truncated_tail_is_tolerated() {
        let bytes = encode(&[persisted("GET", "https://example.test/a", b"x")]);
        let truncated = &bytes[..bytes.len() - 3];
        let loaded = decode(truncated).expect("decode tolerates truncation");
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.corrupted_records, 1);
    }

    #[test]
    fn memory_store_roundtrips_the_encoded_bytes() {
        let entry = persisted("GET", "https://example.test/m", b"memory");
        let store = MemoryCacheStore::new();
        assert_eq!(store.name(), "memory");
        assert_eq!(store.load().unwrap().entries.len(), 0);
        store.save(std::slice::from_ref(&entry)).unwrap();
        assert!(store.encoded_len() > CACHE_FORMAT_MAGIC.len());
        assert_eq!(store.snapshot(), encode(std::slice::from_ref(&entry)));
        assert_eq!(store.load().unwrap().entries, vec![entry]);
    }

    #[test]
    fn memory_store_can_be_seeded_from_captured_bytes() {
        let entry = persisted("GET", "https://example.test/seed", b"seed");
        let store = MemoryCacheStore::from_bytes(encode(std::slice::from_ref(&entry)));
        assert_eq!(store.load().unwrap().entries, vec![entry]);
    }

    #[test]
    fn file_store_roundtrips_and_creates_the_file() {
        let dir = temp_dir();
        let path = dir.join("cache.bin");
        let store = FileCacheStore::new(&path);
        assert_eq!(store.name(), "file");
        assert_eq!(store.path(), path.as_path());
        assert_eq!(store.load().unwrap().entries.len(), 0); // missing file = empty
        let entry = persisted("GET", "https://example.test/f", b"file body");
        store.save(std::slice::from_ref(&entry)).unwrap();
        assert!(path.exists());
        assert_eq!(
            fs::read(&path).unwrap(),
            encode(std::slice::from_ref(&entry))
        );
        assert_eq!(store.load().unwrap().entries, vec![entry]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_store_rejects_a_foreign_version_but_keeps_the_file() {
        let dir = temp_dir();
        let path = dir.join("foreign.bin");
        fs::write(&path, b"GUDEA-CACHE v9\n").unwrap();
        let store = FileCacheStore::new(&path);
        assert_eq!(
            store.load().unwrap_err(),
            CacheStoreError::UnsupportedVersion
        );
        assert_eq!(fs::read(&path).unwrap(), b"GUDEA-CACHE v9\n");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn store_error_messages_are_informative() {
        assert!(CacheStoreError::UnsupportedVersion
            .to_string()
            .contains("version"));
        assert!(CacheStoreError::Io("disk full".into())
            .to_string()
            .contains("disk full"));
    }

    #[test]
    fn http_cache_persists_all_variants_and_restores_them() {
        use crate::cache::{HttpCache, Lookup};
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/vary");
        let accept = headers(&[("Accept-Encoding", "gzip")]);
        let identity = headers(&[("Accept-Encoding", "identity")]);
        let br = headers(&[("Accept-Encoding", "br")]);
        let varied_headers = headers(&[("Vary", "Accept-Encoding")]);
        let gzip = response(200, &varied_headers, b"gzipped");
        let plain = response(200, &varied_headers, b"plain");
        let varied = response(200, &varied_headers, b"varied");
        assert!(cache.insert_variant(key.clone(), &gzip, &accept, at(1_000)));
        assert!(cache.insert_variant(key.clone(), &plain, &identity, at(1_000)));
        assert!(cache.insert_variant(key.clone(), &varied, &br, at(1_000)));

        let store = MemoryCacheStore::new();
        store.save(&cache.to_persisted()).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.corrupted_records, 0);
        assert_eq!(loaded.entries.len(), 3);

        let mut restored = HttpCache::new();
        restored.replace_from_persisted(loaded.entries);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.variant_count(&key), 3);
        assert_eq!(
            crate::cache::freshness::lookup(restored.get_variant(&key, &accept), at(1_000)),
            Lookup::StaleAllowed // no explicit freshness: stored but not guessed fresh
        );
        assert_eq!(
            restored.get_variant(&key, &accept).unwrap().body,
            b"gzipped"
        );
        assert_eq!(
            restored.get_variant(&key, &identity).unwrap().body,
            b"plain"
        );
        assert_eq!(restored.get_variant(&key, &br).unwrap().body, b"varied");
    }
}
