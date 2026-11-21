//! End-to-end tests for the first-party RegExp subset.
//!
//! Every assertion goes through `eval_program` (parse + real evaluation). The
//! RegExp matcher itself is first-party Rust in `gudea_javascript::regexp`;
//! nothing here is mocked or precomputed.

use gudea_javascript::{eval_program, JsErrorKind, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed for {src:?}: {e}"))
}

fn s(src: &str) -> String {
    eval(src).to_debug_string()
}

fn b(src: &str) -> bool {
    match eval(src) {
        Value::Bool(v) => v,
        v => panic!("expected bool from {src:?}, got {}", v.to_debug_string()),
    }
}

fn n(src: &str) -> f64 {
    match eval(src) {
        Value::Number(v) => v,
        v => panic!("expected number from {src:?}, got {}", v.to_debug_string()),
    }
}

fn err_kind(src: &str) -> JsErrorKind {
    eval_program(src).expect_err("expected an error").kind
}

fn is_syntax_error(kind: &JsErrorKind) -> bool {
    matches!(kind, JsErrorKind::SyntaxError)
}

// ---------------------------------------------------------------------------
// Literals as first-class values
// ---------------------------------------------------------------------------

#[test]
fn regex_literal_test_hit_and_miss() {
    assert!(b("/x/.test('x')"));
    assert!(!b("/x/.test('y')"));
    assert!(b("/abc/.test('xxabcxx')"));
}

#[test]
fn regex_literal_is_an_object_with_tostring() {
    assert_eq!(s("typeof /x/"), "\"object\"");
    assert_eq!(s("String(/x/gi)"), "\"/x/gi\"");
    assert_eq!(s("/x/gi + ''"), "\"/x/gi\"");
    assert_eq!(s("var r = /a/; r.toString()"), "\"/a/\"");
}

#[test]
fn regex_source_and_flags() {
    assert_eq!(s("/abc/.source"), "\"abc\"");
    assert_eq!(s("/abc/gi.source"), "\"abc\"");
    assert_eq!(s("/abc/gi.flags"), "\"gi\"");
    assert_eq!(s("new RegExp('x').source"), "\"x\"");
    assert_eq!(s("new RegExp('x', 'ims').flags"), "\"ims\"");
    assert_eq!(s("new RegExp('').source"), "\"(?:)\"");
}

#[test]
fn regex_empty_pattern_matches_empty_string() {
    assert!(b("/(?:)/.test('')"));
    assert!(b("new RegExp('').test('anything')"));
}

#[test]
fn regex_flag_accessors() {
    assert!(b(
        "/x/gimsu.global && /x/gimsu.ignoreCase && /x/gimsu.multiline"
    ));
    assert!(b("/x/gimsu.dotAll && /x/gimsu.unicode"));
    assert!(!b("/x/.global || /x/.ignoreCase || /x/.multiline"));
    assert!(!b("/x/.dotAll || /x/.unicode"));
}

#[test]
fn regex_instanceof_identity_and_reuse() {
    assert!(b("/x/ instanceof RegExp"));
    assert!(b("new RegExp('x') instanceof RegExp"));
    assert!(b("var r = /x/; r === r"));
    assert!(!b("/x/ === /x/"));
}

// ---------------------------------------------------------------------------
// Pattern subset
// ---------------------------------------------------------------------------

#[test]
fn regex_literal_anchors() {
    assert!(b("/^abc$/.test('abc')"));
    assert!(!b("/^abc$/.test('xabc')"));
    assert!(!b("/^abc$/.test('abcx')"));
    // Without `m`, `^` and `$` refer to the whole input.
    assert!(!b("/^b/.test('a\\nb')"));
}

#[test]
fn regex_multiline_anchor_flag() {
    assert!(b("/^b/m.test('a\\nb')"));
    assert!(b("/a$/m.test('a\\nb')"));
    assert!(!b("/^b/.test('a\\nb')"));
}

#[test]
fn regex_dot_and_dotall_flag() {
    assert!(!b("/a.b/.test('a\\nb')"));
    assert!(b("/a.b/s.test('a\\nb')"));
    assert!(b("/a.b/.test('aXb')"));
}

#[test]
fn regex_ignore_case_flag() {
    assert!(b("/abc/i.test('xxAbCxx')"));
    assert!(!b("/abc/.test('xxAbCxx')"));
    assert!(b("/[a-z]+/i.test('ABC')"));
}

#[test]
fn regex_quantifiers() {
    assert!(b("/ab*c/.test('ac')"));
    assert!(b("/ab*c/.test('abbbc')"));
    assert!(!b("/ab+c/.test('ac')"));
    assert!(b("/ab?c/.test('abc')"));
    assert!(b("/ab?c/.test('ac')"));
    assert!(b("/a{2,3}/.test('aaa')"));
    assert!(!b("/a{2,3}/.test('a')"));
    assert!(b("/a{2}/.test('aa')"));
    assert!(b("/a{2,}/.test('aaaa')"));
}

#[test]
fn regex_lazy_quantifiers() {
    assert_eq!(s("var m = /a+?/.exec('aaa'); m[0]"), "\"a\"");
    assert_eq!(s("var m = /a+/.exec('aaa'); m[0]"), "\"aaa\"");
}

#[test]
fn regex_alternation() {
    assert!(b("/cat|dog/.test('xxdogxx')"));
    assert!(b("/^(cat|dog)$/.test('cat')"));
    assert!(!b("/^(cat|dog)$/.test('bird')"));
}

#[test]
fn regex_character_classes_and_ranges() {
    assert!(b("/[a-c]+/.test('abcba')"));
    assert!(!b("/[a-c]+/.test('xyz')"));
    assert!(b("/[^0-9]+/.test('abc')"));
    assert!(!b("/[^0-9]+/.test('123')"));
    assert!(b("/[.]/.test('.')"));
    assert!(!b("/[.]/.test('x')"));
}

#[test]
fn regex_escape_classes() {
    assert!(b("/\\d{3}/.test('a123')"));
    assert!(!b("/\\d{3}/.test('a12')"));
    assert!(b("/\\D+/.test('abc')"));
    assert!(b("/\\w+/.test('a_9')"));
    assert!(b("/\\s/.test('a b')"));
    assert!(b("/\\S/.test('a')"));
    assert!(b("/a\\.b/.test('a.b')"));
    assert!(!b("/a\\.b/.test('axb')"));
    assert!(b("/\\x41/.test('A')"));
    assert!(b("/\\u0041/.test('A')"));
    assert!(b("/\\u{41}/u.test('A')"));
}

#[test]
fn regex_word_boundaries() {
    assert!(b("/\\bword\\b/.test('a word here')"));
    assert!(!b("/\\bword\\b/.test('swordfish')"));
    assert!(b("/\\Bword/.test('sword')"));
}

#[test]
fn regex_backreferences() {
    assert!(b("/(ab)\\1/.test('abab')"));
    assert!(!b("/(ab)\\1/.test('abxy')"));
    assert!(b("/([a-z])\\1/.test('cc')"));
    assert_eq!(s("var m = /(ab)\\1/.exec('abab'); m[1]"), "\"ab\"");
}

#[test]
fn regex_noncapturing_groups_do_not_shift_captures() {
    assert_eq!(s("var m = /(?:ab)(c)/.exec('abc'); m[1]"), "\"c\"");
    assert_eq!(s("var m = /(a)(?:b)(c)/.exec('abc'); m[2]"), "\"c\"");
}

// ---------------------------------------------------------------------------
// exec() result shape
// ---------------------------------------------------------------------------

#[test]
fn regex_exec_returns_array_like_with_index_and_groups() {
    assert_eq!(s("var m = /a(b)(c)/.exec('xabcx'); m[0]"), "\"abc\"");
    assert_eq!(s("var m = /a(b)(c)/.exec('xabcx'); m[1]"), "\"b\"");
    assert_eq!(s("var m = /a(b)(c)/.exec('xabcx'); m[2]"), "\"c\"");
    assert_eq!(n("var m = /a(b)(c)/.exec('xabcx'); m.index"), 1.0);
    assert_eq!(n("var m = /a(b)(c)/.exec('xabcx'); m.length"), 3.0);
    assert_eq!(s("var m = /a(b)(c)/.exec('xabcx'); m.input"), "\"xabcx\"");
    assert_eq!(
        s("var m = /a(b)(c)/.exec('xabcx'); m"),
        "[\"abc\", \"b\", \"c\"]"
    );
    assert_eq!(s("var m = /a(b)(c)/.exec('xabcx'); m.groups"), "undefined");
}

#[test]
fn regex_exec_unmatched_group_is_undefined() {
    assert_eq!(s("var m = /(a)|(b)/.exec('a'); m[1]"), "\"a\"");
    assert_eq!(s("var m = /(a)|(b)/.exec('a'); m[2]"), "undefined");
}

#[test]
fn regex_exec_failure_returns_null_and_resets_lastindex() {
    assert_eq!(s("/x/.exec('y')"), "null");
    assert!(!b("/x/.exec('y') === undefined"));
    assert_eq!(
        n("var r = /a/g; r.exec('a'); r.exec('x'); r.lastIndex"),
        0.0
    );
}

// ---------------------------------------------------------------------------
// Global flag and lastIndex
// ---------------------------------------------------------------------------

#[test]
fn regex_global_lastindex_advances_per_exec() {
    assert_eq!(n("var r = /a/g; r.exec('aba'); r.lastIndex"), 1.0);
    assert_eq!(
        n("var r = /a/g; r.exec('aba'); r.exec('aba'); r.lastIndex"),
        3.0
    );
    assert_eq!(
        s("var r = /a/g; r.exec('aba'); r.exec('aba'); r.exec('aba')"),
        "null"
    );
}

#[test]
fn regex_global_test_updates_lastindex() {
    assert_eq!(n("var r = /a/g; r.test('a'); r.lastIndex"), 1.0);
    assert!(!b("var r = /a/g; r.test('a'); r.test('a')"));
}

#[test]
fn regex_nonglobal_leaves_lastindex_at_zero() {
    assert_eq!(n("var r = /a/; r.exec('aaa'); r.lastIndex"), 0.0);
    assert_eq!(n("var r = /a/; r.test('aaa'); r.lastIndex"), 0.0);
}

#[test]
fn regex_global_zero_width_match_advances_lastindex() {
    assert_eq!(n("var r = /a*/g; r.exec('bb'); r.lastIndex"), 1.0);
    assert_eq!(
        n("var r = /a*/g; r.exec('bb'); r.exec('bb'); r.lastIndex"),
        2.0
    );
    assert_eq!(
        n("var r = /a*/g; r.exec('bb'); r.exec('bb'); r.exec('bb').index"),
        2.0
    );
    assert_eq!(
        n("var r = /a*/g; r.exec('bb'); r.exec('bb'); r.exec('bb'); r.lastIndex"),
        0.0
    );
}

#[test]
fn regex_lastindex_is_writable() {
    assert_eq!(n("var r = /a/g; r.lastIndex = 2; r.lastIndex"), 2.0);
    assert_eq!(
        n("var r = /a/g; r.lastIndex = 2; r.exec('aaaa').index"),
        2.0
    );
    assert_eq!(n("var r = /a/g; r.lastIndex = NaN; r.lastIndex"), 0.0);
}

// ---------------------------------------------------------------------------
// RegExp constructor
// ---------------------------------------------------------------------------

#[test]
fn regexp_constructor_call_and_new_are_equivalent() {
    assert!(b("RegExp('x').test('x')"));
    assert!(b("new RegExp('x').test('x')"));
    assert_eq!(s("RegExp('x').source"), "\"x\"");
    assert_eq!(s("RegExp('x').flags"), "\"\"");
    assert_eq!(s("new RegExp('x', 'gi').flags"), "\"gi\"");
}

#[test]
fn regexp_constructor_from_pattern_and_flags() {
    assert!(b("var r = new RegExp('a+', 'i'); r.test('xxAAAxx')"));
    assert_eq!(
        s("var r = new RegExp(/abc/, 'gi'); r.source + ':' + r.flags"),
        "\"abc:gi\""
    );
    assert_eq!(s("new RegExp(/abc/).flags"), "\"\"");
    assert_eq!(s("new RegExp().source"), "\"(?:)\"");
}

#[test]
fn regexp_constructor_updates_global_semantics() {
    assert_eq!(
        n("var r = new RegExp('a', 'g'); r.exec('a'); r.lastIndex"),
        1.0
    );
    assert_eq!(
        s("var r = new RegExp('a', 'g'); r.exec('a'); r.exec('a')"),
        "null"
    );
}

// ---------------------------------------------------------------------------
// Errors and harness-relevant parsing
// ---------------------------------------------------------------------------

#[test]
fn invalid_regex_patterns_throw_syntax_error() {
    assert!(is_syntax_error(&err_kind("/( /")));
    assert!(is_syntax_error(&err_kind("/a{3,2}/")));
    assert!(is_syntax_error(&err_kind("/*a/")));
    assert!(is_syntax_error(&err_kind("new RegExp('(')")));
    assert!(is_syntax_error(&err_kind("RegExp('a{3,2}')")));
}

#[test]
fn invalid_regex_flags_throw_syntax_error() {
    assert!(is_syntax_error(&err_kind("/x/gg")));
    assert!(is_syntax_error(&err_kind("/x/q")));
    assert!(is_syntax_error(&err_kind("new RegExp('x', 'zz')")));
}

#[test]
fn regex_method_rejects_non_regexp_receiver() {
    assert!(matches!(
        err_kind("var t = /x/.test; t('x')"),
        JsErrorKind::TypeError
    ));
    assert!(matches!(
        err_kind("var e = /x/.exec; e('x')"),
        JsErrorKind::TypeError
    ));
}

#[test]
fn syntax_error_from_regex_is_catchable() {
    assert_eq!(
        s("var out = ''; try { new RegExp('('); } catch (e) { out = e.name; } out"),
        "\"SyntaxError\""
    );
}

#[test]
fn regex_vs_division_goal_regression() {
    // Genuine expression-start `/` is a regex literal.
    assert!(b("/x/.test('x')"));
    // A `/` that can continue the previous expression stays division.
    assert_eq!(n("var a = 10; var b = a/2/5; b"), 1.0);
    assert_eq!(n("(6)/3"), 2.0);
    // ASI after `return` resets the lexical goal to regexp; the function is
    // never called, so this must still complete normally.
    assert_eq!(s("function f() { return\n/2/.test('2'); }\n3"), "3");
    // But a newline after `var a = 1` does NOT insert a semicolon: the `/`
    // continues the initializer as division, so the program is a SyntaxError.
    assert!(matches!(
        err_kind("var a = 1\n/2/.test('2')"),
        JsErrorKind::SyntaxError
    ));
}
