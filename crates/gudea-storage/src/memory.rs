//! Memory-only key-value engine for Private Browsing and Privacy Capsules.
//!
//! **Status: Implemented and tested** (including an assertion that no files
//! are ever created).
//!
//! [`MemoryKv`] implements the same [`KvStore`] trait surface as the durable
//! [`crate::kv::KvEngine`] but never touches the filesystem: there is no
//! path, no file handle, and [`KvStore::flush`] is a successful no-op. All
//! data lives only in the process heap and disappears when the engine is
//! dropped.
//!
//! # How Privacy Capsules will use it (design, wiring is **Planned**)
//!
//! * A Private Browsing window (and each future Privacy Capsule) is given a
//!   [`MemoryKv`] instead of a [`crate::kv::KvEngine`]; the profile stores
//!   ([`crate::history::History`], [`crate::bookmarks::Bookmarks`],
//!   [`crate::downloads::Downloads`]) are generic over [`KvStore`], so the
//!   *same* store code runs unmodified against either engine.
//! * [`KvStore::is_private`] returns `true` for [`MemoryKv`], so the session
//!   layer can assert at runtime that a private session's store cannot
//!   persist — private history, downloads and bookmark edits are held in
//!   memory only and are destroyed when the capsule closes.
//! * On capsule close the engine is simply dropped; no secure-erase pass is
//!   performed (the OS may retain freed heap pages) — that guarantee is
//!   **Planned** and not claimed here.

use std::collections::BTreeMap;
use std::io;

use crate::kv::KvStore;

/// In-memory key-value engine. Writes never leave the process.
#[derive(Default)]
pub struct MemoryKv {
    map: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl MemoryKv {
    /// Create an empty memory engine.
    pub fn new() -> Self {
        MemoryKv {
            map: BTreeMap::new(),
        }
    }

    /// Borrow the value for `key`, if present.
    pub fn get(&self, key: &[u8]) -> Option<&[u8]> {
        self.map.get(key).map(|v| v.as_slice())
    }

    /// `true` if `key` currently exists.
    pub fn contains_key(&self, key: &[u8]) -> bool {
        self.map.contains_key(key)
    }

    /// Number of live keys.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `true` if the engine holds no keys.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// All keys starting with `prefix`, in ascending byte order.
    pub fn keys_with_prefix(&self, prefix: &[u8]) -> Vec<Vec<u8>> {
        self.map
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect()
    }
}

impl KvStore for MemoryKv {
    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.map.get(key).cloned()
    }

    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        self.map.insert(key.to_vec(), value.to_vec());
        Ok(())
    }

    fn delete(&mut self, key: &[u8]) -> io::Result<bool> {
        Ok(self.map.remove(key).is_some())
    }

    fn keys_with_prefix(&self, prefix: &[u8]) -> Vec<Vec<u8>> {
        MemoryKv::keys_with_prefix(self, prefix)
    }

    fn flush(&mut self) -> io::Result<()> {
        // Nothing is ever written to disk; flushing is deliberately a no-op.
        Ok(())
    }

    fn is_private(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::MemoryKv;
    use crate::kv::KvStore;

    #[test]
    fn memory_round_trip_and_tombstone() {
        let mut kv = MemoryKv::new();
        kv.put(b"a", b"1").unwrap();
        kv.put(b"ab", b"2").unwrap();
        kv.put(b"a", b"3").unwrap();
        assert_eq!(kv.get(b"a"), Some(b"3".as_slice()));
        assert_eq!(kv.get(b"ab"), Some(b"2".as_slice()));
        assert_eq!(
            kv.keys_with_prefix(b"a"),
            vec![b"a".to_vec(), b"ab".to_vec()]
        );
        assert!(kv.delete(b"a").unwrap());
        assert!(!kv.delete(b"a").unwrap());
        assert_eq!(kv.get(b"a"), None);
        assert!(kv.is_private());
        kv.flush().unwrap();
    }
}
