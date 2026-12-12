//! Promises and an explicit, host-driven microtask queue.
//!
//! This module adds the ECMAScript `Promise` constructor and its static and
//! prototype methods on top of the AST-walking interpreter, together with a
//! **host-driven** FIFO microtask queue. Nothing here uses wall-clock time,
//! async I/O, threads beyond the engine's single thread, or `unsafe`.
//!
//! # Microtask control (explicit, never implicit)
//!
//! [`eval_program`](crate::eval_program) and the interpreter **never** drain
//! the queue implicitly. Embedders call [`drain_microtasks`] themselves (once
//! per "event-loop turn" of their choosing). Jobs may enqueue further jobs;
//! [`drain_microtasks`] keeps going until the queue is empty, so nested
//! resolution is handled within one drain call.
//!
//! The queue is thread-local (the engine is single-threaded because its values
//! are `Rc`-based). It is exposed as plain module functions so an embedder can
//! schedule arbitrary Rust work ([`queue_microtask`]) or inspect/reset it
//! ([`pending_microtask_count`], [`clear_microtasks`]).
//!
//! # Representation (honest notes)
//!
//! A promise is an `ObjectKind::Ordinary` object whose prototype is the real
//! `Promise.prototype`. Its per-instance state lives in a module-local
//! registry keyed by object identity, so promise instances have **no**
//! enumerable own data properties: `JSON.stringify(Promise.resolve(1))` is
//! `"{}"`. Each instance does carry one **accessor** marker property
//! (`__gudeaPromiseState`); accessors are invisible to this engine's
//! `JSON.stringify` but are rejected by a structured-clone implementation
//! (host objects cannot be cloned), which makes promises behave as host
//! objects there. No new `ObjectKind` variant is introduced, so sibling crates
//! that pattern-match on `ObjectKind` are unaffected.
//!
//! Resolution follows the standard once-only / thenable-assimilation rules:
//! the first `resolve` or `reject` call wins, self-resolution rejects with a
//! `TypeError`, thenables are assimilated in a queued job, and a throwing
//! `then` callback rejects the derived promise (so `catch` can handle it).
//!
//! # Non-goals (never faked)
//!
//! timers/real I/O integration, unhandled-rejection reporting,
//! symbol-based `Symbol.toStringTag`, `AggregateError` as a real
//! builtin constructor (a named error object is produced for `Promise.any`),
//! and iterable protocols beyond arrays/strings/array-likes.

use crate::builtins::{make_error_value, native_named, set_prop};
use crate::env::{BindingKind, Env, EnvRef};
use crate::error::{JsError, JsErrorKind};
use crate::interp::call_raw_with_source;
use crate::span::Span;
use crate::value::{find_property_raw, JsObject, ObjectKind, ObjectRef, Property, Value};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Public microtask queue
// ---------------------------------------------------------------------------

/// One unit of host-driven work. Jobs return `Result` so a thrown engine
/// *limitation* error can be surfaced to the embedder by [`drain_microtasks`].
pub type MicrotaskJob = Box<dyn FnOnce() -> Result<(), JsError>>;

thread_local! {
    static MICROTASKS: RefCell<VecDeque<MicrotaskJob>> = RefCell::new(VecDeque::new());
}

/// Enqueue a microtask to be run by a later explicit [`drain_microtasks`].
///
/// The closure is owned by the queue and may itself enqueue more microtasks.
pub fn queue_microtask<F>(job: F)
where
    F: FnOnce() -> Result<(), JsError> + 'static,
{
    MICROTASKS.with(|q| q.borrow_mut().push_back(Box::new(job)));
}

/// Run all currently queued microtasks (including jobs they enqueue) in FIFO
/// order and return the number of jobs executed.
///
/// Jobs whose callback throws a *catchable* JavaScript error are converted to
/// promise rejections by the promise machinery, so such errors never reach
/// this function. A non-catchable engine error is returned as `Err` **after**
/// the remaining jobs have been drained. Only the first such error is
/// reported.
pub fn drain_microtasks() -> Result<usize, JsError> {
    let mut count = 0usize;
    let mut first_error: Option<JsError> = None;
    loop {
        let job = MICROTASKS.with(|q| q.borrow_mut().pop_front());
        match job {
            Some(job) => {
                count += 1;
                if let Err(e) = job() {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
            None => break,
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(count),
    }
}

/// Number of microtasks currently waiting to be drained.
pub fn pending_microtask_count() -> usize {
    MICROTASKS.with(|q| q.borrow().len())
}

/// Drop all queued microtasks without running them (useful for tests / hosts
/// that want to reset an event-loop turn).
pub fn clear_microtasks() {
    MICROTASKS.with(|q| q.borrow_mut().clear());
}

// ---------------------------------------------------------------------------
// Promise state + registry
// ---------------------------------------------------------------------------

const MARKER: &str = "__gudeaPromiseState";

#[derive(Clone)]
enum State {
    Pending,
    Fulfilled(Value),
    Rejected(Value),
}

#[derive(Clone)]
enum Outcome {
    Fulfilled(Value),
    Rejected(Value),
}

struct Reaction {
    on_fulfilled: Option<Value>,
    on_rejected: Option<Value>,
    derived: Value,
    source: String,
}

struct PromiseState {
    state: State,
    reactions: Vec<Reaction>,
    /// Set by the first `resolve`/`reject` call (once-only settle).
    already_resolved: bool,
}

thread_local! {
    static STATES: RefCell<HashMap<usize, Rc<RefCell<PromiseState>>>> = RefCell::new(HashMap::new());
    static ERROR_PROTOS: RefCell<HashMap<String, ObjectRef>> = RefCell::new(HashMap::new());
    static PROMISE_PROTO: RefCell<Option<ObjectRef>> = const { RefCell::new(None) };
}

fn key_of(v: &Value) -> Option<usize> {
    match v {
        Value::Object(o) => Some(Rc::as_ptr(o) as usize),
        _ => None,
    }
}

fn register_state(v: &Value) -> Rc<RefCell<PromiseState>> {
    let st = Rc::new(RefCell::new(PromiseState {
        state: State::Pending,
        reactions: Vec::new(),
        already_resolved: false,
    }));
    if let Some(k) = key_of(v) {
        STATES.with(|m| {
            m.borrow_mut().insert(k, st.clone());
        });
    }
    st
}

fn state_of(v: &Value) -> Option<Rc<RefCell<PromiseState>>> {
    let k = key_of(v)?;
    STATES.with(|m| m.borrow().get(&k).cloned())
}

/// True when `v` is one of this engine's promise objects.
pub fn is_promise(v: &Value) -> bool {
    matches!(
        find_property_raw(v, MARKER),
        Some(Property::Accessor { .. })
    )
}

fn promise_proto_global() -> ObjectRef {
    PROMISE_PROTO
        .with(|p| p.borrow().clone())
        .unwrap_or_else(|| JsObject::ordinary(None))
}

fn promise_proto_of(p: &Value) -> ObjectRef {
    if let Value::Object(o) = p {
        if let Some(proto) = o.borrow().proto.clone() {
            return proto;
        }
    }
    promise_proto_global()
}

fn new_promise(proto: &ObjectRef) -> Value {
    let o = JsObject::ordinary(Some(proto.clone()));
    let v = Value::Object(o.clone());
    // Host-object marker: an own accessor (invisible to JSON.stringify,
    // rejected by structured clone) that also identifies promises here.
    let getter = native_named("get PromiseState", |_, _| Ok(Value::Undefined));
    {
        let mut b = o.borrow_mut();
        b.prop_order.push(MARKER.to_string());
        b.props.insert(
            MARKER.to_string(),
            Property::Accessor {
                getter: Some(getter),
                setter: None,
            },
        );
    }
    register_state(&v);
    v
}

// ---------------------------------------------------------------------------
// Error conversion
// ---------------------------------------------------------------------------

fn error_value(name: &str, msg: &str) -> Value {
    let proto = ERROR_PROTOS.with(|m| m.borrow().get(name).cloned());
    make_error_value(name, &[Value::str(msg)], proto)
}

fn type_error_value(msg: &str) -> Value {
    error_value("TypeError", msg)
}

fn error_to_value(e: JsError) -> Value {
    match e.kind {
        JsErrorKind::Thrown(v) => v,
        _ => error_value(e.error_name(), &e.message),
    }
}

fn type_error(msg: &str) -> JsError {
    JsError::type_error(msg, Span::default())
}

// ---------------------------------------------------------------------------
// Settling + reaction dispatch
// ---------------------------------------------------------------------------

fn settle_fulfilled(p: &Value, value: Value) {
    let st = match state_of(p) {
        Some(s) => s,
        None => return,
    };
    let reactions = {
        let mut s = st.borrow_mut();
        if !matches!(s.state, State::Pending) {
            return;
        }
        s.state = State::Fulfilled(value.clone());
        std::mem::take(&mut s.reactions)
    };
    for r in reactions {
        dispatch(r, Outcome::Fulfilled(value.clone()));
    }
}

fn settle_rejected(p: &Value, reason: Value) {
    let st = match state_of(p) {
        Some(s) => s,
        None => return,
    };
    let reactions = {
        let mut s = st.borrow_mut();
        if !matches!(s.state, State::Pending) {
            return;
        }
        s.state = State::Rejected(reason.clone());
        std::mem::take(&mut s.reactions)
    };
    for r in reactions {
        dispatch(r, Outcome::Rejected(reason.clone()));
    }
}

fn dispatch(reaction: Reaction, outcome: Outcome) {
    queue_microtask(move || run_reaction(reaction, outcome));
}

fn run_reaction(r: Reaction, outcome: Outcome) -> Result<(), JsError> {
    let Reaction {
        on_fulfilled,
        on_rejected,
        derived,
        source,
    } = r;
    // Keep track of which way the source settled so a missing/non-callable
    // handler can forward the correct completion to the derived promise.
    let (handler, arg, fulfilled) = match outcome {
        Outcome::Fulfilled(v) => (on_fulfilled.filter(|h| h.is_callable()), v, true),
        Outcome::Rejected(v) => (on_rejected.filter(|h| h.is_callable()), v, false),
    };
    match handler {
        Some(h) => {
            match call_raw_with_source(&h, Value::Undefined, vec![arg], &source, Span::default()) {
                Ok(result) => resolve_value(&derived, result, &source),
                Err(e) => {
                    if !e.is_catchable() {
                        return Err(e);
                    }
                    settle_rejected(&derived, error_to_value(e));
                }
            }
        }
        None => {
            if fulfilled {
                settle_fulfilled(&derived, arg);
            } else {
                settle_rejected(&derived, arg);
            }
        }
    }
    Ok(())
}

/// Resolve `p` with `value`, applying ECMAScript `[[Resolve]]` (thenable
/// assimilation, self-resolution TypeError, promise adoption).
fn resolve_value(p: &Value, value: Value, source: &str) {
    // Self-resolution cycle.
    if let (Value::Object(po), Value::Object(vo)) = (p, &value) {
        if Rc::ptr_eq(po, vo) {
            settle_rejected(p, type_error_value("Chaining cycle detected for promise"));
            return;
        }
    }

    // Adopt another one of our promises.
    if is_promise(&value) {
        if let Some(st) = state_of(&value) {
            let snapshot = {
                let s = st.borrow();
                match &s.state {
                    State::Fulfilled(v) => Some(Outcome::Fulfilled(v.clone())),
                    State::Rejected(v) => Some(Outcome::Rejected(v.clone())),
                    State::Pending => None,
                }
            };
            match snapshot {
                Some(o) => {
                    let target = p.clone();
                    queue_microtask(move || {
                        forward(o, &target);
                        Ok(())
                    });
                }
                None => {
                    let (rf, rj) = make_settlers(p, source);
                    promise_then_raw(&value, Some(rf), Some(rj), source);
                }
            }
            return;
        }
    }

    // Thenable assimilation (deferred to a microtask, per spec).
    let then = match get_property_static(&value, "then") {
        Ok(t) => t,
        Err(e) => {
            if e.is_catchable() {
                settle_rejected(p, error_to_value(e));
            } else {
                // Surface engine limitations through the drain rather than
                // silently swallowing them as a rejection.
                queue_microtask(move || Err(e));
            }
            return;
        }
    };
    if then.is_callable() {
        let (resolve, reject, called) = make_thenable_callbacks(p, source);
        let target = p.clone();
        let then_fn = then.clone();
        let receiver = value.clone();
        let src = source.to_string();
        queue_microtask(move || {
            match call_raw_with_source(
                &then_fn,
                receiver,
                vec![resolve, reject],
                &src,
                Span::default(),
            ) {
                Ok(_) => {}
                Err(e) => {
                    if !e.is_catchable() {
                        return Err(e);
                    }
                    if !*called.borrow() {
                        settle_rejected(&target, error_to_value(e));
                    }
                }
            }
            Ok(())
        });
    } else {
        settle_fulfilled(p, value);
    }
}

fn forward(o: Outcome, p: &Value) {
    match o {
        Outcome::Fulfilled(v) => settle_fulfilled(p, v),
        Outcome::Rejected(v) => settle_rejected(p, v),
    }
}

/// Native resolve/reject pair that settles `p` directly (used when adopting a
/// pending promise: the forwarding `then` handlers).
fn make_settlers(p: &Value, _source: &str) -> (Value, Value) {
    let d = p.clone();
    let fulfill = native_named("fulfill", move |_, args| {
        settle_fulfilled(&d, args.first().cloned().unwrap_or(Value::Undefined));
        Ok(Value::Undefined)
    });
    let d = p.clone();
    let reject = native_named("reject", move |_, args| {
        settle_rejected(&d, args.first().cloned().unwrap_or(Value::Undefined));
        Ok(Value::Undefined)
    });
    (fulfill, reject)
}

/// Native resolve/reject pair handed to a thenable's `then` method.
fn make_thenable_callbacks(p: &Value, source: &str) -> (Value, Value, Rc<RefCell<bool>>) {
    let called = Rc::new(RefCell::new(false));
    let target = p.clone();
    let flag = called.clone();
    let src = source.to_string();
    let resolve = native_named("resolve", move |_, args| {
        *flag.borrow_mut() = true;
        let v = args.first().cloned().unwrap_or(Value::Undefined);
        resolve_value(&target, v, &src);
        Ok(Value::Undefined)
    });
    let target = p.clone();
    let flag = called.clone();
    let reject = native_named("reject", move |_, args| {
        *flag.borrow_mut() = true;
        let v = args.first().cloned().unwrap_or(Value::Undefined);
        settle_rejected(&target, v);
        Ok(Value::Undefined)
    });
    (resolve, reject, called)
}

fn resolve_promise(p: &Value, value: Value, source: &str) {
    let st = match state_of(p) {
        Some(s) => s,
        None => return,
    };
    {
        let mut s = st.borrow_mut();
        if s.already_resolved || !matches!(s.state, State::Pending) {
            return;
        }
        s.already_resolved = true;
    }
    resolve_value(p, value, source);
}

fn reject_promise(p: &Value, reason: Value) {
    let st = match state_of(p) {
        Some(s) => s,
        None => return,
    };
    {
        let mut s = st.borrow_mut();
        if s.already_resolved || !matches!(s.state, State::Pending) {
            return;
        }
        s.already_resolved = true;
    }
    settle_rejected(p, reason);
}

// ---------------------------------------------------------------------------
// Property read helper (thenable detection)
// ---------------------------------------------------------------------------

fn get_property_static(base: &Value, key: &str) -> Result<Value, JsError> {
    match find_property_raw(base, key) {
        Some(Property::Data(v)) => Ok(v),
        Some(Property::Accessor {
            getter: Some(g), ..
        }) => call_raw_with_source(&g, base.clone(), vec![], "", Span::default()),
        _ => Ok(Value::Undefined),
    }
}

// ---------------------------------------------------------------------------
// then / catch / finally (shared internal implementation)
// ---------------------------------------------------------------------------

fn promise_then_raw(
    p: &Value,
    on_fulfilled: Option<Value>,
    on_rejected: Option<Value>,
    source: &str,
) -> Value {
    let derived = new_promise(&promise_proto_of(p));
    let reaction = Reaction {
        on_fulfilled,
        on_rejected,
        derived: derived.clone(),
        source: source.to_string(),
    };
    let st = state_of(p);
    let snapshot = match &st {
        Some(s) => {
            let b = s.borrow();
            match &b.state {
                State::Pending => None,
                State::Fulfilled(v) => Some(Outcome::Fulfilled(v.clone())),
                State::Rejected(v) => Some(Outcome::Rejected(v.clone())),
            }
        }
        None => None,
    };
    match snapshot {
        Some(o) => dispatch(reaction, o),
        None => {
            if let Some(s) = st {
                s.borrow_mut().reactions.push(reaction);
            }
        }
    }
    derived
}

fn require_promise(this: Option<Value>) -> Result<Value, JsError> {
    match this {
        Some(v) if is_promise(&v) => Ok(v),
        _ => Err(type_error("Promise method called on a non-promise")),
    }
}

fn then_method(this: Option<Value>, args: &[Value], source: &str) -> Result<Value, JsError> {
    let p = require_promise(this)?;
    Ok(promise_then_raw(
        &p,
        args.first().cloned(),
        args.get(1).cloned(),
        source,
    ))
}

fn catch_method(this: Option<Value>, args: &[Value], source: &str) -> Result<Value, JsError> {
    let p = require_promise(this)?;
    Ok(promise_then_raw(
        &p,
        None,
        Some(args.first().cloned().unwrap_or(Value::Undefined)),
        source,
    ))
}

fn finally_method(this: Option<Value>, args: &[Value], source: &str) -> Result<Value, JsError> {
    let p = require_promise(this)?;
    let on_finally = args.first().cloned().unwrap_or(Value::Undefined);
    let derived = new_promise(&promise_proto_of(&p));

    let on_ok = {
        let d = derived.clone();
        let of = on_finally.clone();
        let src = source.to_string();
        native_named("finally", move |_, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            finalize_then(&d, &of, Ok(v), &src);
            Ok(Value::Undefined)
        })
    };
    let on_err = {
        let d = derived.clone();
        let of = on_finally.clone();
        let src = source.to_string();
        native_named("finally", move |_, a| {
            let r = a.first().cloned().unwrap_or(Value::Undefined);
            finalize_then(&d, &of, Err(r), &src);
            Ok(Value::Undefined)
        })
    };
    promise_then_raw(&p, Some(on_ok), Some(on_err), source);
    Ok(derived)
}

/// Run `onFinally`, then restore the original outcome on `derived` once the
/// callback's return value (if a thenable) has settled.
fn finalize_then(
    derived: &Value,
    on_finally: &Value,
    original: Result<Value, Value>,
    source: &str,
) {
    let finish_ok = {
        let d = derived.clone();
        let o = original.clone();
        native_named("finally-finish", move |_, _| {
            match &o {
                Ok(v) => settle_fulfilled(&d, v.clone()),
                Err(r) => settle_rejected(&d, r.clone()),
            }
            Ok(Value::Undefined)
        })
    };
    let finish_err = {
        let d = derived.clone();
        native_named("finally-error", move |_, a| {
            settle_rejected(&d, a.first().cloned().unwrap_or(Value::Undefined));
            Ok(Value::Undefined)
        })
    };
    if !on_finally.is_callable() {
        match original {
            Ok(v) => settle_fulfilled(derived, v),
            Err(r) => settle_rejected(derived, r),
        }
        return;
    }
    match call_raw_with_source(
        on_finally,
        Value::Undefined,
        vec![],
        source,
        Span::default(),
    ) {
        Ok(result) => {
            let temp = new_promise(&promise_proto_global());
            resolve_value(&temp, result, source);
            promise_then_raw(&temp, Some(finish_ok), Some(finish_err), source);
        }
        Err(e) => {
            if e.is_catchable() {
                settle_rejected(derived, error_to_value(e));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Static helpers
// ---------------------------------------------------------------------------

fn promise_resolve_value(x: Value, proto: &ObjectRef, source: &str) -> Value {
    if is_promise(&x) {
        return x;
    }
    let p = new_promise(proto);
    resolve_promise(&p, x, source);
    p
}

fn make_array(items: &[Value]) -> Value {
    let arr = JsObject::array();
    arr.borrow_mut().elements = items.iter().cloned().map(Some).collect();
    Value::Object(arr)
}

fn result_object(status: &str, payload_key: &str, payload: Value) -> Value {
    let o = JsObject::ordinary(None);
    let v = Value::Object(o.clone());
    {
        let mut b = o.borrow_mut();
        b.prop_order.push("status".to_string());
        b.props
            .insert("status".to_string(), Property::Data(Value::str(status)));
        b.prop_order.push(payload_key.to_string());
        b.props
            .insert(payload_key.to_string(), Property::Data(payload));
    }
    v
}

fn iterable_values(v: &Value) -> Result<Vec<Value>, JsError> {
    match v {
        Value::Object(o) if matches!(o.borrow().kind, ObjectKind::Array) => Ok(o
            .borrow()
            .elements
            .iter()
            .map(|s| s.clone().unwrap_or(Value::Undefined))
            .collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
        Value::Object(_) => {
            let len = match find_property_raw(v, "length") {
                Some(Property::Data(Value::Number(n))) if n >= 0.0 && n.is_finite() => n as usize,
                _ => return Err(type_error("Promise: value is not iterable")),
            };
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                out.push(get_property_static(v, &i.to_string())?);
            }
            Ok(out)
        }
        _ => Err(type_error("Promise: value is not iterable")),
    }
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Install the `Promise` global and wire its statics/prototype into `global`.
/// `source` is captured by reaction jobs so callback errors keep their spans.
pub(crate) fn install(global: &EnvRef, source: &str) {
    // Error prototypes (so rejection reasons have the right `instanceof`).
    {
        let mut map = HashMap::new();
        for name in [
            "Error",
            "TypeError",
            "ReferenceError",
            "RangeError",
            "SyntaxError",
        ] {
            if let Ok(Some(Value::Object(o))) = Env::try_get(global, name) {
                if let Some(Property::Data(Value::Object(proto))) =
                    find_property_raw(&Value::Object(o), "prototype")
                {
                    map.insert(name.to_string(), proto);
                }
            }
        }
        ERROR_PROTOS.with(|m| *m.borrow_mut() = map);
    }

    let proto = JsObject::ordinary(None);
    let proto_val = Value::Object(proto.clone());
    PROMISE_PROTO.with(|p| *p.borrow_mut() = Some(proto.clone()));

    let src: Rc<str> = Rc::from(source);

    // Promise.prototype methods.
    for (name, f) in [
        ("then", {
            let s = src.clone();
            native_named("then", move |this, args| then_method(this, args, &s))
        }),
        ("catch", {
            let s = src.clone();
            native_named("catch", move |this, args| catch_method(this, args, &s))
        }),
        ("finally", {
            let s = src.clone();
            native_named("finally", move |this, args| finally_method(this, args, &s))
        }),
    ] {
        set_prop(&proto_val, name, f);
    }

    // Constructor.
    let ctor_proto = proto.clone();
    let ctor_src = src.clone();
    let ctor = native_named("Promise", move |_this, args| {
        let executor = args.first().cloned().unwrap_or(Value::Undefined);
        let p = new_promise(&ctor_proto);
        if !executor.is_callable() {
            reject_promise(&p, type_error_value("Promise resolver is not a function"));
            return Ok(p);
        }
        let (resolve, reject) = make_public_callbacks(&p, &ctor_src);
        match call_raw_with_source(
            &executor,
            Value::Undefined,
            vec![resolve, reject],
            &ctor_src,
            Span::default(),
        ) {
            Ok(_) => {}
            Err(e) => {
                if !e.is_catchable() {
                    return Err(e);
                }
                reject_promise(&p, error_to_value(e));
            }
        }
        Ok(p)
    });
    set_prop(&ctor, "prototype", proto_val.clone());
    set_prop(&proto_val, "constructor", ctor.clone());

    // Statics.
    let resolve_proto = proto.clone();
    let s = src.clone();
    set_prop(
        &ctor,
        "resolve",
        native_named("resolve", move |_, args| {
            let x = args.first().cloned().unwrap_or(Value::Undefined);
            Ok(promise_resolve_value(x, &resolve_proto, &s))
        }),
    );

    let reject_proto = proto.clone();
    set_prop(
        &ctor,
        "reject",
        native_named("reject", move |_, args| {
            let x = args.first().cloned().unwrap_or(Value::Undefined);
            let p = new_promise(&reject_proto);
            reject_promise(&p, x);
            Ok(p)
        }),
    );

    let s = src.clone();
    set_prop(&ctor, "all", make_combinator("all", &proto, &s));
    let s = src.clone();
    set_prop(&ctor, "race", make_combinator("race", &proto, &s));
    let s = src.clone();
    set_prop(
        &ctor,
        "allSettled",
        make_combinator("allSettled", &proto, &s),
    );
    let s = src.clone();
    set_prop(&ctor, "any", make_combinator("any", &proto, &s));

    Env::declare(global, "Promise", ctor, BindingKind::Builtin);
}

/// The resolve/reject functions handed to a user executor. `resolve` performs
/// full assimilation; `reject` settles directly.
fn make_public_callbacks(p: &Value, source: &str) -> (Value, Value) {
    let target = p.clone();
    let src = source.to_string();
    let resolve = native_named("resolve", move |_, args| {
        let v = args.first().cloned().unwrap_or(Value::Undefined);
        resolve_promise(&target, v, &src);
        Ok(Value::Undefined)
    });
    let target = p.clone();
    let reject = native_named("reject", move |_, args| {
        let v = args.first().cloned().unwrap_or(Value::Undefined);
        reject_promise(&target, v);
        Ok(Value::Undefined)
    });
    (resolve, reject)
}

fn make_combinator(kind: &'static str, proto: &ObjectRef, source: &str) -> Value {
    let proto = proto.clone();
    let src: Rc<str> = Rc::from(source);
    native_named(kind, move |_, args| {
        let items = iterable_values(args.first().unwrap_or(&Value::Undefined))?;
        let result = new_promise(&proto);

        if kind == "all" && items.is_empty() {
            settle_fulfilled(&result, make_array(&[]));
            return Ok(result);
        }
        if (kind == "race" || kind == "any") && items.is_empty() {
            let reason = if kind == "any" {
                error_value("AggregateError", "All promises were rejected")
            } else {
                type_error_value("Promise.race: iterable is empty")
            };
            settle_rejected(&result, reason);
            return Ok(result);
        }
        if kind == "allSettled" && items.is_empty() {
            settle_fulfilled(&result, make_array(&[]));
            return Ok(result);
        }

        let n = items.len();
        let values = Rc::new(RefCell::new(vec![Value::Undefined; n]));
        let remaining = Rc::new(RefCell::new(n));
        let rejected = Rc::new(RefCell::new(false));

        for (i, item) in items.into_iter().enumerate() {
            let p = promise_resolve_value(item, &proto, &src);
            let result_for_ok = result.clone();
            let result_for_err = result.clone();
            let vals = values.clone();
            let rem = remaining.clone();
            let rej = rejected.clone();
            let kind2 = kind;

            let on_ok = native_named("combinator-fulfilled", move |_, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                match kind2 {
                    "all" | "allSettled" => {
                        let payload = if kind2 == "all" {
                            v
                        } else {
                            result_object("fulfilled", "value", v)
                        };
                        vals.borrow_mut()[i] = payload;
                        let left = {
                            let mut r = rem.borrow_mut();
                            *r -= 1;
                            *r
                        };
                        if left == 0 && !*rej.borrow() {
                            let arr = make_array(&vals.borrow());
                            settle_fulfilled(&result_for_ok, arr);
                        }
                    }
                    "race" | "any" => {
                        settle_fulfilled(&result_for_ok, v);
                    }
                    _ => {}
                }
                Ok(Value::Undefined)
            });

            let err_vals = values.clone();
            let err_rem = remaining.clone();
            let err_rej = rejected.clone();
            let on_err = native_named("combinator-rejected", move |_, a| {
                let reason = a.first().cloned().unwrap_or(Value::Undefined);
                match kind2 {
                    "allSettled" => {
                        err_vals.borrow_mut()[i] = result_object("rejected", "reason", reason);
                        let left = {
                            let mut r = err_rem.borrow_mut();
                            *r -= 1;
                            *r
                        };
                        if left == 0 {
                            let arr = make_array(&err_vals.borrow());
                            settle_fulfilled(&result_for_err, arr);
                        }
                    }
                    "any" => {
                        let left = {
                            let mut r = err_rem.borrow_mut();
                            *r -= 1;
                            *r
                        };
                        if left == 0 {
                            let err = error_value("AggregateError", "All promises were rejected");
                            set_prop(&err, "errors", make_array(&err_vals.borrow()));
                            settle_rejected(&result_for_err, err);
                        } else {
                            err_vals.borrow_mut()[i] = reason;
                        }
                    }
                    "all" | "race" => {
                        *err_rej.borrow_mut() = true;
                        settle_rejected(&result_for_err, reason);
                    }
                    _ => {}
                }
                Ok(Value::Undefined)
            });

            promise_then_raw(&p, Some(on_ok), Some(on_err), &src);
        }
        Ok(result)
    })
}

// ---------------------------------------------------------------------------
// Coroutine support (used by async/await in `interp`). Kept crate-private so
// the public Promise surface stays small; semantics are the same as the
// regular constructor/statics above.
// ---------------------------------------------------------------------------

/// A fresh pending promise using the installed `Promise.prototype`.
pub(crate) fn new_pending() -> Value {
    new_promise(&promise_proto_global())
}

/// Fulfill a promise directly (no thenable assimilation).
pub(crate) fn fulfill(p: &Value, value: Value) {
    settle_fulfilled(p, value);
}

/// Reject a promise with `reason`.
pub(crate) fn reject(p: &Value, reason: Value) {
    settle_rejected(p, reason);
}

/// Resolve a promise with full thenable assimilation / once-only settle.
pub(crate) fn resolve(p: &Value, value: Value, source: &str) {
    resolve_promise(p, value, source);
}

/// `p.then(on_fulfilled, on_rejected)` at the internal level.
pub(crate) fn then(
    p: &Value,
    on_fulfilled: Option<Value>,
    on_rejected: Option<Value>,
    source: &str,
) -> Value {
    promise_then_raw(p, on_fulfilled, on_rejected, source)
}

/// Equivalent to `Promise.resolve(x)` (identity for our promises).
pub(crate) fn resolve_to_promise(x: Value, source: &str) -> Value {
    promise_resolve_value(x, &promise_proto_global(), source)
}

/// Convert a catchable engine error into a rejection reason value.
pub(crate) fn error_to_reason(e: &JsError) -> Value {
    error_to_value(e.clone())
}
