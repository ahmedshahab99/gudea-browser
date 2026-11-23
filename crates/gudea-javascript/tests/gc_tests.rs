//! Tests for the deterministic, host-driven cycle collector (`crate::gc`).
//!
//! Every test uses the public API only; no unsafe code, no commits.

use gudea_javascript::env::{BindingKind, Env};
use gudea_javascript::gc::{GcArena, GcRoots, GcStats};
use gudea_javascript::interp::Interp;
use gudea_javascript::parser::parse_script;
use gudea_javascript::value::{
    FuncBody, JsFunction, JsObject, NativeFn, ObjectKind, ObjectRef, Property, ThisMode, Value,
};
use std::rc::Rc;

fn eval(interp: &mut Interp, src: &str) -> Value {
    let program = parse_script(src).expect("parse must succeed");
    interp.run_program(&program).expect("eval must succeed")
}

fn obj_of(v: &Value) -> ObjectRef {
    match v {
        Value::Object(o) => o.clone(),
        _ => panic!("expected an object value"),
    }
}

fn leaked(src: &str) -> (Interp, ObjectRef) {
    let mut interp = Interp::new("");
    let v = eval(&mut interp, src);
    (interp, obj_of(&v))
}

/// IIFE that builds a self-cyclic object and returns it. Nothing in the
/// interpreter's root set refers to the result.
const SELF_CYCLE: &str = "(function(){ var o = {}; o.self = o; return o; })()";

#[test]
fn gc_stats_default_is_zero() {
    let s = GcStats::default();
    assert_eq!((s.registered, s.collected, s.retained), (0, 0, 0));
}

#[test]
fn stats_display_is_stable() {
    let s = GcStats {
        registered: 3,
        collected: 1,
        retained: 2,
    };
    assert_eq!(format!("{s}"), "registered=3 collected=1 retained=2");
}

#[test]
fn empty_arena_collects_nothing() {
    let arena = GcArena::new();
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(
        (stats.registered, stats.collected, stats.retained),
        (0, 0, 0)
    );
}

#[test]
fn gc_roots_len_and_is_empty() {
    let mut roots = GcRoots::new();
    assert!(roots.is_empty());
    roots.add_value(&Value::Number(1.0));
    assert_eq!(roots.len(), 1);
    assert!(!roots.is_empty());
}

#[test]
fn weak_registration_is_automatic_during_construction_and_evaluation() {
    let mut interp = Interp::new("");
    let after_new = interp.gc_arena().registered_count();
    assert!(after_new > 10, "builtins must be registered: {after_new}");
    eval(&mut interp, "var created = { a: 1, b: [2, 3] };");
    assert!(interp.gc_arena().registered_count() > after_new);
}

#[test]
fn self_cycle_in_iife_is_collected() {
    let (interp, o) = leaked(SELF_CYCLE);
    assert_eq!(Rc::strong_count(&o), 2, "test handle + self reference");
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 1, "stats: {stats}");
    assert_eq!(Rc::strong_count(&o), 1, "the self edge must be cut");
    assert!(o.borrow().props.is_empty());
}

#[test]
fn no_implicit_collection_during_evaluation() {
    let (interp, o) = leaked(SELF_CYCLE);
    // No collection has been requested: the cycle is still intact.
    assert_eq!(Rc::strong_count(&o), 2);
    assert!(o.borrow().props.contains_key("self"));
    let _ = interp;
}

#[test]
fn repeated_collection_returns_zero_on_second_run() {
    let (interp, o) = leaked(SELF_CYCLE);
    let first = interp.collect_garbage();
    assert!(first.collected >= 1, "stats: {first}");
    let second = interp.collect_garbage();
    assert_eq!(second.collected, 0, "stats: {second}");
    let third = interp.collect_garbage();
    assert_eq!(third.collected, 0, "stats: {third}");
    assert!(o.borrow().props.is_empty());
}

#[test]
fn mutual_cycle_is_collected() {
    let (interp, a) =
        leaked("(function(){ var a = {}; var b = {}; a.b = b; b.a = a; return a; })()");
    let b = match a.borrow().props.get("b") {
        Some(Property::Data(Value::Object(o))) => o.clone(),
        _ => panic!("missing b"),
    };
    assert_eq!(Rc::strong_count(&a), 2);
    assert_eq!(Rc::strong_count(&b), 2);
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 2, "stats: {stats}");
    assert_eq!(Rc::strong_count(&a), 1);
    assert_eq!(Rc::strong_count(&b), 1);
    assert!(a.borrow().props.is_empty());
    assert!(b.borrow().props.is_empty());
}

#[test]
fn deeply_nested_cycle_is_collected() {
    let (interp, first) = leaked(
        "(function(){ var first = {}; var cur = first; \
         for (var i = 0; i < 63; i++) { var nxt = {}; cur.next = nxt; cur = nxt; } \
         cur.next = first; return first; })()",
    );
    assert_eq!(Rc::strong_count(&first), 2);
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 64, "64-node cycle: {stats}");
    assert_eq!(Rc::strong_count(&first), 1);
    assert!(first.borrow().props.is_empty());
}

#[test]
fn cycle_through_array_elements_is_collected() {
    let (interp, arr) = leaked("(function(){ var a = []; a.push(a); return a; })()");
    assert_eq!(Rc::strong_count(&arr), 2);
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 1, "stats: {stats}");
    assert_eq!(Rc::strong_count(&arr), 1);
    assert!(arr.borrow().elements.is_empty());
}

#[test]
fn live_cycle_reachable_from_global_survives() {
    let mut interp = Interp::new("");
    let v = eval(&mut interp, "var o = {}; o.self = o;");
    let o = obj_of(&v);
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "global cycle is live: {stats}");
    assert!(stats.retained > 0, "stats: {stats}");
    assert!(o.borrow().props.contains_key("self"));
    let same = eval(&mut interp, "o.self === o");
    assert!(matches!(same, Value::Bool(true)));
}

#[test]
fn external_handle_registered_as_root_survives() {
    let mut interp = Interp::new("");
    let v = eval(&mut interp, SELF_CYCLE);
    let o = obj_of(&v);
    interp.add_gc_root(v.clone());
    let stats = interp.collect_garbage();
    // The IIFE's own function/prototype pair is unreachable and collected;
    // the explicitly rooted object must not be.
    assert!(stats.collected <= 2, "only IIFE scaffolding: {stats}");
    assert!(Rc::strong_count(&o) >= 3, "test handle + root + self edge");
    assert!(o.borrow().props.contains_key("self"));
}

#[test]
fn removing_a_root_allows_collection() {
    let mut interp = Interp::new("");
    let v = eval(&mut interp, SELF_CYCLE);
    let o = obj_of(&v);
    interp.add_gc_root(v.clone());
    interp.collect_garbage();
    assert!(
        o.borrow().props.contains_key("self"),
        "rooted object survives"
    );
    interp.remove_gc_root(&v);
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 1, "stats: {stats}");
    assert!(o.borrow().props.is_empty());
}

#[test]
fn closure_retaining_parent_env_survives() {
    let mut interp = Interp::new("");
    eval(
        &mut interp,
        "var make = function(){ var n = 0; return function(){ n = n + 1; return n; }; }; \
         var counter = make(); counter(); counter();",
    );
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "live closure graph: {stats}");
    assert!(stats.retained > 0, "stats: {stats}");
    let v = eval(&mut interp, "counter()");
    assert!(
        matches!(v, Value::Number(3.0)),
        "counter state survived: {v:?}"
    );
}

#[test]
fn unreachable_closure_env_cycle_is_collected() {
    let mut interp = Interp::new("");
    eval(
        &mut interp,
        "(function(){ var x = {}; var f = function(){ return x; }; x.f = f; return 1; })()",
    );
    let stats = interp.collect_garbage();
    assert!(
        stats.collected >= 3,
        "env + closure + captured object: {stats}"
    );
    assert_eq!(interp.collect_garbage().collected, 0);
}

#[test]
fn named_function_expression_self_cycle_is_collected() {
    let mut interp = Interp::new("");
    eval(
        &mut interp,
        "(function(){ var f = function me(){ return me; }; return 1; })()",
    );
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 2, "named function expr cycle: {stats}");
}

#[test]
fn class_prototype_cycle_survives_when_global() {
    let mut interp = Interp::new("");
    eval(&mut interp, "class C { m(){ return 1; } } var i = new C();");
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "live class graph: {stats}");
    let is_instance = eval(&mut interp, "i instanceof C");
    assert!(matches!(is_instance, Value::Bool(true)));
    let m = eval(&mut interp, "i.m()");
    assert!(matches!(m, Value::Number(1.0)));
}

#[test]
fn class_prototype_cycle_is_collected_when_unreachable() {
    let (interp, instance) =
        leaked("(function(){ class C { m(){ return 1; } } return new C(); })()");
    let stats = interp.collect_garbage();
    assert!(
        stats.collected >= 4,
        "class ctor/proto/instance/env: {stats}"
    );
    assert!(instance.borrow().props.is_empty());
    assert!(instance.borrow().proto.is_none());
    assert_eq!(interp.collect_garbage().collected, 0);
}

#[test]
fn accessor_getter_cycle_is_collected() {
    let (interp, boxed) =
        leaked("(function(){ var b = { get value(){ return b; } }; return b; })()");
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 2, "accessor + captured env: {stats}");
    assert!(boxed.borrow().props.is_empty());
}

#[test]
fn native_callback_captured_value_is_documented_limitation() {
    let mut interp = Interp::new("");
    let captured = Value::Object(JsObject::ordinary(None));
    let captured_obj = obj_of(&captured);
    captured_obj
        .borrow_mut()
        .props
        .insert("self".to_string(), Property::Data(captured.clone()));
    let saved = captured.clone();
    let native = Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: "captured".to_string(),
            func: Rc::new(move |_, _| Ok(saved.clone())),
        })),
    ));
    interp.install_host("f", native);
    // Registered (so it is visible to the collector) but deliberately NOT
    // rooted: the host closure is opaque to tracing.
    interp.register_gc_value(&captured);
    let stats = interp.collect_garbage();
    assert!(stats.collected >= 1, "stats: {stats}");
    assert!(
        captured_obj.borrow().props.is_empty(),
        "unrooted captured Values are swept (documented limitation)"
    );
}

#[test]
fn native_callback_captured_value_can_be_rooted() {
    let mut interp = Interp::new("");
    let captured = Value::Object(JsObject::ordinary(None));
    let captured_obj = obj_of(&captured);
    captured_obj
        .borrow_mut()
        .props
        .insert("self".to_string(), Property::Data(captured.clone()));
    let saved = captured.clone();
    let native = Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: "captured".to_string(),
            func: Rc::new(move |_, _| Ok(saved.clone())),
        })),
    ));
    interp.install_host("f", native);
    interp.add_gc_root(captured.clone());
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "rooted captured value: {stats}");
    assert!(captured_obj.borrow().props.contains_key("self"));
    let same = eval(&mut interp, "f().self === f()");
    assert!(matches!(same, Value::Bool(true)));
}

#[test]
fn direct_arena_root_retains_object() {
    let arena = GcArena::new();
    let o = JsObject::ordinary(None);
    o.borrow_mut()
        .props
        .insert("x".to_string(), Property::Data(Value::Number(1.0)));
    arena.register_object(&o);
    let mut roots = GcRoots::new();
    roots.add_value(&Value::Object(o.clone()));
    let stats = arena.collect(&roots);
    assert_eq!(stats.registered, 1);
    assert_eq!(stats.retained, 1);
    assert_eq!(stats.collected, 0);
    assert!(o.borrow().props.contains_key("x"));
}

#[test]
fn direct_arena_without_root_collects_object() {
    let arena = GcArena::new();
    let o = JsObject::ordinary(None);
    o.borrow_mut()
        .props
        .insert("x".to_string(), Property::Data(Value::Number(1.0)));
    arena.register_object(&o);
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.registered, 1);
    assert_eq!(stats.collected, 1);
    assert_eq!(stats.retained, 0);
    assert!(o.borrow().props.is_empty());
}

#[test]
fn only_rooted_branch_survives() {
    let arena = GcArena::new();
    let make = || {
        let o = JsObject::ordinary(None);
        o.borrow_mut()
            .props
            .insert("self".to_string(), Property::Data(Value::Object(o.clone())));
        o
    };
    let a = make();
    let b = make();
    arena.register_object(&a);
    arena.register_object(&b);
    let roots = GcRoots::new().with_value(&Value::Object(a.clone()));
    let stats = arena.collect(&roots);
    assert_eq!(stats.registered, 2);
    assert_eq!(stats.retained, 1);
    assert_eq!(stats.collected, 1);
    assert!(a.borrow().props.contains_key("self"));
    assert!(b.borrow().props.is_empty());
}

#[test]
fn primitiveroot_does_not_retain_an_object() {
    let arena = GcArena::new();
    let o = JsObject::ordinary(None);
    o.borrow_mut()
        .props
        .insert("x".to_string(), Property::Data(Value::Number(1.0)));
    arena.register_object(&o);
    let roots = GcRoots::new()
        .with_value(&Value::Number(1.0))
        .with_value(&Value::str("hello"));
    assert_eq!(arena.collect(&roots).collected, 1);
}

#[test]
fn dead_weak_entries_are_pruned() {
    let arena = GcArena::new();
    {
        let o = JsObject::ordinary(None);
        arena.register_object(&o);
        assert_eq!(arena.registered_count(), 1);
    }
    assert_eq!(arena.registered_count(), 0);
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.registered, 0);
    assert_eq!(stats.collected, 0);
}

#[test]
fn rooting_an_environment_keeps_its_object_graph() {
    let arena = GcArena::new();
    let env = Env::global();
    let o = JsObject::ordinary(None);
    o.borrow_mut()
        .props
        .insert("self".to_string(), Property::Data(Value::Object(o.clone())));
    Env::declare(&env, "o", Value::Object(o.clone()), BindingKind::Var);
    arena.register_env(&env);
    arena.register_object(&o);

    let roots = GcRoots::new().with_env(&env);
    let stats = arena.collect(&roots);
    assert_eq!(stats.registered, 2);
    assert_eq!(stats.retained, 2);
    assert_eq!(stats.collected, 0);
    assert!(o.borrow().props.contains_key("self"));

    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.collected, 2, "env + object: {stats}");
    assert!(o.borrow().props.is_empty());
    assert!(matches!(
        Env::try_get(&env, "o"),
        Ok(Some(Value::Undefined))
    ));
}

#[test]
fn env_binding_cycle_is_broken() {
    let arena = GcArena::new();
    let env = Env::global();
    let holder = JsObject::ordinary(None);
    let fun = JsObject::new(
        None,
        ObjectKind::Function(Rc::new(JsFunction {
            name: None,
            params: vec![],
            body: FuncBody::Block(vec![]),
            env: env.clone(),
            this_mode: ThisMode::Bound,
            this: Value::Undefined,
            is_constructor: false,
            class: None,
            is_async: false,
            is_generator: false,
        })),
    );
    Env::declare(&env, "f", Value::Object(fun.clone()), BindingKind::Var);
    holder
        .borrow_mut()
        .props
        .insert("f".to_string(), Property::Data(Value::Object(fun.clone())));
    arena.register_env(&env);
    arena.register_object(&holder);
    arena.register_object(&fun);

    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.registered, 3);
    assert_eq!(stats.collected, 3, "env + holder + function: {stats}");
    assert!(holder.borrow().props.is_empty());
    assert!(matches!(fun.borrow().kind, ObjectKind::Ordinary));
    assert!(matches!(
        Env::try_get(&env, "f"),
        Ok(Some(Value::Undefined))
    ));
    assert_eq!(arena.collect(&GcRoots::new()).collected, 0);
}

#[test]
fn function_captured_this_cycle_is_broken() {
    let arena = GcArena::new();
    let holder = JsObject::ordinary(None);
    let fun = JsObject::new(
        None,
        ObjectKind::Function(Rc::new(JsFunction {
            name: None,
            params: vec![],
            body: FuncBody::Block(vec![]),
            env: Env::global(),
            this_mode: ThisMode::Lexical,
            this: Value::Object(holder.clone()),
            is_constructor: false,
            class: None,
            is_async: false,
            is_generator: false,
        })),
    );
    holder
        .borrow_mut()
        .props
        .insert("f".to_string(), Property::Data(Value::Object(fun.clone())));
    arena.register_object(&holder);
    arena.register_object(&fun);
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.collected, 2, "this-cycle: {stats}");
    assert!(holder.borrow().props.is_empty());
    assert!(matches!(fun.borrow().kind, ObjectKind::Ordinary));
}

#[test]
fn prototype_link_cycle_is_broken() {
    let arena = GcArena::new();
    let a = JsObject::ordinary(None);
    let b = JsObject::ordinary(Some(a.clone()));
    a.borrow_mut()
        .props
        .insert("back".to_string(), Property::Data(Value::Object(b.clone())));
    arena.register_object(&a);
    arena.register_object(&b);
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.collected, 2, "prototype cycle: {stats}");
    assert!(a.borrow().props.is_empty());
    assert!(b.borrow().proto.is_none());
}

#[test]
fn many_independent_cycles_are_all_collected() {
    let arena = GcArena::new();
    let mut objects = Vec::new();
    for _ in 0..25 {
        let o = JsObject::ordinary(None);
        o.borrow_mut()
            .props
            .insert("self".to_string(), Property::Data(Value::Object(o.clone())));
        arena.register_object(&o);
        objects.push(o);
    }
    let stats = arena.collect(&GcRoots::new());
    assert_eq!(stats.registered, 25);
    assert_eq!(stats.collected, 25);
    assert_eq!(stats.retained, 0);
    assert!(objects.iter().all(|o| o.borrow().props.is_empty()));
    assert_eq!(arena.collect(&GcRoots::new()).collected, 0);
}

#[test]
fn arena_is_per_interpreter() {
    let mut a = Interp::new("");
    let mut b = Interp::new("");
    let va = eval(&mut a, SELF_CYCLE);
    let vb = eval(&mut b, SELF_CYCLE);
    let oa = obj_of(&va);
    let ob = obj_of(&vb);

    let stats_a = a.collect_garbage();
    assert!(stats_a.collected >= 1, "stats: {stats_a}");
    assert!(oa.borrow().props.is_empty());
    assert!(
        ob.borrow().props.contains_key("self"),
        "interpreter B must be untouched"
    );

    let stats_b = b.collect_garbage();
    assert!(stats_b.collected >= 1, "stats: {stats_b}");
    assert!(ob.borrow().props.is_empty());
}

#[test]
fn collection_does_not_break_live_plain_objects() {
    let mut interp = Interp::new("");
    let v = eval(&mut interp, "var o = { a: 1, b: [2, 3] }; o;");
    let o = obj_of(&v);
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "stats: {stats}");
    assert!(o.borrow().props.contains_key("a"));
    let sum = eval(&mut interp, "o.a + o.b[1]");
    assert!(matches!(sum, Value::Number(4.0)), "sum: {sum:?}");
}

#[test]
fn collection_does_not_break_live_prototype_chains() {
    let mut interp = Interp::new("");
    eval(&mut interp, "var a = [];");
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "stats: {stats}");
    let v = eval(&mut interp, "a.push(1, 2); a.length + a[1]");
    assert!(matches!(v, Value::Number(4.0)), "v: {v:?}");
}

#[test]
fn repeated_collections_are_idempotent_across_many_cycles() {
    let mut interp = Interp::new("");
    let mut handles = Vec::new();
    for _ in 0..8 {
        handles.push(eval(&mut interp, SELF_CYCLE));
    }
    let first = interp.collect_garbage();
    assert!(first.collected >= 8, "stats: {first}");
    for handle in &handles {
        assert!(obj_of(handle).borrow().props.is_empty());
    }
    let second = interp.collect_garbage();
    assert_eq!(second.collected, 0, "stats: {second}");
    let third = interp.collect_garbage();
    assert_eq!(third.collected, 0, "stats: {third}");
}

#[test]
fn measured_stats_are_deterministic() {
    let mut interp = Interp::new("");
    eval(&mut interp, "var keep = { x: 1 };");
    let fresh = interp.collect_garbage();
    println!("fresh interpreter: {fresh}");

    let _ = eval(&mut interp, SELF_CYCLE);
    let with_cycle = interp.collect_garbage();
    println!("after one leaked self-cycle: {with_cycle}");

    let second = interp.collect_garbage();
    println!("second collection: {second}");

    assert_eq!(fresh.collected, 0);
    assert!(with_cycle.registered > fresh.registered);
    assert_eq!(with_cycle.retained, fresh.retained, "live graph unchanged");
    assert!(with_cycle.collected >= 3); // self object + IIFE function/prototype pair
    assert_eq!(second.collected, 0);
    assert_eq!(second.retained, fresh.retained);
}

#[test]
fn collection_after_multiple_evaluations_keeps_results() {
    let mut interp = Interp::new("");
    eval(&mut interp, "var x = 1;");
    eval(&mut interp, "var y = x + 1;");
    let before = eval(&mut interp, "x + y");
    let stats = interp.collect_garbage();
    assert_eq!(stats.collected, 0, "stats: {stats}");
    let after = eval(&mut interp, "x + y");
    assert_eq!(before, after);
    assert!(matches!(after, Value::Number(3.0)));
}
