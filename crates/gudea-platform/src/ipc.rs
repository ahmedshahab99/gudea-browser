//! Typed, length-prefixed JSON IPC over a child's stdin/stdout.
//!
//! This module provides:
//!
//! * [`IpcFrame`] plus [`encode_frame`] / [`decode_frame`] — a 4-byte
//!   big-endian length header followed by exactly that many UTF-8 JSON bytes,
//!   with strict, typed caps ([`FrameCap`]).
//! * [`IpcRequest`] / [`IpcResponse`] — owned, serializable message types.
//! * [`IpcChannel::send`] / [`IpcChannel::recv`] as methods on [`IpcChannel`], with
//!   the timeout carried as data ([`IpcTimeout`]), plus a single-step
//!   [`IpcChannel::pump_once`] for callers that want an explicit pump.
//!
//! There is no async runtime and no executor: everything is a synchronous,
//! deterministic pump over [`ChildHandle`] streams. The default child handle
//! is backed by `std::process::{Command, Child}` pipes; tests use an in-memory
//! fake instead and never spawn an external process.
//!
//! ## Honest scope
//!
//! * Frames are authenticated by **nothing**. Any peer that can write to the
//!   pipe can forge a frame. Capability checks and attestations are separate
//!   policy layers that the caller must actually apply.
//! * `std` gives child pipes no non-blocking or timeout API. [`IpcChannel::recv`]
//!   checks the [`IpcTimeout`] budget between reads; a single blocking read on
//!   a silent *real* child can still exceed the budget. With the in-memory
//!   fake, reads report `WouldBlock` and the timeout is exact.
//! * No OS sandbox, seccomp filter, Job Object or privilege change is applied.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

/// Number of bytes in the big-endian frame length header.
pub const IPC_HEADER_LEN: usize = 4;

/// Errors produced by framing, JSON decoding and channel I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcError {
    /// A header or payload was cut short.
    IncompleteFrame,
    /// A frame declared a zero-length payload.
    EmptyFrame,
    /// A frame declared more payload bytes than the cap allows.
    FrameTooLarge {
        /// Declared payload length.
        declared: usize,
        /// Configured cap.
        cap: usize,
    },
    /// A caller supplied a cap of zero or above the hard maximum.
    InvalidCap(usize),
    /// Payload bytes were not valid UTF-8.
    InvalidUtf8,
    /// JSON was malformed, had trailing bytes, or violated a strict rule.
    InvalidJson(String),
    /// A required typed field was missing.
    MissingField(&'static str),
    /// A field had the wrong JSON type.
    UnexpectedType(&'static str),
    /// A typed field carried an unknown discriminant string.
    UnknownDiscriminant(String),
    /// An object contained a field this decoder does not accept.
    UnknownField(String),
    /// The timeout budget elapsed before a full frame arrived.
    Timeout {
        /// Budget in milliseconds.
        budget_ms: u128,
    },
    /// The child closed its stdout before a full frame arrived.
    ChildEof,
    /// An underlying stream returned an I/O error (stored as text so this
    /// error type stays `Clone + Eq`).
    Io(String),
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IncompleteFrame => f.write_str("incomplete IPC frame"),
            Self::EmptyFrame => f.write_str("empty IPC frame"),
            Self::FrameTooLarge { declared, cap } => {
                write!(f, "frame length {} exceeds cap {}", declared, cap)
            }
            Self::InvalidCap(cap) => write!(f, "invalid frame cap {}", cap),
            Self::InvalidUtf8 => f.write_str("IPC payload is not valid UTF-8"),
            Self::InvalidJson(reason) => write!(f, "invalid JSON: {}", reason),
            Self::MissingField(name) => write!(f, "missing IPC field {}", name),
            Self::UnexpectedType(name) => write!(f, "unexpected type for IPC field {}", name),
            Self::UnknownDiscriminant(value) => {
                write!(f, "unknown IPC discriminant {:?}", value)
            }
            Self::UnknownField(name) => write!(f, "unknown IPC field {:?}", name),
            Self::Timeout { budget_ms } => write!(f, "IPC timeout after {} ms", budget_ms),
            Self::ChildEof => f.write_str("child closed stdout before a complete frame"),
            Self::Io(message) => write!(f, "IPC I/O error: {}", message),
        }
    }
}

impl std::error::Error for IpcError {}

/// Strict bound on the payload size of one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameCap {
    max: usize,
}

impl FrameCap {
    /// Default cap: 64 KiB.
    pub const DEFAULT: Self = Self { max: 64 * 1024 };
    /// Hard maximum cap: 1 MiB. Callers cannot exceed this even if they try.
    pub const MAX: Self = Self { max: 1024 * 1024 };

    /// Builds a cap, rejecting zero and anything above [`FrameCap::MAX`].
    pub fn new(max: usize) -> Result<Self, IpcError> {
        if max == 0 || max > Self::MAX.max {
            return Err(IpcError::InvalidCap(max));
        }
        Ok(Self { max })
    }

    /// Maximum accepted payload length in bytes.
    pub fn max_payload(self) -> usize {
        self.max
    }
}

impl Default for FrameCap {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A decoded frame: the exact UTF-8 JSON payload, without its length header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpcFrame {
    payload: String,
}

impl IpcFrame {
    /// The JSON payload as a string.
    pub fn payload(&self) -> &str {
        &self.payload
    }

    /// The JSON payload bytes.
    pub fn payload_bytes(&self) -> &[u8] {
        self.payload.as_bytes()
    }
}

/// Encodes a payload as a length-prefixed frame.
///
/// Rejects empty payloads and anything larger than `cap`.
pub fn encode_frame(payload: &[u8], cap: FrameCap) -> Result<Vec<u8>, IpcError> {
    if payload.is_empty() {
        return Err(IpcError::EmptyFrame);
    }
    if payload.len() > cap.max_payload() {
        return Err(IpcError::FrameTooLarge {
            declared: payload.len(),
            cap: cap.max_payload(),
        });
    }
    let length = payload.len() as u32;
    let mut out = Vec::with_capacity(IPC_HEADER_LEN + payload.len());
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Decodes one frame from the front of `buf`.
///
/// Returns the frame and the number of bytes consumed. A truncated header or
/// payload yields [`IpcError::IncompleteFrame`], so callers can buffer and
/// retry. Declared lengths are validated against `cap` **before** any payload
/// is read or allocated.
pub fn decode_frame(buf: &[u8], cap: FrameCap) -> Result<(IpcFrame, usize), IpcError> {
    if buf.len() < IPC_HEADER_LEN {
        return Err(IpcError::IncompleteFrame);
    }
    let length = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if length == 0 {
        return Err(IpcError::EmptyFrame);
    }
    if length > cap.max_payload() {
        return Err(IpcError::FrameTooLarge {
            declared: length,
            cap: cap.max_payload(),
        });
    }
    let total = IPC_HEADER_LEN + length;
    if buf.len() < total {
        return Err(IpcError::IncompleteFrame);
    }
    let payload = std::str::from_utf8(&buf[IPC_HEADER_LEN..total])
        .map_err(|_| IpcError::InvalidUtf8)?
        .to_string();
    Ok((IpcFrame { payload }, total))
}

// ---------------------------------------------------------------------------
// Minimal strict JSON (std-only, no serde). Supports the subset used by the
// wire types: objects, arrays, strings with escapes, unsigned integers,
// booleans and null. Numbers are deliberately restricted to u64: the wire
// types only ever carry u64 ids, and rejecting floats keeps decoding strict.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(u64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl JsonValue {
    fn write_compact(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Number(n) => out.push_str(&n.to_string()),
            Self::String(s) => write_json_string(s, out),
            Self::Array(values) => {
                out.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    value.write_compact(out);
                }
                out.push(']');
            }
            Self::Object(map) => {
                out.push('{');
                for (index, (key, value)) in map.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_json_string(key, out);
                    out.push(':');
                    value.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn to_compact_string(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, IpcError> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => Ok(JsonValue::String(self.parse_string()?)),
            Some(b't') => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            Some(b'0'..=b'9') => self.parse_number(),
            Some(_) => Err(IpcError::InvalidJson(format!(
                "unexpected byte at offset {}",
                self.pos
            ))),
            None => Err(IpcError::InvalidJson("unexpected end of input".to_string())),
        }
    }

    fn expect_literal(&mut self, literal: &[u8]) -> Result<(), IpcError> {
        if self.bytes.get(self.pos..self.pos + literal.len()) == Some(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(IpcError::InvalidJson(format!(
                "invalid literal at offset {}",
                self.pos
            )))
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue, IpcError> {
        let start = self.pos;
        if self.peek() == Some(b'0') {
            self.pos += 1;
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(IpcError::InvalidJson(format!(
                    "leading zero in number at offset {}",
                    start
                )));
            }
        } else {
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E' | b'+' | b'-')) {
            return Err(IpcError::InvalidJson(format!(
                "non-integer number at offset {}",
                start
            )));
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| IpcError::InvalidJson("non-UTF-8 number".to_string()))?;
        let value = text.parse::<u64>().map_err(|_| {
            IpcError::InvalidJson(format!("number out of range at offset {}", start))
        })?;
        Ok(JsonValue::Number(value))
    }

    fn hex_digit(&mut self) -> Result<u16, IpcError> {
        let byte = self
            .peek()
            .ok_or_else(|| IpcError::InvalidJson("truncated unicode escape".to_string()))?;
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return Err(IpcError::InvalidJson("invalid unicode escape".to_string())),
        };
        self.pos += 1;
        Ok(digit as u16)
    }

    fn parse_unicode_escape(&mut self) -> Result<char, IpcError> {
        let mut code: u16 = 0;
        for _ in 0..4 {
            code = code * 16 + self.hex_digit()?;
        }
        if (0xD800..=0xDBFF).contains(&code) {
            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                return Err(IpcError::InvalidJson("missing low surrogate".to_string()));
            }
            self.pos += 2;
            let mut low: u16 = 0;
            for _ in 0..4 {
                low = low * 16 + self.hex_digit()?;
            }
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(IpcError::InvalidJson("invalid low surrogate".to_string()));
            }
            let combined = 0x10000 + (((code as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
            char::from_u32(combined)
                .ok_or_else(|| IpcError::InvalidJson("invalid surrogate pair".to_string()))
        } else if (0xDC00..=0xDFFF).contains(&code) {
            Err(IpcError::InvalidJson("lone low surrogate".to_string()))
        } else {
            char::from_u32(code as u32)
                .ok_or_else(|| IpcError::InvalidJson("invalid unicode escape".to_string()))
        }
    }

    fn parse_string(&mut self) -> Result<String, IpcError> {
        if self.peek() != Some(b'"') {
            return Err(IpcError::InvalidJson("expected string".to_string()));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| IpcError::InvalidJson("unterminated string".to_string()))?;
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let escape = self
                        .peek()
                        .ok_or_else(|| IpcError::InvalidJson("truncated escape".to_string()))?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.parse_unicode_escape()?),
                        _ => return Err(IpcError::InvalidJson("invalid escape".to_string())),
                    }
                }
                0x00..=0x1F => {
                    return Err(IpcError::InvalidJson(
                        "unescaped control character in string".to_string(),
                    ));
                }
                _ => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| IpcError::InvalidJson("invalid UTF-8".to_string()))?;
                    let c = rest
                        .chars()
                        .next()
                        .ok_or_else(|| IpcError::InvalidJson("unexpected EOS".to_string()))?;
                    out.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, IpcError> {
        self.pos += 1;
        let mut values = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(values));
        }
        loop {
            values.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(values));
                }
                _ => return Err(IpcError::InvalidJson("expected ',' or ']'".to_string())),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, IpcError> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(IpcError::InvalidJson("expected ':'".to_string()));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            if map.insert(key.clone(), value).is_some() {
                return Err(IpcError::InvalidJson(format!("duplicate key {:?}", key)));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(IpcError::InvalidJson("expected ',' or '}'".to_string())),
            }
        }
    }
}

fn parse_json(input: &str) -> Result<JsonValue, IpcError> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(IpcError::InvalidJson("trailing characters".to_string()));
    }
    Ok(value)
}

fn as_object(value: &JsonValue) -> Result<&BTreeMap<String, JsonValue>, IpcError> {
    match value {
        JsonValue::Object(map) => Ok(map),
        _ => Err(IpcError::UnexpectedType("object")),
    }
}

fn get_string<'a>(
    object: &'a BTreeMap<String, JsonValue>,
    key: &'static str,
) -> Result<&'a str, IpcError> {
    match object.get(key) {
        Some(JsonValue::String(value)) => Ok(value),
        Some(_) => Err(IpcError::UnexpectedType(key)),
        None => Err(IpcError::MissingField(key)),
    }
}

fn get_number(object: &BTreeMap<String, JsonValue>, key: &'static str) -> Result<u64, IpcError> {
    match object.get(key) {
        Some(JsonValue::Number(value)) => Ok(*value),
        Some(_) => Err(IpcError::UnexpectedType(key)),
        None => Err(IpcError::MissingField(key)),
    }
}

fn reject_unknown(object: &BTreeMap<String, JsonValue>, allowed: &[&str]) -> Result<(), IpcError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(IpcError::UnknownField(key.clone()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Typed messages
// ---------------------------------------------------------------------------

/// Status carried by an [`IpcResponse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseStatus {
    /// The operation succeeded.
    Ok,
    /// The operation was denied by policy (e.g. an attestation check).
    Denied,
    /// The operation failed for a non-policy reason.
    Error,
}

impl ResponseStatus {
    /// Stable lowercase wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Denied => "denied",
            Self::Error => "error",
        }
    }

    fn from_str(value: &str) -> Result<Self, IpcError> {
        match value {
            "ok" => Ok(Self::Ok),
            "denied" => Ok(Self::Denied),
            "error" => Ok(Self::Error),
            other => Err(IpcError::UnknownDiscriminant(other.to_string())),
        }
    }
}

/// A typed request sent to a child over IPC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpcRequest {
    /// Caller-chosen correlation id, echoed in the response.
    pub request_id: u64,
    /// Id assigned by the supervisor, matching the `--child-mode` argument.
    pub child_id: u64,
    /// Process key of the target child (data, tied to its attestation).
    pub process_key: String,
    /// Stable operation name (see `gudea_security::Operation::as_str`).
    pub operation: String,
    /// Canonical origin key of the caller.
    pub origin: String,
    /// Capability token id presented by the caller.
    pub token_id: u64,
    /// Opaque request payload.
    pub payload: String,
}

impl IpcRequest {
    fn to_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("type".to_string(), JsonValue::String("request".to_string()));
        map.insert("request_id".to_string(), JsonValue::Number(self.request_id));
        map.insert("child_id".to_string(), JsonValue::Number(self.child_id));
        map.insert(
            "process_key".to_string(),
            JsonValue::String(self.process_key.clone()),
        );
        map.insert(
            "operation".to_string(),
            JsonValue::String(self.operation.clone()),
        );
        map.insert("origin".to_string(), JsonValue::String(self.origin.clone()));
        map.insert("token_id".to_string(), JsonValue::Number(self.token_id));
        map.insert(
            "payload".to_string(),
            JsonValue::String(self.payload.clone()),
        );
        JsonValue::Object(map)
    }

    fn from_value(value: &JsonValue) -> Result<Self, IpcError> {
        let object = as_object(value)?;
        let kind = get_string(object, "type")?;
        if kind != "request" {
            return Err(IpcError::UnknownDiscriminant(kind.to_string()));
        }
        reject_unknown(
            object,
            &[
                "type",
                "request_id",
                "child_id",
                "process_key",
                "operation",
                "origin",
                "token_id",
                "payload",
            ],
        )?;
        Ok(Self {
            request_id: get_number(object, "request_id")?,
            child_id: get_number(object, "child_id")?,
            process_key: get_string(object, "process_key")?.to_string(),
            operation: get_string(object, "operation")?.to_string(),
            origin: get_string(object, "origin")?.to_string(),
            token_id: get_number(object, "token_id")?,
            payload: get_string(object, "payload")?.to_string(),
        })
    }
}

/// A typed response returned by a child over IPC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpcResponse {
    /// Correlation id from the corresponding request.
    pub request_id: u64,
    /// Id of the child that produced the response.
    pub child_id: u64,
    /// Outcome status.
    pub status: ResponseStatus,
    /// Human-readable reason, empty on success.
    pub reason: String,
    /// Opaque response payload.
    pub payload: String,
}

impl IpcResponse {
    fn to_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert(
            "type".to_string(),
            JsonValue::String("response".to_string()),
        );
        map.insert("request_id".to_string(), JsonValue::Number(self.request_id));
        map.insert("child_id".to_string(), JsonValue::Number(self.child_id));
        map.insert(
            "status".to_string(),
            JsonValue::String(self.status.as_str().to_string()),
        );
        map.insert("reason".to_string(), JsonValue::String(self.reason.clone()));
        map.insert(
            "payload".to_string(),
            JsonValue::String(self.payload.clone()),
        );
        JsonValue::Object(map)
    }

    fn from_value(value: &JsonValue) -> Result<Self, IpcError> {
        let object = as_object(value)?;
        let kind = get_string(object, "type")?;
        if kind != "response" {
            return Err(IpcError::UnknownDiscriminant(kind.to_string()));
        }
        reject_unknown(
            object,
            &[
                "type",
                "request_id",
                "child_id",
                "status",
                "reason",
                "payload",
            ],
        )?;
        Ok(Self {
            request_id: get_number(object, "request_id")?,
            child_id: get_number(object, "child_id")?,
            status: ResponseStatus::from_str(get_string(object, "status")?)?,
            reason: get_string(object, "reason")?.to_string(),
            payload: get_string(object, "payload")?.to_string(),
        })
    }
}

/// Serializes and frames a request.
pub fn encode_request(request: &IpcRequest, cap: FrameCap) -> Result<Vec<u8>, IpcError> {
    encode_frame(request.to_value().to_compact_string().as_bytes(), cap)
}

/// Serializes and frames a response.
pub fn encode_response(response: &IpcResponse, cap: FrameCap) -> Result<Vec<u8>, IpcError> {
    encode_frame(response.to_value().to_compact_string().as_bytes(), cap)
}

/// Decodes a frame's JSON payload into a typed request.
pub fn parse_request(frame: &IpcFrame) -> Result<IpcRequest, IpcError> {
    IpcRequest::from_value(&parse_json(frame.payload())?)
}

/// Decodes a frame's JSON payload into a typed response.
pub fn parse_response(frame: &IpcFrame) -> Result<IpcResponse, IpcError> {
    IpcResponse::from_value(&parse_json(frame.payload())?)
}

/// Exact, fully framed round trip helpers (useful in tests and simple calls).
pub fn request_to_frame(request: &IpcRequest, cap: FrameCap) -> Result<IpcFrame, IpcError> {
    let (frame, _) = decode_frame(&encode_request(request, cap)?, cap)?;
    Ok(frame)
}

/// Receives budget as data: how long `recv` may keep pumping before failing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpcTimeout {
    duration: Duration,
}

impl IpcTimeout {
    /// Builds a timeout from milliseconds.
    pub const fn from_millis(milliseconds: u64) -> Self {
        Self {
            duration: Duration::from_millis(milliseconds),
        }
    }

    /// Builds a timeout from a `Duration`.
    pub fn from_duration(duration: Duration) -> Self {
        Self { duration }
    }

    /// The underlying duration.
    pub fn duration(self) -> Duration {
        self.duration
    }

    /// Whether this is an immediate (zero) timeout.
    pub fn is_zero(self) -> bool {
        self.duration.is_zero()
    }
}

impl Default for IpcTimeout {
    fn default() -> Self {
        Self::from_millis(1000)
    }
}

/// Minimal interface the IPC channel needs from a child.
///
/// Both the real `std::process::Child` handle and the in-memory fake implement
/// this. It deliberately exposes only pipes and liveness, no OS capabilities.
pub trait ChildHandle {
    /// Supervisor-assigned child id.
    fn id(&self) -> u64;
    /// Stream written by the parent (the child's stdin).
    fn stdin(&mut self) -> &mut dyn Write;
    /// Stream read by the parent (the child's stdout).
    fn stdout(&mut self) -> &mut dyn Read;
    /// Best-effort termination.
    fn kill(&mut self) -> Result<(), IpcError>;
    /// Whether the child is still running.
    fn is_alive(&mut self) -> bool;
}

/// Outcome of one explicit read/pump step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PumpOutcome {
    /// A complete typed response was decoded.
    Message(IpcResponse),
    /// Bytes were read but no complete frame is available yet.
    NeedMore,
    /// No bytes are available right now.
    WouldBlock,
    /// The child closed stdout.
    Eof,
}

/// A synchronous IPC channel over a child's pipes.
///
/// Owns the child handle and a partial inbound buffer. `recv` checks the
/// configured [`IpcTimeout`] between pump steps; `pump_once` lets callers drive
/// the state machine explicitly without any async runtime.
pub struct IpcChannel {
    child: Box<dyn ChildHandle>,
    inbound: Vec<u8>,
    cap: FrameCap,
    timeout: IpcTimeout,
}

impl IpcChannel {
    /// Wraps a child handle.
    pub fn new(child: Box<dyn ChildHandle>, cap: FrameCap, timeout: IpcTimeout) -> Self {
        Self {
            child,
            inbound: Vec::new(),
            cap,
            timeout,
        }
    }

    /// Configured frame cap.
    pub fn cap(&self) -> FrameCap {
        self.cap
    }

    /// Configured timeout.
    pub fn timeout(&self) -> IpcTimeout {
        self.timeout
    }

    /// Replaces the timeout (still data, no runtime).
    pub fn set_timeout(&mut self, timeout: IpcTimeout) {
        self.timeout = timeout;
    }

    /// Child id.
    pub fn child_id(&self) -> u64 {
        self.child.id()
    }

    /// Borrow the underlying child.
    pub fn child(&self) -> &dyn ChildHandle {
        self.child.as_ref()
    }

    /// Mutably borrow the underlying child.
    pub fn child_mut(&mut self) -> &mut dyn ChildHandle {
        self.child.as_mut()
    }

    /// Number of buffered inbound bytes not yet forming a complete frame.
    pub fn buffered_bytes(&self) -> usize {
        self.inbound.len()
    }

    /// Sends one framed request to the child.
    pub fn send(&mut self, request: &IpcRequest) -> Result<(), IpcError> {
        let wire = encode_request(request, self.cap)?;
        self.child
            .stdin()
            .write_all(&wire)
            .map_err(|error| IpcError::Io(error.to_string()))?;
        self.child
            .stdin()
            .flush()
            .map_err(|error| IpcError::Io(error.to_string()))?;
        Ok(())
    }

    /// Performs one explicit pump step.
    ///
    /// Callers that want full control can loop on this themselves; [`Self::recv`]
    /// is the convenience loop with the timeout applied.
    pub fn pump_once(&mut self) -> Result<PumpOutcome, IpcError> {
        if let Some(response) = self.try_take_message()? {
            return Ok(PumpOutcome::Message(response));
        }
        let mut chunk = [0u8; 4096];
        match self.child.stdout().read(&mut chunk) {
            Ok(0) => Ok(PumpOutcome::Eof),
            Ok(count) => {
                self.inbound.extend_from_slice(&chunk[..count]);
                match self.try_take_message()? {
                    Some(response) => Ok(PumpOutcome::Message(response)),
                    None => Ok(PumpOutcome::NeedMore),
                }
            }
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut =>
            {
                Ok(PumpOutcome::WouldBlock)
            }
            Err(error) => Err(IpcError::Io(error.to_string())),
        }
    }

    fn try_take_message(&mut self) -> Result<Option<IpcResponse>, IpcError> {
        match decode_frame(&self.inbound, self.cap) {
            Ok((frame, used)) => {
                self.inbound.drain(..used);
                Ok(Some(parse_response(&frame)?))
            }
            Err(IpcError::IncompleteFrame) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Receives one typed response, using the configured timeout budget.
    pub fn recv(&mut self) -> Result<IpcResponse, IpcError> {
        let deadline = Instant::now()
            .checked_add(self.timeout.duration())
            .unwrap_or_else(Instant::now);
        let budget_ms = self.timeout.duration().as_millis();
        loop {
            match self.pump_once()? {
                PumpOutcome::Message(response) => return Ok(response),
                PumpOutcome::Eof => return Err(IpcError::ChildEof),
                PumpOutcome::NeedMore | PumpOutcome::WouldBlock => {}
            }
            if Instant::now() >= deadline {
                return Err(IpcError::Timeout { budget_ms });
            }
        }
    }

    /// Sends a request and receives the next response.
    pub fn call(&mut self, request: &IpcRequest) -> Result<IpcResponse, IpcError> {
        self.send(request)?;
        self.recv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap() -> FrameCap {
        FrameCap::new(4096).unwrap()
    }

    fn request() -> IpcRequest {
        IpcRequest {
            request_id: 7,
            child_id: 3,
            process_key: "origin:https://example.com".to_string(),
            operation: "read-dom".to_string(),
            origin: "https://example.com".to_string(),
            token_id: 42,
            payload: "hello".to_string(),
        }
    }

    fn response() -> IpcResponse {
        IpcResponse {
            request_id: 7,
            child_id: 3,
            status: ResponseStatus::Ok,
            reason: String::new(),
            payload: "world".to_string(),
        }
    }

    #[test]
    fn frame_round_trip_preserves_payload_and_consumed_bytes() {
        let wire = encode_frame(b"{\"ok\":true}", cap()).unwrap();
        assert_eq!(wire.len(), IPC_HEADER_LEN + 11);
        let (frame, used) = decode_frame(&wire, cap()).unwrap();
        assert_eq!(frame.payload(), "{\"ok\":true}");
        assert_eq!(used, wire.len());
    }

    #[test]
    fn frame_length_prefix_is_big_endian() {
        let payload = vec![b'x'; 300];
        let wire = encode_frame(&payload, cap()).unwrap();
        assert_eq!(&wire[..4], &[0, 0, 1, 44]);
    }

    #[test]
    fn decode_rejects_truncated_header() {
        for n in 0..IPC_HEADER_LEN {
            assert_eq!(
                decode_frame(&vec![0u8; n], cap()),
                Err(IpcError::IncompleteFrame)
            );
        }
    }

    #[test]
    fn decode_rejects_truncated_payload() {
        let mut wire = encode_frame(b"abcdef", cap()).unwrap();
        wire.pop();
        assert_eq!(decode_frame(&wire, cap()), Err(IpcError::IncompleteFrame));
    }

    #[test]
    fn decode_rejects_zero_length_frame() {
        assert_eq!(
            decode_frame(&[0, 0, 0, 0], cap()),
            Err(IpcError::EmptyFrame)
        );
        assert_eq!(encode_frame(b"", cap()), Err(IpcError::EmptyFrame));
    }

    #[test]
    fn decode_checks_cap_before_touching_payload() {
        let huge = u32::MAX.to_be_bytes();
        assert_eq!(
            decode_frame(&huge, cap()),
            Err(IpcError::FrameTooLarge {
                declared: u32::MAX as usize,
                cap: 4096,
            })
        );
        let wire = encode_frame(b"abc", cap()).unwrap();
        assert_eq!(
            decode_frame(&wire, FrameCap::new(2).unwrap()),
            Err(IpcError::FrameTooLarge {
                declared: 3,
                cap: 2,
            })
        );
    }

    #[test]
    fn decode_rejects_invalid_utf8_payload() {
        let mut wire = vec![0, 0, 0, 2];
        wire.extend_from_slice(&[0xff, 0xfe]);
        assert_eq!(decode_frame(&wire, cap()), Err(IpcError::InvalidUtf8));
    }

    #[test]
    fn decode_reports_consumed_bytes_with_trailing_data() {
        let first = encode_frame(b"one", cap()).unwrap();
        let second = encode_frame(b"two", cap()).unwrap();
        let mut both = first.clone();
        both.extend_from_slice(&second);
        let (frame, used) = decode_frame(&both, cap()).unwrap();
        assert_eq!(frame.payload(), "one");
        assert_eq!(used, first.len());
        let (frame2, used2) = decode_frame(&both[used..], cap()).unwrap();
        assert_eq!(frame2.payload(), "two");
        assert_eq!(used2, second.len());
    }

    #[test]
    fn encode_rejects_oversize_payload() {
        let payload = vec![b'a'; 4097];
        assert_eq!(
            encode_frame(&payload, cap()),
            Err(IpcError::FrameTooLarge {
                declared: 4097,
                cap: 4096,
            })
        );
    }

    #[test]
    fn frame_cap_rejects_zero_and_above_hard_maximum() {
        assert_eq!(FrameCap::new(0), Err(IpcError::InvalidCap(0)));
        assert_eq!(
            FrameCap::new(FrameCap::MAX.max_payload() + 1),
            Err(IpcError::InvalidCap(FrameCap::MAX.max_payload() + 1))
        );
        assert_eq!(FrameCap::default(), FrameCap::DEFAULT);
    }

    #[test]
    fn request_and_response_round_trip_through_frames() {
        let frame = request_to_frame(&request(), cap()).unwrap();
        let decoded = parse_request(&frame).unwrap();
        assert_eq!(decoded, request());
        let response_wire = encode_response(&response(), cap()).unwrap();
        let (frame, _) = decode_frame(&response_wire, cap()).unwrap();
        assert_eq!(parse_response(&frame).unwrap(), response());
    }

    #[test]
    fn json_escapes_special_characters_and_control_bytes() {
        let mut req = request();
        req.payload = "quote:\" slash:\\ newline:\n tab:\t ctrl:\u{01} emoji:🚀".to_string();
        let frame = request_to_frame(&req, cap()).unwrap();
        assert!(frame.payload().contains("\\n"));
        assert!(frame.payload().contains("\\u0001"));
        assert_eq!(parse_request(&frame).unwrap(), req);
    }

    #[test]
    fn json_parser_rejects_trailing_characters() {
        assert!(parse_json(r#"{"a":1} garbage"#).is_err());
        assert!(parse_json(r#"{"a":1}{"b":2}"#).is_err());
    }

    #[test]
    fn json_parser_rejects_duplicate_keys() {
        assert!(parse_json(r#"{"a":1,"a":2}"#).is_err());
    }

    #[test]
    fn json_parser_rejects_non_integer_and_leading_zero_numbers() {
        for text in [r#"{"n":01}"#, r#"{"n":1.5}"#, r#"{"n":-1}"#, r#"{"n":1e3}"#] {
            assert!(parse_json(text).is_err(), "accepted {}", text);
        }
    }

    #[test]
    fn json_parser_rejects_bad_strings_and_unescaped_controls() {
        let corner: String = "\"bad\u{01}value\"".to_string();
        let nul: String = "\"bad\0value\"".to_string();
        for text in [
            r#""unterminated"#,
            r#""bad\qescape""#,
            corner.as_str(),
            nul.as_str(),
        ] {
            assert!(parse_json(text).is_err(), "accepted {:?}", text);
        }
    }

    #[test]
    fn json_parser_rejects_lone_surrogates_but_accepts_pairs() {
        assert!(parse_json(r#""\ud800""#).is_err());
        assert!(parse_json(r#""\udc00""#).is_err());
        assert_eq!(
            parse_json(r#""\ud800\udc00""#).unwrap(),
            JsonValue::String("\u{10000}".to_string())
        );
        assert_eq!(
            parse_json(r#""\ud83d\ude80""#).unwrap(),
            JsonValue::String("🚀".to_string())
        );
    }

    #[test]
    fn typed_messages_reject_unknown_fields() {
        let text = r#"{"type":"request","request_id":1,"child_id":1,"process_key":"k","operation":"read-dom","origin":"https://example.com","token_id":1,"payload":"","extra":true}"#;
        assert_eq!(
            parse_request(&IpcFrame {
                payload: text.to_string()
            }),
            Err(IpcError::UnknownField("extra".to_string()))
        );
    }

    #[test]
    fn typed_messages_reject_missing_fields_and_wrong_types() {
        let missing = r#"{"type":"request","request_id":1}"#;
        assert_eq!(
            parse_request(&IpcFrame {
                payload: missing.to_string()
            }),
            Err(IpcError::MissingField("child_id"))
        );
        let wrong_type = r#"{"type":"request","request_id":"one","child_id":1,"process_key":"k","operation":"read-dom","origin":"https://example.com","token_id":1,"payload":""}"#;
        assert_eq!(
            parse_request(&IpcFrame {
                payload: wrong_type.to_string()
            }),
            Err(IpcError::UnexpectedType("request_id"))
        );
    }

    #[test]
    fn typed_messages_check_discriminants_and_status() {
        let wrong_type = r#"{"type":"response","request_id":1,"child_id":1,"status":"ok","reason":"","payload":""}"#;
        assert!(matches!(
            parse_request(&IpcFrame {
                payload: wrong_type.to_string()
            }),
            Err(IpcError::UnknownDiscriminant(_))
        ));
        for (name, expected) in [
            ("ok", ResponseStatus::Ok),
            ("denied", ResponseStatus::Denied),
            ("error", ResponseStatus::Error),
        ] {
            let text = format!(
                r#"{{"type":"response","request_id":1,"child_id":1,"status":"{}","reason":"","payload":""}}"#,
                name
            );
            let response = parse_response(&IpcFrame { payload: text }).unwrap();
            assert_eq!(response.status, expected);
            assert_eq!(expected.as_str(), name);
        }
        let bad = r#"{"type":"response","request_id":1,"child_id":1,"status":"maybe","reason":"","payload":""}"#;
        assert!(matches!(
            parse_response(&IpcFrame {
                payload: bad.to_string()
            }),
            Err(IpcError::UnknownDiscriminant(_))
        ));
    }

    #[test]
    fn timeout_is_plain_data() {
        let timeout = IpcTimeout::from_millis(5);
        assert_eq!(timeout.duration(), Duration::from_millis(5));
        assert!(!timeout.is_zero());
        assert!(IpcTimeout::from_millis(0).is_zero());
        assert_eq!(IpcTimeout::default(), IpcTimeout::from_millis(1000));
    }

    #[test]
    fn error_display_is_human_readable() {
        assert!(IpcError::IncompleteFrame.to_string().contains("incomplete"));
        assert!(IpcError::ChildEof.to_string().contains("child"));
        assert!(IpcError::Timeout { budget_ms: 5 }
            .to_string()
            .contains("5 ms"));
    }
}
