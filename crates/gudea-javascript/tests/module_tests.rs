//! Real linking/evaluation tests for the ES module runtime.
//!
//! Every assertion runs the actual [`eval_module`] / [`ModuleGraph`] APIs on
//! real source strings; results come only from actual `cargo test` runs.

use gudea_javascript::interp::call_raw;
use gudea_javascript::value::{JsObject, NativeFn, ObjectKind, Property};
use gudea_javascript::{
    eval_module, eval_module_with_hosts, eval_modules, eval_program, JsErrorKind, ModuleGraph,
    ModuleNamespace, Value,
};
use std::cell::RefCell;
use std::rc::Rc;

type Modules<'a> = &'a [(&'a str, &'a str)];

fn resolver(modules: Modules<'_>) -> impl Fn(&str) -> Option<String> + '_ {
    move |spec| {
        modules
            .iter()
            .find(|(s, _)| *s == spec)
            .map(|(_, src)| (*src).to_string())
    }
}

fn eval(root: &str, modules: Modules<'_>) -> ModuleNamespace {
    eval_module(root, resolver(modules)).unwrap_or_else(|e| panic!("module eval failed: {e}"))
}

fn call(ns: &ModuleNamespace, name: &str, args: Vec<Value>) -> Value {
    let f = ns
        .get(name)
        .unwrap_or_else(|e| panic!("missing export {name}: {e}"));
    call_raw(&f, Value::Undefined, args).unwrap_or_else(|e| panic!("call {name} failed: {e}"))
}

fn num(ns: &ModuleNamespace, name: &str, args: Vec<Value>) -> f64 {
    match call(ns, name, args) {
        Value::Number(n) => n,
        v => panic!("expected number, got {}", v.to_debug_string()),
    }
}

fn text(ns: &ModuleNamespace, name: &str, args: Vec<Value>) -> String {
    call(ns, name, args)
        .to_js_string()
        .unwrap_or_else(|e| panic!("to_js_string failed: {e}"))
}

fn value(ns: &ModuleNamespace, name: &str) -> Value {
    ns.get(name).unwrap_or_else(|e| panic!("get {name}: {e}"))
}

// ---------------------------------------------------------------------------
// Import / export forms
// ---------------------------------------------------------------------------

#[test]
fn named_import_and_export() {
    let ns = eval(
        "import { x } from 'm'; export function read() { return x; }",
        &[("m", "export const x = 42;")],
    );
    assert_eq!(num(&ns, "read", vec![]), 42.0);
    assert!(ns.get("x").is_err()); // not re-exported
}

#[test]
fn named_import_alias() {
    let ns = eval(
        "import { x as y } from 'm'; export function read() { return y; }",
        &[("m", "export const x = 7;")],
    );
    assert_eq!(num(&ns, "read", vec![]), 7.0);
}

#[test]
fn default_import_from_expression() {
    let ns = eval(
        "import d from 'm'; export function read() { return d; }",
        &[("m", "export default 1 + 2;")],
    );
    assert_eq!(num(&ns, "read", vec![]), 3.0);
}

#[test]
fn default_import_named_function_and_local_binding() {
    let ns = eval(
        "import f from 'm'; export function read() { return f(); }",
        &[(
            "m",
            "export default function answer() { return 40 + 2; } \
             export function local() { return answer(); }",
        )],
    );
    assert_eq!(num(&ns, "read", vec![]), 42.0);
}

#[test]
fn default_import_anonymous_class() {
    let ns = eval(
        "import C from 'm'; export function read() { return new C().v(); }",
        &[("m", "export default class { v() { return 9; } }")],
    );
    assert_eq!(num(&ns, "read", vec![]), 9.0);
}

#[test]
fn namespace_import_reads_exports() {
    let ns = eval(
        "import * as all from 'm'; \
         export function a() { return all.a; } \
         export function b() { return all.b; }",
        &[("m", "export const a = 1; export let b = 2;")],
    );
    assert_eq!(num(&ns, "a", vec![]), 1.0);
    assert_eq!(num(&ns, "b", vec![]), 2.0);
}

#[test]
fn namespace_import_is_an_object_with_string_tag_free_keys() {
    let ns = eval(
        "import * as all from 'm'; \
         export function kind() { return typeof all; } \
         export function keys() { return Object.keys(all).join(','); }",
        &[("m", "export const a = 1; export const b = 2;")],
    );
    assert_eq!(text(&ns, "kind", vec![]), "object");
    assert_eq!(text(&ns, "keys", vec![]), "a,b");
}

#[test]
fn import_default_and_named_together() {
    let ns = eval(
        "import one, { two } from 'm'; export function sum() { return one + two; }",
        &[("m", "export default 1; export const two = 2;")],
    );
    assert_eq!(num(&ns, "sum", vec![]), 3.0);
}

#[test]
fn import_default_and_namespace_together() {
    let ns = eval(
        "import one, * as all from 'm'; export function sum() { return one + all.two; }",
        &[("m", "export default 1; export const two = 2;")],
    );
    assert_eq!(num(&ns, "sum", vec![]), 3.0);
}

#[test]
fn export_named_declaration_forms() {
    let ns = eval(
        "import * as m from 'm'; \
         export function sum() { return m.a + m.b + m.c + m.f() + new m.C().v(); }",
        &[(
            "m",
            "export let a = 1; export const b = 2; export var c = 3; \
             export function f() { return 4; } \
             export class C { v() { return 5; } }",
        )],
    );
    assert_eq!(num(&ns, "sum", vec![]), 15.0);
}

#[test]
fn export_destructuring_declaration() {
    let ns = eval(
        "import { a, c } from 'm'; export function sum() { return a + c; }",
        &[("m", "export const { a, b: c } = { a: 1, b: 2 };")],
    );
    assert_eq!(num(&ns, "sum", vec![]), 3.0);
}

#[test]
fn export_alias_of_local_binding() {
    let ns = eval(
        "import { seven } from 'm'; export function read() { return seven; }",
        &[("m", "let x = 7; export { x as seven };")],
    );
    assert_eq!(num(&ns, "read", vec![]), 7.0);
}

#[test]
fn export_alias_as_default() {
    let ns = eval(
        "import d from 'm'; export function read() { return d; }",
        &[("m", "let x = 8; export { x as default };")],
    );
    assert_eq!(num(&ns, "read", vec![]), 8.0);
}

#[test]
fn default_export_expression_from_import() {
    let ns = eval(
        "import d from 'mid'; export function read() { return d; }",
        &[
            ("m", "export const x = 3;"),
            ("mid", "import { x } from 'm'; export default x + 1;"),
        ],
    );
    assert_eq!(num(&ns, "read", vec![]), 4.0);
}

// ---------------------------------------------------------------------------
// Live bindings
// ---------------------------------------------------------------------------

#[test]
fn named_import_is_live() {
    let ns = eval(
        "import { x, set } from 'm'; \
         export { x }; \
         export function read() { return x; } \
         export function write(v) { set(v); }",
        &[("m", "export let x = 1; export function set(v) { x = v; }")],
    );
    assert_eq!(num(&ns, "read", vec![]), 1.0);
    assert_eq!(num(&ns, "write", vec![Value::Number(5.0)]), 5.0);
    assert_eq!(num(&ns, "read", vec![]), 5.0);
    assert_eq!(value(&ns, "x"), Value::Number(5.0));
}

#[test]
fn namespace_import_is_live() {
    let ns = eval(
        "import * as all from 'm'; \
         export function read() { return all.x; } \
         export function write(v) { all.set(v); }",
        &[("m", "export let x = 2; export function set(v) { x = v; }")],
    );
    assert_eq!(num(&ns, "read", vec![]), 2.0);
    call(&ns, "write", vec![Value::Number(11.0)]);
    assert_eq!(num(&ns, "read", vec![]), 11.0);
}

#[test]
fn default_expression_export_is_a_snapshot() {
    let ns = eval(
        "import d, { set } from 'm'; \
         export function read() { return d; } \
         export function bump(v) { set(v); }",
        &[(
            "m",
            "let x = 1; export default x; export function set(v) { x = v; }",
        )],
    );
    assert_eq!(num(&ns, "read", vec![]), 1.0);
    call(&ns, "bump", vec![Value::Number(9.0)]);
    assert_eq!(num(&ns, "read", vec![]), 1.0); // not live, by design
}

#[test]
fn reexported_binding_is_live() {
    let ns = eval(
        "import { x, set } from 'mid'; \
         export { x }; \
         export function read() { return x; } \
         export function write(v) { set(v); }",
        &[
            ("m", "export let x = 1; export function set(v) { x = v; }"),
            ("mid", "export { x, set } from 'm';"),
        ],
    );
    assert_eq!(num(&ns, "read", vec![]), 1.0);
    call(&ns, "write", vec![Value::Number(6.0)]);
    assert_eq!(num(&ns, "read", vec![]), 6.0);
    assert_eq!(value(&ns, "x"), Value::Number(6.0));
}

#[test]
fn reexport_alias_forwards_live_value() {
    let ns = eval(
        "import { y, set } from 'mid'; \
         export function read() { return y; } \
         export function write(v) { set(v); }",
        &[
            ("m", "export let x = 3; export function set(v) { x = v; }"),
            ("mid", "export { x as y, set } from 'm';"),
        ],
    );
    call(&ns, "write", vec![Value::Number(4.0)]);
    assert_eq!(num(&ns, "read", vec![]), 4.0);
}

#[test]
fn reexport_star_forwards_live_bindings() {
    let ns = eval(
        "import { x, set } from 'mid'; \
         export function read() { return x; } \
         export function write(v) { set(v); }",
        &[
            ("m", "export let x = 10; export function set(v) { x = v; }"),
            ("mid", "export * from 'm';"),
        ],
    );
    call(&ns, "write", vec![Value::Number(12.0)]);
    assert_eq!(num(&ns, "read", vec![]), 12.0);
}

#[test]
fn reexport_star_excludes_default() {
    let ns = eval(
        "import * as all from 'mid'; \
         export function keys() { return Object.keys(all).join(','); } \
         export function hasDefault() { return 'default' in all; }",
        &[
            ("m", "export default 1; export const a = 2;"),
            ("mid", "export * from 'm';"),
        ],
    );
    assert_eq!(text(&ns, "keys", vec![]), "a");
    assert!(!matches!(
        call(&ns, "hasDefault", vec![]),
        Value::Bool(true)
    ));
}

#[test]
fn reexport_star_as_namespace() {
    let ns = eval(
        "import { everything } from 'mid'; export function read() { return everything.a; }",
        &[
            ("m", "export const a = 17;"),
            ("mid", "export * as everything from 'm';"),
        ],
    );
    assert_eq!(num(&ns, "read", vec![]), 17.0);
}

#[test]
fn reexport_chain_of_three_modules() {
    let ns = eval(
        "import { x } from 'c'; export function read() { return x; }",
        &[
            ("a", "export const x = 99;"),
            ("b", "export { x } from 'a';"),
            ("c", "export { x } from 'b';"),
        ],
    );
    assert_eq!(num(&ns, "read", vec![]), 99.0);
}

#[test]
fn star_reexport_chain_converges() {
    let ns = eval(
        "import { x } from 'c'; export function read() { return x; }",
        &[
            ("a", "export const x = 21;"),
            ("b", "export * from 'a';"),
            ("c", "export * from 'b';"),
        ],
    );
    assert_eq!(num(&ns, "read", vec![]), 21.0);
}

// ---------------------------------------------------------------------------
// Side effects, ordering, isolation
// ---------------------------------------------------------------------------

fn host_logger(log: Rc<RefCell<Vec<String>>>) -> Value {
    let obj = JsObject::ordinary(None);
    let callback: Rc<dyn Fn(Option<Value>, &[Value]) -> Result<Value, gudea_javascript::JsError>> = {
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

#[test]
fn side_effect_import_runs() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let ns = eval_module_with_hosts(
        "import 'm'; export const ok = 1;",
        vec![("host".to_string(), host_logger(log.clone()))],
        |spec| {
            if spec == "m" {
                Some("host.record('m');".into())
            } else {
                None
            }
        },
    )
    .unwrap();
    assert_eq!(value(&ns, "ok"), Value::Number(1.0));
    assert_eq!(*log.borrow(), vec!["m".to_string()]);
}

#[test]
fn side_effect_imports_run_in_source_order() {
    let log = Rc::new(RefCell::new(Vec::new()));
    eval_module_with_hosts(
        "import 'a'; import 'b'; export const ok = 1;",
        vec![("host".to_string(), host_logger(log.clone()))],
        |spec| match spec {
            "a" => Some("host.record('a');".into()),
            "b" => Some("host.record('b');".into()),
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(*log.borrow(), vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn diamond_dependency_evaluates_shared_module_once() {
    let log = Rc::new(RefCell::new(Vec::new()));
    eval_module_with_hosts(
        "import 'a'; import 'b'; export const ok = 1;",
        vec![("host".to_string(), host_logger(log.clone()))],
        |spec| match spec {
            "a" => Some("import 'c'; host.record('a');".into()),
            "b" => Some("import 'c'; host.record('b');".into()),
            "c" => Some("host.record('c');".into()),
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(
        *log.borrow(),
        vec!["c".to_string(), "a".to_string(), "b".to_string()]
    );
}

#[test]
fn module_vars_do_not_leak_to_globals() {
    let _ns = eval("var leaked = 1; const also = 2; export const ok = 1;", &[]);
    let script = eval_program("typeof leaked + ',' + typeof also").unwrap();
    assert_eq!(script.to_js_string().unwrap(), "undefined,undefined");
}

#[test]
fn module_top_level_declarations_are_isolated_per_module() {
    let ns = eval(
        "import { read } from 'a'; import { peek } from 'b'; \
         export function both() { return read() + ',' + peek(); }",
        &[
            (
                "a",
                "const secret = 5; export function read() { return secret; }",
            ),
            ("b", "export function peek() { return typeof secret; }"),
        ],
    );
    assert_eq!(text(&ns, "both", vec![]), "5,undefined");
}

#[test]
fn same_function_name_in_two_modules_does_not_collide() {
    let ns = eval(
        "import { one } from 'a'; import { two } from 'b'; \
         export function sum() { return one() + two(); }",
        &[
            (
                "a",
                "export function same() { return 1; } export function one() { return same(); }",
            ),
            (
                "b",
                "export function same() { return 2; } export function two() { return same(); }",
            ),
        ],
    );
    assert_eq!(num(&ns, "sum", vec![]), 3.0);
}

#[test]
fn strict_assignment_to_undeclared_name_is_an_error() {
    let err = eval_module("oops = 1; export const ok = 1;", |_| None).unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::ReferenceError));
    assert!(err.message.contains("oops"));
}

#[test]
fn assignment_to_import_binding_is_an_error() {
    let ns = eval(
        "import { x } from 'm'; export function bad() { x = 2; }",
        &[("m", "export let x = 1;")],
    );
    let f = value(&ns, "bad");
    let err = call_raw(&f, Value::Undefined, vec![]).unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn host_binding_is_visible_inside_modules() {
    let ns = eval_module_with_hosts(
        "import { v } from 'm'; export function read() { return v; }",
        vec![("answer".to_string(), Value::Number(42.0))],
        |spec| {
            if spec == "m" {
                Some("export const v = answer;".into())
            } else {
                None
            }
        },
    )
    .unwrap();
    assert_eq!(num(&ns, "read", vec![]), 42.0);
}

// ---------------------------------------------------------------------------
// Cycles
// ---------------------------------------------------------------------------

#[test]
fn cyclic_function_imports_do_not_throw_reference_errors() {
    let ns = eval(
        "import { a, callB } from 'a'; import { b, callA } from 'b'; \
         export function read() { return [a(), b(), callA(), callB()].join(','); }",
        &[
            (
                "a",
                "import { b } from 'b'; \
                 export function a() { return 'a'; } \
                 export function callB() { return b(); }",
            ),
            (
                "b",
                "import { a } from 'a'; \
                 export function b() { return 'b'; } \
                 export function callA() { return a(); }",
            ),
        ],
    );
    assert_eq!(text(&ns, "read", vec![]), "a,b,a,b");
}

#[test]
fn cyclic_import_can_call_hoisted_function_during_evaluation() {
    let a = "import { b } from 'b'; \
             export function a() { return 1; } \
             export const called = b();";
    let ns = eval(
        a,
        &[
            ("a", a),
            (
                "b",
                "import { a } from 'a'; export function b() { return a(); }",
            ),
        ],
    );
    assert_eq!(value(&ns, "called"), Value::Number(1.0));
}

#[test]
fn self_import_cycle_resolves() {
    let src = "import { self } from 'self'; \
               export function self() { return 5; } \
               export function read() { return self(); }";
    let ns = eval(src, &[("self", src)]);
    assert_eq!(num(&ns, "read", vec![]), 5.0);
}

#[test]
fn cycles_are_detected_deterministically() {
    let r = |spec: &str| match spec {
        "b" => Some("import { a } from 'a'; export const b = 1;".to_string()),
        _ => None,
    };
    let mut graph = ModuleGraph::new(&r);
    graph
        .add("a", "import { b } from 'b'; export const a = 1;")
        .unwrap();
    graph.link().unwrap();
    assert!(graph.has_cycle());
    assert_eq!(graph.cycles().len(), 1);
    assert_eq!(graph.cycles()[0], vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn post_order_is_dependency_first_and_stable() {
    let r = |spec: &str| match spec {
        "b" => Some("import 'c'; export const b = 1;".to_string()),
        "c" => Some("export const c = 1;".to_string()),
        _ => None,
    };
    let mut graph = ModuleGraph::new(&r);
    graph.add("a", "import 'b'; export const a = 1;").unwrap();
    graph.link().unwrap();
    assert_eq!(
        graph.post_order(),
        &["c".to_string(), "b".to_string(), "a".to_string()]
    );
}

// ---------------------------------------------------------------------------
// Errors, API surface, multiple roots
// ---------------------------------------------------------------------------

#[test]
fn missing_module_reports_a_reference_error() {
    let err = eval_module("import 'missing'; export const ok = 1;", |_| None).unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::ReferenceError));
    assert!(err.message.contains("missing"));
}

#[test]
fn missing_named_export_reports_a_syntax_error() {
    let err = eval_module("import { nope } from 'm'; export const ok = 1;", |spec| {
        if spec == "m" {
            Some("export const yes = 1;".into())
        } else {
            None
        }
    })
    .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::SyntaxError));
    assert!(err.message.contains("nope"));
}

#[test]
fn syntax_error_in_dependency_is_reported() {
    let err = eval_module("import 'm'; export const ok = 1;", |spec| {
        if spec == "m" {
            Some("let = ;".into())
        } else {
            None
        }
    })
    .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::SyntaxError));
}

#[test]
fn duplicate_specifier_is_rejected() {
    let mut graph = ModuleGraph::new(&|_| None);
    graph.add("a", "export const x = 1;").unwrap();
    let err = graph.add("a", "export const x = 2;").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn namespace_exposes_names_and_debug_string() {
    let ns = eval("export const a = 1; export default 2;", &[]);
    assert_eq!(ns.names(), &["a".to_string(), "default".to_string()]);
    assert_eq!(value(&ns, "default"), Value::Number(2.0));
    assert!(ns.to_debug_string().contains("default"));
}

#[test]
fn eval_modules_evaluates_multiple_roots() {
    let entries = vec![
        ("a".to_string(), "export const a = 1;".to_string()),
        (
            "b".to_string(),
            "import { a } from 'a'; export const b = a + 1;".to_string(),
        ),
    ];
    let namespaces = eval_modules(entries, resolver(&[("a", "export const a = 1;")])).unwrap();
    assert_eq!(namespaces.len(), 2);
    assert_eq!(value(&namespaces[0], "a"), Value::Number(1.0));
    assert_eq!(value(&namespaces[1], "b"), Value::Number(2.0));
}

#[test]
fn graph_evaluate_module_by_specifier() {
    let modules = [("dep", "export const x = 3;")];
    let resolve = resolver(&modules);
    let mut graph = ModuleGraph::new(&resolve);
    graph
        .add("main", "import { x } from 'dep'; export const y = x + 1;")
        .unwrap();
    graph.link().unwrap();
    assert_eq!(graph.module_count(), 2);
    assert!(graph.module_index("dep").is_some());
    assert_eq!(graph.specifier(0), Some("main"));
    let ns = graph.evaluate_module("dep").unwrap();
    assert_eq!(value(&ns, "x"), Value::Number(3.0));
    let ns = graph.namespace("main").unwrap();
    assert_eq!(value(ns, "y"), Value::Number(4.0));
}

#[test]
fn namespace_import_of_reexported_default_is_readable() {
    let ns = eval(
        "import * as all from 'm'; export function read() { return all.default; }",
        &[("m", "export default 31; export const other = 1;")],
    );
    assert_eq!(num(&ns, "read", vec![]), 31.0);
}
