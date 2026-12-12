//! A [`Transport`] decorator that seals every payload with [`AeadEncryptor`].
//!
//! `EncryptedTransport` owns the injected transport plus a caller-supplied
//! 32-byte key and AAD context. On push it encrypts each record's `value`
//! before handing it to the inner transport; on fetch it decrypts before
//! returning anything. Routing metadata (`id`, `collection`, `key`,
//! `timestamp`, `device_id`) stays in clear so `fetch_since(version)` keeps
//! working, but it is authenticated as AAD — editing any of it makes the
//! fetch fail with a typed crypto error.
//!
//! It also remembers the derived nonce of every value it sealed or accepted
//! and rejects repeats, so replayed ciphertexts and nonce-reuse attempts are
//! surfaced as [`EncryptError::NonceReused`] rather than being decrypted.
//!
//! **Non-goals and limits:** no key exchange, no forward secrecy, no server
//! authentication, and no hidden RNG. The caller owns the key and the
//! uniqueness of each record's `(id, timestamp)` nonce input. The replay sets
//! are in-memory and live only as long as this wrapper: they detect repeated
//! nonces within one wrapper instance, not across restarts or devices. A
//! remote server is not authenticated and could withhold or reorder records;
//! this type only guarantees that ciphertext it accepts was produced under
//! the supplied key for the recorded metadata.

use std::collections::HashSet;
use std::fmt;

use crate::crypto::{AeadEncryptor, RecordAad, NONCE_LEN};
use crate::engine::{EncryptError, Transport, TransportError};
use crate::journal::ChangeRecord;

/// Authenticated-encryption decorator around any [`Transport`].
pub struct EncryptedTransport<T: Transport> {
    inner: T,
    encryptor: AeadEncryptor,
    sent_nonces: HashSet<[u8; NONCE_LEN]>,
    received_nonces: HashSet<[u8; NONCE_LEN]>,
}

impl<T: Transport> fmt::Debug for EncryptedTransport<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedTransport")
            .field("encryptor", &self.encryptor)
            .field("sent_nonces", &self.sent_nonces.len())
            .field("received_nonces", &self.received_nonces.len())
            .finish_non_exhaustive()
    }
}

impl<T: Transport> EncryptedTransport<T> {
    /// Wrap `inner` with a fresh AEAD key and AAD context.
    pub fn new(
        inner: T,
        key: [u8; crate::crypto::KEY_LEN],
        aad_context: impl Into<Vec<u8>>,
    ) -> Self {
        Self::with_encryptor(inner, AeadEncryptor::new(key, aad_context))
    }

    /// Wrap `inner` with a preconfigured [`AeadEncryptor`].
    pub fn with_encryptor(inner: T, encryptor: AeadEncryptor) -> Self {
        Self {
            inner,
            encryptor,
            sent_nonces: HashSet::new(),
            received_nonces: HashSet::new(),
        }
    }

    /// Borrow the wrapped transport.
    pub fn inner(&self) -> &T {
        &self.inner
    }

    /// Mutably borrow the wrapped transport (e.g. to inject failures).
    pub fn inner_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    /// The encryptor used for all payloads.
    pub fn encryptor(&self) -> &AeadEncryptor {
        &self.encryptor
    }

    /// Number of distinct nonces this wrapper has sealed on push.
    pub fn sent_nonce_count(&self) -> usize {
        self.sent_nonces.len()
    }

    /// Number of distinct nonces this wrapper has accepted on fetch.
    pub fn received_nonce_count(&self) -> usize {
        self.received_nonces.len()
    }
}

impl<T: Transport> Transport for EncryptedTransport<T> {
    fn fetch_since(&mut self, version: u64) -> Result<Vec<ChangeRecord>, TransportError> {
        let wire = self.inner.fetch_since(version)?;

        // Validate every nonce before decrypting anything, so a replay in a
        // batch can never leave a partially decrypted result behind.
        let mut nonces = Vec::with_capacity(wire.len());
        for record in &wire {
            let nonce = AeadEncryptor::nonce_from_blob(&record.value)?;
            if self.received_nonces.contains(&nonce) || nonces.contains(&nonce) {
                return Err(EncryptError::NonceReused.into());
            }
            nonces.push(nonce);
        }

        let mut plaintext = Vec::with_capacity(wire.len());
        for mut record in wire {
            let aad = RecordAad::from_record(&record);
            // On failure this returns Err and drops the whole batch: no
            // plaintext is ever returned for a wrong key or tampered payload.
            record.value = self.encryptor.decrypt_record(&aad, &record.value)?;
            plaintext.push(record);
        }
        self.received_nonces.extend(nonces);
        Ok(plaintext)
    }

    fn push(&mut self, changes: &[ChangeRecord]) -> Result<(), TransportError> {
        let mut wire = Vec::with_capacity(changes.len());
        let mut nonces = Vec::with_capacity(changes.len());
        for record in changes {
            let aad = RecordAad::from_record(record);
            let seed = AeadEncryptor::record_nonce_seed(record);
            let blob = self.encryptor.encrypt_record(&aad, &seed, &record.value)?;
            let nonce = AeadEncryptor::nonce_from_blob(&blob)?;
            if self.sent_nonces.contains(&nonce) || nonces.contains(&nonce) {
                return Err(EncryptError::NonceReused.into());
            }
            nonces.push(nonce);
            let mut wire_record = record.clone();
            wire_record.value = blob;
            wire.push(wire_record);
        }

        // Only commit the nonces once the inner transport accepted the batch,
        // so a failed push can be retried with the same records.
        self.inner.push(&wire)?;
        self.sent_nonces.extend(nonces);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{EncryptError, PlaintextEncryptor, SyncEngine, SyncError, TransportError};
    use crate::journal::{ChangeJournal, ManualClock};
    use crate::reconcile::ConflictPolicy;

    const KEY: [u8; 32] = [7u8; 32];
    const KEY_B: [u8; 32] = [8u8; 32];

    fn record(id: u64, collection: &str, value: &[u8]) -> ChangeRecord {
        ChangeRecord::new(id, collection, "k", value.to_vec(), 100 + id, "dev-a")
    }

    fn wrapped(t: crate::ManualTransport) -> EncryptedTransport<crate::ManualTransport> {
        EncryptedTransport::new(t, KEY, b"account-42")
    }

    #[test]
    fn push_then_fetch_round_trips_through_wrapper() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut b = wrapped(inner);
        let fetched = b.fetch_since(0).unwrap();
        assert_eq!(fetched.len(), 1);
        assert_eq!(fetched[0].value, b"dark");
    }

    #[test]
    fn inner_transport_only_ever_sees_ciphertext() {
        let inner = crate::ManualTransport::new();
        let mut transport = wrapped(inner.clone());
        transport
            .push(&[record(1, "prefs", b"TOP-SECRET")])
            .unwrap();
        let stored = inner.stored();
        assert_ne!(stored[0].value, b"TOP-SECRET");
        assert!(stored[0].value.windows(10).all(|w| w != b"TOP-SECRET"));
        assert_eq!(&stored[0].value[..4], b"GSY1");
    }

    #[test]
    fn metadata_is_preserved_for_routing() {
        let inner = crate::ManualTransport::new();
        let mut transport = wrapped(inner.clone());
        let r = record(5, "bookmarks", b"value");
        transport.push(std::slice::from_ref(&r)).unwrap();
        let stored = inner.stored();
        assert_eq!(stored[0].id, r.id);
        assert_eq!(stored[0].collection, r.collection);
        assert_eq!(stored[0].key, r.key);
        assert_eq!(stored[0].timestamp, r.timestamp);
        assert_eq!(stored[0].device_id, r.device_id);
    }

    #[test]
    fn wrong_key_fetch_is_a_typed_crypto_error() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut b = EncryptedTransport::new(inner, KEY_B, b"account-42");
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn wrong_aad_context_fetch_is_a_typed_crypto_error() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut b = EncryptedTransport::new(inner, KEY, b"account-99");
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn tampered_payload_never_returns_plaintext() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut wire = inner.stored();
        let last = wire[0].value.len() - 1;
        wire[0].value[last] ^= 0x01;
        let tampered_inner = crate::ManualTransport::new();
        tampered_inner.seed(wire);
        let mut b = wrapped(tampered_inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn tampered_nonce_never_returns_plaintext() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut wire = inner.stored();
        wire[0].value[5] ^= 0x01;
        let tampered_inner = crate::ManualTransport::new();
        tampered_inner.seed(wire);
        let mut b = wrapped(tampered_inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn malformed_blob_is_a_typed_error() {
        let inner = crate::ManualTransport::new();
        inner.seed(vec![record(1, "prefs", &[0u8; 4])]);
        let mut b = wrapped(inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::MalformedCiphertext))
        );
    }

    #[test]
    fn cross_collection_aad_mismatch_is_rejected() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut wire = inner.stored();
        wire[0].collection = "bookmarks".to_string();
        let moved_inner = crate::ManualTransport::new();
        moved_inner.seed(wire);
        let mut b = wrapped(moved_inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn cross_device_aad_mismatch_is_rejected() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut wire = inner.stored();
        wire[0].device_id = "dev-b".to_string();
        let moved_inner = crate::ManualTransport::new();
        moved_inner.seed(wire);
        let mut b = wrapped(moved_inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn timestamp_mutation_is_rejected() {
        let inner = crate::ManualTransport::new();
        let mut a = wrapped(inner.clone());
        a.push(&[record(1, "prefs", b"dark")]).unwrap();
        let mut wire = inner.stored();
        wire[0].timestamp += 1;
        let moved_inner = crate::ManualTransport::new();
        moved_inner.seed(wire);
        let mut b = wrapped(moved_inner);
        assert_eq!(
            b.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::AuthenticationFailed))
        );
    }

    #[test]
    fn replayed_push_nonce_is_rejected() {
        let inner = crate::ManualTransport::new();
        let mut transport = wrapped(inner);
        let r = record(1, "prefs", b"dark");
        transport.push(std::slice::from_ref(&r)).unwrap();
        assert_eq!(
            transport.push(&[r]),
            Err(TransportError::Crypto(EncryptError::NonceReused))
        );
        assert_eq!(transport.sent_nonce_count(), 1);
    }

    #[test]
    fn replayed_fetch_nonce_is_rejected() {
        let inner = crate::ManualTransport::new();
        let mut producer = wrapped(inner.clone());
        producer
            .push(&[record(1, "prefs", b"a"), record(2, "prefs", b"b")])
            .unwrap();
        let mut consumer = wrapped(inner);
        assert_eq!(consumer.fetch_since(0).unwrap().len(), 2);
        assert_eq!(consumer.received_nonce_count(), 2);
        assert_eq!(
            consumer.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::NonceReused))
        );
    }

    #[test]
    fn duplicate_nonces_within_one_fetch_batch_are_rejected() {
        let inner = crate::ManualTransport::new();
        let mut producer = wrapped(inner.clone());
        producer.push(&[record(1, "prefs", b"a")]).unwrap();
        let mut wire = inner.stored();
        // Same sealed value (hence same nonce) under a different record id;
        // ManualTransport dedups by id, so give the copy a fresh one.
        let mut clone = wire[0].clone();
        clone.id += 1;
        let duplicate_inner = crate::ManualTransport::new();
        duplicate_inner.seed(vec![wire.remove(0), clone]);
        let mut consumer = wrapped(duplicate_inner);
        assert_eq!(
            consumer.fetch_since(0),
            Err(TransportError::Crypto(EncryptError::NonceReused))
        );
    }

    #[test]
    fn transport_fetch_failure_propagates_with_encryption_enabled() {
        let inner = crate::ManualTransport::with_failures(Some("offline"), None);
        let mut transport = wrapped(inner);
        assert_eq!(
            transport.fetch_since(0),
            Err(TransportError::Fetch("offline".to_string()))
        );
    }

    #[test]
    fn transport_push_failure_propagates_and_does_not_burn_nonce() {
        let inner = crate::ManualTransport::with_failures(None, Some("rejected"));
        let mut transport = wrapped(inner.clone());
        let r = record(1, "prefs", b"dark");
        assert_eq!(
            transport.push(std::slice::from_ref(&r)),
            Err(TransportError::Push("rejected".to_string()))
        );
        assert_eq!(transport.sent_nonce_count(), 0);
        inner.set_push_failure(None);
        transport.push(&[r]).unwrap();
        assert_eq!(transport.sent_nonce_count(), 1);
    }

    #[test]
    fn inner_accessors_expose_wrapped_transport() {
        let inner = crate::ManualTransport::new();
        let mut transport = wrapped(inner.clone());
        assert_eq!(transport.inner().fetch_calls(), 0);
        transport.inner_mut().set_fetch_failure(Some("later"));
        assert_eq!(
            transport.fetch_since(0),
            Err(TransportError::Fetch("later".to_string()))
        );
        assert_eq!(transport.inner().fetch_calls(), 1);
        assert!(format!("{:?}", transport).contains("EncryptedTransport"));
    }

    fn engine_with(inner: crate::ManualTransport, key: [u8; 32], device: &str) -> SyncEngine {
        let journal = ChangeJournal::new(device, Box::new(ManualClock::new(500)));
        SyncEngine::new(
            journal,
            Box::new(EncryptedTransport::new(inner, key, b"account-42")),
            Box::new(PlaintextEncryptor),
            ConflictPolicy::LastWriterWins,
        )
    }

    #[test]
    fn engine_round_trips_through_encrypted_transport() {
        let inner = crate::ManualTransport::new();
        let mut sender = engine_with(inner.clone(), KEY, "dev-a");
        sender
            .record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        assert_eq!(sender.sync().unwrap().pushed, 1);
        let stored = inner.stored();
        assert_ne!(stored[0].value, b"dark");
        let mut receiver = engine_with(inner, KEY, "dev-b");
        assert_eq!(receiver.sync().unwrap().pulled, 1);
        assert_eq!(
            receiver.journal().find("prefs", "theme").unwrap().value,
            b"dark"
        );
    }

    #[test]
    fn engine_surfaces_wrong_key_as_sync_encryption_error() {
        let inner = crate::ManualTransport::new();
        let mut sender = engine_with(inner.clone(), KEY, "dev-a");
        sender
            .record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        sender.sync().unwrap();
        let mut receiver = engine_with(inner, KEY_B, "dev-b");
        assert_eq!(
            receiver.sync().unwrap_err(),
            SyncError::Encryption(EncryptError::AuthenticationFailed)
        );
        assert!(receiver.journal().is_empty());
    }

    #[test]
    fn engine_surfaces_tampered_payload_as_sync_encryption_error() {
        let inner = crate::ManualTransport::new();
        let mut sender = engine_with(inner.clone(), KEY, "dev-a");
        sender
            .record_local("prefs", "theme", b"dark".to_vec())
            .unwrap();
        sender.sync().unwrap();
        let mut wire = inner.stored();
        let last = wire[0].value.len() - 1;
        wire[0].value[last] ^= 0x40;
        let bad_inner = crate::ManualTransport::new();
        bad_inner.seed(wire);
        let mut receiver = engine_with(bad_inner, KEY, "dev-b");
        assert_eq!(
            receiver.sync().unwrap_err(),
            SyncError::Encryption(EncryptError::AuthenticationFailed)
        );
        assert!(receiver.journal().is_empty());
    }

    #[test]
    fn engine_transport_failure_stays_a_transport_error() {
        let inner = crate::ManualTransport::with_failures(Some("offline"), None);
        let mut sync = engine_with(inner, KEY, "dev-a");
        assert_eq!(
            sync.sync().unwrap_err(),
            SyncError::Transport(TransportError::Fetch("offline".to_string()))
        );
    }
}
