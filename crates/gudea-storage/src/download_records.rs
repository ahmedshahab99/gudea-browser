//! Versioned, corruption-tolerant download records for the download manager.
//!
//! **Status: Implemented and tested.**
//!
//! This module is the *persistence* counterpart of the download manager in
//! `gudea-downloads`. It stores a richer record than the older [`crate::downloads`]
//! store (which keeps a minimal `InProgress` → terminal state machine): here a
//! record carries the full `Queued → Active → Paused → Completed/Failed/Canceled`
//! phase set, byte-range resume information and caller-injected timing/speed.
//!
//! Every value is wrapped in a [`VersionedEnvelope`] at [`DOWNLOAD_RECORD_VERSION`],
//! so a torn write, a foreign payload, or a future format version yields a
//! typed [`DownloadRecordError`] instead of a mis-decoded record or a panic.
//! Records live under `dr/{id_be}` in any [`KvStore`], deliberately distinct
//! from the `d/{id_be}` namespace of [`crate::downloads`].
//!
//! This module stores *bookkeeping only*. It performs no network transfer,
//! touches no target files, reads no clock, and is not virus scanning — those
//! are the embedder's responsibility.

use std::io;
use std::path::Path;

use crate::codec::{enc_str, enc_u64, Dec};
use crate::kv::{KvEngine, KvStore};
use crate::memory::MemoryKv;
use crate::versioned::{EnvelopeError, VersionedEnvelope};

const PREFIX: &[u8] = b"dr/";

/// Version written into every download-record envelope.
pub const DOWNLOAD_RECORD_VERSION: u32 = 1;

/// Lifecycle phase of a managed download.
///
/// Legal transitions (enforced by [`DownloadPhase::can_transition_to`]):
///
/// ```text
/// Queued ──► Active ──► Completed
///              │  ├────► Failed
///              │  ├────► Canceled
///              │  └────► Paused ──► Active   (resume)
///   │          │            └─────► Queued   (re-queue when busy)
///   ├──────────┼──────────────────► Canceled
///   └──────────┴──────────────────► Failed
/// ```
///
/// `Completed`, `Failed` and `Canceled` are terminal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DownloadPhase {
    /// Accepted but not yet transferred (waiting for a concurrency slot).
    Queued,
    /// Transfer is running.
    Active,
    /// Paused; may be resumed from `received_bytes`.
    Paused,
    /// Finished successfully.
    Completed,
    /// Failed (network or file-system error reported by the embedder).
    Failed,
    /// Canceled by the user or the browser.
    Canceled,
}

impl DownloadPhase {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            DownloadPhase::Queued => "queued",
            DownloadPhase::Active => "active",
            DownloadPhase::Paused => "paused",
            DownloadPhase::Completed => "completed",
            DownloadPhase::Failed => "failed",
            DownloadPhase::Canceled => "canceled",
        }
    }

    /// `true` for `Completed`/`Failed`/`Canceled` — no further transitions.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            DownloadPhase::Completed | DownloadPhase::Failed | DownloadPhase::Canceled
        )
    }

    /// Whether the `self → next` transition is legal under the state machine.
    pub fn can_transition_to(self, next: DownloadPhase) -> bool {
        if self.is_terminal() {
            return false;
        }
        match self {
            DownloadPhase::Queued => matches!(
                next,
                DownloadPhase::Active | DownloadPhase::Canceled | DownloadPhase::Failed
            ),
            DownloadPhase::Active => matches!(
                next,
                DownloadPhase::Paused
                    | DownloadPhase::Completed
                    | DownloadPhase::Failed
                    | DownloadPhase::Canceled
            ),
            DownloadPhase::Paused => matches!(
                next,
                DownloadPhase::Active
                    | DownloadPhase::Queued
                    | DownloadPhase::Failed
                    | DownloadPhase::Canceled
            ),
            DownloadPhase::Completed | DownloadPhase::Failed | DownloadPhase::Canceled => false,
        }
    }

    fn tag(self) -> u8 {
        match self {
            DownloadPhase::Queued => 0,
            DownloadPhase::Active => 1,
            DownloadPhase::Paused => 2,
            DownloadPhase::Completed => 3,
            DownloadPhase::Failed => 4,
            DownloadPhase::Canceled => 5,
        }
    }

    fn from_tag(tag: u8) -> Option<Self> {
        Some(match tag {
            0 => DownloadPhase::Queued,
            1 => DownloadPhase::Active,
            2 => DownloadPhase::Paused,
            3 => DownloadPhase::Completed,
            4 => DownloadPhase::Failed,
            5 => DownloadPhase::Canceled,
            _ => return None,
        })
    }
}

/// A versioned download record.
///
/// All times are caller-injected Unix-epoch milliseconds; this crate never
/// reads a wall clock. `speed_bps` is bytes-per-second computed by the manager
/// from injected timestamps and byte counts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VersionedDownloadRecord {
    /// Stable per-store id (monotonic, never reused by the manager).
    pub id: u64,
    /// Source URL.
    pub url: String,
    /// Sanitized, collision-free target filename (no directory component).
    pub target: String,
    /// Current lifecycle phase.
    pub phase: DownloadPhase,
    /// Expected total size in bytes (`0` while unknown).
    pub total_bytes: u64,
    /// Bytes transferred/present so far; also the offset a resume starts from.
    pub received_bytes: u64,
    /// Offset at which the current transfer segment was (re)started.
    pub resume_from: u64,
    /// Creation time, injected by the caller.
    pub created_ms: u64,
    /// Time of the last state/progress change, injected by the caller.
    pub updated_ms: u64,
    /// Timestamp of the last `tick`, injected by the caller (speed baseline).
    pub last_tick_ms: u64,
    /// Last computed speed in bytes per second (`0` until two ticks).
    pub speed_bps: u64,
}

impl VersionedDownloadRecord {
    /// `true` when the phase is terminal.
    pub fn is_terminal(&self) -> bool {
        self.phase.is_terminal()
    }

    /// Whole percent complete (`0..=100`); `0` when the total is unknown.
    pub fn progress_percent(&self) -> u64 {
        if self.total_bytes == 0 {
            return 0;
        }
        let pct = (self.received_bytes as u128 * 100) / self.total_bytes as u128;
        pct.min(100) as u64
    }

    /// Byte offset a resume/Range request should start from.
    pub fn resume_offset(&self) -> u64 {
        self.received_bytes
    }

    /// Bytes still missing (`0` when the total is unknown or already reached).
    pub fn remaining_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.received_bytes)
    }
}

/// Typed failures from [`decode_record`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DownloadRecordError {
    /// The versioned envelope framing was invalid or unsupported.
    Envelope(EnvelopeError),
    /// The framed payload was malformed (bad field, bad phase tag, or trailing
    /// bytes).
    Malformed,
}

impl From<EnvelopeError> for DownloadRecordError {
    fn from(e: EnvelopeError) -> Self {
        DownloadRecordError::Envelope(e)
    }
}

impl std::fmt::Display for DownloadRecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadRecordError::Envelope(e) => {
                write!(f, "invalid download record envelope: {}", e)
            }
            DownloadRecordError::Malformed => write!(f, "malformed download record payload"),
        }
    }
}

impl std::error::Error for DownloadRecordError {}

/// Encode a record as a versioned, checksummed byte blob suitable for a
/// [`KvStore`] value.
pub fn encode_record(r: &VersionedDownloadRecord) -> Vec<u8> {
    let mut p = Vec::new();
    enc_u64(&mut p, r.id);
    enc_str(&mut p, &r.url);
    enc_str(&mut p, &r.target);
    p.push(r.phase.tag());
    enc_u64(&mut p, r.total_bytes);
    enc_u64(&mut p, r.received_bytes);
    enc_u64(&mut p, r.resume_from);
    enc_u64(&mut p, r.created_ms);
    enc_u64(&mut p, r.updated_ms);
    enc_u64(&mut p, r.last_tick_ms);
    enc_u64(&mut p, r.speed_bps);
    VersionedEnvelope::new(DOWNLOAD_RECORD_VERSION, p).encode()
}

/// Decode a record produced by [`encode_record`], rejecting corruption and
/// unknown versions with a typed error (never a panic).
pub fn decode_record(bytes: &[u8]) -> Result<VersionedDownloadRecord, DownloadRecordError> {
    let payload = VersionedEnvelope::decode_for_version(bytes, DOWNLOAD_RECORD_VERSION)?;
    let mut d = Dec::new(&payload);
    let id = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let url = d.str().ok_or(DownloadRecordError::Malformed)?;
    let target = d.str().ok_or(DownloadRecordError::Malformed)?;
    let phase = DownloadPhase::from_tag(d.u8().ok_or(DownloadRecordError::Malformed)?)
        .ok_or(DownloadRecordError::Malformed)?;
    let total_bytes = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let received_bytes = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let resume_from = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let created_ms = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let updated_ms = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let last_tick_ms = d.u64().ok_or(DownloadRecordError::Malformed)?;
    let speed_bps = d.u64().ok_or(DownloadRecordError::Malformed)?;
    if d.u8().is_some() {
        return Err(DownloadRecordError::Malformed); // trailing bytes
    }
    Ok(VersionedDownloadRecord {
        id,
        url,
        target,
        phase,
        total_bytes,
        received_bytes,
        resume_from,
        created_ms,
        updated_ms,
        last_tick_ms,
        speed_bps,
    })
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

/// A store of [`VersionedDownloadRecord`]s over any [`KvStore`] engine.
pub struct DownloadRecords<S: KvStore> {
    store: S,
    next_id: u64,
}

impl<S: KvStore> DownloadRecords<S> {
    /// Wrap an existing engine, scanning it for the next free id. Corrupt
    /// values are skipped rather than panicking.
    pub fn new(store: S) -> io::Result<Self> {
        let mut next_id = 1u64;
        for key in store.keys_with_prefix(PREFIX) {
            if let Some(id) = parse_id(&key) {
                next_id = next_id.max(id.saturating_add(1));
            }
        }
        Ok(DownloadRecords { store, next_id })
    }

    /// Persist (insert or replace) a record under its id.
    pub fn put(&mut self, r: &VersionedDownloadRecord) -> io::Result<()> {
        self.next_id = self.next_id.max(r.id.saturating_add(1));
        self.store.put(&id_key(r.id), &encode_record(r))
    }

    /// Fetch a record by id; `None` if missing or corrupt.
    pub fn get(&self, id: u64) -> Option<VersionedDownloadRecord> {
        self.store
            .get(&id_key(id))
            .and_then(|v| decode_record(&v).ok())
    }

    /// Return the raw stored bytes for `id` (used to test corruption handling).
    pub fn raw(&self, id: u64) -> Option<Vec<u8>> {
        self.store.get(&id_key(id))
    }

    /// Overwrite raw bytes for `id` (test/inspection hook for torn writes).
    pub fn put_raw(&mut self, id: u64, bytes: &[u8]) -> io::Result<()> {
        self.store.put(&id_key(id), bytes)
    }

    /// Remove a record; returns `Ok(true)` if it existed.
    pub fn remove(&mut self, id: u64) -> io::Result<bool> {
        self.store.delete(&id_key(id))
    }

    /// All readable records in ascending id order (corrupt ones skipped).
    pub fn all(&self) -> Vec<VersionedDownloadRecord> {
        let mut out: Vec<VersionedDownloadRecord> = self
            .store
            .keys_with_prefix(PREFIX)
            .iter()
            .filter_map(|k| parse_id(k).and_then(|id| self.get(id)))
            .collect();
        out.sort_by_key(|r| r.id);
        out
    }

    /// Number of stored keys (including any corrupt ones).
    pub fn count(&self) -> usize {
        self.store.keys_with_prefix(PREFIX).len()
    }

    /// Next id this store will hand out.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Allocate and return a fresh id.
    pub fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Make all records durable.
    pub fn flush(&mut self) -> io::Result<()> {
        self.store.flush()
    }

    /// `true` when backed by a memory-only engine.
    pub fn is_private(&self) -> bool {
        self.store.is_private()
    }

    /// Consume the store, returning the underlying engine.
    pub fn into_store(self) -> S {
        self.store
    }
}

impl DownloadRecords<KvEngine> {
    /// Durable record store backed by the log file at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        DownloadRecords::new(KvEngine::open(path)?)
    }
}

impl DownloadRecords<MemoryKv> {
    /// Private-mode record store: memory only, never touches the disk.
    pub fn private() -> io::Result<Self> {
        DownloadRecords::new(MemoryKv::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: u64) -> VersionedDownloadRecord {
        VersionedDownloadRecord {
            id,
            url: "https://example.org/a.bin".to_string(),
            target: "a.bin".to_string(),
            phase: DownloadPhase::Paused,
            total_bytes: 1000,
            received_bytes: 250,
            resume_from: 100,
            created_ms: 10,
            updated_ms: 20,
            last_tick_ms: 20,
            speed_bps: 5_000,
        }
    }

    #[test]
    fn record_round_trip() {
        let bytes = encode_record(&sample(7));
        assert_eq!(decode_record(&bytes).unwrap(), sample(7));
    }

    #[test]
    fn version_is_embedded() {
        let bytes = encode_record(&sample(1));
        let env = VersionedEnvelope::decode(&bytes).unwrap();
        assert_eq!(env.version, DOWNLOAD_RECORD_VERSION);
    }

    #[test]
    fn corrupted_payload_is_typed_error() {
        let mut bytes = encode_record(&sample(1));
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        assert_eq!(
            decode_record(&bytes),
            Err(DownloadRecordError::Envelope(EnvelopeError::BadChecksum))
        );
    }

    #[test]
    fn unsupported_version_is_typed_error() {
        let bytes = VersionedEnvelope::new(DOWNLOAD_RECORD_VERSION + 1, vec![0]).encode();
        assert_eq!(
            decode_record(&bytes),
            Err(DownloadRecordError::Envelope(
                EnvelopeError::UnsupportedVersion(DOWNLOAD_RECORD_VERSION + 1)
            ))
        );
    }

    #[test]
    fn all_phases_round_trip() {
        for phase in [
            DownloadPhase::Queued,
            DownloadPhase::Active,
            DownloadPhase::Paused,
            DownloadPhase::Completed,
            DownloadPhase::Failed,
            DownloadPhase::Canceled,
        ] {
            let mut r = sample(1);
            r.phase = phase;
            assert_eq!(decode_record(&encode_record(&r)).unwrap().phase, phase);
        }
    }

    #[test]
    fn transition_table_is_exact() {
        use DownloadPhase::*;
        assert!(Queued.can_transition_to(Active));
        assert!(Queued.can_transition_to(Canceled));
        assert!(!Queued.can_transition_to(Completed));
        assert!(Active.can_transition_to(Paused));
        assert!(Paused.can_transition_to(Active));
        assert!(Paused.can_transition_to(Queued));
        assert!(!Completed.can_transition_to(Active));
        assert!(!Failed.can_transition_to(Active));
        assert!(!Canceled.can_transition_to(Active));
    }
}
