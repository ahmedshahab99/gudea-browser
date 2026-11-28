//! Module top-level `await` tests.
//!
//! Every assertion runs the real parser and module evaluator. The engine's
//! microtask queue is host-driven, so these tests drain it through
//! `eval_module_async` rather than assuming an implicit event loop.

use gudea_javascript::{
    clear_microtasks, eval_module, eval_module_async, parse_module, parse_script, ModuleNamespace,
    Value,
};

fn resolver<'a>(modules: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |spec| {
        modules
            .iter()
            .find(|(s, _)| *s == spec)
            .map(|(_, src)| (*src).to_string())
    }
}

fn number(ns: &ModuleNamespace, name: &str) -> f64 {
    match ns
        .get(name)
        .unwrap_or_else(|e| panic!("missing export {name}: {e}"))
    {
        Value::Number(n) => n,
        other => panic!(
            "expected number for {name}, got {}",
            other.to_debug_string()
        ),
    }
}

#[test]
fn module_top_level_await_parses() {
    let program = parse_module("await 1").expect("top-level await should parse in a module");
    assert_eq!(program.body.len(), 1);
}

#[test]
fn script_top_level_await_still_fails() {
    assert!(parse_script("await 1").is_err());
}

#[test]
fn nested_non_async_function_await_still_fails() {
    assert!(parse_module("function f() { await 1; }").is_err());
}

#[test]
fn eval_module_async_sets_an_awaited_export() {
    clear_microtasks();
    let ns = eval_module_async("export const x = await 42;", resolver(&[]))
        .expect("module with top-level await should complete");
    assert_eq!(number(&ns, "x"), 42.0);
}

#[test]
fn top_level_await_side_effects_run_once() {
    clear_microtasks();
    let ns = eval_module_async("export let x = 1; x = await 2;", resolver(&[]))
        .expect("module should complete");
    assert_eq!(number(&ns, "x"), 2.0);
}

#[test]
fn dependency_await_gates_the_importer() {
    clear_microtasks();
    let modules: &[(&str, &str)] = &[("dep", "await 1; export const x = 5;")];
    let ns = eval_module_async(
        "import { x } from 'dep'; export const y = x + 1;",
        resolver(modules),
    )
    .expect("dependency should settle before the importer runs");
    assert_eq!(number(&ns, "y"), 6.0);
}

#[test]
fn sync_eval_module_rejects_top_level_await() {
    clear_microtasks();
    let error = eval_module("await 1", resolver(&[]))
        .expect_err("sync evaluation must not silently complete a TLA module");
    let message = format!("{error}");
    assert!(
        message.contains("evaluate_async"),
        "error should point callers at evaluate_async, got: {message}"
    );
}

#[test]
fn rejected_top_level_await_fails_the_module() {
    clear_microtasks();
    assert!(eval_module_async("await Promise.reject('bad');", resolver(&[])).is_err());
}

#[test]
fn async_function_inside_a_module_still_works() {
    clear_microtasks();
    let ns = eval_module_async(
        "export async function f() { return await 7; }",
        resolver(&[]),
    )
    .expect("module should complete");
    let f = ns.get("f").expect("export f");
    let p = gudea_javascript::interp::call_raw(&f, Value::Undefined, vec![]).expect("call f");
    assert!(gudea_javascript::promise::is_promise(&p));
}
