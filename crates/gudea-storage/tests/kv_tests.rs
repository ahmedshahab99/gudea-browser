//! Integration tests for `gudea_storage::kv` and `gudea_storage::memory`:
//! round-trips, torn-tail recovery, compaction, tombstones, private mode.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_storage::{KvEngine, KvStore, MemoryKv};

fn scratch(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gudea-storage-{}-{}-{}-{}",
        tag,
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn kv_round_trip_and_prefix() {
    let dir = scratch("kv-roundtrip");
    let path = dir.join("kv.log");
    let mut kv = KvEngine::open(&path).unwrap();
    assert!(kv.is_empty());

    kv.put(b"alpha", b"1").unwrap();
    kv.put(b"beta", b"2").unwrap();
    kv.put(b"alphabet", b"3").unwrap();
    kv.put(b"alpha", b"updated").unwrap(); // overwrite appends a new record

    assert_eq!(kv.get(b"alpha"), Some(b"updated".as_slice()));
    assert_eq!(kv.get(b"beta"), Some(b"2".as_slice()));
    assert_eq!(kv.get(b"nope"), None);
    assert!(kv.contains_key(b"beta"));
    assert_eq!(kv.len(), 3);
    // Ascending byte order, prefix-filtered.
    assert_eq!(
        kv.keys_with_prefix(b"alpha"),
        vec![b"alpha".to_vec(), b"alphabet".to_vec()]
    );

    assert!(kv.delete(b"beta").unwrap());
    assert!(!kv.delete(b"beta").unwrap()); // second delete writes nothing
    assert_eq!(kv.get(b"beta"), None);
    assert_eq!(kv.len(), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn kv_persists_across_reopen() {
    let dir = scratch("kv-reopen");
    let path = dir.join("kv.log");
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(b"k", b"v").unwrap();
        kv.commit().unwrap(); // durable commit == flush
        assert!(!kv.recovered_truncated_tail());
    }
    let kv = KvEngine::open(&path).unwrap();
    assert_eq!(kv.get(b"k"), Some(b"v".as_slice()));
    assert_eq!(kv.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recovery_discards_torn_tail_record() {
    let dir = scratch("kv-torn");
    let path = dir.join("kv.log");
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(b"a", b"1").unwrap();
        kv.put(b"b", b"2").unwrap();
        kv.put(b"c", b"3").unwrap();
        kv.flush().unwrap();
    }
    // Simulate a crash mid-write: a record header claiming a body that was
    // only partially written before the "power loss".
    let mut torn = Vec::new();
    torn.extend_from_slice(&100u32.to_le_bytes()); // body_len: 100 bytes
    torn.extend_from_slice(&0u32.to_le_bytes()); // checksum
    torn.extend_from_slice(b"abc"); // ...but only 3 body bytes reached disk
    {
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&torn).unwrap();
    }

    let kv = KvEngine::open(&path).unwrap();
    assert!(kv.recovered_truncated_tail()); // torn tail was detected
    assert_eq!(kv.get(b"a"), Some(b"1".as_slice()));
    assert_eq!(kv.get(b"b"), Some(b"2".as_slice()));
    assert_eq!(kv.get(b"c"), Some(b"3".as_slice()));
    assert_eq!(kv.len(), 3);
    // The damaged bytes were physically truncated from the log.
    let mut again = KvEngine::open(&path).unwrap();
    assert!(!again.recovered_truncated_tail());
    assert_eq!(again.len(), 3);
    again.put(b"d", b"4").unwrap(); // log still appendable after recovery
    assert_eq!(again.get(b"d"), Some(b"4".as_slice()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recovery_discards_corrupt_checksum_record() {
    let dir = scratch("kv-corrupt");
    let path = dir.join("kv.log");
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(b"keep", b"me").unwrap();
        kv.flush().unwrap();
    }
    // A structurally complete record whose checksum is wrong (0 instead of
    // the FNV-1a of the body): e.g. a bad sector or a corrupted write.
    let mut body = vec![0u8]; // TAG_PUT
    body.extend_from_slice(&3u32.to_le_bytes());
    body.extend_from_slice(b"bad");
    body.extend_from_slice(b"value");
    let mut rec = Vec::new();
    rec.extend_from_slice(&(body.len() as u32).to_le_bytes());
    rec.extend_from_slice(&0u32.to_le_bytes()); // wrong checksum
    rec.extend_from_slice(&body);
    {
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&rec).unwrap();
    }

    let kv = KvEngine::open(&path).unwrap();
    assert!(kv.recovered_truncated_tail());
    assert_eq!(kv.get(b"keep"), Some(b"me".as_slice()));
    assert_eq!(kv.get(b"bad"), None); // corrupt record was discarded
    assert_eq!(kv.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compaction_preserves_live_data_and_drops_tombstones() {
    let dir = scratch("kv-compact");
    let path = dir.join("kv.log");
    let mut kv = KvEngine::open(&path).unwrap();
    kv.put(b"a", b"1").unwrap();
    kv.put(b"b", b"2").unwrap();
    kv.put(b"c", b"3").unwrap();
    kv.delete(b"b").unwrap(); // tombstone
    kv.put(b"c", b"3-new").unwrap(); // superseded value
    kv.flush().unwrap();
    let before = fs::metadata(&path).unwrap().len();

    kv.compact().unwrap();
    let after = fs::metadata(&path).unwrap().len();
    assert!(after < before, "compaction must shrink the log");

    assert_eq!(kv.get(b"a"), Some(b"1".as_slice()));
    assert_eq!(kv.get(b"b"), None);
    assert_eq!(kv.get(b"c"), Some(b"3-new".as_slice()));
    assert_eq!(kv.len(), 2);
    // The temp file was swapped in via rename, not left behind.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    drop(kv);

    let kv = KvEngine::open(&path).unwrap();
    assert_eq!(kv.get(b"a"), Some(b"1".as_slice()));
    assert_eq!(kv.get(b"c"), Some(b"3-new".as_slice()));
    assert_eq!(kv.len(), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tombstone_delete_survives_reopen() {
    let dir = scratch("kv-tombstone");
    let path = dir.join("kv.log");
    {
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(b"gone", b"soon").unwrap();
        kv.flush().unwrap();
    }
    {
        let mut kv = KvEngine::open(&path).unwrap();
        assert!(kv.delete(b"gone").unwrap()); // writes a tombstone record
        kv.flush().unwrap();
    }
    {
        let kv = KvEngine::open(&path).unwrap();
        assert_eq!(kv.get(b"gone"), None);
    }
    {
        // A key may be resurrected after a tombstone.
        let mut kv = KvEngine::open(&path).unwrap();
        kv.put(b"gone", b"back").unwrap();
        kv.flush().unwrap();
    }
    let kv = KvEngine::open(&path).unwrap();
    assert_eq!(kv.get(b"gone"), Some(b"back".as_slice()));
    assert_eq!(kv.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn private_memory_writes_leave_no_files() {
    let dir = scratch("kv-private");
    let mut kv = MemoryKv::new();
    assert!(kv.is_private());
    kv.put(b"secret", b"session").unwrap();
    kv.put(b"other", b"data").unwrap();
    kv.delete(b"other").unwrap();
    kv.flush().unwrap();
    assert_eq!(kv.get(b"secret"), Some(b"session".as_slice()));
    // The engine has no path and must not have created anything on disk.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    drop(kv);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&dir);
}
