//! The download manager: deterministic state machine and persistence.

use std::io;
use std::path::Path;

use gudea_storage::{
    DownloadPhase, DownloadRecords, KvEngine, KvStore, MemoryKv, VersionedDownloadRecord,
};

use crate::clock::Clock;
use crate::filename::{allocate_filename, derive_filename};

/// Default upper bound on simultaneously `Active` downloads.
pub const DEFAULT_MAX_ACTIVE: usize = 3;

/// Bounded concurrency policy: at most `max_active` downloads may be in the
/// `Active` phase at once. `0` is valid and means "nothing activates".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ConcurrentPolicy {
    /// Maximum number of `Active` downloads.
    pub max_active: usize,
}

impl ConcurrentPolicy {
    /// A policy allowing at most `max_active` active downloads.
    pub fn new(max_active: usize) -> Self {
        ConcurrentPolicy { max_active }
    }
}

impl Default for ConcurrentPolicy {
    fn default() -> Self {
        ConcurrentPolicy::new(DEFAULT_MAX_ACTIVE)
    }
}

/// An inclusive byte range describing where a (re)started transfer should
/// request bytes from. `end == None` means "through the end of the resource".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ByteRange {
    /// First byte to request (inclusive) — equals bytes already present.
    pub start: u64,
    /// Last byte to request (inclusive), if the total size is known.
    pub end: Option<u64>,
}

impl ByteRange {
    /// Number of bytes in the range, when the total is known. `end` is
    /// inclusive, so a range `500..=999` has length 500.
    pub fn len(&self) -> Option<u64> {
        self.end
            .map(|e| e.saturating_sub(self.start).saturating_add(1))
    }

    /// `true` when the range is empty (nothing left to fetch).
    pub fn is_empty(&self) -> bool {
        self.end.map_or(false, |e| e < self.start)
    }

    /// A textual HTTP `Range` header value, e.g. `"bytes=500-999"`.
    pub fn as_header_value(&self) -> String {
        match self.end {
            Some(e) => format!("bytes={}-{}", self.start, e),
            None => format!("bytes={}-", self.start),
        }
    }
}

/// Typed failures from [`DownloadManager`] operations.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DownloadError {
    /// No record with this id exists.
    NotFound(u64),
    /// A record exists under this id but failed versioned decoding.
    Corrupt(u64),
    /// The requested transition is not legal from the current phase.
    InvalidTransition {
        /// Download id.
        id: u64,
        /// Current phase.
        from: DownloadPhase,
        /// Requested phase.
        to: DownloadPhase,
    },
    /// `tick` was called on a download that is not `Active`.
    NotActive(u64),
    /// Caller supplied contradictory size/offset data.
    InvalidInput(String),
    /// Persistence failed (message carried as a String so this stays `Eq`).
    Io(String),
}

impl From<io::Error> for DownloadError {
    fn from(e: io::Error) -> Self {
        DownloadError::Io(e.to_string())
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::NotFound(id) => write!(f, "download {} does not exist", id),
            DownloadError::Corrupt(id) => write!(f, "download {} has a corrupt record", id),
            DownloadError::InvalidTransition { id, from, to } => write!(
                f,
                "download {}: illegal transition {} -> {}",
                id,
                from.as_str(),
                to.as_str()
            ),
            DownloadError::NotActive(id) => write!(f, "download {} is not active", id),
            DownloadError::InvalidInput(msg) => write!(f, "invalid input: {}", msg),
            DownloadError::Io(msg) => write!(f, "storage error: {}", msg),
        }
    }
}

impl std::error::Error for DownloadError {}

/// Result of a successful [`DownloadManager::resume`] call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResumeOutcome {
    /// Resumed immediately into the `Active` phase.
    Active,
    /// All slots were taken, so the download was re-queued at `Queued`.
    Queued,
}

/// Manages downloads with a deterministic state machine and versioned
/// persistence.
///
/// * **No network**: the embedder performs the transfer and reports byte
///   counts through [`DownloadManager::tick`].
/// * **No wall clock**: every timestamp comes from the injected [`Clock`].
/// * **No UI / no virus scanning**: this is bookkeeping only.
///
/// The manager is generic over the [`KvStore`] engine (durable log or
/// memory-only private store) and the [`Clock`].
pub struct DownloadManager<S: KvStore, C: Clock> {
    records: DownloadRecords<S>,
    clock: C,
    policy: ConcurrentPolicy,
}

impl<S: KvStore, C: Clock> DownloadManager<S, C> {
    /// Wrap an existing record store with `clock` and `policy`. Existing
    /// records are loaded; ids continue from the highest stored id.
    pub fn new(store: S, clock: C, policy: ConcurrentPolicy) -> io::Result<Self> {
        Ok(DownloadManager {
            records: DownloadRecords::new(store)?,
            clock,
            policy,
        })
    }

    /// A snapshot of all records in ascending id order (corrupt ones skipped).
    pub fn list(&self) -> Vec<VersionedDownloadRecord> {
        self.records.all()
    }

    /// Records currently in `phase`, ascending id order.
    pub fn list_by_phase(&self, phase: DownloadPhase) -> Vec<VersionedDownloadRecord> {
        self.list()
            .into_iter()
            .filter(|r| r.phase == phase)
            .collect()
    }

    /// Number of stored records (including corrupt ones).
    pub fn record_count(&self) -> usize {
        self.records.count()
    }

    /// Number of `Active` downloads.
    pub fn active_count(&self) -> usize {
        self.list_by_phase(DownloadPhase::Active).len()
    }

    /// Number of `Queued` downloads.
    pub fn queued_count(&self) -> usize {
        self.list_by_phase(DownloadPhase::Queued).len()
    }

    /// Borrow the injected clock.
    pub fn clock(&self) -> &C {
        &self.clock
    }

    /// Current concurrency policy.
    pub fn policy(&self) -> &ConcurrentPolicy {
        &self.policy
    }

    /// Replace the concurrency policy and re-fill free slots immediately.
    pub fn set_policy(&mut self, policy: ConcurrentPolicy) -> Result<(), DownloadError> {
        self.policy = policy;
        self.pump()?;
        Ok(())
    }

    /// Fetch a record, distinguishing "missing" from "corrupt".
    pub fn require(&self, id: u64) -> Result<VersionedDownloadRecord, DownloadError> {
        if let Some(r) = self.records.get(id) {
            return Ok(r);
        }
        if self.records.raw(id).is_some() {
            return Err(DownloadError::Corrupt(id));
        }
        Err(DownloadError::NotFound(id))
    }

    /// Convenience `Option` accessor; `None` for missing or corrupt records.
    pub fn get(&self, id: u64) -> Option<VersionedDownloadRecord> {
        self.records.get(id)
    }

    /// Derive a safe, collision-free target filename without reserving it.
    pub fn allocate_target(&self, raw: &str) -> String {
        let desired = derive_filename(raw);
        let used: Vec<String> = self.list().into_iter().map(|r| r.target).collect();
        allocate_filename(&desired, &used)
    }

    /// Enqueue a new download in the `Queued` phase, then fill free slots.
    ///
    /// * `total_bytes`: expected size (`0` = unknown).
    /// * `start_offset`: bytes already present on disk (resume); `0` for a
    ///   fresh download. The first [`ByteRange`] starts here.
    ///
    /// The target filename is derived from `url` and made collision-free.
    pub fn enqueue(
        &mut self,
        url: &str,
        total_bytes: u64,
        start_offset: u64,
    ) -> Result<u64, DownloadError> {
        let target = self.allocate_target(url);
        self.insert(url, &target, total_bytes, start_offset)
    }

    /// As [`DownloadManager::enqueue`], but with an explicit target hint. The
    /// hint is still sanitized and collision-checked before being stored.
    pub fn enqueue_with_target(
        &mut self,
        url: &str,
        target_hint: &str,
        total_bytes: u64,
        start_offset: u64,
    ) -> Result<u64, DownloadError> {
        let desired = derive_filename(target_hint);
        let used: Vec<String> = self.list().into_iter().map(|r| r.target).collect();
        let target = allocate_filename(&desired, &used);
        self.insert(url, &target, total_bytes, start_offset)
    }

    /// Insert a record whose target is already final (sanitized and
    /// de-duplicated). Kept separate so collision suffixes are not
    /// re-sanitized a second time.
    fn insert(
        &mut self,
        url: &str,
        target: &str,
        total_bytes: u64,
        start_offset: u64,
    ) -> Result<u64, DownloadError> {
        if total_bytes > 0 && start_offset > total_bytes {
            return Err(DownloadError::InvalidInput(
                "start_offset exceeds total_bytes".to_string(),
            ));
        }
        let id = self.records.allocate_id();
        let now = self.clock.now_ms();
        let record = VersionedDownloadRecord {
            id,
            url: url.to_string(),
            target: target.to_string(),
            phase: DownloadPhase::Queued,
            total_bytes,
            received_bytes: start_offset,
            resume_from: start_offset,
            created_ms: now,
            updated_ms: now,
            last_tick_ms: now,
            speed_bps: 0,
        };
        self.records.put(&record)?;
        self.pump()?;
        Ok(id)
    }

    /// Promote `Queued` downloads into free `Active` slots, in ascending id
    /// order. Returns the number promoted.
    pub fn pump(&mut self) -> Result<usize, DownloadError> {
        let mut promoted = 0usize;
        let now = self.clock.now_ms();
        let queued: Vec<u64> = self
            .list_by_phase(DownloadPhase::Queued)
            .into_iter()
            .map(|r| r.id)
            .collect();
        for id in queued {
            if self.active_count() >= self.policy.max_active {
                break;
            }
            let mut r = self.require(id)?;
            if !r.phase.can_transition_to(DownloadPhase::Active) {
                continue;
            }
            r.phase = DownloadPhase::Active;
            r.resume_from = r.received_bytes;
            r.last_tick_ms = now; // don't count time spent queued as transfer time
            r.speed_bps = 0;
            r.updated_ms = now;
            self.records.put(&r)?;
            promoted += 1;
        }
        Ok(promoted)
    }

    /// Report the cumulative number of bytes received so far and recompute
    /// speed from the injected clock. Legal only while `Active`.
    ///
    /// `total_received` must not exceed `total_bytes` (when known) and must
    /// not decrease relative to the last report. When two ticks land in the
    /// same millisecond the previous speed is retained (no division by zero).
    pub fn tick(&mut self, id: u64, total_received: u64) -> Result<(), DownloadError> {
        let now = self.clock.now_ms();
        let mut r = self.require(id)?;
        if r.phase != DownloadPhase::Active {
            return Err(DownloadError::NotActive(id));
        }
        if r.total_bytes > 0 && total_received > r.total_bytes {
            return Err(DownloadError::InvalidInput(
                "received bytes exceed total_bytes".to_string(),
            ));
        }
        if total_received < r.received_bytes {
            return Err(DownloadError::InvalidInput(
                "received bytes decreased".to_string(),
            ));
        }

        let delta = total_received - r.received_bytes;
        let elapsed = now.saturating_sub(r.last_tick_ms);
        if elapsed > 0 {
            let bps = ((delta as u128) * 1000) / elapsed as u128;
            r.speed_bps = bps.min(u64::MAX as u128) as u64;
        }
        r.received_bytes = total_received;
        r.last_tick_ms = now;
        r.updated_ms = now;
        self.records.put(&r)?;
        Ok(())
    }

    /// Convenience wrapper: add `delta` bytes to the current cumulative count.
    pub fn tick_chunk(&mut self, id: u64, delta: u64) -> Result<(), DownloadError> {
        let current = self.require(id)?.received_bytes;
        self.tick(id, current.saturating_add(delta))
    }

    /// Pause an `Active` download. Byte progress is retained; the next
    /// [`ByteRange`] starts at `received_bytes`. Frees a concurrency slot.
    pub fn pause(&mut self, id: u64) -> Result<(), DownloadError> {
        self.transition(id, DownloadPhase::Paused)?;
        self.pump()?;
        Ok(())
    }

    /// Resume a `Paused` download.
    ///
    /// With a free slot it goes straight to `Active` (and its speed baseline
    /// is reset so the next `tick` measures only post-resume progress).
    /// With all slots full it is re-queued and will be activated by a later
    /// `pump`. Either way `received_bytes` is preserved for byte-range resume.
    pub fn resume(&mut self, id: u64) -> Result<ResumeOutcome, DownloadError> {
        let now = self.clock.now_ms();
        let mut r = self.require(id)?;
        if r.phase != DownloadPhase::Paused {
            return Err(DownloadError::InvalidTransition {
                id,
                from: r.phase,
                to: DownloadPhase::Active,
            });
        }
        let outcome = if self.active_count() < self.policy.max_active {
            r.phase = DownloadPhase::Active;
            r.resume_from = r.received_bytes;
            r.last_tick_ms = now;
            r.speed_bps = 0;
            ResumeOutcome::Active
        } else {
            r.phase = DownloadPhase::Queued;
            ResumeOutcome::Queued
        };
        r.updated_ms = now;
        self.records.put(&r)?;
        self.pump()?;
        Ok(outcome)
    }

    /// Cancel a `Queued`, `Active` or `Paused` download. Frees a slot.
    pub fn cancel(&mut self, id: u64) -> Result<(), DownloadError> {
        self.transition(id, DownloadPhase::Canceled)?;
        self.pump()?;
        Ok(())
    }

    /// Mark a download as failed. Frees a slot.
    pub fn fail(&mut self, id: u64) -> Result<(), DownloadError> {
        self.transition(id, DownloadPhase::Failed)?;
        self.pump()?;
        Ok(())
    }

    /// Mark an `Active` download as completed. Frees a slot.
    pub fn complete(&mut self, id: u64) -> Result<(), DownloadError> {
        self.transition(id, DownloadPhase::Completed)?;
        self.pump()?;
        Ok(())
    }

    /// Byte range to request for the next transfer segment of `id`.
    /// `start` is the number of bytes already present (resume offset).
    pub fn next_range(&self, id: u64) -> Result<ByteRange, DownloadError> {
        let r = self.require(id)?;
        Ok(ByteRange {
            start: r.resume_offset(),
            end: if r.total_bytes > 0 {
                Some(r.total_bytes.saturating_sub(1)) // inclusive end
            } else {
                None
            },
        })
    }

    /// Delete a record entirely (housekeeping). Returns whether it existed.
    pub fn remove(&mut self, id: u64) -> io::Result<bool> {
        self.records.remove(id)
    }

    /// Make all records durable.
    pub fn flush(&mut self) -> io::Result<()> {
        self.records.flush()
    }

    /// `true` when backed by a memory-only engine.
    pub fn is_private(&self) -> bool {
        self.records.is_private()
    }

    /// Consume the manager, returning the underlying store.
    pub fn into_store(self) -> S {
        self.records.into_store()
    }

    // ---- helpers --------------------------------------------------------

    fn transition(&mut self, id: u64, to: DownloadPhase) -> Result<(), DownloadError> {
        let now = self.clock.now_ms();
        let mut r = self.require(id)?;
        if !r.phase.can_transition_to(to) {
            return Err(DownloadError::InvalidTransition {
                id,
                from: r.phase,
                to,
            });
        }
        r.phase = to;
        r.updated_ms = now;
        self.records.put(&r)?;
        Ok(())
    }
}

impl<C: Clock> DownloadManager<KvEngine, C> {
    /// Durable manager backed by the KV log at `path`.
    pub fn open(path: impl AsRef<Path>, clock: C, policy: ConcurrentPolicy) -> io::Result<Self> {
        DownloadManager::new(KvEngine::open(path)?, clock, policy)
    }
}

impl<C: Clock> DownloadManager<MemoryKv, C> {
    /// Private-mode manager: memory only, never touches the disk.
    pub fn private(clock: C, policy: ConcurrentPolicy) -> io::Result<Self> {
        DownloadManager::new(MemoryKv::new(), clock, policy)
    }
}
