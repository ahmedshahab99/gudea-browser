//! Injected-transport sync engine, state machine, and encryption seam.
//!
//! [`SyncEngine`] never performs I/O itself. It calls [`Transport::fetch_since`]
//! and [`Transport::push`] on a caller-supplied implementation. The bundled
//! [`ManualTransport`] is an in-memory test double: it keeps records in a
//! `Vec` inside the same process and opens no sockets or files.
//!
//! Encryption is an injected seam. [`Encryptor`] is applied at the transport
//! boundary (values are decrypted after fetch and encrypted before push).
//! [`PlaintextEncryptor`] is the identity function and is explicitly
//! **NOT SECURE**. A real AEAD implementation lives in
//! [`crate::crypto::AeadEncryptor`], and
//! [`crate::EncryptedTransport`] wraps any `Transport` so that a wrong key or
//! a tampered payload is surfaced as [`SyncError::Encryption`] instead of
//! returning plaintext.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use crate::journal::{ChangeError, ChangeJournal, ChangeRecord};
use crate::reconcile::{reconcile, Conflict, ConflictPolicy};

/// Observable sync state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SyncState {
    /// No local changes and no sync in flight.
    #[default]
    Idle,
    /// Local changes exist that have not been pushed successfully.
    Dirty,
    /// Last sync completed with no conflicts.
    Synced,
    /// Last sync found explicit conflicts that need resolution.
    Conflict,
}

impl SyncState {
    pub fn as_str(self) -> &'static str {
        match self {
            SyncState::Idle => "idle",
            SyncState::Dirty => "dirty",
            SyncState::Synced => "synced",
            SyncState::Conflict => "conflict",
        }
    }
}

/// Transport-level failure. The engine never maps this to a panic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    Fetch(String),
    Push(String),
    /// A wrapping transport could not decrypt/encrypt a payload. `SyncEngine`
    /// maps this variant to [`SyncError::Encryption`] so callers see a typed
    /// sync error rather than a generic transport failure.
    Crypto(EncryptError),
}

impl From<EncryptError> for TransportError {
    fn from(error: EncryptError) -> Self {
        TransportError::Crypto(error)
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Fetch(message) => write!(f, "fetch failed: {}", message),
            TransportError::Push(message) => write!(f, "push failed: {}", message),
            TransportError::Crypto(error) => write!(f, "transport crypto error: {}", error),
        }
    }
}

impl std::error::Error for TransportError {}

/// Failure returned by an [`Encryptor`]. [`PlaintextEncryptor`] never returns
/// one; [`crate::crypto::AeadEncryptor`] distinguishes malformed framing from
/// a failed authentication tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncryptError {
    /// The operation is not supported by this encryptor.
    Unsupported,
    /// Legacy generic invalid-ciphertext error (kept for injected encryptors).
    InvalidCiphertext,
    /// AEAD verification failed: wrong key, tampered bytes, or AAD/nonce
    /// mismatch. No plaintext is produced.
    AuthenticationFailed,
    /// The blob framing, magic, version or length is invalid.
    MalformedCiphertext,
    /// A nonce was repeated; encrypted records must use a fresh nonce per key.
    NonceReused,
}

impl fmt::Display for EncryptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncryptError::Unsupported => f.write_str("encryption operation unsupported"),
            EncryptError::InvalidCiphertext => f.write_str("invalid ciphertext"),
            EncryptError::AuthenticationFailed => f.write_str("ciphertext failed authentication"),
            EncryptError::MalformedCiphertext => f.write_str("malformed ciphertext framing"),
            EncryptError::NonceReused => f.write_str("nonce reuse rejected"),
        }
    }
}

impl std::error::Error for EncryptError {}

/// Why a sync run failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    Transport(TransportError),
    Encryption(EncryptError),
    Journal(ChangeError),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Transport(error) => write!(f, "{}", error),
            SyncError::Encryption(error) => write!(f, "encryption error: {}", error),
            SyncError::Journal(error) => write!(f, "journal error: {}", error),
        }
    }
}

impl std::error::Error for SyncError {}

/// The only I/O seam of this crate. Implement this in an embedding crate to
/// connect to a real server; nothing here performs network I/O by itself.
pub trait Transport {
    /// Returns records with ids strictly greater than `version`.
    fn fetch_since(&mut self, version: u64) -> Result<Vec<ChangeRecord>, TransportError>;

    /// Delivers records to the remote side. Returns `Ok(())` on success.
    fn push(&mut self, changes: &[ChangeRecord]) -> Result<(), TransportError>;
}

/// # NOT SECURE — test double only. DO NOT USE WITH REAL DATA.
///
/// **This is the identity function. It performs no encryption at all.**
/// `encrypt` and `decrypt` return their input unchanged, so every payload is
/// stored and transported in cleartext with **zero** confidentiality,
/// integrity, or authenticity. It exists only so the [`Encryptor`] interface
/// can be exercised by tests and so callers can opt out explicitly.
///
/// For real payloads use [`crate::crypto::AeadEncryptor`] together with
/// [`crate::EncryptedTransport`]. Supplying this type in a sync configuration
/// is an explicit statement that payload secrecy is not required.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaintextEncryptor;

impl PlaintextEncryptor {
    /// Compile-time reminder carried by the type itself.
    pub const NOT_SECURE: &'static str =
        "PlaintextEncryptor is the identity function: zero confidentiality, zero integrity";
}

impl Encryptor for PlaintextEncryptor {
    fn encrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError> {
        Ok(value.to_vec())
    }

    fn decrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError> {
        Ok(value.to_vec())
    }
}

/// Encryption seam for record payloads at the transport boundary.
pub trait Encryptor {
    fn encrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError>;
    fn decrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError>;
}

/// An in-memory, deterministic, no-network [`Transport`] used by tests and
/// simulations. Records live in a `Vec` inside this process and go nowhere
/// else. Failures can be injected to exercise error paths.
#[derive(Debug, Default)]
struct TransportInner {
    store: Vec<ChangeRecord>,
    fetch_failure: Option<String>,
    push_failure: Option<String>,
    fetch_calls: usize,
    push_calls: usize,
}

/// Clones share one inner state, so a test can seed/fail the transport and
/// still inspect what the engine's clone observed.
#[derive(Clone, Debug, Default)]
pub struct ManualTransport {
    inner: Rc<RefCell<TransportInner>>,
}

impl ManualTransport {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a transport that fails the next `fetch`, `push`, or both.
    pub fn with_failures(fetch: Option<&str>, push: Option<&str>) -> Self {
        let transport = Self::default();
        transport.set_fetch_failure(fetch);
        transport.set_push_failure(push);
        transport
    }

    /// Preloads remote records (already in the form the transport carries,
    /// i.e. encrypted if a non-identity encryptor is in use).
    pub fn seed(&self, records: Vec<ChangeRecord>) {
        let mut inner = self.inner.borrow_mut();
        for record in records {
            if !inner.store.iter().any(|stored| stored.id == record.id) {
                inner.store.push(record);
            }
        }
    }

    pub fn stored(&self) -> Vec<ChangeRecord> {
        self.inner.borrow().store.clone()
    }

    pub fn fetch_calls(&self) -> usize {
        self.inner.borrow().fetch_calls
    }

    pub fn push_calls(&self) -> usize {
        self.inner.borrow().push_calls
    }

    pub fn set_fetch_failure(&self, message: Option<&str>) {
        self.inner.borrow_mut().fetch_failure = message.map(str::to_string);
    }

    pub fn set_push_failure(&self, message: Option<&str>) {
        self.inner.borrow_mut().push_failure = message.map(str::to_string);
    }
}

impl Transport for ManualTransport {
    fn fetch_since(&mut self, version: u64) -> Result<Vec<ChangeRecord>, TransportError> {
        let mut inner = self.inner.borrow_mut();
        inner.fetch_calls += 1;
        if let Some(message) = &inner.fetch_failure {
            return Err(TransportError::Fetch(message.clone()));
        }
        Ok(inner
            .store
            .iter()
            .filter(|record| record.id > version)
            .cloned()
            .collect())
    }

    fn push(&mut self, changes: &[ChangeRecord]) -> Result<(), TransportError> {
        let mut inner = self.inner.borrow_mut();
        inner.push_calls += 1;
        if let Some(message) = &inner.push_failure {
            return Err(TransportError::Push(message.clone()));
        }
        for record in changes {
            if !inner.store.iter().any(|stored| stored.id == record.id) {
                inner.store.push(record.clone());
            }
        }
        Ok(())
    }
}

/// Summary of one completed (or conflict-blocked) sync run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncReport {
    /// Number of remote records newly applied to the local journal.
    pub pulled: usize,
    /// Number of local records handed to `Transport::push`.
    pub pushed: usize,
    /// Conflicts that blocked application, if the policy is explicit.
    pub conflicts: Vec<Conflict>,
    /// State at the end of the run.
    pub state: SyncState,
}

impl SyncReport {
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// Drives pull → reconcile → apply → push against an injected [`Transport`].
pub struct SyncEngine {
    journal: ChangeJournal,
    transport: Box<dyn Transport>,
    encryptor: Box<dyn Encryptor>,
    policy: ConflictPolicy,
    state: SyncState,
    last_pushed_version: u64,
}

impl fmt::Debug for SyncEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncEngine")
            .field("journal", &self.journal)
            .field("policy", &self.policy)
            .field("state", &self.state)
            .field("last_pushed_version", &self.last_pushed_version)
            .finish_non_exhaustive()
    }
}

impl SyncEngine {
    pub fn new(
        journal: ChangeJournal,
        transport: Box<dyn Transport>,
        encryptor: Box<dyn Encryptor>,
        policy: ConflictPolicy,
    ) -> Self {
        Self {
            journal,
            transport,
            encryptor,
            policy,
            state: SyncState::Idle,
            last_pushed_version: 0,
        }
    }

    pub fn state(&self) -> SyncState {
        self.state
    }

    pub fn policy(&self) -> ConflictPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: ConflictPolicy) {
        self.policy = policy;
    }

    pub fn last_pushed_version(&self) -> u64 {
        self.last_pushed_version
    }

    pub fn journal(&self) -> &ChangeJournal {
        &self.journal
    }

    pub fn journal_mut(&mut self) -> &mut ChangeJournal {
        &mut self.journal
    }

    /// Records a local change and marks the engine dirty.
    pub fn record_local(
        &mut self,
        collection: impl Into<String>,
        key: impl Into<String>,
        value: Vec<u8>,
    ) -> Result<ChangeRecord, ChangeError> {
        let record = self.journal.record(collection, key, value)?;
        self.state = SyncState::Dirty;
        Ok(record)
    }

    /// Marks local state dirty, for callers that mutate the journal directly
    /// through [`SyncEngine::journal_mut`].
    pub fn mark_dirty(&mut self) {
        self.state = SyncState::Dirty;
    }

    /// Runs one sync pass. Transport and encryption errors are returned, never
    /// panicked, and leave `last_pushed_version` unchanged so a retry is safe.
    pub fn sync(&mut self) -> Result<SyncReport, SyncError> {
        let raw_remote = match self.transport.fetch_since(self.last_pushed_version) {
            Ok(records) => records,
            // A wrapping EncryptedTransport reports a bad key or tampered
            // ciphertext here; surface it as a typed encryption error.
            Err(TransportError::Crypto(error)) => return Err(SyncError::Encryption(error)),
            Err(error) => return Err(SyncError::Transport(error)),
        };
        let mut remote = Vec::with_capacity(raw_remote.len());
        for mut record in raw_remote {
            record.value = self
                .encryptor
                .decrypt(&record.value)
                .map_err(SyncError::Encryption)?;
            remote.push(record);
        }

        let local_records: Vec<ChangeRecord> = self.journal.records().to_vec();
        let local_ids: std::collections::BTreeSet<u64> =
            local_records.iter().map(|record| record.id).collect();
        let outcome = reconcile(&local_records, &remote, self.policy);

        if !outcome.conflicts.is_empty() {
            self.state = SyncState::Conflict;
            return Ok(SyncReport {
                pulled: 0,
                pushed: 0,
                conflicts: outcome.conflicts,
                state: self.state,
            });
        }

        let mut pulled = 0usize;
        for record in &outcome.applied {
            if !local_ids.contains(&record.id) {
                pulled += 1;
            }
            self.journal.apply(record).map_err(SyncError::Journal)?;
        }

        // Push only this device's records that have not been acknowledged yet.
        let device_id = self.journal.device_id().to_string();
        let pending: Vec<ChangeRecord> = self
            .journal
            .records()
            .iter()
            .filter(|record| record.device_id == device_id && record.id > self.last_pushed_version)
            .cloned()
            .collect();
        let mut wire: Vec<ChangeRecord> = Vec::with_capacity(pending.len());
        for record in &pending {
            let mut wire_record = record.clone();
            wire_record.value = self
                .encryptor
                .encrypt(&record.value)
                .map_err(SyncError::Encryption)?;
            wire.push(wire_record);
        }
        match self.transport.push(&wire) {
            Ok(()) => {}
            Err(TransportError::Crypto(error)) => return Err(SyncError::Encryption(error)),
            Err(error) => return Err(SyncError::Transport(error)),
        }

        if let Some(max_id) = pending.iter().map(|record| record.id).max() {
            self.last_pushed_version = self.last_pushed_version.max(max_id);
        }
        self.state = SyncState::Synced;
        Ok(SyncReport {
            pulled,
            pushed: pending.len(),
            conflicts: Vec::new(),
            state: self.state,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::ManualClock;
    use crate::reconcile::ConflictPolicy;

    fn engine(policy: ConflictPolicy) -> (SyncEngine, ManualTransport) {
        let clock = ManualClock::new(100);
        let journal = ChangeJournal::new("dev-a", Box::new(clock));
        let transport = ManualTransport::new();
        let engine = SyncEngine::new(
            journal,
            Box::new(transport.clone()),
            Box::new(PlaintextEncryptor),
            policy,
        );
        (engine, transport)
    }

    #[test]
    fn new_engine_is_idle() {
        let (sync, _) = engine(ConflictPolicy::LastWriterWins);
        assert_eq!(sync.state(), SyncState::Idle);
        assert_eq!(SyncState::default(), SyncState::Idle);
        assert_eq!(SyncState::Synced.as_str(), "synced");
    }

    #[test]
    fn recording_locally_marks_dirty() {
        let (mut sync, _) = engine(ConflictPolicy::LastWriterWins);
        sync.record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        assert_eq!(sync.state(), SyncState::Dirty);
    }

    #[test]
    fn empty_sync_advances_to_synced_without_pushing() {
        let (mut sync, transport) = engine(ConflictPolicy::LastWriterWins);
        let report = sync.sync().unwrap();
        assert_eq!(report.pulled, 0);
        assert_eq!(report.pushed, 0);
        assert_eq!(sync.state(), SyncState::Synced);
        assert_eq!(transport.fetch_calls(), 1);
        assert_eq!(transport.push_calls(), 1);
    }

    #[test]
    fn local_changes_are_pushed_and_marked_synced() {
        let (mut sync, transport) = engine(ConflictPolicy::LastWriterWins);
        sync.record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        let report = sync.sync().unwrap();
        assert_eq!(report.pushed, 1);
        assert_eq!(report.pulled, 0);
        assert_eq!(sync.state(), SyncState::Synced);
        assert_eq!(transport.stored().len(), 1);
        assert_eq!(transport.stored()[0].value, b"dark");
        assert_eq!(sync.last_pushed_version(), 1);
    }

    #[test]
    fn second_sync_does_not_repush_unchanged_data() {
        let (mut sync, _) = engine(ConflictPolicy::LastWriterWins);
        sync.record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        assert_eq!(sync.sync().unwrap().pushed, 1);
        let second = sync.sync().unwrap();
        assert_eq!(second.pushed, 0);
        assert_eq!(sync.state(), SyncState::Synced);
    }

    #[test]
    fn remote_changes_are_pulled_into_journal() {
        let (mut sync, transport) = engine(ConflictPolicy::LastWriterWins);
        transport.seed(vec![ChangeRecord::new(
            9,
            "prefs",
            "lang",
            b"fr".to_vec(),
            123,
            "dev-b",
        )]);
        let report = sync.sync().unwrap();
        assert_eq!(report.pulled, 1);
        assert_eq!(report.pushed, 0);
        assert_eq!(sync.journal().find("prefs", "lang").unwrap().value, b"fr");
    }

    #[test]
    fn foreign_records_are_not_echoed_back() {
        let (mut sync, transport) = engine(ConflictPolicy::LastWriterWins);
        transport.seed(vec![ChangeRecord::new(
            9,
            "prefs",
            "lang",
            b"fr".to_vec(),
            123,
            "dev-b",
        )]);
        sync.sync().unwrap();
        assert_eq!(sync.sync().unwrap().pushed, 0);
        assert_eq!(transport.stored().len(), 1);
    }

    #[test]
    fn explicit_conflict_blocks_sync_and_sets_conflict_state() {
        let (mut sync, transport) = engine(ConflictPolicy::ExplicitConflict);
        sync.record_local("prefs", "theme", b"local".to_vec())
            .unwrap();
        transport.seed(vec![ChangeRecord::new(
            5,
            "prefs",
            "theme",
            b"remote".to_vec(),
            999,
            "dev-b",
        )]);
        let report = sync.sync().unwrap();
        assert_eq!(sync.state(), SyncState::Conflict);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.pushed, 0);
        assert_eq!(report.pulled, 0);
        assert!(!report.is_clean());
        assert_eq!(
            sync.journal().find("prefs", "theme").unwrap().value,
            b"local"
        );
    }

    #[test]
    fn switching_to_lww_resolves_a_blocked_conflict() {
        let (mut sync, transport) = engine(ConflictPolicy::ExplicitConflict);
        sync.record_local("prefs", "theme", b"local".to_vec())
            .unwrap();
        transport.seed(vec![ChangeRecord::new(
            5,
            "prefs",
            "theme",
            b"remote".to_vec(),
            999,
            "dev-b",
        )]);
        assert_eq!(sync.sync().unwrap().state, SyncState::Conflict);
        sync.set_policy(ConflictPolicy::LastWriterWins);
        let report = sync.sync().unwrap();
        assert_eq!(report.state, SyncState::Synced);
        assert_eq!(
            sync.journal().find("prefs", "theme").unwrap().value,
            b"remote"
        );
    }

    #[test]
    fn fetch_failure_returns_error_and_keeps_state() {
        let transport = ManualTransport::with_failures(Some("offline"), None);
        let journal = ChangeJournal::new("dev-a", Box::new(ManualClock::new(1)));
        let mut sync = SyncEngine::new(
            journal,
            Box::new(transport.clone()),
            Box::new(PlaintextEncryptor),
            ConflictPolicy::LastWriterWins,
        );
        sync.record_local("c", "k", vec![1]).unwrap();
        let error = sync.sync().unwrap_err();
        assert_eq!(
            error,
            SyncError::Transport(TransportError::Fetch("offline".to_string()))
        );
        assert_eq!(sync.state(), SyncState::Dirty);
        assert_eq!(transport.fetch_calls(), 1);
    }

    #[test]
    fn push_failure_returns_error_and_does_not_advance_version() {
        let transport = ManualTransport::with_failures(None, Some("rejected"));
        let journal = ChangeJournal::new("dev-a", Box::new(ManualClock::new(1)));
        let mut sync = SyncEngine::new(
            journal,
            Box::new(transport.clone()),
            Box::new(PlaintextEncryptor),
            ConflictPolicy::LastWriterWins,
        );
        sync.record_local("c", "k", vec![1]).unwrap();
        assert_eq!(
            sync.sync().unwrap_err(),
            SyncError::Transport(TransportError::Push("rejected".to_string()))
        );
        assert_eq!(sync.last_pushed_version(), 0);
        assert_eq!(sync.state(), SyncState::Dirty);
        // Clearing the shared failure lets the next attempt succeed (retry safety).
        transport.set_push_failure(None);
        let report = sync.sync().unwrap();
        assert_eq!(report.pushed, 1);
        assert_eq!(sync.state(), SyncState::Synced);
        assert_eq!(sync.last_pushed_version(), 1);
    }

    #[test]
    fn transport_failure_message_is_displayed() {
        let error = SyncError::Transport(TransportError::Fetch("dns".to_string()));
        assert!(error.to_string().contains("dns"));
    }

    #[test]
    fn plaintext_encryptor_is_identity_and_not_secure() {
        let encryptor = PlaintextEncryptor;
        let ciphertext = encryptor.encrypt(b"secret").unwrap();
        assert_eq!(ciphertext, b"secret");
        assert_eq!(encryptor.decrypt(&ciphertext).unwrap(), b"secret");
    }

    #[test]
    fn values_are_encrypted_only_at_the_transport_boundary() {
        let (mut sync, transport) = engine(ConflictPolicy::LastWriterWins);
        sync.record_local("c", "k", b"payload".to_vec()).unwrap();
        sync.sync().unwrap();
        // ManualTransport received the identity-encrypted bytes; the journal
        // retains plaintext for local reconciliation.
        assert_eq!(transport.stored()[0].value, b"payload");
        assert_eq!(sync.journal().records()[0].value, b"payload");
    }

    #[test]
    fn injected_encryptor_errors_are_surfaced() {
        struct FailingEncryptor;
        impl Encryptor for FailingEncryptor {
            fn encrypt(&self, _value: &[u8]) -> Result<Vec<u8>, EncryptError> {
                Err(EncryptError::Unsupported)
            }
            fn decrypt(&self, _value: &[u8]) -> Result<Vec<u8>, EncryptError> {
                Ok(Vec::new())
            }
        }
        let journal = ChangeJournal::new("dev-a", Box::new(ManualClock::new(1)));
        let transport = ManualTransport::new();
        let mut sync = SyncEngine::new(
            journal,
            Box::new(transport),
            Box::new(FailingEncryptor),
            ConflictPolicy::LastWriterWins,
        );
        sync.record_local("c", "k", vec![1]).unwrap();
        assert_eq!(
            sync.sync().unwrap_err(),
            SyncError::Encryption(EncryptError::Unsupported)
        );
        assert_eq!(sync.state(), SyncState::Dirty);
    }

    #[test]
    fn decrypt_failure_is_surfaced_before_reconciliation() {
        struct BadDecrypt;
        impl Encryptor for BadDecrypt {
            fn encrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError> {
                Ok(value.to_vec())
            }
            fn decrypt(&self, _value: &[u8]) -> Result<Vec<u8>, EncryptError> {
                Err(EncryptError::InvalidCiphertext)
            }
        }
        let journal = ChangeJournal::new("dev-a", Box::new(ManualClock::new(1)));
        let transport = ManualTransport::new();
        transport.seed(vec![ChangeRecord::new(1, "c", "k", vec![9], 1, "dev-b")]);
        let mut sync = SyncEngine::new(
            journal,
            Box::new(transport),
            Box::new(BadDecrypt),
            ConflictPolicy::LastWriterWins,
        );
        assert_eq!(
            sync.sync().unwrap_err(),
            SyncError::Encryption(EncryptError::InvalidCiphertext)
        );
    }

    #[test]
    fn manual_transport_dedups_by_id_and_honors_fetch_since() {
        let mut transport = ManualTransport::new();
        let record = ChangeRecord::new(3, "c", "k", vec![1], 1, "dev-b");
        transport.push(std::slice::from_ref(&record)).unwrap();
        transport.push(std::slice::from_ref(&record)).unwrap();
        assert_eq!(transport.stored().len(), 1);
        assert_eq!(transport.fetch_since(3).unwrap().len(), 0);
        assert_eq!(transport.fetch_since(2).unwrap().len(), 1);
    }
}
