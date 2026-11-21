//! Integration tests for `gudea_dom::events`: dispatch, capture/bubble
//! ordering, listener registry semantics, and event flags.
//!
//! Every assertion here runs against the real arena DOM via the public API.

use std::cell::RefCell;
use std::rc::Rc;

use gudea_dom::events::{
    CustomEvent, DispatchError, Event, EventDetail, EventInit, EventPhase, EventRegistry,
    ListenerOptions,
};
use gudea_dom::{Document, NodeId};

type Log = Rc<RefCell<Vec<String>>>;

fn new_log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

/// Builds `root -> a -> b -> c` and returns (doc, root, a, b, c).
fn three_level() -> (Document, NodeId, NodeId, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    let c = doc.create_element("c");
    doc.append_child(root, a).unwrap();
    doc.append_child(a, b).unwrap();
    doc.append_child(b, c).unwrap();
    (doc, root, a, b, c)
}

fn bubbling_event() -> Event {
    Event::new(
        "ping",
        EventInit {
            bubbles: true,
            cancelable: true,
        },
    )
}

#[test]
fn capture_then_target_then_bubble_order_on_three_level_tree() {
    let (doc, root, a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    // One capture listener and one bubble listener per ancestor; both kinds
    // at the target. Labels record listener identity and observed phase.
    for (node, label) in [(root, "root"), (a, "a"), (b, "b")] {
        let l1 = log.clone();
        let l2 = log.clone();
        let name1 = format!("{}-capture", label);
        let name2 = format!("{}-bubble", label);
        reg.add_listener(node, "ping", ListenerOptions::capture(), move |ctx| {
            l1.borrow_mut()
                .push(format!("{}:{:?}", name1, ctx.event().phase()));
        });
        reg.add_listener(node, "ping", ListenerOptions::default(), move |ctx| {
            l2.borrow_mut()
                .push(format!("{}:{:?}", name2, ctx.event().phase()));
        });
    }
    let lt = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::capture(), move |ctx| {
        lt.borrow_mut()
            .push(format!("c-target-capture:{:?}", ctx.event().phase()));
    });
    let lt2 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |ctx| {
        lt2.borrow_mut()
            .push(format!("c-target-bubble:{:?}", ctx.event().phase()));
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();

    // ORDER VERIFIED: capture root->b, at-target (registration order),
    // bubble b->root. Every entry also carries the observed phase.
    assert_eq!(
        *log.borrow(),
        vec![
            "root-capture:Capturing",
            "a-capture:Capturing",
            "b-capture:Capturing",
            "c-target-capture:AtTarget",
            "c-target-bubble:AtTarget",
            "b-bubble:Bubbling",
            "a-bubble:Bubbling",
            "root-bubble:Bubbling",
        ]
    );
}

#[test]
fn non_bubbling_event_stops_after_target() {
    let (doc, root, a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    for (node, label) in [(root, "root"), (a, "a"), (b, "b"), (c, "c")] {
        let lc = log.clone();
        let lb = log.clone();
        let name_c = format!("{}-capture", label);
        let name_b = format!("{}-bubble", label);
        reg.add_listener(node, "ping", ListenerOptions::capture(), move |ctx| {
            lc.borrow_mut()
                .push(format!("{}:{:?}", name_c, ctx.event().phase()));
        });
        reg.add_listener(node, "ping", ListenerOptions::default(), move |_| {
            lb.borrow_mut().push(name_b.clone());
        });
    }

    // bubbles = false: no bubble phase after the target.
    let mut ev = Event::new(
        "ping",
        EventInit {
            bubbles: false,
            cancelable: true,
        },
    );
    reg.dispatch(&doc, &mut ev, c).unwrap();

    assert_eq!(
        *log.borrow(),
        vec![
            "root-capture:Capturing",
            "a-capture:Capturing",
            "b-capture:Capturing",
            "c-capture:AtTarget",
            "c-bubble",
        ]
    );
    assert!(log.borrow().iter().all(|e| !e.contains("root-bubble")));
}

#[test]
fn stop_propagation_finishes_current_listener_list() {
    let (doc, _root, _a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    // Two bubble listeners on `b`; the first stops propagation.
    let l1 = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::default(), move |ctx| {
        l1.borrow_mut().push("b1".to_string());
        ctx.event_mut().stop_propagation();
    });
    let l2 = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::default(), move |_| {
        l2.borrow_mut().push("b2".to_string());
    });
    // Bubble listener on the target still fires (target phase runs first).
    let l3 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
        l3.borrow_mut().push("c".to_string());
    });
    // Bubble listener closer to the root must NOT fire.
    let l4 = log.clone();
    reg.add_listener(doc.root(), "ping", ListenerOptions::default(), move |_| {
        l4.borrow_mut().push("root".to_string());
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();

    // stop_propagation: remaining listeners on the same node still run.
    assert_eq!(*log.borrow(), vec!["c", "b1", "b2"]);
    assert!(!log.borrow().contains(&"root".to_string()));
}

#[test]
fn stop_immediate_propagation_stops_current_listener_list() {
    let (doc, _root, _a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::default(), move |ctx| {
        l1.borrow_mut().push("b1".to_string());
        ctx.event_mut().stop_immediate_propagation();
    });
    let l2 = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::default(), move |_| {
        l2.borrow_mut().push("b2".to_string());
    });
    let l3 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
        l3.borrow_mut().push("c".to_string());
    });
    let l4 = log.clone();
    reg.add_listener(doc.root(), "ping", ListenerOptions::default(), move |_| {
        l4.borrow_mut().push("root".to_string());
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();

    // stop_immediate_propagation: even the same node's list stops.
    assert_eq!(*log.borrow(), vec!["c", "b1"]);
    assert!(!log.borrow().contains(&"b2".to_string()));
    assert!(!log.borrow().contains(&"root".to_string()));
}

#[test]
fn once_listener_fires_exactly_once() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l_once = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::once(), move |_| {
        l_once.borrow_mut().push("once".to_string());
    });
    let l_always = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
        l_always.borrow_mut().push("always".to_string());
    });
    assert_eq!(reg.listener_count_for(c, "ping"), 2);

    for _ in 0..3 {
        let mut ev = bubbling_event();
        reg.dispatch(&doc, &mut ev, c).unwrap();
    }

    // The `once` listener ran exactly once; the other ran three times.
    assert_eq!(*log.borrow(), vec!["once", "always", "always", "always"]);
    assert_eq!(reg.listener_count_for(c, "ping"), 1);
}

#[test]
fn remove_listener_works_and_reports_unknown_ids() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    let id_keep = reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
        l1.borrow_mut().push("kept".to_string());
    });
    let l2 = log.clone();
    let id_drop = reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
        l2.borrow_mut().push("dropped".to_string());
    });

    assert!(reg.remove_listener(id_drop));
    // Removing twice reports the second removal as unknown.
    assert!(!reg.remove_listener(id_drop));
    assert_eq!(reg.listener_count(), 1);

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(*log.borrow(), vec!["kept"]);

    // The kept id can still be removed afterwards.
    assert!(reg.remove_listener(id_keep));
    assert_eq!(reg.listener_count(), 0);
}

#[test]
fn remove_listener_during_dispatch_skips_pending_listener() {
    let (doc, _root, _a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    // Remover registered FIRST, so it runs before the victim and kills it.
    // Its id is unknown until the victim registers, so use a slot cell.
    let slot: Rc<RefCell<Option<gudea_dom::events::ListenerId>>> = Rc::new(RefCell::new(None));
    let slot_in = slot.clone();
    let lr = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::default(), move |ctx| {
        lr.borrow_mut().push("remover".to_string());
        let victim = slot_in.borrow().expect("victim registered before dispatch");
        assert!(ctx.remove_listener(victim));
        // Removing again inside the same dispatch reports unknown.
        assert!(!ctx.remove_listener(victim));
    });
    let lv = log.clone();
    let victim = reg.add_listener(b, "ping", ListenerOptions::default(), move |_| {
        lv.borrow_mut().push("victim".to_string());
    });
    *slot.borrow_mut() = Some(victim);

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();

    // Snapshot semantics: the removed listener never fires.
    assert_eq!(*log.borrow(), vec!["remover"]);
    assert_eq!(reg.listener_count(), 1);
}

#[test]
fn listener_removing_itself_still_finishes_current_invocation() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    // Placeholder id: the closure re-registers nothing; it removes itself by
    // capturing its own id through a cell filled after registration.
    let slot: Rc<RefCell<Option<gudea_dom::events::ListenerId>>> = Rc::new(RefCell::new(None));
    let slot_in = slot.clone();
    let id = reg.add_listener(c, "ping", ListenerOptions::default(), move |ctx| {
        l1.borrow_mut().push("self-remover".to_string());
        if let Some(self_id) = *slot_in.borrow() {
            ctx.remove_listener(self_id);
        }
        // The running listener always finishes; a later log push proves it.
        l1.borrow_mut().push("finished".to_string());
    });
    *slot.borrow_mut() = Some(id);

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(*log.borrow(), vec!["self-remover", "finished"]);
    assert_eq!(reg.listener_count(), 0);

    // Second dispatch: nothing fires.
    let mut ev2 = bubbling_event();
    reg.dispatch(&doc, &mut ev2, c).unwrap();
    assert_eq!(*log.borrow(), vec!["self-remover", "finished"]);
}

#[test]
fn listener_added_during_dispatch_does_not_fire_in_same_dispatch() {
    let (doc, root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    let l_added = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |ctx| {
        l1.borrow_mut().push("adder".to_string());
        let added_log = l_added.clone();
        ctx.add_listener(root, "ping", ListenerOptions::default(), move |_| {
            added_log.borrow_mut().push("added".to_string());
        });
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    // Snapshot semantics: the newly added listener does not fire now,
    // even though its node (`root`) is later in the bubble path.
    assert_eq!(*log.borrow(), vec!["adder"]);

    let mut ev2 = bubbling_event();
    reg.dispatch(&doc, &mut ev2, c).unwrap();
    assert_eq!(*log.borrow(), vec!["adder", "adder", "added"]);
}

#[test]
fn multiple_listeners_same_node_fire_in_registration_order() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    for i in 1..=4 {
        let l = log.clone();
        reg.add_listener(c, "ping", ListenerOptions::default(), move |_| {
            l.borrow_mut().push(format!("l{}", i));
        });
    }

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(*log.borrow(), vec!["l1", "l2", "l3", "l4"]);
}

#[test]
fn event_on_detached_node_fires_only_at_target() {
    let mut doc = Document::new();
    let root = doc.root();
    let detached = doc.create_element("detached"); // no parent at all
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    reg.add_listener(detached, "ping", ListenerOptions::capture(), move |ctx| {
        l1.borrow_mut()
            .push(format!("detached:{:?}", ctx.event().phase()));
    });
    let l2 = log.clone();
    reg.add_listener(root, "ping", ListenerOptions::capture(), move |_| {
        l2.borrow_mut().push("root-capture".to_string());
    });
    let l3 = log.clone();
    reg.add_listener(root, "ping", ListenerOptions::default(), move |_| {
        l3.borrow_mut().push("root-bubble".to_string());
    });

    // Even a bubbling event cannot leave a detached target: the
    // propagation path is just the target itself.
    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, detached).unwrap();
    assert_eq!(*log.borrow(), vec!["detached:AtTarget"]);

    // A detached subtree still propagates inside that subtree.
    let inner = doc.create_element("inner");
    doc.append_child(detached, inner).unwrap();
    let l4 = log.clone();
    reg.add_listener(detached, "ping", ListenerOptions::default(), move |ctx| {
        l4.borrow_mut()
            .push(format!("detached-bubble:{:?}", ctx.event().phase()));
    });
    let mut ev2 = bubbling_event();
    reg.dispatch(&doc, &mut ev2, inner).unwrap();
    assert_eq!(
        *log.borrow(),
        vec![
            "detached:AtTarget",
            "detached:Capturing",
            "detached-bubble:Bubbling"
        ]
    );
}

#[test]
fn current_target_is_correct_in_every_phase() {
    let (doc, root, a, b, c) = three_level();
    let log: Rc<RefCell<Vec<(NodeId, NodeId, EventPhase)>>> = Rc::new(RefCell::new(Vec::new()));
    let mut reg = EventRegistry::new();

    for node in [root, a, b, c] {
        for capture in [true, false] {
            let l = log.clone();
            reg.add_listener(
                node,
                "ping",
                ListenerOptions {
                    capture,
                    once: false,
                    passive: false,
                },
                move |ctx| {
                    l.borrow_mut().push((
                        ctx.event().current_target().unwrap(),
                        ctx.event().target().unwrap(),
                        ctx.event().phase(),
                    ));
                },
            );
        }
    }

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();

    let entries = log.borrow().clone();
    // 3 ancestors x 2 phases + 2 at-target listeners = 8 invocations.
    assert_eq!(entries.len(), 8);
    // The target is constant and equals the dispatch target everywhere.
    assert!(entries.iter().all(|(_, t, _)| *t == c));
    // current_target walks root->b (capture), c (at-target), b->root (bubble).
    assert_eq!(
        entries.iter().map(|(cur, _, _)| *cur).collect::<Vec<_>>(),
        vec![root, a, b, c, c, b, a, root]
    );
    assert_eq!(
        entries.iter().map(|(_, _, p)| *p).collect::<Vec<_>>(),
        vec![
            EventPhase::Capturing,
            EventPhase::Capturing,
            EventPhase::Capturing,
            EventPhase::AtTarget,
            EventPhase::AtTarget,
            EventPhase::Bubbling,
            EventPhase::Bubbling,
            EventPhase::Bubbling,
        ]
    );

    // Outside of dispatch there is no current target and no phase.
    assert_eq!(ev.current_target(), None);
    assert_eq!(ev.phase(), EventPhase::None);
}

#[test]
fn prevent_default_sets_default_prevented_only_when_cancelable() {
    let (doc, _root, _a, _b, c) = three_level();
    let mut reg = EventRegistry::new();

    // Cancelable: prevent_default flips the flag.
    let mut ev = Event::new(
        "ping",
        EventInit {
            bubbles: true,
            cancelable: true,
        },
    );
    reg.add_listener(c, "ping", ListenerOptions::default(), |ctx| {
        assert!(!ctx.event().default_prevented());
        ctx.event_mut().prevent_default();
        assert!(ctx.event().default_prevented());
    });
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert!(ev.default_prevented());

    // Not cancelable: prevent_default is a no-op for the flag. A separate
    // event type keeps the two listener assertions independent.
    let mut ev2 = Event::new(
        "soft",
        EventInit {
            bubbles: true,
            cancelable: false,
        },
    );
    reg.add_listener(c, "soft", ListenerOptions::default(), |ctx| {
        ctx.event_mut().prevent_default();
        assert!(!ctx.event().default_prevented());
    });
    reg.dispatch(&doc, &mut ev2, c).unwrap();
    assert!(!ev2.default_prevented());
}

#[test]
fn default_prevented_persists_but_stop_flags_reset_between_dispatches() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::default(), move |ctx| {
        l1.borrow_mut().push("first".to_string());
        ctx.event_mut().prevent_default();
        ctx.event_mut().stop_immediate_propagation();
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert!(ev.default_prevented());
    assert!(!ev.propagation_stopped()); // stop flags are per-dispatch

    // Same event dispatched again: listeners run again, default_prevented
    // persists (DOM semantics).
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert!(ev.default_prevented());
    assert_eq!(*log.borrow(), vec!["first", "first"]);
}

#[test]
fn custom_event_carries_detail_to_listeners() {
    let (doc, _root, _a, _b, c) = three_level();
    let seen: Rc<RefCell<Vec<EventDetail>>> = Rc::new(RefCell::new(Vec::new()));
    let mut reg = EventRegistry::new();

    let s = seen.clone();
    reg.add_listener(c, "note", ListenerOptions::default(), move |ctx| {
        s.borrow_mut()
            .push(ctx.detail().cloned().unwrap_or(EventDetail::None));
    });

    let mut custom = CustomEvent::with_init(
        "note",
        EventInit {
            bubbles: true,
            cancelable: false,
        },
        EventDetail::Text("hello".to_string()),
    );
    // CustomEvent derefs to Event.
    assert_eq!(custom.event_type(), "note");
    assert!(custom.bubbles());
    assert_eq!(custom.detail(), &EventDetail::Text("hello".to_string()));

    reg.dispatch_custom(&doc, &mut custom, c).unwrap();

    // Detail variants round-trip; a plain Event dispatch yields None.
    let mut n = CustomEvent::new("note", EventDetail::Number(2.5));
    reg.dispatch_custom(&doc, &mut n, c).unwrap();
    let mut flag = CustomEvent::new("note", EventDetail::Bool(true));
    reg.dispatch_custom(&doc, &mut flag, c).unwrap();
    let mut plain = Event::new("note", EventInit::default());
    reg.dispatch(&doc, &mut plain, c).unwrap();

    assert_eq!(
        *seen.borrow(),
        vec![
            EventDetail::Text("hello".to_string()),
            EventDetail::Number(2.5),
            EventDetail::Bool(true),
            EventDetail::None,
        ]
    );
}

#[test]
fn event_metadata_is_reported() {
    let (doc, _root, _a, _b, c) = three_level();
    let mut reg = EventRegistry::new();
    let mut ev = Event::new(
        "MyEvent",
        EventInit {
            bubbles: true,
            cancelable: true,
        },
    );

    assert_eq!(ev.event_type(), "MyEvent");
    assert!(ev.bubbles());
    assert!(ev.cancelable());
    assert_eq!(ev.target(), None);
    assert_eq!(ev.phase(), EventPhase::None);
    assert!(!ev.default_prevented());
    // timeStamp is stamped at construction (ms since UNIX epoch).
    assert!(ev.time_stamp() > 0);

    reg.add_listener(c, "MyEvent", ListenerOptions::default(), |ctx| {
        assert_eq!(ctx.event().event_type(), "MyEvent");
    });
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(ev.target(), Some(c));
    // Event type matching is case-sensitive.
    let mut wrong_case = Event::new("myevent", EventInit::default());
    reg.dispatch(&doc, &mut wrong_case, c).unwrap();
}

#[test]
fn passive_listener_cannot_prevent_default() {
    let (doc, _root, _a, _b, c) = three_level();
    let mut reg = EventRegistry::new();

    reg.add_listener(c, "ping", ListenerOptions::passive(), |ctx| {
        assert!(ctx.event().in_passive_listener());
        // Even on a cancelable event, a passive listener cannot cancel.
        ctx.event_mut().prevent_default();
        assert!(!ctx.event().default_prevented());
    });

    let mut ev = bubbling_event(); // bubbles: true, cancelable: true
    assert!(ev.cancelable());
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert!(!ev.default_prevented());
}

#[test]
fn non_passive_listener_can_prevent_default() {
    let (doc, _root, _a, _b, c) = three_level();
    let mut reg = EventRegistry::new();

    reg.add_listener(c, "ping", ListenerOptions::new(), |ctx| {
        assert!(!ctx.event().in_passive_listener());
        ctx.event_mut().prevent_default();
        assert!(ctx.event().default_prevented());
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert!(ev.default_prevented());
}

#[test]
fn passive_flag_is_scoped_to_a_single_callback() {
    let (doc, _root, _a, _b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    // The passive listener runs first and cannot cancel.
    let l1 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::passive(), move |ctx| {
        l1.borrow_mut().push("passive".to_string());
        assert!(ctx.event().in_passive_listener());
        ctx.event_mut().prevent_default();
        assert!(!ctx.event().default_prevented());
    });
    // The following non-passive listener is unaffected and can cancel.
    let l2 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::new(), move |ctx| {
        l2.borrow_mut().push("normal".to_string());
        assert!(!ctx.event().in_passive_listener());
        ctx.event_mut().prevent_default();
        assert!(ctx.event().default_prevented());
    });
    // A capture-phase passive listener also works and is scoped.
    let l3 = log.clone();
    reg.add_listener(
        doc.root(),
        "ping",
        ListenerOptions::passive_capture(),
        move |ctx| {
            l3.borrow_mut().push("capture-passive".to_string());
            assert!(ctx.event().in_passive_listener());
            ctx.event_mut().prevent_default();
        },
    );

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(*log.borrow(), vec!["capture-passive", "passive", "normal"]);
    assert!(ev.default_prevented());
    // Outside dispatch the suppression flag is cleared again.
    assert!(!ev.in_passive_listener());
}

#[test]
fn passive_listener_still_gets_event_and_can_stop_propagation() {
    let (doc, _root, _a, b, c) = three_level();
    let log = new_log();
    let mut reg = EventRegistry::new();

    let l1 = log.clone();
    reg.add_listener(c, "ping", ListenerOptions::passive(), move |ctx| {
        l1.borrow_mut().push(format!(
            "target:{:?}:{}",
            ctx.event().phase(),
            ctx.event().event_type()
        ));
    });
    let l2 = log.clone();
    reg.add_listener(b, "ping", ListenerOptions::passive(), move |ctx| {
        l2.borrow_mut().push("b".to_string());
        // Passive only blocks preventDefault; propagation control still works.
        ctx.event_mut().stop_propagation();
    });
    let l3 = log.clone();
    reg.add_listener(doc.root(), "ping", ListenerOptions::new(), move |_| {
        l3.borrow_mut().push("root".to_string());
    });

    let mut ev = bubbling_event();
    reg.dispatch(&doc, &mut ev, c).unwrap();
    assert_eq!(*log.borrow(), vec!["target:AtTarget:ping", "b"]);
}

#[test]
fn as_passive_builder_preserves_other_options() {
    let opts = ListenerOptions::once().as_passive();
    assert!(opts.once);
    assert!(opts.passive);
    assert!(!opts.capture);
}

#[test]
fn dispatch_rejects_unknown_target() {
    let mut foreign_doc = Document::new();
    let foreign = foreign_doc.create_element("x"); // NodeId index 1
    let doc = Document::new(); // contains only the document node (index 0)
    let mut reg = EventRegistry::new();
    let mut ev = bubbling_event();

    assert_eq!(
        reg.dispatch(&doc, &mut ev, foreign),
        Err(DispatchError::UnknownTarget(foreign))
    );
    // Nothing was dispatched: no target, no phase.
    assert_eq!(ev.target(), None);
    assert_eq!(ev.phase(), EventPhase::None);
}
