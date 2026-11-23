//! End-to-end tests for deterministic `MessageChannel` / `MessagePort`
//! messaging and transferables, including hand-off to and from workers.
//!
//! Everything is host-pumped: `WorkerScheduler::pump_messages` (and
//! `pump_worker`, which calls it) are the only things that make a port make
//! progress. No OS threads, timers or wall-clock time are involved.

use gudea_webapi::{Runtime, WorkerScheduler};

fn eval(rt: &mut Runtime, src: &str) -> gudea_javascript::Value {
    rt.eval(src)
        .unwrap_or_else(|e| panic!("eval failed for {src:?}: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn setup() -> (WorkerScheduler, Runtime) {
    let scheduler = WorkerScheduler::new();
    let mut rt = Runtime::new();
    scheduler.install(&mut rt);
    (scheduler, rt)
}

// 1 -------------------------------------------------------------------------
#[test]
fn messaging_globals_are_installed_and_mirrored_on_window() {
    let (_s, mut rt) = setup();
    assert_eq!(debug(&mut rt, "typeof MessageChannel"), "\"function\"");
    assert_eq!(
        debug(&mut rt, "typeof window.MessageChannel"),
        "\"function\""
    );
    assert_eq!(debug(&mut rt, "typeof MessagePort"), "\"function\"");
}

// 2 -------------------------------------------------------------------------
#[test]
fn channel_creates_two_ports_linked_in_both_directions() {
    let (s, mut rt) = setup();
    eval(&mut rt, "var ch = new MessageChannel();");
    assert_eq!(debug(&mut rt, "ch.port1 !== ch.port2"), "true");
    assert_eq!(debug(&mut rt, "ch.port1.name"), "\"port:0\"");
    assert_eq!(debug(&mut rt, "ch.port2.name"), "\"port:1\"");
    assert_eq!(s.port_count(), 2);
    assert_eq!(s.port_peer(0), Some(1));
    assert_eq!(s.port_peer(1), Some(0));
}

// 3 -------------------------------------------------------------------------
#[test]
fn port1_to_port2_round_trip() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ got.push(e.data); }; \
         ch.port1.postMessage('hello');",
    );
    assert_eq!(s.port_pending(1), 1);
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"hello\"");
}

// 4 -------------------------------------------------------------------------
#[test]
fn port2_to_port1_round_trip() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port1.onmessage = function(e){ got.push(e.data); }; \
         ch.port2.postMessage('back');",
    );
    assert_eq!(s.port_pending(0), 1);
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"back\"");
}

// 5 -------------------------------------------------------------------------
#[test]
fn messages_queue_until_started_and_a_handler_exists() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; ch.port1.postMessage('a');",
    );
    assert_eq!(s.pump_messages(), 0);
    assert_eq!(s.port_pending(1), 1);
    assert!(!s.port_started(1));

    eval(&mut rt, "ch.port2.start();");
    assert!(s.port_started(1));
    assert_eq!(s.pump_messages(), 0); // started, but no handler yet
    assert_eq!(s.port_pending(1), 1);

    eval(
        &mut rt,
        "ch.port2.onmessage = function(e){ got.push(e.data); };",
    );
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"a\"");
}

// 6 -------------------------------------------------------------------------
#[test]
fn setting_onmessage_implicitly_starts_the_port() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port1.postMessage(5); \
         ch.port2.onmessage = function(e){ got.push(e.data); };",
    );
    assert!(s.port_started(1));
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"5\"");
}

// 7 -------------------------------------------------------------------------
#[test]
fn port_messages_are_delivered_in_fifo_order() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ got.push(e.data); }; \
         ch.port1.postMessage(1); ch.port1.postMessage(2); ch.port1.postMessage(3);",
    );
    assert_eq!(s.port_pending(1), 3);
    assert_eq!(s.pump_messages(), 3);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1,2,3\"");
    assert_eq!(s.port_pending(1), 0);
}

// 8 -------------------------------------------------------------------------
#[test]
fn close_clears_the_queue_and_stops_delivery() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port1.postMessage(1); \
         ch.port2.onmessage = function(e){ got.push(e.data); }; \
         ch.port2.close();",
    );
    assert!(s.port_closed(1));
    assert_eq!(s.port_pending(1), 0);
    assert_eq!(s.pump_messages(), 0);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"\"");
}

// 9 -------------------------------------------------------------------------
#[test]
fn a_closed_port_and_its_peer_reject_posts() {
    let (s, mut rt) = setup();
    eval(&mut rt, "var ch = new MessageChannel(); ch.port2.close();");
    let err = rt.eval("ch.port2.postMessage(1)").unwrap_err();
    assert!(err.message.contains("closed"), "{}", err.message);
    let err = rt.eval("ch.port1.postMessage(1)").unwrap_err();
    assert!(err.message.contains("peer MessagePort is closed"));
    assert_eq!(s.port_pending(0), 0);
}

// 10 ------------------------------------------------------------------------
#[test]
fn a_transferred_port_wrapper_is_detached_and_rejects_posts() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         a.port1.postMessage(b.port2, [b.port2.name]);",
    );
    assert_eq!(s.port_pending(1), 1);
    let err = rt.eval("b.port2.postMessage('x')").unwrap_err();
    assert!(err.message.contains("detached"), "{}", err.message);
}

// 11 ------------------------------------------------------------------------
#[test]
fn transfer_list_entries_must_be_named_handle_strings() {
    let (_s, mut rt) = setup();
    eval(&mut rt, "var a = new MessageChannel();");
    let err = rt.eval("a.port1.postMessage(1, [42])").unwrap_err();
    assert!(err.message.contains("handle strings"));
    let err = rt.eval("a.port1.postMessage(1, ['bogus'])").unwrap_err();
    assert!(err.message.contains("invalid transfer handle"));
}

// 12 ------------------------------------------------------------------------
#[test]
fn an_unknown_transfer_handle_is_rejected() {
    let (_s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel();",
    );
    let err = rt
        .eval("a.port1.postMessage(1, [b.port2.name])")
        .unwrap_err();
    assert!(err.message.contains("not found in the message"));
    // The failed transfer did not detach b.port2.
    assert!(rt.eval("b.port2.postMessage(2)").is_ok());
}

// 13 ------------------------------------------------------------------------
#[test]
fn a_port_without_a_transfer_list_cannot_be_cloned() {
    let (_s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel();",
    );
    let err = rt.eval("a.port1.postMessage({ p: b.port2 })").unwrap_err();
    assert!(err.message.contains("without a transfer list"));
    assert!(rt.eval("b.port2.postMessage(1)").is_ok());
}

// 14 ------------------------------------------------------------------------
#[test]
fn a_transferred_port_is_rebuilt_in_data_and_event_ports() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var got = null; \
         a.port2.onmessage = function(e){ got = e; }; \
         a.port1.postMessage({ p: b.port2 }, [b.port2.name]);",
    );
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.data.p === got.ports[0]"), "true");
    assert_eq!(
        debug(&mut rt, "typeof got.data.p.postMessage"),
        "\"function\""
    );
    assert_eq!(debug(&mut rt, "got.data.p.name"), "\"port:3\"");
}

// 15 ------------------------------------------------------------------------
#[test]
fn the_receiver_can_use_the_fresh_port_wrapper() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var got = null; var back = []; \
         b.port1.onmessage = function(e){ back.push(e.data); }; \
         a.port2.onmessage = function(e){ got = e; }; \
         a.port1.postMessage({ p: b.port2 }, [b.port2.name]);",
    );
    s.pump_messages();
    eval(&mut rt, "got.data.p.postMessage('back');");
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "back.join(',')"), "\"back\"");
}

// 16 ------------------------------------------------------------------------
#[test]
fn cyclic_values_containing_a_transferred_port_survive() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var c = { n: 7 }; c.self = c; c.p = b.port2; \
         var got = null; \
         a.port2.onmessage = function(e){ got = e.data; }; \
         a.port1.postMessage(c, [b.port2.name]);",
    );
    s.pump_messages();
    assert_eq!(debug(&mut rt, "got.self === got"), "true");
    assert_eq!(debug(&mut rt, "got.n"), "7");
    assert_eq!(debug(&mut rt, "typeof got.p.postMessage"), "\"function\"");
    assert_eq!(debug(&mut rt, "c.n"), "7");
}

// 17 ------------------------------------------------------------------------
#[test]
fn multiple_channels_are_isolated() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var ga = [], gb = []; \
         a.port2.onmessage = function(e){ ga.push(e.data); }; \
         b.port2.onmessage = function(e){ gb.push(e.data); }; \
         a.port1.postMessage('A'); b.port1.postMessage('B');",
    );
    assert_eq!(s.pump_messages(), 2);
    assert_eq!(debug(&mut rt, "ga.join(',')"), "\"A\"");
    assert_eq!(debug(&mut rt, "gb.join(',')"), "\"B\"");
}

// 18 ------------------------------------------------------------------------
#[test]
fn structured_clone_of_a_port_is_rejected() {
    let (_s, mut rt) = setup();
    eval(&mut rt, "var ch = new MessageChannel();");
    let err = rt.eval("structuredClone(ch.port1)").unwrap_err();
    assert!(err.message.contains("cannot be cloned"));
}

// 19 ------------------------------------------------------------------------
#[test]
fn a_port_goes_into_a_worker_and_back() {
    let s = WorkerScheduler::new();
    s.register_script(
        "relay",
        r#"
        onmessage = function(e) {
            var p = e.ports[0];
            console.log('same: ' + (p === e.data.p));
            p.onmessage = function(ev) { console.log('worker port got: ' + ev.data); };
            p.postMessage('from worker');
            postMessage({ p: p }, [p.name]);
        };
        "#,
    )
    .unwrap();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        r#"
        var ch = new MessageChannel();
        var owner_got = [];
        ch.port1.onmessage = function(e){ owner_got.push(e.data); };
        var relay = new Worker('relay');
        var returned = null;
        relay.onmessage = function(e){
            console.log('owner got port: ' + (e.data.p === e.ports[0]));
            returned = e.data.p;
            ch.port1.postMessage('from owner');
        };
        relay.postMessage({ p: ch.port2 }, [ch.port2.name]);
        "#,
    );
    let id = s.ids()[0];
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 1);
    assert_eq!(result.replies_delivered, 1);

    assert_eq!(debug(&mut rt, "owner_got.join(',')"), "\"from worker\"");
    assert_eq!(rt.console(), vec!["owner got port: true"]);
    assert_eq!(
        s.worker_console(id).unwrap(),
        vec!["same: true", "worker port got: from owner"]
    );
    // The sender's wrapper is detached; the one received back is live.
    assert!(rt.eval("ch.port2.postMessage('x')").is_err());
    assert_eq!(debug(&mut rt, "returned.name"), "\"port:1\"");
    assert!(rt.eval("returned.postMessage('y')").is_ok());
}

// 20 ------------------------------------------------------------------------
#[test]
fn worker_post_message_with_transfer_detaches_the_sender() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); \
         var w = new Worker('onmessage = function(e){}'); \
         w.postMessage(ch.port2, [ch.port2.name]);",
    );
    let err = rt.eval("ch.port2.postMessage(1)").unwrap_err();
    assert!(err.message.contains("detached"));
    assert_eq!(s.pending_inbound(s.ids()[0]).unwrap(), 1);
}

// 21 ------------------------------------------------------------------------
#[test]
fn worker_can_transfer_a_received_port_back_with_its_own_post_message() {
    let s = WorkerScheduler::new();
    s.register_script(
        "returner",
        "onmessage = function(e){ var p = e.ports[0]; postMessage(p, [p.name]); };",
    )
    .unwrap();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); \
         var w = new Worker('returner'); \
         var got = null; \
         w.onmessage = function(e){ got = e.ports[0]; }; \
         w.postMessage(ch.port2, [ch.port2.name]);",
    );
    let id = s.ids()[0];
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.replies_delivered, 1);
    assert_eq!(debug(&mut rt, "got.name"), "\"port:1\"");
    assert!(rt.eval("got.postMessage('ok')").is_ok());
}

// 22 ------------------------------------------------------------------------
#[test]
fn closing_a_port_inside_its_handler_stops_later_messages() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ \
             got.push(e.data); if (e.data === 1) { ch.port2.close(); } \
         }; \
         ch.port1.postMessage(1); ch.port1.postMessage(2);",
    );
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1\"");
    assert!(s.port_closed(1));
    assert_eq!(s.port_pending(1), 0);
}

// 23 ------------------------------------------------------------------------
#[test]
fn starting_without_a_handler_leaves_messages_queued() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.start(); ch.port1.postMessage(7);",
    );
    assert!(s.port_started(1));
    assert_eq!(s.pump_messages(), 0);
    assert_eq!(s.port_pending(1), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"\"");
}

// 24 ------------------------------------------------------------------------
#[test]
fn pump_messages_reports_only_actual_deliveries() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ got.push(e.data); }; \
         ch.port1.postMessage('a'); ch.port1.postMessage('b');",
    );
    assert_eq!(s.pump_messages(), 2);
    assert_eq!(s.pump_messages(), 0);
    assert_eq!(debug(&mut rt, "got.join('')"), "\"ab\"");
}

// 25 ------------------------------------------------------------------------
#[test]
fn scheduler_exposes_port_introspection() {
    let (s, mut rt) = setup();
    eval(&mut rt, "var ch = new MessageChannel();");
    assert_eq!(s.port_count(), 2);
    assert_eq!(s.port_peer(0), Some(1));
    assert_eq!(s.port_peer(1), Some(0));
    assert_eq!(s.port_pending(0), 0);
    assert!(!s.port_started(0));
    assert!(!s.port_closed(0));
    assert_eq!(s.port_peer(999), None);
}

// 26 ------------------------------------------------------------------------
#[test]
fn message_port_cannot_be_constructed_directly() {
    let (_s, mut rt) = setup();
    let err = rt.eval("new MessagePort()").unwrap_err();
    assert!(err.message.contains("Illegal constructor"));
}

// 27 ------------------------------------------------------------------------
#[test]
fn onmessage_getter_and_setter_round_trip() {
    let (_s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var f = function(e){}; ch.port2.onmessage = f;",
    );
    assert_eq!(debug(&mut rt, "ch.port2.onmessage === f"), "true");
    eval(&mut rt, "ch.port2.onmessage = null;");
    assert_eq!(debug(&mut rt, "ch.port2.onmessage === null"), "true");
    let err = rt.eval("ch.port2.onmessage = 1").unwrap_err();
    assert!(err.message.contains("callable"));
}

// 28 ------------------------------------------------------------------------
#[test]
fn one_port_referenced_twice_is_a_single_wrapper_on_receipt() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var got = null; \
         a.port2.onmessage = function(e){ got = e.data; }; \
         a.port1.postMessage({ x: b.port2, y: b.port2 }, [b.port2.name]);",
    );
    s.pump_messages();
    assert_eq!(debug(&mut rt, "got.x === got.y"), "true");
    assert_eq!(debug(&mut rt, "got.x.name"), "\"port:3\"");
}

// 29 ------------------------------------------------------------------------
#[test]
fn every_method_of_a_detached_wrapper_throws() {
    let (_s, mut rt) = setup();
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         a.port1.postMessage(b.port2, [b.port2.name]);",
    );
    for expr in [
        "b.port2.postMessage(1)",
        "b.port2.start()",
        "b.port2.close()",
        "b.port2.onmessage = function(e){}",
    ] {
        let err = rt.eval(expr).unwrap_err();
        assert!(err.message.contains("detached"), "{expr}: {}", err.message);
    }
}

// 30 ------------------------------------------------------------------------
#[test]
fn message_data_is_a_copy_not_an_alias() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var obj = { n: 1 }; var got = null; \
         ch.port2.onmessage = function(e){ got = e.data; e.data.n = 99; }; \
         ch.port1.postMessage(obj);",
    );
    s.pump_messages();
    assert_eq!(debug(&mut rt, "obj.n"), "1");
    assert_eq!(debug(&mut rt, "got.n"), "99");
}

// 31 ------------------------------------------------------------------------
#[test]
fn a_port_posted_to_a_worker_without_transfer_is_rejected() {
    let (s, mut rt) = setup();
    eval(
        &mut rt,
        "var ch = new MessageChannel(); \
         var w = new Worker('onmessage = function(e){}');",
    );
    let id = s.ids()[0];
    let err = rt.eval("w.postMessage(ch.port2)").unwrap_err();
    assert!(err.message.contains("without a transfer list"));
    assert_eq!(s.pending_inbound(id).unwrap(), 0);
    assert!(rt.eval("ch.port2.postMessage(1)").is_ok());
}

// 32 ------------------------------------------------------------------------
#[test]
fn rust_api_can_create_linked_channels() {
    let (s, _rt) = setup();
    let (_p1, _p2) = s.create_channel();
    assert_eq!(s.port_count(), 2);
    assert_eq!(s.port_peer(0), Some(1));
    assert_eq!(s.port_peer(1), Some(0));
    assert_eq!(s.pump_messages(), 0);
}
