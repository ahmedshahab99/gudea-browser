//! A tiny, correct JSON writer (std-only) for the `--json` report.
//!
//! Only the value shapes the benchmark report needs are represented.
//! Strings are escaped per RFC 8259 §7; numbers are carried as `u64` so
//! nanosecond durations keep every digit. No external serde dependency.

/// A JSON value the report needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Json {
    /// JSON `null`.
    Null,
    /// JSON `true` / `false`.
    Bool(bool),
    /// A non-negative integer literal (e.g. a duration in nanoseconds).
    Num(u64),
    /// A JSON string.
    Str(String),
    /// A JSON array.
    Arr(Vec<Json>),
    /// A JSON object. Keys are emitted in insertion order.
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// Convenience constructor for a string value.
    pub fn string(value: impl Into<String>) -> Self {
        Json::Str(value.into())
    }

    /// Convenience constructor for an object built from key/value pairs.
    pub fn object(entries: Vec<(&str, Json)>) -> Self {
        Json::Obj(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    /// Serializes this value to compact JSON (no insignificant whitespace).
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Num(n) => {
                use std::fmt::Write as _;
                let _ = write!(out, "{n}");
            }
            Json::Str(s) => {
                out.push('"');
                escape_string(s, out);
                out.push('"');
            }
            Json::Arr(values) => {
                out.push('[');
                for (i, value) in values.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    value.write(out);
                }
                out.push(']');
            }
            Json::Obj(entries) => {
                out.push('{');
                for (i, (key, value)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('"');
                    escape_string(key, out);
                    out.push_str("\":");
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// Appends the escaped body of a JSON string (without the surrounding
/// quotes) to `out`. Handles `"`, `\\`, control characters U+0000..U+001F
/// and emits all other characters — including non-ASCII — verbatim as UTF-8.
pub fn escape_string(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_all_required_characters() {
        let mut out = String::new();
        escape_string("a\"b\\c\n\r\t\u{08}\u{0c}\u{01}", &mut out);
        assert_eq!(out, "a\\\"b\\\\c\\n\\r\\t\\b\\f\\u0001");
    }

    #[test]
    fn keeps_unicode_verbatim() {
        let value = Json::string("café \u{2022} 日本語");
        assert_eq!(value.to_json(), "\"café \u{2022} 日本語\"");
    }

    #[test]
    fn serializes_every_shape() {
        let value = Json::object(vec![
            ("null", Json::Null),
            ("bool", Json::Bool(true)),
            ("num", Json::Num(42)),
            ("arr", Json::Arr(vec![Json::Num(1), Json::string("x")])),
        ]);
        assert_eq!(
            value.to_json(),
            "{\"null\":null,\"bool\":true,\"num\":42,\"arr\":[1,\"x\"]}"
        );
    }

    #[test]
    fn keys_are_escaped_too() {
        let value = Json::object(vec![("a\"b", Json::Num(1))]);
        assert_eq!(value.to_json(), "{\"a\\\"b\":1}");
    }
}
