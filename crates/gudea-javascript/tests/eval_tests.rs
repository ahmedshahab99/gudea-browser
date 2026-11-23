//! Real-evaluation tests for the GUDEA JavaScript interpreter.
//!
//! Every assertion runs [`eval_program`] on real source text and checks the
//! real evaluation result (or the real error). Results in this file come
//! only from actual `cargo test` runs — nothing here is mocked.

use gudea_javascript::{eval_program, JsErrorKind, Value};

fn eval(src: &str) -> Value {
    eval_program(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

/// Debug-rendered result (strings come back quoted).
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

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

#[test]
fn arithmetic_and_precedence() {
    assert_eq!(n("3 + 2 * 4"), 11.0);
    assert_eq!(n("(3 + 2) * 4"), 20.0);
    assert_eq!(n("2 ** 3 ** 2"), 512.0); // right-associative
    assert_eq!(n("7 / 2"), 3.5);
    assert_eq!(n("7 % 3"), 1.0);
    assert_eq!(n("-3 + 5"), 2.0);
    assert_eq!(n("10 - 2 - 3"), 5.0); // left-associative
    assert_eq!(n("2 * 3 + 4 * 5"), 26.0);
    assert_eq!(n("8 / 2"), 4.0);
    assert_eq!(n("-(2 + 3) * 2"), -10.0);
}

#[test]
fn string_concat_versus_numeric_add() {
    assert_eq!(s("'3' + 4"), "\"34\"");
    assert_eq!(n("3 + 4"), 7.0);
    assert_eq!(s("'a' + 'b'"), "\"ab\"");
    assert_eq!(s("1 + 2 + 'x'"), "\"3x\"");
    assert_eq!(s("'x' + 1 + 2"), "\"x12\"");
    assert_eq!(n("'5' * '2'"), 10.0);
    assert_eq!(n("true + 1"), 2.0);
    assert_eq!(n("null + 1"), 1.0);
    assert_eq!(s("undefined + 1"), "NaN");
    assert_eq!(s("'a' + null"), "\"anull\"");
}

#[test]
fn number_formatting() {
    assert_eq!(s("1 / 0"), "Infinity");
    assert_eq!(s("-1 / 0"), "-Infinity");
    assert_eq!(s("0 / 0"), "NaN");
    assert_eq!(s("3.5 + 0.5"), "4");
    assert_eq!(n("-0 + 0"), 0.0);
}

#[test]
fn abstract_and_strict_equality() {
    assert!(b("1 == '1'"));
    assert!(!b("1 === '1'"));
    assert!(b("null == undefined"));
    assert!(!b("null === undefined"));
    assert!(!b("NaN == NaN"));
    assert!(!b("NaN === NaN"));
    assert!(b("NaN !== NaN"));
    assert!(b("'1' == true"));
    assert!(b("0 == false"));
    assert!(b("'' == 0"));
    assert!(!b("'abc' == 'abd'"));
    assert!(!b("({}) == ({})")); // distinct objects
    assert!(b("var o = {}; o === o"));
}

#[test]
fn comparison_coercion() {
    assert!(b("'a' < 'b'"));
    assert!(b("'10' < '9'")); // both strings: string compare
    assert!(!b("10 < '9'")); // mixed: numeric compare
    assert!(b("2 < '10'"));
    assert!(b("2 <= 2"));
    assert!(!b("3 >= 4"));
    assert!(!b("NaN < 1"));
    assert!(!b("NaN >= 1"));
}

#[test]
fn bitwise_and_shifts() {
    assert_eq!(n("6 & 3"), 2.0);
    assert_eq!(n("6 | 3"), 7.0);
    assert_eq!(n("6 ^ 3"), 5.0);
    assert_eq!(n("~5"), -6.0);
    assert_eq!(n("1 << 4"), 16.0);
    assert_eq!(n("256 >> 4"), 16.0);
    assert_eq!(n("-1 >>> 28"), 15.0);
    assert_eq!(n("5.9 | 0"), 5.0);
    assert_eq!(n("(-8) >> 1"), -4.0);
}

#[test]
fn logical_operators_return_values() {
    assert_eq!(s("0 || 'fallback'"), "\"fallback\"");
    assert_eq!(n("'x' && 42"), 42.0);
    assert_eq!(s("null ?? 'd'"), "\"d\"");
    assert_eq!(n("0 ?? 'd'"), 0.0);
    assert_eq!(n("var t = 0; false && (t = 5); t"), 0.0); // short-circuit
    assert_eq!(n("var u = 0; true || (u = 5); u"), 0.0);
}

#[test]
fn conditional_comma_and_assignment_expressions() {
    assert_eq!(n("true ? 1 : 2"), 1.0);
    assert_eq!(n("false ? 1 : 2"), 2.0);
    assert_eq!(n("var x = 1; (x = 2, x + 1)"), 3.0);
    assert_eq!(n("var a = 0; (a = 5) + 1"), 6.0);
}

#[test]
fn compound_assignment() {
    assert_eq!(n("var a = 5; a += 3; a *= 2; a -= 4; a /= 3; a"), 4.0);
    assert_eq!(n("var z = 2; z **= 3; z"), 8.0);
    assert_eq!(s("var s2 = 'a'; s2 += 'b'; s2"), "\"ab\"");
    assert_eq!(n("var m = 0; m ||= 5; m"), 5.0);
    assert_eq!(n("var q = 3; q &&= 7; q"), 7.0);
    assert_eq!(n("var c = 5; c ??= 9; c"), 5.0);
    assert_eq!(n("var p2 = 16; p2 >>= 2; p2"), 4.0);
}

#[test]
fn update_expressions() {
    assert_eq!(
        n("var i = 5; var j = i++; var k = ++i; j * 100 + k * 10 + i"),
        577.0
    );
    assert_eq!(n("var d = 3; d--; d"), 2.0);
    assert_eq!(n("var o = { v: 7 }; o.v++; o.v"), 8.0);
}

#[test]
fn typeof_results() {
    assert_eq!(s("typeof undefined"), "\"undefined\"");
    assert_eq!(s("typeof null"), "\"object\"");
    assert_eq!(s("typeof 42"), "\"number\"");
    assert_eq!(s("typeof 'x'"), "\"string\"");
    assert_eq!(s("typeof true"), "\"boolean\"");
    assert_eq!(s("typeof nosuchthing"), "\"undefined\""); // no throw
    assert_eq!(s("typeof (function() {})"), "\"function\"");
    assert_eq!(s("typeof {}"), "\"object\"");
    assert_eq!(s("typeof []"), "\"object\"");
}

#[test]
fn unary_operators() {
    assert!(b("!0"));
    assert!(!b("!1"));
    assert_eq!(n("-'3'"), -3.0);
    assert_eq!(n("+'3.5'"), 3.5);
    assert_eq!(s("void 0"), "undefined");
    assert_eq!(n("var v = 1; void (v = 5); v"), 5.0);
}

#[test]
fn template_literals() {
    assert_eq!(s("`a${1 + 2}b`"), "\"a3b\"");
    assert_eq!(s("`${1}${2}`"), "\"12\"");
    assert_eq!(s("`no subs`"), "\"no subs\"");
    assert_eq!(s("`outer ${`inner ${1}`}`"), "\"outer inner 1\"");
    assert_eq!(
        s("`${null}-${undefined}-${true}`"),
        "\"null-undefined-true\""
    );
    assert_eq!(s("var x = 3; `${x * 2}`"), "\"6\"");
}

// ---------------------------------------------------------------------------
// Statements and control flow
// ---------------------------------------------------------------------------

#[test]
fn loops_while_do_while_for() {
    assert_eq!(
        n("var t = 0; var i = 1; while (i <= 5) { t = t + i; i = i + 1; } t"),
        15.0
    );
    assert_eq!(n("var x = 0; do { x = x + 1; } while (false); x"), 1.0);
    assert_eq!(n("var t = 0; for (var i = 0; i < 5; i = i + 1) { if (i === 2) { continue; } t = t + 1; } t"), 4.0);
    assert_eq!(
        n("var i = 0; while (true) { i = i + 1; if (i > 3) { break; } } i"),
        4.0
    );
}

#[test]
fn let_per_iteration_capture_in_classic_for() {
    // Each closure must capture its own iteration's `i`.
    let src = "
        var fns = [];
        var j = 0;
        for (let i = 0; i < 3; i = i + 1) { fns[j] = function() { return i; }; j = j + 1; }
        fns[0]() * 100 + fns[1]() * 10 + fns[2]()
    ";
    assert_eq!(n(src), 12.0); // 0,1,2 — NOT 222
                              // Contrast: `var` is one shared binding.
    let src2 = "
        var fns = [];
        var j = 0;
        for (var i = 0; i < 3; i = i + 1) { fns[j] = function() { return i; }; j = j + 1; }
        fns[0]() * 100 + fns[1]() * 10 + fns[2]()
    ";
    assert_eq!(n(src2), 333.0); // all closures share the final i = 3
}

#[test]
fn for_in_and_for_of() {
    assert_eq!(
        s("var o = { a: 1, b: 2, 3: 'c' }; var r = ''; for (var k in o) { r = r + k + ','; } r"),
        "\"3,a,b,\""
    );
    assert_eq!(
        n("var total = 0; for (var v of [1, 2, 3, 4]) { total = total + v; } total"),
        10.0
    );
    assert_eq!(
        s("var cs = ''; for (var ch of 'abc') { cs = cs + ch + '-'; } cs"),
        "\"a-b-c-\""
    );
    assert_eq!(
        n("var s2 = 0; for (var [p1, p2] of [[1, 2], [3, 4]]) { s2 = s2 + p1 * 10 + p2; } s2"),
        46.0
    );
}

#[test]
fn switch_fall_through() {
    let src = "
        var r = '';
        switch (2) { case 1: r = r + '1'; case 2: r = r + '2'; case 3: r = r + '3'; break; case 4: r = r + '4'; }
        r
    ";
    assert_eq!(s(src), "\"23\"");
    // default participates in fall-through
    assert_eq!(
        s("var r = ''; switch (9) { case 1: r = r + '1'; default: r = r + 'D'; case 2: r = r + '2'; } r"),
        "\"D2\""
    );
    // no match, no default: nothing runs
    assert_eq!(
        s("var r = 'keep'; switch (9) { case 1: r = 'x'; } r"),
        "\"keep\""
    );
    // strict comparison in case tests
    assert_eq!(
        s("var r = ''; switch ('1') { case 1: r = 'num'; case '1': r = 'str'; } r"),
        "\"str\""
    );
}

#[test]
fn labeled_break_and_continue() {
    let src = "
        var out = 0;
        outer: for (var i = 0; i < 3; i = i + 1) {
            for (var j = 0; j < 3; j = j + 1) {
                if (j === 2) { continue outer; }
                if (i === 2) { break outer; }
                out = out + 1;
            }
        }
        out
    ";
    assert_eq!(n(src), 4.0);
    assert_eq!(n("var r = 0; done: { r = 1; break done; r = 2; } r"), 1.0);
}

// ---------------------------------------------------------------------------
// Functions, closures, scopes
// ---------------------------------------------------------------------------

#[test]
fn closure_counter_factory() {
    let src = "
        function makeCounter() { let count = 0; return function() { count = count + 1; return count; }; }
        var c1 = makeCounter();
        var c2 = makeCounter();
        c1(); c1(); c1(); c2();
        var a = c1(); var b = c2();
        a * 10 + b
    ";
    assert_eq!(n(src), 42.0); // c1 has run 4 times, c2 twice
}

#[test]
fn recursion_fib() {
    let src = "
        function fib(n) { if (n < 2) { return n; } return fib(n - 1) + fib(n - 2); }
        fib(10)
    ";
    assert_eq!(n(src), 55.0);
    assert_eq!(
        n("function fact(n) { if (n <= 1) { return 1; } return n * fact(n - 1); } fact(6)"),
        720.0
    );
}

#[test]
fn function_hoisting_and_mutual_recursion() {
    let src = "
        function isEven(n) { if (n === 0) { return true; } return isOdd(n - 1); }
        function isOdd(n) { if (n === 0) { return false; } return isEven(n - 1); }
        isEven(10) && !isOdd(10)
    ";
    assert!(b(src));
    // function declarations are callable before their textual position
    assert_eq!(n("f(); function f() { return 7; }"), 7.0);
}

#[test]
fn scoping_var_let_const() {
    assert_eq!(
        n("var x = 1; function f() { var x = 2; return x; } f() + x"),
        3.0
    );
    assert_eq!(
        s("function f() { return typeof hoisted; var hoisted = 1; } f()"),
        "\"undefined\""
    );
    assert_eq!(n("function f() { ig = 7; } f(); ig"), 7.0); // implicit global
    assert_eq!(n("let v = 1; { let v = 2; } v"), 1.0); // block scoping
}

#[test]
fn closures_over_parameters_and_arrows() {
    assert_eq!(n("function adder(n) { return function(x) { return x + n; }; } var add5 = adder(5); add5(10)"), 15.0);
    assert_eq!(n("var sq = x => x * x; sq(7)"), 49.0);
    assert_eq!(n("var sub = (a, b) => a - b; sub(10, 3)"), 7.0);
    assert_eq!(n("var make = () => () => 99; make()()"), 99.0);
    // arrows capture `this` lexically
    assert_eq!(n("var obj = { v: 10, getV: function() { var f = () => this.v; return f(); } }; obj.getV()"), 10.0);
}

#[test]
fn this_binding_and_arguments() {
    assert_eq!(
        n("var o2 = { x: 5, getX: function() { return this.x; } }; o2.getX()"),
        5.0
    );
    assert_eq!(
        n("function f(a) { return arguments[1] * 10 + a; } f(1, 2)"),
        21.0
    );
    assert_eq!(
        n("function g() { return arguments.length; } g(1, 2, 3)"),
        3.0
    );
}

#[test]
fn destructuring_declarations_and_assignment() {
    assert_eq!(n("var [a, b] = [1, 2]; a * 10 + b"), 12.0);
    assert_eq!(n("var { x: p, y: q } = { x: 1, y: 2 }; p * 10 + q"), 12.0);
    assert_eq!(n("var [m, , r] = [5, 6, 7]; m * 10 + r"), 57.0);
    assert_eq!(n("var { x: u = 9, z: w = 8 } = {}; u * 10 + w"), 98.0); // defaults
    assert_eq!(n("var t = 0; var rest = null; [t, ...rest] = [1, 2, 3, 4]; t + rest[0] + rest[1] + rest.length"), 9.0);
    assert_eq!(
        n("var a2 = 1; var b2 = 2; [a2, b2] = [b2, a2]; a2 * 10 + b2"),
        21.0
    ); // swap
    assert_eq!(n("var d = 0; [d = 42] = [undefined]; d"), 42.0);
    assert_eq!(n("var { a: nested } = { a: { a: 3 } }; nested.a"), 3.0);
}

#[test]
fn spread_in_arrays_and_calls() {
    assert_eq!(
        n("function sum3(a, b, c) { return a + b + c; } var arr = [1, 2, 3]; sum3(...arr)"),
        6.0
    );
    assert_eq!(
        n("function sum3(a, b, c) { return a + b + c; } var arr = [1, 2, 3]; sum3(0, ...arr)"),
        3.0
    );
    assert_eq!(
        n("var arr = [1, 2, 3]; var arr2 = [...arr, 4]; arr2[3] + arr2.length"),
        8.0
    );
    assert_eq!(s("var sp = [...'ab']; sp[0] + sp[1]"), "\"ab\"");
    assert_eq!(n("var o = { ...{ a: 1 }, b: 2 }; o.a + o.b"), 3.0);
}

// ---------------------------------------------------------------------------
// Objects, prototypes, properties
// ---------------------------------------------------------------------------

#[test]
fn properties_and_prototype_lookup() {
    assert!(b("var proto = { greet: 'hi' }; var obj = { __proto__: proto, own: 1 }; obj.greet === 'hi' && obj.own === 1 && obj.__proto__ === proto"));
    assert!(b("var proto = { greet: 'hi' }; var obj = { __proto__: proto }; obj.greet = 'yo'; obj.greet === 'yo' && proto.greet === 'hi'"));
    assert!(b("var o = { k: 1 }; delete o.k && o.k === undefined"));
    assert_eq!(
        n("var arr = [1, 2, 3]; arr[0] = 9; arr[0] * 10 + arr.length"),
        93.0
    );
    assert_eq!(s("'abc'.length + 'abc'[1]"), "\"3b\"");
    assert!(b("var base = { a: 1 }; var child = { __proto__: base }; child.a === 1 && !('a' in child) === false"));
}

#[test]
fn getters_and_setters_in_object_literals() {
    let src = "
        var obj = {
            _v: 1,
            get v() { return this._v * 10; },
            set v(x) { this._v = x; }
        };
        obj.v = 3;
        obj.v
    ";
    assert_eq!(n(src), 30.0);
}

#[test]
fn object_methods_and_new_constructors() {
    let src = "
        function Point(x, y) { this.x = x; this.y = y; }
        Point.prototype.sum = function() { return this.x + this.y; };
        var pt = new Point(3, 4);
        pt.x * 100 + pt.y * 10 + pt.sum()
    ";
    assert_eq!(n(src), 347.0);
    assert!(b("function P() {} var p = new P(); p instanceof P"));
    assert_eq!(
        s("function C() { this.nt = typeof new.target; } var c = new C(); c.nt"),
        "\"function\""
    );
    assert_eq!(
        n("function Ret() { return { overridden: 1 }; } var r = new Ret(); r.overridden"),
        1.0
    );
}

#[test]
fn class_basics_and_extends() {
    let src = "
        class Animal {
            constructor(name) { this.name = name; }
            speak() { return this.name + ' makes a sound'; }
        }
        class Dog extends Animal {
            constructor(name) { super(name); this.kind = 'dog'; }
            speak() { return this.name + ' barks'; }
            wag() { return super.speak() + ' (wag)'; }
        }
        var d = new Dog('Rex');
        d.speak() + '/' + d.kind + '/' + d.wag()
    ";
    assert_eq!(s(src), "\"Rex barks/dog/Rex makes a sound (wag)\"");
    assert!(b(
        "class A {} class B extends A {} var x = new B(); x instanceof A && x instanceof B"
    ));
    assert_eq!(n("class K { static hi() { return 7; } } K.hi()"), 7.0);
    assert_eq!(
        s("class G { greet() { return 'hi'; } } new G().greet()"),
        "\"hi\""
    );
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[test]
fn try_catch_finally_ordering() {
    assert_eq!(s("var log = ''; function t1() { try { log = log + 't'; throw 'x'; } catch (e) { log = log + 'c'; } finally { log = log + 'f'; } } t1(); log"), "\"tcf\"");
    // finally overriding a pending return
    assert_eq!(
        n("function t2() { try { return 1; } finally { return 2; } } t2()"),
        2.0
    );
    // finally overriding a pending throw
    assert_eq!(
        n("function t3() { try { throw 'a'; } finally { return 5; } } t3()"),
        5.0
    );
    // normal finally lets the throw propagate
    assert_eq!(s("var r = 'none'; function t4() { try { throw 'boom'; } finally { var z = 1; } } try { t4(); } catch (e) { r = e; } r"), "\"boom\"");
    // break in finally overrides a return
    assert_eq!(n("function t5() { var r = 0; while (true) { try { return 1; } finally { r = 9; break; } } return r; } t5()"), 9.0);
}

#[test]
fn throw_any_value() {
    assert_eq!(
        n("var out = 0; try { throw { code: 7 }; } catch (e) { out = e.code * 10; } out"),
        70.0
    );
    assert_eq!(
        n("var out = 0; try { throw [1, 2]; } catch (e) { out = e[1]; } out"),
        2.0
    );
    assert_eq!(
        s("var r = ''; try { throw 'boom'; } catch (e) { r = e; } r"),
        "\"boom\""
    );
    assert_eq!(
        n("var out = 0; try { throw 41; } catch (e) { out = e + 1; } out"),
        42.0
    );
}

#[test]
fn runtime_error_kinds_and_locations() {
    // const reassignment -> TypeError
    let e = eval_program("const x = 1;\nx = 2;").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::TypeError),
        "kind = {:?}",
        e.kind
    );
    // TDZ -> ReferenceError
    let e = eval_program("let y = y;").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::ReferenceError),
        "kind = {:?}",
        e.kind
    );
    // unbound read -> ReferenceError with line/column
    let e = eval_program("\n\n1 +\nnope;").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::ReferenceError),
        "kind = {:?}",
        e.kind
    );
    assert_eq!(e.line, 4);
    assert_eq!(e.column, 1);
    assert!(e.message.contains("nope"));
    // property access on null/undefined -> TypeError
    let e = eval_program("null.x;").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::TypeError),
        "kind = {:?}",
        e.kind
    );
}

#[test]
fn engine_errors_are_catchable_but_limitations_are_not() {
    // TypeError/ReferenceError are catchable as error objects
    assert_eq!(
        s("var r = 'ok'; try { null.x; } catch (e) { r = 'caught'; } r"),
        "\"caught\""
    );
    assert_eq!(
        s("var nm = ''; try { undefined.x; } catch (e) { nm = e.name; } nm"),
        "\"TypeError\""
    );
    // engine limitation (`with`) must NOT be swallowable by catch
    // (generators are supported now, so use a still-unsupported feature)
    let e = eval_program("try { with ({}) {} } catch (e) { var swallowed = 1; }").unwrap_err();
    assert!(
        matches!(e.kind, JsErrorKind::Internal),
        "kind = {:?}",
        e.kind
    );
}

// ---------------------------------------------------------------------------
// test262-style conformance fixes (c70/c71/c75)
// ---------------------------------------------------------------------------

#[test]
fn sloppy_plain_call_binds_global_this() {
    // A plain call passes the global object as `this`, so `this` is not
    // `undefined` in sloppy code. Identity is stable across separate calls.
    assert!(!b("function f() { return this; } f() === undefined"));
    assert!(b("function f() { return this; } f() === f()"));
    // Method calls still receive the receiver, not the global object.
    assert!(b(
        "function f() { return this; } var o = { f: f }; o.f() === o"
    ));
    assert!(b(
        "function f() { return this; } var o = { f: f }; o.f() !== f()"
    ));
    // Arrow functions keep their lexically captured `this`.
    assert_eq!(
        n("var o = { v: 3, f: function() { return (() => this.v)(); } }; o.f()"),
        3.0
    );
}

#[test]
fn char_at_clamps_out_of_range_indices() {
    assert_eq!(s("'abc'.charAt(-1)"), "\"\"");
    assert_eq!(s("'abc'.charAt(-99)"), "\"\"");
    assert_eq!(s("'abc'.charAt(0)"), "\"a\"");
    assert_eq!(s("'abc'.charAt(2)"), "\"c\"");
    assert_eq!(s("'abc'.charAt(3)"), "\"\"");
    assert_eq!(s("'abc'.charAt(1/0)"), "\"\"");
    assert_eq!(s("'abc'.charAt(NaN)"), "\"a\"");
    // `slice` still wraps negative indices (it is a different algorithm).
    assert_eq!(s("'abc'.slice(-1)"), "\"c\"");
}

#[test]
fn syntax_error_constructor_is_installed() {
    assert_eq!(s("new SyntaxError('s').name"), "\"SyntaxError\"");
    assert_eq!(s("SyntaxError('s').message"), "\"s\"");
    assert_eq!(
        s("var r = ''; try { throw new SyntaxError('x'); } catch (e) { r = e.name + ':' + e.message; } r"),
        "\"SyntaxError:x\""
    );
}

#[test]
fn error_constructor_objects() {
    assert_eq!(s("var e = new Error('oops'); e.message"), "\"oops\"");
    assert_eq!(s("var e = new Error('oops'); e.name"), "\"Error\"");
    assert_eq!(
        s("try { throw new TypeError('bad'); } catch (err) { err.name + ':' + err.message }"),
        "\"TypeError:bad\""
    );
}

#[test]
fn optional_chaining() {
    assert_eq!(s("var o = null; o?.x"), "undefined");
    assert_eq!(n("var o2 = { x: 1 }; o2?.x"), 1.0);
    assert_eq!(s("var nf = null; nf?.()"), "undefined");
    assert_eq!(s("var o3 = null; o3?.a.b"), "undefined"); // whole chain short-circuits
    assert_eq!(n("var o4 = { a: { b: 5 } }; o4?.a.b"), 5.0);
}

#[test]
fn program_completion_value() {
    assert_eq!(n("1 + 1"), 2.0);
    assert_eq!(n("var x = 5; x * 2"), 10.0);
    assert_eq!(n("5;"), 5.0);
    assert!(matches!(eval_program("var q;").unwrap(), Value::Undefined));
    assert_eq!(n("var t = 0; if (true) { t = 3; } t + 1"), 4.0);
}

#[test]
fn debug_string_shapes() {
    assert_eq!(s("[1, 2, 3]"), "[1, 2, 3]");
    assert_eq!(s("({ a: 1, b: 'x' })"), "{a: 1, b: \"x\"}");
    assert_eq!(s("function named() {} named"), "[Function: named]");
    assert_eq!(s("(function() {})"), "[Function]");
    assert_eq!(s("undefined"), "undefined");
    assert_eq!(s("null"), "null");
    assert_eq!(s("true"), "true");
    assert_eq!(s("[1, , 3]"), "[1, , 3]"); // holes render join-like
}
