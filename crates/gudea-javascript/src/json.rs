//! First-party `JSON.parse` / `JSON.stringify` over the engine's [`Value`].
//!
//! This is a hand-written JSON grammar parser and serializer — no external
//! dependency, no `unsafe`, std only. The two public functions operate
//! directly on [`Value`] so embedders can use them without going through JS
//! source; the `JSON` global installed into the interpreter delegates here.
//!
//! # Supported subset (honest)
//!
//! - `parse`: the complete JSON grammar — objects, arrays, strings (all JSON
//!   escapes, `\uXXXX`, surrogate pairs), numbers, `true`/`false`/`null`,
//!   insignificant whitespace, and trailing-input rejection. Duplicate object
//!   keys are **last-wins**.
//! - `stringify`: primitives, arrays (holes / `undefined` become `null`),
//!   ordinary objects (own enumerable string-keyed data properties), an
//!   optional replacer (function *or* key array) and the `space` indentation
//!   argument (number clamped to 0..=10, or a string truncated to 10 chars).
//!   Non-finite numbers stringify as `null`.
//! - Cycles are rejected with a typed [`JsErrorKind::RangeError`] rather than
//!   recursing forever.
//!
//! # Documented divergences
//!
//! - Lone UTF-16 surrogates from `\uXXXX` cannot be represented by Rust's
//!   UTF-8 `String`; they are replaced with `U+FFFD` (the engine stores
//!   strings as Unicode scalar sequences, not UTF-16 code units).
//! - `toJSON` methods are not invoked; property attributes (enumerable etc.)
//!   are **Planned**, so "enumerable" here means "own data property".
//! - Boxed wrappers / `Symbol` keys / `BigInt` are out of scope (**Planned**).

use crate::env::{BindingKind, Env, EnvRef};
use crate::error::{JsError, JsErrorKind};
use crate::interp::call_raw_with_source;
use crate::span::Span;
use crate::value::{number_to_js_string, parse_array_index, JsObject, ObjectRef, Property, Value};
use std::collections::HashSet;
use std::rc::Rc;

// ---------------------------------------------------------------------------
// parse
// ---------------------------------------------------------------------------

/// Parse JSON source text into a [`Value`].
///
/// Returns [`JsErrorKind::SyntaxError`] on any grammar violation (including
/// trailing non-whitespace input) and never panics on malformed input.
pub fn parse(text: &str) -> Result<Value, JsError> {
    let mut p = Parser {
        chars: text.chars().collect(),
        pos: 0,
        text,
    };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.chars.len() {
        return Err(p.syntax("Unexpected trailing input"));
    }
    Ok(v)
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    text: &'a str,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\r' | '\n')) {
            self.pos += 1;
        }
    }

    /// Byte offset of the current character, for diagnostics.
    fn byte_offset(&self) -> u32 {
        self.text
            .char_indices()
            .nth(self.pos)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len()) as u32
    }

    fn syntax(&self, msg: impl Into<String>) -> JsError {
        JsError::new(
            JsErrorKind::SyntaxError,
            msg,
            Span::point(self.byte_offset()),
        )
    }

    fn parse_value(&mut self) -> Result<Value, JsError> {
        match self.peek() {
            Some('{') => self.parse_object(),
            Some('[') => self.parse_array(),
            Some('"') => Ok(Value::str(self.parse_string()?)),
            Some('t') => {
                self.expect_literal("true")?;
                Ok(Value::Bool(true))
            }
            Some('f') => {
                self.expect_literal("false")?;
                Ok(Value::Bool(false))
            }
            Some('n') => {
                self.expect_literal("null")?;
                Ok(Value::Null)
            }
            Some('-') | Some('0'..='9') => self.parse_number(),
            _ => Err(self.syntax("Expected a JSON value")),
        }
    }

    fn expect_literal(&mut self, word: &str) -> Result<(), JsError> {
        for expected in word.chars() {
            if self.bump() != Some(expected) {
                return Err(self.syntax(format!("Expected `{word}`")));
            }
        }
        Ok(())
    }

    fn parse_number(&mut self) -> Result<Value, JsError> {
        let start = self.pos;
        self.eat('-');
        match self.peek() {
            Some('0') => {
                self.pos += 1;
                // JSON forbids leading zeroes (`01`). A following digit is
                // rejected by the trailing-input check anyway, but be explicit.
                if matches!(self.peek(), Some('0'..='9')) {
                    return Err(self.syntax("Leading zeroes are not allowed in JSON numbers"));
                }
            }
            Some('1'..='9') => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.syntax("Expected a digit in JSON number")),
        }
        if self.eat('.') {
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.syntax("Expected a digit after `.`"));
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.syntax("Expected a digit in exponent"));
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.pos += 1;
            }
        }
        let raw: String = self.chars[start..self.pos].iter().collect();
        let n: f64 = raw
            .parse()
            .map_err(|_| self.syntax("Invalid JSON number"))?;
        Ok(Value::Number(n))
    }

    fn parse_string(&mut self) -> Result<String, JsError> {
        if !self.eat('"') {
            return Err(self.syntax("Expected `\"`"));
        }
        let mut out = String::new();
        loop {
            let c = match self.bump() {
                Some(c) => c,
                None => return Err(self.syntax("Unterminated JSON string")),
            };
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let e = match self.bump() {
                        Some(e) => e,
                        None => return Err(self.syntax("Unterminated JSON escape")),
                    };
                    match e {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let hi = self.hex4()?;
                            let scalar = if (0xD800..=0xDBFF).contains(&hi)
                                && self.peek() == Some('\\')
                                && self.chars.get(self.pos + 1) == Some(&'u')
                            {
                                self.pos += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..=0xDFFF).contains(&lo) {
                                    0x1_0000 + ((hi as u32 - 0xD800) << 10) + (lo as u32 - 0xDC00)
                                } else {
                                    // High surrogate not followed by a low one:
                                    // emit the high surrogate as U+FFFD, then
                                    // process the second escape normally.
                                    self.pos -= 6; // rewind `\uXXXX` we just read
                                    0xFFFD
                                }
                            } else if (0xD800..=0xDFFF).contains(&hi) {
                                0xFFFD // lone surrogate: documented divergence
                            } else {
                                hi as u32
                            };
                            match char::from_u32(scalar) {
                                Some(ch) => out.push(ch),
                                None => out.push('\u{FFFD}'),
                            }
                        }
                        _ => return Err(self.syntax("Invalid JSON escape")),
                    }
                }
                c if (c as u32) < 0x20 => {
                    return Err(self.syntax("Unescaped control character in JSON string"))
                }
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> Result<u16, JsError> {
        let mut value = 0u16;
        for _ in 0..4 {
            let c = self
                .bump()
                .ok_or_else(|| self.syntax("Bad unicode escape"))?;
            let digit = c
                .to_digit(16)
                .ok_or_else(|| self.syntax("Bad unicode escape"))?;
            value = value * 16 + digit as u16;
        }
        Ok(value)
    }

    fn parse_array(&mut self) -> Result<Value, JsError> {
        self.eat('['); // caller checked
        let arr = JsObject::array();
        self.skip_ws();
        if self.eat(']') {
            return Ok(Value::Object(arr));
        }
        loop {
            self.skip_ws();
            let v = self.parse_value()?;
            arr.borrow_mut().elements.push(Some(v));
            self.skip_ws();
            if self.eat(']') {
                break;
            }
            if !self.eat(',') {
                return Err(self.syntax("Expected `,` or `]` in JSON array"));
            }
        }
        Ok(Value::Object(arr))
    }

    fn parse_object(&mut self) -> Result<Value, JsError> {
        self.eat('{'); // caller checked
        let obj = JsObject::ordinary(None);
        self.skip_ws();
        if self.eat('}') {
            return Ok(Value::Object(obj));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some('"') {
                return Err(self.syntax("Expected a quoted key in JSON object"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if !self.eat(':') {
                return Err(self.syntax("Expected `:` after JSON object key"));
            }
            self.skip_ws();
            let value = self.parse_value()?;
            // Duplicate keys: last wins, without duplicating prop_order.
            {
                let mut b = obj.borrow_mut();
                if !b.props.contains_key(&key) {
                    b.prop_order.push(key.clone());
                }
                b.props.insert(key, Property::Data(value));
            }
            self.skip_ws();
            if self.eat('}') {
                break;
            }
            if !self.eat(',') {
                return Err(self.syntax("Expected `,` or `}` in JSON object"));
            }
        }
        Ok(Value::Object(obj))
    }
}

// ---------------------------------------------------------------------------
// stringify
// ---------------------------------------------------------------------------

/// Serialize `value` to compact JSON.
pub fn stringify(value: &Value) -> Result<String, JsError> {
    stringify_with(value, None, None, "")
}

/// Serialize with optional `replacer` and `space` values (the second and
/// third arguments of `JSON.stringify`). `source` is used only to keep error
/// locations for functions invoked as a replacer.
pub fn stringify_with(
    value: &Value,
    replacer: Option<&Value>,
    space: Option<&Value>,
    source: &str,
) -> Result<String, JsError> {
    let indent = space_string(space)?;
    let mut ser = Serializer {
        indent,
        path: Vec::new(),
        replacer: match replacer {
            Some(v @ Value::Object(_)) if v.is_callable() => Some(Replacer::Function(v.clone())),
            Some(Value::Object(o))
                if matches!(o.borrow().kind, crate::value::ObjectKind::Array) =>
            {
                let mut keys = HashSet::new();
                for slot in &o.borrow().elements {
                    if let Some(v) = slot {
                        keys.insert(v.to_js_string().unwrap_or_default());
                    }
                }
                Some(Replacer::Keys(keys))
            }
            _ => None,
        },
        source: source.to_string(),
    };
    // Top-level key is the empty string; holder is a synthesized object.
    let holder = JsObject::ordinary(None);
    {
        let mut b = holder.borrow_mut();
        b.prop_order.push(String::new());
        b.props.insert(String::new(), Property::Data(value.clone()));
    }
    let out = ser.emit("", Some(Value::Object(holder)), value, 0, false)?;
    Ok(out.unwrap_or_else(|| "null".to_string()))
}

enum Replacer {
    Function(Value),
    Keys(HashSet<String>),
}

struct Serializer {
    indent: String,
    path: Vec<usize>,
    replacer: Option<Replacer>,
    source: String,
}

fn space_string(space: Option<&Value>) -> Result<String, JsError> {
    Ok(match space {
        Some(Value::Number(n)) => {
            let count = if n.is_nan() || *n <= 0.0 {
                0
            } else if *n > 10.0 {
                10
            } else {
                *n as usize
            };
            " ".repeat(count)
        }
        Some(Value::String(s)) => s.chars().take(10).collect(),
        _ => String::new(),
    })
}

impl Serializer {
    fn apply_replacer(
        &self,
        key: &str,
        holder: Option<Value>,
        value: &Value,
        in_array: bool,
    ) -> Result<Value, JsError> {
        match &self.replacer {
            Some(Replacer::Function(f)) => {
                let h = holder.unwrap_or(Value::Undefined);
                call_raw_with_source(
                    f,
                    h,
                    vec![Value::str(key), value.clone()],
                    &self.source,
                    Span::default(),
                )
            }
            // A key-array replacer filters object properties only; array
            // elements and the top-level value are never filtered by it.
            Some(Replacer::Keys(keys)) if !in_array && !keys.contains(key) => Ok(Value::Undefined),
            _ => Ok(value.clone()),
        }
    }

    /// Returns `None` when the property must be omitted (undefined/function).
    fn emit(
        &mut self,
        key: &str,
        holder: Option<Value>,
        value: &Value,
        depth: usize,
        in_array: bool,
    ) -> Result<Option<String>, JsError> {
        // A key-array replacer filters object properties only; the top-level
        // value is never filtered by it (ECMA-262 SerializeJSONProperty).
        let skip_replacer = depth == 0 && matches!(self.replacer, Some(Replacer::Keys(_)));
        let value = if skip_replacer {
            value.clone()
        } else {
            self.apply_replacer(key, holder, value, in_array)?
        };
        let omit = |in_array: bool| -> Option<String> {
            if in_array {
                Some("null".to_string())
            } else {
                None
            }
        };
        match &value {
            Value::Undefined => Ok(omit(in_array)),
            Value::Null => Ok(Some("null".to_string())),
            Value::Bool(b) => Ok(Some(b.to_string())),
            Value::Number(n) => {
                if n.is_finite() {
                    Ok(Some(number_to_js_string(*n)))
                } else {
                    Ok(Some("null".to_string()))
                }
            }
            Value::String(s) => Ok(Some(quote_json(s))),
            Value::Object(o) => {
                if value.is_callable() {
                    return Ok(omit(in_array));
                }
                let addr = Rc::as_ptr(o) as *const () as usize;
                if self.path.contains(&addr) {
                    return Err(JsError::range_error(
                        "Converting circular structure to JSON",
                        Span::default(),
                    ));
                }
                self.path.push(addr);
                let is_array = matches!(o.borrow().kind, crate::value::ObjectKind::Array);
                let out = if is_array {
                    self.emit_array(o, depth)?
                } else {
                    self.emit_object(o, depth)?
                };
                self.path.pop();
                Ok(Some(out))
            }
        }
    }

    fn emit_array(&mut self, o: &ObjectRef, depth: usize) -> Result<String, JsError> {
        let len = o.borrow().elements.len();
        if len == 0 {
            return Ok("[]".to_string());
        }
        let mut parts = Vec::new();
        for i in 0..len {
            let slot = o.borrow().elements.get(i).cloned().flatten();
            let v = slot.unwrap_or(Value::Null);
            let rendered = self.emit(
                &i.to_string(),
                Some(Value::Object(o.clone())),
                &v,
                depth + 1,
                true,
            )?;
            parts.push(rendered.unwrap_or_else(|| "null".to_string()));
        }
        Ok(self.wrap_lines('[', ']', &parts, depth))
    }

    fn emit_object(&mut self, o: &ObjectRef, depth: usize) -> Result<String, JsError> {
        let keys: Vec<String> = o.borrow().prop_order.clone();
        let mut parts = Vec::new();
        for key in keys {
            if key == "__proto__" {
                continue;
            }
            let raw = {
                let b = o.borrow();
                if let Some(idx) = parse_array_index(&key) {
                    b.elements.get(idx as usize).cloned().flatten()
                } else {
                    match b.props.get(&key) {
                        Some(Property::Data(v)) => Some(v.clone()),
                        _ => None,
                    }
                }
            };
            let value = match raw {
                Some(v) => v,
                None => continue,
            };
            if let Some(rendered) = self.emit(
                &key,
                Some(Value::Object(o.clone())),
                &value,
                depth + 1,
                false,
            )? {
                if self.indent.is_empty() {
                    parts.push(format!("{}:{}", quote_json(&key), rendered));
                } else {
                    parts.push(format!("{}: {}", quote_json(&key), rendered));
                }
            }
        }
        Ok(self.wrap_lines('{', '}', &parts, depth))
    }

    fn wrap_lines(&self, open: char, close: char, parts: &[String], depth: usize) -> String {
        if parts.is_empty() {
            return format!("{open}{close}");
        }
        if self.indent.is_empty() {
            return format!("{}{}{}", open, parts.join(","), close);
        }
        let pad = self.indent.repeat(depth + 1);
        let closing = self.indent.repeat(depth);
        format!(
            "{}\n{}{}\n{}{}",
            open,
            pad,
            parts.join(&format!(",\n{pad}")),
            closing,
            close
        )
    }
}

/// Quote a string as a JSON string literal.
fn quote_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Installation (called from interp::install_builtins)
// ---------------------------------------------------------------------------

/// Install the `JSON` global object with `parse` and `stringify`.
pub(crate) fn install(global: &EnvRef, source: &str) {
    let json = Value::Object(JsObject::ordinary(None));
    let parse_fn = crate::builtins::native_named("parse", move |_this, args| {
        let text = match args.first() {
            Some(v) => v.to_js_string()?,
            None => "undefined".to_string(),
        };
        parse(&text)
    });
    // `stringify` needs the JS source so a replacer function's errors keep
    // their original line/column.
    let stringify_src: String = source.to_string();
    let stringify_fn = crate::builtins::native_named("stringify", move |_this, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::str(stringify_with(
            &value,
            args.get(1),
            args.get(2),
            &stringify_src,
        )?))
    });
    crate::builtins::set_prop(&json, "parse", parse_fn);
    crate::builtins::set_prop(&json, "stringify", stringify_fn);
    Env::declare(global, "JSON", json, BindingKind::Builtin);
}
