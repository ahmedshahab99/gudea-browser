//! # gudea-downloads
//!
//! GUDEA's download manager: a deterministic lifecycle
//! (`Queued → Active → Paused → Completed/Failed/Canceled`), byte-range
//! resume, safe filename derivation with collision handling, a bounded
//! concurrent-download policy, and versioned persistence through
//! `gudea-storage`'s key-value engine.
//!
//! Everything is **first-party Rust, `std` only** — no third-party
//! dependencies and no `unsafe` code (`#![forbid(unsafe_code)]`).
//!
//! ## Honest scope (non-goals)
//!
//! * **No real network transfer.** The embedder performs the I/O and reports
//!   cumulative byte counts through [`DownloadManager::tick`].
//! * **No wall-clock reads.** Every timestamp and speed calculation comes
//!   from the caller-injected [`Clock`]; [`ManualClock`] is provided for
//!   deterministic tests.
//! * **No UI.** There is no rendering here; a downloads-tab *model* lives in
//!   `gudea-tabs`.
//! * **No virus scanning / file writes.** The manager stores a target
//!   *filename*; creating or scanning the file is the embedder's job.
//! * **No filesystem side effects from filename derivation** — it is pure
//!   string work.
//!
//! ## Persistence
//!
//! Records are stored through
//! [`gudea_storage::DownloadRecords`] under `dr/{id}`, each wrapped in a
//! versioned, FNV-checked envelope at
//! [`gudea_storage::DOWNLOAD_RECORD_VERSION`]. Corrupt records become a typed
//! [`DownloadError::Corrupt`] rather than a panic or a silent mis-decode.
//!
//! ## Modules
//!
//! * [`clock`] — injectable [`Clock`] and [`ManualClock`].
//! * [`filename`] — [`derive_filename`] / [`allocate_filename`] and
//!   [`MAX_FILENAME_LEN`].
//! * [`manager`] — [`DownloadManager`], [`ConcurrentPolicy`], [`ByteRange`],
//!   [`DownloadError`], [`ResumeOutcome`].

#![forbid(unsafe_code)]

pub mod clock;
pub mod filename;
pub mod manager;

pub use clock::{Clock, ManualClock};
pub use filename::{allocate_filename, derive_filename, MAX_FILENAME_LEN};
pub use gudea_storage::{DownloadPhase, VersionedDownloadRecord, DOWNLOAD_RECORD_VERSION};
pub use manager::{
    ByteRange, ConcurrentPolicy, DownloadError, DownloadManager, ResumeOutcome, DEFAULT_MAX_ACTIVE,
};
