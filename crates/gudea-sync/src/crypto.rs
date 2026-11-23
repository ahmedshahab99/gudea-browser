//! Real authenticated encryption for sync payloads, with no hidden RNG.
//!
//! [`AeadEncryptor`] is a concrete [`Encryptor`](crate::Encryptor)
//! implementation backed by **ChaCha20-Poly1305**. It is first-party glue over
//! the two RustCrypto crates already approved for `gudea-storage`
//! (`chacha20poly1305`, `sha2`). All nonce material comes from the caller; the
//! dependency's `getrandom`/`rand_core` features are disabled, so there is no
//! random source anywhere in this crate.
//!
//! # Wire format
//!
//! Encrypted values are self-describing:
//!
//! ```text
//! b"GSY1" | version:u8 = 1 | nonce:12 bytes | ciphertext || Poly1305 tag
//! ```
//!
//! The nonce is the **derived** 96-bit ChaCha20 nonce. It is stored in clear so
//! a reader can recover it, and it is also covered by the AAD so it cannot be
//! swapped without failing authentication.
//!
//! # Nonce derivation
//!
//! [`AeadEncryptor::encrypt_record`] takes a caller-supplied 12-byte *nonce
//! seed* (normally derived from a record's id/timestamp by
//! [`EncryptedTransport`](crate::EncryptedTransport)) and maps it deterministically to
//! the real nonce with `SHA-256(domain || aad_context || seed)[..12]`. The
//! caller MUST make each seed unique per key; reusing one destroys the AEAD
//! security guarantee. [`EncryptedTransport`] enforces this by rejecting
//! repeated nonces on both the push and fetch paths.
//!
//! # AAD binding
//!
//! The AAD is `SHA-256(domain || aad_context || collection || key || device_id
//! || record_id || timestamp || nonce)`, with every variable-length field
//! length-prefixed. It authenticates (but does not encrypt) all record routing
//! metadata, so moving a ciphertext to another collection, key or device, or
//! editing its id/timestamp/nonce, fails with
//! [`EncryptError::AuthenticationFailed`].
//!
//! # Explicit non-goals
//!
//! * **No key exchange, no forward secrecy, no server authentication.** This
//!   module only seals bytes under a key the caller already has.
//! * No hidden randomness and no nonce generation: callers own uniqueness.
//! * No password storage: [`derive_key_from_passphrase`] returns bytes and
//!   forgets the passphrase; nothing is written to disk.
//! * The trait-level [`Encryptor::encrypt`](crate::Encryptor::encrypt) /
//!   [`Encryptor::decrypt`](crate::Encryptor::decrypt) methods use an empty
//!   [`RecordAad`] and derive their nonce seed from the value itself. They
//!   exist for interface compatibility and deterministic tests; use
//!   `encrypt_record`/`decrypt_record` (or `EncryptedTransport`) when record
//!   metadata must be bound.

use std::fmt;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use sha2::{Digest, Sha256};

use crate::engine::{EncryptError, Encryptor};
use crate::journal::ChangeRecord;

/// AEAD key length in bytes (256-bit ChaCha20).
pub const KEY_LEN: usize = 32;
/// Nonce length in bytes (96-bit ChaCha20-Poly1305).
pub const NONCE_LEN: usize = 12;
/// Poly1305 authentication tag length in bytes.
pub const TAG_LEN: usize = 16;
/// Version byte of the encrypted-value format.
pub const CIPHERTEXT_FORMAT_VERSION: u8 = 1;
/// Fixed PBKDF2-HMAC-SHA256 iteration count used by the first-party KDF.
///
/// This is deliberately a compile-time constant: callers cannot lower it, and
/// the derived key format has no version/parameter field to negotiate. It is
/// not a claim about any particular password-strength policy.
pub const PBKDF2_ITERATIONS: u32 = 210_000;

const MAGIC: &[u8; 4] = b"GSY1";
const HEADER_LEN: usize = MAGIC.len() + 1 + NONCE_LEN;
const NONCE_DOMAIN: &[u8] = b"gudea-sync/nonce/v1";
const AAD_DOMAIN: &[u8] = b"gudea-sync/aad/v1";
const RECORD_NONCE_DOMAIN: &[u8] = b"gudea-sync/record-nonce/v1";

/// Cleartext routing metadata authenticated alongside one payload.
///
/// Construct it from a [`ChangeRecord`] with [`RecordAad::from_record`]. All
/// fields are covered by the AAD; none of them is itself encrypted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordAad {
    pub collection: String,
    pub key: String,
    pub device_id: String,
    pub record_id: u64,
    pub timestamp: u64,
}

impl RecordAad {
    pub fn new(
        collection: impl Into<String>,
        key: impl Into<String>,
        device_id: impl Into<String>,
        record_id: u64,
        timestamp: u64,
    ) -> Self {
        Self {
            collection: collection.into(),
            key: key.into(),
            device_id: device_id.into(),
            record_id,
            timestamp,
        }
    }

    /// Bind a ciphertext to all identifying fields of its record.
    pub fn from_record(record: &ChangeRecord) -> Self {
        Self::new(
            record.collection.clone(),
            record.key.clone(),
            record.device_id.clone(),
            record.id,
            record.timestamp,
        )
    }
}

/// Deterministic, caller-keyed ChaCha20-Poly1305 encryptor.
///
/// The `key` is a raw 32-byte AEAD key; `aad_context` is an application- or
/// account-specific domain separator included in both nonce derivation and
/// AAD. **No RNG is used.** Debug output redacts the key.
#[derive(Clone)]
pub struct AeadEncryptor {
    pub key: [u8; KEY_LEN],
    pub aad_context: Vec<u8>,
}

impl fmt::Debug for AeadEncryptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AeadEncryptor")
            .field("key", &"<redacted>")
            .field("aad_context", &self.aad_context)
            .finish()
    }
}

impl AeadEncryptor {
    /// Wrap a caller-supplied key and AAD context.
    pub fn new(key: [u8; KEY_LEN], aad_context: impl Into<Vec<u8>>) -> Self {
        Self {
            key,
            aad_context: aad_context.into(),
        }
    }

    /// Derive the actual nonce from a caller-supplied 12-byte seed.
    pub fn derive_nonce(&self, caller_nonce: &[u8; NONCE_LEN]) -> [u8; NONCE_LEN] {
        let mut input =
            Vec::with_capacity(NONCE_DOMAIN.len() + 8 + self.aad_context.len() + NONCE_LEN);
        input.extend_from_slice(NONCE_DOMAIN);
        push_field(&mut input, &self.aad_context);
        input.extend_from_slice(caller_nonce);
        truncate_nonce(&Sha256::digest(&input))
    }

    /// Read the nonce from a well-formed encrypted value, without decrypting.
    ///
    /// Used by [`EncryptedTransport`](crate::EncryptedTransport) for replay
    /// tracking. This does **not** authenticate the blob; call
    /// [`Self::decrypt_record`] before trusting any plaintext.
    pub fn nonce_from_blob(blob: &[u8]) -> Result<[u8; NONCE_LEN], EncryptError> {
        check_framing(blob)?;
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&blob[MAGIC.len() + 1..HEADER_LEN]);
        Ok(nonce)
    }

    /// Build the deterministic nonce seed for a record from its id, timestamp
    /// and routing metadata. A changed id or timestamp produces a new seed.
    pub fn record_nonce_seed(record: &ChangeRecord) -> [u8; NONCE_LEN] {
        let mut input = Vec::with_capacity(RECORD_NONCE_DOMAIN.len() + 64);
        input.extend_from_slice(RECORD_NONCE_DOMAIN);
        input.extend_from_slice(&record.id.to_le_bytes());
        input.extend_from_slice(&record.timestamp.to_le_bytes());
        push_field(&mut input, record.collection.as_bytes());
        push_field(&mut input, record.key.as_bytes());
        push_field(&mut input, record.device_id.as_bytes());
        truncate_nonce(&Sha256::digest(&input))
    }

    /// Seal `plaintext` for one record. `caller_nonce` must be unique per key;
    /// this function derives the nonce deterministically but does not itself
    /// remember which nonces were used. [`EncryptedTransport`](crate::EncryptedTransport)
    /// enforces that uniqueness across pushes and fetches.
    pub fn encrypt_record(
        &self,
        aad: &RecordAad,
        caller_nonce: &[u8; NONCE_LEN],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, EncryptError> {
        let nonce = self.derive_nonce(caller_nonce);
        self.encrypt_with_nonce(aad, &nonce, plaintext)
    }

    /// Authenticate and decrypt one record's value.
    ///
    /// A wrong key, a tampered blob, or a metadata/AAD mismatch yields a typed
    /// error; no plaintext is ever returned on failure.
    pub fn decrypt_record(&self, aad: &RecordAad, blob: &[u8]) -> Result<Vec<u8>, EncryptError> {
        check_framing(blob)?;
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&blob[MAGIC.len() + 1..HEADER_LEN]);
        self.decrypt_with_nonce(aad, &nonce, &blob[HEADER_LEN..])
    }

    fn encrypt_with_nonce(
        &self,
        aad: &RecordAad,
        nonce: &[u8; NONCE_LEN],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, EncryptError> {
        let cipher = ChaCha20Poly1305::new(&chacha20poly1305::Key::from(self.key));
        let aad_bytes = self.aad_bytes(aad, nonce);
        let ciphertext = cipher
            .encrypt(
                &Nonce::from(*nonce),
                Payload {
                    msg: plaintext,
                    aad: &aad_bytes,
                },
            )
            .map_err(|_| EncryptError::AuthenticationFailed)?;
        let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
        out.extend_from_slice(MAGIC);
        out.push(CIPHERTEXT_FORMAT_VERSION);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    fn decrypt_with_nonce(
        &self,
        aad: &RecordAad,
        nonce: &[u8; NONCE_LEN],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, EncryptError> {
        let cipher = ChaCha20Poly1305::new(&chacha20poly1305::Key::from(self.key));
        let aad_bytes = self.aad_bytes(aad, nonce);
        cipher
            .decrypt(
                &Nonce::from(*nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad_bytes,
                },
            )
            .map_err(|_| EncryptError::AuthenticationFailed)
    }

    fn aad_bytes(&self, aad: &RecordAad, nonce: &[u8; NONCE_LEN]) -> [u8; 32] {
        let mut input = Vec::with_capacity(
            AAD_DOMAIN.len()
                + 8 * 5
                + self.aad_context.len()
                + aad.collection.len()
                + aad.key.len()
                + aad.device_id.len()
                + NONCE_LEN,
        );
        input.extend_from_slice(AAD_DOMAIN);
        push_field(&mut input, &self.aad_context);
        push_field(&mut input, aad.collection.as_bytes());
        push_field(&mut input, aad.key.as_bytes());
        push_field(&mut input, aad.device_id.as_bytes());
        input.extend_from_slice(&aad.record_id.to_le_bytes());
        input.extend_from_slice(&aad.timestamp.to_le_bytes());
        input.extend_from_slice(nonce);
        let digest = Sha256::digest(&input);
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }

    /// Value-derived seed used by the plain [`Encryptor`] methods. No RNG.
    fn value_nonce_seed(&self, value: &[u8]) -> [u8; NONCE_LEN] {
        let mut input =
            Vec::with_capacity(NONCE_DOMAIN.len() + 8 + self.aad_context.len() + 8 + value.len());
        input.extend_from_slice(NONCE_DOMAIN);
        push_field(&mut input, &self.aad_context);
        push_field(&mut input, value);
        truncate_nonce(&Sha256::digest(&input))
    }
}

impl Encryptor for AeadEncryptor {
    /// Interface-compatible convenience path: empty [`RecordAad`] and a
    /// deterministic seed derived from `value`. For real records use
    /// [`Self::encrypt_record`] / [`EncryptedTransport`](crate::EncryptedTransport).
    fn encrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError> {
        let seed = self.value_nonce_seed(value);
        self.encrypt_record(&RecordAad::default(), &seed, value)
    }

    fn decrypt(&self, value: &[u8]) -> Result<Vec<u8>, EncryptError> {
        self.decrypt_record(&RecordAad::default(), value)
    }
}

/// Derive a 32-byte AEAD key from a caller-supplied passphrase and salt using
/// PBKDF2-HMAC-SHA256 with the fixed [`PBKDF2_ITERATIONS`] count.
///
/// The passphrase and salt are borrowed only for the duration of the call;
/// **no password is stored**, logged, or embedded in the returned key. The
/// caller must keep the passphrase and supply a unique, random-per-account
/// salt (at least 16 bytes is recommended) from its own source; this function
/// neither generates nor persists one.
pub fn derive_key_from_passphrase(passphrase: &[u8], salt: &[u8]) -> [u8; KEY_LEN] {
    let mut key = [0u8; KEY_LEN];
    pbkdf2::pbkdf2_hmac::<Sha256>(passphrase, salt, PBKDF2_ITERATIONS, &mut key);
    key
}

fn push_field(out: &mut Vec<u8>, field: &[u8]) {
    // All fields here are short record metadata; a u32 prefix is unambiguous.
    let len = u32::try_from(field.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(field);
}

fn truncate_nonce(digest: &[u8]) -> [u8; NONCE_LEN] {
    let mut out = [0u8; NONCE_LEN];
    out.copy_from_slice(&digest[..NONCE_LEN]);
    out
}

fn check_framing(blob: &[u8]) -> Result<(), EncryptError> {
    if blob.len() < HEADER_LEN + TAG_LEN {
        return Err(EncryptError::MalformedCiphertext);
    }
    if &blob[..MAGIC.len()] != MAGIC || blob[MAGIC.len()] != CIPHERTEXT_FORMAT_VERSION {
        return Err(EncryptError::MalformedCiphertext);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc() -> AeadEncryptor {
        AeadEncryptor::new([7u8; KEY_LEN], b"account-42")
    }

    fn aad() -> RecordAad {
        RecordAad::new("prefs", "theme", "dev-a", 11, 1_700_000_000)
    }

    fn record() -> ChangeRecord {
        ChangeRecord::new(
            11,
            "prefs",
            "theme",
            b"dark".to_vec(),
            1_700_000_000,
            "dev-a",
        )
    }

    #[test]
    fn trait_round_trip() {
        let e = enc();
        let blob = e.encrypt(b"secret").unwrap();
        assert_eq!(e.decrypt(&blob).unwrap(), b"secret");
    }

    #[test]
    fn trait_encryption_is_deterministic() {
        let e = enc();
        assert_eq!(e.encrypt(b"same").unwrap(), e.encrypt(b"same").unwrap());
    }

    #[test]
    fn record_round_trip() {
        let e = enc();
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        assert_eq!(e.decrypt_record(&aad(), &blob).unwrap(), b"payload");
    }

    #[test]
    fn record_encryption_is_deterministic_for_same_nonce() {
        let e = enc();
        let a = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        let b = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn different_caller_nonces_produce_different_ciphertext() {
        let e = enc();
        let a = e
            .encrypt_record(&aad(), &[1u8; NONCE_LEN], b"payload")
            .unwrap();
        let b = e
            .encrypt_record(&aad(), &[2u8; NONCE_LEN], b"payload")
            .unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn blob_has_documented_framing() {
        let e = enc();
        let blob = e.encrypt_record(&aad(), &[5u8; NONCE_LEN], b"x").unwrap();
        assert_eq!(&blob[..4], MAGIC);
        assert_eq!(blob[4], CIPHERTEXT_FORMAT_VERSION);
        assert_eq!(&blob[5..17], &e.derive_nonce(&[5u8; NONCE_LEN])[..]);
        assert!(blob.len() >= HEADER_LEN + TAG_LEN);
    }

    #[test]
    fn ciphertext_does_not_contain_plaintext() {
        let e = enc();
        let marker = b"TOP-SECRET-MARKER-9381";
        let blob = e.encrypt_record(&aad(), &[9u8; NONCE_LEN], marker).unwrap();
        assert!(blob.windows(marker.len()).all(|w| w != marker));
    }

    #[test]
    fn empty_plaintext_round_trips() {
        let e = enc();
        let blob = e.encrypt_record(&aad(), &[4u8; NONCE_LEN], b"").unwrap();
        assert_eq!(e.decrypt_record(&aad(), &blob).unwrap(), b"");
    }

    #[test]
    fn large_plaintext_round_trips() {
        let e = enc();
        let value: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        let blob = e.encrypt_record(&aad(), &[6u8; NONCE_LEN], &value).unwrap();
        assert_eq!(e.decrypt_record(&aad(), &blob).unwrap(), value);
    }

    #[test]
    fn tampered_ciphertext_byte_is_rejected() {
        let e = enc();
        let mut blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        let last = blob.len() - 1;
        blob[last] ^= 0x01;
        assert_eq!(
            e.decrypt_record(&aad(), &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn tampered_tag_is_rejected() {
        let e = enc();
        let mut blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        let tag_start = blob.len() - TAG_LEN;
        blob[tag_start] ^= 0x80;
        assert_eq!(
            e.decrypt_record(&aad(), &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn tampered_nonce_is_rejected() {
        let e = enc();
        let mut blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        blob[5] ^= 0x01;
        assert_eq!(
            e.decrypt_record(&aad(), &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn truncated_blob_is_malformed() {
        let e = enc();
        let blob = e.encrypt_record(&aad(), &[3u8; NONCE_LEN], b"x").unwrap();
        assert_eq!(
            e.decrypt_record(&aad(), &blob[..16]),
            Err(EncryptError::MalformedCiphertext)
        );
        assert_eq!(
            AeadEncryptor::nonce_from_blob(&blob[..16]),
            Err(EncryptError::MalformedCiphertext)
        );
    }

    #[test]
    fn bad_magic_and_version_are_malformed() {
        let e = enc();
        let mut blob = e.encrypt_record(&aad(), &[3u8; NONCE_LEN], b"x").unwrap();
        blob[0] = b'X';
        assert_eq!(
            e.decrypt_record(&aad(), &blob),
            Err(EncryptError::MalformedCiphertext)
        );
        let mut blob = e.encrypt_record(&aad(), &[3u8; NONCE_LEN], b"x").unwrap();
        blob[4] = CIPHERTEXT_FORMAT_VERSION + 1;
        assert_eq!(
            e.decrypt_record(&aad(), &blob),
            Err(EncryptError::MalformedCiphertext)
        );
    }

    #[test]
    fn wrong_key_is_rejected() {
        let a = enc();
        let b = AeadEncryptor::new([8u8; KEY_LEN], b"account-42");
        let blob = a
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        assert_eq!(
            b.decrypt_record(&aad(), &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn wrong_aad_context_is_rejected() {
        let a = AeadEncryptor::new([7u8; KEY_LEN], b"account-42");
        let b = AeadEncryptor::new([7u8; KEY_LEN], b"account-99");
        let blob = a
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        assert_eq!(
            b.decrypt_record(&aad(), &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn cross_collection_aad_mismatch_is_rejected() {
        let e = enc();
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        let moved = RecordAad::new("bookmarks", "theme", "dev-a", 11, 1_700_000_000);
        assert_eq!(
            e.decrypt_record(&moved, &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn cross_key_aad_mismatch_is_rejected() {
        let e = enc();
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        let moved = RecordAad::new("prefs", "language", "dev-a", 11, 1_700_000_000);
        assert_eq!(
            e.decrypt_record(&moved, &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn cross_device_aad_mismatch_is_rejected() {
        let e = enc();
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        let moved = RecordAad::new("prefs", "theme", "dev-b", 11, 1_700_000_000);
        assert_eq!(
            e.decrypt_record(&moved, &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn record_id_and_timestamp_are_bound_in_aad() {
        let e = enc();
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"secret")
            .unwrap();
        let changed_id = RecordAad::new("prefs", "theme", "dev-a", 12, 1_700_000_000);
        let changed_time = RecordAad::new("prefs", "theme", "dev-a", 11, 1_700_000_001);
        assert_eq!(
            e.decrypt_record(&changed_id, &blob),
            Err(EncryptError::AuthenticationFailed)
        );
        assert_eq!(
            e.decrypt_record(&changed_time, &blob),
            Err(EncryptError::AuthenticationFailed)
        );
    }

    #[test]
    fn nonce_derivation_is_deterministic_and_context_bound() {
        let e = enc();
        let other = AeadEncryptor::new([7u8; KEY_LEN], b"account-43");
        let seed = [3u8; NONCE_LEN];
        assert_eq!(e.derive_nonce(&seed), e.derive_nonce(&seed));
        assert_ne!(e.derive_nonce(&seed), other.derive_nonce(&seed));
        assert_ne!(e.derive_nonce(&seed), e.derive_nonce(&[4u8; NONCE_LEN]));
    }

    #[test]
    fn nonce_from_blob_matches_derived_nonce() {
        let e = enc();
        let seed = [3u8; NONCE_LEN];
        let blob = e.encrypt_record(&aad(), &seed, b"secret").unwrap();
        assert_eq!(
            AeadEncryptor::nonce_from_blob(&blob).unwrap(),
            e.derive_nonce(&seed)
        );
    }

    #[test]
    fn zero_caller_nonce_still_round_trips_once() {
        let e = enc();
        let blob = e.encrypt_record(&aad(), &[0u8; NONCE_LEN], b"x").unwrap();
        assert_eq!(e.decrypt_record(&aad(), &blob).unwrap(), b"x");
        assert_ne!(e.derive_nonce(&[0u8; NONCE_LEN]), [0u8; NONCE_LEN]);
    }

    #[test]
    fn record_nonce_seed_changes_with_record_metadata() {
        let mut changed = record();
        changed.timestamp += 1;
        assert_ne!(
            AeadEncryptor::record_nonce_seed(&record()),
            AeadEncryptor::record_nonce_seed(&changed)
        );
    }

    #[test]
    fn debug_output_redacts_key() {
        let rendered = format!("{:?}", enc());
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains("7, 7, 7, 7"));
    }

    #[test]
    fn passphrase_derivation_is_deterministic() {
        let a = derive_key_from_passphrase(b"correct horse battery staple", b"unique-salt-0001");
        let b = derive_key_from_passphrase(b"correct horse battery staple", b"unique-salt-0001");
        assert_eq!(a, b);
        assert_ne!(a, [0u8; KEY_LEN]);
    }

    #[test]
    fn passphrase_derivation_depends_on_passphrase_and_salt() {
        let base = derive_key_from_passphrase(b"passphrase-one", b"salt-aaaaaaaaaaaa");
        let different_pass = derive_key_from_passphrase(b"passphrase-two", b"salt-aaaaaaaaaaaa");
        let different_salt = derive_key_from_passphrase(b"passphrase-one", b"salt-bbbbbbbbbbbb");
        assert_ne!(base, different_pass);
        assert_ne!(base, different_salt);
    }

    #[test]
    fn derived_key_seals_and_opens_a_record() {
        let key = derive_key_from_passphrase(b"hunter2", b"salt-1234567890ab");
        let e = AeadEncryptor::new(key, b"account-1");
        let blob = e
            .encrypt_record(&aad(), &[3u8; NONCE_LEN], b"payload")
            .unwrap();
        assert_eq!(e.decrypt_record(&aad(), &blob).unwrap(), b"payload");
    }

    #[test]
    fn error_messages_are_stable_and_displayable() {
        assert!(EncryptError::AuthenticationFailed
            .to_string()
            .contains("authentication"));
        assert!(EncryptError::MalformedCiphertext
            .to_string()
            .contains("malformed"));
        assert!(EncryptError::NonceReused.to_string().contains("nonce"));
        assert_eq!(
            EncryptError::InvalidCiphertext,
            EncryptError::InvalidCiphertext
        );
    }
}
