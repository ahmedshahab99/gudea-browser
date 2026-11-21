//! Web Storage (`localStorage` / `sessionStorage`) backend.
//!
//! **Status: Implemented and tested.**
//!
//! This module implements the *storage engine* behind the web-exposed
//! `Storage` interface. It is **not** a JavaScript binding: wiring this to a
//! `window.localStorage` / `window.sessionStorage` object is a separate layer.
//!
//! # Model
//!
//! A [`WebStorage`] holds many *compartments*, each identified by a
//! [`StorageArea`] (`Local` or `Session`) plus a canonical origin string. The
//! origin string is produced by [`gudea_security::Origin::origin_key`], so
//! URL spellings that denote the same tuple origin (`https://example.com` and
//! `https://EXAMPLE.com:443/`, for example) share one compartment, while
//! different schemes, hosts or effective ports get distinct compartments.
//! Opaque origins (`data:`, `file:`, `about:`, …) are **out of scope** — they
//! cannot be represented as a tuple origin by the security crate.
//!
//! Within a compartment, keys are held in a [`BTreeMap`], so iteration via
//! [`WebStorage::key`] / [`WebStorage::keys`] is deterministic: ascending
//! byte order of the UTF-8 key strings. That order is stable across reopen.
//!
//! * The **`local`** namespace is persisted through the crate's crash-safe
//!   [`KvEngine`] (or any [`KvStore`]) using versioned, checksummed envelopes
//!   from [`crate::versioned`].
//! * The **`session`** namespace is memory-only. It is never written to the
//!   backing store, even when the backing store is a disk [`KvEngine`].
//!
//! # Quota
//!
//! A single configurable byte limit applies **per compartment** (per origin
//! and area). The charge for one entry is `key.len() + value.len()` in UTF-8
//! bytes. A [`WebStorage::set`] that would push the compartment over the limit
//! returns a typed [`WebStorageError::QuotaExceeded`] and leaves the store
//! unchanged (no partial write, no tombstone). Existing data is not evicted
//! when the limit is lowered. This mirrors the *shape* of browser quota
//! errors; exact browser byte accounting (UTF-16 code units, metadata
//! overhead) is **out of scope** and documented as such.
//!
//! # Corruption tolerance
//!
//! On construction the local namespace is replayed from the backing store.
//! Entries whose composite key cannot be parsed, whose envelope has bad magic
//! / length / checksum, whose version is unknown, or whose value is not valid
//! UTF-8 are skipped (treated as absent). They never appear in `length`,
//! `key(index)` or `origins`. The KV engine additionally discards torn tail
//! records; see [`crate::kv`].
//!
//! # Explicit non-goals
//!
//! * No browser-side JavaScript / DOM binding (this is the Rust backend only).
//! * No IndexedDB, caches, cookies or other storage mechanisms.
//! * No encryption or authentication at rest — the envelope checksum detects
//!   accidental corruption, not malice.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use gudea_security::Origin;

use crate::codec::{enc_str, Dec};
use crate::kv::{KvEngine, KvStore};
use crate::memory::MemoryKv;
use crate::versioned::VersionedEnvelope;

/// Version tag stamped into every persisted Web Storage value envelope.
pub const WEB_STORAGE_FORMAT_VERSION: u32 = 1;

/// Prefix of every local-namespace key in the backing KV store.
const LOCAL_PREFIX: &[u8] = b"GWS1/";

/// The two web-exposed Storage namespaces.
///
/// Derived order (`Local` < `Session`) gives a stable ordering when
/// compartments are enumerated internally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StorageArea {
    /// Persistent `localStorage` compartment.
    Local,
    /// In-memory `sessionStorage` compartment (never persisted).
    Session,
}

impl StorageArea {
    /// Short, stable label used in error messages.
    pub fn as_str(self) -> &'static str {
        match self {
            StorageArea::Local => "local",
            StorageArea::Session => "session",
        }
    }
}

/// Typed failures from [`WebStorage`] mutation operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebStorageError {
    /// A write would exceed the compartment's configured byte quota.
    ///
    /// The store is left unchanged when this is returned.
    QuotaExceeded {
        /// Namespace of the attempted write.
        area: StorageArea,
        /// Canonical origin key of the compartment.
        origin: String,
        /// Bytes currently used by the compartment.
        used: u64,
        /// Byte total the attempted write would have produced.
        attempted: u64,
        /// Configured byte limit for the compartment.
        limit: u64,
    },
    /// A backing-store I/O operation failed (message preserved as text so
    /// the error stays `Clone + PartialEq`).
    Io(String),
}

impl From<io::Error> for WebStorageError {
    fn from(e: io::Error) -> Self {
        WebStorageError::Io(e.to_string())
    }
}

impl std::fmt::Display for WebStorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WebStorageError::QuotaExceeded {
                area,
                origin,
                used,
                attempted,
                limit,
            } => write!(
                f,
                "quota exceeded for {} storage of {}: {} bytes used, write would use {} (limit {})",
                area.as_str(),
                origin,
                used,
                attempted,
                limit
            ),
            WebStorageError::Io(msg) => write!(f, "storage I/O error: {}", msg),
        }
    }
}

impl std::error::Error for WebStorageError {}

/// Identity of one compartment: an area plus a canonical origin key string.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CompartmentId {
    area: StorageArea,
    origin: String,
}

impl CompartmentId {
    fn new(area: StorageArea, origin: String) -> Self {
        CompartmentId { area, origin }
    }
}

/// Web Storage engine: origin-scoped `local` and `session` compartments.
///
/// See the [module docs](self) for semantics. `S` is the backing store for the
/// `local` namespace only; use [`KvEngine`] for durable profiles or
/// [`MemoryKv`] for an in-memory-only instance.
pub struct WebStorage<S: KvStore> {
    compartments: BTreeMap<CompartmentId, BTreeMap<String, String>>,
    local_store: S,
    quota: u64,
}

impl<S: KvStore> WebStorage<S> {
    /// Wrap a backing store, replaying all persisted local compartments.
    pub fn new(local_store: S, quota: u64) -> io::Result<Self> {
        let mut this = WebStorage {
            compartments: BTreeMap::new(),
            local_store,
            quota,
        };
        this.load_local()?;
        Ok(this)
    }

    /// Replay the local namespace from the backing store, skipping corrupt
    /// entries (see module docs).
    fn load_local(&mut self) -> io::Result<()> {
        let keys = self.local_store.keys_with_prefix(LOCAL_PREFIX);
        for raw_key in keys {
            let (origin, key) = match decode_local_key(&raw_key) {
                Some(pair) => pair,
                None => continue, // unparseable composite key: skip
            };
            let bytes = match self.local_store.get(&raw_key) {
                Some(b) => b,
                None => continue,
            };
            let value = match decode_value(&bytes) {
                Some(v) => v,
                None => continue, // bad envelope / version / UTF-8: skip
            };
            self.compartments
                .entry(CompartmentId::new(StorageArea::Local, origin))
                .or_default()
                .insert(key, value);
        }
        Ok(())
    }

    /// Read a value from a compartment.
    pub fn get(&self, origin: &Origin, area: StorageArea, key: &str) -> Option<&str> {
        let id = CompartmentId::new(area, origin.origin_key());
        self.compartments.get(&id)?.get(key).map(String::as_str)
    }

    /// Assign a value in a compartment, enforcing the per-compartment quota.
    ///
    /// For the local namespace the value is appended to the backing store
    /// before the in-memory index is updated, so a failed I/O write leaves
    /// the visible state unchanged.
    pub fn set(
        &mut self,
        origin: &Origin,
        area: StorageArea,
        key: &str,
        value: &str,
    ) -> Result<(), WebStorageError> {
        let origin_key = origin.origin_key();
        let id = CompartmentId::new(area, origin_key.clone());

        let old_size = self
            .compartments
            .get(&id)
            .and_then(|c| c.get(key))
            .map(|v| entry_size(key, v))
            .unwrap_or(0);
        let used = self.compartment_used(&id);
        let attempted = used
            .saturating_sub(old_size)
            .saturating_add(entry_size(key, value));
        if attempted > self.quota {
            return Err(WebStorageError::QuotaExceeded {
                area,
                origin: origin_key,
                used,
                attempted,
                limit: self.quota,
            });
        }

        if area == StorageArea::Local {
            let raw_key = encode_local_key(&origin_key, key);
            let raw_value = encode_value(value);
            self.local_store.put(&raw_key, &raw_value)?;
        }
        self.compartments
            .entry(id)
            .or_default()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    /// Remove one key. Returns `true` if it was present.
    pub fn remove(
        &mut self,
        origin: &Origin,
        area: StorageArea,
        key: &str,
    ) -> Result<bool, WebStorageError> {
        let origin_key = origin.origin_key();
        let id = CompartmentId::new(area, origin_key.clone());
        let existed = self
            .compartments
            .get(&id)
            .map(|c| c.contains_key(key))
            .unwrap_or(false);
        if !existed {
            return Ok(false);
        }
        if area == StorageArea::Local {
            self.local_store
                .delete(&encode_local_key(&origin_key, key))?;
        }
        if let Some(c) = self.compartments.get_mut(&id) {
            c.remove(key);
        }
        Ok(true)
    }

    /// Remove every key in a compartment. Returns the number of entries
    /// removed.
    pub fn clear(&mut self, origin: &Origin, area: StorageArea) -> Result<usize, WebStorageError> {
        let origin_key = origin.origin_key();
        let id = CompartmentId::new(area, origin_key.clone());
        let count = self.compartments.get(&id).map(BTreeMap::len).unwrap_or(0);
        if area == StorageArea::Local {
            self.delete_local_origin(&origin_key)?;
        }
        self.compartments.remove(&id);
        Ok(count)
    }

    /// Number of keys in a compartment.
    pub fn length(&self, origin: &Origin, area: StorageArea) -> usize {
        let id = CompartmentId::new(area, origin.origin_key());
        self.compartments.get(&id).map(BTreeMap::len).unwrap_or(0)
    }

    /// `true` when a compartment holds no keys.
    pub fn is_empty(&self, origin: &Origin, area: StorageArea) -> bool {
        self.length(origin, area) == 0
    }

    /// The key at `index` in deterministic ascending order, or `None`.
    pub fn key(&self, origin: &Origin, area: StorageArea, index: usize) -> Option<&str> {
        let id = CompartmentId::new(area, origin.origin_key());
        self.compartments
            .get(&id)?
            .keys()
            .nth(index)
            .map(String::as_str)
    }

    /// All keys in a compartment in deterministic ascending order.
    pub fn keys(&self, origin: &Origin, area: StorageArea) -> Vec<&str> {
        let id = CompartmentId::new(area, origin.origin_key());
        self.compartments
            .get(&id)
            .map(|c| c.keys().map(String::as_str).collect())
            .unwrap_or_default()
    }

    /// Canonical origin keys that currently hold at least one compartment,
    /// sorted ascending. Covers both namespaces.
    pub fn origins(&self) -> Vec<String> {
        self.compartments
            .keys()
            .map(|id| id.origin.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Delete all data for one origin across **both** namespaces.
    ///
    /// Returns `true` if any compartment or persisted local record existed.
    pub fn remove_origin(&mut self, origin: &Origin) -> Result<bool, WebStorageError> {
        self.remove_origin_key(&origin.origin_key())
    }

    /// Delete all data for a canonical origin key string (such as one
    /// returned by [`WebStorage::origins`]) across both namespaces.
    pub fn remove_origin_key(&mut self, origin_key: &str) -> Result<bool, WebStorageError> {
        let deleted_kv = self.delete_local_origin(origin_key)?;
        let local = self
            .compartments
            .remove(&CompartmentId::new(
                StorageArea::Local,
                origin_key.to_owned(),
            ))
            .is_some();
        let session = self
            .compartments
            .remove(&CompartmentId::new(
                StorageArea::Session,
                origin_key.to_owned(),
            ))
            .is_some();
        Ok(deleted_kv || local || session)
    }

    /// Delete every backing-store key belonging to one canonical origin.
    /// Returns whether at least one record was deleted.
    fn delete_local_origin(&mut self, origin_key: &str) -> Result<bool, WebStorageError> {
        let prefix = local_origin_prefix(origin_key);
        let keys = self.local_store.keys_with_prefix(&prefix);
        let mut any = false;
        for k in keys {
            if self.local_store.delete(&k)? {
                any = true;
            }
        }
        Ok(any)
    }

    /// Bytes charged to one compartment (sum of key + value UTF-8 lengths).
    pub fn used_bytes(&self, origin: &Origin, area: StorageArea) -> u64 {
        self.compartment_used(&CompartmentId::new(area, origin.origin_key()))
    }

    fn compartment_used(&self, id: &CompartmentId) -> u64 {
        self.compartments
            .get(id)
            .map(|c| c.iter().map(|(k, v)| entry_size(k, v)).sum())
            .unwrap_or(0)
    }

    /// Configured per-compartment byte limit.
    pub fn quota(&self) -> u64 {
        self.quota
    }

    /// Replace the per-compartment byte limit. Existing data is not evicted;
    /// the new limit applies to subsequent writes.
    pub fn set_quota(&mut self, quota: u64) {
        self.quota = quota;
    }

    /// Make all local-namespace writes durable through the backing store.
    /// No-op for in-memory backing stores.
    pub fn flush(&mut self) -> io::Result<()> {
        self.local_store.flush()
    }

    /// `true` when the backing local store never touches the filesystem.
    pub fn is_private(&self) -> bool {
        self.local_store.is_private()
    }
}

/// Durable WebStorage backed by the crash-safe KV log at `path`.
impl WebStorage<KvEngine> {
    /// Open (or create) a persistent WebStorage with the given per-compartment
    /// quota in bytes.
    pub fn open(path: impl AsRef<Path>, quota: u64) -> io::Result<Self> {
        WebStorage::new(KvEngine::open(path)?, quota)
    }
}

/// Fully in-memory WebStorage (no filesystem writes at all).
impl WebStorage<MemoryKv> {
    /// Create an in-memory WebStorage with the given per-compartment quota.
    pub fn in_memory(quota: u64) -> io::Result<Self> {
        WebStorage::new(MemoryKv::new(), quota)
    }
}

/// Bytes charged for one key/value pair.
fn entry_size(key: &str, value: &str) -> u64 {
    (key.len() + value.len()) as u64
}

/// Composite backing-store key for a local entry. Length-prefixing both
/// components makes the encoding unambiguous.
fn encode_local_key(origin_key: &str, key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(LOCAL_PREFIX.len() + 8 + origin_key.len() + key.len());
    out.extend_from_slice(LOCAL_PREFIX);
    enc_str(&mut out, origin_key);
    enc_str(&mut out, key);
    out
}

/// Prefix shared by every local entry of one origin.
fn local_origin_prefix(origin_key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(LOCAL_PREFIX.len() + 4 + origin_key.len());
    out.extend_from_slice(LOCAL_PREFIX);
    enc_str(&mut out, origin_key);
    out
}

/// Decode a composite local key. Re-encoding defends against trailing or
/// otherwise non-canonical bytes.
fn decode_local_key(bytes: &[u8]) -> Option<(String, String)> {
    let rest = bytes.strip_prefix(LOCAL_PREFIX)?;
    let mut d = Dec::new(rest);
    let origin = d.str()?;
    let key = d.str()?;
    if encode_local_key(&origin, &key) == bytes {
        Some((origin, key))
    } else {
        None
    }
}

/// Wrap a value in a versioned, checksummed envelope.
fn encode_value(value: &str) -> Vec<u8> {
    VersionedEnvelope::new(WEB_STORAGE_FORMAT_VERSION, value.as_bytes().to_vec()).encode()
}

/// Decode and validate a value envelope; `None` means corrupt/unknown.
fn decode_value(bytes: &[u8]) -> Option<String> {
    let payload = VersionedEnvelope::decode_for_version(bytes, WEB_STORAGE_FORMAT_VERSION).ok()?;
    String::from_utf8(payload).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_key_round_trips_and_is_unambiguous() {
        let a = encode_local_key("https://a.example", "k");
        let b = encode_local_key("https://a", "examplek");
        assert_ne!(a, b);
        assert_eq!(
            decode_local_key(&a),
            Some(("https://a.example".into(), "k".into()))
        );
    }

    #[test]
    fn composite_key_rejects_trailing_bytes() {
        let mut a = encode_local_key("https://a.example", "k");
        a.push(0);
        assert_eq!(decode_local_key(&a), None);
    }

    #[test]
    fn value_envelope_round_trip_and_corruption() {
        let bytes = encode_value("hello");
        assert_eq!(decode_value(&bytes).as_deref(), Some("hello"));
        let mut bad = bytes.clone();
        bad[0] ^= 0xFF; // bad magic
        assert_eq!(decode_value(&bad), None);
    }
}
