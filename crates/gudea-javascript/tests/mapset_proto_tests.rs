//! Behavior tests for the `Map`/`Set` subset and the
//! `Object.create`/`getPrototypeOf`/`setPrototypeOf` statics (slice j).
//!
//! Every assertion runs real JavaScript through `eval_program` (one test
//! via `eval_with_host` to forge a prototype cycle at the Rust level) and
//! checks concrete values or concrete `JsError`s. See `crate::mapset` and
//! the "Object prototype statics" section of `crate::builtins` for the
//! exact subset and documented divergences.

use gudea_javascript::value::JsObject;
use gudea_javascript::{eval_program, eval_with_host, JsErrorKind, Value};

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
// Map core operations
// ---------------------------------------------------------------------------

#[test]
fn map_set_get_has_delete_clear_size() {
    let src = "
        var m = new Map();
        var chained = m.set('a', 1);
        m.set('b', 2);
        (chained === m) && m.get('a') === 1 && m.get('b') === 2 &&
        m.has('a') && !m.has('zzz') && m.get('zzz') === undefined &&
        m.size === 2 && m.delete('a') === true && m.delete('a') === false &&
        m.has('a') === false && m.size === 1
    ";
    assert!(b(src));
    assert_eq!(n("var m = new Map([['x', 1]]); m.clear(); m.size"), 0.0);
    assert!(b("var m = new Map(); m.clear() === undefined"));
}

#[test]
fn map_nan_key_and_signed_zero() {
    // SameValueZero: NaN equals NaN; +0/-0 are the same key.
    assert!(b(
        "var m = new Map(); m.set(NaN, 'nan'); m.get(NaN) === 'nan' && m.has(NaN)"
    ));
    assert_eq!(
        n("var m = new Map(); m.set(NaN, 1); m.set(NaN, 2); m.size"),
        1.0
    );
    assert_eq!(
        n("var m = new Map(); m.set(NaN, 1); m.set(NaN, 2); m.get(NaN)"),
        2.0
    );
    assert!(b("var m = new Map(); m.set(-0, 'neg'); m.get(0) === 'neg' && m.get(-0) === 'neg' && m.size === 1"));
    // -0 is canonicalized to +0 on insertion (spec), so 1/key is +Infinity.
    assert!(b(
        "var m = new Map(); m.set(-0, 'x'); 1 / m.keys().next().value === Infinity"
    ));
    assert!(b("var s = new Set(); s.add(-0); s.has(0) && s.size === 1 && 1 / s.values().next().value === Infinity"));
}

#[test]
fn map_identity_and_typed_keys() {
    let src = "
        var k = { id: 1 };
        var f = function() {};
        var m = new Map();
        m.set(k, 'obj'); m.set(f, 'fn'); m.set(1, 'num'); m.set('1', 'str');
        m.set(true, 'bool'); m.set(null, 'null'); m.set(undefined, 'undef');
        m.get(k) === 'obj' && !m.has({ id: 1 }) && m.get(f) === 'fn' &&
        !m.has(function() {}) && m.get(1) === 'num' && m.get('1') === 'str' &&
        m.get(true) === 'bool' && m.get(null) === 'null' &&
        m.get(undefined) === 'undef' && m.size === 7
    ";
    assert!(b(src));
}

#[test]
fn map_overwrite_keeps_size_and_insertion_order() {
    let src = "
        var m = new Map();
        m.set('a', 1); m.set('b', 2); m.set('a', 3);
        var out = '';
        for (const k of m.keys()) { out += k; }
        m.size === 2 && m.get('a') === 3 && out === 'ab'
    ";
    assert!(b(src));
}

#[test]
fn set_dedup_including_nan_and_zero() {
    let src = "
        var s = new Set();
        var chained = s.add(1).add(2).add(2).add(NaN).add(NaN).add(-0).add(0);
        (chained === s) && s.size === 4 && s.has(1) && s.has(NaN) && s.has(0) &&
        !s.has(3) && s.delete(2) === true && s.delete(2) === false && s.size === 3
    ";
    assert!(b(src));
    let src2 = "
        var o = {};
        var s = new Set([o, o, {}, 'x', 'x']);
        s.size === 3 && s.has(o)
    ";
    assert!(b(src2));
    assert_eq!(n("var s = new Set([1, 2]); s.clear(); s.size"), 0.0);
}

// ---------------------------------------------------------------------------
// Constructors: iterables, `new` requirement, error cases
// ---------------------------------------------------------------------------

#[test]
fn map_constructor_from_iterables() {
    assert_eq!(
        s("var m = new Map([['a', 1], ['b', 2]]); m.size + ':' + m.get('a') + ':' + m.get('b')"),
        "\"2:1:2\""
    );
    // From another Map (copies entries).
    assert!(b(
        "var m = new Map([['a', 1]]); var c = new Map(m); c !== m && c.get('a') === 1 && c.size === 1"
    ));
    // From a generator iterator.
    let gen_src = "
        function* g() { yield ['a', 1]; yield ['b', 2]; }
        var m = new Map(g());
        m.size === 2 && m.get('b') === 2
    ";
    assert!(b(gen_src));
    // Empty forms.
    assert_eq!(n("new Map().size"), 0.0);
    assert_eq!(n("new Map(undefined).size"), 0.0);
    assert_eq!(n("new Map(null).size"), 0.0);
    // From a Set: its values (entry arrays) become the entries.
    assert!(b(
        "var s = new Set(new Map([['a', 1]])); s.size === 1 && [...s][0][1] === 1"
    ));
}

#[test]
fn set_constructor_from_iterables() {
    assert_eq!(n("new Set([1, 2, 2, 3]).size"), 3.0);
    assert_eq!(n("new Set('aba').size"), 2.0);
    assert!(b(
        "var s = new Set('aba'); s.has('a') && s.has('b') && !s.has('c')"
    ));
    let gen_src = "
        function* g() { yield 1; yield 1; yield 2; }
        var s = new Set(g());
        s.size === 2 && s.has(2)
    ";
    assert!(b(gen_src));
    assert_eq!(n("new Set().size"), 0.0);
    assert_eq!(n("new Set(undefined).size"), 0.0);
    assert_eq!(n("new Set(null).size"), 0.0);
}

#[test]
fn map_set_constructor_errors() {
    // Plain call without `new` is a TypeError (spec).
    assert!(matches!(err("Map();").kind, JsErrorKind::TypeError));
    assert!(matches!(err("Set();").kind, JsErrorKind::TypeError));
    assert_eq!(
        s("try { Map(); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
    // Non-iterable arguments.
    assert!(matches!(err("new Map(5);").kind, JsErrorKind::TypeError));
    assert!(matches!(err("new Set({});").kind, JsErrorKind::TypeError));
    // Map entries must be objects.
    assert!(matches!(err("new Map([1]);").kind, JsErrorKind::TypeError));
    assert_eq!(
        s("try { new Map([[1, 2], 3]); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
    // A hole in the entry array iterates as undefined -> not an entry object.
    assert!(matches!(
        err("new Map([['a', 1], ,]);").kind,
        JsErrorKind::TypeError
    ));
    // A string iterates chars, which are not entry objects for Map.
    assert!(matches!(err("new Map('ab');").kind, JsErrorKind::TypeError));
}

#[test]
fn map_set_identity_and_wrong_receivers() {
    assert_eq!(s("typeof Map"), "\"function\"");
    assert_eq!(s("typeof Set"), "\"function\"");
    assert_eq!(s("typeof new Map()"), "\"object\"");
    assert!(b("new Map() instanceof Map"));
    assert!(b("new Set() instanceof Set"));
    assert!(b("!(new Map() instanceof Set)"));
    assert!(b(
        "new Map().constructor === Map && new Set().constructor === Set"
    ));
    // Wrong-receiver method calls are TypeErrors.
    assert_eq!(
        s("var g = new Map().get; try { g('k'); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
    assert_eq!(
        s("try { Map.prototype.size; 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
    assert_eq!(
        s("try { Set.prototype.add.call({}, 1); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
    // Extracted method re-bound with .call works.
    assert_eq!(
        s("var m = new Map([['a', 5]]); Map.prototype.get.call(m, 'a')"),
        "5"
    );
    // Spec toString tags (via the default ToPrimitive path).
    assert_eq!(s("String(new Map())"), "\"[object Map]\"");
    assert_eq!(s("String(new Set())"), "\"[object Set]\"");
}

#[test]
fn map_set_subclassing() {
    let src = "
        class MyMap extends Map {}
        var m = new MyMap();
        m.set('a', 1);
        m.get('a') === 1 && m instanceof MyMap && m instanceof Map && m.size === 1
    ";
    assert!(b(src));
}

// ---------------------------------------------------------------------------
// Iteration: iterators, for-of, spread, forEach, yield*
// ---------------------------------------------------------------------------

#[test]
fn map_iterator_protocol_manual_next() {
    let src = "
        var m = new Map([['a', 1], ['b', 2]]);
        var kit = m.keys();
        var k1 = kit.next(); var k2 = kit.next(); var k3 = kit.next();
        var vit = m.values();
        var eit = m.entries();
        var e1 = eit.next().value;
        k1.value === 'a' && k1.done === false && k2.value === 'b' &&
        k3.done === true && vit.next().value === 1 &&
        e1[0] === 'a' && e1[1] === 1
    ";
    assert!(b(src));
    // Each entries() step yields a fresh array.
    assert!(b(
        "var m = new Map([['a', 1]]); var e1 = m.entries().next().value; var e2 = m.entries().next().value; e1 !== e2 && e1[0] === e2[0]"
    ));
    // Iterators are live views: entries added before exhaustion are visited.
    assert!(b(
        "var m = new Map(); var it = m.keys(); m.set('a', 1); var r = it.next(); r.value === 'a' && r.done === false && it.next().done === true"
    ));
}

#[test]
fn set_iterator_protocol_manual_next() {
    let src = "
        var st = new Set(['x', 'y']);
        var vit = st.values();
        var v1 = vit.next();
        var e1 = st.entries().next().value;
        var k1 = st.keys().next().value;
        v1.value === 'x' && v1.done === false && e1[0] === 'x' &&
        e1[1] === e1[0] && k1 === 'x' && st.keys().next().done === false
    ";
    assert!(b(src));
    assert!(b(
        "var st = new Set([7]); var e = st.entries().next().value; e[0] === 7 && e[1] === 7"
    ));
}

#[test]
fn for_of_spread_and_yield_star_over_map_set() {
    // for-of over a Map yields [key, value] pairs (destructuring works).
    let src = "
        var out = '';
        for (const [k, v] of new Map([['a', 1], ['b', 2]])) { out += k + v; }
        out
    ";
    assert_eq!(s(src), "\"a1b2\"");
    // for-of over a Set, and over iterator objects.
    assert_eq!(
        s("var out = ''; for (const v of new Set([1, 2, 3])) { out += v; } out"),
        "\"123\""
    );
    assert_eq!(
        s("var out = ''; for (const k of new Map([['a', 1]]).keys()) { out += k; } out"),
        "\"a\""
    );
    // Spread.
    assert_eq!(
        s("[...new Map([['a', 1], ['b', 2]])].map(p => p[0] + p[1]).join(',')"),
        "\"a1,b2\""
    );
    assert_eq!(s("[...new Set([3, 1, 3])].join(',')"), "\"3,1\"");
    assert_eq!(s("[...new Map([['a', 1]]).entries()].length"), "1");
    // yield* delegation over a Map.
    let gen_src = "
        function* g() { yield* new Map([['x', 9]]); }
        var r = g().next();
        r.value[0] + ':' + r.value[1] + ':' + r.done
    ";
    assert_eq!(s(gen_src), "\"x:9:false\"");
    // A non-iterable for-of target is still a TypeError.
    assert!(matches!(
        err("for (const x of {}) { }").kind,
        JsErrorKind::TypeError
    ));
}

#[test]
fn map_for_each_order_args_and_this() {
    let src = "
        var m = new Map([['a', 1], ['b', 2]]);
        var out = '';
        m.forEach(function(v, k, map) {
            out += k + '=' + v + (map === m ? '*' : '?');
        });
        out
    ";
    assert_eq!(s(src), "\"a=1*b=2*\"");
    let this_src = "
        var m = new Map([['a', 1]]);
        var out = '';
        m.forEach(function(v, k) { out += k + v + this.sfx; }, { sfx: '!' });
        out
    ";
    assert_eq!(s(this_src), "\"a1!\"");
    assert_eq!(
        s("try { new Map().forEach(3); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
}

#[test]
fn set_for_each_order_args_and_this() {
    // Spec callback signature for Set is (value, value, set).
    let src = "
        var st = new Set(['x', 'y']);
        var out = '';
        st.forEach(function(v, k, set) {
            out += v + (v === k ? '/' : '!') + (set === st ? '*' : '?');
        });
        out
    ";
    assert_eq!(s(src), "\"x/*y/*\"");
    let this_src = "
        var st = new Set([5]);
        var out = '';
        st.forEach(function(v) { out += v + this.sfx; }, { sfx: '?' });
        out
    ";
    assert_eq!(s(this_src), "\"5?\"");
}

// ---------------------------------------------------------------------------
// Object.create / getPrototypeOf / setPrototypeOf
// ---------------------------------------------------------------------------

#[test]
fn object_create_inherited_lookup_and_shadowing() {
    let src = "
        var proto = { greet: 'hi', n: 1 };
        var o = Object.create(proto);
        o.greet === 'hi' && o.n === 1 && o.own === undefined &&
        Object.getPrototypeOf(o) === proto
    ";
    assert!(b(src));
    // Own writes shadow inherited data without mutating the prototype.
    assert!(b(
        "var proto = { greet: 'hi' }; var o = Object.create(proto); o.greet = 'yo'; o.greet === 'yo' && proto.greet === 'hi'"
    ));
    // 'in' sees inherited properties.
    assert!(b(
        "var o = Object.create({ a: 1 }); 'a' in o && !('b' in o)"
    ));
}

#[test]
fn object_create_null_prototype() {
    // No prototype: no inherited properties at all, getPrototypeOf is null.
    let src = "
        var o = Object.create(null);
        Object.getPrototypeOf(o) === null && o.anything === undefined &&
        o.toString === undefined && Object.keys(o).length === 0
    ";
    assert!(b(src));
    assert!(b(
        "var o = Object.create(null); !('x' in o) && o.__proto__ === null"
    ));
}

#[test]
fn object_create_bad_prototype_throws() {
    for src in [
        "Object.create(5);",
        "Object.create('x');",
        "Object.create();",
        "Object.create(undefined);",
        "Object.create(true);",
    ] {
        assert!(
            matches!(err(src).kind, JsErrorKind::TypeError),
            "src = {src}"
        );
    }
    assert_eq!(
        s("try { Object.create(5); 'no'; } catch (e) { e.name }"),
        "\"TypeError\""
    );
}

#[test]
fn object_create_properties_object_subset() {
    // {value} data descriptors are defined as own data properties.
    let src = "
        var o = Object.create(null, {
            x: { value: 5 },
            y: {},
            z: { value: 6, enumerable: true, writable: true, configurable: true }
        });
        o.x === 5 && o.y === undefined && o.z === 6 &&
        Object.keys(o).join(',') === 'x,y,z'
    ";
    assert!(b(src));
    // A "__proto__" descriptor key is a plain own property, not a proto
    // set. (An object *literal* `__proto__` key sets the literal's
    // prototype, so the properties object is built via JSON.parse, which
    // creates a genuine own data property of that name.)
    let src2 = "
        var props = JSON.parse('{\"__proto__\": {\"value\": 42}}');
        var o = Object.create(null, props);
        o.__proto__ === 42 && Object.getPrototypeOf(o) === null
    ";
    assert!(b(src2));
}

#[test]
fn object_create_unsupported_descriptors_throw_clearly() {
    // Attributes the engine cannot represent must throw, never silently pass.
    for desc in [
        "{ value: 1, enumerable: false }",
        "{ value: 1, writable: false }",
        "{ value: 1, configurable: false }",
        "{ get: function() { return 1; } }",
        "{ set: function(v) {} }",
    ] {
        let src = format!(
            "try {{ Object.create(null, {{ x: {desc} }}); 'no'; }} \
             catch (e) {{ e.name + ':' + (e.message.indexOf('not supported') >= 0) }}"
        );
        assert_eq!(s(&src), "\"TypeError:true\"", "descriptor = {desc}");
    }
    // Non-object descriptor and non-object properties argument.
    assert!(matches!(
        err("Object.create(null, { x: 5 });").kind,
        JsErrorKind::TypeError
    ));
    assert!(matches!(
        err("Object.create({}, null);").kind,
        JsErrorKind::TypeError
    ));
    assert!(matches!(
        err("Object.create({}, 5);").kind,
        JsErrorKind::TypeError
    ));
}

#[test]
fn get_set_prototype_of_round_trip() {
    // Note: this engine has no real `Object.prototype` object, so ordinary
    // literals have a null prototype link (documented model divergence);
    // round-trips through create/setPrototypeOf are exact.
    assert!(b("Object.getPrototypeOf({}) === null"));
    let src = "
        var o = {};
        var p = { greet: 'hi' };
        Object.setPrototypeOf(o, p) === o && o.greet === 'hi' &&
        Object.getPrototypeOf(o) === p &&
        Object.setPrototypeOf(o, null) === o && o.greet === undefined &&
        Object.getPrototypeOf(o) === null
    ";
    assert!(b(src));
    // Functions and arrays are objects too.
    assert!(b(
        "var f = function() {}; var p = {}; Object.setPrototypeOf(f, p); Object.getPrototypeOf(f) === p"
    ));
}

#[test]
fn get_set_prototype_of_bad_arguments_throw() {
    for src in [
        "Object.getPrototypeOf(5);",
        "Object.getPrototypeOf('x');",
        "Object.getPrototypeOf(null);",
        "Object.getPrototypeOf();",
        "Object.setPrototypeOf(5, {});",
        "Object.setPrototypeOf(null, {});",
        "Object.setPrototypeOf({}, 5);",
        "Object.setPrototypeOf({}, 'x');",
        "Object.setPrototypeOf({});",
    ] {
        assert!(
            matches!(err(src).kind, JsErrorKind::TypeError),
            "src = {src}"
        );
    }
}

#[test]
fn cyclic_set_prototype_of_is_rejected_with_false() {
    // Choice (documented in builtins): returns `false`, prototype unchanged
    // — the ECMA-262 OrdinarySetPrototypeOf result — for cycles, while bad
    // argument *types* throw TypeError.
    let src = "
        var a = {};
        var b = Object.create(a);
        Object.setPrototypeOf(a, b) === false &&
        Object.getPrototypeOf(a) === null &&
        b.missing === undefined && a.missing === undefined
    ";
    assert!(b(src));
    assert!(b(
        "var a = {}; Object.setPrototypeOf(a, a) === false && Object.getPrototypeOf(a) === null"
    ));
    // Longer chain: leaf cannot become the root's prototype either.
    let src2 = "
        var root = { v: 1 };
        var mid = Object.create(root);
        var leaf = Object.create(mid);
        Object.setPrototypeOf(root, leaf) === false &&
        Object.getPrototypeOf(root) === null && leaf.v === 1
    ";
    assert!(b(src2));
}

#[test]
fn proto_setter_cycle_guard_and_ignored_values() {
    // __proto__ exists as an emulated accessor in this engine. Setting it
    // to create a cycle is rejected (no-op, legacy semantics): the
    // prototype is unchanged and later lookups terminate.
    assert!(b(
        "var a = {}; a.__proto__ = a; a.__proto__ === null && a.whatever === undefined"
    ));
    let src = "
        var a = {};
        var b = {};
        a.__proto__ = b;
        b.__proto__ = a;
        a.__proto__ === b && b.__proto__ === null && a.missing === undefined
    ";
    assert!(b(src));
    // Ordinary __proto__ assignment still works (existing behavior).
    assert!(b(
        "var p = { greet: 'hi' }; var o = {}; o.__proto__ = p; o.greet === 'hi' && o.__proto__ === p"
    ));
    // Non-object, non-null values are ignored (legacy setter returns false).
    assert!(b(
        "var p = {}; var o = Object.create(p); o.__proto__ = 5; o.__proto__ === p"
    ));
    assert!(b(
        "var o = Object.create({}); o.__proto__ = null; o.__proto__ === null"
    ));
}

#[test]
fn deeply_chained_prototypes_terminate_and_resist_cycles() {
    let src = "
        var root = { v: 42 };
        var o = root;
        for (var i = 0; i < 200; i++) { o = Object.create(o); }
        var found = o.v;
        var rejected = Object.setPrototypeOf(root, o);
        found === 42 && rejected === false &&
        Object.getPrototypeOf(root) === null && o.v === 42 && o.missing === undefined
    ";
    assert!(b(src));
}

#[test]
fn forged_prototype_cycle_from_host_terminates() {
    // The public Rust `proto` field lets a host forge a cycle that JS-level
    // guards would have rejected. Every prototype walk must still
    // terminate: property reads, `in`, `instanceof`, and
    // `Object.setPrototypeOf(self)` (returns false).
    let a = JsObject::ordinary(None);
    let b_obj = JsObject::ordinary(Some(a.clone()));
    a.borrow_mut().proto = Some(b_obj.clone());
    let src = "
        cycobj.missing === undefined &&
        Object.getPrototypeOf(cycobj) === otherobj &&
        cycobj.__proto__ === otherobj &&
        !('nope' in cycobj) &&
        !(cycobj instanceof Map) &&
        Object.setPrototypeOf(cycobj, cycobj) === false
    ";
    let v = eval_with_host(
        src,
        vec![
            ("cycobj".to_string(), Value::Object(a)),
            ("otherobj".to_string(), Value::Object(b_obj)),
        ],
    )
    .unwrap_or_else(|e| panic!("eval failed: {e}"));
    assert_eq!(v, Value::Bool(true));
}
