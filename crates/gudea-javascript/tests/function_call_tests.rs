//! Tests for `Function.prototype.call` / `apply` on both user and native
//! functions. Every case runs through the interpreter.

use gudea_javascript::{eval_program, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn n(src: &str) -> f64 {
    match eval(src) {
        Value::Number(x) => x,
        v => panic!("expected number, got {}", v.to_debug_string()),
    }
}

fn s(src: &str) -> String {
    match eval(src) {
        Value::String(x) => x.to_string(),
        v => panic!("expected string, got {}", v.to_debug_string()),
    }
}

#[test]
fn call_binds_this_on_user_function() {
    let src = "
        function f(a, b) { return this.base + a + b; }
        f.call({ base: 10 }, 1, 2)
    ";
    assert_eq!(n(src), 13.0);
}

#[test]
fn apply_spreads_array_arguments() {
    let src = "
        function f(a, b, c) { return this.base + a + b + c; }
        f.apply({ base: 100 }, [1, 2, 3])
    ";
    assert_eq!(n(src), 106.0);
}

#[test]
fn call_and_apply_preserve_extra_and_missing_arguments() {
    assert_eq!(n("function f(a){ return a; } f.call(null, 5, 99)"), 5.0);
    assert_eq!(
        n("function f(a,b){ return (a || 0) + (b || 0); } f.apply(null, [7])"),
        7.0
    );
}

#[test]
fn call_on_native_function() {
    assert_eq!(n("Math.max.call(null, 3, 9, 4)"), 9.0);
    assert_eq!(n("Math.min.apply(null, [5, 2, 8])"), 2.0);
}

#[test]
fn call_on_builtin_method_extracted_from_array() {
    let src = "var map = [].map; map.call([1,2,3], function(x){ return x * 3; }).join(',')";
    assert_eq!(s(src), "3,6,9");
}

#[test]
fn call_on_string_builtin_method() {
    let src = "var up = ''.toUpperCase; up.call('hello')";
    assert_eq!(s(src), "HELLO");
}

#[test]
fn extracted_array_prototype_method_with_call() {
    let src = "Array.prototype.map.call([1,2,3], function(x){ return x + 1; }).join(',')";
    assert_eq!(s(src), "2,3,4");
}

#[test]
fn extracted_string_prototype_method_with_apply() {
    let src = "String.prototype.slice.apply('abcdef', [1, 3])";
    assert_eq!(s(src), "bc");
}

#[test]
fn arrow_keeps_lexical_this_through_call() {
    let src = "
        var o = {
            v: 7,
            f: function() { var a = () => this.v; return a.call(null); }
        };
        o.f()
    ";
    assert_eq!(n(src), 7.0);
}

#[test]
fn call_with_primitive_this_arg() {
    let src = "function f(){ return typeof this; } f.call(5)";
    assert_eq!(s(src), "number");
    assert_eq!(
        s("function f(){ return typeof this; } f.call(null)"),
        "object"
    );
}

#[test]
fn function_prototype_call_direct_form() {
    let src = "
        function f(a, b) { return this.base + a + b; }
        Function.prototype.call(f, { base: 1 }, 2, 3)
    ";
    assert_eq!(n(src), 6.0);
}

#[test]
fn function_prototype_apply_direct_form() {
    let src = "
        function f(a, b) { return this.base + a + b; }
        Function.prototype.apply(f, { base: 10 }, [4, 5])
    ";
    assert_eq!(n(src), 19.0);
}

#[test]
fn call_on_class_method_preserves_receiver() {
    let src = "
        class C {
            constructor(v) { this.v = v; }
            get() { return this.v; }
        }
        var c = new C(42);
        var g = c.get;
        g.call(c)
    ";
    assert_eq!(n(src), 42.0);
}

#[test]
fn call_method_can_be_shadowed_by_own_property() {
    let src = "
        function f() {}
        f.call = 'shadow';
        f.call
    ";
    assert_eq!(s(src), "shadow");
}

#[test]
fn function_prototype_has_call_and_apply() {
    assert_eq!(eval("typeof Function").to_debug_string(), "\"function\"");
    assert_eq!(
        eval("typeof Function.prototype.call").to_debug_string(),
        "\"function\""
    );
    assert_eq!(
        eval("typeof Function.prototype.apply").to_debug_string(),
        "\"function\""
    );
}

#[test]
fn call_propagates_thrown_error() {
    let src = "
        var seen = 'none';
        try { function f(){ throw 'boom'; } f.call(null); }
        catch (e) { seen = e; }
        seen
    ";
    assert_eq!(s(src), "boom");
}
