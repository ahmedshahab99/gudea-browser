//! Standard-library builtins for the GUDEA JavaScript interpreter.
//!
//! This module supplies the **deterministic, testable subset** of the ECMAScript
//! builtin library described in [`crate::interp`]:
//!
//! - `Array.prototype`: `map`, `filter`, `reduce`, `forEach`, `push`, `pop`,
//!   `join`, `slice`, `indexOf`, `includes`.
//! - `String.prototype`: `charAt`, `indexOf`, `slice`, `substring`, `split`,
//!   `toUpperCase`, `toLowerCase`, `trim`, `repeat`.
//! - `Object`: `keys`, `values`, `entries`, `assign`, `create`,
//!   `getPrototypeOf`, `setPrototypeOf` (see "Prototype statics" below for
//!   the exact descriptor subset and cycle semantics; `Map`/`Set` live in
//!   [`crate::mapset`]).
//! - `Math`: `abs`, `min`, `max`, `floor`, `ceil`, `round`, `pow`, `sqrt`,
//!   `sign`, `trunc`. **`Math.random` is deliberately absent.**
//! - Global conversion functions `Number`, `Boolean`, `String` and `Array.isArray`.
//!
//! # Design notes (honest divergences)
//!
//! Primitive strings and arrays do not have real prototype objects in this
//! value model. Methods are resolved by *name lookup* in
//! [`crate::interp::get_property`] via [`lookup_string_method`] /
//! [`lookup_array_method`]; own properties still shadow builtins. Array holes
//! are skipped by the callback methods (spec behavior) and string indices are
//! Unicode scalar values, not UTF-16 code units (the existing documented
//! divergence of this engine). `Object.assign` copies own data properties and
//! does not invoke inherited setters (property attributes are **Planned**).
//! `new Number(x)` / `new Boolean(x)` / `new String(x)` are not boxed — the
//! call forms (`Number(x)`, ...) are the supported conversion surface.
//!
//! Errors produced by these builtins carry a default span at creation; the
//! interpreter's call path overwrites it with the actual call-site span so
//! line/column information is preserved. Errors thrown *inside* a user
//! callback invoked by a builtin are evaluated with a fresh interpreter that
//! shares the original source, so their locations remain correct.

use crate::env::{BindingKind, Env, EnvRef};
use crate::error::{JsError, JsErrorKind};
use crate::interp::call_raw_with_source;
use crate::regexp::{RegExpData, RegExpRef};
use crate::span::Span;
use crate::value::{find_property_raw, JsObject, NativeFn, ObjectKind, ObjectRef, Property, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

type NativeResult = Result<Value, JsError>;

fn native(name: &str, f: impl Fn(Option<Value>, &[Value]) -> NativeResult + 'static) -> Value {
    native_named(name, f)
}

/// Like [`native`], but visible to sibling modules (`json`) that need to
/// create native callables for their installed globals.
pub(crate) fn native_named(
    name: &str,
    f: impl Fn(Option<Value>, &[Value]) -> NativeResult + 'static,
) -> Value {
    Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: name.to_string(),
            func: Rc::new(f),
        })),
    ))
}

fn type_error(msg: impl Into<String>) -> JsError {
    JsError::type_error(msg, Span::default())
}

fn range_error(msg: impl Into<String>) -> JsError {
    JsError::range_error(msg, Span::default())
}

/// Set an own data property directly (used to decorate static namespaces).
pub(crate) fn set_prop(obj: &Value, key: &str, value: Value) {
    if let Value::Object(o) = obj {
        let mut b = o.borrow_mut();
        if !b.props.contains_key(key) {
            b.prop_order.push(key.to_string());
        }
        b.props.insert(key.to_string(), Property::Data(value));
    }
}

/// Set an own accessor property directly (used for RegExp.prototype slots).
fn set_accessor(obj: &Value, key: &str, getter: Option<Value>, setter: Option<Value>) {
    if let Value::Object(o) = obj {
        let mut b = o.borrow_mut();
        if !b.props.contains_key(key) {
            b.prop_order.push(key.to_string());
        }
        b.props
            .insert(key.to_string(), Property::Accessor { getter, setter });
    }
}

fn this_array(this: Option<Value>, method: &str) -> Result<ObjectRef, JsError> {
    match this {
        Some(Value::Object(o)) if matches!(o.borrow().kind, ObjectKind::Array) => Ok(o),
        _ => Err(type_error(format!(
            "Array.prototype.{method} called on a non-array"
        ))),
    }
}

fn this_string(this: Option<Value>, method: &str) -> Result<String, JsError> {
    match this {
        Some(Value::String(s)) => Ok(s.to_string()),
        _ => Err(type_error(format!(
            "String.prototype.{method} called on a non-string"
        ))),
    }
}

fn arg_number(args: &[Value], index: usize, default: f64) -> Result<f64, JsError> {
    match args.get(index) {
        Some(v) => v.to_number(),
        None => Ok(default),
    }
}

/// JS-style index normalization for a possibly negative / fractional number.
fn relative_index(n: f64, len: usize) -> usize {
    if n.is_nan() || n == f64::NEG_INFINITY {
        return 0;
    }
    if n == f64::INFINITY {
        return len;
    }
    let i = n.trunc() as i64;
    if i < 0 {
        (len as i64 + i).max(0) as usize
    } else {
        (i as usize).min(len)
    }
}

fn clamp_index(n: f64, len: usize) -> usize {
    if n.is_nan() {
        return 0;
    }
    if n <= 0.0 {
        return 0;
    }
    if n.is_infinite() {
        return len;
    }
    (n.trunc() as usize).min(len)
}

pub(crate) fn same_value_zero(a: &Value, b: &Value) -> bool {
    if let (Value::Number(x), Value::Number(y)) = (a, b) {
        if x.is_nan() && y.is_nan() {
            return true;
        }
    }
    a.strict_equals(b)
}

/// Invoke a user callback with the engine source so nested errors keep their
/// line/column. `this_arg` is the caller-supplied `this` (Undefined when absent).
fn call_callback(
    callback: &Value,
    this_arg: Value,
    args: Vec<Value>,
    source: &str,
) -> NativeResult {
    if !callback.is_callable() {
        return Err(type_error("callback is not a function"));
    }
    call_raw_with_source(callback, this_arg, args, source, Span::default())
}

/// Own enumerable keys: integer indices ascending, then insertion order.
fn own_keys(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match v {
        Value::Object(o) => {
            let b = o.borrow();
            for i in 0..b.elements.len() {
                if b.elements[i].is_some() {
                    out.push(i.to_string());
                }
            }
            for k in &b.prop_order {
                if !out.contains(k) {
                    out.push(k.clone());
                }
            }
        }
        Value::String(s) => {
            for i in 0..s.chars().count() {
                out.push(i.to_string());
            }
        }
        _ => {}
    }
    out
}

fn get_raw(v: &Value, key: &str) -> Value {
    match find_property_raw(v, key) {
        Some(Property::Data(x)) => x,
        Some(Property::Accessor {
            getter: Some(g), ..
        }) => call_raw_with_source(&g, v.clone(), vec![], "", Span::default())
            .unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    }
}

// ---------------------------------------------------------------------------
// Array methods (resolved by name for ObjectKind::Array values)
// ---------------------------------------------------------------------------

/// Look up an array instance method by name, returning a fresh native callable.
pub(crate) fn lookup_array_method(key: &str, source: &str) -> Option<Value> {
    let src: Rc<str> = Rc::from(source);
    let f = match key {
        "map" => native("map", move |this, args| array_map(this, args, &src)),
        "filter" => native("filter", move |this, args| array_filter(this, args, &src)),
        "reduce" => native("reduce", move |this, args| array_reduce(this, args, &src)),
        "forEach" => native("forEach", move |this, args| array_foreach(this, args, &src)),
        "push" => native("push", move |this, args| array_push(this, args)),
        "pop" => native("pop", move |this, _args| array_pop(this)),
        "join" => native("join", move |this, args| array_join(this, args)),
        "slice" => native("slice", move |this, args| array_slice(this, args)),
        "indexOf" => native("indexOf", move |this, args| {
            array_index_of(this, args, false)
        }),
        "includes" => native("includes", move |this, args| {
            array_index_of(this, args, true)
        }),
        _ => return None,
    };
    Some(f)
}

fn array_map(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let o = this_array(this, "map")?;
    let callback = args.first().cloned().unwrap_or(Value::Undefined);
    if !callback.is_callable() {
        return Err(type_error(
            "Array.prototype.map: callback is not a function",
        ));
    }
    let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
    let len = o.borrow().elements.len();
    let out = JsObject::array();
    for i in 0..len {
        let element = o.borrow().elements.get(i).cloned().flatten();
        match element {
            Some(v) => {
                let r = call_callback(
                    &callback,
                    this_arg.clone(),
                    vec![v, Value::Number(i as f64), Value::Object(o.clone())],
                    source,
                )?;
                out.borrow_mut().elements.push(Some(r));
            }
            None => out.borrow_mut().elements.push(None),
        }
    }
    Ok(Value::Object(out))
}

fn array_filter(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let o = this_array(this, "filter")?;
    let callback = args.first().cloned().unwrap_or(Value::Undefined);
    if !callback.is_callable() {
        return Err(type_error(
            "Array.prototype.filter: callback is not a function",
        ));
    }
    let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
    let len = o.borrow().elements.len();
    let out = JsObject::array();
    for i in 0..len {
        if let Some(v) = o.borrow().elements.get(i).cloned().flatten() {
            let r = call_callback(
                &callback,
                this_arg.clone(),
                vec![v.clone(), Value::Number(i as f64), Value::Object(o.clone())],
                source,
            )?;
            if r.to_boolean() {
                out.borrow_mut().elements.push(Some(v));
            }
        }
    }
    Ok(Value::Object(out))
}

fn array_foreach(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let o = this_array(this, "forEach")?;
    let callback = args.first().cloned().unwrap_or(Value::Undefined);
    if !callback.is_callable() {
        return Err(type_error(
            "Array.prototype.forEach: callback is not a function",
        ));
    }
    let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
    let len = o.borrow().elements.len();
    for i in 0..len {
        if let Some(v) = o.borrow().elements.get(i).cloned().flatten() {
            call_callback(
                &callback,
                this_arg.clone(),
                vec![v, Value::Number(i as f64), Value::Object(o.clone())],
                source,
            )?;
        }
    }
    Ok(Value::Undefined)
}

fn array_reduce(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let o = this_array(this, "reduce")?;
    let callback = args.first().cloned().unwrap_or(Value::Undefined);
    if !callback.is_callable() {
        return Err(type_error(
            "Array.prototype.reduce: callback is not a function",
        ));
    }
    let len = o.borrow().elements.len();
    let mut index = 0usize;
    let mut acc = if args.len() >= 2 {
        args[1].clone()
    } else {
        loop {
            if index >= len {
                return Err(type_error("Reduce of empty array with no initial value"));
            }
            if let Some(v) = o.borrow().elements.get(index).cloned().flatten() {
                index += 1;
                break v;
            }
            index += 1;
        }
    };
    let this_arg = Value::Undefined; // reduce has no thisArg
    while index < len {
        let element = o.borrow().elements.get(index).cloned().flatten();
        if let Some(v) = element {
            acc = call_callback(
                &callback,
                this_arg.clone(),
                vec![
                    acc,
                    v,
                    Value::Number(index as f64),
                    Value::Object(o.clone()),
                ],
                source,
            )?;
        }
        index += 1;
    }
    Ok(acc)
}

fn array_push(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_array(this, "push")?;
    let mut b = o.borrow_mut();
    for v in args {
        b.elements.push(Some(v.clone()));
    }
    Ok(Value::Number(b.elements.len() as f64))
}

fn array_pop(this: Option<Value>) -> NativeResult {
    let o = this_array(this, "pop")?;
    let mut b = o.borrow_mut();
    Ok(match b.elements.pop() {
        Some(Some(v)) => v,
        _ => Value::Undefined,
    })
}

fn array_join(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_array(this, "join")?;
    let sep = match args.first() {
        Some(v) if !v.is_undefined() => v.to_js_string()?,
        _ => ",".to_string(),
    };
    let b = o.borrow();
    let mut parts: Vec<String> = Vec::with_capacity(b.elements.len());
    for slot in &b.elements {
        parts.push(match slot {
            None | Some(Value::Undefined) | Some(Value::Null) => String::new(),
            Some(v) => v.to_js_string()?,
        });
    }
    Ok(Value::str(parts.join(&sep)))
}

fn array_slice(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_array(this, "slice")?;
    let len = o.borrow().elements.len();
    let start = relative_index(arg_number(args, 0, 0.0)?, len);
    let end = match args.get(1) {
        Some(v) => relative_index(v.to_number()?, len),
        None => len,
    };
    let out = JsObject::array();
    {
        let b = o.borrow();
        let mut outb = out.borrow_mut();
        for i in start..end.max(start) {
            outb.elements.push(b.elements.get(i).cloned().flatten());
        }
    }
    Ok(Value::Object(out))
}

fn array_index_of(this: Option<Value>, args: &[Value], is_includes: bool) -> NativeResult {
    let o = this_array(this, if is_includes { "includes" } else { "indexOf" })?;
    let needle = args.first().cloned().unwrap_or(Value::Undefined);
    let len = o.borrow().elements.len();
    let from = relative_index(arg_number(args, 1, 0.0)?, len);
    let b = o.borrow();
    for i in from..len {
        match b.elements.get(i).cloned().flatten() {
            Some(v) => {
                let hit = if is_includes {
                    same_value_zero(&v, &needle)
                } else {
                    v.strict_equals(&needle)
                };
                if hit {
                    return Ok(if is_includes {
                        Value::Bool(true)
                    } else {
                        Value::Number(i as f64)
                    });
                }
            }
            None => {
                if is_includes && same_value_zero(&Value::Undefined, &needle) {
                    return Ok(Value::Bool(true));
                }
            }
        }
    }
    Ok(if is_includes {
        Value::Bool(false)
    } else {
        Value::Number(-1.0)
    })
}

// ---------------------------------------------------------------------------
// String methods (resolved by name for string primitives)
// ---------------------------------------------------------------------------

/// Look up a string instance method by name, returning a fresh native callable.
pub(crate) fn lookup_string_method(key: &str, _source: &str) -> Option<Value> {
    let f = match key {
        "charAt" => native("charAt", move |this, args| string_char_at(this, args)),
        "indexOf" => native("indexOf", move |this, args| string_index_of(this, args)),
        "slice" => native("slice", move |this, args| string_slice(this, args, false)),
        "substring" => native("substring", move |this, args| {
            string_slice(this, args, true)
        }),
        "split" => native("split", move |this, args| string_split(this, args)),
        "toUpperCase" => native("toUpperCase", move |this, _| {
            Ok(Value::str(this_string(this, "toUpperCase")?.to_uppercase()))
        }),
        "toLowerCase" => native("toLowerCase", move |this, _| {
            Ok(Value::str(this_string(this, "toLowerCase")?.to_lowercase()))
        }),
        "trim" => native("trim", move |this, _| {
            Ok(Value::str(this_string(this, "trim")?.trim().to_string()))
        }),
        "repeat" => native("repeat", move |this, args| string_repeat(this, args)),
        "match" => native("match", move |this, args| string_match(this, args)),
        "search" => native("search", move |this, args| string_search(this, args)),
        "replace" => native("replace", move |this, args| string_replace(this, args)),
        _ => return None,
    };
    Some(f)
}

fn string_char_at(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "charAt")?;
    let chars: Vec<char> = s.chars().collect();
    // ECMA-262 `String.prototype.charAt`: ToIntegerOrInfinity(index) is
    // clamped to [0, length], but `charAt` returns "" for *any* out-of-range
    // index — negative indices (e.g. -1) do NOT wrap from the end the way
    // `slice` does. +Infinity clamps to length, which is already out of range.
    let n = arg_number(args, 0, 0.0)?;
    if n < 0.0 {
        return Ok(Value::str(String::new()));
    }
    let pos = clamp_index(n, chars.len());
    Ok(Value::str(
        chars.get(pos).map(|c| c.to_string()).unwrap_or_default(),
    ))
}

fn string_index_of(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "indexOf")?;
    let needle = match args.first() {
        Some(v) => v.to_js_string()?,
        None => "undefined".to_string(),
    };
    let hay: Vec<char> = s.chars().collect();
    let pat: Vec<char> = needle.chars().collect();
    let len = hay.len();
    let from = match args.get(1) {
        Some(v) => {
            let n = v.to_number()?;
            if n.is_nan() {
                0
            } else {
                (n.trunc().max(0.0) as usize).min(len)
            }
        }
        None => 0,
    };
    if pat.is_empty() {
        return Ok(Value::Number(from as f64));
    }
    if pat.len() > len {
        return Ok(Value::Number(-1.0));
    }
    for i in from..=len - pat.len() {
        if hay[i..i + pat.len()] == pat[..] {
            return Ok(Value::Number(i as f64));
        }
    }
    Ok(Value::Number(-1.0))
}

fn string_slice(this: Option<Value>, args: &[Value], substring: bool) -> NativeResult {
    let method = if substring { "substring" } else { "slice" };
    let s = this_string(this, method)?;
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let a = arg_number(args, 0, 0.0)?;
    let b = args.get(1).map(|v| v.to_number()).transpose()?;
    let (start, end) = if substring {
        let st = clamp_index(a, len);
        let en = match b {
            Some(n) => clamp_index(n, len),
            None => len,
        };
        (st.min(en), st.max(en))
    } else {
        (
            relative_index(a, len),
            match b {
                Some(n) => relative_index(n, len),
                None => len,
            },
        )
    };
    Ok(Value::str(
        chars[start..end.max(start)]
            .iter()
            .copied()
            .collect::<String>(),
    ))
}

fn string_split(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "split")?;
    let chars: Vec<char> = s.chars().collect();
    let limit = match args.get(1) {
        Some(v) => {
            let n = v.to_number()?;
            if n.is_nan() {
                usize::MAX
            } else {
                n.trunc().max(0.0) as usize
            }
        }
        None => usize::MAX,
    };
    if limit == 0 {
        return Ok(Value::Object(JsObject::array()));
    }
    let sep: Vec<char> = match args.first() {
        Some(v) if !v.is_undefined() => v.to_js_string()?.chars().collect(),
        _ => Vec::new(),
    };
    let out = JsObject::array();
    if sep.is_empty() {
        for c in chars.into_iter().take(limit) {
            out.borrow_mut()
                .elements
                .push(Some(Value::str(c.to_string())));
        }
        return Ok(Value::Object(out));
    }
    let mut start = 0usize;
    let mut i = 0usize;
    while i + sep.len() <= chars.len() {
        if chars[i..i + sep.len()] == sep[..] {
            out.borrow_mut().elements.push(Some(Value::str(
                chars[start..i].iter().copied().collect::<String>(),
            )));
            if out.borrow().elements.len() >= limit {
                return Ok(Value::Object(out));
            }
            i += sep.len();
            start = i;
        } else {
            i += 1;
        }
    }
    out.borrow_mut().elements.push(Some(Value::str(
        chars[start..].iter().copied().collect::<String>(),
    )));
    Ok(Value::Object(out))
}

fn string_repeat(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "repeat")?;
    let count = arg_number(args, 0, 0.0)?;
    if count.is_nan() || count == 0.0 {
        return Ok(Value::str(""));
    }
    // ECMA-262: negative (including -0.5 after truncation) and infinite
    // counts are RangeError; NaN and zero yield the empty string.
    if count < 0.0 || !count.is_finite() {
        return Err(range_error("Invalid count value"));
    }
    let n = count.trunc() as usize;
    Ok(Value::str(s.repeat(n)))
}

// ---------------------------------------------------------------------------
// String.prototype.match / search / replace (backed by the RegExp engine)
// ---------------------------------------------------------------------------

/// Build a fresh matcher from a `match`/`search`/`replace` argument. A RegExp
/// object supplies its own source + flags; any other value is converted to a
/// string and used as an unflagged pattern (per ECMA-262).
fn regexp_from_arg(v: Option<&Value>, method: &str) -> Result<RegExpData, JsError> {
    let (pattern, flags) = match v {
        Some(Value::Object(o)) if matches!(o.borrow().kind, ObjectKind::RegExp(_)) => {
            let re = match &o.borrow().kind {
                ObjectKind::RegExp(re) => re.clone(),
                _ => unreachable!("checked above"),
            };
            let b = re.borrow();
            (b.source_text().to_string(), b.flags_string())
        }
        Some(v) if !v.is_undefined() => (v.to_js_string()?, String::new()),
        _ => ("undefined".to_string(), String::new()),
    };
    RegExpData::new(&pattern, &flags)
        .map_err(|msg| JsError::new(JsErrorKind::SyntaxError, msg, Span::default()))
        .map_err(|e| {
            let mut e = e;
            e.message = format!("String.prototype.{method}: {}", e.message);
            e
        })
}

fn char_slice(chars: &[char], range: Option<(usize, usize)>) -> Value {
    match range {
        Some((a, z)) if a <= z && z <= chars.len() => {
            Value::str(chars[a..z].iter().collect::<String>())
        }
        _ => Value::Undefined,
    }
}

/// Build the array returned by `RegExp.prototype.exec` and non-global `match`.
fn regexp_match_array(input: &str, m: &crate::regexp::MatchResult) -> Value {
    let chars: Vec<char> = input.chars().collect();
    let arr = JsObject::array();
    {
        let mut b = arr.borrow_mut();
        for range in &m.captures {
            b.elements.push(Some(char_slice(&chars, *range)));
        }
        for (key, value) in [
            ("index", Value::Number(m.start as f64)),
            ("input", Value::str(input.to_string())),
            ("groups", Value::Undefined),
        ] {
            b.prop_order.push(key.to_string());
            b.props.insert(key.to_string(), Property::Data(value));
        }
    }
    Value::Object(arr)
}

fn string_match(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "match")?;
    let mut re = regexp_from_arg(args.first(), "match")?;
    if re.flags().global {
        re.set_last_index(0);
        let mut matches = Vec::new();
        while let Some(m) = re.exec(&s) {
            matches.push(Value::str(
                s.chars()
                    .skip(m.start)
                    .take(m.end - m.start)
                    .collect::<String>(),
            ));
        }
        if matches.is_empty() {
            Ok(Value::Null)
        } else {
            Ok(make_array(&matches))
        }
    } else {
        match re.exec(&s) {
            Some(m) => Ok(regexp_match_array(&s, &m)),
            None => Ok(Value::Null),
        }
    }
}

fn string_search(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "search")?;
    let mut re = regexp_from_arg(args.first(), "search")?;
    // `search` ignores `lastIndex` and the global flag.
    re.set_last_index(0);
    match re.exec(&s) {
        Some(m) => Ok(Value::Number(m.start as f64)),
        None => Ok(Value::Number(-1.0)),
    }
}

fn string_replace(this: Option<Value>, args: &[Value]) -> NativeResult {
    let s = this_string(this, "replace")?;
    let mut re = regexp_from_arg(args.first(), "replace")?;
    let global = re.flags().global;
    let replacement = match args.get(1) {
        Some(v) => v.to_js_string()?,
        None => "undefined".to_string(),
    };
    re.set_last_index(0);
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut last_end = 0usize;
    loop {
        let m = match re.exec(&s) {
            Some(m) => m,
            None => break,
        };
        if m.start < last_end {
            break;
        }
        out.extend(chars[last_end..m.start].iter());
        out.push_str(&expand_replacement(&replacement, &chars, &m));
        if m.start == m.end {
            // Zero-length match: emit one character so a global replace makes
            // progress (documented in RegExpData::exec too).
            if m.end >= chars.len() {
                last_end = m.end;
                break;
            }
            out.push(chars[m.end]);
            last_end = m.end + 1;
        } else {
            last_end = m.end;
        }
        if !global {
            break;
        }
    }
    out.extend(chars[last_end.min(chars.len())..].iter());
    Ok(Value::str(out))
}

/// Expand `$&`, `` $` ``, `$'`, `$$` and `$1`..`$9` in a replacement string.
fn expand_replacement(rep: &str, input: &[char], m: &crate::regexp::MatchResult) -> String {
    let whole: String = input[m.start.min(input.len())..m.end.min(input.len())]
        .iter()
        .collect();
    let before: String = input[..m.start.min(input.len())].iter().collect();
    let after: String = input[m.end.min(input.len())..].iter().collect();
    let bytes = rep.as_bytes();
    let mut out = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'$' => out.push('$'),
                b'&' => out.push_str(&whole),
                b'`' => out.push_str(&before),
                b'\'' => out.push_str(&after),
                b'1'..=b'9' => {
                    let idx = (bytes[i + 1] - b'0') as usize;
                    if let Some(range) = m.captures.get(idx).copied().flatten() {
                        out.extend(input[range.0..range.1.min(input.len())].iter());
                    } else {
                        out.push('$');
                        out.push(bytes[i + 1] as char);
                    }
                }
                other => {
                    out.push('$');
                    out.push(other as char);
                }
            }
            i += 2;
        } else {
            let c = rep[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Object statics
// ---------------------------------------------------------------------------

fn object_keys(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let src = args.first().cloned().unwrap_or(Value::Undefined);
    let keys: Vec<Value> = own_keys(&src).into_iter().map(Value::str).collect();
    Ok(make_array(&keys))
}

fn object_values(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let src = args.first().cloned().unwrap_or(Value::Undefined);
    let values: Vec<Value> = own_keys(&src).iter().map(|k| get_raw(&src, k)).collect();
    Ok(make_array(&values))
}

fn object_entries(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let src = args.first().cloned().unwrap_or(Value::Undefined);
    let entries: Vec<Value> = own_keys(&src)
        .iter()
        .map(|k| make_array(&[Value::str(k.clone()), get_raw(&src, k)]))
        .collect();
    Ok(make_array(&entries))
}

fn object_assign(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let target = match args.first() {
        Some(Value::Object(o)) => Value::Object(o.clone()),
        Some(Value::Undefined) | Some(Value::Null) | None => {
            return Err(type_error("Cannot convert undefined or null to object"));
        }
        _ => return Err(type_error("Object.assign target must be an object")),
    };
    for src in &args[1..] {
        if !matches!(src, Value::Object(_)) {
            continue; // null/undefined sources are ignored
        }
        for k in own_keys(src) {
            let v = get_raw(src, &k);
            if let Value::Object(o) = &target {
                let mut b = o.borrow_mut();
                if !b.props.contains_key(&k) && find_index(&k).is_none() {
                    b.prop_order.push(k.clone());
                }
                if let Some(idx) = find_index(&k) {
                    if b.elements.len() <= idx {
                        b.elements.resize(idx + 1, None);
                    }
                    b.elements[idx] = Some(v);
                } else {
                    b.props.insert(k, Property::Data(v));
                }
            }
        }
    }
    Ok(target)
}

// ---------------------------------------------------------------------------
// Object prototype statics: create / getPrototypeOf / setPrototypeOf
// ---------------------------------------------------------------------------
//
// Exact subset and semantics (honest divergences):
//
// - `Object.create(proto[, propertiesObject])`: `proto` must be an object or
//   `null`, otherwise a catchable `TypeError` (a missing argument counts as
//   `undefined` and is likewise a `TypeError`). The optional
//   `propertiesObject` supports plain *data* descriptors: each own key's
//   descriptor must be an object and only its `value` is read (default
//   `undefined`). This engine has no property-attribute storage at all
//   (writable/enumerable/configurable are **Planned** everywhere), so a
//   descriptor that asks for anything the engine cannot represent —
//   `enumerable: false`, `writable: false`, `configurable: false`, any
//   `get`/`set` attribute, or an accessor `value` — fails with a clear
//   catchable `TypeError` ("... is not supported") instead of being silently
//   ignored. Attributes spelled `true` are accepted because engine data
//   properties are always enumerable/writable/configurable in behavior.
//   Non-object `propertiesObject` values (other than `undefined`, which
//   means "no properties") are a `TypeError`.
// - `Object.getPrototypeOf(obj)`: `obj` must be an object, otherwise a
//   catchable `TypeError` (modern ECMA-262; there are no wrapper objects to
//   fall back to, and this engine has no real `Object.prototype` object —
//   ordinary literals have a null prototype link, a pre-existing model
//   divergence, so `Object.getPrototypeOf({})` is `null` here).
// - `Object.setPrototypeOf(obj, proto)`: non-object `obj`, or a `proto`
//   that is neither an object nor `null`, is a catchable `TypeError`. On
//   success it returns `obj`. If the new prototype chain would contain
//   `obj` (a cycle), it returns `false` and leaves the prototype unchanged
//   — the ECMA-262 `OrdinarySetPrototypeOf` result — rather than throwing.
//   There are no integrity levels (`preventExtensions`/`freeze` are
//   **Planned**), so extensibility never makes this return `false`.

/// Define an own data property directly, bypassing setters and the
/// `__proto__` legacy path (so a `"__proto__"` key from
/// `Object.create(proto, { "__proto__": { value: x } })` is a plain own
/// property, per spec `DefineProperty` semantics). Array-index keys go to
/// the `elements` path, matching `set_property` in the interpreter.
fn define_own_data(obj: &ObjectRef, key: &str, value: Value) {
    let mut b = obj.borrow_mut();
    if let Some(idx) = crate::value::parse_array_index(key) {
        let idx = idx as usize;
        if idx >= b.elements.len() {
            b.elements.resize(idx + 1, None);
        }
        b.elements[idx] = Some(value);
    } else {
        if !b.props.contains_key(key) {
            b.prop_order.push(key.to_string());
        }
        b.props.insert(key.to_string(), Property::Data(value));
    }
}

/// Own property lookup for descriptor objects (no prototype walk): returns
/// the raw [`Property`] stored directly on `desc`.
fn own_property(desc: &Value, key: &str) -> Option<Property> {
    match desc {
        Value::Object(o) => o.borrow().props.get(key).cloned(),
        _ => None,
    }
}

/// Reject descriptor attributes this engine cannot represent (see the
/// section comment above). `value` presence itself is fine.
fn validate_descriptor(desc: &Value, key: &str) -> Result<(), JsError> {
    let unsupported = |attr: &str| {
        type_error(format!(
            "Object.create: descriptor attribute '{attr}' for property '{key}' \
             is not supported (property attributes are Planned)"
        ))
    };
    // Accessor descriptors are not supported at all.
    for attr in ["get", "set"] {
        if own_property(desc, attr).is_some() {
            return Err(unsupported(attr));
        }
    }
    if matches!(own_property(desc, "value"), Some(Property::Accessor { .. })) {
        return Err(type_error(format!(
            "Object.create: accessor descriptor for property '{key}' \
             is not supported (property attributes are Planned)"
        )));
    }
    // Engine data properties behave as enumerable+writable+configurable, so
    // only an explicit `false` (or an accessor form) is unrepresentable.
    for attr in ["enumerable", "writable", "configurable"] {
        match own_property(desc, attr) {
            None => {}
            Some(Property::Data(v)) => {
                if !v.to_boolean() {
                    return Err(unsupported(attr));
                }
            }
            Some(Property::Accessor { .. }) => return Err(unsupported(attr)),
        }
    }
    Ok(())
}

fn object_create(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let proto = match args.first() {
        Some(Value::Object(p)) => Some(p.clone()),
        Some(Value::Null) => None,
        _ => {
            return Err(type_error(
                "Object.create: prototype must be an object or null",
            ))
        }
    };
    let obj = JsObject::ordinary(proto);
    match args.get(1) {
        None | Some(Value::Undefined) => {}
        Some(props @ Value::Object(_)) => {
            // Validate every descriptor before defining any (spec DefineProperties).
            let mut defs: Vec<(String, Value)> = Vec::new();
            for k in own_keys(props) {
                let desc = get_raw(props, &k);
                if !desc.is_object() {
                    return Err(type_error(format!(
                        "Object.create: property descriptor for '{k}' must be an object"
                    )));
                }
                validate_descriptor(&desc, &k)?;
                let v = get_raw(&desc, "value");
                defs.push((k, v));
            }
            for (k, v) in defs {
                define_own_data(&obj, &k, v);
            }
        }
        Some(_) => {
            return Err(type_error(
                "Object.create: properties object must be an object",
            ))
        }
    }
    Ok(Value::Object(obj))
}

fn object_get_prototype_of(_this: Option<Value>, args: &[Value]) -> NativeResult {
    match args.first() {
        Some(Value::Object(o)) => Ok(match o.borrow().proto.clone() {
            Some(p) => Value::Object(p),
            None => Value::Null,
        }),
        _ => Err(type_error(
            "Object.getPrototypeOf: argument must be an object",
        )),
    }
}

fn object_set_prototype_of(_this: Option<Value>, args: &[Value]) -> NativeResult {
    let target = match args.first() {
        Some(Value::Object(o)) => o.clone(),
        _ => {
            return Err(type_error(
                "Object.setPrototypeOf: target must be an object",
            ))
        }
    };
    let proto = match args.get(1) {
        Some(Value::Object(p)) => Some(p.clone()),
        Some(Value::Null) => None,
        _ => {
            return Err(type_error(
                "Object.setPrototypeOf: prototype must be an object or null",
            ))
        }
    };
    // Cycle: spec `OrdinarySetPrototypeOf` fails with `false`, not a throw;
    // the current prototype is left unchanged.
    if crate::value::would_create_proto_cycle(&target, &proto) {
        return Ok(Value::Bool(false));
    }
    target.borrow_mut().proto = proto;
    Ok(Value::Object(target))
}

fn find_index(key: &str) -> Option<usize> {
    crate::value::parse_array_index(key).map(|i| i as usize)
}

fn make_array(items: &[Value]) -> Value {
    let arr = JsObject::array();
    arr.borrow_mut().elements = items.iter().cloned().map(Some).collect();
    Value::Object(arr)
}

// ---------------------------------------------------------------------------
// Math (deterministic only — no random)
// ---------------------------------------------------------------------------

fn math_binary(name: &str, f: impl Fn(f64, f64) -> f64 + 'static) -> Value {
    native(name, move |_this, args| {
        let a = arg_number(args, 0, f64::NAN)?;
        let b = arg_number(args, 1, f64::NAN)?;
        Ok(Value::Number(f(a, b)))
    })
}

fn math_unary(name: &str, f: impl Fn(f64) -> f64 + 'static) -> Value {
    native(name, move |_this, args| {
        let a = arg_number(args, 0, f64::NAN)?;
        Ok(Value::Number(f(a)))
    })
}

fn math_min(_this: Option<Value>, args: &[Value]) -> NativeResult {
    if args.is_empty() {
        return Ok(Value::Number(f64::INFINITY));
    }
    let mut best = f64::INFINITY;
    for v in args {
        let n = v.to_number()?;
        if n.is_nan() {
            return Ok(Value::Number(f64::NAN));
        }
        if n < best {
            best = n;
        }
    }
    Ok(Value::Number(best))
}

fn math_max(_this: Option<Value>, args: &[Value]) -> NativeResult {
    if args.is_empty() {
        return Ok(Value::Number(f64::NEG_INFINITY));
    }
    let mut best = f64::NEG_INFINITY;
    for v in args {
        let n = v.to_number()?;
        if n.is_nan() {
            return Ok(Value::Number(f64::NAN));
        }
        if n > best {
            best = n;
        }
    }
    Ok(Value::Number(best))
}

// ---------------------------------------------------------------------------
// RegExp
// ---------------------------------------------------------------------------

fn this_regexp(this: Option<Value>, method: &str) -> Result<ObjectRef, JsError> {
    match this {
        Some(Value::Object(o)) if matches!(o.borrow().kind, ObjectKind::RegExp(_)) => Ok(o),
        _ => Err(type_error(format!(
            "RegExp.prototype.{method} called on a non-RegExp"
        ))),
    }
}

fn regexp_ref(o: &ObjectRef) -> RegExpRef {
    match &o.borrow().kind {
        ObjectKind::RegExp(re) => re.clone(),
        _ => unreachable!("this_regexp validated the object kind"),
    }
}

fn regexp_pattern_arg(v: &Value) -> Result<String, JsError> {
    if let Value::Object(o) = v {
        if let ObjectKind::RegExp(re) = &o.borrow().kind {
            return Ok(re.borrow().source_text().to_string());
        }
    }
    if v.is_undefined() {
        Ok(String::new())
    } else {
        v.to_js_string()
    }
}

fn regexp_flags_arg(v: &Value) -> Result<String, JsError> {
    if let Value::Object(o) = v {
        if let ObjectKind::RegExp(re) = &o.borrow().kind {
            return Ok(re.borrow().flags_string());
        }
    }
    if v.is_undefined() {
        Ok(String::new())
    } else {
        v.to_js_string()
    }
}

fn regexp_constructor(_this: Option<Value>, args: &[Value], proto: &ObjectRef) -> NativeResult {
    let pattern = regexp_pattern_arg(args.first().unwrap_or(&Value::Undefined))?;
    let flags = regexp_flags_arg(args.get(1).unwrap_or(&Value::Undefined))?;
    let data = RegExpData::new(&pattern, &flags)
        .map_err(|msg| JsError::new(JsErrorKind::SyntaxError, msg, Span::default()))?;
    // Like the spec, both `RegExp(...)` and `new RegExp(...)` return a fresh
    // object, so the temporary `this` supplied by `new` is intentionally unused.
    Ok(Value::Object(JsObject::new(
        Some(proto.clone()),
        ObjectKind::RegExp(Rc::new(RefCell::new(data))),
    )))
}

fn regexp_get_source(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "source")?;
    Ok(Value::str(regexp_ref(&o).borrow().source()))
}

fn regexp_get_flags(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "flags")?;
    Ok(Value::str(regexp_ref(&o).borrow().flags_string()))
}

fn regexp_get_last_index(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "lastIndex")?;
    Ok(Value::Number(regexp_ref(&o).borrow().last_index() as f64))
}

fn regexp_set_last_index(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "lastIndex")?;
    let n = arg_number(args, 0, 0.0)?;
    let idx = if n.is_nan() || n <= 0.0 {
        0
    } else if n.is_infinite() {
        usize::MAX
    } else {
        n.trunc() as usize
    };
    regexp_ref(&o).borrow_mut().set_last_index(idx);
    Ok(Value::Undefined)
}

fn regexp_flag_getter(name: &'static str) -> Value {
    native(name, move |this, _args| {
        let o = this_regexp(this, name)?;
        let f = regexp_ref(&o).borrow().flags();
        Ok(Value::Bool(match name {
            "global" => f.global,
            "ignoreCase" => f.ignore_case,
            "multiline" => f.multiline,
            "dotAll" => f.dot_all,
            _ => f.unicode,
        }))
    })
}

fn regexp_to_string(this: Option<Value>, _args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "toString")?;
    let re = regexp_ref(&o);
    let re = re.borrow();
    Ok(Value::str(format!(
        "/{}/{}",
        re.source(),
        re.flags_string()
    )))
}

fn regexp_test(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "test")?;
    let input = arg_string(args, 0)?;
    Ok(Value::Bool(regexp_ref(&o).borrow_mut().test(&input)))
}

fn regexp_exec(this: Option<Value>, args: &[Value]) -> NativeResult {
    let o = this_regexp(this, "exec")?;
    let input = arg_string(args, 0)?;
    let matched = regexp_ref(&o).borrow_mut().exec(&input);
    let matched = match matched {
        Some(m) => m,
        None => return Ok(Value::Null),
    };
    let chars: Vec<char> = input.chars().collect();
    let arr = JsObject::array();
    {
        let mut b = arr.borrow_mut();
        for range in &matched.captures {
            let value = match range {
                Some((a, z)) => Value::str(chars[*a..*z].iter().collect::<String>()),
                None => Value::Undefined,
            };
            b.elements.push(Some(value));
        }
        for (key, value) in [
            ("index", Value::Number(matched.start as f64)),
            ("input", Value::str(input.clone())),
            ("groups", Value::Undefined),
        ] {
            b.prop_order.push(key.to_string());
            b.props.insert(key.to_string(), Property::Data(value));
        }
    }
    Ok(Value::Object(arr))
}

fn arg_string(args: &[Value], index: usize) -> Result<String, JsError> {
    match args.get(index) {
        Some(v) => v.to_js_string(),
        None => Ok("undefined".to_string()),
    }
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Install all builtin globals into `global`. `source` is captured by the
/// prototype methods so callback errors keep their original line/column.
pub(crate) fn install(global: &EnvRef, source: &str) {
    // ---- Object + statics -------------------------------------------------
    let object_fn = native("Object", |_this, args| {
        Ok(match args.first() {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => Value::Object(JsObject::ordinary(None)),
        })
    });
    set_prop(&object_fn, "keys", native("keys", object_keys));
    set_prop(&object_fn, "values", native("values", object_values));
    set_prop(&object_fn, "entries", native("entries", object_entries));
    set_prop(&object_fn, "assign", native("assign", object_assign));
    set_prop(&object_fn, "create", native("create", object_create));
    set_prop(
        &object_fn,
        "getPrototypeOf",
        native("getPrototypeOf", object_get_prototype_of),
    );
    set_prop(
        &object_fn,
        "setPrototypeOf",
        native("setPrototypeOf", object_set_prototype_of),
    );
    Env::declare(global, "Object", object_fn, BindingKind::Builtin);

    // ---- Math -------------------------------------------------------------
    let math = Value::Object(JsObject::ordinary(None));
    set_prop(&math, "abs", math_unary("abs", f64::abs));
    set_prop(&math, "floor", math_unary("floor", f64::floor));
    set_prop(&math, "ceil", math_unary("ceil", f64::ceil));
    set_prop(&math, "round", math_unary("round", |n| (n + 0.5).floor()));
    set_prop(&math, "trunc", math_unary("trunc", f64::trunc));
    set_prop(
        &math,
        "sign",
        math_unary("sign", |n| {
            if n.is_nan() {
                f64::NAN
            } else if n > 0.0 {
                1.0
            } else if n < 0.0 {
                -1.0
            } else {
                n // preserves -0
            }
        }),
    );
    set_prop(&math, "sqrt", math_unary("sqrt", f64::sqrt));
    set_prop(&math, "pow", math_binary("pow", f64::powf));
    set_prop(&math, "min", native("min", math_min));
    set_prop(&math, "max", native("max", math_max));
    Env::declare(global, "Math", math, BindingKind::Builtin);

    // ---- Conversion functions --------------------------------------------
    let number = native("Number", |_this, args| {
        Ok(Value::Number(match args.first() {
            Some(v) => v.to_number()?,
            None => 0.0,
        }))
    });
    let boolean = native("Boolean", |_this, args| {
        Ok(Value::Bool(match args.first() {
            Some(v) => v.to_boolean(),
            None => false,
        }))
    });
    let string = native("String", |_this, args| {
        Ok(Value::str(match args.first() {
            Some(v) => v.to_js_string()?,
            None => String::new(),
        }))
    });
    Env::declare(global, "Number", number, BindingKind::Builtin);
    Env::declare(global, "Boolean", boolean, BindingKind::Builtin);
    // A real `String.prototype` (own methods) so extracted methods such as
    // `String.prototype.charAt.call("abc", 1)` work. Primitive strings still
    // resolve methods by name in `get_property`.
    let string_proto = Value::Object(JsObject::ordinary(None));
    for key in [
        "charAt",
        "indexOf",
        "slice",
        "substring",
        "split",
        "toUpperCase",
        "toLowerCase",
        "trim",
        "repeat",
        "match",
        "search",
        "replace",
    ] {
        if let Some(f) = lookup_string_method(key, source) {
            set_prop(&string_proto, key, f);
        }
    }
    set_prop(&string_proto, "constructor", string.clone());
    set_prop(&string, "prototype", string_proto);
    Env::declare(global, "String", string, BindingKind::Builtin);

    // ---- Array constructor + isArray ------------------------------------
    let array_fn = native("Array", |_this, args| {
        Ok(make_array(
            args.get(0).map_or(&[][..], |s| std::slice::from_ref(s)),
        ))
    });
    set_prop(
        &array_fn,
        "isArray",
        native("isArray", |_this, args| {
            Ok(Value::Bool(matches!(
                args.first(),
                Some(Value::Object(o)) if matches!(o.borrow().kind, ObjectKind::Array)
            )))
        }),
    );
    // A real `Array.prototype` with the method set, extracted methods (e.g.
    // `Array.prototype.map.call([1,2], f)`) work. Arrays themselves still
    // resolve methods by name in `get_property`.
    let array_proto = Value::Object(JsObject::ordinary(None));
    for key in [
        "map", "filter", "reduce", "forEach", "push", "pop", "join", "slice", "indexOf", "includes",
    ] {
        if let Some(f) = lookup_array_method(key, source) {
            set_prop(&array_proto, key, f);
        }
    }
    set_prop(&array_proto, "constructor", array_fn.clone());
    set_prop(&array_fn, "prototype", array_proto);
    Env::declare(global, "Array", array_fn, BindingKind::Builtin);

    // ---- RegExp constructor + prototype ---------------------------------
    let regexp_proto = JsObject::ordinary(None);
    let proto_val = Value::Object(regexp_proto.clone());
    let proto_for_ctor = regexp_proto.clone();
    let regexp_ctor = native("RegExp", move |this, args| {
        regexp_constructor(this, args, &proto_for_ctor)
    });
    set_prop(&proto_val, "test", native("test", regexp_test));
    set_prop(&proto_val, "exec", native("exec", regexp_exec));
    set_prop(&proto_val, "toString", native("toString", regexp_to_string));
    set_accessor(
        &proto_val,
        "source",
        Some(native("get source", regexp_get_source)),
        None,
    );
    set_accessor(
        &proto_val,
        "flags",
        Some(native("get flags", regexp_get_flags)),
        None,
    );
    set_accessor(
        &proto_val,
        "lastIndex",
        Some(native("get lastIndex", regexp_get_last_index)),
        Some(native("set lastIndex", regexp_set_last_index)),
    );
    for name in ["global", "ignoreCase", "multiline", "dotAll", "unicode"] {
        set_accessor(&proto_val, name, Some(regexp_flag_getter(name)), None);
    }
    set_prop(&regexp_ctor, "prototype", proto_val);
    Env::declare(global, "RegExp", regexp_ctor, BindingKind::Builtin);
}

// ---------------------------------------------------------------------------
// Error family with real prototype objects
// ---------------------------------------------------------------------------

/// Build a fresh error object with `name`/`message` own data properties and
/// `proto` as its prototype link. Used by the error constructors and by
/// `catch` when materializing a runtime `JsError` as a JS value.
pub(crate) fn make_error_value(name: &str, args: &[Value], proto: Option<ObjectRef>) -> Value {
    let value = Value::Object(JsObject::ordinary(proto));
    let message = args
        .first()
        .and_then(|v| v.to_js_string().ok())
        .unwrap_or_default();
    set_prop(&value, "name", Value::str(name));
    set_prop(&value, "message", Value::str(message));
    value
}

/// Install `Error`, `TypeError`, `ReferenceError`, `RangeError` and
/// `SyntaxError` with real `.prototype` objects (each subtype's prototype
/// inherits from `Error.prototype`). Returns `constructor name -> prototype`
/// so the interpreter can give caught engine errors the right `instanceof`
/// identity.
pub(crate) fn install_error_constructors(global: &EnvRef) -> HashMap<String, ObjectRef> {
    let mut protos = HashMap::new();

    let error_proto = JsObject::ordinary(None);
    let error_proto_val = Value::Object(error_proto.clone());
    set_prop(&error_proto_val, "name", Value::str("Error"));
    set_prop(&error_proto_val, "message", Value::str(""));
    let error_proto_for_ctor = error_proto.clone();
    let error_ctor = native("Error", move |_this, args| {
        Ok(make_error_value(
            "Error",
            args,
            Some(error_proto_for_ctor.clone()),
        ))
    });
    set_prop(&error_ctor, "prototype", Value::Object(error_proto.clone()));
    set_prop(&error_proto_val, "constructor", error_ctor.clone());
    Env::declare(global, "Error", error_ctor, BindingKind::Builtin);
    protos.insert("Error".to_string(), error_proto.clone());

    for name in ["TypeError", "ReferenceError", "RangeError", "SyntaxError"] {
        let proto = JsObject::ordinary(Some(error_proto.clone()));
        let proto_val = Value::Object(proto.clone());
        set_prop(&proto_val, "name", Value::str(name));
        set_prop(&proto_val, "message", Value::str(""));
        let proto_for_ctor = proto.clone();
        let ctor_name = name.to_string();
        let ctor = native(name, move |_this, args| {
            Ok(make_error_value(
                &ctor_name,
                args,
                Some(proto_for_ctor.clone()),
            ))
        });
        set_prop(&ctor, "prototype", Value::Object(proto.clone()));
        set_prop(&proto_val, "constructor", ctor.clone());
        Env::declare(global, name, ctor, BindingKind::Builtin);
        protos.insert(name.to_string(), proto);
    }
    protos
}

// ---------------------------------------------------------------------------
// Function.prototype.call / apply
// ---------------------------------------------------------------------------

fn collect_arg_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Object(o)) if matches!(o.borrow().kind, ObjectKind::Array) => o
            .borrow()
            .elements
            .iter()
            .map(|slot| slot.clone().unwrap_or(Value::Undefined))
            .collect(),
        Some(Value::String(s)) => s.chars().map(|c| Value::str(c.to_string())).collect(),
        _ => Vec::new(),
    }
}

/// Call a function value through the engine so user functions keep their
/// captured environment and both JS and native functions receive `this`.
fn invoke(target: &Value, this_arg: Value, args: Vec<Value>, source: &str) -> NativeResult {
    call_raw_with_source(target, this_arg, args, source, Span::default())
}

/// `fn.call(thisArg, ...args)` with the target already resolved (`f.call`).
pub(crate) fn call_method_for(target: Value, source: &str) -> Value {
    let src = source.to_string();
    native_named("call", move |_this, args| {
        let this_arg = args.first().cloned().unwrap_or(Value::Undefined);
        invoke(&target, this_arg, args[1..].to_vec(), &src)
    })
}

/// `fn.apply(thisArg, argsArray)` with the target already resolved.
pub(crate) fn apply_method_for(target: Value, source: &str) -> Value {
    let src = source.to_string();
    native_named("apply", move |_this, args| {
        let this_arg = args.first().cloned().unwrap_or(Value::Undefined);
        let list = collect_arg_list(args.get(1));
        invoke(&target, this_arg, list, &src)
    })
}

/// Generic `Function.prototype.call` (no baked target): when invoked as a
/// method the receiver is the target; when invoked directly
/// (`Function.prototype.call(f, thisArg, ...)`) the target is the first arg.
fn function_call_generic(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let (target, this_arg, rest) = match this {
        Some(v) if v.is_callable() => (
            v,
            args.first().cloned().unwrap_or(Value::Undefined),
            &args[1..],
        ),
        _ => (
            args.first().cloned().unwrap_or(Value::Undefined),
            args.get(1).cloned().unwrap_or(Value::Undefined),
            &args[2..],
        ),
    };
    invoke(&target, this_arg, rest.to_vec(), source)
}

fn function_apply_generic(this: Option<Value>, args: &[Value], source: &str) -> NativeResult {
    let (target, this_arg, list_arg) = match this {
        Some(v) if v.is_callable() => (
            v,
            args.first().cloned().unwrap_or(Value::Undefined),
            args.get(1),
        ),
        _ => (
            args.first().cloned().unwrap_or(Value::Undefined),
            args.get(1).cloned().unwrap_or(Value::Undefined),
            args.get(2),
        ),
    };
    let list = collect_arg_list(list_arg);
    invoke(&target, this_arg, list, source)
}

/// Install the `Function` global with a `prototype` carrying generic `call`
/// and `apply`. Returns that prototype object.
pub(crate) fn install_function_global(global: &EnvRef, source: &str) -> ObjectRef {
    let proto = JsObject::ordinary(None);
    let proto_val = Value::Object(proto.clone());
    let call_src = source.to_string();
    let apply_src = source.to_string();
    set_prop(
        &proto_val,
        "call",
        native_named("call", move |this, args| {
            function_call_generic(this, args, &call_src)
        }),
    );
    set_prop(
        &proto_val,
        "apply",
        native_named("apply", move |this, args| {
            function_apply_generic(this, args, &apply_src)
        }),
    );

    // `Function(...)` construction is **Planned**; the constructor exists so
    // `typeof Function === "function"` and `Function.prototype` are real.
    let ctor = native("Function", |_this, _args| {
        Err(JsError::internal(
            "`Function(...)` is not supported (Planned)",
            Span::default(),
        ))
    });
    set_prop(&ctor, "prototype", Value::Object(proto.clone()));
    Env::declare(global, "Function", ctor, BindingKind::Builtin);
    proto
}
