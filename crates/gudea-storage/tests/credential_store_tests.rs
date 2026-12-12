//! Integration tests for the encrypted password-manager store.
//!
//! These exercise the public API only: authenticated encryption at rest,
//! typed tamper rejection, deterministic ordering, duplicate rejection,
//! origin-exact capability gating, key providers, and corrupted-KV recovery.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_security::{Capability, CapabilityChecker, DenyReason, Operation, Origin, OriginScope};
use gudea_storage::kv::{KvEngine, KvStore};
use gudea_storage::{
    Credential, CredentialError, CredentialStore, FileKey, InMemoryKey, KeyProvider,
    KeyProviderError, MemoryKv, CREDENTIAL_FORMAT_VERSION, KEY_LEN, NONCE_LEN, TAG_LEN,
};

const VAULT: &str = "https://vault.example";
const OTHER: &str = "https://other.example";

fn origin(s: &str) -> Origin {
    Origin::parse(s).unwrap()
}

fn v() -> Origin {
    origin(VAULT)
}

fn key() -> [u8; KEY_LEN] {
    [0x42; KEY_LEN]
}

fn nonce(n: u8) -> [u8; NONCE_LEN] {
    [n; NONCE_LEN]
}

fn credential(user: &str) -> Credential {
    Credential::new(VAULT, user, "s3cret-p@ss", "Work account", 1_000, 2_000)
}

fn cap(token: u64, o: &Origin, ops: &[Operation]) -> Capability {
    Capability::new(token, OriginScope::Exact(o.clone()), ops)
}

fn checker(caps: Vec<Capability>) -> CapabilityChecker {
    let mut c = CapabilityChecker::new();
    for item in caps {
        c.grant(item);
    }
    c
}

fn rw(o: &Origin, token: u64) -> CapabilityChecker {
    checker(vec![cap(
        token,
        o,
        &[Operation::CredentialRead, Operation::CredentialWrite],
    )])
}

fn read(o: &Origin, token: u64) -> CapabilityChecker {
    checker(vec![cap(token, o, &[Operation::CredentialRead])])
}

fn write(o: &Origin, token: u64) -> CapabilityChecker {
    checker(vec![cap(token, o, &[Operation::CredentialWrite])])
}

fn store_with(k: [u8; KEY_LEN]) -> CredentialStore<MemoryKv> {
    CredentialStore::new(MemoryKv::new(), InMemoryKey::new(k))
}

fn default_store() -> CredentialStore<MemoryKv> {
    store_with(key())
}

fn add<S: KvStore>(s: &mut CredentialStore<S>, c: &Credential, n: u8) {
    let o = origin(&c.origin);
    s.add(c, &nonce(n), &rw(&o, 1), 1).unwrap();
}

/// Read a raw KV value as an owned Vec (avoids inherent-vs-trait method
/// ambiguity on concrete backing stores).
fn raw<S: KvStore>(s: &CredentialStore<S>, key: &[u8]) -> Vec<u8> {
    s.store().get(key).expect("raw value must exist")
}

fn first_key<S: KvStore>(s: &CredentialStore<S>) -> Vec<u8> {
    s.store()
        .keys_with_prefix(b"GCM1/")
        .into_iter()
        .next()
        .expect("expected a credential key")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("gudea-cred-{}-{}-{}", tag, std::process::id(), n));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// --- round trips and CRUD -------------------------------------------------

#[test]
fn add_then_get_round_trip() {
    let mut s = default_store();
    let c = credential("alice");
    add(&mut s, &c, 1);
    assert_eq!(s.get(&v(), "alice", &read(&v(), 1), 1).unwrap(), c);
}

#[test]
fn get_preserves_every_field() {
    let mut s = default_store();
    let c = Credential::new(VAULT, "bob", "P@55", "Bob's account", 123, 456);
    add(&mut s, &c, 2);
    let got = s.get(&v(), "bob", &read(&v(), 1), 1).unwrap();
    assert_eq!(got.origin, VAULT);
    assert_eq!(got.username, "bob");
    assert_eq!(got.password, "P@55");
    assert_eq!(got.display_name, "Bob's account");
    assert_eq!(got.created_ms, 123);
    assert_eq!(got.updated_ms, 456);
}

#[test]
fn list_by_origin_empty_initially() {
    let s = default_store();
    assert!(s
        .list_by_origin(&v(), &read(&v(), 1), 1)
        .unwrap()
        .is_empty());
    assert!(s.is_empty());
}

#[test]
fn list_by_origin_returns_added_credentials() {
    let mut s = default_store();
    add(&mut s, &credential("carol"), 3);
    let list = s.list_by_origin(&v(), &read(&v(), 1), 1).unwrap();
    assert_eq!(list, vec![credential("carol")]);
    assert_eq!(s.len(), 1);
}

#[test]
fn list_ordering_is_deterministic_by_username() {
    let mut s = default_store();
    for (user, n) in [("zoe", 1), ("amy", 2), ("mike", 3), ("bob", 4)] {
        add(&mut s, &credential(user), n);
    }
    let names: Vec<String> = s
        .list_by_origin(&v(), &read(&v(), 1), 1)
        .unwrap()
        .into_iter()
        .map(|c| c.username)
        .collect();
    assert_eq!(names, vec!["amy", "bob", "mike", "zoe"]);
}

#[test]
fn update_changes_secret_and_updated_ms() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 5);
    let mut changed = credential("alice");
    changed.password = "new-secret".into();
    changed.updated_ms = 9_999;
    s.update(&changed, &nonce(6), &rw(&v(), 1), 1).unwrap();
    let got = s.get(&v(), "alice", &read(&v(), 1), 1).unwrap();
    assert_eq!(got.password, "new-secret");
    assert_eq!(got.updated_ms, 9_999);
}

#[test]
fn update_preserves_created_ms() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 7);
    let mut changed = credential("alice");
    changed.created_ms = 1; // caller-supplied value must be ignored
    changed.updated_ms = 8_888;
    s.update(&changed, &nonce(8), &rw(&v(), 1), 1).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1).unwrap().created_ms,
        1_000
    );
}

#[test]
fn update_rewrites_ciphertext() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 10);
    let before = raw(&s, &first_key(&s));
    let mut changed = credential("alice");
    changed.display_name = "Renamed".into();
    s.update(&changed, &nonce(11), &rw(&v(), 1), 1).unwrap();
    let after = raw(&s, &first_key(&s));
    assert_ne!(before, after);
}

#[test]
fn update_of_missing_is_not_found() {
    let mut s = default_store();
    let err = s
        .update(&credential("ghost"), &nonce(12), &rw(&v(), 1), 1)
        .unwrap_err();
    assert_eq!(
        err,
        CredentialError::NotFound {
            origin: VAULT.into(),
            username: "ghost".into()
        }
    );
}

#[test]
fn remove_returns_true_then_false() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 13);
    assert!(s.remove(&v(), "alice", &write(&v(), 1), 1).unwrap());
    assert!(!s.remove(&v(), "alice", &write(&v(), 1), 1).unwrap());
    assert!(s.is_empty());
}

#[test]
fn remove_then_get_is_not_found() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 14);
    s.remove(&v(), "alice", &write(&v(), 1), 1).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::NotFound {
            origin: VAULT.into(),
            username: "alice".into()
        })
    );
}

#[test]
fn origins_lists_distinct_canonical_origins() {
    let mut s = default_store();
    add(&mut s, &credential("a"), 15);
    let mut second = credential("b");
    second.origin = OTHER.into();
    add(&mut s, &second, 16);
    assert_eq!(s.origins(), vec![OTHER.to_string(), VAULT.to_string()]);
}

#[test]
fn origin_is_canonicalized_on_add() {
    let mut s = default_store();
    let c = Credential::new(
        "HTTPS://Vault.Example.:443/path?q=1",
        "alice",
        "pw",
        "label",
        1,
        2,
    );
    s.add(&c, &nonce(17), &rw(&v(), 1), 1).unwrap();
    assert!(s.get(&v(), "alice", &read(&v(), 1), 1).is_ok());
    assert_eq!(s.origins(), vec![VAULT.to_string()]);
}

#[test]
fn invalid_origin_is_rejected_on_add() {
    let mut s = default_store();
    let c = Credential::new("not a url", "alice", "pw", "label", 1, 2);
    assert_eq!(
        s.add(&c, &nonce(18), &rw(&v(), 1), 1),
        Err(CredentialError::InvalidOrigin("not a url".into()))
    );
}

// --- duplicate handling ---------------------------------------------------

#[test]
fn duplicate_origin_and_username_is_rejected() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 19);
    assert_eq!(
        s.add(&credential("alice"), &nonce(20), &rw(&v(), 1), 1),
        Err(CredentialError::Duplicate {
            origin: VAULT.into(),
            username: "alice".into()
        })
    );
    assert_eq!(s.len(), 1);
}

#[test]
fn duplicate_rejection_does_not_overwrite_existing_secret() {
    let mut s = default_store();
    let mut first = credential("alice");
    first.password = "original".into();
    add(&mut s, &first, 21);
    let mut second = credential("alice");
    second.password = "replacement".into();
    assert!(s.add(&second, &nonce(22), &rw(&v(), 1), 1).is_err());
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1).unwrap().password,
        "original"
    );
}

#[test]
fn same_username_different_origin_is_allowed() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 23);
    let mut other = credential("alice");
    other.origin = OTHER.into();
    let o = origin(OTHER);
    s.add(&other, &nonce(24), &rw(&o, 1), 1).unwrap();
    assert_eq!(s.len(), 2);
}

#[test]
fn same_origin_different_username_is_allowed() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 25);
    add(&mut s, &credential("bob"), 26);
    assert_eq!(s.len(), 2);
}

// --- encryption at rest ---------------------------------------------------

#[test]
fn no_plaintext_password_in_backing_store_value() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 27);
    let blob = raw(&s, &first_key(&s));
    assert!(!blob.windows(11).any(|w| w == b"s3cret-p@ss"));
}

#[test]
fn blob_has_version_nonce_and_tag() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 28);
    let blob = raw(&s, &first_key(&s));
    assert_eq!(blob[0], CREDENTIAL_FORMAT_VERSION);
    assert_eq!(&blob[1..1 + NONCE_LEN], &nonce(28));
    assert!(blob.len() >= 1 + NONCE_LEN + TAG_LEN);
}

#[test]
fn distinct_nonces_yield_distinct_ciphertexts() {
    let mut a = default_store();
    let mut b = default_store();
    add(&mut a, &credential("alice"), 29);
    add(&mut b, &credential("alice"), 30);
    assert_ne!(raw(&a, &first_key(&a)), raw(&b, &first_key(&b)));
    assert_eq!(
        a.get(&v(), "alice", &read(&v(), 1), 1).unwrap(),
        b.get(&v(), "alice", &read(&v(), 1), 1).unwrap()
    );
}

#[test]
fn nonce_is_recorded_and_used_on_decryption() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 31);
    let key = first_key(&s);
    let mut blob = raw(&s, &key);
    // Flipping a nonce byte must break authentication.
    blob[1] ^= 0x01;
    s.store_mut().put(&key, &blob).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

// --- tamper detection and wrong key --------------------------------------

#[test]
fn tampered_ciphertext_is_rejected_with_typed_error() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 32);
    let key = first_key(&s);
    let mut blob = raw(&s, &key);
    let last = blob.len() - 1;
    blob[last] ^= 0x40; // flip a Poly1305 tag byte
    s.store_mut().put(&key, &blob).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

#[test]
fn tampered_payload_byte_is_rejected() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 33);
    let key = first_key(&s);
    let mut blob = raw(&s, &key);
    let mid = 1 + NONCE_LEN;
    blob[mid] ^= 0x01;
    s.store_mut().put(&key, &blob).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

#[test]
fn bad_version_byte_is_corrupt_encoding() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 34);
    let key = first_key(&s);
    let mut blob = raw(&s, &key);
    blob[0] = 99;
    s.store_mut().put(&key, &blob).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::CorruptEncoding)
    );
}

#[test]
fn truncated_blob_is_corrupt_encoding() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 35);
    let key = first_key(&s);
    let mut blob = raw(&s, &key);
    blob.truncate(1 + NONCE_LEN + 2);
    s.store_mut().put(&key, &blob).unwrap();
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::CorruptEncoding)
    );
}

#[test]
fn swapping_blobs_between_keys_breaks_aad_binding() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 36);
    add(&mut s, &credential("bob"), 62);
    let keys = s.store().keys_with_prefix(b"GCM1/");
    let alice_key = keys.iter().find(|k| k.ends_with(b"alice")).unwrap().clone();
    let bob_key = keys.iter().find(|k| k.ends_with(b"bob")).unwrap().clone();
    let alice_blob = raw(&s, &alice_key);
    let bob_blob = raw(&s, &bob_key);
    s.store_mut().put(&alice_key, &bob_blob).unwrap();
    s.store_mut().put(&bob_key, &alice_blob).unwrap();
    // Each ciphertext is now under the other record's AAD context.
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
    assert_eq!(
        s.get(&v(), "bob", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

#[test]
fn wrong_key_is_rejected_at_get() {
    let mut s = store_with(key());
    add(&mut s, &credential("alice"), 37);
    // Rebuild the same backing bytes with a different key provider.
    let mut other_kv = MemoryKv::new();
    let k = first_key(&s);
    other_kv.put(&k, &raw(&s, &k)).unwrap();
    let other = CredentialStore::new(other_kv, InMemoryKey::new([0x11; KEY_LEN]));
    assert_eq!(
        other.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

#[test]
fn wrong_key_is_skipped_by_list() {
    let mut s = store_with(key());
    add(&mut s, &credential("alice"), 38);
    let mut other_kv = MemoryKv::new();
    let k = first_key(&s);
    other_kv.put(&k, &raw(&s, &k)).unwrap();
    let other = CredentialStore::new(other_kv, InMemoryKey::new([0x11; KEY_LEN]));
    assert!(other
        .list_by_origin(&v(), &read(&v(), 1), 1)
        .unwrap()
        .is_empty());
}

// --- key providers --------------------------------------------------------

#[test]
fn in_memory_key_from_slice_checks_length() {
    assert!(InMemoryKey::from_slice(&[0u8; KEY_LEN]).is_ok());
    assert_eq!(
        InMemoryKey::from_slice(&[0u8; 31]).unwrap_err(),
        KeyProviderError::InvalidLength(31)
    );
}

#[test]
fn in_memory_key_returns_the_same_bytes() {
    let provider = InMemoryKey::new([9u8; KEY_LEN]);
    assert_eq!(provider.key().unwrap(), [9u8; KEY_LEN]);
}

#[test]
fn file_key_loads_exactly_32_bytes() {
    let dir = TempDir::new("filekey");
    let path = dir.path().join("key.bin");
    let bytes = [3u8; KEY_LEN];
    fs::write(&path, bytes).unwrap();
    // On Unix `FileKey::open` rejects group/other-readable key files; the
    // default create mode (0o666 & ~umask) can be 0o644, so pin owner-only
    // access before opening under Unix (no-op on Windows).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let provider = FileKey::open(&path).unwrap();
    assert_eq!(provider.path(), path.as_path());
    assert_eq!(provider.key().unwrap(), bytes);
}

#[test]
fn file_key_rejects_wrong_length() {
    let dir = TempDir::new("filekey-badlen");
    let path = dir.path().join("short.bin");
    fs::write(&path, [1u8; 31]).unwrap();
    // Owner-only permissions so the Unix check passes and the length check
    // is what actually fires (see `file_key_loads_exactly_32_bytes`).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(
        FileKey::open(&path).unwrap_err(),
        KeyProviderError::InvalidLength(31)
    );
}

#[test]
fn file_key_missing_file_is_an_error() {
    let dir = TempDir::new("filekey-missing");
    assert!(matches!(
        FileKey::open(dir.path().join("nope.bin")),
        Err(KeyProviderError::Io(_))
    ));
}

#[cfg(unix)]
#[test]
fn file_key_rejects_loose_unix_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("filekey-perms");
    let path = dir.path().join("loose.bin");
    fs::write(&path, [5u8; KEY_LEN]).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        FileKey::open(&path),
        Err(KeyProviderError::InsecurePermissions(_))
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(FileKey::open(&path).is_ok());
}

#[test]
fn file_key_can_drive_the_store() {
    let dir = TempDir::new("filekey-store");
    let path = dir.path().join("key.bin");
    fs::write(&path, [6u8; KEY_LEN]).unwrap();
    // Owner-only permissions for the Unix check (see
    // `file_key_loads_exactly_32_bytes`); no-op on Windows.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut s = CredentialStore::new(MemoryKv::new(), FileKey::open(&path).unwrap());
    add(&mut s, &credential("alice"), 39);
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1).unwrap(),
        credential("alice")
    );
    let mut wrong = CredentialStore::new(MemoryKv::new(), InMemoryKey::new([7u8; KEY_LEN]));
    let k = first_key(&s);
    wrong.store_mut().put(&k, &raw(&s, &k)).unwrap();
    assert_eq!(
        wrong.get(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::AuthenticationFailed)
    );
}

// --- capability gating ----------------------------------------------------

#[test]
fn get_denied_by_default_without_capability() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 40);
    let empty = CapabilityChecker::new();
    assert_eq!(
        s.get(&v(), "alice", &empty, 1),
        Err(CredentialError::CapabilityDenied(DenyReason::UnknownToken(
            1
        )))
    );
}

#[test]
fn get_allowed_with_exact_origin_read_capability() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 41);
    assert!(s.get(&v(), "alice", &read(&v(), 1), 1).is_ok());
}

#[test]
fn get_denied_for_different_origin() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 42);
    assert_eq!(
        s.get(&v(), "alice", &read(&origin(OTHER), 1), 1),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OriginOutOfScope {
                token: 1,
                origin: VAULT.into(),
                scope: OriginScope::Exact(origin(OTHER)),
            }
        ))
    );
}

#[test]
fn get_denied_when_token_only_grants_write() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 43);
    assert_eq!(
        s.get(&v(), "alice", &write(&v(), 1), 1),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OperationNotGranted {
                token: 1,
                operation: Operation::CredentialRead,
            }
        ))
    );
}

#[test]
fn list_denied_without_capability() {
    let s = default_store();
    assert_eq!(
        s.list_by_origin(&v(), &CapabilityChecker::new(), 5),
        Err(CredentialError::CapabilityDenied(DenyReason::UnknownToken(
            5
        )))
    );
}

#[test]
fn list_denied_with_site_scope() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 44);
    let mut scoped = CapabilityChecker::new();
    scoped.grant(Capability::new(
        6,
        OriginScope::for_site(&v()),
        &[Operation::CredentialRead],
    ));
    assert_eq!(
        s.list_by_origin(&v(), &scoped, 6),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OriginOutOfScope {
                token: 6,
                origin: VAULT.into(),
                scope: OriginScope::for_site(&v()),
            }
        ))
    );
}

#[test]
fn list_denied_with_any_scope() {
    let s = default_store();
    let mut scoped = CapabilityChecker::new();
    scoped.grant(Capability::new(
        7,
        OriginScope::Any,
        &[Operation::CredentialRead],
    ));
    assert!(s
        .list_by_origin(&v(), &scoped, 7)
        .unwrap_err()
        .to_string()
        .contains("denied"));
}

#[test]
fn revoked_token_denies_read() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 45);
    let mut c = read(&v(), 8);
    assert!(s.get(&v(), "alice", &c, 8).is_ok());
    assert!(c.revoke(8));
    assert_eq!(
        s.get(&v(), "alice", &c, 8),
        Err(CredentialError::CapabilityDenied(DenyReason::UnknownToken(
            8
        )))
    );
}

#[test]
fn add_requires_write_capability() {
    let mut s = default_store();
    assert_eq!(
        s.add(&credential("alice"), &nonce(46), &read(&v(), 1), 1),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OperationNotGranted {
                token: 1,
                operation: Operation::CredentialWrite,
            }
        ))
    );
}

#[test]
fn update_requires_write_capability() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 47);
    assert_eq!(
        s.update(&credential("alice"), &nonce(48), &read(&v(), 1), 1),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OperationNotGranted {
                token: 1,
                operation: Operation::CredentialWrite,
            }
        ))
    );
}

#[test]
fn remove_requires_write_capability() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 49);
    assert_eq!(
        s.remove(&v(), "alice", &read(&v(), 1), 1),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OperationNotGranted {
                token: 1,
                operation: Operation::CredentialWrite,
            }
        ))
    );
}

#[test]
fn site_scoped_write_capability_is_rejected() {
    let mut s = default_store();
    let mut scoped = CapabilityChecker::new();
    scoped.grant(Capability::new(
        9,
        OriginScope::for_site(&v()),
        &[Operation::CredentialWrite],
    ));
    assert!(matches!(
        s.add(&credential("alice"), &nonce(50), &scoped, 9),
        Err(CredentialError::CapabilityDenied(
            DenyReason::OriginOutOfScope { .. }
        ))
    ));
}

// --- corrupted KV recovery ------------------------------------------------

#[test]
fn corrupted_record_is_skipped_by_list_but_others_survive() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 51);
    add(&mut s, &credential("bob"), 52);
    let key = {
        let keys = s.store().keys_with_prefix(b"GCM1/");
        keys.into_iter().find(|k| k.ends_with(b"alice")).unwrap()
    };
    let mut blob = raw(&s, &key);
    blob[1 + NONCE_LEN] ^= 0xFF;
    s.store_mut().put(&key, &blob).unwrap();
    let list = s.list_by_origin(&v(), &read(&v(), 1), 1).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].username, "bob");
}

#[test]
fn purge_corrupt_removes_only_bad_records() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 53);
    add(&mut s, &credential("bob"), 54);
    let key = {
        let keys = s.store().keys_with_prefix(b"GCM1/");
        keys.into_iter().find(|k| k.ends_with(b"alice")).unwrap()
    };
    s.store_mut().put(&key, b"garbage").unwrap();
    assert_eq!(s.purge_corrupt().unwrap(), 1);
    assert_eq!(s.len(), 1);
    assert_eq!(
        s.list_by_origin(&v(), &read(&v(), 1), 1).unwrap()[0].username,
        "bob"
    );
    assert_eq!(s.purge_corrupt().unwrap(), 0);
}

#[test]
fn purge_corrupt_removes_undecodable_key_entries() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 55);
    s.store_mut().put(b"GCM1/broken", b"junk").unwrap();
    // Malformed keys are ignored by `len`/`purge_corrupt`.
    assert_eq!(s.len(), 1);
    assert_eq!(s.purge_corrupt().unwrap(), 0);
}

#[test]
fn persistence_across_kvengine_reopen() {
    let dir = TempDir::new("persist");
    let path = dir.path().join("credentials.log");
    {
        let kv = KvEngine::open(&path).unwrap();
        let mut s = CredentialStore::new(kv, InMemoryKey::new(key()));
        add(&mut s, &credential("alice"), 56);
        s.flush().unwrap();
    }
    let kv = KvEngine::open(&path).unwrap();
    let s = CredentialStore::new(kv, InMemoryKey::new(key()));
    assert_eq!(
        s.get(&v(), "alice", &read(&v(), 1), 1).unwrap(),
        credential("alice")
    );
}

#[test]
fn tampered_record_survives_reopen_as_unreadable_then_purge() {
    let dir = TempDir::new("persist-tamper");
    let path = dir.path().join("credentials.log");
    {
        let kv = KvEngine::open(&path).unwrap();
        let mut s = CredentialStore::new(kv, InMemoryKey::new(key()));
        add(&mut s, &credential("alice"), 57);
        add(&mut s, &credential("bob"), 58);
        let key = {
            let keys = s.store().keys_with_prefix(b"GCM1/");
            keys.into_iter().find(|k| k.ends_with(b"alice")).unwrap()
        };
        let mut blob = raw(&s, &key);
        blob[1 + NONCE_LEN] ^= 0x01;
        s.store_mut().put(&key, &blob).unwrap();
        s.flush().unwrap();
    }
    {
        let kv = KvEngine::open(&path).unwrap();
        let mut s = CredentialStore::new(kv, InMemoryKey::new(key()));
        assert_eq!(
            s.get(&v(), "alice", &read(&v(), 1), 1),
            Err(CredentialError::AuthenticationFailed)
        );
        assert_eq!(s.purge_corrupt().unwrap(), 1);
        s.flush().unwrap();
    }
    let kv = KvEngine::open(&path).unwrap();
    let s = CredentialStore::new(kv, InMemoryKey::new(key()));
    assert_eq!(s.len(), 1);
    assert_eq!(
        s.get(&v(), "bob", &read(&v(), 1), 1).unwrap(),
        credential("bob")
    );
}

#[test]
fn kv_torn_tail_does_not_destroy_credentials() {
    let dir = TempDir::new("kv-tail");
    let path = dir.path().join("credentials.log");
    {
        let kv = KvEngine::open(&path).unwrap();
        let mut s = CredentialStore::new(kv, InMemoryKey::new(key()));
        add(&mut s, &credential("alice"), 59);
        s.flush().unwrap();
    }
    // Append a torn record directly to the log; KV recovery discards it.
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&[0x09, 0x00, 0x00]).unwrap();
    file.sync_all().unwrap();
    drop(file);
    let kv = KvEngine::open(&path).unwrap();
    let s = CredentialStore::new(kv, InMemoryKey::new(key()));
    assert!(s.get(&v(), "alice", &read(&v(), 1), 1).is_ok());
}

#[test]
fn flush_is_harmless_for_memory_backing() {
    let mut s = default_store();
    add(&mut s, &credential("alice"), 60);
    s.flush().unwrap();
    assert!(s.get(&v(), "alice", &read(&v(), 1), 1).is_ok());
}
