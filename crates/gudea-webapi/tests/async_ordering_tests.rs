//! Engine-level ordering tests for `async`/`await` continuations versus the
//! host-pumped timer task source (c103) and for `MessagePort` FIFO /
//! close / transfer pinning (c107). These back the conformance rows in
//! `conformance/scenarios/c103-async-microtask-ordering.md` and
//! `c107-messageport-scheduling.md`: every expected value below was derived
//! by running the real engine first.
//!
//! The model under test is honest and host-driven: there is no event-loop
//! task queue. Async continuations and promise reactions run only on an
//! explicit `drain_microtasks()`; timers run only on `Runtime::pump_timers`;
//! port messages run only on `WorkerScheduler::pump_messages`.
#![forbid(unsafe_code)]

use gudea_javascript::promise::{clear_microtasks, drain_microtasks, pending_microtask_count};
use gudea_javascript::Value;
use gudea_webapi::{Runtime, WorkerScheduler};

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src)
        .unwrap_or_else(|e| panic!("eval failed for {src:?}: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn console_join(lines: &[String]) -> String {
    if lines.is_empty() {
        "-".to_string()
    } else {
        lines.join("+")
    }
}

// ---------------------------------------------------------------------------
// c103: async/await continuations are host-pumped microtasks
// ---------------------------------------------------------------------------

#[test]
fn async_sync_prefix_runs_at_call_continuation_waits_for_drain() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "async function f(){ console.log('a1'); await 1; console.log('a2'); } f(); console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "a1+sync");
    assert_eq!(drain_microtasks().unwrap(), 2);
    assert_eq!(console_join(&rt.console()), "a1+sync+a2");
    assert_eq!(pending_microtask_count(), 0);
}

#[test]
fn two_async_functions_interleave_in_fifo_order() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "async function f(n){ console.log('s'+n); await n; console.log('c'+n); } f(1); f(2); console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "s1+s2+sync");
    assert_eq!(drain_microtasks().unwrap(), 4);
    assert_eq!(console_join(&rt.console()), "s1+s2+sync+c1+c2");
}

#[test]
fn promise_reactions_run_before_await_resume_in_the_same_checkpoint() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "Promise.resolve().then(function(){ console.log('p1'); }); \
         async function f(){ await 0; console.log('a1'); } f(); \
         Promise.resolve().then(function(){ console.log('p2'); }); \
         console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "sync");
    assert_eq!(drain_microtasks().unwrap(), 4);
    assert_eq!(console_join(&rt.console()), "sync+p1+p2+a1");
}

#[test]
fn awaited_and_returned_values_flow_through_the_microtask_queue() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "async function f(){ console.log('pre'); let x = await 21; console.log('got'+x); return x*2; } \
         f().then(function(v){ console.log('ret'+v); }); console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "pre+sync");
    assert_eq!(drain_microtasks().unwrap(), 3);
    assert_eq!(console_join(&rt.console()), "pre+sync+got21+ret42");
}

#[test]
fn nested_await_chain_resumes_inner_before_outer() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "async function inner(){ console.log('in-pre'); await 1; console.log('in-post'); return 10; } \
         async function outer(){ console.log('out-pre'); let v = await inner(); console.log('out-post'+v); } \
         outer(); console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "out-pre+in-pre+sync");
    assert_eq!(drain_microtasks().unwrap(), 4);
    assert_eq!(
        console_join(&rt.console()),
        "out-pre+in-pre+sync+in-post+out-post10"
    );
}

#[test]
fn rejected_await_throws_at_the_await_point() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "async function f(){ console.log('pre'); try { await Promise.reject('bad'); } catch(e) { console.log('caught:'+e); } console.log('post'); } \
         f(); console.log('sync');",
    );
    assert_eq!(console_join(&rt.console()), "pre+sync");
    assert_eq!(drain_microtasks().unwrap(), 2);
    assert_eq!(console_join(&rt.console()), "pre+sync+caught:bad+post");
}

// ---------------------------------------------------------------------------
// c103: timers and promise jobs are pumped independently by the host
// ---------------------------------------------------------------------------

#[test]
fn drain_then_pump_runs_job_before_timer() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "console.log('sync'); Promise.resolve().then(function(){ console.log('job'); }); \
         setTimeout(function(){ console.log('timer'); }, 10);",
    );
    assert_eq!(rt.pending_timers(), 1);
    assert_eq!(pending_microtask_count(), 1);
    assert_eq!(drain_microtasks().unwrap(), 1);
    assert_eq!(console_join(&rt.console()), "sync+job");
    assert_eq!(rt.pump_timers(10.0), 1);
    assert_eq!(console_join(&rt.console()), "sync+job+timer");
    assert_eq!(rt.pending_timers(), 0);
    assert_eq!(pending_microtask_count(), 0);
}

#[test]
fn pump_before_due_fires_nothing_and_leaves_both_queued() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "console.log('sync'); Promise.resolve().then(function(){ console.log('job'); }); \
         setTimeout(function(){ console.log('timer'); }, 10);",
    );
    assert_eq!(rt.pump_timers(5.0), 0);
    assert_eq!(console_join(&rt.console()), "sync");
    assert_eq!(rt.pending_timers(), 1);
    assert_eq!(pending_microtask_count(), 1);
    assert_eq!(drain_microtasks().unwrap(), 1);
    assert_eq!(console_join(&rt.console()), "sync+job");
    assert_eq!(rt.pump_timers(10.0), 1);
    assert_eq!(console_join(&rt.console()), "sync+job+timer");
}

#[test]
fn a_timer_callback_job_does_not_run_inside_the_timer_pump() {
    clear_microtasks();
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "console.log('sync'); setTimeout(function(){ console.log('timer'); \
         Promise.resolve().then(function(){ console.log('job'); }); }, 0);",
    );
    assert_eq!(rt.pump_timers(0.0), 1);
    assert_eq!(console_join(&rt.console()), "sync+timer");
    assert_eq!(pending_microtask_count(), 1);
    assert_eq!(drain_microtasks().unwrap(), 1);
    assert_eq!(console_join(&rt.console()), "sync+timer+job");
}

// ---------------------------------------------------------------------------
// c107: MessagePort FIFO / started gating (digest is pinned in the c107 rows
// and in `probe`-style checks here for the console-observable delivery)
// ---------------------------------------------------------------------------

#[test]
fn port_fifo_delivery_is_observed_by_the_handler_after_the_pump() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ got.push(e.data); }; \
         ch.port1.postMessage('a'); ch.port1.postMessage('b'); ch.port1.postMessage('c');",
    );
    assert_eq!(s.port_pending(1), 3);
    assert!(rt.console().is_empty());
    assert_eq!(s.pump_messages(), 3);
    eval(&mut rt, "console.log(got.join(','));");
    assert_eq!(rt.console(), vec!["a,b,c"]);
    assert_eq!(s.port_pending(1), 0);
}

#[test]
fn never_started_port_keeps_its_messages_queued() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port1.postMessage('a'); ch.port1.postMessage('b');",
    );
    assert!(!s.port_started(1));
    assert_eq!(s.pump_messages(), 0);
    assert_eq!(s.port_pending(1), 2);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"\"");
}

#[test]
fn start_without_a_handler_still_queues_until_a_handler_is_set() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.start(); ch.port1.postMessage('x'); \
         console.log('after-start'); \
         ch.port2.onmessage = function(e){ got.push(e.data); };",
    );
    assert!(s.port_started(1));
    // Setting onmessage started the port, but delivery still needs the pump.
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"\"");
    assert_eq!(s.pump_messages(), 1);
    eval(&mut rt, "console.log('got:'+got.join(','));");
    assert_eq!(rt.console(), vec!["after-start", "got:x"]);
}

#[test]
fn bidirectional_delivery_is_fifo_per_port() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var g1 = [], g2 = []; \
         ch.port1.onmessage = function(e){ g1.push(e.data); }; \
         ch.port2.onmessage = function(e){ g2.push(e.data); }; \
         ch.port1.postMessage(1); ch.port2.postMessage(2); ch.port1.postMessage(3);",
    );
    assert_eq!(s.port_pending(0), 1);
    assert_eq!(s.port_pending(1), 2);
    assert_eq!(s.pump_messages(), 3);
    eval(
        &mut rt,
        "console.log('to2:'+g2.join(',')+';to1:'+g1.join(','));",
    );
    assert_eq!(rt.console(), vec!["to2:1,3;to1:2"]);
}

// ---------------------------------------------------------------------------
// c107: close and transfer semantics
// ---------------------------------------------------------------------------

#[test]
fn close_clears_the_queue_and_rejects_posts_from_both_sides() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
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
    let err = rt.eval("ch.port1.postMessage(2)").unwrap_err();
    assert!(
        err.message.contains("peer MessagePort is closed"),
        "{}",
        err.message
    );
    let err = rt.eval("ch.port2.postMessage(2)").unwrap_err();
    assert!(
        err.message.contains("MessagePort is closed"),
        "{}",
        err.message
    );
}

#[test]
fn closing_inside_the_handler_stops_later_messages_in_the_same_pump() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var ch = new MessageChannel(); var got = []; \
         ch.port2.onmessage = function(e){ got.push(e.data); if (e.data === 1) { ch.port2.close(); } }; \
         ch.port1.postMessage(1); ch.port1.postMessage(2);",
    );
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.join(',')"), "\"1\"");
    assert!(s.port_closed(1));
    assert_eq!(s.port_pending(1), 0);
}

#[test]
fn transferred_port_is_detached_on_the_sender_and_live_on_the_receiver() {
    let s = WorkerScheduler::new();
    let mut rt = Runtime::new();
    s.install(&mut rt);
    eval(
        &mut rt,
        "var a = new MessageChannel(); var b = new MessageChannel(); \
         var got = null; \
         a.port2.onmessage = function(e){ got = e; }; \
         a.port1.postMessage({ p: b.port2 }, [b.port2.name]);",
    );
    assert_eq!(s.port_count(), 4);
    assert_eq!(s.port_pending(1), 1);
    assert_eq!(s.pump_messages(), 1);
    assert_eq!(debug(&mut rt, "got.data.p === got.ports[0]"), "true");
    assert_eq!(
        debug(&mut rt, "typeof got.data.p.postMessage"),
        "\"function\""
    );
    assert_eq!(debug(&mut rt, "got.data.p.name"), "\"port:3\"");
    let err = rt.eval("b.port2.postMessage('x')").unwrap_err();
    assert!(err.message.contains("detached"), "{}", err.message);
    // The rebuilt wrapper is usable: it can post back to its peer.
    assert!(rt.eval("got.data.p.postMessage('back')").is_ok());
}
