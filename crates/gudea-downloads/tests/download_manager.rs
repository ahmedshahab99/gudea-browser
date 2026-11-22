//! Integration tests for the download manager: lifecycle, byte accounting,
//! filename collisions, concurrency, speed math and corrupted persistence.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_downloads::{
    allocate_filename, derive_filename, ByteRange, ConcurrentPolicy, DownloadError,
    DownloadManager, DownloadPhase, ManualClock, ResumeOutcome, MAX_FILENAME_LEN,
};
use gudea_storage::{KvEngine, VersionedEnvelope, DOWNLOAD_RECORD_VERSION};

fn scratch(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gudea-downloads-{}-{}-{}-{}",
        tag,
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mem(
    policy: ConcurrentPolicy,
    now: u64,
) -> (
    DownloadManager<gudea_storage::MemoryKv, ManualClock>,
    ManualClock,
) {
    let clock = ManualClock::new(now);
    let mgr = DownloadManager::private(clock.clone(), policy).unwrap();
    (mgr, clock)
}

// ---- lifecycle ---------------------------------------------------------

#[test]
fn enqueue_starts_queued_then_activates() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 100);
    let id = m.enqueue("https://x.test/a.bin", 100, 0).unwrap();
    assert_eq!(m.get(id).unwrap().phase, DownloadPhase::Active);
    assert_eq!(m.get(id).unwrap().created_ms, 100);
    assert_eq!(m.get(id).unwrap().updated_ms, 100);
}

#[test]
fn concurrency_limit_caps_active_downloads() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(2), 0);
    for i in 0..5 {
        m.enqueue(&format!("https://x.test/{}.bin", i), 100, 0)
            .unwrap();
    }
    assert_eq!(m.active_count(), 2);
    assert_eq!(m.queued_count(), 3);
    assert_eq!(m.record_count(), 5);
}

#[test]
fn zero_capacity_keeps_everything_queued() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(0), 0);
    let id = m.enqueue("https://x.test/a", 10, 0).unwrap();
    assert_eq!(m.get(id).unwrap().phase, DownloadPhase::Queued);
    assert_eq!(m.active_count(), 0);
}

#[test]
fn completing_frees_slot_and_pumps() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let a = m.enqueue("https://x.test/a", 10, 0).unwrap();
    let b = m.enqueue("https://x.test/b", 10, 0).unwrap();
    assert_eq!(m.get(b).unwrap().phase, DownloadPhase::Queued);
    m.complete(a).unwrap();
    assert_eq!(m.get(b).unwrap().phase, DownloadPhase::Active);
    assert_eq!(m.active_count(), 1);
}

#[test]
fn cancel_queued_is_legal() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 5);
    let a = m.enqueue("https://x.test/a", 10, 0).unwrap();
    let b = m.enqueue("https://x.test/b", 10, 0).unwrap();
    m.cancel(b).unwrap();
    assert_eq!(m.get(b).unwrap().phase, DownloadPhase::Canceled);
    assert_eq!(m.get(b).unwrap().updated_ms, 5);
    assert_eq!(m.get(a).unwrap().phase, DownloadPhase::Active);
}

#[test]
fn pause_frees_slot_and_pumps_next() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let a = m.enqueue("https://x.test/a", 10, 0).unwrap();
    let b = m.enqueue("https://x.test/b", 10, 0).unwrap();
    m.pause(a).unwrap();
    assert_eq!(m.get(a).unwrap().phase, DownloadPhase::Paused);
    assert_eq!(m.get(b).unwrap().phase, DownloadPhase::Active);
}

#[test]
fn resume_with_free_slot_goes_active() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let a = m.enqueue("https://x.test/a", 10, 0).unwrap();
    m.pause(a).unwrap();
    assert_eq!(m.resume(a).unwrap(), ResumeOutcome::Active);
    assert_eq!(m.get(a).unwrap().phase, DownloadPhase::Active);
}

#[test]
fn resume_when_full_requeues() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let a = m.enqueue("https://x.test/a", 10, 0).unwrap();
    let b = m.enqueue("https://x.test/b", 10, 0).unwrap();
    m.pause(a).unwrap(); // frees slot -> b activates
    assert_eq!(m.get(b).unwrap().phase, DownloadPhase::Active);
    assert_eq!(m.resume(a).unwrap(), ResumeOutcome::Queued);
    assert_eq!(m.get(a).unwrap().phase, DownloadPhase::Queued);
}

#[test]
fn set_policy_reactivates_queued_downloads() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    m.enqueue("https://x.test/a", 10, 0).unwrap();
    m.enqueue("https://x.test/b", 10, 0).unwrap();
    m.enqueue("https://x.test/c", 10, 0).unwrap();
    m.set_policy(ConcurrentPolicy::new(2)).unwrap();
    assert_eq!(m.active_count(), 2);
    assert_eq!(m.queued_count(), 1);
}

// ---- byte accounting and speed -----------------------------------------

#[test]
fn queued_time_is_not_counted_as_transfer_time() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let a = m.enqueue("https://x.test/a", 100, 0).unwrap();
    let b = m.enqueue("https://x.test/b", 1_000, 0).unwrap();
    clock.set(5_000);
    m.complete(a).unwrap(); // b activates now; speed baseline resets
    clock.advance(1_000);
    m.tick(b, 100).unwrap();
    assert_eq!(m.get(b).unwrap().speed_bps, 100);
}

#[test]
fn tick_computes_speed_from_injected_clock() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 1_000);
    let id = m.enqueue("https://x.test/a", 10_000, 0).unwrap();
    clock.set(2_000); // 1000 ms later
    m.tick(id, 500).unwrap();
    assert_eq!(m.get(id).unwrap().speed_bps, 500);
    assert_eq!(m.get(id).unwrap().received_bytes, 500);
    assert_eq!(m.get(id).unwrap().updated_ms, 2_000);
}

#[test]
fn tick_zero_elapsed_keeps_previous_speed() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 1_000);
    let id = m.enqueue("https://x.test/a", 10_000, 0).unwrap();
    clock.set(2_000);
    m.tick(id, 500).unwrap();
    clock.set(2_000); // same millisecond as previous tick
    m.tick(id, 900).unwrap();
    assert_eq!(m.get(id).unwrap().speed_bps, 500);
    assert_eq!(m.get(id).unwrap().received_bytes, 900);
}

#[test]
fn tick_chunk_adds_delta() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(1_000);
    m.tick_chunk(id, 200).unwrap();
    clock.advance(1_000);
    m.tick_chunk(id, 300).unwrap();
    assert_eq!(m.get(id).unwrap().received_bytes, 500);
    assert_eq!(m.get(id).unwrap().speed_bps, 300);
}

#[test]
fn tick_rejects_backwards_progress() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(100);
    m.tick(id, 400).unwrap();
    assert!(matches!(
        m.tick(id, 300),
        Err(DownloadError::InvalidInput(_))
    ));
    assert_eq!(m.get(id).unwrap().received_bytes, 400);
}

#[test]
fn tick_rejects_exceeding_total() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(100);
    assert!(matches!(
        m.tick(id, 1_001),
        Err(DownloadError::InvalidInput(_))
    ));
}

#[test]
fn tick_requires_active() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(0), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(100);
    assert_eq!(m.tick(id, 10), Err(DownloadError::NotActive(id)));
}

#[test]
fn pause_resume_byte_accounting_preserves_offset() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(1_000);
    m.tick(id, 400).unwrap();
    m.pause(id).unwrap();
    assert_eq!(m.get(id).unwrap().received_bytes, 400);
    m.resume(id).unwrap();
    let r = m.get(id).unwrap();
    assert_eq!(r.received_bytes, 400);
    assert_eq!(r.resume_from, 400);
    assert_eq!(r.speed_bps, 0);
    assert_eq!(
        m.next_range(id).unwrap(),
        ByteRange {
            start: 400,
            end: Some(999)
        }
    );
    clock.advance(1_000);
    m.tick(id, 700).unwrap();
    assert_eq!(m.get(id).unwrap().received_bytes, 700);
    assert_eq!(m.get(id).unwrap().speed_bps, 300);
}

#[test]
fn resume_resets_speed_baseline() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 0).unwrap();
    clock.advance(1_000);
    m.tick(id, 500).unwrap();
    assert_eq!(m.get(id).unwrap().speed_bps, 500);
    m.pause(id).unwrap();
    clock.advance(5_000);
    m.resume(id).unwrap();
    assert_eq!(m.get(id).unwrap().speed_bps, 0);
    clock.advance(1_000);
    m.tick(id, 600).unwrap();
    assert_eq!(m.get(id).unwrap().speed_bps, 100);
}

// ---- byte ranges --------------------------------------------------------

#[test]
fn next_range_known_total() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 1_000, 250).unwrap();
    assert_eq!(
        m.next_range(id).unwrap(),
        ByteRange {
            start: 250,
            end: Some(999)
        }
    );
}

#[test]
fn next_range_unknown_total() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 0, 0).unwrap();
    assert_eq!(
        m.next_range(id).unwrap(),
        ByteRange {
            start: 0,
            end: None
        }
    );
}

#[test]
fn byte_range_header_and_len() {
    let r = ByteRange {
        start: 500,
        end: Some(999),
    };
    assert_eq!(r.as_header_value(), "bytes=500-999");
    assert_eq!(r.len(), Some(500));
    assert!(!r.is_empty());
    let open = ByteRange {
        start: 10,
        end: None,
    };
    assert_eq!(open.as_header_value(), "bytes=10-");
    assert_eq!(open.len(), None);
    assert!(!open.is_empty());
    assert!(ByteRange {
        start: 6,
        end: Some(5)
    }
    .is_empty());
}

// ---- filenames and collisions ------------------------------------------

#[test]
fn derived_filename_collision_handling_in_manager() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(5), 0);
    let a = m.enqueue("https://x.test/report.pdf", 10, 0).unwrap();
    let b = m.enqueue("https://y.test/report.pdf", 10, 0).unwrap();
    let c = m.enqueue("https://z.test/report.pdf", 10, 0).unwrap();
    assert_eq!(m.get(a).unwrap().target, "report.pdf");
    assert_eq!(m.get(b).unwrap().target, "report (1).pdf");
    assert_eq!(m.get(c).unwrap().target, "report (2).pdf");
}

#[test]
fn filename_helpers_are_pure_and_safe() {
    assert_eq!(derive_filename("https://x.test/a/b.txt?x=1"), "b.txt");
    assert_eq!(derive_filename(""), "download");
    assert_eq!(allocate_filename("a", &["A".to_string()]), "a (1)");
    assert!(derive_filename(&format!("{}.dat", "q".repeat(200))).len() <= MAX_FILENAME_LEN);
}

#[test]
fn enqueue_with_target_sanitizes_and_dedupes() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(5), 0);
    let a = m
        .enqueue_with_target("https://x", "../evil:name?", 10, 0)
        .unwrap();
    let b = m
        .enqueue_with_target("https://y", "evil name", 10, 0)
        .unwrap();
    assert_eq!(m.get(a).unwrap().target, "evil_name");
    assert_eq!(m.get(b).unwrap().target, "evil_name (1)");
}

// ---- error paths --------------------------------------------------------

#[test]
fn terminal_states_reject_further_transitions() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 10, 0).unwrap();
    m.complete(id).unwrap();
    assert!(matches!(
        m.cancel(id),
        Err(DownloadError::InvalidTransition {
            from: DownloadPhase::Completed,
            ..
        })
    ));
    assert!(matches!(
        m.fail(id),
        Err(DownloadError::InvalidTransition { .. })
    ));
    assert_eq!(m.get(id).unwrap().phase, DownloadPhase::Completed);
}

#[test]
fn invalid_transition_pause_queued() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(0), 0);
    let id = m.enqueue("https://x.test/a", 10, 0).unwrap();
    assert!(matches!(
        m.pause(id),
        Err(DownloadError::InvalidTransition {
            from: DownloadPhase::Queued,
            ..
        })
    ));
}

#[test]
fn fail_from_queued_is_allowed() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(0), 0);
    let id = m.enqueue("https://x.test/a", 10, 0).unwrap();
    m.fail(id).unwrap();
    assert_eq!(m.get(id).unwrap().phase, DownloadPhase::Failed);
}

#[test]
fn not_found_is_typed() {
    let (m, _c) = mem(ConcurrentPolicy::new(1), 0);
    assert_eq!(m.require(999), Err(DownloadError::NotFound(999)));
    assert!(m.get(999).is_none());
    assert!(m.next_range(999).is_err());
}

#[test]
fn enqueue_rejects_offset_beyond_total() {
    let (mut m, _c) = mem(ConcurrentPolicy::new(1), 0);
    assert!(matches!(
        m.enqueue("https://x.test/a", 100, 101),
        Err(DownloadError::InvalidInput(_))
    ));
    assert_eq!(m.record_count(), 0);
}

#[test]
fn progress_percent_and_remaining_bytes() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 0);
    let id = m.enqueue("https://x.test/a", 200, 0).unwrap();
    clock.advance(100);
    m.tick(id, 50).unwrap();
    let r = m.get(id).unwrap();
    assert_eq!(r.progress_percent(), 25);
    assert_eq!(r.remaining_bytes(), 150);
    clock.advance(100);
    m.tick(id, 200).unwrap();
    assert_eq!(m.get(id).unwrap().progress_percent(), 100);
    assert_eq!(m.get(id).unwrap().remaining_bytes(), 0);
}

// ---- persistence / corruption ------------------------------------------

fn dr_key(id: u64) -> Vec<u8> {
    let mut key = b"dr/".to_vec();
    key.extend_from_slice(&id.to_be_bytes());
    key
}

#[test]
fn persistence_survives_reopen() {
    let dir = scratch("reopen");
    let path = dir.join("dl.log");
    let clock = ManualClock::new(50);
    {
        let mut m = DownloadManager::open(&path, clock.clone(), ConcurrentPolicy::new(1)).unwrap();
        let id = m.enqueue("https://x.test/a.bin", 1_000, 100).unwrap();
        clock.advance(500);
        m.tick(id, 400).unwrap();
        m.pause(id).unwrap();
        m.flush().unwrap();
    }
    let m = DownloadManager::open(&path, clock, ConcurrentPolicy::new(1)).unwrap();
    let r = m.list()[0].clone();
    assert_eq!(r.phase, DownloadPhase::Paused);
    assert_eq!(r.received_bytes, 400);
    assert_eq!(r.resume_from, 100);
    assert_eq!(r.updated_ms, 550);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupted_persistence_is_typed_error() {
    let dir = scratch("corrupt");
    let path = dir.join("dl.log");
    let id;
    {
        let mut m =
            DownloadManager::open(&path, ManualClock::new(0), ConcurrentPolicy::new(1)).unwrap();
        id = m.enqueue("https://x.test/a", 100, 0).unwrap();
    }
    let mut store = KvEngine::open(&path).unwrap();
    let key = dr_key(id);
    let mut bytes = store.get(&key).unwrap().to_vec();
    bytes[12] ^= 0xFF; // flip first payload byte -> checksum mismatch
    store.put(&key, &bytes).unwrap();
    drop(store);

    let m = DownloadManager::open(&path, ManualClock::new(0), ConcurrentPolicy::new(1)).unwrap();
    assert_eq!(m.require(id), Err(DownloadError::Corrupt(id)));
    assert!(m.get(id).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_version_is_rejected_as_corrupt() {
    let dir = scratch("version");
    let path = dir.join("dl.log");
    let id;
    {
        let mut m =
            DownloadManager::open(&path, ManualClock::new(0), ConcurrentPolicy::new(1)).unwrap();
        id = m.enqueue("https://x.test/a", 100, 0).unwrap();
    }
    let mut store = KvEngine::open(&path).unwrap();
    let foreign = VersionedEnvelope::new(DOWNLOAD_RECORD_VERSION + 1, vec![1, 2, 3]).encode();
    store.put(&dr_key(id), &foreign).unwrap();
    drop(store);

    let m = DownloadManager::open(&path, ManualClock::new(0), ConcurrentPolicy::new(1)).unwrap();
    assert_eq!(m.require(id), Err(DownloadError::Corrupt(id)));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn private_manager_creates_no_files() {
    let dir = scratch("private");
    let clock = ManualClock::new(0);
    {
        let mut m = DownloadManager::private(clock, ConcurrentPolicy::new(1)).unwrap();
        m.enqueue("https://x.test/a", 10, 0).unwrap();
        m.flush().unwrap();
        assert!(m.is_private());
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn injected_clock_drives_timestamps_not_wall_clock() {
    let (mut m, clock) = mem(ConcurrentPolicy::new(1), 42_000);
    let id = m.enqueue("https://x.test/a", 10, 0).unwrap();
    assert_eq!(m.get(id).unwrap().created_ms, 42_000);
    clock.advance(7);
    m.cancel(id).unwrap();
    assert_eq!(m.get(id).unwrap().updated_ms, 42_007);
    assert_eq!(clock.value(), 42_007);
}
