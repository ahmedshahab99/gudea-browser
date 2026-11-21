//! Save/restore round-trip of the whole model through a real on-disk
//! gudea-storage KV log in a temp directory.

mod common;

use common::TempDir;
use gudea_storage::KvStore;
use gudea_tabs::{
    GroupColor, ScrollPosition, SessionStore, TabId, TabModel, TabState, WorkspaceItem,
};

/// Two workspaces, one group (with colour + collapsed flag), mixed
/// group/loose ordering, a provisional scroll position, active-tab ids and
/// one recently-closed record.
fn build_model() -> (TabModel, [TabId; 4]) {
    let mut m = TabModel::new();
    let ws1 = m.create_workspace("Work");
    let ws2 = m.create_workspace("Personal");
    let t1 = m.create_tab(ws1, "https://a.example/", "A", 10).unwrap();
    let t2 = m.create_tab(ws1, "https://b.example/", "B", 20).unwrap();
    let t4 = m.create_tab(ws1, "https://d.example/", "D", 40).unwrap();
    let t3 = m.create_tab(ws2, "https://c.example/", "C", 30).unwrap();
    let g = m
        .create_group_at(ws1, "Research", GroupColor::Purple, 1)
        .unwrap();
    m.set_group_collapsed(g, true).unwrap();
    m.move_tab_to_group(t1, g, 0).unwrap();
    m.move_tab_to_group(t2, g, 1).unwrap();
    m.finish_load_tab(t1, 50).unwrap();
    m.set_tab_scroll(t1, Some(ScrollPosition::new(12.5, 480.0)))
        .unwrap();
    m.set_active_tab(ws1, Some(t2)).unwrap();
    m.set_active_tab(ws2, Some(t3)).unwrap();
    m.close_tab(t3).unwrap(); // leaves a recently-closed record
    (m, [t1, t2, t3, t4])
}

#[test]
fn save_restore_round_trip_preserves_everything() {
    let dir = TempDir::new("roundtrip");
    let path = dir.path().join("session.kv");
    let (model, [t1, t2, t3, t4]) = build_model();

    {
        let mut store = SessionStore::open(&path).unwrap();
        store.shutdown_clean(&model).unwrap();
        assert!(!store.is_dirty());
    }

    // Reopen the file from disk: a fresh engine, a fresh store.
    let mut store = SessionStore::open(&path).unwrap();
    let mut session = store.load().unwrap();
    assert!(!session.unclean_shutdown);

    // Structural equality of the whole model: ordering, groups, workspaces,
    // active ids, recently-closed, id counters, revision.
    assert_eq!(session.model, model);

    // Explicit spot-checks of what "intact" means.
    let ws1 = model.workspaces().next().unwrap().id;
    let ws2 = model.workspaces().nth(1).unwrap().id;
    let group = session.model.groups().next().unwrap();
    assert_eq!(group.tab_ids, vec![t1, t2]);
    assert_eq!(group.color, GroupColor::Purple);
    assert!(group.collapsed);
    assert_eq!(
        session.model.workspace(ws1).unwrap().items,
        vec![WorkspaceItem::Group(group.id), WorkspaceItem::Tab(t4)]
    );
    assert_eq!(session.model.workspace(ws1).unwrap().active_tab, Some(t2));
    // The closed tab's workspace active id was cleared and round-trips as
    // cleared.
    assert_eq!(session.model.workspace(ws2).unwrap().active_tab, None);
    let restored_t1 = session.model.tab(t1).unwrap();
    assert_eq!(restored_t1.scroll, Some(ScrollPosition::new(12.5, 480.0)));
    assert_eq!(restored_t1.state, TabState::Active);
    assert_eq!(session.model.recently_closed().len(), 1);
    assert_eq!(session.model.recently_closed()[0].tab.id, t3);
    assert_eq!(
        session.model.recently_closed()[0].tab.url,
        "https://c.example/"
    );

    // Ids continue after the restored counters: no reuse of t1..t4.
    let fresh = session
        .model
        .create_tab(ws1, "https://e.example/", "E", 60)
        .unwrap();
    assert!(!([t1, t2, t3, t4].contains(&fresh)));
}

#[test]
fn load_from_empty_store_is_an_empty_clean_session() {
    let dir = TempDir::new("empty");
    let mut store = SessionStore::open(dir.path().join("session.kv")).unwrap();
    let session = store.load().unwrap();
    assert!(!session.unclean_shutdown);
    assert_eq!(session.model.tabs().count(), 0);
    assert_eq!(session.model.workspaces().count(), 0);
}

#[test]
fn memory_engine_sessions_never_touch_the_disk() {
    // Same session code against the private-mode engine.
    let dir = TempDir::new("private");
    let before = std::fs::read_dir(dir.path()).unwrap().count();
    let (model, _) = build_model();
    let mut store = SessionStore::new(gudea_storage::MemoryKv::new());
    assert!(store.store().is_private());
    store.shutdown_clean(&model).unwrap();
    let session = store.load().unwrap();
    assert_eq!(session.model, model);
    let after = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(before, after);
}
