//! # gudea-sync
//!
//! A small, deterministic, **in-process** data model for offline-first sync:
//! a versioned [`ChangeJournal`], a documented [`reconcile`] function, a
//! [`SyncEngine`] whose only I/O goes through an injected [`Transport`], and an
//! optional authenticated-encryption layer.
//!
//! All first-party Rust uses **`std` only** plus the two RustCrypto crates
//! already approved for `gudea-storage` (`chacha20poly1305`, `sha2`) and the
//! RustCrypto `pbkdf2` crate for the passphrase helper. The crate is
//! `#![forbid(unsafe_code)]`.
//!
//! ## Honest scope (read this first)
//!
//! * **No data leaves the process on its own.** This crate never opens a
//!   socket, reads a file, or touches the network. [`Transport`] is a trait;
//!   the only implementations in this crate are test doubles that keep data
//!   in memory. A real transport must be supplied by an embedding crate.
//! * **Real AEAD is available but only when the caller opts in.**
//!   [`crypto::AeadEncryptor`] seals values with ChaCha20-Poly1305 under a
//!   caller-supplied 32-byte key, with a deterministic nonce derived from
//!   caller input and AAD binding collection, key, device id, record id and
//!   timestamp. [`EncryptedTransport`] applies it to every pushed/fetched
//!   payload. [`PlaintextEncryptor`] is the identity function and is
//!   explicitly **NOT SECURE** — it exists only to exercise the interface.
//! * **No hidden RNG.** The AEAD crate's `getrandom`/`rand_core` features are
//!   disabled. Nonces come from the caller; the KDF's salt comes from the
//!   caller. There is no key generation inside this crate.
//! * **No key exchange, no forward secrecy, no server authentication.** A key
//!   must be provisioned out of band (for example with
//!   [`crypto::derive_key_from_passphrase`]). This crate cannot tell whether
//!   a remote peer is who it claims to be; it only authenticates ciphertext
//!   to the key it was given.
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
//! * [`engine`] — [`SyncState`], [`Transport`], [`SyncEngine`], the
//!   [`Encryptor`] trait, and the insecure [`PlaintextEncryptor`].
//! * [`crypto`] — [`crypto::AeadEncryptor`], [`crypto::RecordAad`], typed
//!   tamper errors and the PBKDF2-HMAC-SHA256 key helper.
//! * [`transport`] — [`EncryptedTransport`], the AEAD decorator that maps
//!   decryption failures to [`SyncError::Encryption`].

#![forbid(unsafe_code)]

pub mod crypto;
pub mod engine;
pub mod journal;
pub mod reconcile;
pub mod transport;

pub use crypto::{
    derive_key_from_passphrase, AeadEncryptor, RecordAad, CIPHERTEXT_FORMAT_VERSION, KEY_LEN,
    NONCE_LEN, PBKDF2_ITERATIONS, TAG_LEN,
};
pub use engine::{
    EncryptError, Encryptor, ManualTransport, PlaintextEncryptor, SyncEngine, SyncError,
    SyncReport, SyncState, Transport, TransportError,
};
pub use journal::{
    ChangeError, ChangeJournal, ChangeRecord, Clock, JournalEntryView, ManualClock, SystemClock,
};
pub use reconcile::{reconcile, Conflict, ConflictPolicy, MergeOutcome};
pub use transport::EncryptedTransport;
