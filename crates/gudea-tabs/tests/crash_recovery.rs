//! Dirty-flag / crash detection: unclean shutdowns are detected and the
//! last saved state is always restored.

mod common;

use common::TempDir;
use gudea_tabs::{SessionStore, TabModel};

fn build_model() -> TabModel {
    let mut m = TabModel::new();
    let ws = m.create_workspace("Main");
    m.create_tab(ws, "https://a.example/", "A", 10).unwrap();
    m.create_tab(ws, "https://b.example/", "B", 20).unwrap();
    m.create_tab(ws, "https://c.example/", "C", 30).unwrap();
    m
}

#[test]
fn crash_after_save_is_detected_and_loses_no_tabs() {
    let dir = TempDir::new("crash-save");
    let path = dir.path().join("session.kv");
    let model = build_model();
    {
        let mut store = SessionStore::open(&path).unwrap();
        store.save(&model).unwrap();
        assert!(store.is_dirty()); // save-on-change marks dirty
                                   // Process dies here: shutdown_clean is never reached.
    }

    let mut store = SessionStore::open(&path).unwrap();
    assert!(store.is_dirty());
    let session = store.load().unwrap();
    assert!(session.unclean_shutdown);
    assert_eq!(session.model.tabs().count(), 3);
    assert_eq!(session.model, model); // the exact last saved state
}

#[test]
fn clean_shutdown_loads_as_clean() {
    let dir = TempDir::new("clean");
    let path = dir.path().join("session.kv");
    let model = build_model();
    {
        let mut store = SessionStore::open(&path).unwrap();
        store.shutdown_clean(&model).unwrap();
        assert!(!store.is_dirty());
    }
    let mut store = SessionStore::open(&path).unwrap();
    assert!(!store.is_dirty());
    let session = store.load().unwrap();
    assert!(!session.unclean_shutdown);
    assert_eq!(session.model.tabs().count(), 3);
}

#[test]
fn crash_without_any_save_reports_unclean_with_no_snapshot() {
    let dir = TempDir::new("crash-nosave");
    let path = dir.path().join("session.kv");
    {
        let mut store = SessionStore::open(&path).unwrap();
        let session = store.load().unwrap();
        // First run: no dirty flag yet -> clean; loading re-arms the flag
        // because the session is now live.
        assert!(!session.unclean_shutdown);
        assert!(store.is_dirty());
        // Crash: no save, no clean shutdown.
    }
    let mut store = SessionStore::open(&path).unwrap();
    let session = store.load().unwrap();
    // Detected as unclean; there was never a snapshot, so the model is
    // empty (documented) — but nothing that existed was lost.
    assert!(session.unclean_shutdown);
    assert_eq!(session.model.tabs().count(), 0);
}

#[test]
fn save_then_clean_shutdown_then_crash_recovers_latest_state() {
    let dir = TempDir::new("mixed");
    let path = dir.path().join("session.kv");
    let mut model = build_model();
    {
        let mut store = SessionStore::open(&path).unwrap();
        store.shutdown_clean(&model).unwrap();
    }
    // Second run: mutate + save-on-change, then crash.
    let ws = model.workspaces().next().unwrap().id;
    model.create_tab(ws, "https://d.example/", "D", 40).unwrap();
    {
        let mut store = SessionStore::open(&path).unwrap();
        store.save(&model).unwrap();
    }
    // Third run: the crash is flagged and the mutated state is intact.
    let mut store = SessionStore::open(&path).unwrap();
    let session = store.load().unwrap();
    assert!(session.unclean_shutdown);
    assert_eq!(session.model.tabs().count(), 4);
    assert_eq!(session.model, model);
}
