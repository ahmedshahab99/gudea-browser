//! Behavior tests for Promise + the host-driven microtask queue.
//!
//! Every assertion runs real JavaScript through `eval_program` /
//! `eval_with_host` and inspects concrete values, never mocked results.

use gudea_javascript::promise::{is_promise, pending_microtask_count};
use gudea_javascript::value::{find_property_raw, JsObject, NativeFn, ObjectKind, Property};
use gudea_javascript::{
    clear_microtasks, drain_microtasks, eval_program, eval_with_host, queue_microtask, JsError,
    Span, Value,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn s(src: &str) -> String {
    eval(src).to_debug_string()
}

fn b(src: &str) -> bool {
    match eval(src) {
        Value::Bool(x) => x,
        v => panic!("expected bool, got {}", v.to_debug_string()),
    }
}

/// A host function that records each argument's debug string into a shared log.
fn recorder() -> (Rc<RefCell<Vec<String>>>, Value) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let f = Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: "record".to_string(),
            func: Rc::new(move |_, args| {
                let text = match args.first() {
                    Some(Value::String(s)) => s.to_string(),
                    Some(v) => v.to_debug_string(),
                    None => "undefined".to_string(),
                };
                sink.borrow_mut().push(text);
                Ok(Value::Undefined)
            }),
        })),
    ));
    (log, f)
}

/// Evaluate `src` with a `record(...)` host installed, returning the log
/// *before* draining (the caller decides when to drain).
fn setup(src: &str) -> Rc<RefCell<Vec<String>>> {
    clear_microtasks();
    let (log, rec) = recorder();
    eval_with_host(src, vec![("record".to_string(), rec)])
        .unwrap_or_else(|e| panic!("eval failed: {e}"));
    log
}

/// Convenience: setup, drain, return the recorded values.
fn run(src: &str) -> Vec<String> {
    let log = setup(src);
    drain_microtasks().unwrap();
    let out = log.borrow().clone();
    out
}

// ---------------------------------------------------------------------------
// Global surface + basic construction
// ---------------------------------------------------------------------------

#[test]
fn promise_global_and_methods_exist() {
    assert_eq!(
        s(
            "typeof Promise + ':' + typeof Promise.resolve + ':' + typeof Promise.reject + ':' + \
           typeof Promise.prototype.then + ':' + typeof Promise.prototype.catch + ':' + \
           typeof Promise.prototype.finally"
        ),
        "\"function:function:function:function:function:function\""
    );
}

#[test]
fn promise_resolve_creates_promise_instance() {
    assert!(b("Promise.resolve(1) instanceof Promise"));
}

#[test]
fn promise_proto_methods_are_real_callables() {
    assert!(b("typeof Promise.prototype.then === 'function'"));
    assert!(b("Promise.resolve(1).then !== undefined"));
}

#[test]
fn promise_new_fulfill_runs_handler_after_drain() {
    let log =
        setup("new Promise(function(resolve) { resolve(42); }).then(function(v) { record(v); });");
    assert!(log.borrow().is_empty(), "no implicit draining during eval");
    drain_microtasks().unwrap();
    assert_eq!(*log.borrow(), vec!["42"]);
}

#[test]
fn promise_new_reject_runs_catch_after_drain() {
    let log = setup(
        "new Promise(function(_, reject) { reject('bad'); }).catch(function(e) { record(e); });",
    );
    assert!(log.borrow().is_empty());
    drain_microtasks().unwrap();
    assert_eq!(*log.borrow(), vec!["bad"]);
}

#[test]
fn executor_not_callable_rejects_with_type_error() {
    let out = run("var p = new Promise(123); p.catch(function(e) { record(e.name); });");
    assert_eq!(out, vec!["TypeError"]);
}

#[test]
fn executor_throw_becomes_rejection() {
    let out = run("new Promise(function() { throw new Error('boom'); }).catch(function(e) { record(e.message); });");
    assert_eq!(out, vec!["boom"]);
}

// ---------------------------------------------------------------------------
// Microtask queue control
// ---------------------------------------------------------------------------

#[test]
fn queue_microtask_runs_only_on_drain() {
    clear_microtasks();
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    queue_microtask(move || {
        h.set(h.get() + 1);
        Ok(())
    });
    assert_eq!(hits.get(), 0);
    assert_eq!(drain_microtasks().unwrap(), 1);
    assert_eq!(hits.get(), 1);
}

#[test]
fn microtasks_run_in_fifo_order() {
    clear_microtasks();
    let log = Rc::new(RefCell::new(Vec::new()));
    for i in 0..3 {
        let l = log.clone();
        queue_microtask(move || {
            l.borrow_mut().push(i);
            Ok(())
        });
    }
    drain_microtasks().unwrap();
    assert_eq!(*log.borrow(), vec![0, 1, 2]);
}

#[test]
fn drain_runs_nested_jobs_in_same_call() {
    clear_microtasks();
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    queue_microtask(move || {
        h.set(h.get() + 1);
        let h2 = h.clone();
        queue_microtask(move || {
            h2.set(h2.get() + 1);
            Ok(())
        });
        Ok(())
    });
    assert_eq!(drain_microtasks().unwrap(), 2);
    assert_eq!(hits.get(), 2);
}

#[test]
fn pending_count_tracks_queue() {
    clear_microtasks();
    assert_eq!(pending_microtask_count(), 0);
    eval_program("Promise.resolve(1).then(function(v) { return v; });").unwrap();
    assert_eq!(pending_microtask_count(), 1);
    drain_microtasks().unwrap();
    assert_eq!(pending_microtask_count(), 0);
}

#[test]
fn clear_microtasks_drops_pending_jobs() {
    clear_microtasks();
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    queue_microtask(move || {
        h.set(1);
        Ok(())
    });
    clear_microtasks();
    assert_eq!(drain_microtasks().unwrap(), 0);
    assert_eq!(hits.get(), 0);
}

#[test]
fn drain_continues_after_a_failing_job() {
    clear_microtasks();
    queue_microtask(|| Err(JsError::type_error("bad job", Span::default())));
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    queue_microtask(move || {
        h.set(1);
        Ok(())
    });
    assert!(drain_microtasks().is_err());
    assert_eq!(hits.get(), 1, "later jobs still ran");
}

// ---------------------------------------------------------------------------
// Ordering + chaining
// ---------------------------------------------------------------------------

#[test]
fn chained_then_resolves_in_registration_order() {
    let out = run("new Promise(function(r) { r(1); })
           .then(function(v) { record('a' + v); return v + 1; })
           .then(function(v) { record('b' + v); return v + 1; })
           .then(function(v) { record('c' + v); });");
    assert_eq!(out, vec!["a1", "b2", "c3"]);
}

#[test]
fn two_reactions_on_same_promise_keep_order() {
    let out = run(
        "var p = Promise.resolve(5); p.then(function(v) { record('one'); }); p.then(function(v) { record('two'); });",
    );
    assert_eq!(out, vec!["one", "two"]);
}

#[test]
fn catch_is_then_with_only_rejection_handler() {
    let out = run(
        "Promise.reject('x').then(null, function(e) { record(e); }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["x", "undefined"]);
}

#[test]
fn catch_handler_return_value_fulfills_chain() {
    let out = run(
        "Promise.reject('e').catch(function(e) { return 5; }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["5"]);
}

#[test]
fn once_only_settle_first_resolve_wins() {
    let out = run(
        "new Promise(function(r, j) { r(1); r(2); j('no'); }).then(function(v) { record(v); }, function(e) { record(e); });",
    );
    assert_eq!(out, vec!["1"]);
}

#[test]
fn once_only_settle_reject_before_resolve() {
    let out =
        run("new Promise(function(r, j) { j('first'); r(2); }).catch(function(e) { record(e); });");
    assert_eq!(out, vec!["first"]);
}

// ---------------------------------------------------------------------------
// Thenables + assimilation + cycles
// ---------------------------------------------------------------------------

#[test]
fn thenable_fulfillment_is_assimilated() {
    let out = run(
        "var t = { then: function(res) { res(7); } }; Promise.resolve(t).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["7"]);
}

#[test]
fn thenable_rejection_is_assimilated() {
    let out = run(
        "var t = { then: function(_, rej) { rej('nope'); } }; Promise.resolve(t).catch(function(e) { record(e); });",
    );
    assert_eq!(out, vec!["nope"]);
}

#[test]
fn throwing_thenable_rejects_promise() {
    let out = run(
        "var t = { then: function() { throw new Error('bad then'); } }; Promise.resolve(t).catch(function(e) { record(e.message); });",
    );
    assert_eq!(out, vec!["bad then"]);
}

#[test]
fn thenable_first_callback_wins() {
    let out = run(
        "var t = { then: function(res, rej) { rej('bad'); res('ok'); } }; Promise.resolve(t).catch(function(e) { record(e); });",
    );
    assert_eq!(out, vec!["bad"]);
}

#[test]
fn thenable_passed_to_executor_resolve() {
    let out = run(
        "new Promise(function(r) { r({ then: function(res) { res('t'); } }); }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["t"]);
}

#[test]
fn self_resolution_rejects_with_type_error() {
    let out = run(
        "var p = Promise.resolve({ then: function(res) { res(p); } }); p.catch(function(e) { record(e.name); });",
    );
    assert_eq!(out, vec!["TypeError"]);
}

#[test]
fn resolve_with_same_promise_via_saved_resolver_rejects() {
    let out = run(
        "var later; var p = new Promise(function(r) { later = r; }); p.catch(function(e) { record(e.name); }); later(p);",
    );
    assert_eq!(out, vec!["TypeError"]);
}

#[test]
fn promise_resolve_returns_same_promise() {
    assert!(b("var p = Promise.resolve(1); Promise.resolve(p) === p"));
}

#[test]
fn promise_reject_does_not_assimilate_thenable() {
    let out = run(
        "var t = { then: function(r) { r('x'); } }; Promise.reject(t).catch(function(e) { record(e === t); });",
    );
    assert_eq!(out, vec!["true"]);
}

// ---------------------------------------------------------------------------
// Nested resolution + error propagation
// ---------------------------------------------------------------------------

#[test]
fn returning_a_promise_adopts_its_value() {
    let out = run(
        "var inner = Promise.resolve(2); new Promise(function(r) { r(inner); }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["2"]);
}

#[test]
fn then_returning_promise_chains_correctly() {
    let out = run(
        "Promise.resolve(1).then(function(v) { return Promise.resolve(v + 10); }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["11"]);
}

#[test]
fn thrown_error_in_then_is_catchable_by_chain() {
    let out = run(
        "Promise.resolve(1).then(function() { throw new Error('boom'); }).catch(function(e) { record(e.message); });",
    );
    assert_eq!(out, vec!["boom"]);
}

#[test]
fn engine_type_error_in_then_is_catchable() {
    let out = run("Promise.resolve(1).then(function(v) { return v(); }).catch(function(e) { record(e.name); });");
    assert_eq!(out, vec!["TypeError"]);
}

// ---------------------------------------------------------------------------
// Combinators
// ---------------------------------------------------------------------------

#[test]
fn all_resolves_in_input_order() {
    let out = run("Promise.all([1, 2, 3]).then(function(v) { record(v.join(',')); });");
    assert_eq!(out, vec!["1,2,3"]);
}

#[test]
fn all_empty_resolves_to_empty_array() {
    let out = run("Promise.all([]).then(function(v) { record(v.length); });");
    assert_eq!(out, vec!["0"]);
}

#[test]
fn all_rejects_on_first_rejection() {
    let out = run(
        "Promise.all([Promise.resolve(1), Promise.reject('no'), Promise.resolve(3)]).catch(function(e) { record(e); });",
    );
    assert_eq!(out, vec!["no"]);
}

#[test]
fn race_uses_first_settled_fulfillment() {
    let out = run(
        "Promise.race([Promise.resolve(1), Promise.reject('x')]).then(function(v) { record('v' + v); }, function(e) { record('e' + e); });",
    );
    assert_eq!(out, vec!["v1"]);
}

#[test]
fn race_uses_first_settled_rejection() {
    let out = run(
        "Promise.race([Promise.reject('x'), Promise.resolve(1)]).then(function(v) { record('v' + v); }, function(e) { record('e' + e); });",
    );
    assert_eq!(out, vec!["ex"]);
}

#[test]
fn race_empty_rejects_with_type_error() {
    let out = run("Promise.race([]).catch(function(e) { record(e.name); });");
    assert_eq!(out, vec!["TypeError"]);
}

#[test]
fn all_settled_reports_both_outcomes() {
    let out = run(
        "Promise.allSettled([Promise.resolve(1), Promise.reject('x')]).then(function(a) { \
           record(a[0].status + ':' + a[0].value + '|' + a[1].status + ':' + a[1].reason); });",
    );
    assert_eq!(out, vec!["fulfilled:1|rejected:x"]);
}

#[test]
fn all_settled_empty() {
    let out = run("Promise.allSettled([]).then(function(v) { record(v.length); });");
    assert_eq!(out, vec!["0"]);
}

#[test]
fn any_resolves_with_first_fulfillment() {
    let out = run(
        "Promise.any([Promise.reject('a'), Promise.resolve(7), Promise.reject('b')]).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["7"]);
}

#[test]
fn any_all_rejected_reports_aggregate_error() {
    let out = run(
        "Promise.any([Promise.reject('a'), Promise.reject('b')]).catch(function(e) { record(e.name + ':' + e.errors.length); });",
    );
    assert_eq!(out, vec!["AggregateError:2"]);
}

#[test]
fn any_empty_rejects_with_aggregate_error() {
    let out = run("Promise.any([]).catch(function(e) { record(e.name); });");
    assert_eq!(out, vec!["AggregateError"]);
}

// ---------------------------------------------------------------------------
// finally
// ---------------------------------------------------------------------------

#[test]
fn finally_runs_side_effect_on_fulfillment() {
    let out = run("Promise.resolve(1).finally(function() { record('fin'); }).then(function(v) { record(v); });");
    assert_eq!(out, vec!["fin", "1"]);
}

#[test]
fn finally_runs_side_effect_on_rejection() {
    let out = run("Promise.reject('r').finally(function() { record('f'); }).catch(function(e) { record(e); });");
    assert_eq!(out, vec!["f", "r"]);
}

#[test]
fn finally_preserves_fulfilled_value() {
    let out = run("Promise.resolve('v').finally(function() { return 999; }).then(function(x) { record(x); });");
    assert_eq!(out, vec!["v"]);
}

#[test]
fn finally_throwing_callback_rejects_chain() {
    let out = run("Promise.resolve(1).finally(function() { throw new Error('f'); }).catch(function(e) { record(e.message); });");
    assert_eq!(out, vec!["f"]);
}

#[test]
fn finally_waits_for_returned_thenable() {
    let out = run(
        "Promise.resolve(1).finally(function() { return Promise.resolve(9); }).then(function(v) { record(v); });",
    );
    assert_eq!(out, vec!["1"]);
}

// ---------------------------------------------------------------------------
// JSON.stringify + structured-clone host-object representation
// ---------------------------------------------------------------------------

#[test]
fn json_stringify_promise_is_empty_object() {
    assert_eq!(s("JSON.stringify(Promise.resolve(1))"), "\"{}\"");
}

#[test]
fn json_stringify_nested_promise_is_empty_object() {
    assert_eq!(
        s("JSON.stringify({ p: Promise.resolve(1) })"),
        "\"{\\\"p\\\":{}}\""
    );
}

#[test]
fn promise_is_identified_as_host_object_by_marker() {
    let v = eval("Promise.resolve(1)");
    assert!(is_promise(&v));
    // The marker is an own accessor: invisible to JSON.stringify but rejected
    // by structuredClone (accessor properties cannot be cloned).
    assert!(matches!(
        find_property_raw(&v, "__gudeaPromiseState"),
        Some(Property::Accessor { .. })
    ));
}

#[test]
fn ordinary_object_is_not_a_promise() {
    assert!(!is_promise(&eval("({ a: 1 })")));
}
