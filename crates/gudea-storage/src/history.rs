//! Browsing history: visits with URL/title search, time windows, pagination.
//!
//! **Status: Implemented and tested.**
//!
//! Backed by any [`KvStore`] — the durable [`crate::kv::KvEngine`] for normal
//! profiles or [`crate::memory::MemoryKv`] for Private Browsing (same code,
//! no disk writes). Each visit is stored under key `v/{id_be}` with a
//! length-prefixed value (URL, title, timestamp).
//!
//! # Query semantics (documented exactly)
//!
//! * `visit` appends one entry; ids are monotonically increasing per store.
//! * Text match is a **case-insensitive substring** match against URL *or*
//!   title, using Unicode `to_lowercase` (simple case folding; full case
//!   folding / locale rules are **Planned**).
//! * Time window is **inclusive** on both ends (`start_ms..=end_ms`).
//! * Results are ordered **most-recent-first**: `timestamp_ms` descending,
//!   ties broken by id descending (newest visit first).
//! * Pagination applies after filtering and ordering: `offset` skips results,
//!   `limit` caps them. `delete_by_url` matches the URL **exactly**.
//! * Timestamps are Unix epoch milliseconds supplied by the caller; the
//!   store does no clock work of its own.

use std::io;
use std::path::Path;

use crate::codec::{Dec, enc_str, enc_u64};
use crate::kv::{KvEngine, KvStore};
use crate::memory::MemoryKv;

const PREFIX: &[u8] = b"v/";

/// One history visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// Stable per-store id (monotonically increasing).
    pub id: u64,
    /// Visited URL.
    pub url: String,
    /// Page title at visit time (may be empty).
    pub title: String,
    /// Visit time, Unix epoch milliseconds.
    pub timestamp_ms: u64,
}

/// Filter/order/pagination parameters for [`History::query`].
#[derive(Debug, Clone, Default)]
pub struct HistoryQuery {
    /// Case-insensitive substring matched against URL or title.
    pub text: Option<String>,
    /// Inclusive lower bound on `timestamp_ms`.
    pub start_ms: Option<u64>,
    /// Inclusive upper bound on `timestamp_ms`.
    pub end_ms: Option<u64>,
    /// Number of leading results to skip (applied after ordering).
    pub offset: usize,
    /// Maximum number of results to return (applied after `offset`).
    pub limit: Option<usize>,
}

/// History store over any [`KvStore`] engine.
pub struct History<S: KvStore> {
    store: S,
    next_id: u64,
}

impl<S: KvStore> History<S> {
    /// Wrap an existing engine, scanning it for the next free id.
    pub fn new(store: S) -> io::Result<Self> {
        let mut next_id = 1u64;
        for key in store.keys_with_prefix(PREFIX) {
            if let Some(id) = parse_id(&key) {
                next_id = next_id.max(id.saturating_add(1));
            }
        }
        Ok(History { store, next_id })
    }

    /// Record one visit; returns its id.
    pub fn visit(&mut self, url: &str, title: &str, timestamp_ms: u64) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let mut value = Vec::new();
        enc_str(&mut value, url);
        enc_str(&mut value, title);
        enc_u64(&mut value, timestamp_ms);
        self.store.put(&id_key(id), &value)?;
        Ok(id)
    }

    /// Run a query; see the module docs for exact semantics.
    pub fn query(&self, query: &HistoryQuery) -> Vec<Visit> {
        let needle = query.text.as_ref().map(|t| t.to_lowercase());
        let mut out: Vec<Visit> = self
            .store
            .keys_with_prefix(PREFIX)
            .iter()
            .filter_map(|k| {
                let id = parse_id(k)?;
                let v = self.store.get(k)?;
                decode_visit(id, &v)
            })
            .filter(|v| {
                if let Some(ts) = query.start_ms {
                    if v.timestamp_ms < ts {
                        return false;
                    }
                }
                if let Some(ts) = query.end_ms {
                    if v.timestamp_ms > ts {
                        return false;
                    }
                }
                if let Some(n) = &needle {
                    let url = v.url.to_lowercase();
                    let title = v.title.to_lowercase();
                    if !url.contains(n) && !title.contains(n) {
                        return false;
                    }
                }
                true
            })
            .collect();
        out.sort_by(|a, b| {
            b.timestamp_ms
                .cmp(&a.timestamp_ms)
                .then_with(|| b.id.cmp(&a.id))
        });
        out.into_iter()
            .skip(query.offset)
            .take(query.limit.unwrap_or(usize::MAX))
            .collect()
    }

    /// Number of stored visits (unfiltered).
    pub fn count(&self) -> usize {
        self.store.keys_with_prefix(PREFIX).len()
    }

    /// Delete every visit whose URL equals `url` exactly. Returns how many
    /// visits were removed.
    pub fn delete_by_url(&mut self, url: &str) -> io::Result<usize> {
        let mut removed = 0;
        for key in self.store.keys_with_prefix(PREFIX) {
            if let Some(v) = self.store.get(&key) {
                if let Some(visit) = parse_id(&key).and_then(|id| decode_visit(id, &v)) {
                    if visit.url == url {
                        self.store.delete(&key)?;
                        removed += 1;
                    }
                }
            }
        }
        Ok(removed)
    }

    /// Delete every visit with `start_ms <= timestamp_ms <= end_ms`
    /// (inclusive). Returns how many visits were removed.
    pub fn delete_range(&mut self, start_ms: u64, end_ms: u64) -> io::Result<usize> {
        let mut removed = 0;
        for key in self.store.keys_with_prefix(PREFIX) {
            if let Some(v) = self.store.get(&key) {
                if let Some(visit) = parse_id(&key).and_then(|id| decode_visit(id, &v)) {
                    if visit.timestamp_ms >= start_ms && visit.timestamp_ms <= end_ms {
                        self.store.delete(&key)?;
                        removed += 1;
                    }
                }
            }
        }
        Ok(removed)
    }

    /// Make all recorded visits durable (see [`KvStore::flush`]).
    pub fn flush(&mut self) -> io::Result<()> {
        self.store.flush()
    }

    /// Consume the store, returning the underlying engine.
    pub fn into_store(self) -> S {
        self.store
    }
}

impl History<KvEngine> {
    /// Open a durable history backed by the log file at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        History::new(KvEngine::open(path)?)
    }
}

impl History<MemoryKv> {
    /// Private-mode history: memory only, never touches the disk.
    pub fn private() -> io::Result<Self> {
        History::new(MemoryKv::new())
    }
}

fn id_key(id: u64) -> Vec<u8> {
    let mut key = PREFIX.to_vec();
    key.extend_from_slice(&id.to_be_bytes());
    key
}

fn parse_id(key: &[u8]) -> Option<u64> {
    if key.len() != PREFIX.len() + 8 {
        return None;
    }
    Some(u64::from_be_bytes(key[PREFIX.len()..].try_into().ok()?))
}

fn decode_visit(id: u64, value: &[u8]) -> Option<Visit> {
    let mut d = Dec::new(value);
    let url = d.str()?;
    let title = d.str()?;
    let timestamp_ms = d.u64()?;
    Some(Visit {
        id,
        url,
        title,
        timestamp_ms,
    })
}
