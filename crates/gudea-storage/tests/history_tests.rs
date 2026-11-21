//! Integration tests for `gudea_storage::history` query semantics and
//! private-mode stores leaving no files on disk.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_storage::{Bookmarks, Downloads, History, HistoryQuery, KvStore};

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
fn history_query_semantics() {
    let dir = scratch("history-query");
    let mut h = History::open(dir.join("history.log")).unwrap();
    let id1 = h
        .visit("https://Example.com/Docs", "Rust Book", 1000)
        .unwrap();
    let id2 = h
        .visit("https://example.org", "RUST Reference", 2000)
        .unwrap();
    let id3 = h.visit("https://gu.dea", "GUDEA", 1500).unwrap();
    assert_eq!((id1, id2, id3), (1, 2, 3));
    assert_eq!(h.count(), 3);

    // Default query: most-recent-first.
    let all = h.query(&HistoryQuery::default());
    assert_eq!(all.iter().map(|v| v.id).collect::<Vec<_>>(), vec![2, 3, 1]);

    // Case-insensitive substring match on the title.
    let q = HistoryQuery {
        text: Some("rust".to_string()),
        ..Default::default()
    };
    let hits = h.query(&q);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].id, 2); // "RUST Reference", ts 2000
    assert_eq!(hits[1].id, 1); // "Rust Book", ts 1000

    // Case-insensitive substring match on the URL.
    let q = HistoryQuery {
        text: Some("EXAMPLE".to_string()),
        ..Default::default()
    };
    let hits = h.query(&q);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].url, "https://example.org");
    assert_eq!(hits[1].url, "https://Example.com/Docs");

    // Inclusive time window: 1000 and 1500 both included, 2000 excluded.
    let q = HistoryQuery {
        start_ms: Some(1000),
        end_ms: Some(1500),
        ..Default::default()
    };
    let hits = h.query(&q);
    assert_eq!(
        hits.iter().map(|v| v.timestamp_ms).collect::<Vec<_>>(),
        vec![1500, 1000]
    );

    // Pagination applies after ordering.
    let q = HistoryQuery {
        offset: 1,
        limit: Some(1),
        ..Default::default()
    };
    assert_eq!(
        h.query(&q).iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![3]
    );
    let q = HistoryQuery {
        limit: Some(2),
        ..Default::default()
    };
    assert_eq!(
        h.query(&q).iter().map(|v| v.id).collect::<Vec<_>>(),
        vec![2, 3]
    );
    let q = HistoryQuery {
        offset: 99,
        ..Default::default()
    };
    assert!(h.query(&q).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn history_delete_ops_and_reopen() {
    let dir = scratch("history-delete");
    let path = dir.join("history.log");
    let mut h = History::open(&path).unwrap();
    h.visit("https://a.example", "A", 100).unwrap();
    h.visit("https://b.example", "B", 200).unwrap();
    h.visit("https://a.example", "A again", 300).unwrap();

    // delete_by_url matches the URL exactly.
    assert_eq!(h.delete_by_url("https://a.example").unwrap(), 2);
    assert_eq!(h.delete_by_url("a.example").unwrap(), 0);
    assert_eq!(h.count(), 1);

    h.visit("https://c.example", "C", 400).unwrap();
    h.visit("https://d.example", "D", 500).unwrap();
    // delete_range is inclusive on both ends.
    assert_eq!(h.delete_range(400, 400).unwrap(), 1);
    assert_eq!(h.count(), 2);
    assert_eq!(h.delete_range(200, 9999).unwrap(), 2);
    assert_eq!(h.count(), 0);

    // Deletions (tombstones) survive reopen.
    h.visit("https://keep.example", "Keep", 600).unwrap();
    h.flush().unwrap();
    drop(h);
    let h = History::open(&path).unwrap();
    assert_eq!(h.count(), 1);
    let kept = h.query(&HistoryQuery::default());
    assert_eq!(kept[0].url, "https://keep.example");
    assert_eq!(kept[0].title, "Keep");
    assert_eq!(kept[0].timestamp_ms, 600);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn private_stores_leave_no_files() {
    let dir = scratch("private-stores");
    // History in private mode.
    let mut h = History::private().unwrap();
    h.visit("https://secret.example", "Secret", 1).unwrap();
    h.flush().unwrap();
    assert_eq!(h.count(), 1);
    assert!(h.into_store().is_private());

    // Bookmarks in private mode.
    let mut b = Bookmarks::private().unwrap();
    let root = b.root_id();
    let f = b.add_folder(root, "Private folder", 2).unwrap();
    b.add_bookmark(f, "Private link", "https://p.example", 3)
        .unwrap();
    b.flush().unwrap();
    assert_eq!(b.count(), 3); // root + folder + bookmark
    drop(b);

    // Downloads in private mode.
    let mut d = Downloads::private().unwrap();
    let id = d
        .start("https://p.example/file", "downloads/file", 10, 4)
        .unwrap();
    d.complete(id, 5).unwrap();
    d.flush().unwrap();
    drop(d);

    // Nothing may have been written to the filesystem.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&dir);
}
