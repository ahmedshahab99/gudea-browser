//! Model ordering, placement and close/reopen semantics.

use gudea_tabs::{
    GroupColor, ModelError, ScrollPosition, TabId, TabModel, TabState, WorkspaceItem,
};

#[test]
fn creation_order_is_stable_and_indices_are_bounded() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let a = m.create_tab(ws, "https://a.example/", "A", 1).unwrap();
    let b = m.create_tab(ws, "https://b.example/", "B", 2).unwrap();
    let c = m
        .create_tab_at(ws, "https://c.example/", "C", 3, 0)
        .unwrap();
    assert_eq!(m.workspace_tab_ids(ws), vec![c, a, b]);

    // Insertion index must be <= items.len() (= 3 here).
    assert!(matches!(
        m.create_tab_at(ws, "https://d.example/", "D", 4, 99),
        Err(ModelError::IndexOutOfBounds { index: 99, len: 3 })
    ));
    assert_eq!(m.workspace_tab_ids(ws), vec![c, a, b]); // unchanged

    // Move with the documented "insertion position after removal" bound.
    m.move_tab_in_workspace(b, 0).unwrap();
    assert_eq!(m.workspace_tab_ids(ws), vec![b, c, a]);
    assert!(matches!(
        m.move_tab_in_workspace(b, 7),
        Err(ModelError::IndexOutOfBounds { index: 7, len: 2 })
    ));
    assert_eq!(m.workspace_tab_ids(ws), vec![b, c, a]); // unchanged
                                                        // Append position is valid (to_index == len after removal).
    m.move_tab_in_workspace(b, 2).unwrap();
    assert_eq!(m.workspace_tab_ids(ws), vec![c, a, b]);
}

#[test]
fn move_within_group_and_across_groups() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let g1 = m.create_group(ws, "Research", GroupColor::Blue).unwrap();
    let g2 = m.create_group(ws, "Fun", GroupColor::Orange).unwrap();
    let t1 = m.create_tab(ws, "https://1.example/", "1", 1).unwrap();
    let t2 = m.create_tab(ws, "https://2.example/", "2", 2).unwrap();
    let t3 = m.create_tab(ws, "https://3.example/", "3", 3).unwrap();
    m.move_tab_to_group(t1, g1, 0).unwrap();
    m.move_tab_to_group(t2, g1, 1).unwrap();
    m.move_tab_to_group(t3, g1, 2).unwrap();
    assert_eq!(m.group(g1).unwrap().tab_ids, vec![t1, t2, t3]);

    // Reorder inside the group (stable).
    m.move_tab_within_group(g1, t3, 0).unwrap();
    assert_eq!(m.group(g1).unwrap().tab_ids, vec![t3, t1, t2]);

    // Out-of-bounds target index is rejected and changes nothing.
    assert!(matches!(
        m.move_tab_within_group(g1, t3, 5),
        Err(ModelError::IndexOutOfBounds { index: 5, len: 2 })
    ));
    assert_eq!(m.group(g1).unwrap().tab_ids, vec![t3, t1, t2]);

    // Cross-group move.
    m.move_tab_to_group(t1, g2, 0).unwrap();
    assert_eq!(m.group(g1).unwrap().tab_ids, vec![t3, t2]);
    assert_eq!(m.group(g2).unwrap().tab_ids, vec![t1]);

    // A tab not in the named group is a typed error (via within-group API).
    assert!(matches!(
        m.move_tab_within_group(g1, t1, 0),
        Err(ModelError::TabNotInGroup { .. })
    ));

    // Moving into a group of another workspace is a typed mismatch.
    let ws2 = m.create_workspace("Other");
    let g3 = m.create_group(ws2, "Elsewhere", GroupColor::Red).unwrap();
    assert!(matches!(
        m.move_tab_to_group(t2, g3, 0),
        Err(ModelError::WorkspaceMismatch { .. })
    ));
    assert_eq!(m.group(g1).unwrap().tab_ids, vec![t3, t2]);
}

#[test]
fn move_between_workspaces_and_active_tab() {
    let mut m = TabModel::new();
    let ws1 = m.create_workspace("One");
    let ws2 = m.create_workspace("Two");
    let t1 = m.create_tab(ws1, "https://1.example/", "1", 1).unwrap();
    let t2 = m.create_tab(ws1, "https://2.example/", "2", 2).unwrap();
    let t3 = m.create_tab(ws2, "https://3.example/", "3", 3).unwrap();
    m.set_active_tab(ws1, Some(t2)).unwrap();
    assert_eq!(m.workspace(ws1).unwrap().active_tab, Some(t2));

    // Active tab of a workspace must belong to it.
    assert!(matches!(
        m.set_active_tab(ws1, Some(t3)),
        Err(ModelError::TabNotInWorkspace { .. })
    ));

    // Cross-workspace move: tab becomes loose at the requested index.
    m.move_tab_to_workspace(t2, ws2, 0).unwrap();
    assert_eq!(m.workspace_tab_ids(ws1), vec![t1]);
    assert_eq!(m.workspace_tab_ids(ws2), vec![t2, t3]);
    // Its old workspace's active tab was cleared; the target is untouched.
    assert_eq!(m.workspace(ws1).unwrap().active_tab, None);
    assert_eq!(m.workspace(ws2).unwrap().active_tab, None);

    // Unknown ids are typed errors.
    assert!(matches!(
        m.move_tab_to_workspace(TabId::new(9999), ws2, 0),
        Err(ModelError::UnknownTab(_))
    ));
}

#[test]
fn grouped_tabs_and_groups_move_in_workspace_items() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let g = m.create_group(ws, "G", GroupColor::Green).unwrap();
    let t = m.create_tab(ws, "https://t.example/", "T", 1).unwrap();
    let loose = m.create_tab(ws, "https://l.example/", "L", 2).unwrap();
    m.move_tab_to_group(t, g, 0).unwrap();
    assert_eq!(
        m.workspace(ws).unwrap().items,
        vec![WorkspaceItem::Group(g), WorkspaceItem::Tab(loose)]
    );

    // A grouped tab cannot be moved in the workspace item list directly.
    assert!(matches!(
        m.move_tab_in_workspace(t, 0),
        Err(ModelError::TabIsGrouped(_))
    ));

    // Groups move in the workspace item list.
    m.move_group_in_workspace(g, 1).unwrap();
    assert_eq!(
        m.workspace(ws).unwrap().items,
        vec![WorkspaceItem::Tab(loose), WorkspaceItem::Group(g)]
    );
    assert!(matches!(
        m.move_group_in_workspace(g, 5),
        Err(ModelError::IndexOutOfBounds { index: 5, len: 1 })
    ));
    assert_eq!(
        m.workspace(ws).unwrap().items,
        vec![WorkspaceItem::Tab(loose), WorkspaceItem::Group(g)]
    );

    // Removing a group releases its tabs in place (they are not closed).
    m.remove_group(g).unwrap();
    assert_eq!(m.workspace_tab_ids(ws), vec![loose, t]);
    assert_eq!(m.tab(t).unwrap().state, TabState::Loading);
    assert!(m.group(g).is_none());
}

#[test]
fn close_and_reopen_restore_session_data_with_a_new_id() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let t = m
        .create_tab(ws, "https://example.org/", "Example", 10)
        .unwrap();
    m.finish_load_tab(t, 20).unwrap();
    m.set_tab_scroll(t, Some(ScrollPosition::new(0.0, 480.0)))
        .unwrap();

    // Close: leaves placement, keeps session data in recently-closed.
    m.close_tab(t).unwrap();
    assert!(m.tab(t).is_none());
    assert_eq!(m.workspace_tab_ids(ws), Vec::<TabId>::new());
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(m.recently_closed()[0].tab.state, TabState::Closed);
    assert_eq!(m.recently_closed()[0].tab.url, "https://example.org/");

    // Closing again is the terminal-state error.
    assert!(matches!(m.close_tab(t), Err(ModelError::Transition(_))));

    // Reopen = a NEW tab restoring the session data, in Loading state.
    let t2 = m.reopen_tab(t, 30).unwrap();
    assert_ne!(t2, t);
    let restored = m.tab(t2).unwrap();
    assert_eq!(restored.url, "https://example.org/");
    assert_eq!(restored.title, "Example");
    assert_eq!(restored.scroll, Some(ScrollPosition::new(0.0, 480.0)));
    assert_eq!(restored.state, TabState::Loading);
    assert_eq!(restored.created_at, 30);
    assert_eq!(m.workspace_tab_ids(ws), vec![t2]);
    assert_eq!(m.recently_closed().len(), 0); // record consumed

    // The consumed record cannot be reopened twice.
    assert!(matches!(m.reopen_tab(t, 40), Err(ModelError::NotClosed(_))));
}
