//! Integration tests for `gudea_storage::bookmarks`: tree ops, stable
//! sibling ordering, subtree moves with cycle rejection, reopen.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gudea_storage::Bookmarks;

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
fn bookmarks_tree_ops() {
    let dir = scratch("bm-tree");
    let mut b = Bookmarks::open(dir.join("bm.log")).unwrap();
    let root = b.root_id();
    assert_eq!(b.get(root).unwrap().title, "Bookmarks Bar");

    let f1 = b.add_folder(root, "News", 100).unwrap();
    let b1 = b
        .add_bookmark(root, "GUDEA", "https://gu.dea", 110)
        .unwrap();
    let f2 = b.add_folder(root, "Dev", 120).unwrap();
    let b2 = b
        .add_bookmark(f1, "Rust Blog", "https://blog.rust", 130)
        .unwrap();
    assert_eq!(b.count(), 5); // root + 2 folders + 2 bookmarks

    // Stable sibling ordering: creation order under the parent.
    let kids: Vec<String> = b.children(root).iter().map(|n| n.title.clone()).collect();
    assert_eq!(kids, vec!["News", "GUDEA", "Dev"]);
    assert_eq!(b.children(f1)[0].id, b2);

    // A bookmark cannot contain children.
    assert!(b.add_bookmark(b1, "Nope", "https://nope", 140).is_err());
    // Adding under a missing parent fails.
    assert!(b.add_folder(9999, "Ghost", 140).is_err());

    // Rename (root included).
    b.rename(f1, "Reading").unwrap();
    assert_eq!(b.get(f1).unwrap().title, "Reading");

    // Flatten is depth-first pre-order in sibling order.
    let flat: Vec<u64> = b.flatten().iter().map(|n| n.id).collect();
    assert_eq!(flat, vec![f1, b2, b1, f2]);

    // Case-insensitive title query in flatten order.
    let hits = b.query_by_title("read");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, f1);
    assert_eq!(b.query_by_title("RUST").len(), 1); // "Rust Blog"

    // Subtree delete: removing "Reading" takes its child too.
    b.delete(f1).unwrap();
    assert_eq!(b.get(f1), None);
    assert_eq!(b.get(b2), None);
    assert_eq!(b.count(), 3);
    // The root cannot be deleted.
    assert!(b.delete(root).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bookmarks_move_and_cycle_rejection() {
    let dir = scratch("bm-move");
    let path = dir.join("bm.log");
    let mut b = Bookmarks::open(&path).unwrap();
    let root = b.root_id();
    let f1 = b.add_folder(root, "One", 1).unwrap();
    let f2 = b.add_folder(root, "Two", 2).unwrap();
    let sub = b.add_folder(f1, "Sub", 3).unwrap();
    let leaf = b.add_bookmark(sub, "Leaf", "https://leaf", 4).unwrap();

    // Plain move works and carries the whole subtree.
    b.move_node(sub, f2).unwrap();
    assert_eq!(b.get(sub).unwrap().parent, Some(f2));
    assert_eq!(b.get(leaf).unwrap().parent, Some(sub));
    assert_eq!(b.children(f1).len(), 0);
    assert_eq!(b.children(f2)[0].id, sub);

    // Cycle rejection: into itself, into a descendant, and root moves.
    assert!(b.move_node(f2, f2).is_err()); // into itself
    assert!(b.move_node(f2, sub).is_err()); // sub is inside f2's subtree
    assert!(b.move_node(f2, leaf).is_err()); // leaf is inside f2's subtree
    assert!(b.move_node(root, f1).is_err()); // root is immovable
    assert!(b.move_node(f1, 9999).is_err()); // missing target
    assert!(b.move_node(9999, f1).is_err()); // missing node
                                             // Nothing moved: f2's subtree is untouched.
    assert_eq!(b.get(sub).unwrap().parent, Some(f2));

    // Moved nodes append to the end of the new parent's children.
    let x = b.add_folder(f1, "X", 5).unwrap();
    b.move_node(x, root).unwrap();
    let root_kids: Vec<u64> = b.children(root).iter().map(|n| n.id).collect();
    assert_eq!(root_kids.last(), Some(&x));

    b.flush().unwrap();
    drop(b);

    // Reopen: tree and ordering persist.
    let b = Bookmarks::open(&path).unwrap();
    assert_eq!(b.get(sub).unwrap().parent, Some(f2));
    assert_eq!(b.get(leaf).unwrap().title, "Leaf");
    assert_eq!(b.children(f2)[0].id, sub);
    assert_eq!(b.count(), 6); // root + f1 + f2 + sub + leaf + x
    let _ = fs::remove_dir_all(&dir);
}
