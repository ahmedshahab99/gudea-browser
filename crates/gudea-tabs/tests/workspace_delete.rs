//! Workspace deletion on the existing `TabModel`: typed errors, cascade to
//! groups/tabs/recently-closed, and persistence through a session save.

use gudea_storage::MemoryKv;
use gudea_tabs::{GroupColor, ModelError, SessionStore, TabId, TabModel, WorkspaceId};

fn populated() -> (TabModel, WorkspaceId, TabId, TabId) {
    let mut m = TabModel::new();
    let doomed = m.create_workspace("Doomed");
    let surviving = m.create_workspace("Surviving");
    let group = m.create_group(doomed, "G", GroupColor::Blue).unwrap();
    let loose = m.create_tab(doomed, "https://a.example/", "A", 10).unwrap();
    let grouped = m.create_tab(doomed, "https://b.example/", "B", 20).unwrap();
    m.move_tab_to_group(grouped, group, 0).unwrap();
    let other = m
        .create_tab(surviving, "https://c.example/", "C", 30)
        .unwrap();
    m.set_active_tab(surviving, Some(other)).unwrap();
    (m, doomed, loose, other)
}

#[test]
fn delete_workspace_cascades_to_groups_and_tabs() {
    let (mut m, doomed, loose, other) = populated();
    let grouped = *m
        .group(m.groups().next().unwrap().id)
        .unwrap()
        .tab_ids
        .first()
        .unwrap();
    assert_eq!(m.delete_workspace(doomed), Ok(2));
    assert!(m.workspace(doomed).is_none());
    assert!(m.tab(loose).is_none());
    assert!(m.tab(grouped).is_none());
    assert_eq!(m.groups().count(), 0);
    assert!(m.tab(other).is_some());
    assert_eq!(
        m.workspace_tab_ids(m.workspaces().next().unwrap().id),
        vec![other]
    );
    assert_eq!(m.tabs().count(), 1);
}

#[test]
fn delete_unknown_workspace_is_a_typed_error() {
    let mut m = TabModel::new();
    assert_eq!(
        m.delete_workspace(WorkspaceId::new(999)),
        Err(ModelError::UnknownWorkspace(WorkspaceId::new(999)))
    );
    let real = m.create_workspace("Real");
    assert!(matches!(
        m.delete_workspace(WorkspaceId::new(real.as_u64() + 100)),
        Err(ModelError::UnknownWorkspace(_))
    ));
}

#[test]
fn delete_workspace_drops_stale_recently_closed_records() {
    let (mut m, doomed, loose, _other) = populated();
    m.close_tab(loose).unwrap();
    assert_eq!(m.recently_closed().len(), 1);
    m.delete_workspace(doomed).unwrap();
    assert!(m.recently_closed().is_empty());
    assert!(matches!(
        m.reopen_tab(loose, 99),
        Err(ModelError::NotClosed(_))
    ));
}

#[test]
fn deletion_survives_session_save_and_load() {
    let (mut m, doomed, _loose, _other) = populated();
    m.delete_workspace(doomed).unwrap();
    let mut store = SessionStore::new(MemoryKv::new());
    store.save(&m).unwrap();
    let session = store.load().unwrap();
    assert_eq!(session.model, m);
    assert_eq!(session.model.tabs().count(), 1);
    assert_eq!(session.model.workspaces().count(), 1);
}
