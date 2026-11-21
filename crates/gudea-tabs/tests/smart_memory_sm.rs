//! Smart Memory integration: versioned snapshots through the real crash-safe
//! KV engine, with an injected deterministic clock.

mod common;

use std::fs::OpenOptions;
use std::io::Write;

use common::TempDir;
use gudea_storage::KvEngine;
use gudea_tabs::{
    ManualClock, SmartMemory, SmartWorkspace, SuspendPolicy, SuspendState, SMART_KEY,
};

fn build(clock: &ManualClock) -> SmartMemory {
    let mut sm = SmartMemory::with_clock(
        SuspendPolicy {
            min_age_ms: 100,
            background_count_threshold: 1,
            exempt_pinned: true,
            exempt_active: true,
        },
        Box::new(clock.clone()),
    );
    let ws = sm.create_workspace("Work");
    let group = sm.create_group(ws, "Project").unwrap();
    let pinned = sm.create_tab(ws, "https://a.example/", "A").unwrap();
    sm.set_pinned(pinned, true).unwrap();
    let idle = sm.create_tab(ws, "https://b.example/", "B").unwrap();
    sm.move_tab(idle, ws, Some(group), 0).unwrap();
    sm.set_active_tab(ws, Some(pinned)).unwrap();
    sm
}

#[test]
fn on_disk_round_trip_with_injected_clock() {
    let dir = TempDir::new("sm-disk");
    let path = dir.path().join("smart.kv");
    let clock = ManualClock::new(1_000);
    let sm = build(&clock);

    {
        let mut kv = KvEngine::open(&path).unwrap();
        sm.save(&mut kv).unwrap();
        assert!(kv.get(SMART_KEY).is_some());
    }

    let kv = KvEngine::open(&path).unwrap();
    let loaded = SmartMemory::load_with_clock(&kv, Box::new(clock.clone())).unwrap();
    assert_eq!(loaded.encode(), sm.encode());
    assert_eq!(loaded.now(), 1_000);
    assert_eq!(loaded.workspaces().count(), 1);
    assert_eq!(loaded.groups().count(), 1);
    assert_eq!(loaded.tabs().count(), 2);
}

#[test]
fn torn_tail_recovery_keeps_the_smart_memory_snapshot() {
    let dir = TempDir::new("sm-torn");
    let path = dir.path().join("smart.kv");
    let clock = ManualClock::new(0);
    let sm = build(&clock);

    {
        let mut kv = KvEngine::open(&path).unwrap();
        sm.save(&mut kv).unwrap();
    }

    // Append a torn record: a header claiming 100 body bytes but only 3
    // body bytes reached disk. Recovery must discard it.
    let mut torn = Vec::new();
    torn.extend_from_slice(&100u32.to_le_bytes());
    torn.extend_from_slice(&0u32.to_le_bytes());
    torn.extend_from_slice(b"abc");
    {
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&torn).unwrap();
    }

    let kv = KvEngine::open(&path).unwrap();
    assert!(kv.recovered_truncated_tail());
    let loaded = SmartMemory::load_with_clock(&kv, Box::new(clock.clone())).unwrap();
    assert_eq!(loaded.encode(), sm.encode());
}

#[test]
fn workspaces_persist_rename_and_delete_across_sessions() {
    let dir = TempDir::new("sm-workspaces");
    let path = dir.path().join("smart.kv");
    let clock = ManualClock::new(0);

    let mut sm = SmartMemory::with_clock(SuspendPolicy::default(), Box::new(clock.clone()));
    let keep = sm.create_workspace("Keep");
    let doomed = sm.create_workspace("Doomed");
    let a = sm.create_tab(doomed, "a", "A").unwrap();
    sm.create_tab(keep, "b", "B").unwrap();
    sm.rename_workspace(keep, "Renamed").unwrap();
    assert_eq!(sm.delete_workspace(doomed).unwrap(), 1);
    assert!(sm.tab(a).is_none());

    {
        let mut kv = KvEngine::open(&path).unwrap();
        sm.save(&mut kv).unwrap();
    }
    let kv = KvEngine::open(&path).unwrap();
    let loaded = SmartMemory::load(&kv).unwrap();
    assert_eq!(loaded.workspaces().count(), 1);
    let ws: &SmartWorkspace = loaded.workspace(keep).unwrap();
    assert_eq!(ws.name, "Renamed");
    assert_eq!(loaded.tab(a), None);
    assert_eq!(loaded.tabs().count(), 1);
}

#[test]
fn policy_decisions_are_stable_across_save_and_restore() {
    let dir = TempDir::new("sm-policy");
    let path = dir.path().join("smart.kv");
    let clock = ManualClock::new(0);

    let mut sm = SmartMemory::with_clock(
        SuspendPolicy {
            min_age_ms: 50,
            background_count_threshold: 1,
            exempt_pinned: true,
            exempt_active: true,
        },
        Box::new(clock.clone()),
    );
    let ws = sm.create_workspace("W");
    let a = sm.create_tab(ws, "a", "A").unwrap();
    let b = sm.create_tab(ws, "b", "B").unwrap();
    sm.create_tab(ws, "c", "C").unwrap();
    sm.set_active_tab(ws, Some(3)).unwrap();
    clock.set(200);
    let before = sm.apply_policy();
    assert_eq!(before, vec![a]); // oldest non-active candidate is suspended

    {
        let mut kv = KvEngine::open(&path).unwrap();
        sm.save(&mut kv).unwrap();
    }
    let kv = KvEngine::open(&path).unwrap();
    let mut loaded = SmartMemory::load_with_clock(&kv, Box::new(clock.clone())).unwrap();
    assert_eq!(loaded.encode(), sm.encode());
    assert_eq!(loaded.tab(a).unwrap().state, SuspendState::Suspended);
    assert_eq!(loaded.tab(b).unwrap().state, SuspendState::Active);
    // Re-running with the same clock on the same input is a no-op.
    assert!(loaded.apply_policy().is_empty());
}
