//! Tests for `String.prototype.match` / `search` / `replace` wired to the
//! first-party RegExp engine.

use gudea_javascript::{eval_program, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn s(src: &str) -> String {
    match eval(src) {
        Value::String(x) => x.to_string(),
        v => panic!("expected string, got {}", v.to_debug_string()),
    }
}

fn n(src: &str) -> f64 {
    match eval(src) {
        Value::Number(x) => x,
        v => panic!("expected number, got {}", v.to_debug_string()),
    }
}

#[test]
fn match_with_string_pattern() {
    assert_eq!(eval("'abc'.match('b')").to_debug_string(), "[\"b\"]");
    assert_eq!(s("'abc'.match('b')[0]"), "b");
}

#[test]
fn match_with_regexp_and_global_flag() {
    assert_eq!(s("'a1b22c333'.match(/\\d+/g).join(',')"), "1,22,333");
    assert_eq!(s("'a,b,c'.match(/,/g).length + ''"), "2");
}

#[test]
fn match_returns_capture_groups() {
    assert_eq!(
        s("'ab12'.match(/([a-z]+)(\\d+)/).slice(1).join('|')"),
        "ab|12"
    );
    assert_eq!(n("'ab12'.match(/([a-z]+)(\\d+)/).index"), 0.0);
}

#[test]
fn match_returns_null_when_no_match() {
    assert!(eval("'abc'.match('z')").is_null());
    assert!(eval("'abc'.match(/z/g)").is_null());
}

#[test]
fn search_returns_first_match_index() {
    assert_eq!(n("'abc'.search(/b/)"), 1.0);
    assert_eq!(n("'abc'.search('c')"), 2.0);
    assert_eq!(n("'abc'.search('z')"), -1.0);
}

#[test]
fn search_honors_flags_and_ignores_last_index() {
    assert_eq!(n("'ABC'.search(/a/i)"), 0.0);
    assert_eq!(n("var r = /b/g; r.lastIndex = 2; 'abc'.search(r)"), 1.0);
}

#[test]
fn replace_string_pattern_replaces_once() {
    assert_eq!(s("'a-b-c'.replace('-', '+')"), "a+b-c");
}

#[test]
fn replace_global_regexp_replaces_all() {
    assert_eq!(s("'a-b-c'.replace(/-/g, '+')"), "a+b+c");
}

#[test]
fn replace_capture_references() {
    assert_eq!(s("'ab12'.replace(/([a-z]+)(\\d+)/, '$2-$1')"), "12-ab");
    assert_eq!(s("'abc'.replace('b', '[$&]')"), "a[b]c");
}

#[test]
fn replace_dollar_escapes() {
    assert_eq!(s("'abc'.replace('b', '$$$&')"), "a$bc");
}

#[test]
fn replace_zero_length_global_match_makes_progress() {
    assert_eq!(s("'abc'.replace(/(?:)/g, '-')"), "-a-b-c-");
}

#[test]
fn replace_with_no_replacement_uses_undefined() {
    assert_eq!(s("'abc'.replace('b')"), "aundefinedc");
}

#[test]
fn string_methods_reject_wrong_receiver() {
    let e = eval_program("(5).match('x')").expect_err("expected error");
    assert!(matches!(e.kind, gudea_javascript::JsErrorKind::TypeError));
}
