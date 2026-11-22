//! Password-manager data store with real authenticated encryption at rest.
//!
//! **Status: Implemented and tested.**
//!
//! This module stores [`Credential`] records in any [`KvStore`] as
//! ChaCha20-Poly1305 ciphertext. The AEAD key is a caller-supplied 32-byte
//! value obtained through [`KeyProvider`]; the 96-bit nonce is **also supplied
//! by the caller for every record**. There is deliberately **no RNG anywhere
//! in this module** (the `getrandom`/`rand_core` features of the AEAD crate are
//! disabled): nonce generation is the caller's responsibility and MUST be
//! unique per `(key, record-write)`. Reusing a nonce with ChaCha20-Poly1305 is
//! catastrophic; see the type docs for how to avoid it.
//!
//! # What is stored
//!
//! * **KV key** (cleartext routing metadata, *not* secret):
//!   `b"GCM1/" || u32_le(len(origin)) || origin || u32_le(len(username)) || username`.
//!   `origin` is the canonical `Origin::origin_key()` string, so different URL
//!   spellings of one tuple origin share a compartment, and listing by origin
//!   is a simple prefix scan. `username` is kept in the key so duplicate
//!   `(origin, username)` pairs can be rejected and so the AAD can be rebuilt
//!   on read. These fields are identifiers, not password material.
//! * **KV value** (the only place credential data lives): one versioned blob
//!   `b"[version:u8=1][nonce:12 bytes][ciphertext||poly1305-tag]"`. The
//!   plaintext is the entire [`Credential`] — including origin, username,
//!   password, display name and both timestamps — encoded with the crate's
//!   defensive length-prefixed [`codec`](crate::codec). **No plaintext
//!   credential field is written to the backing store; in particular the
//!   password is never stored in the clear.**
//!
//! # Authentication and AAD binding
//!
//! The AAD for each record is `SHA-256(b"gudea-credential-store/v1" ||
//! u32_le(len(origin)) || origin || u32_le(len(username)) || username)`.
//! `sha2` is used to derive a fixed-size, unambiguous binding context. Because
//! AAD is authenticated but not encrypted, changing the origin/username in a
//! KV key, or swapping a ciphertext between records, makes decryption fail
//! with the typed [`CredentialError::AuthenticationFailed`]. On read the
//! decrypted origin/username are additionally compared with the lookup key,
//! so a mismatch is rejected even if an attacker also swaps AAD bytes.
//!
//! # Capability enforcement
//!
//! Reads and writes are gated by [`gudea_security::CapabilityChecker`] via
//! [`CapabilityChecker::check_exact_origin`]: the presented token must grant
//! [`Operation::CredentialRead`] (or [`Operation::CredentialWrite`]) **and**
//! be scoped with [`OriginScope::Exact`] to that one origin. Site-wide or
//! `Any` scopes are not sufficient, and an empty checker denies everything.
//! The caller must supply a checker and token id on every origin-scoped call;
//! there is no ambient authority and no bypass path.
//!
//! # Explicit non-goals (nothing here is faked)
//!
//! * **No OS keychain / credential vault integration.** [`InMemoryKey`] is a
//!   test-only holder of raw bytes; [`FileKey`] reads a 32-byte file and, on
//!   Unix, checks that group/other bits are clear. On Windows the standard
//!   library cannot inspect ACLs, so there is **no permission check there**.
//!   Real OS keychain integration is **Planned**, not implemented.
//! * The KV layer's FNV checksum detects torn writes, not malice; the AEAD
//!   tag is what provides tamper detection for credential records.
//! * No auto-lock timer, no secure memory wiping, no key derivation from a
//!   user password, and no full password-manager UX. Callers own key lifetime.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use gudea_security::capability::{CapabilityChecker, CheckResult, DenyReason};
use gudea_security::{Operation, Origin};
use sha2::{Digest, Sha256};

use crate::codec::{enc_str, enc_u64, Dec};
use crate::kv::KvStore;

/// Required key length in bytes (256-bit ChaCha20).
pub const KEY_LEN: usize = 32;
/// Required per-record nonce length in bytes (96-bit ChaCha20-Poly1305).
pub const NONCE_LEN: usize = 12;
/// Length of the Poly1305 authentication tag.
pub const TAG_LEN: usize = 16;
/// Version byte at the start of every sealed value.
pub const CREDENTIAL_FORMAT_VERSION: u8 = 1;

const PREFIX: &[u8] = b"GCM1/";
const AAD_DOMAIN: &[u8] = b"gudea-credential-store/v1";
const HEADER_LEN: usize = 1 + NONCE_LEN; // version byte + nonce

/// One password-manager entry. All fields are encrypted at rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    /// Canonical origin key string, e.g. `https://example.com`.
    pub origin: String,
    /// Account name at that origin (part of the cleartext lookup key).
    pub username: String,
    /// The secret. Never written in the clear.
    pub password: String,
    /// Human-friendly label, e.g. "Work email". Encrypted with the rest.
    pub display_name: String,
    /// Creation time, epoch milliseconds (caller supplied).
    pub created_ms: u64,
    /// Last-update time, epoch milliseconds (caller supplied).
    pub updated_ms: u64,
}

impl Credential {
    /// Build a credential from explicit parts and timestamps.
    pub fn new(
        origin: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
        display_name: impl Into<String>,
        created_ms: u64,
        updated_ms: u64,
    ) -> Self {
        Credential {
            origin: origin.into(),
            username: username.into(),
            password: password.into(),
            display_name: display_name.into(),
            created_ms,
            updated_ms,
        }
    }
}

/// Typed failures from [`CredentialStore`] and key providers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialError {
    /// Backing-store I/O failed (message kept as text to stay `Clone + Eq`).
    Io(String),
    /// A [`KeyProvider`] could not supply a usable key.
    KeyProvider(KeyProviderError),
    /// The caller passed a key of the wrong length.
    InvalidKeyLength(usize),
    /// The caller passed a nonce of the wrong length.
    InvalidNonceLength(usize),
    /// The credential's `origin` is not a parseable tuple origin.
    InvalidOrigin(String),
    /// An `(origin, username)` pair already exists.
    Duplicate {
        /// Canonical origin key.
        origin: String,
        /// Account name.
        username: String,
    },
    /// No record exists for the requested `(origin, username)`.
    NotFound {
        /// Canonical origin key.
        origin: String,
        /// Account name.
        username: String,
    },
    /// AEAD verification failed: tampered ciphertext, wrong key, nonce/AAD
    /// mismatch, or a record moved to a different key. This single typed
    /// variant covers all inauthentic-ciphertext cases by design — the AEAD
    /// does not distinguish "wrong key" from "tampered bytes".
    AuthenticationFailed,
    /// The stored blob has bad framing, an unsupported version, or malformed
    /// inner fields (as opposed to failing authentication).
    CorruptEncoding,
    /// The capability checker denied the operation.
    CapabilityDenied(DenyReason),
}

impl From<io::Error> for CredentialError {
    fn from(e: io::Error) -> Self {
        CredentialError::Io(e.to_string())
    }
}

impl From<KeyProviderError> for CredentialError {
    fn from(e: KeyProviderError) -> Self {
        CredentialError::KeyProvider(e)
    }
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialError::Io(msg) => write!(f, "credential store I/O error: {}", msg),
            CredentialError::KeyProvider(e) => write!(f, "key provider error: {}", e),
            CredentialError::InvalidKeyLength(n) => {
                write!(f, "expected a {}-byte key, got {}", KEY_LEN, n)
            }
            CredentialError::InvalidNonceLength(n) => {
                write!(f, "expected a {}-byte nonce, got {}", NONCE_LEN, n)
            }
            CredentialError::InvalidOrigin(s) => write!(f, "invalid origin: {:?}", s),
            CredentialError::Duplicate { origin, username } => {
                write!(f, "credential already exists for {} / {}", origin, username)
            }
            CredentialError::NotFound { origin, username } => {
                write!(f, "no credential for {} / {}", origin, username)
            }
            CredentialError::AuthenticationFailed => {
                f.write_str("credential ciphertext failed authentication")
            }
            CredentialError::CorruptEncoding => f.write_str("corrupt credential record encoding"),
            CredentialError::CapabilityDenied(reason) => {
                write!(f, "credential access denied: {}", reason)
            }
        }
    }
}

impl std::error::Error for CredentialError {}

/// Failures specific to obtaining the 32-byte AEAD key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyProviderError {
    /// File read/metadata failed.
    Io(String),
    /// The key file did not contain exactly [`KEY_LEN`] bytes.
    InvalidLength(usize),
    /// Unix-only: the key file is group/other accessible.
    #[cfg(unix)]
    InsecurePermissions(u32),
}

impl From<io::Error> for KeyProviderError {
    fn from(e: io::Error) -> Self {
        KeyProviderError::Io(e.to_string())
    }
}

impl fmt::Display for KeyProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyProviderError::Io(msg) => write!(f, "key file I/O error: {}", msg),
            KeyProviderError::InvalidLength(n) => {
                write!(f, "key file must be exactly {} bytes, found {}", KEY_LEN, n)
            }
            #[cfg(unix)]
            KeyProviderError::InsecurePermissions(mode) => write!(
                f,
                "key file mode {:04o} is accessible to group/other; expected 0600 or stricter",
                mode
            ),
        }
    }
}

impl std::error::Error for KeyProviderError {}

/// Supplies the 32-byte AEAD key. Implementors must protect the key bytes;
/// this trait itself makes no secrecy or lifetime guarantee.
pub trait KeyProvider {
    /// Return a copy of the 32-byte key.
    fn key(&self) -> Result<[u8; KEY_LEN], KeyProviderError>;
}

/// Test-only in-memory key holder.
///
/// **Do not use in production.** The bytes are ordinary heap memory with no
/// zeroization or access control. It exists so tests and callers without an
/// OS keychain can exercise the store; real deployments should implement
/// [`KeyProvider`] backed by a protected source (OS keychain integration is
/// **Planned**, not implemented here).
#[derive(Clone, Debug)]
pub struct InMemoryKey([u8; KEY_LEN]);

impl InMemoryKey {
    /// Wrap raw key bytes. The caller is responsible for their provenance.
    pub fn new(key: [u8; KEY_LEN]) -> Self {
        InMemoryKey(key)
    }

    /// Build from a slice, rejecting the wrong length.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, KeyProviderError> {
        let key: [u8; KEY_LEN] = bytes
            .try_into()
            .map_err(|_| KeyProviderError::InvalidLength(bytes.len()))?;
        Ok(InMemoryKey(key))
    }
}

impl KeyProvider for InMemoryKey {
    fn key(&self) -> Result<[u8; KEY_LEN], KeyProviderError> {
        Ok(self.0)
    }
}

/// Key held as a 32-byte file on disk.
///
/// On Unix the file must have mode `0600` or stricter (no group/other read,
/// write or execute bits); otherwise construction fails with
/// [`KeyProviderError::InsecurePermissions`]. On Windows `std` cannot inspect
/// ACLs, so **no permission check is performed** — the file must be protected
/// by the operating system's access controls instead. This is a raw key file,
/// **not** an OS keychain (which remains **Planned**).
#[derive(Debug)]
pub struct FileKey {
    path: PathBuf,
    key: [u8; KEY_LEN],
}

impl FileKey {
    /// Read exactly 32 bytes from `path` and check permissions where possible.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, KeyProviderError> {
        let path = path.as_ref().to_path_buf();
        let key = load_key_file(&path)?;
        Ok(FileKey { path, key })
    }

    /// Path the key was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl KeyProvider for FileKey {
    fn key(&self) -> Result<[u8; KEY_LEN], KeyProviderError> {
        Ok(self.key)
    }
}

/// Load a raw 32-byte key file with a strict Unix mode check where supported.
fn load_key_file(path: &Path) -> Result<[u8; KEY_LEN], KeyProviderError> {
    let metadata = fs::metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(KeyProviderError::InsecurePermissions(mode));
        }
    }
    let len = metadata.len();
    if len != KEY_LEN as u64 {
        return Err(KeyProviderError::InvalidLength(len as usize));
    }
    let mut bytes = [0u8; KEY_LEN];
    fs::File::open(path)?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// An encrypted credential store backed by any [`KvStore`].
///
/// `new` takes the backing store and a boxed [`KeyProvider`]. The store is the
/// single source of truth: records are read from it on every operation, so the
/// in-memory state of the `KvStore` cannot drift from what is persisted.
pub struct CredentialStore<S: KvStore> {
    store: S,
    key_provider: Box<dyn KeyProvider>,
}

impl<S: KvStore> CredentialStore<S> {
    /// Wrap a backing store and key provider.
    pub fn new(store: S, key_provider: impl KeyProvider + 'static) -> Self {
        CredentialStore {
            store,
            key_provider: Box::new(key_provider),
        }
    }

    /// Add a new credential. Rejects a duplicate `(origin, username)` without
    /// writing anything. `nonce` must be unique for this key/record write.
    pub fn add(
        &mut self,
        credential: &Credential,
        nonce: &[u8; NONCE_LEN],
        checker: &CapabilityChecker,
        token_id: u64,
    ) -> Result<(), CredentialError> {
        let origin = parse_origin(&credential.origin)?;
        self.authorize(&origin, checker, token_id, Operation::CredentialWrite)?;
        let origin_key = origin.origin_key();
        let key = record_key(&origin_key, &credential.username);
        if self.store.get(&key).is_some() {
            return Err(CredentialError::Duplicate {
                origin: origin_key,
                username: credential.username.clone(),
            });
        }
        let cipher = self.cipher()?;
        let normalized = self.normalize(credential, &origin_key, None);
        let blob = seal(&cipher, &normalized, nonce)?;
        self.store.put(&key, &blob)?;
        Ok(())
    }

    /// Fetch one credential. Requires an exact-scope read capability.
    pub fn get(
        &self,
        origin: &Origin,
        username: &str,
        checker: &CapabilityChecker,
        token_id: u64,
    ) -> Result<Credential, CredentialError> {
        self.authorize(origin, checker, token_id, Operation::CredentialRead)?;
        let origin_key = origin.origin_key();
        let key = record_key(&origin_key, username);
        let stored = self
            .store
            .get(&key)
            .ok_or_else(|| CredentialError::NotFound {
                origin: origin_key.clone(),
                username: username.to_string(),
            })?;
        let cipher = self.cipher()?;
        open(&cipher, &stored, &origin_key, username)
    }

    /// Replace an existing credential. The stored `created_ms` is preserved;
    /// `updated_ms` comes from `credential`. The caller must supply a fresh
    /// nonce (distinct from the one used for the previous write).
    pub fn update(
        &mut self,
        credential: &Credential,
        nonce: &[u8; NONCE_LEN],
        checker: &CapabilityChecker,
        token_id: u64,
    ) -> Result<(), CredentialError> {
        let origin = parse_origin(&credential.origin)?;
        self.authorize(&origin, checker, token_id, Operation::CredentialWrite)?;
        let origin_key = origin.origin_key();
        let key = record_key(&origin_key, &credential.username);
        let cipher = self.cipher()?;
        let existing = self
            .store
            .get(&key)
            .ok_or_else(|| CredentialError::NotFound {
                origin: origin_key.clone(),
                username: credential.username.clone(),
            })?;
        let previous = open(&cipher, &existing, &origin_key, &credential.username)?;
        let normalized = self.normalize(credential, &origin_key, Some(previous.created_ms));
        let blob = seal(&cipher, &normalized, nonce)?;
        self.store.put(&key, &blob)?;
        Ok(())
    }

    /// Delete one credential. Returns `false` when no record existed.
    pub fn remove(
        &mut self,
        origin: &Origin,
        username: &str,
        checker: &CapabilityChecker,
        token_id: u64,
    ) -> Result<bool, CredentialError> {
        self.authorize(origin, checker, token_id, Operation::CredentialWrite)?;
        Ok(self
            .store
            .delete(&record_key(&origin.origin_key(), username))?)
    }

    /// List every readable credential for `origin`, sorted by username then
    /// origin (deterministic across reopen and backing-store implementation).
    /// Records that fail authentication or decoding are **skipped** — this is
    /// the tolerant path used for corrupted-KV recovery; use
    /// [`CredentialStore::purge_corrupt`] to delete them permanently.
    pub fn list_by_origin(
        &self,
        origin: &Origin,
        checker: &CapabilityChecker,
        token_id: u64,
    ) -> Result<Vec<Credential>, CredentialError> {
        self.authorize(origin, checker, token_id, Operation::CredentialRead)?;
        let origin_key = origin.origin_key();
        let prefix = origin_prefix(&origin_key);
        let cipher = self.cipher()?;
        let mut out = Vec::new();
        for key in self.store.keys_with_prefix(&prefix) {
            let (key_origin, username) = match decode_record_key(&key) {
                Some(pair) => pair,
                None => continue,
            };
            if key_origin != origin_key {
                continue;
            }
            let stored = match self.store.get(&key) {
                Some(bytes) => bytes,
                None => continue,
            };
            if let Ok(credential) = open(&cipher, &stored, &origin_key, &username) {
                out.push(credential);
            }
        }
        out.sort_by(|a, b| {
            a.username
                .cmp(&b.username)
                .then_with(|| a.origin.cmp(&b.origin))
        });
        Ok(out)
    }

    /// Canonical origin keys that currently have at least one credential
    /// record (cleartext routing metadata only; no decryption, no capability
    /// check). Sorted ascending.
    pub fn origins(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for key in self.store.keys_with_prefix(PREFIX) {
            if let Some((origin, _)) = decode_record_key(&key) {
                set.insert(origin);
            }
        }
        set.into_iter().collect()
    }

    /// Number of well-formed credential keys (including unreadable ones).
    pub fn len(&self) -> usize {
        self.store
            .keys_with_prefix(PREFIX)
            .into_iter()
            .filter(|k| decode_record_key(k).is_some())
            .count()
    }

    /// `true` when there are no credential keys.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Delete all credential records that cannot be authenticated or decoded.
    /// Returns the number of records removed. Malformed keys are ignored.
    pub fn purge_corrupt(&mut self) -> Result<usize, CredentialError> {
        let cipher = self.cipher()?;
        let keys: Vec<Vec<u8>> = self
            .store
            .keys_with_prefix(PREFIX)
            .into_iter()
            .filter(|k| decode_record_key(k).is_some())
            .collect();
        let mut removed = 0usize;
        for key in keys {
            let (origin, username) = match decode_record_key(&key) {
                Some(pair) => pair,
                None => continue,
            };
            let readable = match self.store.get(&key) {
                Some(bytes) => open(&cipher, &bytes, &origin, &username).is_ok(),
                None => false,
            };
            if !readable && self.store.delete(&key)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Make all writes durable through the backing store.
    pub fn flush(&mut self) -> io::Result<()> {
        self.store.flush()
    }

    /// Borrow the backing store (e.g. to inspect raw bytes in tests).
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Mutably borrow the backing store. Intended for maintenance/tools (for
    /// example injecting a deliberately damaged record in tests); normal
    /// callers should use the credential API, which maintains AAD binding.
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    fn cipher(&self) -> Result<ChaCha20Poly1305, CredentialError> {
        let key = self.key_provider.key()?;
        Ok(ChaCha20Poly1305::new(&chacha20poly1305::Key::from(key)))
    }

    fn normalize(
        &self,
        credential: &Credential,
        origin_key: &str,
        created_ms: Option<u64>,
    ) -> Credential {
        let mut normalized = credential.clone();
        normalized.origin = origin_key.to_string();
        if let Some(ms) = created_ms {
            normalized.created_ms = ms;
        }
        normalized
    }

    fn authorize(
        &self,
        origin: &Origin,
        checker: &CapabilityChecker,
        token_id: u64,
        operation: Operation,
    ) -> Result<(), CredentialError> {
        match checker.check_exact_origin(token_id, origin, operation) {
            CheckResult::Allow => Ok(()),
            CheckResult::Deny(reason) => Err(CredentialError::CapabilityDenied(reason)),
        }
    }
}

/// Parse and validate a credential origin, returning its canonical key.
fn parse_origin(value: &str) -> Result<Origin, CredentialError> {
    Origin::parse(value).map_err(|_| CredentialError::InvalidOrigin(value.to_string()))
}

/// Length-prefixed plaintext encoding of a full credential.
fn encode_credential(credential: &Credential) -> Vec<u8> {
    let mut out = Vec::new();
    enc_str(&mut out, &credential.origin);
    enc_str(&mut out, &credential.username);
    enc_str(&mut out, &credential.password);
    enc_str(&mut out, &credential.display_name);
    enc_u64(&mut out, credential.created_ms);
    enc_u64(&mut out, credential.updated_ms);
    out
}

/// Defensive decode; re-encoding rejects trailing/non-canonical bytes.
fn decode_credential(bytes: &[u8]) -> Option<Credential> {
    let mut d = Dec::new(bytes);
    let credential = Credential {
        origin: d.str()?,
        username: d.str()?,
        password: d.str()?,
        display_name: d.str()?,
        created_ms: d.u64()?,
        updated_ms: d.u64()?,
    };
    if encode_credential(&credential) == bytes {
        Some(credential)
    } else {
        None
    }
}

/// KV key for one `(origin, username)` pair.
fn record_key(origin: &str, username: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(PREFIX.len() + 8 + origin.len() + username.len());
    out.extend_from_slice(PREFIX);
    enc_str(&mut out, origin);
    enc_str(&mut out, username);
    out
}

/// Prefix covering all credentials of one origin.
fn origin_prefix(origin: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(PREFIX.len() + 4 + origin.len());
    out.extend_from_slice(PREFIX);
    enc_str(&mut out, origin);
    out
}

/// Decode a KV key, rejecting trailing or non-canonical bytes.
fn decode_record_key(key: &[u8]) -> Option<(String, String)> {
    let rest = key.strip_prefix(PREFIX)?;
    let mut d = Dec::new(rest);
    let origin = d.str()?;
    let username = d.str()?;
    if record_key(&origin, &username) == key {
        Some((origin, username))
    } else {
        None
    }
}

/// Derive the fixed-size AAD that binds a record to its origin and username.
fn aad(origin: &str, username: &str) -> [u8; 32] {
    let mut context = Vec::with_capacity(AAD_DOMAIN.len() + 8 + origin.len() + username.len());
    context.extend_from_slice(AAD_DOMAIN);
    enc_str(&mut context, origin);
    enc_str(&mut context, username);
    let digest = Sha256::digest(&context);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Seal a credential into `[version][nonce][ciphertext || tag]`.
fn seal(
    cipher: &ChaCha20Poly1305,
    credential: &Credential,
    nonce: &[u8; NONCE_LEN],
) -> Result<Vec<u8>, CredentialError> {
    let plaintext = encode_credential(credential);
    let aad_bytes = aad(&credential.origin, &credential.username);
    let ciphertext = cipher
        .encrypt(
            &Nonce::from(*nonce),
            Payload {
                msg: &plaintext,
                aad: &aad_bytes,
            },
        )
        .map_err(|_| CredentialError::AuthenticationFailed)?;
    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.push(CREDENTIAL_FORMAT_VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Authenticate, decrypt and decode a stored blob for a known lookup key.
fn open(
    cipher: &ChaCha20Poly1305,
    stored: &[u8],
    origin: &str,
    username: &str,
) -> Result<Credential, CredentialError> {
    if stored.len() < HEADER_LEN + TAG_LEN || stored[0] != CREDENTIAL_FORMAT_VERSION {
        return Err(CredentialError::CorruptEncoding);
    }
    let nonce = &stored[1..HEADER_LEN];
    let ciphertext = &stored[HEADER_LEN..];
    let nonce_array = Nonce::try_from(nonce).map_err(|_| CredentialError::CorruptEncoding)?;
    let aad_bytes = aad(origin, username);
    let plaintext = cipher
        .decrypt(
            &nonce_array,
            Payload {
                msg: ciphertext,
                aad: &aad_bytes,
            },
        )
        .map_err(|_| CredentialError::AuthenticationFailed)?;
    let credential = decode_credential(&plaintext).ok_or(CredentialError::CorruptEncoding)?;
    if credential.origin != origin || credential.username != username {
        return Err(CredentialError::AuthenticationFailed);
    }
    Ok(credential)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential(origin_s: &str, user: &str) -> Credential {
        Credential::new(origin_s, user, "p@ssword", "Label", 100, 200)
    }

    #[test]
    fn aad_and_key_encoding_are_unambiguous() {
        let a = aad("https://a.example", "bc");
        let b = aad("https://a", "examplebc");
        assert_ne!(a, b);
    }

    #[test]
    fn key_encoding_round_trips() {
        let k = record_key("https://a.example", "user");
        assert_eq!(
            decode_record_key(&k),
            Some(("https://a.example".to_string(), "user".to_string()))
        );
    }

    #[test]
    fn credential_encoding_round_trips() {
        let c = credential("https://a.example", "user");
        assert_eq!(decode_credential(&encode_credential(&c)), Some(c));
    }

    #[test]
    fn decode_rejects_trailing_and_truncated_bytes() {
        let c = credential("https://a.example", "user");
        let bytes = encode_credential(&c);
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(decode_credential(&trailing), None);
        assert_eq!(decode_credential(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn seal_open_round_trip_direct() {
        let cipher = ChaCha20Poly1305::new(&chacha20poly1305::Key::from([3u8; KEY_LEN]));
        let c = credential("https://a.example", "user");
        let blob = seal(&cipher, &c, &[9u8; NONCE_LEN]).unwrap();
        assert!(blob.len() >= HEADER_LEN + TAG_LEN);
        assert_eq!(
            open(&cipher, &blob, "https://a.example", "user").unwrap(),
            c
        );
    }

    #[test]
    fn open_rejects_bad_version_and_short_blob() {
        let cipher = ChaCha20Poly1305::new(&chacha20poly1305::Key::from([3u8; KEY_LEN]));
        assert_eq!(
            open(&cipher, &[9u8; 4], "https://a.example", "user"),
            Err(CredentialError::CorruptEncoding)
        );
        let mut blob = vec![CREDENTIAL_FORMAT_VERSION + 1];
        blob.extend_from_slice(&[0u8; HEADER_LEN + TAG_LEN]);
        assert_eq!(
            open(&cipher, &blob, "https://a.example", "user"),
            Err(CredentialError::CorruptEncoding)
        );
    }

    #[test]
    fn open_rejects_wrong_aad_and_wrong_key() {
        let key = [3u8; KEY_LEN];
        let cipher_a = ChaCha20Poly1305::new(&chacha20poly1305::Key::from(key));
        let cipher_b = ChaCha20Poly1305::new(&chacha20poly1305::Key::from([4u8; KEY_LEN]));
        let c = credential("https://a.example", "user");
        let blob = seal(&cipher_a, &c, &[9u8; NONCE_LEN]).unwrap();
        assert_eq!(
            open(&cipher_a, &blob, "https://a.example", "other"),
            Err(CredentialError::AuthenticationFailed)
        );
        assert_eq!(
            open(&cipher_b, &blob, "https://a.example", "user"),
            Err(CredentialError::AuthenticationFailed)
        );
    }
}
