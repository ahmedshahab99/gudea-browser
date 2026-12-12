//! Dynamic `import()` (registry-based V1) tests.
//!
//! Every assertion runs real JavaScript through the module APIs above.
//! Promise reactions are delivered only by an explicit host
//! `drain_microtasks()` — there is no implicit event loop.

use gudea_javascript::interp::call_raw;
use gudea_javascript::value::{JsObject, NativeCallback, NativeFn, ObjectKind, Property};
use gudea_javascript::{
    clear_microtasks, drain_microtasks, eval_module, eval_module_async, eval_module_with_hosts,
    ModuleGraph, ModuleNamespace, Value,
};
use std::cell::RefCell;
use std::rc::Rc;

fn resolver<'a>(modules: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |spec| {
        modules
            .iter()
            .find(|(s, _)| *s == spec)
            .map(|(_, src)| (*src).to_string())
    }
}

fn host_logger(log: Rc<RefCell<Vec<String>>>) -> Value {
    let obj = JsObject::ordinary(None);
    let callback: NativeCallback = {
        let log = log.clone();
        Rc::new(move |_this, args| {
            let message = args
                .first()
                .map(|v| v.to_js_string().unwrap_or_default())
                .unwrap_or_default();
            log.borrow_mut().push(message);
            Ok(Value::Undefined)
        })
    };
    obj.borrow_mut().props.insert(
        "record".to_string(),
        Property::Data(Value::Object(JsObject::new(
            None,
            ObjectKind::Native(Rc::new(NativeFn {
                name: "record".to_string(),
                func: callback,
            })),
        ))),
    );
    Value::Object(obj)
}

fn call(ns: &ModuleNamespace, name: &str, args: Vec<Value>) -> Value {
    let f = ns
        .get(name)
        .unwrap_or_else(|e| panic!("missing export {name}: {e}"));
    call_raw(&f, Value::Undefined, args).unwrap_or_else(|e| panic!("call {name} failed: {e}"))
}

fn num(ns: &ModuleNamespace, name: &str) -> f64 {
    match call(ns, name, vec![]) {
        Value::Number(n) => n,
        v => panic!("expected number, got {}", v.to_debug_string()),
    }
}

fn text(ns: &ModuleNamespace, name: &str) -> String {
    call(ns, name, vec![])
        .to_js_string()
        .unwrap_or_else(|e| panic!("to_js_string failed: {e}"))
}

#[test]
fn dynamic_import_resolves_namespace_properties() {
    clear_microtasks();
    let modules: &[(&str, &str)] = &[("lazy", "export const x = 40; export default 2;")];
    let ns = eval_module(
        "let ready = 0; \
         import('lazy').then(function(m) { ready = m.x + m.default; }); \
         export function read() { return ready; }",
        resolver(modules),
    )
    .unwrap();
    // The import was settled during evaluation, but the reaction runs only
    // when the host pumps the microtask queue.
    assert_eq!(num(&ns, "read"), 0.0);
    drain_microtasks().unwrap();
    assert_eq!(num(&ns, "read"), 42.0);
}

#[test]
fn dependency_of_dynamic_module_evaluates_first() {
    clear_microtasks();
    let log = Rc::new(RefCell::new(Vec::new()));
    let modules: &[(&str, &str)] = &[
        (
            "lazy",
            "import 'dep'; host.record('lazy'); export const v = 3;",
        ),
        ("dep", "host.record('dep'); export const d = 4;"),
    ];
    eval_module_with_hosts(
        "import('lazy').then(function(m) { host.record('then:' + m.v); }); \
         export const ok = 1;",
        vec![("host".to_string(), host_logger(log.clone()))],
        resolver(modules),
    )
    .unwrap();
    assert_eq!(
        *log.borrow(),
        vec!["dep".to_string(), "lazy".to_string()],
        "dependency must evaluate before the dynamically imported module"
    );
    drain_microtasks().unwrap();
    assert_eq!(
        *log.borrow(),
        vec!["dep".to_string(), "lazy".to_string(), "then:3".to_string()]
    );
}

#[test]
fn unknown_specifier_rejects_with_type_error() {
    clear_microtasks();
    let ns = eval_module(
        "let caught = ''; \
         import('missing').catch(function(e) { caught = e.name + ':' + e.message; }); \
         export function read() { return caught; }",
        resolver(&[]),
    )
    .unwrap();
    drain_microtasks().unwrap();
    let caught = text(&ns, "read");
    assert!(caught.starts_with("TypeError:"), "got: {caught}");
    assert!(caught.contains("missing"), "got: {caught}");
}

#[test]
fn non_string_specifier_rejects_with_type_error() {
    clear_microtasks();
    let ns = eval_module(
        "let caught = ''; \
         import(42).catch(function(e) { caught = e.name; }); \
         export function read() { return caught; }",
        resolver(&[]),
    )
    .unwrap();
    drain_microtasks().unwrap();
    assert_eq!(text(&ns, "read"), "TypeError");
}

#[test]
fn double_import_returns_same_namespace_and_evaluates_once() {
    clear_microtasks();
    let log = Rc::new(RefCell::new(Vec::new()));
    let modules: &[(&str, &str)] = &[("m", "host.record('m'); export const x = 7;")];
    let ns = eval_module_with_hosts(
        "let first = null; let second = null; \
         import('m').then(function(a) { first = a; }); \
         import('m').then(function(b) { second = b; }); \
         export function same() { return first === second; } \
         export function val() { return first.x; }",
        vec![("host".to_string(), host_logger(log.clone()))],
        resolver(modules),
    )
    .unwrap();
    drain_microtasks().unwrap();
    assert_eq!(call(&ns, "same", vec![]), Value::Bool(true));
    assert_eq!(num(&ns, "val"), 7.0);
    assert_eq!(
        *log.borrow(),
        vec!["m".to_string()],
        "evaluated exactly once"
    );
}

#[test]
fn computed_specifier_loads_through_the_resolver() {
    clear_microtasks();
    let modules: &[(&str, &str)] = &[("lazy", "export const x = 11;")];
    let ns = eval_module(
        "let ready = 0; const name = 'la' + 'zy'; \
         import(name).then(function(m) { ready = m.x; }); \
         export function read() { return ready; }",
        resolver(modules),
    )
    .unwrap();
    drain_microtasks().unwrap();
    assert_eq!(num(&ns, "read"), 11.0);
}

#[test]
fn dynamic_import_inside_async_function_with_async_evaluation() {
    clear_microtasks();
    let modules: &[(&str, &str)] = &[("lazy", "export const x = await 42;")];
    let ns = eval_module_async(
        "export async function load() { \
           const m = await import('lazy'); return m.x; \
         } \
         export const result = await load();",
        resolver(modules),
    )
    .expect("async evaluation should drive import() inside an async function");
    match ns.get("result").unwrap() {
        Value::Number(n) => assert_eq!(n, 42.0),
        other => panic!("expected number, got {}", other.to_debug_string()),
    }
}

#[test]
fn dynamic_import_from_exported_async_function_after_evaluation() {
    clear_microtasks();
    let log = Rc::new(RefCell::new(Vec::new()));
    let modules: &[(&str, &str)] = &[("lazy", "host.record('lazy'); export const x = 42;")];
    let resolve = resolver(modules);
    let mut graph = ModuleGraph::new_with_hosts(
        &resolve,
        vec![("host".to_string(), host_logger(log.clone()))],
    );
    graph
        .add(
            "entry",
            "export async function load() { \
               const m = await import('lazy'); host.record(m.x); \
             }",
        )
        .unwrap();
    let ns = graph.evaluate().unwrap();
    assert!(
        log.borrow().is_empty(),
        "a merely preloaded dynamic target must not evaluate during graph evaluation"
    );
    let load = ns.get("load").unwrap();
    call_raw(&load, Value::Undefined, vec![]).unwrap();
    drain_microtasks().unwrap();
    assert_eq!(*log.borrow(), vec!["lazy".to_string(), "42".to_string()]);
}

#[test]
fn static_and_dynamic_imports_share_one_module_instance() {
    clear_microtasks();
    let log = Rc::new(RefCell::new(Vec::new()));
    let modules: &[(&str, &str)] = &[
        ("shared", "host.record('shared'); export const s = 1;"),
        (
            "lazy",
            "import { s } from 'shared'; host.record('lazy'); export const x = s + 10;",
        ),
    ];
    let ns = eval_module_with_hosts(
        "import { s } from 'shared'; \
         let dyn = 0; \
         import('lazy').then(function(m) { dyn = m.x; }); \
         export function total() { return s + dyn; }",
        vec![("host".to_string(), host_logger(log.clone()))],
        resolver(modules),
    )
    .unwrap();
    drain_microtasks().unwrap();
    assert_eq!(num(&ns, "total"), 12.0);
    assert_eq!(
        *log.borrow(),
        vec!["shared".to_string(), "lazy".to_string()],
        "the statically imported module must evaluate exactly once"
    );
}

#[test]
fn top_level_await_dynamic_target_rejects_under_sync_evaluation() {
    clear_microtasks();
    let modules: &[(&str, &str)] = &[("tla", "export const x = await 1;")];
    let ns = eval_module(
        "let caught = ''; \
         import('tla').catch(function(e) { caught = e.name; }); \
         export function read() { return caught; }",
        resolver(modules),
    )
    .unwrap();
    drain_microtasks().unwrap();
    assert_eq!(text(&ns, "read"), "TypeError");
}
