//! # gudea-sync
//!
//! A small, deterministic, **in-process** data model for offline-first sync:
//! a versioned [`ChangeJournal`], a documented [`reconcile`] function, and a
//! [`SyncEngine`] whose only I/O goes through an injected [`Transport`].
//!
//! All first-party Rust using **`std` only**, with `#![forbid(unsafe_code)]`
//! and no third-party dependencies.
//!
//! ## Honest scope (read this first)
//!
//! * **No data leaves the process on its own.** This crate never opens a
//!   socket, reads a file, or touches the network. [`Transport`] is a trait;
//!   the only implementations in this crate are test doubles that keep data
//!   in memory. A real transport must be supplied by an embedding crate.
//! * **No cryptography is implemented here.** [`Encryptor`] is an injected
//!   trait. [`PlaintextEncryptor`] is the identity function and is explicitly
//!   **NOT SECURE** — it provides zero confidentiality and exists only so the
//!   interface can be exercised in tests. Supply a real encryptor elsewhere
//!   if confidentiality is actually required.
//! * **No authentication, no server, no persistence, no dedup across
//!   processes.** Capability checks on journal reads live in the
//!   `gudea-extensions` crate, not here.
//!
//! ## Modules
//!
//! * [`journal`] — [`Clock`]/[`ManualClock`], [`ChangeRecord`],
//!   [`ChangeJournal`] and the non-sensitive [`JournalEntryView`].
//! * [`reconcile`] — [`ConflictPolicy`], [`MergeOutcome`], [`Conflict`] and
//!   the [`reconcile`] function.
//! * [`engine`] — [`SyncState`], [`Transport`], [`SyncEngine`], and the
//!   [`Encryptor`] trait with the insecure [`PlaintextEncryptor`].

#![forbid(unsafe_code)]

pub mod engine;
pub mod journal;
pub mod reconcile;

pub use engine::{
    EncryptError, Encryptor, ManualTransport, PlaintextEncryptor, SyncEngine, SyncError,
    SyncReport, SyncState, Transport, TransportError,
};
pub use journal::{
    ChangeError, ChangeJournal, ChangeRecord, Clock, JournalEntryView, ManualClock, SystemClock,
};
pub use reconcile::{reconcile, Conflict, ConflictPolicy, MergeOutcome};
