//! Integration tests for `gudea_storage::downloads`: state transitions and
//! listing semantics.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_storage::{DownloadState, Downloads};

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
fn downloads_state_transitions() {
    let dir = scratch("dl-transitions");
    let mut d = Downloads::open(dir.join("dl.log")).unwrap();

    let d1 = d
        .start(
            "https://x.example/file.zip",
            "downloads/file.zip",
            1000,
            100,
        )
        .unwrap();
    assert_eq!(d.get(d1).unwrap().state, DownloadState::InProgress);

    // Progress and totals while InProgress.
    d.progress(d1, 500, 200).unwrap();
    assert_eq!(d.get(d1).unwrap().received_bytes, 500);
    assert_eq!(d.get(d1).unwrap().updated_ms, 200);
    d.set_total(d1, 2000, 250).unwrap();
    assert_eq!(d.get(d1).unwrap().total_bytes, 2000);
    // Progress beyond a known total is rejected.
    assert!(d.progress(d1, 5000, 260).is_err());

    // Complete is legal once from InProgress, then the state is terminal.
    d.complete(d1, 300).unwrap();
    assert_eq!(d.get(d1).unwrap().state, DownloadState::Complete);
    assert!(d.get(d1).unwrap().state.is_terminal());
    assert!(d.complete(d1, 310).is_err()); // terminal: no re-complete
    assert!(d.cancel(d1, 320).is_err()); // terminal: no cancel
    assert!(d.fail(d1, 330).is_err()); // terminal: no fail
    assert!(d.progress(d1, 600, 340).is_err()); // terminal: no progress

    // Cancel and Fail transitions from InProgress.
    let d2 = d.start("https://y.example", "downloads/y", 0, 50).unwrap();
    d.cancel(d2, 60).unwrap();
    assert_eq!(d.get(d2).unwrap().state, DownloadState::Cancelled);
    assert!(d.fail(d2, 70).is_err()); // already terminal

    let d3 = d.start("https://z.example", "downloads/z", 0, 70).unwrap();
    d.fail(d3, 80).unwrap();
    assert_eq!(d.get(d3).unwrap().state, DownloadState::Failed);
    assert_eq!(d.count(), 3);
    assert!(d.get(9999).is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn downloads_listing_and_reopen() {
    let dir = scratch("dl-listing");
    let path = dir.join("dl.log");
    let mut d = Downloads::open(&path).unwrap();
    let d1 = d.start("https://a", "a.bin", 10, 100).unwrap();
    let d2 = d.start("https://b", "b.bin", 10, 50).unwrap();
    let d3 = d.start("https://c", "c.bin", 10, 70).unwrap();
    d.complete(d1, 110).unwrap();
    d.cancel(d2, 60).unwrap();

    // list() is most-recently-started first (ties: higher id first).
    let order: Vec<u64> = d.list().iter().map(|r| r.id).collect();
    assert_eq!(order, vec![d1, d3, d2]);

    // list_by_state filters exactly.
    assert_eq!(d.list_by_state(DownloadState::Complete).len(), 1);
    assert_eq!(d.list_by_state(DownloadState::Complete)[0].id, d1);
    assert_eq!(d.list_by_state(DownloadState::Cancelled)[0].id, d2);
    assert_eq!(d.list_by_state(DownloadState::InProgress)[0].id, d3);
    assert_eq!(d.list_by_state(DownloadState::Failed).len(), 0);

    // list_by_time is inclusive on both ends.
    assert_eq!(d.list_by_time(50, 100).len(), 3);
    assert_eq!(d.list_by_time(50, 70).len(), 2);
    assert_eq!(d.list_by_time(51, 69).len(), 0);

    d.flush().unwrap();
    drop(d);

    // Records survive reopen.
    let d = Downloads::open(&path).unwrap();
    assert_eq!(d.count(), 3);
    assert_eq!(d.get(d1).unwrap().state, DownloadState::Complete);
    assert_eq!(d.get(d2).unwrap().state, DownloadState::Cancelled);
    assert_eq!(d.get(d3).unwrap().state, DownloadState::InProgress);
    let _ = fs::remove_dir_all(&dir);
}
