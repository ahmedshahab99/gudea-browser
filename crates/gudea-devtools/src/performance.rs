//! Tiny std-only JSON reader for the `gudea-bench --json` report.
//!
//! The parser accepts the exact value shapes written by
//! `gudea_benchmarks::report::BenchmarkReport::to_json`: objects, arrays,
//! strings (with full RFC 8259 escapes), unsigned integer numbers, booleans
//! and null. It is deliberately not a general-purpose JSON library: numbers
//! are `u64` (nanosecond durations), depth is bounded, and every field this
//! module exposes is **required**. A missing field is an error, never a zero.

use std::collections::HashSet;
use std::fmt;
use std::fmt::Write as _;
use std::time::Duration;

use gudea_benchmarks::fmt_duration;

/// Maximum nesting accepted by the JSON reader (guards against stack abuse).
pub const MAX_JSON_DEPTH: usize = 64;

/// A JSON value as understood by this reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    /// Non-negative integer literal, kept losslessly (nanoseconds).
    Num(u64),
    Str(String),
    Arr(Vec<JsonValue>),
    /// Object entries in insertion order.
    Obj(Vec<(String, JsonValue)>),
}

impl JsonValue {
    /// First value for `key` in an object, or `None` for any other shape.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Borrows the string value, if this is a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Borrows the array, if this is an array.
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Arr(values) => Some(values),
            _ => None,
        }
    }

    /// Borrows the object entries, if this is an object.
    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Obj(entries) => Some(entries),
            _ => None,
        }
    }

    /// Returns the unsigned integer, if this is a number.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Num(n) => Some(*n),
            _ => None,
        }
    }
}

/// Syntax error from [`parse_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonParseError {
    pub message: String,
    /// Byte offset where the error was detected.
    pub position: usize,
}

impl fmt::Display for JsonParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.position)
    }
}

impl std::error::Error for JsonParseError {}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Parser {
            input,
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, JsonParseError> {
        Err(JsonParseError {
            message: message.into(),
            position: self.pos,
        })
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), JsonParseError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            self.error(format!("expected '{}'", byte as char))
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), JsonParseError> {
        if self.input[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            self.error(format!("expected {literal}"))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, JsonParseError> {
        if depth > MAX_JSON_DEPTH {
            return self.error("maximum JSON depth exceeded");
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonValue::Str),
            Some(b't') => {
                self.expect_literal("true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_literal("false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_literal("null")?;
                Ok(JsonValue::Null)
            }
            Some(b'0'..=b'9') => self.parse_number().map(JsonValue::Num),
            Some(c) => self.error(format!("unexpected byte '{}'", c as char)),
            None => self.error("unexpected end of input"),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, JsonParseError> {
        self.expect(b'{')?;
        self.skip_ws();
        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Obj(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return self.error("expected object key string");
            }
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value(depth)?;
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Obj(entries));
                }
                _ => return self.error("expected ',' or '}' in object"),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, JsonParseError> {
        self.expect(b'[')?;
        self.skip_ws();
        let mut values = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Arr(values));
        }
        loop {
            values.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Arr(values));
                }
                _ => return self.error("expected ',' or ']' in array"),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonParseError> {
        self.expect(b'"')?;
        let mut out = String::new();
        let mut start = self.pos;
        loop {
            let i = self.pos;
            match self.peek() {
                Some(b'"') => {
                    // `i` is an ASCII byte, hence a UTF-8 character boundary.
                    out.push_str(&self.input[start..i]);
                    self.pos = i + 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(&self.input[start..i]);
                    self.pos = i + 1;
                    out.push(self.parse_escape()?);
                    start = self.pos;
                }
                Some(c) if c < 0x20 => return self.error("unescaped control character in string"),
                Some(_) => self.pos = i + 1,
                None => return self.error("unterminated string"),
            }
        }
    }

    fn parse_escape(&mut self) -> Result<char, JsonParseError> {
        let escaped = match self.peek() {
            Some(c) => c,
            None => return self.error("unterminated escape sequence"),
        };
        self.pos += 1;
        match escaped {
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'/' => Ok('/'),
            b'b' => Ok('\u{0008}'),
            b'f' => Ok('\u{000c}'),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b't' => Ok('\t'),
            b'u' => {
                let high = self.read_hex4()?;
                let scalar = if (0xD800..=0xDBFF).contains(&high) {
                    if self.peek() != Some(b'\\') || self.bytes.get(self.pos + 1) != Some(&b'u') {
                        return self.error("high surrogate without low surrogate");
                    }
                    self.pos += 2;
                    let low = self.read_hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return self.error("invalid low surrogate");
                    }
                    0x10000 + (((high - 0xD800) as u32) << 10) + (low - 0xDC00) as u32
                } else if (0xDC00..=0xDFFF).contains(&high) {
                    return self.error("lone low surrogate");
                } else {
                    high as u32
                };
                match char::from_u32(scalar) {
                    Some(c) => Ok(c),
                    None => self.error("invalid Unicode escape"),
                }
            }
            _ => self.error("invalid escape sequence"),
        }
    }

    fn read_hex4(&mut self) -> Result<u16, JsonParseError> {
        if self.pos + 4 > self.bytes.len() {
            return self.error("incomplete Unicode escape");
        }
        let mut value: u16 = 0;
        for _ in 0..4 {
            let digit =
                (self.bytes[self.pos] as char)
                    .to_digit(16)
                    .ok_or_else(|| JsonParseError {
                        message: "invalid hex digit in Unicode escape".to_string(),
                        position: self.pos,
                    })?;
            value = value * 16 + digit as u16;
            self.pos += 1;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<u64, JsonParseError> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == start {
            return self.error("expected a number");
        }
        // RFC 8259: a leading zero must be the only digit.
        if self.pos - start > 1 && self.bytes[start] == b'0' {
            return self.error("leading zero in number");
        }
        match self.input[start..self.pos].parse::<u64>() {
            Ok(n) => Ok(n),
            Err(_) => self.error("number out of u64 range"),
        }
    }
}

/// Parses one complete JSON document, rejecting trailing data.
pub fn parse_json(input: &str) -> Result<JsonValue, JsonParseError> {
    let mut parser = Parser::new(input);
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(JsonParseError {
            message: "trailing data after JSON value".to_string(),
            position: parser.pos,
        });
    }
    Ok(value)
}

/// Error raised while turning a JSON document into a [`BenchmarkSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportError {
    /// The input was not valid JSON.
    Json(JsonParseError),
    /// A required field was absent (never substituted with zero).
    Missing { path: String, field: &'static str },
    /// A required field had an unexpected JSON type.
    Type {
        path: String,
        field: &'static str,
        expected: &'static str,
    },
    /// Two stages reported the same id (the dashboard is id-keyed).
    DuplicateStage(String),
}

impl fmt::Display for ReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReportError::Json(e) => write!(f, "invalid benchmark JSON: {e}"),
            ReportError::Missing { path, field } => {
                write!(f, "missing required field {field:?} at {path}")
            }
            ReportError::Type {
                path,
                field,
                expected,
            } => write!(f, "field {field:?} at {path} must be {expected}"),
            ReportError::DuplicateStage(id) => write!(f, "duplicate stage id {id:?}"),
        }
    }
}

impl std::error::Error for ReportError {}

impl From<JsonParseError> for ReportError {
    fn from(error: JsonParseError) -> Self {
        ReportError::Json(error)
    }
}

fn field<'a>(
    value: &'a JsonValue,
    name: &'static str,
    path: &str,
) -> Result<&'a JsonValue, ReportError> {
    value.get(name).ok_or_else(|| ReportError::Missing {
        path: path.to_string(),
        field: name,
    })
}

fn required_str(value: &JsonValue, name: &'static str, path: &str) -> Result<String, ReportError> {
    let v = field(value, name, path)?;
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| ReportError::Type {
            path: path.to_string(),
            field: name,
            expected: "a string",
        })
}

fn required_u64(value: &JsonValue, name: &'static str, path: &str) -> Result<u64, ReportError> {
    let v = field(value, name, path)?;
    v.as_u64().ok_or_else(|| ReportError::Type {
        path: path.to_string(),
        field: name,
        expected: "an unsigned integer",
    })
}

/// The three per-stage timings exposed by the dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageMetrics {
    pub id: String,
    pub median_ns: u64,
    pub mean_ns: u64,
    pub total_ns: u64,
}

/// Metadata and stage timings read from a `gudea-bench --json` report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkSnapshot {
    pub tool: String,
    pub version: String,
    pub profile: String,
    pub iterations: u64,
    pub width: u64,
    pub stages: Vec<StageMetrics>,
}

impl BenchmarkSnapshot {
    /// Looks up one stage by its stable id.
    pub fn stage(&self, id: &str) -> Option<&StageMetrics> {
        self.stages.iter().find(|s| s.id == id)
    }

    /// Human-readable dashboard string. All durations are the measured
    /// nanosecond values from the report, formatted with the benchmark
    /// harness's own `fmt_duration`.
    pub fn dashboard(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "gudea-devtools — performance dashboard");
        let _ = writeln!(out, "tool:       {}", self.tool);
        let _ = writeln!(out, "version:    {}", self.version);
        let _ = writeln!(out, "profile:    {}", self.profile);
        let _ = writeln!(out, "iterations: {}", self.iterations);
        let _ = writeln!(out, "viewport:   {} px", self.width);
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "{:<20} {:>12} {:>12} {:>12}",
            "stage", "median", "mean", "total"
        );
        for stage in &self.stages {
            let _ = writeln!(
                out,
                "{:<20} {:>12} {:>12} {:>12}",
                stage.id,
                fmt_duration(Duration::from_nanos(stage.median_ns)),
                fmt_duration(Duration::from_nanos(stage.mean_ns)),
                fmt_duration(Duration::from_nanos(stage.total_ns)),
            );
        }
        out
    }
}

/// Reads a `BenchmarkReport::to_json()` document.
///
/// Every field used here is required: `tool`, `version`, `profile`,
/// `iterations`, `width`, `stages`, and per stage `id` plus `timing.median_ns`,
/// `timing.mean_ns` and `timing.total_ns`.
pub fn parse_report(input: &str) -> Result<BenchmarkSnapshot, ReportError> {
    let root = parse_json(input)?;
    let tool = required_str(&root, "tool", "$")?;
    let version = required_str(&root, "version", "$")?;
    let profile = required_str(&root, "profile", "$")?;
    let iterations = required_u64(&root, "iterations", "$")?;
    let width = required_u64(&root, "width", "$")?;

    let stages_value = field(&root, "stages", "$")?;
    let stages_array = stages_value.as_array().ok_or_else(|| ReportError::Type {
        path: "$".to_string(),
        field: "stages",
        expected: "an array",
    })?;

    let mut stages = Vec::with_capacity(stages_array.len());
    let mut seen = HashSet::new();
    for (index, stage_value) in stages_array.iter().enumerate() {
        let path = format!("stages[{index}]");
        let id = required_str(stage_value, "id", &path)?;
        if !seen.insert(id.clone()) {
            return Err(ReportError::DuplicateStage(id));
        }
        let timing = field(stage_value, "timing", &path)?;
        let timing_path = format!("{path}.timing");
        let median_ns = required_u64(timing, "median_ns", &timing_path)?;
        let mean_ns = required_u64(timing, "mean_ns", &timing_path)?;
        let total_ns = required_u64(timing, "total_ns", &timing_path)?;
        stages.push(StageMetrics {
            id,
            median_ns,
            mean_ns,
            total_ns,
        });
    }

    Ok(BenchmarkSnapshot {
        tool,
        version,
        profile,
        iterations,
        width,
        stages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_benchmarks::{BenchmarkReport, StageResult, Timing};
    use std::time::Duration;

    /// A real JSON fixture produced by the harness's report builder.
    fn real_report_json() -> String {
        let timing = Timing::from_samples(&[
            Duration::from_millis(1),
            Duration::from_millis(2),
            Duration::from_millis(3),
        ]);
        BenchmarkReport::new(
            "devtools-fixture",
            3,
            1280,
            vec![
                StageResult {
                    id: "html-parse",
                    label: "HTML tokenize + tree build",
                    input_bytes: 1234,
                    units: "nodes/tree",
                    work_units: 42,
                    timing: timing.clone(),
                },
                StageResult {
                    id: "style-compute",
                    label: "style compute",
                    input_bytes: 100,
                    units: "nodes",
                    work_units: 10,
                    timing,
                },
            ],
        )
        .to_json()
    }

    #[test]
    fn parses_real_report_metadata() {
        let snapshot = parse_report(&real_report_json()).unwrap();
        assert_eq!(snapshot.tool, "gudea-bench");
        assert_eq!(snapshot.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(snapshot.profile, "devtools-fixture");
        assert_eq!(snapshot.iterations, 3);
        assert_eq!(snapshot.width, 1280);
    }

    #[test]
    fn stage_timings_equal_timing_from_samples() {
        let timing = Timing::from_samples(&[
            Duration::from_millis(1),
            Duration::from_millis(2),
            Duration::from_millis(3),
        ]);
        let snapshot = parse_report(&real_report_json()).unwrap();
        let stage = snapshot.stage("html-parse").unwrap();
        assert_eq!(stage.median_ns, timing.median.as_nanos() as u64);
        assert_eq!(stage.mean_ns, timing.mean.as_nanos() as u64);
        assert_eq!(stage.total_ns, timing.total.as_nanos() as u64);
    }

    #[test]
    fn every_stage_from_the_builder_is_present() {
        let snapshot = parse_report(&real_report_json()).unwrap();
        assert_eq!(snapshot.stages.len(), 2);
        assert_eq!(snapshot.stages[0].id, "html-parse");
        assert_eq!(snapshot.stages[1].id, "style-compute");
        assert!(snapshot.stage("missing").is_none());
    }

    #[test]
    fn dashboard_shows_profile_and_measured_values() {
        let snapshot = parse_report(&real_report_json()).unwrap();
        let dashboard = snapshot.dashboard();
        assert!(dashboard.contains("devtools-fixture"));
        assert!(dashboard.contains("html-parse"));
        assert!(dashboard.contains("style-compute"));
        let total = snapshot.stage("html-parse").unwrap().total_ns;
        assert!(dashboard.contains(&fmt_duration(Duration::from_nanos(total))));
        assert!(dashboard.contains("1280 px"));
    }

    #[test]
    fn missing_median_ns_is_an_error_not_zero() {
        let json = real_report_json().replace(",\"median_ns\":2000000", "");
        let error = parse_report(&json).unwrap_err();
        assert!(matches!(
            error,
            ReportError::Missing {
                field: "median_ns",
                ..
            }
        ));
    }

    #[test]
    fn missing_mean_ns_is_an_error_not_zero() {
        let json = real_report_json().replace(",\"mean_ns\":2000000", "");
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::Missing {
                field: "mean_ns",
                ..
            })
        ));
    }

    #[test]
    fn missing_total_ns_is_an_error_not_zero() {
        let json = real_report_json().replace(",\"total_ns\":6000000", "");
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::Missing {
                field: "total_ns",
                ..
            })
        ));
    }

    #[test]
    fn missing_timing_object_is_an_error() {
        let json = real_report_json().replace(
            ",\"timing\":{\"iterations\":3,\"min_ns\":1000000,\"median_ns\":2000000,\"mean_ns\":2000000,\"max_ns\":3000000,\"total_ns\":6000000}",
            "",
        );
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::Missing {
                field: "timing",
                ..
            })
        ));
    }

    #[test]
    fn top_level_absence_is_an_error() {
        let json = real_report_json().replace("\"profile\":\"devtools-fixture\",", "");
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::Missing {
                field: "profile",
                ..
            })
        ));
    }

    #[test]
    fn duplicate_stage_ids_are_rejected() {
        // Built by the real report builder; only the id is repeated.
        let timing = Timing::from_samples(&[Duration::from_millis(1)]);
        let stage = || StageResult {
            id: "same-id",
            label: "stage",
            input_bytes: 10,
            units: "units",
            work_units: 1,
            timing: timing.clone(),
        };
        let json = BenchmarkReport::new("dup", 1, 800, vec![stage(), stage()]).to_json();
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::DuplicateStage(_))
        ));
    }

    #[test]
    fn wrong_type_is_an_error() {
        let json = real_report_json().replace("\"median_ns\":2000000", "\"median_ns\":\"x\"");
        assert!(matches!(
            parse_report(&json),
            Err(ReportError::Type {
                field: "median_ns",
                ..
            })
        ));
    }

    #[test]
    fn parser_handles_escapes_and_surrogate_pairs() {
        let value = parse_json(r#"{"a":"\u00e9\n\"\\\/","b":123}"#).unwrap();
        assert_eq!(value.get("a").unwrap().as_str(), Some("é\n\"\\/"));
        assert_eq!(value.get("b").unwrap().as_u64(), Some(123));
        let emoji = parse_json(r#""\ud83d\ude00""#).unwrap();
        assert_eq!(emoji.as_str(), Some("😀"));
    }

    #[test]
    fn parser_rejects_malformed_input() {
        for bad in [
            "{",
            "{\"a\":}",
            "[1,]",
            "01",
            "true false",
            "\"\\q\"",
            "\"a\nb\"",
        ] {
            assert!(parse_json(bad).is_err(), "accepted invalid input {bad:?}");
        }
    }

    #[test]
    fn parser_rejects_excessive_depth() {
        let mut deep = String::new();
        for _ in 0..(MAX_JSON_DEPTH + 2) {
            deep.push('[');
        }
        deep.push('0');
        for _ in 0..(MAX_JSON_DEPTH + 2) {
            deep.push(']');
        }
        assert!(matches!(parse_json(&deep), Err(JsonParseError { .. })));
    }

    #[test]
    fn report_error_display_is_informative() {
        let error = parse_report("{}").unwrap_err();
        let text = error.to_string();
        assert!(text.contains("tool"));
        assert!(text.contains("missing"));
    }
}
