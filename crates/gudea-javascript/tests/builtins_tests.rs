//! Behavior and error tests for the deterministic builtin subset.
//!
//! Every assertion runs real source through [`eval_program`] and checks the
//! concrete [`Value`] (or the concrete [`JsError`]). No mocked results.

use gudea_javascript::{eval_program, JsErrorKind, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn s(src: &str) -> String {
    eval(src).to_debug_string()
}

fn n(src: &str) -> f64 {
    match eval(src) {
        Value::Number(x) => x,
        v => panic!("expected number, got {}", v.to_debug_string()),
    }
}

fn b(src: &str) -> bool {
    match eval(src) {
        Value::Bool(x) => x,
        v => panic!("expected bool, got {}", v.to_debug_string()),
    }
}

fn err(src: &str) -> gudea_javascript::JsError {
    eval_program(src).expect_err("expected a runtime error")
}

// ---------------------------------------------------------------------------
// Array methods
// ---------------------------------------------------------------------------

#[test]
fn array_map_basic_arrow_and_function() {
    assert_eq!(s("[1, 2, 3].map(x => x * 2).join(',')"), "\"2,4,6\"");
    assert_eq!(
        s("[1, 2, 3].map(function(x) { return x + 1; }).join('-')"),
        "\"2-3-4\""
    );
    assert_eq!(s("[].map(x => x).length"), "0");
}

#[test]
fn array_map_receives_index_and_array() {
    let src = "[10, 20].map(function(v, i, a) { return v + i + a.length; }).join(',')";
    assert_eq!(s(src), "\"12,23\"");
}

#[test]
fn array_map_this_arg() {
    let src = "
        var obj = { k: 3 };
        [1, 2].map(function(x) { return x + this.k; }, obj).join(',')
    ";
    assert_eq!(s(src), "\"4,5\"");
}

#[test]
fn array_filter() {
    assert_eq!(
        s("[1,2,3,4,5].filter(x => x % 2 === 0).join(',')"),
        "\"2,4\""
    );
    assert_eq!(s("[1,2,3].filter(x => false).length"), "0");
}

#[test]
fn array_reduce_with_and_without_initial() {
    assert_eq!(n("[1,2,3,4].reduce((a, c) => a + c)"), 10.0);
    assert_eq!(n("[1,2,3,4].reduce((a, c) => a + c, 10)"), 20.0);
    assert_eq!(n("[1,2,3].reduce((a, c, i) => a + c * i, 0)"), 8.0); // 1*0 + 2*1 + 3*2
}

#[test]
fn array_foreach_side_effects() {
    let src = "var total = 0; [1,2,3].forEach(x => { total += x; }); total";
    assert_eq!(n(src), 6.0);
    assert!(eval("[1].forEach(x => x);").is_undefined());
}

#[test]
fn array_push_pop() {
    let src = "var a = [1,2]; var len = a.push(3,4); var last = a.pop(); len * 10 + last";
    assert_eq!(n(src), 44.0);
    assert_eq!(s("var a = [1,2]; a.push(3); a.join(',')"), "\"1,2,3\"");
    assert!(eval("[].pop();").is_undefined());
}

#[test]
fn array_join_default_custom_and_holes() {
    assert_eq!(s("[1,2,3].join()"), "\"1,2,3\"");
    assert_eq!(s("['a','b','c'].join('-')"), "\"a-b-c\"");
    assert_eq!(s("[1,null,undefined,3].join()"), "\"1,,,3\"");
}

#[test]
fn array_slice_positive_and_negative() {
    assert_eq!(s("[1,2,3,4,5].slice(1,3).join(',')"), "\"2,3\"");
    assert_eq!(s("[1,2,3,4,5].slice(-2).join(',')"), "\"4,5\"");
    assert_eq!(s("[1,2,3,4,5].slice(1,-1).join(',')"), "\"2,3,4\"");
    assert_eq!(s("[1,2,3].slice().join(',')"), "\"1,2,3\"");
}

#[test]
fn array_index_of() {
    assert_eq!(n("[1,2,3,2].indexOf(2)"), 1.0);
    assert_eq!(n("[1,2,3,2].indexOf(2, 2)"), 3.0);
    assert_eq!(n("[1,2,3].indexOf(9)"), -1.0);
}

#[test]
fn array_includes_and_nan() {
    assert!(b("[1,2,3].includes(2)"));
    assert!(!b("[1,2,3].includes(9)"));
    assert!(b("[NaN].includes(NaN)"));
    assert!(b("[1,,3].includes(undefined)")); // holes count as undefined
}

#[test]
fn array_holes_are_skipped_by_callbacks() {
    assert_eq!(s("[1,,3].map(x => x * 2).join(',')"), "\"2,,6\"");
    assert_eq!(n("[1,,3].filter(x => true).length"), 2.0);
}

// ---------------------------------------------------------------------------
// String methods
// ---------------------------------------------------------------------------

#[test]
fn string_char_at() {
    assert_eq!(s("'abc'.charAt(1)"), "\"b\"");
    assert_eq!(s("'abc'.charAt(9)"), "\"\"");
    assert_eq!(s("'abc'.charAt()"), "\"a\"");
    assert_eq!(s("'abc'[1]"), "\"b\""); // index access still works
    assert_eq!(n("'abc'.length"), 3.0);
}

#[test]
fn string_index_of() {
    assert_eq!(n("'hello'.indexOf('l')"), 2.0);
    assert_eq!(n("'hello'.indexOf('l', 3)"), 3.0);
    assert_eq!(n("'hello'.indexOf('z')"), -1.0);
    assert_eq!(n("'abc'.indexOf('')"), 0.0);
}

#[test]
fn string_slice() {
    assert_eq!(s("'abcdef'.slice(1,4)"), "\"bcd\"");
    assert_eq!(s("'abcdef'.slice(-2)"), "\"ef\"");
    assert_eq!(s("'abcdef'.slice(1,-1)"), "\"bcde\"");
}

#[test]
fn string_substring_swaps_and_clamps() {
    assert_eq!(s("'abcdef'.substring(4,1)"), "\"bcd\"");
    assert_eq!(s("'abcdef'.substring(-3,3)"), "\"abc\"");
    assert_eq!(s("'abcdef'.substring(2)"), "\"cdef\"");
}

#[test]
fn string_split() {
    assert_eq!(s("'a,b,c'.split(',').join('|')"), "\"a|b|c\"");
    assert_eq!(s("'abc'.split('').join('-')"), "\"a-b-c\"");
    assert_eq!(s("'a,b,c'.split(',', 2).join('|')"), "\"a|b\"");
    assert_eq!(s("'abc'.split('z').length"), "1");
}

#[test]
fn string_case_and_trim() {
    assert_eq!(s("'  Hello  '.trim().toUpperCase()"), "\"HELLO\"");
    assert_eq!(s("'AbC'.toLowerCase()"), "\"abc\"");
    assert_eq!(s("' hello '.trim()"), "\"hello\"");
}

#[test]
fn string_repeat() {
    assert_eq!(s("'ab'.repeat(3)"), "\"ababab\"");
    assert_eq!(s("'x'.repeat(0)"), "\"\"");
}

// ---------------------------------------------------------------------------
// Object statics
// ---------------------------------------------------------------------------

#[test]
fn object_keys_values_entries() {
    let src = "
        var o = { a: 1, b: 2 };
        Object.keys(o).join(',') + '|' + Object.values(o).join(',') + '|' +
        Object.entries(o).map(p => p[0] + '=' + p[1]).join(',')
    ";
    assert_eq!(s(src), "\"a,b|1,2|a=1,b=2\"");
    assert_eq!(s("Object.keys([7,8]).join(',')"), "\"0,1\"");
    assert_eq!(n("Object.keys({}).length"), 0.0);
}

#[test]
fn object_assign() {
    let src = "
        var t = {};
        Object.assign(t, { a: 1 }, { b: 2, a: 3 });
        Object.keys(t).join(',') + '|' + t.a + '|' + t.b
    ";
    assert_eq!(s(src), "\"a,b|3|2\"");
    assert!(b("var x = { a: 1 }; Object.assign(x, null) === x"));
}

// ---------------------------------------------------------------------------
// Math
// ---------------------------------------------------------------------------

#[test]
fn math_deterministic_functions() {
    assert_eq!(n("Math.abs(-5)"), 5.0);
    assert_eq!(n("Math.floor(2.9)"), 2.0);
    assert_eq!(n("Math.ceil(2.1)"), 3.0);
    assert_eq!(n("Math.round(2.5)"), 3.0);
    assert_eq!(n("Math.trunc(-2.9)"), -2.0);
    assert_eq!(n("Math.sign(-7)"), -1.0);
    assert_eq!(n("Math.sign(0)"), 0.0);
    assert_eq!(n("Math.sqrt(9)"), 3.0);
    assert_eq!(n("Math.pow(2, 10)"), 1024.0);
    assert_eq!(n("Math.min(3,1,2)"), 1.0);
    assert_eq!(n("Math.max(3,1,2)"), 3.0);
}

#[test]
fn math_nan_and_no_random() {
    assert_eq!(s("Math.min()"), "Infinity");
    assert_eq!(s("Math.max()"), "-Infinity");
    assert_eq!(s("Math.min(1, NaN, 2)"), "NaN");
    assert_eq!(s("typeof Math.random"), "\"undefined\"");
}

// ---------------------------------------------------------------------------
// Conversions and global shapes
// ---------------------------------------------------------------------------

#[test]
fn conversion_functions() {
    assert_eq!(n("Number('42')"), 42.0);
    assert_eq!(n("Number('')"), 0.0);
    assert_eq!(n("Number(true)"), 1.0);
    assert!(!b("Boolean(0)"));
    assert!(b("Boolean('x')"));
    assert_eq!(s("String(123)"), "\"123\"");
    assert_eq!(s("String([1,2])"), "\"1,2\"");
    assert_eq!(n("Number()"), 0.0);
    assert_eq!(s("String()"), "\"\"");
}

#[test]
fn builtin_global_typeof_and_isarray() {
    assert_eq!(s("typeof Math"), "\"object\"");
    assert_eq!(s("typeof Object"), "\"function\"");
    assert_eq!(s("typeof Number"), "\"function\"");
    assert_eq!(s("typeof Array.isArray"), "\"function\"");
    assert!(b("Array.isArray([])"));
    assert!(!b("Array.isArray({})"));
}

// ---------------------------------------------------------------------------
// Closures / `this` built on top of callbacks
// ---------------------------------------------------------------------------

#[test]
fn closures_inside_builtin_callbacks() {
    let src = "
        var factor = 10;
        [1,2,3].map(function(x) { return x * factor; }).join(',')
    ";
    assert_eq!(s(src), "\"10,20,30\"");
}

#[test]
fn this_binding_in_callbacks() {
    let src = "
        var obj = {
            base: 100,
            compute: function() {
                return [1,2].map(function(x) { return x + this.base; }, this).join(',');
            }
        };
        obj.compute()
    ";
    assert_eq!(s(src), "\"101,102\"");
    let arrow_src = "
        var o = { v: 5, f: function() { return [1].map(x => x + this.v)[0]; } };
        o.f()
    ";
    assert_eq!(n(arrow_src), 6.0);
}

// ---------------------------------------------------------------------------
// Error semantics
// ---------------------------------------------------------------------------

#[test]
fn builtin_typeerror_has_line_and_column() {
    let e = err("\nvar a = [1];\na.map(3);");
    assert!(
        matches!(e.kind, JsErrorKind::TypeError),
        "kind = {:?}",
        e.kind
    );
    assert_eq!(e.line, 3);
    assert_eq!(e.column, 1);
    assert!(e.message.contains("callback"));
}

#[test]
fn builtin_typeerror_is_catchable_as_error_object() {
    assert_eq!(
        s("try { [1].filter(42); } catch (e) { e.name }"),
        "\"TypeError\""
    );
    assert_eq!(
        s("try { [].reduce((a,b) => a+b); } catch (e) { e.name }"),
        "\"TypeError\""
    );
}

#[test]
fn string_repeat_negative_is_range_error() {
    let e = err("'x'.repeat(-1);");
    assert!(
        matches!(e.kind, JsErrorKind::RangeError),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn calling_string_method_on_number_is_type_error() {
    let e = err("(5).charAt(0);");
    assert!(
        matches!(e.kind, JsErrorKind::TypeError),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn object_assign_null_target_is_type_error() {
    let e = err("Object.assign(null, { a: 1 });");
    assert!(
        matches!(e.kind, JsErrorKind::TypeError),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn own_property_shadows_builtin_array_method() {
    // A user-defined own property takes precedence over the builtin lookup.
    let src = "var a = [1,2]; a.map = 'shadowed'; a.map";
    assert_eq!(s(src), "\"shadowed\"");
}

#[test]
fn map_reports_error_thrown_inside_callback() {
    // Errors raised by user code inside a builtin callback are catchable and
    // keep their ValueError/Thrown identity through the fresh callback interp.
    let src = "
        var out = 'none';
        try { [1,2].map(function(x) { if (x === 2) { throw 'boom'; } return x; }); }
        catch (e) { out = e; }
        out
    ";
    assert_eq!(s(src), "\"boom\"");
}
