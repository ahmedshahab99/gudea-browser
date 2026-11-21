//! Tests for real `Error` family prototype objects and `instanceof`.

use gudea_javascript::{eval_program, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn b(src: &str) -> bool {
    match eval(src) {
        Value::Bool(x) => x,
        v => panic!("expected bool, got {}", v.to_debug_string()),
    }
}

fn s(src: &str) -> String {
    match eval(src) {
        Value::String(x) => x.to_string(),
        v => panic!("expected string, got {}", v.to_debug_string()),
    }
}

#[test]
fn error_constructor_has_prototype_and_constructor_backref() {
    assert!(b("typeof Error === 'function'"));
    assert!(b("typeof Error.prototype === 'object'"));
    assert!(b("Error.prototype.constructor === Error"));
    assert_eq!(s("Error.prototype.name"), "Error");
}

#[test]
fn new_error_is_instanceof_error() {
    assert!(b("new Error('x') instanceof Error"));
    assert!(b("Error('x') instanceof Error"));
}

#[test]
fn subtypes_are_instanceof_their_constructor_and_error() {
    for name in ["TypeError", "ReferenceError", "RangeError", "SyntaxError"] {
        let src = format!("var e = new {name}('m'); e instanceof {name} && e instanceof Error");
        assert!(b(&src), "{name} chain failed");
    }
}

#[test]
fn cross_family_instanceof_is_false() {
    assert!(!b("new TypeError('x') instanceof RangeError"));
    assert!(!b("new RangeError('x') instanceof SyntaxError"));
    assert!(!b("({}) instanceof Error"));
}

#[test]
fn name_and_message_are_preserved() {
    assert_eq!(s("new TypeError('bad').name"), "TypeError");
    assert_eq!(s("new TypeError('bad').message"), "bad");
    assert_eq!(s("new Error().message"), "");
}

#[test]
fn caught_runtime_typeerror_is_instanceof_typeerror() {
    let src = "try { null.x; } catch (e) { e instanceof TypeError && e instanceof Error; }";
    assert!(b(src));
    assert_eq!(s("try { null.x; } catch (e) { e.name; }"), "TypeError");
}

#[test]
fn caught_reference_error_is_instanceof_reference_error() {
    let src = "try { totallyUndeclared; } catch (e) { e instanceof ReferenceError; }";
    assert!(b(src));
}

#[test]
fn caught_range_error_is_instanceof_range_error() {
    let src = "try { 'x'.repeat(-1); } catch (e) { e instanceof RangeError; }";
    assert!(b(src));
}

#[test]
fn error_instance_proto_link_is_constructor_prototype() {
    let src = "var e = new TypeError('x'); e.__proto__ === TypeError.prototype";
    assert!(b(src));
}

#[test]
fn thrown_plain_value_is_not_rewritten() {
    let src = "try { throw 'plain'; } catch (e) { e === 'plain' && !(e instanceof Error); }";
    assert!(b(src));
}

#[test]
fn error_prototype_objects_are_shared() {
    assert!(b(
        "new TypeError('a').__proto__ === new TypeError('b').__proto__"
    ));
}
