//! End-to-end tests for the deterministic Web Workers data model.
//!
//! No threads are involved: every assertion drives the worker explicitly with
//! `WorkerScheduler::pump_worker` and inspects real JS callbacks run by the
//! gudea-javascript interpreter.

use gudea_javascript::Value;
use gudea_webapi::{Runtime, WorkerError, WorkerLimits, WorkerScheduler};

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src)
        .unwrap_or_else(|e| panic!("eval failed for {src:?}: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

/// Quote a Rust string as a JS double-quoted string literal.
fn js_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn setup(source: &str) -> (WorkerScheduler, Runtime, u64) {
    let scheduler = WorkerScheduler::new();
    let mut rt = Runtime::new();
    scheduler.install(&mut rt);
    eval(&mut rt, &format!("var w = new Worker({});", js_str(source)));
    let id = *scheduler.ids().last().expect("worker was constructed");
    (scheduler, rt, id)
}

#[test]
fn constructor_creates_worker_record_with_data_state() {
    let (s, mut rt, id) = setup("onmessage = function(e) {};");
    assert_eq!(s.worker_count(), 1);
    assert_eq!(id, 1);
    assert!(!s.is_terminated(id).unwrap());
    assert_eq!(debug(&mut rt, "w.id"), "1");
    assert_eq!(debug(&mut rt, "w.terminated"), "false");
    assert_eq!(debug(&mut rt, "w.specifier === null"), "true");
}

#[test]
fn constructor_from_registered_specifier() {
    let s = WorkerScheduler::new();
    s.register_script("echo", "onmessage = function(e){ postMessage(e.data); }")
        .unwrap();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var w = new Worker('echo'); \
         w.onmessage = function(e){ console.log(e.data); }; \
         w.postMessage(9);",
    );
    assert_eq!(debug(&mut rt, "w.specifier"), "\"echo\"");
    let id = s.ids()[0];
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.replies_delivered, 1);
    assert_eq!(rt.console(), vec!["9"]);
}

#[test]
fn unknown_specifier_is_rejected() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    let err = rt.eval("new Worker({ specifier: 'missing' })").unwrap_err();
    assert!(err.message.contains("no worker script registered"));
    assert_eq!(s.worker_count(), 0);
}

#[test]
fn message_round_trip_via_owner_onmessage() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(e.data * 2); };");
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log(e.data); }; w.postMessage(21);",
    );
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 1);
    assert_eq!(result.replies_delivered, 1);
    assert_eq!(rt.console(), vec!["42"]);
}

#[test]
fn messages_are_processed_in_fifo_order() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(e.data); };");
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); }; \
         w.postMessage(1); w.postMessage(2); w.postMessage(3);",
    );
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 3);
    assert_eq!(result.replies_delivered, 3);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1,2,3\"");
}

#[test]
fn multiple_workers_are_isolated() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var a = new Worker('onmessage = function(e){ postMessage(e.data * 2); }'); \
         var b = new Worker('onmessage = function(e){ postMessage(e.data + 100); }'); \
         var got = []; \
         a.onmessage = function(e){ got.push('a' + e.data); }; \
         b.onmessage = function(e){ got.push('b' + e.data); }; \
         a.postMessage(3); b.postMessage(3);",
    );
    let ids = s.ids();
    assert_eq!(ids.len(), 2);
    s.pump_worker(ids[0]).unwrap();
    s.pump_worker(ids[1]).unwrap();
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"a6,b103\"");
}

#[test]
fn pumping_one_worker_does_not_drain_another() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var a = new Worker('onmessage = function(e){}'); \
         var b = new Worker('onmessage = function(e){}'); \
         a.postMessage(1); b.postMessage(2);",
    );
    let ids = s.ids();
    s.pump_worker(ids[0]).unwrap();
    assert_eq!(s.pending_inbound(ids[0]).unwrap(), 0);
    assert_eq!(s.pending_inbound(ids[1]).unwrap(), 1);
}

#[test]
fn owner_terminate_prevents_pumping() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(e.data); };");
    eval(&mut rt, "w.postMessage(1); w.terminate();");
    assert!(s.is_terminated(id).unwrap());
    // Termination is a sticky flag; queued data is left for inspection.
    assert_eq!(s.pending_inbound(id).unwrap(), 1);
    let err = s.pump_worker(id).unwrap_err();
    assert!(matches!(err, WorkerError::Terminated(x) if x == id));
}

#[test]
fn terminate_is_observable_as_data_and_rejects_posts() {
    let (s, mut rt, id) = setup("onmessage = function(e){};");
    eval(&mut rt, "w.terminate();");
    assert_eq!(debug(&mut rt, "w.terminated"), "true");
    let err = rt.eval("w.postMessage(1)").unwrap_err();
    assert!(err.message.contains("terminated"));
    assert_eq!(s.pending_inbound(id).unwrap(), 0);
}

#[test]
fn close_from_worker_terminates_the_worker() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(e.data); close(); };");
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log(e.data); }; w.postMessage(5);",
    );
    let result = s.pump_worker(id).unwrap();
    assert!(result.worker_terminated);
    assert!(s.is_terminated(id).unwrap());
    assert_eq!(debug(&mut rt, "w.terminated"), "true");
    assert_eq!(rt.console(), vec!["5"]);
}

#[test]
fn close_stops_further_queued_messages() {
    let (s, mut rt, id) =
        setup("onmessage = function(e){ postMessage(e.data); if (e.data === 1) { close(); } };");
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); }; \
         w.postMessage(1); w.postMessage(2);",
    );
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 1);
    assert_eq!(result.replies_delivered, 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1\"");
    assert_eq!(s.pending_inbound(id).unwrap(), 1);
}

#[test]
fn worker_console_is_captured_separately() {
    let (s, mut rt, id) =
        setup("onmessage = function(e){ console.log('worker', e.data); postMessage(e.data); };");
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log('owner', e.data); }; \
         console.log('start'); w.postMessage(7);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["start", "owner 7"]);
    assert_eq!(s.worker_console(id).unwrap(), vec!["worker 7"]);
}

#[test]
fn self_post_message_and_self_alias_work() {
    let (s, mut rt, id) = setup("self.onmessage = function(e){ self.postMessage(e.data + 1); };");
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log(e.data); }; w.postMessage(41);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["42"]);
}

#[test]
fn global_onmessage_registration_is_observed() {
    let (s, mut rt, id) = setup(
        "onmessage = function(e){ postMessage(typeof self === 'object' && self.self === self); };",
    );
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log(e.data); }; w.postMessage(0);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["true"]);
}

#[test]
fn self_onmessage_accessor_round_trips_handler() {
    let (s, mut rt, id) =
        setup("self.onmessage = function(e){ postMessage(self.onmessage === onmessage); };");
    eval(
        &mut rt,
        "w.onmessage = function(e){ console.log(e.data); }; w.postMessage(0);",
    );
    s.pump_worker(id).unwrap();
    // The global assignment syncs into the same durable slot used by self.
    assert_eq!(rt.console(), vec!["true"]);
}

#[test]
fn posted_values_are_copies_not_aliases() {
    let (s, mut rt, id) = setup("onmessage = function(e){ e.data.n = 5; postMessage(e.data); };");
    eval(
        &mut rt,
        "var obj = { n: 1 }; \
         w.onmessage = function(e){ console.log(e.data.n); }; \
         w.postMessage(obj); obj.n = 99;",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["5"]);
    assert_eq!(debug(&mut rt, "obj.n"), "99");
}

#[test]
fn cyclic_values_survive_the_worker_boundary() {
    let (s, mut rt, id) = setup(
        "onmessage = function(e){ \
           postMessage({ ok: e.data.self === e.data && e.data.n === 7 }); \
         };",
    );
    eval(
        &mut rt,
        "var c = {}; c.self = c; c.n = 7; \
         w.onmessage = function(e){ console.log(e.data.ok); }; \
         w.postMessage(c);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["true"]);
    assert_eq!(debug(&mut rt, "c.self === c"), "true");
}

#[test]
fn nested_objects_and_arrays_are_deep_copied() {
    let (s, mut rt, id) = setup(
        "onmessage = function(e){ e.data.a.b = 99; postMessage(e.data.a.b + e.data.list[1]); };",
    );
    eval(
        &mut rt,
        "var o = { a: { b: 1 }, list: [10, 20] }; \
         w.onmessage = function(e){ console.log(e.data); }; \
         w.postMessage(o);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["119"]);
    assert_eq!(debug(&mut rt, "o.a.b"), "1");
}

#[test]
fn inbound_queue_is_bounded() {
    let s = WorkerScheduler::with_limits(WorkerLimits {
        max_queue: 2,
        max_steps: 1000,
    });
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var w = new Worker('onmessage = function(e){}'); w.postMessage(1); w.postMessage(2);",
    );
    let id = s.ids()[0];
    let err = rt.eval("w.postMessage(3)").unwrap_err();
    assert!(err.message.contains("inbound queue is full"));
    assert_eq!(s.pending_inbound(id).unwrap(), 2);
}

#[test]
fn outbound_queue_is_bounded() {
    let s = WorkerScheduler::with_limits(WorkerLimits {
        max_queue: 2,
        max_steps: 1000,
    });
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var w = new Worker('onmessage = function(e){ postMessage(1); postMessage(2); postMessage(3); }'); \
         w.postMessage(0);",
    );
    let id = s.ids()[0];
    let err = s.pump_worker(id).unwrap_err();
    assert!(matches!(err, WorkerError::JavaScript(_)));
    assert_eq!(s.pending_outbound(id).unwrap(), 2);
}

#[test]
fn script_step_limit_rejects_large_scripts() {
    let s = WorkerScheduler::with_limits(WorkerLimits {
        max_queue: 8,
        max_steps: 3,
    });
    let mut rt = Runtime::new();
    s.install(&mut rt);
    let err = rt
        .eval("new Worker('var a=1; var b=2; var c=3; onmessage=function(e){};')")
        .unwrap_err();
    assert!(err.message.contains("step limit"));
    assert_eq!(s.worker_count(), 0);
}

#[test]
fn per_message_steps_leave_remaining_messages_queued() {
    let s = WorkerScheduler::with_limits(WorkerLimits {
        max_queue: 8,
        max_steps: 2,
    });
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var w = new Worker('onmessage = function(e){ postMessage(e.data); };'); \
         var got = []; w.onmessage = function(e){ got.push(e.data); }; \
         w.postMessage(1); w.postMessage(2); w.postMessage(3);",
    );
    let id = s.ids()[0];
    let first = s.pump_worker(id).unwrap();
    assert_eq!(first.messages_run, 1);
    assert_eq!(s.pending_inbound(id).unwrap(), 2);
    s.pump_worker(id).unwrap();
    s.pump_worker(id).unwrap();
    assert_eq!(s.pending_inbound(id).unwrap(), 0);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1,2,3\"");
}

#[test]
fn pumping_an_empty_worker_runs_no_messages() {
    let (s, _rt, id) = setup("onmessage = function(e){};");
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 0);
    assert_eq!(result.replies_delivered, 0);
    assert_eq!(result.worker_id, id);
}

#[test]
fn pumping_unknown_worker_is_an_error() {
    let s = WorkerScheduler::new();
    assert!(matches!(
        s.pump_worker(999),
        Err(WorkerError::UnknownWorker(999))
    ));
}

#[test]
fn replies_without_owner_handler_are_dropped() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(7); };");
    eval(&mut rt, "w.postMessage(1);");
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.messages_run, 1);
    assert_eq!(result.replies_delivered, 0);
    assert_eq!(s.pending_outbound(id).unwrap(), 0);
}

#[test]
fn worker_post_after_close_is_rejected_inside_worker() {
    let (s, mut rt, id) = setup(
        "onmessage = function(e){ \
           postMessage(1); close(); \
           try { postMessage(2); } catch (err) { console.log('blocked'); } \
         };",
    );
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); }; w.postMessage(0);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(s.worker_console(id).unwrap(), vec!["blocked"]);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1\"");
}

#[test]
fn rust_api_post_message_crosses_the_boundary() {
    let (s, mut rt, id) = setup("onmessage = function(e){ postMessage(e.data.n); };");
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); };",
    );
    let value = eval(&mut rt, "({ n: 12 })");
    s.post_message(id, &value).unwrap();
    s.pump_worker(id).unwrap();
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"12\"");
}

#[test]
fn rust_api_terminate_marks_the_same_flag() {
    let (s, _rt, id) = setup("onmessage = function(e){};");
    s.terminate(id).unwrap();
    assert!(s.is_terminated(id).unwrap());
    assert!(matches!(
        s.post_message(id, &Value::Number(1.0)),
        Err(WorkerError::Terminated(x)) if x == id
    ));
    assert!(matches!(
        s.terminate(999),
        Err(WorkerError::UnknownWorker(999))
    ));
}

#[test]
fn scheduler_exposes_source_specifier_and_script_steps() {
    let source = "var a = 1; onmessage = function(e){};";
    let (s, _rt, id) = setup(source);
    assert_eq!(s.source(id).unwrap(), source);
    assert_eq!(s.specifier(id).unwrap(), None);
    assert_eq!(s.script_steps(id).unwrap(), 2);
}

#[test]
fn outbound_replies_are_delivered_in_fifo_order() {
    let (s, mut rt, id) =
        setup("onmessage = function(e){ postMessage('a'); postMessage('b'); postMessage('c'); };");
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); }; w.postMessage(0);",
    );
    let result = s.pump_worker(id).unwrap();
    assert_eq!(result.replies_delivered, 3);
    assert_eq!(debug(&mut rt, "got.join('')"), "\"abc\"");
}

#[test]
fn constructor_rejects_invalid_arguments_and_bad_syntax() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    assert!(rt.eval("new Worker(42)").is_err());
    assert!(rt.eval("new Worker({})").is_err());
    let err = rt.eval("new Worker('var = ;')").unwrap_err();
    assert!(err.message.contains("worker script syntax error"));
    assert_eq!(s.worker_count(), 0);
}

#[test]
fn descriptor_source_form_is_supported() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var w = new Worker({ source: 'onmessage = function(e){ postMessage(e.data); }' }); \
         w.onmessage = function(e){ console.log(e.data); }; w.postMessage(17);",
    );
    let id = s.ids()[0];
    s.pump_worker(id).unwrap();
    assert_eq!(rt.console(), vec!["17"]);
    assert_eq!(s.specifier(id).unwrap(), None);
}

#[test]
fn worker_constructor_is_also_mirrored_on_window() {
    let (_s, mut rt, _id) = setup("onmessage = function(e){};");
    assert_eq!(debug(&mut rt, "typeof Worker"), "\"function\"");
    assert_eq!(debug(&mut rt, "typeof window.Worker"), "\"function\"");
}

#[test]
fn worker_script_state_is_rebuilt_for_each_pump() {
    let (s, mut rt, id) = setup(
        "var count = 0; \
         onmessage = function(e){ count = count + 1; postMessage(count); };",
    );
    eval(
        &mut rt,
        "var got = []; w.onmessage = function(e){ got.push(e.data); }; \
         w.postMessage(0); w.postMessage(0);",
    );
    s.pump_worker(id).unwrap();
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1,2\"");
    eval(&mut rt, "w.postMessage(0);");
    s.pump_worker(id).unwrap();
    // A fresh Runtime is evaluated on the next pump, so `count` starts over.
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1,2,1\"");
}

#[test]
fn functions_cannot_cross_the_message_boundary() {
    let (s, mut rt, id) = setup("onmessage = function(e){};");
    let err = rt.eval("w.postMessage(function(){})").unwrap_err();
    assert!(err.message.contains("functions cannot be cloned"));
    assert_eq!(s.pending_inbound(id).unwrap(), 0);
}

#[test]
fn registered_script_can_be_removed() {
    let s = WorkerScheduler::new();
    s.register_script("temp", "onmessage = function(e){}")
        .unwrap();
    assert_eq!(
        s.script("temp").as_deref(),
        Some("onmessage = function(e){}")
    );
    assert!(s.remove_script("temp"));
    assert!(!s.remove_script("temp"));
    let mut rt = Runtime::new();
    s.install(&mut rt);
    assert!(rt.eval("new Worker('temp')").is_ok()); // falls back to inline source
    assert_eq!(s.specifier(s.ids()[0]).unwrap(), None);
}
