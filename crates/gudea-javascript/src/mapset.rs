//! `Map` and `Set` (documented subset).
//!
//! # Representation
//!
//! Following [`crate::promise`], a `Map`/`Set` instance is an
//! `ObjectKind::Ordinary` object whose prototype is the real
//! `Map.prototype`/`Set.prototype`. Per-instance entries live in a
//! module-local registry keyed by object identity, and each instance carries
//! one **accessor** marker property (`__gudeaMapState` / `__gudeaSetState`,
//! inserted directly into the property map so it never appears in
//! `Object.keys`/for-in/JSON) that brands the object and validates registry
//! hits. No new `ObjectKind` variant is introduced, so sibling crates that
//! pattern-match on `ObjectKind` are unaffected. Consequences, shared with
//! `Promise` state:
//!
//! - Registry entries are retained for the life of the thread (a dropped
//!   map's state is never unregistered), and entry values are opaque to the
//!   cycle collector in [`crate::gc`]: a host that runs
//!   `collect_garbage` must root map/set contents it cares about via
//!   `Interp::add_gc_root`. Collection never runs implicitly.
//! - `Object.keys(map)`, for-in and `JSON.stringify(map)` see no entries
//!   (spec-correct: entries are not own properties).
//!
//! # Semantics implemented
//!
//! - Constructors require `new` (a plain call is a catchable `TypeError`,
//!   per spec; detection is by whether `this` is the fresh object
//!   `construct` built — its prototype chain contains the installed
//!   prototype and it has no state yet — which also makes
//!   `class M extends Map {}` work). An optional iterable argument is
//!   consumed: arrays, strings, generator/array iterators, other
//!   `Map`/`Set`s and this module's own iterators. `Map` entries must be
//!   objects (`[key, value]` is read via `entry[0]`/`entry[1]`); anything
//!   else is a catchable `TypeError`. `null`/`undefined` means empty.
//! - Key equality is **SameValueZero**: `NaN` equals `NaN`, `+0`/`-0` are
//!   the same key (and `-0` is canonicalized to `+0` on insertion, per
//!   spec), objects compare by identity, primitives by value.
//! - Methods: `get`/`set`/`has`/`delete`/`clear`/`forEach`/`size` (accessor)
//!   for `Map`; `add`/`has`/`delete`/`clear`/`forEach`/`size` for `Set`.
//!   `set`/`add` return the collection (chainable); `delete` returns
//!   whether the key existed. Wrong-receiver calls (including a forged
//!   prototype or a plain object) are catchable `TypeError`s.
//! - `keys()`/`values()`/`entries()` return iterator objects with a working
//!   `next()` (Set's `keys` aliases `values`; `entries` yields `[v, v]`).
//!   The engine has no `Symbol`, so there is no `Symbol.iterator` /
//!   `Symbol.toStringTag` surface (documented omission); the interpreter's
//!   minimal marker-based iteration protocol drives these iterators in
//!   `for...of`, spread and `yield*`, and `for...of` works directly over a
//!   `Map`/`Set` as well. Iterators are *live* views over the entry list
//!   (an entry appended before exhaustion is visited); `Map.prototype.
//!   forEach` walks the live list by index. Deleting entries during
//!   iteration shifts later entries (the list has no holes), which can
//!   skip one entry — a documented divergence from the spec's hole list.

use crate::builtins::{same_value_zero, set_prop};
use crate::env::{BindingKind, Env, EnvRef};
use crate::error::JsError;
use crate::interp::call_raw_with_source;
use crate::span::Span;
use crate::value::{find_property_raw, JsObject, ObjectKind, ObjectRef, Property, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Brand marker stored as an own accessor on every `Map` instance (also the
/// `Object.prototype.toString` tag source in [`crate::value`]).
pub(crate) const MAP_MARKER: &str = "__gudeaMapState";
/// Brand marker stored as an own accessor on every `Set` instance.
pub(crate) const SET_MARKER: &str = "__gudeaSetState";
/// Marker on iterators returned by `Map.prototype.keys/values/entries`.
pub(crate) const MAP_ITERATOR_MARKER: &str = "__gudeaMapIterator";
/// Marker on iterators returned by `Set.prototype.keys/values/entries`.
pub(crate) const SET_ITERATOR_MARKER: &str = "__gudeaSetIterator";

const ITER_KEYS: u8 = 0;
const ITER_VALUES: u8 = 1;
const ITER_ENTRIES: u8 = 2;

type NativeResult = Result<Value, JsError>;

fn type_error(msg: impl Into<String>) -> JsError {
    JsError::type_error(msg, Span::default())
}

struct MapState {
    entries: Vec<(Value, Value)>,
}

struct SetState {
    values: Vec<Value>,
}

thread_local! {
    static MAP_STATES: RefCell<HashMap<usize, Rc<RefCell<MapState>>>> =
        RefCell::new(HashMap::new());
    static SET_STATES: RefCell<HashMap<usize, Rc<RefCell<SetState>>>> =
        RefCell::new(HashMap::new());
}

fn key_of_obj(o: &ObjectRef) -> usize {
    Rc::as_ptr(o) as usize
}

/// Add the brand marker accessor directly to the property map. It is
/// deliberately *not* recorded in `prop_order`, so enumeration
/// (`Object.keys`, for-in, JSON, debug rendering) never sees it.
fn add_marker(obj: &ObjectRef, name: &str) {
    let getter = crate::builtins::native_named("get state", |_, _| Ok(Value::Undefined));
    obj.borrow_mut().props.insert(
        name.to_string(),
        Property::Accessor {
            getter: Some(getter),
            setter: None,
        },
    );
}

fn register_map_on(obj: &ObjectRef) -> Rc<RefCell<MapState>> {
    let st = Rc::new(RefCell::new(MapState {
        entries: Vec::new(),
    }));
    MAP_STATES.with(|m| {
        m.borrow_mut().insert(key_of_obj(obj), st.clone());
    });
    add_marker(obj, MAP_MARKER);
    st
}

fn register_set_on(obj: &ObjectRef) -> Rc<RefCell<SetState>> {
    let st = Rc::new(RefCell::new(SetState { values: Vec::new() }));
    SET_STATES.with(|m| {
        m.borrow_mut().insert(key_of_obj(obj), st.clone());
    });
    add_marker(obj, SET_MARKER);
    st
}

fn branded(v: &Value, marker: &str) -> bool {
    matches!(
        find_property_raw(v, marker),
        Some(Property::Accessor { .. })
    )
}

fn state_of_map(v: &Value) -> Option<Rc<RefCell<MapState>>> {
    let o = match v {
        Value::Object(o) => o,
        _ => return None,
    };
    if !branded(v, MAP_MARKER) {
        return None;
    }
    MAP_STATES.with(|m| m.borrow().get(&key_of_obj(o)).cloned())
}

fn state_of_set(v: &Value) -> Option<Rc<RefCell<SetState>>> {
    let o = match v {
        Value::Object(o) => o,
        _ => return None,
    };
    if !branded(v, SET_MARKER) {
        return None;
    }
    SET_STATES.with(|m| m.borrow().get(&key_of_obj(o)).cloned())
}

/// True when `v` is one of this engine's `Map` instances.
pub fn is_map(v: &Value) -> bool {
    state_of_map(v).is_some()
}

/// True when `v` is one of this engine's `Set` instances.
pub fn is_set(v: &Value) -> bool {
    state_of_set(v).is_some()
}

/// True when `v` is an iterator returned by a `Map`/`Set` prototype method.
pub(crate) fn is_mapset_iterator(v: &Value) -> bool {
    let hit = |marker: &str| {
        matches!(
            find_property_raw(v, marker),
            Some(Property::Data(Value::Bool(true)))
        )
    };
    hit(MAP_ITERATOR_MARKER) || hit(SET_ITERATOR_MARKER)
}

fn map_this(this: &Option<Value>, method: &str) -> Result<Rc<RefCell<MapState>>, JsError> {
    match this {
        Some(v) => state_of_map(v).ok_or_else(|| {
            type_error(format!("Map.prototype.{method} called on a non-Map object"))
        }),
        None => Err(type_error(format!(
            "Map.prototype.{method} called on a non-Map object"
        ))),
    }
}

fn set_this(this: &Option<Value>, method: &str) -> Result<Rc<RefCell<SetState>>, JsError> {
    match this {
        Some(v) => state_of_set(v).ok_or_else(|| {
            type_error(format!("Set.prototype.{method} called on a non-Set object"))
        }),
        None => Err(type_error(format!(
            "Set.prototype.{method} called on a non-Set object"
        ))),
    }
}

/// Spec `CanonicalizeNumericValue` for keys: `-0` becomes `+0`.
fn normalize_key(v: Value) -> Value {
    match v {
        Value::Number(n) if n == 0.0 => Value::Number(0.0),
        other => other,
    }
}

fn map_insert(state: &Rc<RefCell<MapState>>, key: Value, value: Value) {
    let key = normalize_key(key);
    let mut b = state.borrow_mut();
    for e in b.entries.iter_mut() {
        if same_value_zero(&e.0, &key) {
            e.1 = value;
            return;
        }
    }
    b.entries.push((key, value));
}

fn set_insert(state: &Rc<RefCell<SetState>>, value: Value) {
    let value = normalize_key(value);
    let mut b = state.borrow_mut();
    if !b.values.iter().any(|v| same_value_zero(v, &value)) {
        b.values.push(value);
    }
}

fn make_array(items: &[Value]) -> Value {
    let arr = JsObject::array();
    arr.borrow_mut().elements = items.iter().cloned().map(Some).collect();
    Value::Object(arr)
}

fn iterator_result(value: Value, done: bool) -> Value {
    let v = Value::Object(JsObject::ordinary(None));
    set_prop(&v, "value", value);
    set_prop(&v, "done", Value::Bool(done));
    v
}

/// Property read with getter invocation (used for iterator results and
/// constructor entries), keeping the running program's source for spans.
fn get_local(v: &Value, key: &str, source: &str) -> Value {
    match find_property_raw(v, key) {
        Some(Property::Data(x)) => x,
        Some(Property::Accessor {
            getter: Some(g), ..
        }) => call_raw_with_source(&g, v.clone(), vec![], source, Span::default())
            .unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    }
}

fn callable_prop(v: &Value, key: &str, source: &str) -> Option<Value> {
    let f = get_local(v, key, source);
    if f.is_callable() {
        Some(f)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Iterators
// ---------------------------------------------------------------------------

fn make_map_iterator(state: Rc<RefCell<MapState>>, kind: u8) -> Value {
    let cursor = Rc::new(Cell::new(0usize));
    let next = {
        let st = state.clone();
        let cur = cursor.clone();
        crate::builtins::native_named("next", move |_, _| {
            let idx = cur.get();
            let item = {
                let b = st.borrow();
                b.entries.get(idx).cloned()
            };
            match item {
                Some((k, val)) => {
                    cur.set(idx + 1);
                    let out = match kind {
                        ITER_KEYS => k,
                        ITER_ENTRIES => make_array(&[k, val]),
                        _ => val,
                    };
                    Ok(iterator_result(out, false))
                }
                None => Ok(iterator_result(Value::Undefined, true)),
            }
        })
    };
    let iter = JsObject::ordinary(None);
    {
        // Direct inserts (no `prop_order`): `next` lives on the prototype
        // in the spec and the marker is private, so neither enumerates.
        let mut b = iter.borrow_mut();
        b.props.insert("next".to_string(), Property::Data(next));
        b.props.insert(
            MAP_ITERATOR_MARKER.to_string(),
            Property::Data(Value::Bool(true)),
        );
    }
    Value::Object(iter)
}

fn make_set_iterator(state: Rc<RefCell<SetState>>, kind: u8) -> Value {
    let cursor = Rc::new(Cell::new(0usize));
    let next = {
        let st = state.clone();
        let cur = cursor.clone();
        crate::builtins::native_named("next", move |_, _| {
            let idx = cur.get();
            let item = {
                let b = st.borrow();
                b.values.get(idx).cloned()
            };
            match item {
                Some(val) => {
                    cur.set(idx + 1);
                    let out = match kind {
                        ITER_ENTRIES => make_array(&[val.clone(), val]),
                        _ => val,
                    };
                    Ok(iterator_result(out, false))
                }
                None => Ok(iterator_result(Value::Undefined, true)),
            }
        })
    };
    let iter = JsObject::ordinary(None);
    {
        let mut b = iter.borrow_mut();
        b.props.insert("next".to_string(), Property::Data(next));
        b.props.insert(
            SET_ITERATOR_MARKER.to_string(),
            Property::Data(Value::Bool(true)),
        );
    }
    Value::Object(iter)
}

/// Snapshot of what `for...of`/spread iterate for a `Map` (fresh `[k, v]`
/// arrays in insertion order) or a `Set` (values in insertion order).
/// `None` for any other value. Used by the interpreter's `iter_values`.
pub(crate) fn iterable_snapshot(v: &Value) -> Option<Vec<Value>> {
    if let Some(st) = state_of_map(v) {
        let b = st.borrow();
        return Some(
            b.entries
                .iter()
                .map(|(k, val)| make_array(&[k.clone(), val.clone()]))
                .collect(),
        );
    }
    if let Some(st) = state_of_set(v) {
        let b = st.borrow();
        return Some(b.values.clone());
    }
    None
}

/// A live `entries()`-style iterator over a `Map`/`Set` value, for
/// `yield*` delegation. `None` for any other value.
pub(crate) fn make_iterator(v: &Value) -> Option<Value> {
    if let Some(st) = state_of_map(v) {
        return Some(make_map_iterator(st, ITER_ENTRIES));
    }
    if let Some(st) = state_of_set(v) {
        return Some(make_set_iterator(st, ITER_VALUES));
    }
    None
}

/// Drive an engine iterator (`next()` protocol) to exhaustion.
fn drive_iterator(v: &Value, source: &str) -> Result<Vec<Value>, JsError> {
    let mut out = Vec::new();
    loop {
        let next = callable_prop(v, "next", source)
            .ok_or_else(|| type_error("value is not an iterator"))?;
        let r = call_raw_with_source(
            &next,
            v.clone(),
            vec![Value::Undefined],
            source,
            Span::default(),
        )?;
        if !r.is_object() {
            return Err(type_error("iterator.next() did not return an object"));
        }
        if get_local(&r, "done", source).to_boolean() {
            break;
        }
        out.push(get_local(&r, "value", source));
    }
    Ok(out)
}

/// Items of a constructor iterable argument, per the module docs.
/// `undefined`/`null` (already filtered by callers for the first argument)
/// yields an empty list here as well.
fn iterable_items(v: &Value, ctor: &str, source: &str) -> Result<Vec<Value>, JsError> {
    match v {
        Value::Undefined | Value::Null => Ok(Vec::new()),
        Value::String(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
        Value::Object(o) => {
            let is_array = matches!(o.borrow().kind, ObjectKind::Array);
            if is_array {
                return Ok(o
                    .borrow()
                    .elements
                    .iter()
                    .map(|s| s.clone().unwrap_or(Value::Undefined))
                    .collect());
            }
            if let Some(items) = iterable_snapshot(v) {
                return Ok(items);
            }
            if is_mapset_iterator(v) || crate::interp::is_engine_iterator(v) {
                return drive_iterator(v, source);
            }
            Err(type_error(format!("{ctor}: value is not iterable")))
        }
        _ => Err(type_error(format!("{ctor}: value is not iterable"))),
    }
}

// ---------------------------------------------------------------------------
// Constructors (require `new`)
// ---------------------------------------------------------------------------

/// `this` is the object `Interp::construct` built for `new C(...)` exactly
/// when it is not already a branded instance and its prototype chain
/// contains the installed prototype. A plain call binds `this` to the
/// synthetic global object (or a method receiver), neither of which
/// qualifies. Subclass instances qualify through their chain.
fn is_new_instance(this: &Option<Value>, proto: &ObjectRef, already: bool) -> bool {
    match this {
        Some(Value::Object(o)) => !already && crate::value::prototype_chain_contains(o, proto),
        _ => false,
    }
}

fn map_constructor(
    this: Option<Value>,
    args: &[Value],
    proto: &ObjectRef,
    source: &str,
) -> NativeResult {
    let already = matches!(&this, Some(v) if state_of_map(v).is_some());
    if !is_new_instance(&this, proto, already) {
        return Err(type_error("Constructor Map requires 'new'"));
    }
    let instance = this.unwrap();
    let obj = match &instance {
        Value::Object(o) => o.clone(),
        _ => unreachable!("is_new_instance matched an object"),
    };
    let state = register_map_on(&obj);
    if let Some(arg) = args.first() {
        if !arg.is_null() && !arg.is_undefined() {
            for item in iterable_items(arg, "Map", source)? {
                if !item.is_object() {
                    return Err(type_error(
                        "Map constructor: iterator value is not an entry object",
                    ));
                }
                let k = get_local(&item, "0", source);
                let val = get_local(&item, "1", source);
                map_insert(&state, k, val);
            }
        }
    }
    Ok(instance)
}

fn set_constructor(
    this: Option<Value>,
    args: &[Value],
    proto: &ObjectRef,
    source: &str,
) -> NativeResult {
    let already = matches!(&this, Some(v) if state_of_set(v).is_some());
    if !is_new_instance(&this, proto, already) {
        return Err(type_error("Constructor Set requires 'new'"));
    }
    let instance = this.unwrap();
    let obj = match &instance {
        Value::Object(o) => o.clone(),
        _ => unreachable!("is_new_instance matched an object"),
    };
    let state = register_set_on(&obj);
    if let Some(arg) = args.first() {
        if !arg.is_null() && !arg.is_undefined() {
            for item in iterable_items(arg, "Set", source)? {
                set_insert(&state, item);
            }
        }
    }
    Ok(instance)
}

// ---------------------------------------------------------------------------
// Map methods
// ---------------------------------------------------------------------------

fn map_get(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = map_this(&this, "get")?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let b = st.borrow();
    for (k, val) in &b.entries {
        if same_value_zero(k, &needle) {
            return Ok(val.clone());
        }
    }
    Ok(Value::Undefined)
}

fn map_set_method(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = map_this(&this, "set")?;
    let key = args.first().cloned().unwrap_or(Value::Undefined);
    let val = args.get(1).cloned().unwrap_or(Value::Undefined);
    map_insert(&st, key, val);
    Ok(this.unwrap())
}

fn map_has(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = map_this(&this, "has")?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let found = st
        .borrow()
        .entries
        .iter()
        .any(|(k, _)| same_value_zero(k, &needle));
    Ok(Value::Bool(found))
}

fn map_delete(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = map_this(&this, "delete")?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let mut b = st.borrow_mut();
    match b
        .entries
        .iter()
        .position(|(k, _)| same_value_zero(k, &needle))
    {
        Some(i) => {
            b.entries.remove(i);
            Ok(Value::Bool(true))
        }
        None => Ok(Value::Bool(false)),
    }
}

fn map_clear(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let st = map_this(&this, "clear")?;
    st.borrow_mut().entries.clear();
    Ok(Value::Undefined)
}

fn map_for_each(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let st = map_this(&this, "forEach")?;
    let map_value = this.clone().unwrap();
    let cb = args.first().cloned().unwrap_or(Value::Undefined);
    if !cb.is_callable() {
        return Err(type_error(
            "Map.prototype.forEach: callback is not a function",
        ));
    }
    let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
    let mut idx = 0usize;
    loop {
        let pair = {
            let b = st.borrow();
            b.entries.get(idx).cloned()
        };
        match pair {
            Some((k, val)) => {
                idx += 1;
                call_raw_with_source(
                    &cb,
                    this_arg.clone(),
                    vec![val, k, map_value.clone()],
                    source,
                    Span::default(),
                )?;
            }
            None => break,
        }
    }
    Ok(Value::Undefined)
}

fn map_keys(this: Option<Value>, _args: &[Value]) -> NativeResult {
    Ok(make_map_iterator(map_this(&this, "keys")?, ITER_KEYS))
}

fn map_values(this: Option<Value>, _args: &[Value]) -> NativeResult {
    Ok(make_map_iterator(map_this(&this, "values")?, ITER_VALUES))
}

fn map_entries(this: Option<Value>, _args: &[Value]) -> NativeResult {
    Ok(make_map_iterator(map_this(&this, "entries")?, ITER_ENTRIES))
}

fn map_size(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let st = map_this(&this, "size")?;
    let len = st.borrow().entries.len();
    Ok(Value::Number(len as f64))
}

// ---------------------------------------------------------------------------
// Set methods
// ---------------------------------------------------------------------------

fn set_add(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = set_this(&this, "add")?;
    let val = args.first().cloned().unwrap_or(Value::Undefined);
    set_insert(&st, val);
    Ok(this.unwrap())
}

fn set_has(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = set_this(&this, "has")?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let found = st
        .borrow()
        .values
        .iter()
        .any(|v| same_value_zero(v, &needle));
    Ok(Value::Bool(found))
}

fn set_delete(this: Option<Value>, args: &[Value]) -> NativeResult {
    let st = set_this(&this, "delete")?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let mut b = st.borrow_mut();
    match b.values.iter().position(|v| same_value_zero(v, &needle)) {
        Some(i) => {
            b.values.remove(i);
            Ok(Value::Bool(true))
        }
        None => Ok(Value::Bool(false)),
    }
}

fn set_clear(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let st = set_this(&this, "clear")?;
    st.borrow_mut().values.clear();
    Ok(Value::Undefined)
}

fn set_for_each(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let st = set_this(&this, "forEach")?;
    let set_value = this.clone().unwrap();
    let cb = args.first().cloned().unwrap_or(Value::Undefined);
    if !cb.is_callable() {
        return Err(type_error(
            "Set.prototype.forEach: callback is not a function",
        ));
    }
    let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
    let mut idx = 0usize;
    loop {
        let item = {
            let b = st.borrow();
            b.values.get(idx).cloned()
        };
        match item {
            Some(val) => {
                idx += 1;
                // Spec callback signature is (value, value, set).
                call_raw_with_source(
                    &cb,
                    this_arg.clone(),
                    vec![val.clone(), val, set_value.clone()],
                    source,
                    Span::default(),
                )?;
            }
            None => break,
        }
    }
    Ok(Value::Undefined)
}

fn set_values(this: Option<Value>, _args: &[Value]) -> NativeResult {
    Ok(make_set_iterator(set_this(&this, "values")?, ITER_VALUES))
}

fn set_entries(this: Option<Value>, _args: &[Value]) -> NativeResult {
    Ok(make_set_iterator(set_this(&this, "entries")?, ITER_ENTRIES))
}

fn set_size(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let st = set_this(&this, "size")?;
    let len = st.borrow().values.len();
    Ok(Value::Number(len as f64))
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Install an accessor on a prototype object (mirrors the `size` slot style
/// used for `RegExp.prototype` accessors in [`crate::builtins`]).
fn set_accessor(obj: &Value, key: &str, getter: Value) {
    if let Value::Object(o) = obj {
        let mut b = o.borrow_mut();
        if !b.props.contains_key(key) {
            b.prop_order.push(key.to_string());
        }
        b.props.insert(
            key.to_string(),
            Property::Accessor {
                getter: Some(getter),
                setter: None,
            },
        );
    }
}

/// Install the `Map` and `Set` globals with real `.prototype` objects.
/// `source` is captured by `forEach` callbacks and constructor iterables
/// so callback errors keep their original line/column.
pub(crate) fn install(global: &EnvRef, source: &str) {
    let src: Rc<str> = Rc::from(source);

    // ---- Map ---------------------------------------------------------------
    let map_proto = JsObject::ordinary(None);
    let map_proto_val = Value::Object(map_proto.clone());
    set_prop(
        &map_proto_val,
        "get",
        crate::builtins::native_named("get", map_get),
    );
    set_prop(
        &map_proto_val,
        "set",
        crate::builtins::native_named("set", map_set_method),
    );
    set_prop(
        &map_proto_val,
        "has",
        crate::builtins::native_named("has", map_has),
    );
    set_prop(
        &map_proto_val,
        "delete",
        crate::builtins::native_named("delete", map_delete),
    );
    set_prop(
        &map_proto_val,
        "clear",
        crate::builtins::native_named("clear", map_clear),
    );
    {
        let s = src.clone();
        set_prop(
            &map_proto_val,
            "forEach",
            crate::builtins::native_named("forEach", move |this, args| {
                map_for_each(this, args, &s)
            }),
        );
    }
    set_prop(
        &map_proto_val,
        "keys",
        crate::builtins::native_named("keys", map_keys),
    );
    set_prop(
        &map_proto_val,
        "values",
        crate::builtins::native_named("values", map_values),
    );
    set_prop(
        &map_proto_val,
        "entries",
        crate::builtins::native_named("entries", map_entries),
    );
    set_accessor(
        &map_proto_val,
        "size",
        crate::builtins::native_named("get size", map_size),
    );
    let map_ctor_proto = map_proto.clone();
    let s = src.clone();
    let map_ctor = crate::builtins::native_named("Map", move |this, args| {
        map_constructor(this, args, &map_ctor_proto, &s)
    });
    set_prop(&map_ctor, "prototype", map_proto_val.clone());
    set_prop(&map_proto_val, "constructor", map_ctor.clone());
    Env::declare(global, "Map", map_ctor, BindingKind::Builtin);

    // ---- Set ---------------------------------------------------------------
    let set_proto = JsObject::ordinary(None);
    let set_proto_val = Value::Object(set_proto.clone());
    set_prop(
        &set_proto_val,
        "add",
        crate::builtins::native_named("add", set_add),
    );
    set_prop(
        &set_proto_val,
        "has",
        crate::builtins::native_named("has", set_has),
    );
    set_prop(
        &set_proto_val,
        "delete",
        crate::builtins::native_named("delete", set_delete),
    );
    set_prop(
        &set_proto_val,
        "clear",
        crate::builtins::native_named("clear", set_clear),
    );
    {
        let s = src.clone();
        set_prop(
            &set_proto_val,
            "forEach",
            crate::builtins::native_named("forEach", move |this, args| {
                set_for_each(this, args, &s)
            }),
        );
    }
    // Spec: `Set.prototype.keys` is the same function as `values`.
    let set_values_fn = crate::builtins::native_named("values", set_values);
    set_prop(&set_proto_val, "values", set_values_fn.clone());
    set_prop(&set_proto_val, "keys", set_values_fn);
    set_prop(
        &set_proto_val,
        "entries",
        crate::builtins::native_named("entries", set_entries),
    );
    set_accessor(
        &set_proto_val,
        "size",
        crate::builtins::native_named("get size", set_size),
    );
    let set_ctor_proto = set_proto.clone();
    let s = src.clone();
    let set_ctor = crate::builtins::native_named("Set", move |this, args| {
        set_constructor(this, args, &set_ctor_proto, &s)
    });
    set_prop(&set_ctor, "prototype", set_proto_val.clone());
    set_prop(&set_proto_val, "constructor", set_ctor.clone());
    Env::declare(global, "Set", set_ctor, BindingKind::Builtin);
}
