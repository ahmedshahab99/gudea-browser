//! Suspension preserves session data (URL/title/scroll) through
//! gudea-storage, and the policy sweep drives real transitions.

mod common;

use common::TempDir;
use gudea_storage::{KvEngine, MemoryKv};
use gudea_tabs::suspend::{
    load_persisted, suspend_tab_persisting, wake_tab_persisting, MemoryHint, MemoryPressure,
    SessionData, SuspendReason, SuspensionPolicy,
};
use gudea_tabs::{ScrollPosition, TabModel, TabState};

#[test]
fn suspension_keeps_session_data_in_model_and_store() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let t = m
        .create_tab(ws, "https://example.org/", "Example", 10)
        .unwrap();
    m.finish_load_tab(t, 20).unwrap();
    m.set_tab_scroll(t, Some(ScrollPosition::new(1.0, 2.0)))
        .unwrap();

    let mut store = MemoryKv::new();
    let state = suspend_tab_persisting(
        &mut m,
        &mut store,
        t,
        SuspendReason::IdleTimeout { idle_ms: 9 },
        30,
    )
    .unwrap();
    assert_eq!(state, TabState::Suspended);

    // The model keeps the session data untouched by suspension.
    let tab = m.tab(t).unwrap();
    assert_eq!(tab.url, "https://example.org/");
    assert_eq!(tab.title, "Example");
    assert_eq!(tab.scroll, Some(ScrollPosition::new(1.0, 2.0)));
    assert_eq!(tab.last_active_at, 20); // suspension does not touch it

    // ...and the same data is persisted through gudea-storage.
    let data = load_persisted(&store, t).unwrap();
    assert_eq!(data, SessionData::from_tab(tab));
}

#[test]
fn suspended_session_data_survives_a_store_reopen() {
    let dir = TempDir::new("suspend-persist");
    let path = dir.path().join("suspended.kv");
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let t = m
        .create_tab(ws, "https://example.org/", "Example", 10)
        .unwrap();
    m.finish_load_tab(t, 20).unwrap();
    m.set_tab_scroll(t, Some(ScrollPosition::new(0.0, 900.0)))
        .unwrap();
    let expected = SessionData::from_tab(m.tab(t).unwrap());

    {
        let mut engine = KvEngine::open(&path).unwrap();
        suspend_tab_persisting(
            &mut m,
            &mut engine,
            t,
            SuspendReason::MemoryPressure(MemoryPressure::Critical),
            30,
        )
        .unwrap();
    } // engine dropped

    let engine = KvEngine::open(&path).unwrap();
    let data = load_persisted(&engine, t).unwrap();
    assert_eq!(data, expected);
    assert_eq!(data.scroll, Some(ScrollPosition::new(0.0, 900.0)));
}

#[test]
fn wake_flow_clears_the_persisted_record() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let t = m
        .create_tab(ws, "https://example.org/", "Example", 10)
        .unwrap();
    m.finish_load_tab(t, 20).unwrap();
    let mut store = MemoryKv::new();
    suspend_tab_persisting(
        &mut m,
        &mut store,
        t,
        SuspendReason::IdleTimeout { idle_ms: 5 },
        30,
    )
    .unwrap();
    assert!(load_persisted(&store, t).is_some());

    let state = wake_tab_persisting(&mut m, &mut store, t, 40).unwrap();
    assert_eq!(state, TabState::Active);
    assert_eq!(m.tab(t).unwrap().last_active_at, 40);
    assert_eq!(load_persisted(&store, t), None);
}

#[test]
fn suspension_sweep_applies_the_policy_data() {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    let t1 = m.create_tab(ws, "https://1.example/", "1", 100).unwrap();
    let t2 = m.create_tab(ws, "https://2.example/", "2", 100).unwrap();
    m.finish_load_tab(t1, 1_000).unwrap();
    m.finish_load_tab(t2, 1_000).unwrap();
    let policy = SuspensionPolicy {
        idle_timeout_ms: 500,
        min_memory_pressure: Some(MemoryPressure::Moderate),
    };

    // Not idle yet: nothing happens.
    assert_eq!(m.suspend_eligible(&policy, 1_400, None).len(), 0);
    // Idle past the threshold: both suspended with the idle reason.
    let applied = m.suspend_eligible(&policy, 1_600, None);
    assert_eq!(applied.len(), 2);
    assert_eq!(m.tab(t1).unwrap().state, TabState::Suspended);
    assert_eq!(m.tab(t2).unwrap().state, TabState::Suspended);
    assert_eq!(m.tab(t1).unwrap().last_active_at, 1_000);

    // A memory hint can suspend a still-loading tab.
    let t3 = m.create_tab(ws, "https://3.example/", "3", 2_100).unwrap();
    let hint = MemoryHint::new(MemoryPressure::Critical, 1 << 20);
    let applied = m.suspend_eligible(&policy, 2_200, Some(&hint));
    assert!(applied.iter().any(|(id, _)| *id == t3));
    assert_eq!(m.tab(t3).unwrap().state, TabState::Suspended);
}
