//! Integration tests for `gudea_storage::webstorage`:
//! isolation, quota, persistence, deletion, deterministic order, corruption.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_security::Origin;
use gudea_storage::kv::KvEngine;
use gudea_storage::{StorageArea, WebStorage, WebStorageError};

const Q: u64 = 1_000_000;

fn scratch(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gudea-webstorage-{}-{}-{}-{}",
        tag,
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn origin(url: &str) -> Origin {
    Origin::parse(url).unwrap()
}

#[test]
fn local_set_and_get_in_memory() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    assert!(ws.is_private());
    assert!(ws.get(&o, StorageArea::Local, "k").is_none());
    ws.set(&o, StorageArea::Local, "k", "v").unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("v"));
    assert_eq!(ws.length(&o, StorageArea::Local), 1);
    assert_eq!(ws.used_bytes(&o, StorageArea::Local), 2);
}

#[test]
fn session_set_and_get_in_memory() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Session, "s", "value").unwrap();
    assert_eq!(ws.get(&o, StorageArea::Session, "s"), Some("value"));
    assert!(ws.get(&o, StorageArea::Local, "s").is_none());
}

#[test]
fn origin_isolation_same_namespace() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let a = origin("https://a.example");
    let b = origin("https://b.example");
    ws.set(&a, StorageArea::Local, "key", "A").unwrap();
    ws.set(&b, StorageArea::Local, "key", "B").unwrap();
    assert_eq!(ws.get(&a, StorageArea::Local, "key"), Some("A"));
    assert_eq!(ws.get(&b, StorageArea::Local, "key"), Some("B"));
    assert_eq!(ws.length(&a, StorageArea::Local), 1);
    assert_eq!(ws.length(&b, StorageArea::Local), 1);
}

#[test]
fn origin_canonicalization_shares_compartment() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let a = origin("https://EXAMPLE.com.:443/path?x=1");
    let b = origin("https://example.com/other");
    assert_eq!(a.origin_key(), b.origin_key());
    ws.set(&a, StorageArea::Local, "k", "shared").unwrap();
    assert_eq!(ws.get(&b, StorageArea::Local, "k"), Some("shared"));
    assert_eq!(ws.origins(), vec![a.origin_key()]);
}

#[test]
fn origin_isolation_by_scheme_port_and_host() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let host = origin("https://example.com");
    let scheme = origin("http://example.com");
    let port = origin("https://example.com:8443");
    let other = origin("https://other.example");
    for o in [&host, &scheme, &port, &other] {
        ws.set(o, StorageArea::Local, "k", o.origin_key().as_str())
            .unwrap();
    }
    assert_eq!(
        ws.get(&host, StorageArea::Local, "k"),
        Some("https://example.com")
    );
    assert_eq!(
        ws.get(&scheme, StorageArea::Local, "k"),
        Some("http://example.com")
    );
    assert_eq!(
        ws.get(&port, StorageArea::Local, "k"),
        Some("https://example.com:8443")
    );
    assert_eq!(
        ws.get(&other, StorageArea::Local, "k"),
        Some("https://other.example")
    );
    assert_eq!(ws.origins().len(), 4);
}

#[test]
fn namespace_isolation_same_origin_same_key() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "k", "local-value").unwrap();
    ws.set(&o, StorageArea::Session, "k", "session-value")
        .unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("local-value"));
    assert_eq!(ws.get(&o, StorageArea::Session, "k"), Some("session-value"));
}

#[test]
fn namespace_clear_is_independent() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "a", "1").unwrap();
    ws.set(&o, StorageArea::Session, "b", "2").unwrap();
    assert_eq!(ws.clear(&o, StorageArea::Local).unwrap(), 1);
    assert_eq!(ws.length(&o, StorageArea::Local), 0);
    assert_eq!(ws.get(&o, StorageArea::Session, "b"), Some("2"));
    assert_eq!(ws.clear(&o, StorageArea::Session).unwrap(), 1);
    assert_eq!(ws.length(&o, StorageArea::Session), 0);
}

#[test]
fn remove_key_returns_presence_and_persists() {
    let dir = scratch("remove-key");
    let path = dir.join("ws.log");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        let o = origin("https://example.com");
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
        assert!(ws.remove(&o, StorageArea::Local, "k").unwrap());
        assert!(!ws.remove(&o, StorageArea::Local, "k").unwrap());
        assert!(ws.get(&o, StorageArea::Local, "k").is_none());
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&origin("https://example.com"), StorageArea::Local));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn remove_missing_key_is_noop() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    assert!(!ws.remove(&o, StorageArea::Local, "absent").unwrap());
    assert!(!ws.remove(&o, StorageArea::Session, "absent").unwrap());
    assert!(ws.is_empty(&o, StorageArea::Local));
}

#[test]
fn clear_compartment_returns_count_and_persists() {
    let dir = scratch("clear-count");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        for k in ["a", "b", "c"] {
            ws.set(&o, StorageArea::Local, k, "v").unwrap();
        }
        assert_eq!(ws.clear(&o, StorageArea::Local).unwrap(), 3);
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.length(&o, StorageArea::Local), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clear_missing_compartment_is_noop() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    assert_eq!(ws.clear(&o, StorageArea::Local).unwrap(), 0);
    assert_eq!(ws.clear(&o, StorageArea::Session).unwrap(), 0);
}

#[test]
fn length_and_key_index_deterministic_order() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    for k in ["zebra", "alpha", "middle", "beta"] {
        ws.set(&o, StorageArea::Local, k, "v").unwrap();
    }
    assert_eq!(ws.length(&o, StorageArea::Local), 4);
    assert_eq!(
        ws.keys(&o, StorageArea::Local),
        vec!["alpha", "beta", "middle", "zebra"]
    );
    assert_eq!(ws.key(&o, StorageArea::Local, 0), Some("alpha"));
    assert_eq!(ws.key(&o, StorageArea::Local, 3), Some("zebra"));
}

#[test]
fn iteration_order_stable_across_reopen() {
    let dir = scratch("iter-order");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        for k in ["z", "a", "m", "b"] {
            ws.set(&o, StorageArea::Local, k, "v").unwrap();
        }
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.keys(&o, StorageArea::Local), vec!["a", "b", "m", "z"]);
    assert_eq!(ws.key(&o, StorageArea::Local, 1), Some("b"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn key_out_of_range_returns_none() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "only", "v").unwrap();
    assert_eq!(ws.key(&o, StorageArea::Local, 1), None);
    assert_eq!(ws.key(&o, StorageArea::Local, usize::MAX), None);
    let empty = origin("https://empty.example");
    assert_eq!(ws.key(&empty, StorageArea::Local, 0), None);
}

#[test]
fn local_persists_across_reopen() {
    let dir = scratch("persist");
    let path = dir.join("ws.log");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        let o = origin("https://example.com");
        ws.set(&o, StorageArea::Local, "k", "durable").unwrap();
        ws.flush().unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(
        ws.get(&origin("https://example.com"), StorageArea::Local, "k"),
        Some("durable")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_does_not_persist_across_reopen() {
    let dir = scratch("session-volatile");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Session, "k", "volatile").unwrap();
        ws.flush().unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&o, StorageArea::Session));
    assert!(ws.get(&o, StorageArea::Session, "k").is_none());
    assert!(ws.origins().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn overwrite_persists_latest_value() {
    let dir = scratch("overwrite");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "first").unwrap();
        ws.set(&o, StorageArea::Local, "k", "second").unwrap();
        ws.set(&o, StorageArea::Local, "k", "third").unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("third"));
    assert_eq!(ws.length(&o, StorageArea::Local), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn local_remove_persists_tombstone() {
    let dir = scratch("tombstone");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
    }
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        assert!(ws.remove(&o, StorageArea::Local, "k").unwrap());
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&o, StorageArea::Local));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn local_clear_persists() {
    let dir = scratch("clear-persist");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        for k in ["a", "b"] {
            ws.set(&o, StorageArea::Local, k, "v").unwrap();
        }
        ws.clear(&o, StorageArea::Local).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.length(&o, StorageArea::Local), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn origins_enumerates_all_origin_area_combinations() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let a = origin("https://a.example");
    let b = origin("https://b.example");
    ws.set(&b, StorageArea::Session, "s", "v").unwrap();
    ws.set(&a, StorageArea::Local, "l", "v").unwrap();
    ws.set(&a, StorageArea::Session, "s", "v").unwrap();
    let mut expected = vec![a.origin_key(), b.origin_key()];
    expected.sort();
    assert_eq!(ws.origins(), expected);
}

#[test]
fn remove_origin_deletes_both_namespaces_and_persists() {
    let dir = scratch("remove-origin");
    let path = dir.join("ws.log");
    let a = origin("https://a.example");
    let b = origin("https://b.example");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&a, StorageArea::Local, "l", "v").unwrap();
        ws.set(&a, StorageArea::Session, "s", "v").unwrap();
        ws.set(&b, StorageArea::Local, "keep", "v").unwrap();
        assert!(ws.remove_origin(&a).unwrap());
        assert!(ws.is_empty(&a, StorageArea::Local));
        assert!(ws.is_empty(&a, StorageArea::Session));
        assert_eq!(ws.get(&b, StorageArea::Local, "keep"), Some("v"));
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&a, StorageArea::Local));
    assert!(ws.is_empty(&a, StorageArea::Session));
    assert_eq!(ws.get(&b, StorageArea::Local, "keep"), Some("v"));
    assert_eq!(ws.origins(), vec![b.origin_key()]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn remove_origin_absent_returns_false() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    assert!(!ws.remove_origin(&origin("https://absent.example")).unwrap());
}

#[test]
fn remove_origin_key_matches_enumerated_string() {
    let dir = scratch("remove-keystr");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
        let listed = ws.origins();
        assert_eq!(listed, vec![o.origin_key()]);
        assert!(ws.remove_origin_key(&listed[0]).unwrap());
        assert!(!ws.remove_origin_key(&listed[0]).unwrap());
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.origins().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn quota_exceeded_typed_error() {
    let mut ws = WebStorage::in_memory(6).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "k", "12345").unwrap(); // 1 + 5 = 6
    let err = ws.set(&o, StorageArea::Local, "k", "123456").unwrap_err(); // 1 + 6 = 7
    assert_eq!(
        err,
        WebStorageError::QuotaExceeded {
            area: StorageArea::Local,
            origin: o.origin_key(),
            used: 6,
            attempted: 7,
            limit: 6,
        }
    );
    // The failed write left the original value intact.
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("12345"));
    assert_eq!(ws.used_bytes(&o, StorageArea::Local), 6);
}

#[test]
fn quota_replacing_value_within_limit() {
    let mut ws = WebStorage::in_memory(6).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "k", "12345").unwrap();
    // Same-size and smaller replacements are allowed.
    ws.set(&o, StorageArea::Local, "k", "abcde").unwrap();
    ws.set(&o, StorageArea::Local, "k", "x").unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("x"));
    assert_eq!(ws.used_bytes(&o, StorageArea::Local), 2);
}

#[test]
fn quota_counts_key_and_value_bytes() {
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "abcd", "efghij").unwrap();
    assert_eq!(ws.used_bytes(&o, StorageArea::Local), 10);
    ws.set(&o, StorageArea::Session, "x", "y").unwrap();
    assert_eq!(ws.used_bytes(&o, StorageArea::Session), 2);
    assert_eq!(ws.quota(), Q);
}

#[test]
fn quota_is_per_compartment() {
    let mut ws = WebStorage::in_memory(6).unwrap();
    let a = origin("https://a.example");
    let b = origin("https://b.example");
    ws.set(&a, StorageArea::Local, "k", "12345").unwrap(); // fills A
    assert!(matches!(
        ws.set(&a, StorageArea::Local, "z", "x"),
        Err(WebStorageError::QuotaExceeded { .. })
    ));
    // B has its own quota and is unaffected.
    ws.set(&b, StorageArea::Local, "k", "12345").unwrap();
    // So does A's session compartment.
    ws.set(&a, StorageArea::Session, "k", "12345").unwrap();
    assert_eq!(ws.used_bytes(&a, StorageArea::Local), 6);
    assert_eq!(ws.used_bytes(&b, StorageArea::Local), 6);
    assert_eq!(ws.used_bytes(&a, StorageArea::Session), 6);
}

#[test]
fn quota_enforced_for_session() {
    let mut ws = WebStorage::in_memory(4).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Session, "ab", "cd").unwrap(); // 4 bytes
    let err = ws.set(&o, StorageArea::Session, "ab", "cde").unwrap_err();
    assert!(matches!(
        err,
        WebStorageError::QuotaExceeded {
            area: StorageArea::Session,
            ..
        }
    ));
    assert_eq!(ws.get(&o, StorageArea::Session, "ab"), Some("cd"));
}

#[test]
fn quota_remove_frees_space() {
    let mut ws = WebStorage::in_memory(6).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "k", "12345").unwrap();
    assert!(matches!(
        ws.set(&o, StorageArea::Local, "other", "v"),
        Err(WebStorageError::QuotaExceeded { .. })
    ));
    ws.remove(&o, StorageArea::Local, "k").unwrap();
    ws.set(&o, StorageArea::Local, "other", "v").unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "other"), Some("v"));
}

#[test]
fn quota_set_quota_affects_future_writes() {
    let mut ws = WebStorage::in_memory(100).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "k", "abc").unwrap();
    ws.set_quota(3);
    assert_eq!(ws.quota(), 3);
    // Existing 4-byte entry is not evicted, but a growth is rejected.
    assert!(matches!(
        ws.set(&o, StorageArea::Local, "k", "abcd"),
        Err(WebStorageError::QuotaExceeded { limit: 3, .. })
    ));
    ws.set(&o, StorageArea::Local, "k", "a").unwrap();
}

fn raw_local_value(path: &std::path::Path) -> (Vec<u8>, Vec<u8>) {
    let kv = KvEngine::open(path).unwrap();
    let keys = kv.keys_with_prefix(b"GWS1/");
    assert_eq!(keys.len(), 1, "expected exactly one local record");
    let key = keys[0].clone();
    let value = kv.get(&key).unwrap().to_vec();
    (key, value)
}

#[test]
fn corrupt_envelope_magic_is_skipped() {
    let dir = scratch("corrupt-magic");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
    }
    let (key, mut value) = raw_local_value(&path);
    value[0] ^= 0xFF;
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(&key, &value).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&o, StorageArea::Local));
    assert!(ws.origins().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wrong_version_envelope_is_skipped() {
    let dir = scratch("corrupt-version");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
    }
    let (key, mut value) = raw_local_value(&path);
    value[4] = 99; // version bytes are little-endian at offset 4
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(&key, &value).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&o, StorageArea::Local));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_checksum_is_skipped() {
    let dir = scratch("corrupt-checksum");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "v").unwrap();
    }
    let (key, mut value) = raw_local_value(&path);
    let last = value.len() - 1;
    value[last] ^= 0x01;
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(&key, &value).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert!(ws.is_empty(&o, StorageArea::Local));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unparseable_kv_key_is_skipped() {
    let dir = scratch("bad-key");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "good", "v").unwrap();
    }
    let (_, valid_value) = raw_local_value(&path);
    {
        let mut kv = KvEngine::open(&path).unwrap();
        // A key with the prefix but no decodable origin/name pair.
        kv.put(b"GWS1/garbage", &valid_value).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "good"), Some("v"));
    assert_eq!(ws.length(&o, StorageArea::Local), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn torn_tail_does_not_lose_valid_data() {
    let dir = scratch("torn-tail");
    let path = dir.join("ws.log");
    let o = origin("https://example.com");
    {
        let mut ws = WebStorage::open(&path, Q).unwrap();
        ws.set(&o, StorageArea::Local, "k", "ok").unwrap();
        ws.flush().unwrap();
    }
    {
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&[0xDE, 0xAD, 0xBE, 0xEF]).unwrap();
    }
    let ws = WebStorage::open(&path, Q).unwrap();
    assert_eq!(ws.get(&o, StorageArea::Local, "k"), Some("ok"));
    assert_eq!(ws.length(&o, StorageArea::Local), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn in_memory_mode_creates_no_files() {
    let dir = scratch("no-files");
    let mut ws = WebStorage::in_memory(Q).unwrap();
    let o = origin("https://example.com");
    ws.set(&o, StorageArea::Local, "l", "v").unwrap();
    ws.set(&o, StorageArea::Session, "s", "v").unwrap();
    ws.flush().unwrap();
    assert!(ws.is_private());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    drop(ws);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&dir);
}
