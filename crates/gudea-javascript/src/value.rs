//! Runtime values for the GUDEA JavaScript interpreter.
//!
//! This milestone is an **AST-walking interpreter** (see [`crate::interp`]):
//! values live in ordinary Rust heap structures (`Rc<RefCell<...>>`), not in
//! a bytecode VM heap. The bytecode/VM design of b04/b05 remains **Planned**;
//! this module is the honest v0 value model over the tree-walker.
//!
//! # Representation
//!
//! - [`Value`] — `Undefined`, `Null`, `Bool`, `Number(f64)` (ECMA-262 Number
//!   is an IEEE-754 double), `String(Rc<str>)`, `Object(Rc<RefCell<JsObject>>)`.
//! - [`JsObject`] — prototype link (`Option<ObjectRef>`, `None` = null
//!   prototype), a string-keyed property map ([`Property`]: data or
//!   accessor), and a documented **small-int index path**: canonical array
//!   indices (`"0"`, `"1"`, ... below 2^32-1) are stored in an
//!   `elements: Vec<Option<Value>>` slot where `None` marks a hole.
//! - [`ObjectKind`] — `Ordinary`, `Array` (index path doubles as dense
//!   elements + `length`), `Function` (user function capturing its defining
//!   environment), `Native` (Rust closure).
//!
//! # Memory honesty (GC status)
//!
//! Objects, environments and functions are reference-counted
//! (`Rc<RefCell<_>>`). Closures capture environments and environments hold
//! values that may hold functions, forming reference cycles. A deterministic,
//! host-driven cycle collector ([`crate::gc`]) can break such cycles via
//! [`crate::interp::Interp::collect_garbage`]; it never runs implicitly and
//! is not a moving GC. Everything is safe Rust: zero `unsafe`, std only.
//!
//! # Coverage and status
//!
//! - Value model, prototype-chain get/set, index path — **Implemented and
//!   tested**.
//! - User functions (closures) + native functions — **Implemented and tested**.
//! - `ToPrimitive`/`ToNumber`/`ToString`/`ToBoolean`, `==`/`===`, `typeof`
//!   — **Implemented and tested** for the common cases; exotic cases below.
//! - `to_debug_string` — **Implemented and tested** (stable, test-friendly).
//! - RegExp exotic objects with a first-party matcher (see [`crate::regexp`])
//!   are **Implemented and tested**; RegExp literals and the `RegExp`
//!   constructor produce them. `JSON` is implemented in [`crate::json`];
//!   `Map`/`Set` (documented subset) live in [`crate::mapset`]; `Promise`
//!   lives in [`crate::promise`].
//! - **Planned** (never faked): BigInt, Symbol, full builtin prototypes
//!   (`Object`/`Array`/`String`/`Number`/`Math`/`Map`/`Set`),
//!   property attributes (writable/enumerable/configurable), Proxy, typed
//!   arrays. A deterministic builtin subset lives in
//!   [`crate::builtins`] and is resolved *by name* in
//!   [`crate::interp::get_property`]. Real prototype objects exist for
//!   `Error`/its subtypes, `Function.prototype` (`call`/`apply`),
//!   `RegExp.prototype` and `JSON` is a first-party global — see [`crate::json`].
//!   The default `ToPrimitive` behavior of `Object.prototype`/
//!   `Array.prototype` is emulated inside [`Value::to_primitive`] (documented
//!   divergence: functions stringify to `"[object Function]"` — a source
//!   printer for `Function.prototype.toString` is **Planned**).

use crate::ast::{Expr, Pattern, Stmt};
use crate::env::EnvRef;
use crate::error::JsError;
use crate::regexp::RegExpRef;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Shared handle to a heap object.
pub type ObjectRef = Rc<RefCell<JsObject>>;

/// A JavaScript value.
#[derive(Clone)]
pub enum Value {
    /// `undefined`.
    Undefined,
    /// `null`.
    Null,
    /// `true` / `false`.
    Bool(bool),
    /// Number (IEEE-754 double).
    Number(f64),
    /// String primitive (shared, immutable).
    String(Rc<str>),
    /// Any object (ordinary, array, function, native).
    Object(ObjectRef),
}

impl Value {
    /// Convenience: a string value.
    pub fn str(s: impl Into<String>) -> Value {
        Value::String(Rc::from(s.into().as_str()))
    }

    /// True for `undefined`.
    pub fn is_undefined(&self) -> bool {
        matches!(self, Value::Undefined)
    }

    /// True for `null`.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// True for any object (incl. arrays and functions).
    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }

    /// True for callable values (function objects and natives).
    pub fn is_callable(&self) -> bool {
        match self {
            Value::Object(o) => matches!(
                o.borrow().kind,
                ObjectKind::Function(_) | ObjectKind::Native(_)
            ),
            _ => false,
        }
    }

    /// ECMAScript `typeof` result string.
    pub fn type_of(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Object(o) => {
                if matches!(
                    o.borrow().kind,
                    ObjectKind::Function(_) | ObjectKind::Native(_)
                ) {
                    "function"
                } else {
                    "object"
                }
            }
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_debug_string())
    }
}

impl PartialEq for Value {
    /// Strict (`===`) equality: same type, numbers by IEEE `==` (`NaN` never
    /// equal, `-0 == 0`), objects by pointer identity, strings by content.
    fn eq(&self, other: &Value) -> bool {
        self.strict_equals(other)
    }
}

/// A property entry in [`JsObject::props`].
#[derive(Debug, Clone)]
pub enum Property {
    /// Data property.
    Data(Value),
    /// Accessor property (`get`/`set`; missing half is `None`).
    Accessor {
        /// Getter function, if any.
        getter: Option<Value>,
        /// Setter function, if any.
        setter: Option<Value>,
    },
}

/// What kind of object a [`JsObject`] is.
pub enum ObjectKind {
    /// Ordinary object (incl. error objects and prototypes).
    Ordinary,
    /// Array exotic object (index path + `length`).
    Array,
    /// User function (AST body + captured environment).
    Function(Rc<JsFunction>),
    /// Native Rust function.
    Native(Rc<NativeFn>),
    /// RegExp exotic object holding a first-party compiled pattern and its
    /// mutable `lastIndex` (see [`crate::regexp`]).
    RegExp(RegExpRef),
}

impl fmt::Debug for ObjectKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjectKind::Ordinary => write!(f, "Ordinary"),
            ObjectKind::Array => write!(f, "Array"),
            ObjectKind::Function(fun) => write!(f, "Function({:?})", fun.name),
            ObjectKind::Native(n) => write!(f, "Native({:?})", n.name),
            ObjectKind::RegExp(_) => write!(f, "RegExp"),
        }
    }
}

/// How a function binds `this`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisMode {
    /// Ordinary function/method: `this` comes from the call site.
    Bound,
    /// Arrow function: `this` captured lexically at creation.
    Lexical,
}

/// Function body forms.
pub enum FuncBody {
    /// `function () { ... }` / `() => { ... }`.
    Block(Vec<Stmt>),
    /// `() => expr`.
    Expr(Expr),
    /// Synthesized class constructor (no explicit `constructor()`).
    /// `derived` = class has `extends` (must call `super(...args)`).
    DefaultCtor {
        /// Whether the class extends another.
        derived: bool,
    },
}

impl fmt::Debug for FuncBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FuncBody::Block(_) => write!(f, "Block"),
            FuncBody::Expr(_) => write!(f, "Expr"),
            FuncBody::DefaultCtor { derived } => write!(f, "DefaultCtor({derived})"),
        }
    }
}

/// Class runtime information (for `super` and construction).
pub struct ClassInfo {
    /// Superclass constructor function (`None` = base class).
    pub parent_ctor: Option<Value>,
    /// Superclass `.prototype` object (`None` = null prototype).
    pub parent_proto: Option<ObjectRef>,
}

/// A user-defined function: AST body plus captured environment.
pub struct JsFunction {
    /// Display name (`None` for anonymous).
    pub name: Option<String>,
    /// Parameter patterns (defaults/rest/destructuring included).
    pub params: Vec<Pattern>,
    /// Body.
    pub body: FuncBody,
    /// Lexical environment captured at definition (closures).
    pub env: EnvRef,
    /// `this` handling.
    pub this_mode: ThisMode,
    /// Captured `this` for arrow functions (and `new.target`, see interp).
    pub this: Value,
    /// Whether `new` may be applied (functions/classes: yes; arrows: no).
    pub is_constructor: bool,
    /// `async function` / `async arrow` / `async method`. Calls return a
    /// Promise immediately and run the body as a resumable coroutine.
    pub is_async: bool,
    /// `function*` / generator method. Calls return an iterator object; the
    /// body runs when `next()`/`return()`/`throw()` is invoked.
    pub is_generator: bool,
    /// Class information when defined in a class body.
    pub class: Option<Rc<ClassInfo>>,
}

impl fmt::Debug for JsFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JsFunction({:?})", self.name)
    }
}

/// Native function signature: `this`, arguments.
pub type NativeCallback = Rc<dyn Fn(Option<Value>, &[Value]) -> Result<Value, JsError>>;

/// A native Rust function exposed to JS.
pub struct NativeFn {
    /// Display name.
    pub name: String,
    /// Implementation.
    pub func: NativeCallback,
}

impl fmt::Debug for NativeFn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NativeFn({:?})", self.name)
    }
}

/// A JavaScript object: prototype link, properties, index path, kind.
pub struct JsObject {
    /// Prototype link; `None` = null prototype.
    pub proto: Option<ObjectRef>,
    /// String-keyed property map.
    pub props: HashMap<String, Property>,
    /// Insertion order of `props` keys (JS property order).
    pub prop_order: Vec<String>,
    /// Small-int index path: canonical array indices, `None` = hole.
    pub elements: Vec<Option<Value>>,
    /// Object kind.
    pub kind: ObjectKind,
}

/// Maximum canonical array index (2^32 - 2), per ECMA-262 array indices.
pub const MAX_ARRAY_INDEX: u64 = (1u64 << 32) - 2;

impl JsObject {
    /// New object of `kind` with the given prototype link.
    pub fn new(proto: Option<ObjectRef>, kind: ObjectKind) -> ObjectRef {
        let obj = Rc::new(RefCell::new(JsObject {
            proto,
            props: HashMap::new(),
            prop_order: Vec::new(),
            elements: Vec::new(),
            kind,
        }));
        // Automatic cycle-collector registration (weak only; no-op when no
        // arena is active). See `crate::gc`.
        crate::gc::register_object(&obj);
        obj
    }

    /// New ordinary object.
    pub fn ordinary(proto: Option<ObjectRef>) -> ObjectRef {
        JsObject::new(proto, ObjectKind::Ordinary)
    }

    /// New array object (empty).
    pub fn array() -> ObjectRef {
        JsObject::new(None, ObjectKind::Array)
    }
}

/// Parse `key` as a canonical array index (`"0"`, `"12"`, ... below 2^32-1).
///
/// Non-canonical spellings (`"01"`, `"+1"`, `"1.0"`) are *not* indices and
/// live in the string property map instead.
pub fn parse_array_index(key: &str) -> Option<u32> {
    if key.is_empty() || key.len() > 10 {
        return None;
    }
    if !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let n: u64 = key.parse().ok()?;
    if n <= MAX_ARRAY_INDEX {
        Some(n as u32)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Coercions (ECMA-262 abstract operations, common cases)
// ---------------------------------------------------------------------------

/// `ToPrimitive` hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    /// Prefer `valueOf`.
    Number,
    /// Prefer `toString`.
    String,
}

/// JS-style Number::toString rendering (used by `ToString` and debug output).
///
/// Integers print without a fraction; `NaN`/`Infinity`/`-Infinity` use the
/// JS spellings; `-0` prints `"0"`. Exotic exponent-formatting corners use
/// Rust's shortest round-trip form (documented approximation).
pub fn number_to_js_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if n == 0.0 {
        return "0".to_string();
    }
    if n.fract() == 0.0 && n.abs() < 1e21 {
        return format!("{}", n as i128);
    }
    // Shortest round-trip form via Debug; normalize Rust exponent spelling.
    let s = format!("{:?}", n);
    if let Some(pos) = s.find('e') {
        let (mant, exp) = s.split_at(pos);
        let exp = &exp[1..]; // strip 'e'
        let exp_val: i64 = exp.parse().unwrap_or(0);
        let mant = mant.trim_end_matches(".0");
        format!("{mant}e{exp_val:+}")
    } else {
        s
    }
}

/// Parse a numeric literal's raw source text to f64 (tokenizer-validated).
pub fn parse_number_literal(raw: &str) -> Result<f64, JsError> {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    let s = cleaned.as_str();
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let n = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN)
    } else if let Some(o) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        u64::from_str_radix(o, 8)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN)
    } else if let Some(b) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        u64::from_str_radix(b, 2)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN)
    } else if s.len() > 1 && s.starts_with('0') && s.bytes().all(|c| c.is_ascii_digit()) {
        // Legacy octal (sloppy mode accepted it; tokenizer flagged it).
        u64::from_str_radix(&s[1..], 8)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN)
    } else if s.ends_with('n') {
        // BigInt literal — parse-only support; runtime is Planned.
        return Err(JsError::internal(
            "BigInt literals are not supported at runtime (Planned)",
            crate::span::Span::default(),
        ));
    } else {
        s.parse::<f64>().unwrap_or(f64::NAN)
    };
    Ok(if neg { -n } else { n })
}

/// JS `ToNumber` on a string primitive (strict-ish decimal parse).
pub fn string_to_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    if let Some(o) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return u64::from_str_radix(o, 8)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    if let Some(b) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return u64::from_str_radix(b, 2)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Strict decimal: reject strings a float parse would wrongly accept.
    let body = t.strip_prefix('+').unwrap_or(t);
    let valid = {
        let b = body.as_bytes();
        let mut seen_digit = false;
        let mut seen_dot = false;
        let mut seen_exp = false;
        let mut i = 0;
        if i < b.len() && b[i] == b'-' {
            i += 1;
        }
        while i < b.len() {
            match b[i] {
                b'0'..=b'9' => seen_digit = true,
                b'.' if !seen_dot && !seen_exp => seen_dot = true,
                b'e' | b'E' if seen_digit && !seen_exp => {
                    seen_exp = true;
                    if i + 1 < b.len() && (b[i + 1] == b'+' || b[i + 1] == b'-') {
                        i += 1;
                    }
                    if i + 1 >= b.len() || !b[i + 1].is_ascii_digit() {
                        return f64::NAN;
                    }
                }
                _ => return f64::NAN,
            }
            i += 1;
        }
        seen_digit
    };
    if !valid {
        return f64::NAN;
    }
    body.parse::<f64>().unwrap_or(f64::NAN)
}

/// ECMA-262 `ToInt32`.
pub fn to_int32(n: f64) -> i32 {
    to_uint32(n) as i32
}

/// ECMA-262 `ToUint32`.
pub fn to_uint32(n: f64) -> u32 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    let n = n.trunc();
    // Reduce modulo 2^32 without overflowing for large magnitudes.
    let m = n % 4294967296.0;
    let m = if m < 0.0 { m + 4294967296.0 } else { m };
    m as u32
}

/// ECMA-262 `ToUint16` (used by nothing yet; kept for `String.fromCharCode`).
pub fn to_uint16(n: f64) -> u16 {
    to_uint32(n) as u16
}

impl Value {
    /// ECMA-262 `ToBoolean`.
    pub fn to_boolean(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::String(s) => !s.is_empty(),
            Value::Object(_) => true,
        }
    }

    /// ECMA-262 `ToPrimitive`. Objects consult user `valueOf`/`toString`;
    /// with neither, the emulated `Object.prototype.toString` tag is used
    /// (see module docs).
    pub fn to_primitive(&self, hint: Hint) -> Result<Value, JsError> {
        let obj = match self {
            Value::Object(o) => o.clone(),
            _ => return Ok(self.clone()),
        };
        let (first, second) = match hint {
            Hint::Number => ("valueOf", "toString"),
            Hint::String => ("toString", "valueOf"),
        };
        for name in [first, second] {
            let f = match find_property_raw(&Value::Object(obj.clone()), name) {
                Some(p) => p,
                None => continue,
            };
            let callable = match &f {
                Property::Data(Value::Object(fobj)) => fobj.borrow().is_callable(),
                Property::Accessor {
                    getter: Some(g), ..
                } => g.is_callable(),
                _ => false,
            };
            if !callable {
                continue;
            }
            let r = match &f {
                Property::Data(Value::Object(fobj)) => {
                    crate::interp::call_raw(&Value::Object(fobj.clone()), self.clone(), vec![])?
                }
                Property::Accessor {
                    getter: Some(g), ..
                } => crate::interp::call_raw(g, self.clone(), vec![])?,
                _ => continue,
            };
            if !matches!(r, Value::Object(_)) {
                return Ok(r);
            }
        }
        // Emulated Object.prototype.toString fallback (builtins Planned).
        Ok(Value::str(default_to_string_tag(self)))
    }

    /// ECMA-262 `ToNumber`.
    pub fn to_number(&self) -> Result<f64, JsError> {
        Ok(match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::Number(n) => *n,
            Value::String(s) => string_to_number(s),
            Value::Object(_) => self.to_primitive(Hint::Number)?.to_number()?,
        })
    }

    /// ECMA-262 `ToString`.
    pub fn to_js_string(&self) -> Result<String, JsError> {
        Ok(match self {
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => number_to_js_string(*n),
            Value::String(s) => s.to_string(),
            Value::Object(_) => match self.to_primitive(Hint::String)? {
                Value::Object(_) => unreachable!("to_primitive returns a primitive"),
                p => p.to_js_string()?,
            },
        })
    }

    /// ECMA-262 `ToPropertyKey` (string form of a property key).
    pub fn to_property_key(&self) -> Result<String, JsError> {
        match self {
            Value::String(s) => Ok(s.to_string()),
            Value::Number(n) => Ok(number_to_js_string(*n)),
            _ => self.to_js_string(),
        }
    }

    /// Strict (`===`) equality.
    pub fn strict_equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Abstract (`==`) equality.
    pub fn abstract_equals(&self, other: &Value) -> Result<bool, JsError> {
        use Value::*;
        match (self, other) {
            (Undefined, Null) | (Null, Undefined) => return Ok(true),
            (Number(_), String(_)) => {
                return self.abstract_equals(&Number(other.to_number()?));
            }
            (String(_), Number(_)) => {
                return Number(self.to_number()?).abstract_equals(other);
            }
            (Bool(_), _) => return Number(self.to_number()?).abstract_equals(other),
            (_, Bool(_)) => return self.abstract_equals(&Number(other.to_number()?)),
            (String(_) | Number(_), Object(_)) => {
                return self.abstract_equals(&other.to_primitive(Hint::Number)?);
            }
            (Object(_), String(_) | Number(_)) => {
                return self.to_primitive(Hint::Number)?.abstract_equals(other);
            }
            (Number(a), Number(b)) => return Ok(a == b),
            (String(a), String(b)) => return Ok(a == b),
            (Object(a), Object(b)) => return Ok(Rc::ptr_eq(a, b)),
            (Undefined, Undefined) | (Null, Null) => return Ok(true),
            _ => Ok(false),
        }
    }
}

/// Emulated `Object.prototype.toString` body for the default ToPrimitive
/// fallback (see module docs).
fn default_to_string_tag(v: &Value) -> String {
    match v {
        Value::Object(o) => {
            let obj = o.borrow();
            match &obj.kind {
                ObjectKind::Array => {
                    // Emulated Array.prototype.join.
                    let mut parts = Vec::new();
                    for slot in &obj.elements {
                        let s = match slot {
                            None | Some(Value::Undefined) | Some(Value::Null) => String::new(),
                            Some(x) => x.to_js_string().unwrap_or_default(),
                        };
                        parts.push(s);
                    }
                    parts.join(",")
                }
                ObjectKind::Function(_) | ObjectKind::Native(_) => "[object Function]".to_string(),
                ObjectKind::RegExp(re) => {
                    let re = re.borrow();
                    format!("/{}/{}", re.source(), re.flags_string())
                }
                _ => {
                    // Map/Set instances and their iterators are Ordinary
                    // objects branded by marker accessors/data properties
                    // (see `crate::mapset`); give them their spec tags.
                    if obj.props.contains_key(crate::mapset::MAP_MARKER) {
                        "[object Map]".to_string()
                    } else if obj.props.contains_key(crate::mapset::SET_MARKER) {
                        "[object Set]".to_string()
                    } else if obj.props.contains_key(crate::mapset::MAP_ITERATOR_MARKER) {
                        "[object Map Iterator]".to_string()
                    } else if obj.props.contains_key(crate::mapset::SET_ITERATOR_MARKER) {
                        "[object Set Iterator]".to_string()
                    } else {
                        "[object Object]".to_string()
                    }
                }
            }
        }
        _ => "[object Object]".to_string(),
    }
}

/// Synchronous property lookup used by coercion: returns the raw
/// [`Property`] (data or accessor) from the object or its prototype chain.
///
/// Cycle guard: the walk records every visited object identity and stops
/// (returning `None`, i.e. "not found") if a node repeats. Prototype cycles
/// cannot be created through JavaScript — `Object.setPrototypeOf` and the
/// `__proto__` setter reject them (see [`would_create_proto_cycle`]) — but
/// `JsObject::proto` is a public Rust field, so a host could forge one;
/// lookups must still terminate instead of looping forever.
pub fn find_property_raw(base: &Value, key: &str) -> Option<Property> {
    let mut cur = match base {
        Value::Object(o) => o.clone(),
        _ => return None,
    };
    let mut seen: HashSet<usize> = HashSet::new();
    loop {
        if !seen.insert(Rc::as_ptr(&cur) as usize) {
            return None;
        }
        let proto = {
            let obj = cur.borrow();
            let own = if let Some(idx) = parse_array_index(key) {
                if (idx as usize) < obj.elements.len() {
                    obj.elements[idx as usize].clone().map(Property::Data)
                } else {
                    None
                }
            } else {
                obj.props.get(key).cloned()
            };
            if own.is_some() {
                return own;
            }
            obj.proto.clone()
        };
        match proto {
            Some(p) => cur = p,
            None => return None,
        }
    }
}

impl JsObject {
    /// True when this object can be called as a function.
    pub fn is_callable(&self) -> bool {
        matches!(self.kind, ObjectKind::Function(_) | ObjectKind::Native(_))
    }
}

/// True when walking prototype links starting at `start` (inclusive) reaches
/// `target`. The walk is cycle-guarded: a repeated node (a forged cycle, see
/// [`find_property_raw`]) stops the walk and reports `false` unless `target`
/// was already found.
pub(crate) fn prototype_chain_contains(start: &ObjectRef, target: &ObjectRef) -> bool {
    let mut cur = Some(start.clone());
    let mut seen: HashSet<usize> = HashSet::new();
    while let Some(o) = cur {
        if Rc::ptr_eq(&o, target) {
            return true;
        }
        if !seen.insert(Rc::as_ptr(&o) as usize) {
            return false;
        }
        cur = o.borrow().proto.clone();
    }
    false
}

/// True when setting `obj`'s prototype to `new_proto` would be invalid:
///
/// - `new_proto` is `obj` itself or its prototype chain contains `obj`
///   (ECMA-262 `OrdinarySetPrototypeOf` rejects this cycle), or
/// - the proposed chain already contains a repeated node — a pre-existing
///   forged cycle (only reachable by direct Rust manipulation of the public
///   `proto` field), which must not be propagated.
///
/// `None` (null prototype) can never create a cycle.
pub(crate) fn would_create_proto_cycle(obj: &ObjectRef, new_proto: &Option<ObjectRef>) -> bool {
    let mut cur = new_proto.clone();
    let mut seen: HashSet<usize> = HashSet::new();
    while let Some(o) = cur {
        if Rc::ptr_eq(&o, obj) {
            return true;
        }
        if !seen.insert(Rc::as_ptr(&o) as usize) {
            return true;
        }
        cur = o.borrow().proto.clone();
    }
    false
}

// ---------------------------------------------------------------------------
// Debug serialization (stable, test-friendly)
// ---------------------------------------------------------------------------

impl Value {
    /// Stable, test-friendly rendering:
    /// numbers like `3` / `3.5` / `NaN` / `Infinity`, strings quoted and
    /// escaped, arrays `[1, 2]`, objects `{a: 1, b: "x"}` (insertion order),
    /// functions `[Function]` / `[Function: name]`. Accessors render as
    /// `[Getter]` / `[Setter]`. Array holes render as empty text (join-like).
    pub fn to_debug_string(&self) -> String {
        match self {
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => number_to_js_string(*n),
            Value::String(s) => quote_debug(s),
            Value::Object(o) => debug_object(o),
        }
    }
}

/// Quote a string for debug output with minimal escapes.
pub fn quote_debug(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn debug_object(o: &ObjectRef) -> String {
    let obj = o.borrow();
    match &obj.kind {
        ObjectKind::Function(f) => match &f.name {
            Some(n) => format!("[Function: {n}]"),
            None => "[Function]".to_string(),
        },
        ObjectKind::Native(n) => format!("[Function: {}]", n.name),
        ObjectKind::RegExp(re) => {
            let re = re.borrow();
            format!("/{}/{}", re.source(), re.flags_string())
        }
        ObjectKind::Array => {
            let mut parts = Vec::new();
            for slot in &obj.elements {
                parts.push(match slot {
                    None | Some(Value::Undefined) | Some(Value::Null) => String::new(),
                    Some(v) => v.to_debug_string(),
                });
            }
            format!("[{}]", parts.join(", "))
        }
        ObjectKind::Ordinary => {
            let mut parts = Vec::new();
            for (i, slot) in obj.elements.iter().enumerate() {
                if let Some(v) = slot {
                    parts.push(format!("{i}: {}", v.to_debug_string()));
                }
            }
            for k in &obj.prop_order {
                let rendered = match obj.props.get(k) {
                    Some(Property::Data(v)) => v.to_debug_string(),
                    Some(Property::Accessor { .. }) => {
                        if k == "__proto__" {
                            continue;
                        }
                        "[Accessor]".to_string()
                    }
                    None => continue,
                };
                let key = if k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !k.is_empty()
                    && !k.as_bytes()[0].is_ascii_digit()
                {
                    k.clone()
                } else {
                    quote_debug(k)
                };
                parts.push(format!("{key}: {rendered}"));
            }
            format!("{{{}}}", parts.join(", "))
        }
    }
}
