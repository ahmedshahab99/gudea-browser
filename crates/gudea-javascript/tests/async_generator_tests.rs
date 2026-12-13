//! Behavior tests for `async`/`await` and generators.
//!
//! All assertions run real JavaScript through `eval_program` /
//! `eval_with_host` and inspect concrete values or host-recorded side effects.
//! Coroutine resumption is always driven by an explicit `drain_microtasks()`.

use gudea_javascript::promise::{is_promise, pending_microtask_count};
use gudea_javascript::value::{JsObject, NativeFn, ObjectKind};
use gudea_javascript::{
    clear_microtasks, drain_microtasks, eval_program, eval_with_host, parse_script, JsErrorKind,
    Value,
};
use std::cell::RefCell;
use std::rc::Rc;

fn recorder() -> (Rc<RefCell<Vec<String>>>, Value) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let f = Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: "record".to_string(),
            func: Rc::new(move |_, args| {
                let text = match args.first() {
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

/// Evaluate and drain; returns everything the host `record()` saw.
fn run(src: &str) -> Vec<String> {
    clear_microtasks();
    let (log, rec) = recorder();
    eval_with_host(src, vec![("record".to_string(), rec)])
        .unwrap_or_else(|e| panic!("eval failed: {e}"));
    drain_microtasks().unwrap();
    let out = log.borrow().clone();
    out
}

/// Evaluate without draining (for ordering checks).
fn setup(src: &str) -> Rc<RefCell<Vec<String>>> {
    clear_microtasks();
    let (log, rec) = recorder();
    eval_with_host(src, vec![("record".to_string(), rec)])
        .unwrap_or_else(|e| panic!("eval failed: {e}"));
    log
}

fn eval_ok(src: &str) -> Value {
    clear_microtasks();
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn s(src: &str) -> String {
    eval_ok(src).to_debug_string()
}

// ---------------------------------------------------------------------------
// async functions and the returned Promise
// ---------------------------------------------------------------------------

#[test]
fn async_function_returns_a_promise_immediately() {
    let v = eval_ok("async function f(){ return 1; } f()");
    assert!(is_promise(&v));
    assert!(matches!(v, Value::Object(_)));
}

#[test]
fn async_function_value_is_delivered_to_then() {
    assert_eq!(
        run("async function f(){ return 42; } f().then(v => record(v));"),
        vec!["42"]
    );
}

#[test]
fn async_expression_form() {
    assert_eq!(
        run("var f = async function(){ return 7; }; f().then(v=>record(v));"),
        vec!["7"]
    );
}

#[test]
fn async_arrow_single_param() {
    assert_eq!(
        run("var f = async x => x + 1; f(4).then(v=>record(v));"),
        vec!["5"]
    );
}

#[test]
fn async_arrow_parenthesized_params() {
    assert_eq!(
        run("var f = async (x, y) => x * y; f(3, 4).then(v=>record(v));"),
        vec!["12"]
    );
}

#[test]
fn async_arrow_block_body() {
    assert_eq!(
        run("var f = async x => { let y = await x; return y + 1; }; f(9).then(v=>record(v));"),
        vec!["10"]
    );
}

#[test]
fn async_object_method() {
    assert_eq!(
        run("var o = { async m(){ return 'm'; } }; o.m().then(v=>record(v));"),
        vec!["\"m\""]
    );
}

#[test]
fn async_class_method() {
    assert_eq!(
        run("class C { async m(){ return 8; } } new C().m().then(v=>record(v));"),
        vec!["8"]
    );
}

#[test]
fn async_method_this_is_preserved() {
    assert_eq!(
        run("var o = { n: 5, async m(){ return this.n; } }; o.m().then(v=>record(v));"),
        vec!["5"]
    );
}

#[test]
fn async_without_await_still_resolves_asynchronously() {
    let log = setup("async function f(){ return 'sync'; } f().then(v=>record(v));");
    assert!(log.borrow().is_empty());
    drain_microtasks().unwrap();
    assert_eq!(log.borrow().clone(), vec!["\"sync\""]);
}

#[test]
fn host_must_call_drain_explicitly() {
    let log = setup("async function f(){ await 1; return 2; } f().then(v=>record(v));");
    assert!(log.borrow().is_empty());
    assert!(pending_microtask_count() > 0);
    drain_microtasks().unwrap();
    assert_eq!(log.borrow().clone(), vec!["2"]);
}

// ---------------------------------------------------------------------------
// await
// ---------------------------------------------------------------------------

#[test]
fn await_non_promise() {
    assert_eq!(
        run("async function f(){ return await 11; } f().then(v=>record(v));"),
        vec!["11"]
    );
}

#[test]
fn sequential_awaits_of_non_promises() {
    assert_eq!(
        run("async function f(){ let a = await 1; let b = await 2; let c = await 3; return a+b+c; } f().then(v=>record(v));"),
        vec!["6"]
    );
}

#[test]
fn await_promise_resolve() {
    assert_eq!(
        run("async function f(){ let x = await Promise.resolve(21); return x * 2; } f().then(v=>record(v));"),
        vec!["42"]
    );
}

#[test]
fn await_promise_constructor() {
    assert_eq!(
        run("async function f(){ let x = await new Promise(r => r(33)); return x; } f().then(v=>record(v));"),
        vec!["33"]
    );
}

#[test]
fn await_rejection_propagates_to_catch() {
    assert_eq!(
        run("async function f(){ await Promise.reject('bad'); return 'never'; } f().catch(e=>record(e));"),
        vec!["\"bad\""]
    );
}

#[test]
fn thrown_error_in_async_rejects_the_promise() {
    assert_eq!(
        run("async function f(){ throw ' boom'; } f().catch(e=>record(e));"),
        vec!["\" boom\""]
    );
}

#[test]
fn try_catch_inside_async_catches_awaited_rejection() {
    assert_eq!(
        run("async function f(){ try { await Promise.reject('x'); } catch(e) { return 'caught:'+e; } return 'no'; } f().then(v=>record(v));"),
        vec!["\"caught:x\""]
    );
}

#[test]
fn awaited_rejection_reason_can_be_an_error_object() {
    assert_eq!(
        run("async function f(){ await Promise.reject(new TypeError('oops')); } f().catch(e=>record(e.name+':'+e.message));"),
        vec!["\"TypeError:oops\""]
    );
}

#[test]
fn await_thenable_object() {
    assert_eq!(
        run("async function f(){ let x = await { then(r){ r(77); } }; return x; } f().then(v=>record(v));"),
        vec!["77"]
    );
}

#[test]
fn await_in_binary_expression() {
    assert_eq!(
        run("async function f(){ return 1 + await 2; } f().then(v=>record(v));"),
        vec!["3"]
    );
}

#[test]
fn await_in_call_argument() {
    assert_eq!(
        run("async function f(){ record(await 5); return 'done'; } f().then(v=>record(v));"),
        vec!["5", "\"done\""]
    );
}

#[test]
fn await_in_array_literal() {
    assert_eq!(
        run("async function f(){ let a = [await 1, await 2]; return a[0]+a[1]; } f().then(v=>record(v));"),
        vec!["3"]
    );
}

#[test]
fn await_in_loop() {
    assert_eq!(
        run("async function f(){ let sum = 0; for (let i=0;i<3;i++){ sum += await i; } return sum; } f().then(v=>record(v));"),
        vec!["3"]
    );
}

/// The loop counter is mutated *and read* on both sides of an `await`, twice:
/// replay must restore iteration `i`'s environment instead of re-deriving `i`
/// from the `let` initializer (which is skipped by the trace).
#[test]
fn await_in_loop_with_mutated_counter() {
    assert_eq!(
        run("async function f(){ let s=''; for (let i=0;i<3;i++){ i = i + 1; s += await i; s += '-' + i; } return s; } f().then(v=>record(v));"),
        vec!["\"1-13-3\""]
    );
}

#[test]
fn async_returned_promise_is_assimilated() {
    assert_eq!(
        run("async function f(){ return Promise.resolve(99); } f().then(v=>record(v));"),
        vec!["99"]
    );
}

#[test]
fn nested_async_functions() {
    assert_eq!(
        run("async function inner(){ return 2; } async function outer(){ let a = await inner(); let b = await inner(); return a+b; } outer().then(v=>record(v));"),
        vec!["4"]
    );
}

#[test]
fn deep_await_chain() {
    assert_eq!(
        run("async function a(){ return await 1; } async function b(){ return (await a()) + 1; } async function c(){ return (await b()) + 1; } c().then(v=>record(v));"),
        vec!["3"]
    );
}

#[test]
fn multiple_concurrent_async_calls() {
    assert_eq!(
        run("async function f(x){ return await x; } f(1).then(v=>record('a'+v)); f(2).then(v=>record('b'+v));"),
        vec!["\"a1\"", "\"b2\""]
    );
}

#[test]
fn microtask_ordering_between_promise_then_and_await() {
    assert_eq!(
        run("Promise.resolve().then(()=>record('p1')); async function f(){ await 0; record('a1'); } f(); Promise.resolve().then(()=>record('p2'));"),
        vec!["\"p1\"", "\"p2\"", "\"a1\""]
    );
}

#[test]
fn awaits_resume_in_fifo_order() {
    assert_eq!(
        run("async function f(n){ await n; record(n); } f(1); f(2); f(3);"),
        vec!["1", "2", "3"]
    );
}

// ---------------------------------------------------------------------------
// Generators
// ---------------------------------------------------------------------------

#[test]
fn generator_call_returns_iterator_object() {
    assert_eq!(
        s("function* g(){ yield 1; } var it = g(); typeof it.next + ':' + typeof it.return + ':' + typeof it.throw"),
        "\"function:function:function\""
    );
}

#[test]
fn generator_multiple_yields() {
    assert_eq!(
        run("function* g(){ yield 1; yield 2; yield 3; } var it=g(); record(it.next().value); record(it.next().value); record(it.next().value);"),
        vec!["1", "2", "3"]
    );
}

#[test]
fn generator_completion_value_from_return() {
    assert_eq!(
        run("function* g(){ yield 1; return 3; } var it=g(); it.next(); var r=it.next(); record(r.value+':'+r.done);"),
        vec!["\"3:true\""]
    );
}

#[test]
fn generator_done_after_completion() {
    assert_eq!(
        run("function* g(){ yield 1; } var it=g(); it.next(); var r=it.next(); record(r.done); var r2=it.next(); record(r2.done);"),
        vec!["true", "true"]
    );
}

#[test]
fn generator_without_yield_completes_immediately() {
    assert_eq!(
        run("function* g(){ return 5; } var r=g().next(); record(r.value+':'+r.done);"),
        vec!["\"5:true\""]
    );
}

#[test]
fn generator_receives_next_argument() {
    assert_eq!(
        run("function* g(){ var x = yield 1; yield x + 10; } var it=g(); it.next(); var r=it.next(5); record(r.value);"),
        vec!["15"]
    );
}

#[test]
fn generator_return_method() {
    assert_eq!(
        run("function* g(){ yield 1; yield 2; } var it=g(); it.next(); var r=it.return('bye'); record(r.value+':'+r.done); var r2=it.next(); record(r2.done);"),
        vec!["\"bye:true\"", "true"]
    );
}

#[test]
fn generator_throw_method_is_catchable_inside_generator() {
    assert_eq!(
        run("function* g(){ try { yield 1; } catch(e) { yield 'caught:'+e; } } var it=g(); it.next(); var r=it.throw('x'); record(r.value);"),
        vec!["\"caught:x\""]
    );
}

#[test]
fn generator_with_loop() {
    assert_eq!(
        run("function* g(){ for (let i=0;i<3;i++){ yield i; } } var it=g(); record(it.next().value); record(it.next().value); record(it.next().value); record(it.next().done);"),
        vec!["0", "1", "2", "true"]
    );
}

/// The `for` update calls back into JS, so its side effect is observable: it
/// must run exactly once per iteration — never again on replay (the memoized
/// update step is skipped) and never skipped.
#[test]
fn generator_with_side_effecting_loop_update() {
    assert_eq!(
        run("var log = ''; function bump(i){ log += 'b' + i; return i + 1; } function* g(){ for (let i = 0; i < 3; i = bump(i)) { yield i; } } var it = g(); record(it.next().value); record(it.next().value); record(it.next().value); record(log);"),
        vec!["0", "1", "2", "\"b0b1\""]
    );
}

#[test]
fn for_of_over_generator() {
    assert_eq!(
        run("function* g(){ yield 10; yield 20; yield 30; } for (const x of g()) { record(x); }"),
        vec!["10", "20", "30"]
    );
}

#[test]
fn destructuring_for_of_over_generator() {
    assert_eq!(
        run("function* g(){ yield [1,2]; } for (const [a,b] of g()) { record(a+b); }"),
        vec!["3"]
    );
}

#[test]
fn generator_closure_state() {
    assert_eq!(
        run("function make(n){ return function*(){ while(n>0){ yield n--; } }; } var it=make(2)(); record(it.next().value); record(it.next().value);"),
        vec!["2", "1"]
    );
}

/// Values sent into a generator inside a loop, with a per-iteration `let` that
/// is read after the suspension: the suspended iteration's block scope must be
/// restored, not left in its temporal dead zone.
#[test]
fn generator_sent_values_and_body_scope_across_loop_iterations() {
    assert_eq!(
        run("function* g(){ let acc = 0; for (let i = 0; i < 3; i++){ let weight = i + 1; acc += (yield i) * weight; record('w' + weight); } return acc; } var it = g(); record(it.next().value); record(it.next(10).value); record(it.next(20).value); var r = it.next(30); record(r.value + ':' + r.done);"),
        vec![
            "0",
            "\"w1\"",
            "1",
            "\"w2\"",
            "2",
            "\"w3\"",
            "\"140:true\""
        ]
    );
}

#[test]
fn generator_expression() {
    assert_eq!(
        run("var g = function*(){ yield 'e'; }; record(g().next().value);"),
        vec!["\"e\""]
    );
}

#[test]
fn generator_object_method() {
    assert_eq!(
        run("var o = { *gen(){ yield 'o'; } }; record(o.gen().next().value);"),
        vec!["\"o\""]
    );
}

#[test]
fn generator_class_method() {
    assert_eq!(
        run("class C { *gen(){ yield 'c'; } } record(new C().gen().next().value);"),
        vec!["\"c\""]
    );
}

#[test]
fn yield_star_array() {
    assert_eq!(
        run("function* g(){ yield* [1,2,3]; } var it=g(); record(it.next().value); record(it.next().value); record(it.next().value); record(it.next().done);"),
        vec!["1", "2", "3", "true"]
    );
}

#[test]
fn yield_star_string() {
    assert_eq!(
        run("function* g(){ yield* 'ab'; } var it=g(); record(it.next().value); record(it.next().value); record(it.next().done);"),
        vec!["\"a\"", "\"b\"", "true"]
    );
}

#[test]
fn yield_star_generator() {
    assert_eq!(
        run("function* inner(){ yield 1; yield 2; } function* outer(){ yield* inner(); yield 3; } var it=outer(); record(it.next().value); record(it.next().value); record(it.next().value); record(it.next().done);"),
        vec!["1", "2", "3", "true"]
    );
}

#[test]
fn yield_star_returns_delegated_value() {
    assert_eq!(
        run("function* inner(){ yield 1; return 9; } function* outer(){ var r = yield* inner(); return r; } var it=outer(); it.next(); var r=it.next(); record(r.value+':'+r.done);"),
        vec!["\"9:true\""]
    );
}

#[test]
fn yield_star_forwards_sent_value() {
    assert_eq!(
        run("function* inner(){ var x = yield 1; yield x; } function* outer(){ yield* inner(); } var it=outer(); it.next(); var r=it.next(42); record(r.value);"),
        vec!["42"]
    );
}

// ---------------------------------------------------------------------------
// Syntax / non-goals
// ---------------------------------------------------------------------------

#[test]
fn await_outside_async_is_a_syntax_error() {
    assert!(parse_script("var x = await 1;").is_err());
    assert!(parse_script("function f(){ return await 1; }").is_err());
}

#[test]
fn top_level_await_is_a_syntax_error() {
    assert!(parse_script("await Promise.resolve(1);").is_err());
}

#[test]
fn for_await_outside_async_is_a_syntax_error() {
    assert!(parse_script("for await (const x of [1]) { }").is_err());
}

#[test]
fn for_await_runtime_is_an_honest_engine_error() {
    let e = eval_program("async function f(){ for await (const x of [1]) {} } f();").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::Internal),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn async_generator_functions_are_an_honest_engine_error() {
    let e = eval_program("async function* g(){ yield 1; } g();").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::Internal),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn syntax_error_kind_for_await_outside_async() {
    let e = parse_script("let x = await 1;").unwrap_err();
    assert!(!e.message.is_empty());
}
