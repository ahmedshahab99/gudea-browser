//! Download records: state machine, byte totals, listing and filtering.
//!
//! **Status: Implemented but not fully tested** (core transitions and
//! listings are covered; partial-download resume is **Planned**).
//!
//! Backed by any [`KvStore`] (durable log, or memory-only for private mode).
//! Each record lives under `d/{id_be}`.
//!
//! # State machine (documented)
//!
//! ```text
//! InProgress ──► Complete
//!      │  ├────► Cancelled
//!      │  └────► Failed
//! ```
//!
//! `complete`, `cancel` and `fail` are legal **only** from `InProgress`;
//! any other transition is rejected with `InvalidInput`. Terminal states do
//! not change afterwards. Byte totals are `total_bytes` (may be 0 while
//! unknown) and `received_bytes`; the store does not perform the actual
//! network transfer — it records state, that is its honest scope.

use std::io;
use std::path::Path;

use crate::codec::{enc_str, enc_u64, Dec};
use crate::kv::{KvEngine, KvStore};
use crate::memory::MemoryKv;

const PREFIX: &[u8] = b"d/";

/// Lifecycle state of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadState {
    /// Transfer is running.
    InProgress,
    /// Transfer finished successfully.
    Complete,
    /// Transfer was cancelled by the user or the browser.
    Cancelled,
    /// Transfer failed (network or file-system error).
    Failed,
}

impl DownloadState {
    fn to_u8(self) -> u8 {
        match self {
            DownloadState::InProgress => 0,
            DownloadState::Complete => 1,
            DownloadState::Cancelled => 2,
            DownloadState::Failed => 3,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(DownloadState::InProgress),
            1 => Some(DownloadState::Complete),
            2 => Some(DownloadState::Cancelled),
            3 => Some(DownloadState::Failed),
            _ => None,
        }
    }

    /// `true` for `Complete`/`Cancelled`/`Failed` — no further transitions.
    pub fn is_terminal(self) -> bool {
        self != DownloadState::InProgress
    }
}

/// One download record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRecord {
    /// Stable per-store id.
    pub id: u64,
    /// Source URL.
    pub url: String,
    /// Target file path (as planned by the download manager).
    pub target: String,
    /// Current state.
    pub state: DownloadState,
    /// Expected total bytes (0 while unknown).
    pub total_bytes: u64,
    /// Bytes received so far.
    pub received_bytes: u64,
    /// Start time, Unix epoch milliseconds.
    pub started_ms: u64,
    /// Time of the last state/progress change.
    pub updated_ms: u64,
}

/// Download record store over any [`KvStore`] engine.
pub struct Downloads<S: KvStore> {
    store: S,
    next_id: u64,
}

impl<S: KvStore> Downloads<S> {
    /// Wrap an existing engine, scanning it for the next free id.
    pub fn new(store: S) -> io::Result<Self> {
        let mut next_id = 1u64;
        for key in store.keys_with_prefix(PREFIX) {
            if let Some(id) = parse_id(&key) {
                next_id = next_id.max(id.saturating_add(1));
            }
        }
        Ok(Downloads { store, next_id })
    }

    /// Start a download (`InProgress`); returns its id.
    pub fn start(
        &mut self,
        url: &str,
        target: &str,
        total_bytes: u64,
        now_ms: u64,
    ) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let record = DownloadRecord {
            id,
            url: url.to_string(),
            target: target.to_string(),
            state: DownloadState::InProgress,
            total_bytes,
            received_bytes: 0,
            started_ms: now_ms,
            updated_ms: now_ms,
        };
        self.store.put(&id_key(id), &encode(&record))?;
        Ok(id)
    }

    /// Record download progress (allowed only while `InProgress`).
    pub fn progress(&mut self, id: u64, received_bytes: u64, now_ms: u64) -> io::Result<()> {
        let mut r = self.require(id)?;
        self.require_in_progress(&r)?;
        r.received_bytes = received_bytes;
        if r.total_bytes > 0 && received_bytes > r.total_bytes {
            return Err(invalid("received_bytes exceeds total_bytes"));
        }
        r.updated_ms = now_ms;
        self.store.put(&id_key(id), &encode(&r))
    }

    /// Set the expected total (allowed only while `InProgress`).
    pub fn set_total(&mut self, id: u64, total_bytes: u64, now_ms: u64) -> io::Result<()> {
        let mut r = self.require(id)?;
        self.require_in_progress(&r)?;
        r.total_bytes = total_bytes;
        r.updated_ms = now_ms;
        self.store.put(&id_key(id), &encode(&r))
    }

    /// Transition `InProgress` -> `Complete`.
    pub fn complete(&mut self, id: u64, now_ms: u64) -> io::Result<()> {
        self.transition(id, DownloadState::Complete, now_ms)
    }

    /// Transition `InProgress` -> `Cancelled`.
    pub fn cancel(&mut self, id: u64, now_ms: u64) -> io::Result<()> {
        self.transition(id, DownloadState::Cancelled, now_ms)
    }

    /// Transition `InProgress` -> `Failed`.
    pub fn fail(&mut self, id: u64, now_ms: u64) -> io::Result<()> {
        self.transition(id, DownloadState::Failed, now_ms)
    }

    fn transition(&mut self, id: u64, to: DownloadState, now_ms: u64) -> io::Result<()> {
        let mut r = self.require(id)?;
        self.require_in_progress(&r)?;
        r.state = to;
        r.updated_ms = now_ms;
        self.store.put(&id_key(id), &encode(&r))
    }

    fn require(&self, id: u64) -> io::Result<DownloadRecord> {
        self.store
            .get(&id_key(id))
            .and_then(|v| decode(id, &v))
            .ok_or_else(|| invalid("download does not exist"))
    }

    fn require_in_progress(&self, r: &DownloadRecord) -> io::Result<()> {
        if r.state.is_terminal() {
            Err(invalid("download already reached a terminal state"))
        } else {
            Ok(())
        }
    }

    /// Look up one record.
    pub fn get(&self, id: u64) -> Option<DownloadRecord> {
        self.store.get(&id_key(id)).and_then(|v| decode(id, &v))
    }

    /// All records, most recently started first (ties: higher id first).
    pub fn list(&self) -> Vec<DownloadRecord> {
        let mut out = self.all();
        out.sort_by(|a, b| {
            b.started_ms
                .cmp(&a.started_ms)
                .then_with(|| b.id.cmp(&a.id))
        });
        out
    }

    /// Records in exactly `state`, most recently started first.
    pub fn list_by_state(&self, state: DownloadState) -> Vec<DownloadRecord> {
        self.list()
            .into_iter()
            .filter(|r| r.state == state)
            .collect()
    }

    /// Records whose `started_ms` falls in `start_ms..=end_ms` (inclusive),
    /// most recently started first.
    pub fn list_by_time(&self, start_ms: u64, end_ms: u64) -> Vec<DownloadRecord> {
        self.list()
            .into_iter()
            .filter(|r| r.started_ms >= start_ms && r.started_ms <= end_ms)
            .collect()
    }

    /// Number of records.
    pub fn count(&self) -> usize {
        self.store.keys_with_prefix(PREFIX).len()
    }

    /// Make all records durable (see [`KvStore::flush`]).
    pub fn flush(&mut self) -> io::Result<()> {
        self.store.flush()
    }

    /// Consume the store, returning the underlying engine.
    pub fn into_store(self) -> S {
        self.store
    }

    fn all(&self) -> Vec<DownloadRecord> {
        self.store
            .keys_with_prefix(PREFIX)
            .iter()
            .filter_map(|k| {
                let id = parse_id(k)?;
                self.store.get(k).and_then(|v| decode(id, &v))
            })
            .collect()
    }
}

impl Downloads<KvEngine> {
    /// Durable download store backed by the log file at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Downloads::new(KvEngine::open(path)?)
    }
}

impl Downloads<MemoryKv> {
    /// Private-mode download records: memory only, never touches the disk.
    pub fn private() -> io::Result<Self> {
        Downloads::new(MemoryKv::new())
    }
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_string())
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

fn encode(r: &DownloadRecord) -> Vec<u8> {
    let mut v = Vec::new();
    enc_str(&mut v, &r.url);
    enc_str(&mut v, &r.target);
    v.push(r.state.to_u8());
    enc_u64(&mut v, r.total_bytes);
    enc_u64(&mut v, r.received_bytes);
    enc_u64(&mut v, r.started_ms);
    enc_u64(&mut v, r.updated_ms);
    v
}

fn decode(id: u64, value: &[u8]) -> Option<DownloadRecord> {
    let mut d = Dec::new(value);
    let url = d.str()?;
    let target = d.str()?;
    let state = DownloadState::from_u8(d.u8()?)?;
    let total_bytes = d.u64()?;
    let received_bytes = d.u64()?;
    let started_ms = d.u64()?;
    let updated_ms = d.u64()?;
    Some(DownloadRecord {
        id,
        url,
        target,
        state,
        total_bytes,
        received_bytes,
        started_ms,
        updated_ms,
    })
}
