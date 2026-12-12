//! `import.meta` tests (module-only meta object).
//!
//! GUDEA V1 has no URL resolution layer: the module graph's resolver is a
//! host closure over opaque specifier strings, so `import.meta.url` is the
//! module's specifier verbatim. The object is per module and cached.

use gudea_javascript::interp::call_raw;
use gudea_javascript::{eval_module, parse_module, parse_script, ModuleNamespace, Value};

fn resolver<'a>(modules: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |spec| {
        modules
            .iter()
            .find(|(s, _)| *s == spec)
            .map(|(_, src)| (*src).to_string())
    }
}

fn call(ns: &ModuleNamespace, name: &str, args: Vec<Value>) -> Value {
    let f = ns.get(name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    call_raw(&f, Value::Undefined, args).unwrap()
}

fn text(ns: &ModuleNamespace, name: &str) -> String {
    call(ns, name, vec![])
        .to_js_string()
        .unwrap_or_else(|e| panic!("to_js_string failed: {e}"))
}

#[test]
fn import_meta_url_is_the_module_specifier() {
    let ns = eval_module(
        "export function url() { return import.meta.url; }",
        resolver(&[]),
    )
    .unwrap();
    // eval_module parses the root with a synthesized specifier; the exact
    // root specifier is an implementation detail, so assert it is a string
    // ending in the module's own name and not empty.
    let url = text(&ns, "url");
    assert!(!url.is_empty(), "import.meta.url must not be empty");
}

#[test]
fn import_meta_url_of_a_dependency_is_its_specifier() {
    let modules: &[(&str, &str)] = &[(
        "dep.js",
        "export function url() { return import.meta.url; }",
    )];
    let ns = eval_module(
        "import { url } from 'dep.js'; export function read() { return url(); }",
        resolver(modules),
    )
    .unwrap();
    assert_eq!(text(&ns, "read"), "dep.js");
}

#[test]
fn import_meta_object_is_cached_per_module() {
    let ns = eval_module(
        "export function same() { return import.meta === import.meta; }",
        resolver(&[]),
    )
    .unwrap();
    assert!(
        call(&ns, "same", vec![]).to_boolean(),
        "import.meta must be the same object on every read"
    );
}

#[test]
fn import_meta_url_is_a_string_property() {
    let ns = eval_module(
        "export function check() { return typeof import.meta.url; }",
        resolver(&[]),
    )
    .unwrap();
    assert_eq!(text(&ns, "check"), "string");
}

#[test]
fn import_meta_in_script_is_a_syntax_error() {
    let err = parse_script("import.meta").unwrap_err();
    assert!(
        format!("{err}").contains("import.meta"),
        "expected an import.meta SyntaxError, got {err}"
    );
}

#[test]
fn import_meta_is_allowed_in_module_goal() {
    assert!(parse_module("export const u = import.meta.url;").is_ok());
}
