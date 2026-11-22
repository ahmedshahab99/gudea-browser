//! # gudea-storage
//!
//! GUDEA's storage subsystem: a crash-safe on-disk key-value engine and the
//! profile stores built on it (history, bookmarks, downloads), plus a
//! memory-only engine for Private Browsing / Privacy Capsules, plus an
//! encrypted password-manager store ([`credentials`]). Storage logic is
//! **first-party Rust with `#![forbid(unsafe_code)]`**; the only third-party
//! crates are the two approved RustCrypto infrastructure dependencies used by
//! [`credentials`] (`chacha20poly1305`, `sha2`; see `documentation/dependencies.md`
//! §3). All other modules remain `std`-only.
//!
//! See `documentation/status.md` for the authoritative workspace status;
//! labels below follow its vocabulary (*Implemented and tested* /
//! *Implemented but not fully tested* / *Partially implemented* / *Planned* /
//! *Blocked*).
//!
//! ## Modules
//!
//! * [`kv`] — append-only, length-prefixed record log with per-record
//!   FNV-1a integrity, in-memory index rebuilt on open, torn-tail recovery,
//!   tombstone deletes, and compaction via temp + `rename`. **Status:
//!   Implemented and tested.**
//! * [`checksum`] — std-only FNV-1a (32-bit) integrity checksum. **Status:
//!   Implemented and tested.**
//! * [`codec`] — defensive length-prefixed binary codec for store values.
//!   **Status: Implemented and tested.**
//! * [`versioned`] — versioned, FNV-checked value envelopes with defensive
//!   decoding, for payloads stored in a [`kv::KvStore`].
//!   **Status: Implemented and tested.**
//! * [`memory`] — memory-only [`kv::KvStore`] engine for private mode.
//!   **Status: Implemented and tested.**
//! * [`history`] — visits (URL, title, timestamp) with case-insensitive
//!   substring search, inclusive time windows, most-recent-first ordering,
//!   pagination, and deletion by URL / range. **Status: Implemented and
//!   tested.**
//! * [`bookmarks`] — folder/bookmark tree with add, move (subtree move with
//!   cycle rejection), rename, delete (subtree), flatten and title query,
//!   stable sibling ordering. **Status: Implemented and tested.**
//! * [`downloads`] — download records with a documented state machine
//!   (`InProgress` → `Complete`/`Cancelled`/`Failed`), byte totals and
//!   listing by state/time. **Status: Implemented but not fully tested**
//!   (resume of partial downloads is **Planned**).
//! * [`download_records`] — **versioned**, corruption-tolerant download
//!   records for the richer `gudea-downloads` state machine
//!   (`Queued → Active → Paused → Completed/Failed/Canceled`), with byte-range
//!   resume fields and caller-injected timing. **Status: Implemented and
//!   tested.**
//! * [`webstorage`] — the Rust backend for `localStorage`/`sessionStorage`:
//!   origin-scoped compartments, deterministic key order, per-compartment
//!   byte quota, versioned persistence of `local`, memory-only `session`.
//!   **Status: Implemented and tested.** (The browser-side JavaScript binding
//!   is **Planned** and not part of this crate.)
//! * [`credentials`] — password-manager store with real ChaCha20-Poly1305
//!   authenticated encryption at rest, caller-supplied 32-byte key and
//!   per-record nonce, AAD binding origin+username, typed tamper rejection,
//!   deny-by-default origin-exact capability gating, and key providers
//!   ([`credentials::InMemoryKey`] for tests, [`credentials::FileKey`] for a
//!   32-byte file with strict Unix permissions). **Status: Implemented and
//!   tested.** **No OS keychain is used** (integration is **Planned**).
//!
//! ## Coverage
//!
//! ### Implemented and tested
//!
//! * KV round-trip (put/get/delete, overwrite, prefix listing with stable
//!   ascending key order), persistence across reopen.
//! * Crash model: recovery discards torn/truncated tail records (simulated
//!   by appending a half record and by appending a record with a bad
//!   checksum), keeps all intact data, and truncates the log; documented in
//!   [`kv`] module docs.
//! * Compaction rewrites live records to a fresh file and swaps via
//!   `std::fs::rename`, preserving live data and dropping tombstones.
//! * Tombstone deletes survive reopen.
//! * History: visit/query ordering (most-recent-first), case-insensitive
//!   substring match on URL and title, inclusive time-window filtering,
//!   offset/limit pagination, count, delete-by-URL (exact), delete-range.
//! * Bookmarks: tree construction, stable sibling ordering, rename, subtree
//!   delete, subtree move, cycle rejection (into self and into descendant),
//!   flatten order, case-insensitive title query, persistence across reopen.
//! * Downloads: creation, progress/total updates, all three terminal
//!   transitions, rejection of transitions out of terminal states, listing
//!   by state and by inclusive time window.
//! * Private mode: the memory engine performs **no filesystem writes**
//!   (asserted against a scratch directory) and reports
//!   [`kv::KvStore::is_private`] == `true`.
//!
//! ### Implemented but not fully tested
//!
//! * [`downloads`]: no integration with a real network stack yet; records
//!   are driven by explicit calls from the download manager.
//!
//! ### Planned (not implemented, never faked)
//!
//! * Multi-record transactions / write-ahead atomic batches (today:
//!   per-record atomicity only).
//! * Automatic compaction policy (today: [`kv::KvEngine::compact`] is
//!   explicit).
//! * Concurrent access from multiple threads/processes (today: one owner at
//!   a time; no file locking).
//! * **OS keychain / credential vault integration for [`credentials`]** —
//!   today keys come from a caller-supplied buffer or a raw 32-byte file
//!   ([`credentials::FileKey`]); no OS keystore is contacted. This is
//!   **Planned**, not implemented.
//! * Secure memory wiping / auto-lock for [`credentials`] keys and plaintext.
//! * Full Unicode case folding for search (today: `to_lowercase`).
//! * Resume of interrupted downloads.
//! * Privacy Capsule wiring: this crate provides the memory engine and the
//!   [`kv::KvStore`] trait surface; the session layer integration is
//!   **Planned** (see [`memory`] docs).
//!
//! ### Known documented limitations
//!
//! * Directory fsync after compaction's rename is best-effort and is a no-op
//!   on Windows (opening a directory handle is not supported there).
//! * Recovery truncation uses a second write-capable file handle because
//!   Windows denies `set_len` on an append-only handle (verified behaviour).
//! * Values are held in memory (profile-scale data), as documented in [`kv`].
//!
//! ## Durability summary
//!
//! `put`/`delete` reach the OS immediately (process-crash safe); a machine
//! crash can lose records not yet passed through
//! [`kv::KvEngine::flush`]/[`kv::KvEngine::commit`], which call `fsync`.
//! Compaction is atomic via temp + rename.

#![forbid(unsafe_code)]

pub mod bookmarks;
pub mod checksum;
pub mod codec;
pub mod credentials;
pub mod download_records;
pub mod downloads;
pub mod history;
pub mod kv;
pub mod memory;
pub mod versioned;
pub mod webstorage;

pub use bookmarks::{Bookmarks, Node, NodeKind};
pub use credentials::{
    Credential, CredentialError, CredentialStore, FileKey, InMemoryKey, KeyProvider,
    KeyProviderError, CREDENTIAL_FORMAT_VERSION, KEY_LEN, NONCE_LEN, TAG_LEN,
};
pub use download_records::{
    decode_record, encode_record, DownloadPhase, DownloadRecordError, DownloadRecords,
    VersionedDownloadRecord, DOWNLOAD_RECORD_VERSION,
};
pub use downloads::{DownloadRecord, DownloadState, Downloads};
pub use history::{History, HistoryQuery, Visit};
pub use kv::{KvEngine, KvStore};
pub use memory::MemoryKv;
pub use versioned::{EnvelopeError, VersionedEnvelope, VERSIONED_MAGIC};
pub use webstorage::{StorageArea, WebStorage, WebStorageError, WEB_STORAGE_FORMAT_VERSION};
