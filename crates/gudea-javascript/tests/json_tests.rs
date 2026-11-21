//! Tests for the first-party `JSON` global and the `json` module API.
//!
//! All assertions run real parser/serializer code; no mocked results.

use gudea_javascript::json;
use gudea_javascript::value::{JsObject, Property};
use gudea_javascript::{eval_program, JsErrorKind, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn as_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string(),
        other => panic!("expected string, got {}", other.to_debug_string()),
    }
}

fn object(pairs: &[(&str, Value)]) -> Value {
    let o = JsObject::ordinary(None);
    for (k, v) in pairs {
        o.borrow_mut().prop_order.push((*k).to_string());
        o.borrow_mut()
            .props
            .insert((*k).to_string(), Property::Data(v.clone()));
    }
    Value::Object(o)
}

// ---------------------------------------------------------------------------
// parse
// ---------------------------------------------------------------------------

#[test]
fn parse_primitives_direct() {
    assert!(json::parse("true").unwrap().to_boolean());
    assert!(!json::parse("false").unwrap().to_boolean());
    assert!(json::parse("null").unwrap().is_null());
    match json::parse("42").unwrap() {
        Value::Number(n) => assert_eq!(n, 42.0),
        v => panic!("{v:?}"),
    }
}

#[test]
fn parse_numbers_direct() {
    assert_eq!(json::parse("-3.5e2").unwrap().to_debug_string(), "-350");
    assert_eq!(json::parse("0").unwrap().to_debug_string(), "0");
    assert_eq!(json::parse("1.25").unwrap().to_debug_string(), "1.25");
    assert!(json::parse("01").is_err());
    assert!(json::parse("1.").is_err());
    assert!(json::parse("+1").is_err());
}

#[test]
fn parse_string_escapes_direct() {
    let v = json::parse(r#""a\nb\t\\\"\/A""#).unwrap();
    assert_eq!(as_string(&v), "a\nb\t\\\"/A");
    let u = json::parse(r#""\u0041\u00e9""#).unwrap();
    assert_eq!(as_string(&u), "Aé");
}

#[test]
fn parse_surrogate_pair_direct() {
    let v = json::parse(r#""\ud83d\ude00""#).unwrap();
    assert_eq!(as_string(&v), "😀");
}

#[test]
fn parse_lone_surrogate_is_replaced_direct() {
    // Documented divergence: lone UTF-16 surrogates become U+FFFD because
    // this engine stores strings as UTF-8 scalar sequences.
    let v = json::parse(r#""\ud800x""#).unwrap();
    assert_eq!(as_string(&v), "\u{FFFD}x");
}

#[test]
fn parse_arrays_nested_direct() {
    let v = json::parse(r#"[1,[2,3],{"x":null}]"#).unwrap();
    assert_eq!(v.to_debug_string(), r#"[1, [2, 3], {x: null}]"#);
}

#[test]
fn parse_objects_duplicate_keys_last_wins_direct() {
    let v = json::parse(r#"{"a":1,"b":2,"a":3}"#).unwrap();
    assert_eq!(v.to_debug_string(), "{a: 3, b: 2}");
}

#[test]
fn parse_rejects_bad_grammar_direct() {
    assert!(json::parse("{'a':1}").is_err()); // single quotes
    assert!(json::parse("[1,]").is_err()); // trailing comma
    assert!(json::parse("{\"a\":1,}").is_err());
    assert!(json::parse("1 2").is_err()); // trailing input
    assert!(json::parse("\"a\nb\"").is_err()); // raw control char
    assert!(json::parse("tru").is_err());
    assert!(json::parse("").is_err());
}

// ---------------------------------------------------------------------------
// stringify
// ---------------------------------------------------------------------------

#[test]
fn stringify_primitives_direct() {
    assert_eq!(json::stringify(&Value::Null).unwrap(), "null");
    assert_eq!(json::stringify(&Value::Bool(true)).unwrap(), "true");
    assert_eq!(json::stringify(&Value::Number(12.5)).unwrap(), "12.5");
    assert_eq!(json::stringify(&Value::Number(f64::NAN)).unwrap(), "null");
    assert_eq!(
        json::stringify(&Value::Number(f64::INFINITY)).unwrap(),
        "null"
    );
    assert_eq!(json::stringify(&Value::Undefined).unwrap(), "null");
}

#[test]
fn stringify_array_holes_undefined_and_functions_direct() {
    let arr = JsObject::array();
    arr.borrow_mut().elements.push(Some(Value::Number(1.0)));
    arr.borrow_mut().elements.push(None);
    arr.borrow_mut().elements.push(Some(Value::Undefined));
    arr.borrow_mut().elements.push(Some(eval("(function(){})")));
    assert_eq!(
        json::stringify(&Value::Object(arr)).unwrap(),
        "[1,null,null,null]"
    );
}

#[test]
fn stringify_object_skips_undefined_and_functions_direct() {
    let v = object(&[
        ("a", Value::Number(1.0)),
        ("skip", Value::Undefined),
        ("fn", eval("(function(){})")),
    ]);
    assert_eq!(json::stringify(&v).unwrap(), r#"{"a":1}"#);
}

#[test]
fn stringify_escaping_direct() {
    let v = object(&[("s", Value::str("a\"b\\c\nd"))]);
    assert_eq!(json::stringify(&v).unwrap(), r#"{"s":"a\"b\\c\nd"}"#);
}

#[test]
fn stringify_indent_number_direct() {
    let arr = eval("[1,2]");
    let space = Value::Number(2.0);
    assert_eq!(
        json::stringify_with(&arr, None, Some(&space), "").unwrap(),
        "[\n  1,\n  2\n]"
    );
    let obj = object(&[("a", Value::Number(1.0))]);
    assert_eq!(
        json::stringify_with(&obj, None, Some(&space), "").unwrap(),
        "{\n  \"a\": 1\n}"
    );
}

#[test]
fn stringify_indent_string_direct() {
    let arr = eval("[1]");
    let space = Value::str("--");
    assert_eq!(
        json::stringify_with(&arr, None, Some(&space), "").unwrap(),
        "[\n--1\n]"
    );
}

#[test]
fn stringify_cycle_is_typed_range_error_direct() {
    let o = JsObject::ordinary(None);
    o.borrow_mut()
        .props
        .insert("self".to_string(), Property::Data(Value::Object(o.clone())));
    o.borrow_mut().prop_order.push("self".to_string());
    let e = json::stringify(&Value::Object(o)).expect_err("cycle must fail");
    assert!(matches!(e.kind, JsErrorKind::RangeError), "{:?}", e.kind);
    assert!(e.message.contains("circular"));
}

#[test]
fn stringify_replacer_function_direct() {
    let obj = eval("({a:1, b:2})");
    let replacer = eval("(function(k, v) { return typeof v === 'number' ? v * 2 : v; })");
    let out = json::stringify_with(&obj, Some(&replacer), None, "").unwrap();
    assert_eq!(out, r#"{"a":2,"b":4}"#);
}

#[test]
fn stringify_replacer_array_direct() {
    let obj = eval("({a:1, b:2})");
    let replacer = eval("(['b'])");
    let out = json::stringify_with(&obj, Some(&replacer), None, "").unwrap();
    assert_eq!(out, r#"{"b":2}"#);
}

// ---------------------------------------------------------------------------
// JSON global in JS
// ---------------------------------------------------------------------------

#[test]
fn json_global_is_installed() {
    assert_eq!(eval("typeof JSON").to_debug_string(), "\"object\"");
    assert_eq!(eval("typeof JSON.parse").to_debug_string(), "\"function\"");
    assert_eq!(
        eval("typeof JSON.stringify").to_debug_string(),
        "\"function\""
    );
}

#[test]
fn json_parse_from_js() {
    assert!(eval("JSON.parse('true')").to_boolean());
    assert_eq!(
        eval("JSON.parse('[1,2,3]').join(',')").to_debug_string(),
        "\"1,2,3\""
    );
    assert_eq!(
        eval("JSON.parse('{\"a\":1,\"a\":2}').a").to_debug_string(),
        "2"
    );
}

#[test]
fn json_stringify_from_js() {
    assert_eq!(
        as_string(&eval("JSON.stringify({a:1, b:[2,null]})")),
        r#"{"a":1,"b":[2,null]}"#
    );
    assert_eq!(as_string(&eval("JSON.stringify([1,2])")), "[1,2]");
}

#[test]
fn json_roundtrip_from_js() {
    let src = "JSON.stringify(JSON.parse('{\"x\":[1,2,3],\"y\":\"ok\"}'))";
    assert_eq!(as_string(&eval(src)), r#"{"x":[1,2,3],"y":"ok"}"#);
}

#[test]
fn json_stringify_indent_from_js() {
    let out = as_string(&eval("JSON.stringify([1,2], null, 1)"));
    assert_eq!(out, "[\n 1,\n 2\n]");
}

#[test]
fn json_cycle_is_catchable_range_error_in_js() {
    let src = r#"
        var o = {};
        o.self = o;
        try { JSON.stringify(o); } catch (e) { e.name + '|' + (e instanceof RangeError); }
    "#;
    assert_eq!(as_string(&eval(src)), "RangeError|true");
}

#[test]
fn json_parse_bad_input_is_catchable_syntax_error() {
    let src =
        "try { JSON.parse('{bad}'); } catch (e) { e.name + '|' + (e instanceof SyntaxError); }";
    assert_eq!(as_string(&eval(src)), "SyntaxError|true");
}
