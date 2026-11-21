//! Ground-truth sanity checks for the engine behaviours the c69-c76 oracle
//! depends on. These are real assertions (no printing): if the engine changes
//! one of these results, this file fails next to the conformance slice so the
//! divergence is visible instead of silently absorbed into an oracle update.

use gudea_javascript::eval_program;

fn debug(source: &str) -> String {
    match eval_program(source) {
        Ok(v) => v.to_debug_string(),
        Err(e) => format!("ERROR:{:?}", e.kind),
    }
}

#[test]
fn oracle_ground_truth_precedence_and_coercion() {
    assert_eq!(debug("1 + 2 * 3"), "7");
    assert_eq!(debug("2 ** 3 ** 2"), "512");
    assert_eq!(debug("20 / 4 / 2"), "2.5");
    assert_eq!(debug("'1' + 2 + 3"), "\"123\"");
    assert_eq!(debug("1 == '1'"), "true");
    assert_eq!(debug("1 === '1'"), "false");
    assert_eq!(debug("'2' < '10'"), "false");
    assert_eq!(debug("typeof null"), "\"object\"");
    assert_eq!(debug("0/0"), "NaN");
}

#[test]
fn oracle_ground_truth_closures_and_this() {
    assert_eq!(
        debug("function mk(){var n=0; return function(){return ++n;};} var c=mk(); c()+c()"),
        "3"
    );
    assert_eq!(
        debug("var fs=[]; for(let i=0;i<3;i++){ fs.push(()=>i); } fs[0]()"),
        "0"
    );
    assert_eq!(
        debug("var o={x:7, f:function(){return (()=>this.x)();}}; o.f()"),
        "7"
    );
    // Spec: sloppy plain calls bind `this` to the global object.
    assert_eq!(
        debug("function f(){return this;} f() === undefined"),
        "false"
    );
}

#[test]
fn oracle_ground_truth_builtins() {
    assert_eq!(
        debug("[1,2,3,4,5].filter(x=>x%2===0).map(x=>x*10).reduce((a,b)=>a+b,0)"),
        "60"
    );
    assert_eq!(debug("'abcdef'.substring(2,5)"), "\"cde\"");
    assert_eq!(debug("[] + {}"), "\"[object Object]\"");
    // Spec: out-of-range charAt returns the empty string.
    assert_eq!(debug("'abc'.charAt(-1)"), "\"\"");
}

#[test]
fn oracle_ground_truth_destructuring_classes_templates() {
    assert_eq!(debug("var [a,...r]=[1,2,3]; r.join(',')"), "\"2,3\"");
    assert_eq!(debug("var {a:[b]}={a:[6]}; b"), "6");
    assert_eq!(
        debug("class A{constructor(x){this.x=x;}} class B extends A{constructor(x){super(x+1);}} new B(4).x"),
        "5"
    );
    assert_eq!(debug("`x${`y${2}`}`"), "\"xy2\"");
    assert_eq!(
        debug("function t(s){return s.raw[0];} t`a\\nb`"),
        "\"a\\\\nb\""
    );
}

#[test]
fn oracle_ground_truth_errors_asi_and_regex() {
    assert_eq!(debug("try{zzz;}catch(e){e.name}"), "\"ReferenceError\"");
    assert_eq!(debug("try{throw 42;}catch(e){e}"), "42");
    assert_eq!(debug("new SyntaxError('s').name"), "\"SyntaxError\"");
    assert_eq!(debug("var x = 4/2/2; x"), "1");
    assert_eq!(debug("function f(){ return\n1; }\nf()"), "undefined");
    // Spec: a leading `/` at expression start is a RegExp literal, and the
    // first-party matcher makes `test` return a real boolean.
    assert_eq!(debug("/x/.test('x')"), "true");
    assert_eq!(debug("/x/.test('y')"), "false");
    // A `/` that can continue the previous initializer stays division, so
    // this program remains a SyntaxError (the parser's division goal is kept).
    assert_eq!(debug("var a = 1\n/2/.test('2')"), "ERROR:SyntaxError");
}
