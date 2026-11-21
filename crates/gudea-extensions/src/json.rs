//! Minimal first-party JSON value, parser and serializer for manifest data.
//!
//! This is deliberately a **subset** implementation with no `serde`
//! dependency and no third-party crates:
//!
//! * objects (with duplicate-key rejection), arrays, strings, numbers,
//!   booleans and `null`;
//! * all JSON string escapes (`\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t`,
//!   `\uXXXX` including surrogate pairs);
//! * numbers are kept as their **validated original lexeme** so that a
//!   parse/serialize round trip does not silently change `1.0` into `1`;
//! * keys are stored in a [`BTreeMap`], giving deterministic serialization.
//!
//! Non-goals: streaming, arbitrary-precision numbers, JSON5/comments,
//! duplicate-key "last wins" behavior, and any transformation of data beyond
//! parsing and faithful serialization.

use std::collections::BTreeMap;
use std::fmt;

/// A JSON value. Numbers retain their validated source lexeme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    /// A stable lowercase type name, used in typed error messages.
    pub fn kind(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "boolean",
            Json::Number(_) => "number",
            Json::String(_) => "string",
            Json::Array(_) => "array",
            Json::Object(_) => "object",
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Json::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The validated source lexeme of a number, e.g. `"1.5e+2"`.
    pub fn as_number(&self) -> Option<&str> {
        match self {
            Json::Number(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        self.as_number().and_then(|n| n.parse::<f64>().ok())
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }

    /// Looks up a key in an object; returns `None` for every other kind.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object().and_then(|map| map.get(key))
    }
}

/// Why JSON parsing failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonErrorKind {
    UnexpectedEnd,
    UnexpectedCharacter(char),
    UnterminatedString,
    ControlCharacterInString,
    InvalidEscape(char),
    InvalidUnicodeEscape,
    LoneSurrogate(u16),
    InvalidUtf8,
    InvalidNumber,
    ExpectedColon,
    ExpectedCommaOrClose,
    DuplicateKey(String),
    InvalidLiteral,
    TrailingCharacters,
}

/// A parse failure with a byte offset into the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub offset: usize,
    pub kind: JsonErrorKind,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match &self.kind {
            JsonErrorKind::UnexpectedEnd => "unexpected end of input".to_string(),
            JsonErrorKind::UnexpectedCharacter(c) => format!("unexpected character {:?}", c),
            JsonErrorKind::UnterminatedString => "unterminated string".to_string(),
            JsonErrorKind::ControlCharacterInString => {
                "unescaped control character in string".to_string()
            }
            JsonErrorKind::InvalidEscape(c) => format!("invalid escape '\\{}'", c),
            JsonErrorKind::InvalidUnicodeEscape => "invalid \\u escape".to_string(),
            JsonErrorKind::LoneSurrogate(v) => format!("lone surrogate U+{:04X}", v),
            JsonErrorKind::InvalidUtf8 => "invalid UTF-8 in string".to_string(),
            JsonErrorKind::InvalidNumber => "invalid number".to_string(),
            JsonErrorKind::ExpectedColon => "expected ':'".to_string(),
            JsonErrorKind::ExpectedCommaOrClose => "expected ',' or closing delimiter".to_string(),
            JsonErrorKind::DuplicateKey(key) => format!("duplicate object key {:?}", key),
            JsonErrorKind::InvalidLiteral => "invalid literal".to_string(),
            JsonErrorKind::TrailingCharacters => "trailing characters after value".to_string(),
        };
        write!(f, "{} at byte {}", reason, self.offset)
    }
}

impl std::error::Error for JsonError {}

/// Parses one complete JSON value. Leading/trailing whitespace is allowed;
/// trailing non-whitespace data is an error.
pub fn parse(input: &str) -> Result<Json, JsonError> {
    let mut parser = Parser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    parser.skip_whitespace();
    let value = parser.parse_value()?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(parser.error(JsonErrorKind::TrailingCharacters));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn error(&self, kind: JsonErrorKind) -> JsonError {
        JsonError {
            offset: self.pos,
            kind,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(
            self.peek(),
            Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
        ) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Json, JsonError> {
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(Json::String),
            Some(b't') => self.parse_literal(b"true", Json::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", Json::Bool(false)),
            Some(b'n') => self.parse_literal(b"null", Json::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(c) => Err(self.error(JsonErrorKind::UnexpectedCharacter(c as char))),
            None => Err(self.error(JsonErrorKind::UnexpectedEnd)),
        }
    }

    fn parse_object(&mut self) -> Result<Json, JsonError> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(map));
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(self.error(JsonErrorKind::UnexpectedCharacter(
                    self.peek().map(|b| b as char).unwrap_or('\0'),
                )));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(self.error(JsonErrorKind::ExpectedColon));
            }
            self.pos += 1;
            self.skip_whitespace();
            let value = self.parse_value()?;
            if map.insert(key.clone(), value).is_some() {
                return Err(JsonError {
                    offset: self.pos,
                    kind: JsonErrorKind::DuplicateKey(key),
                });
            }
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(map));
                }
                _ => return Err(self.error(JsonErrorKind::ExpectedCommaOrClose)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<Json, JsonError> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_whitespace();
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error(JsonErrorKind::ExpectedCommaOrClose)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        self.pos += 1; // opening quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = match self.peek() {
                Some(b) => b,
                None => return Err(self.error(JsonErrorKind::UnterminatedString)),
            };
            self.pos += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escape = match self.peek() {
                        Some(b) => b,
                        None => return Err(self.error(JsonErrorKind::UnterminatedString)),
                    };
                    self.pos += 1;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let first = self.parse_hex4()?;
                            let code_point = if (0xD800..=0xDBFF).contains(&first) {
                                if self.peek() != Some(b'\\') {
                                    return Err(self.error(JsonErrorKind::LoneSurrogate(first)));
                                }
                                self.pos += 1;
                                if self.peek() != Some(b'u') {
                                    return Err(self.error(JsonErrorKind::LoneSurrogate(first)));
                                }
                                self.pos += 1;
                                let second = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return Err(self.error(JsonErrorKind::LoneSurrogate(first)));
                                }
                                0x10000
                                    + (((first as u32) - 0xD800) << 10)
                                    + ((second as u32) - 0xDC00)
                            } else if (0xDC00..=0xDFFF).contains(&first) {
                                return Err(self.error(JsonErrorKind::LoneSurrogate(first)));
                            } else {
                                first as u32
                            };
                            let ch = char::from_u32(code_point)
                                .ok_or_else(|| self.error(JsonErrorKind::LoneSurrogate(first)))?;
                            let mut buffer = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
                        }
                        other => {
                            return Err(self.error(JsonErrorKind::InvalidEscape(other as char)))
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(self.error(JsonErrorKind::ControlCharacterInString));
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| self.error(JsonErrorKind::InvalidUtf8))
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.error(JsonErrorKind::InvalidUnicodeEscape));
        }
        let mut value = 0u16;
        for _ in 0..4 {
            let byte = self.bytes[self.pos];
            self.pos += 1;
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err(self.error(JsonErrorKind::InvalidUnicodeEscape)),
            };
            value = value * 16 + digit as u16;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error(JsonErrorKind::InvalidNumber));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error(JsonErrorKind::InvalidNumber)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error(JsonErrorKind::InvalidNumber));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error(JsonErrorKind::InvalidNumber));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let lexeme = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.error(JsonErrorKind::InvalidNumber))?;
        Ok(Json::Number(lexeme.to_string()))
    }

    fn parse_literal(&mut self, word: &[u8], value: Json) -> Result<Json, JsonError> {
        if self.bytes[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(value)
        } else {
            Err(self.error(JsonErrorKind::InvalidLiteral))
        }
    }
}

/// Serializes a value to compact, deterministic JSON.
pub fn stringify(value: &Json) -> String {
    let mut out = String::new();
    write_value(value, &mut out);
    out
}

fn write_value(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(number) => out.push_str(number),
        Json::String(s) => write_string(s, out),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Json::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(item, out);
            }
            out.push('}');
        }
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scalars() {
        assert_eq!(parse("null").unwrap(), Json::Null);
        assert_eq!(parse("true").unwrap(), Json::Bool(true));
        assert_eq!(parse("false").unwrap(), Json::Bool(false));
        assert_eq!(
            parse("  -12.5e+2 ").unwrap(),
            Json::Number("-12.5e+2".into())
        );
        assert_eq!(parse("\"hi\"").unwrap(), Json::String("hi".into()));
    }

    #[test]
    fn parses_nested_object_and_array() {
        let value = parse("{\"b\":[1,null,{\"c\":false}],\"a\":true}").unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.keys().collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(value.get("a").unwrap().as_bool(), Some(true));
        let array = value.get("b").unwrap().as_array().unwrap();
        assert_eq!(array.len(), 3);
        assert_eq!(array[2].get("c").unwrap().as_bool(), Some(false));
    }

    #[test]
    fn decodes_all_simple_escapes() {
        let value = parse("\"a\\\"b\\\\c\\/d\\be\\ff\\ng\\rh\\ti\"").unwrap();
        assert_eq!(value.as_str(), Some("a\"b\\c/d\u{08}e\u{0c}f\ng\rh\ti"));
    }

    #[test]
    fn decodes_unicode_and_surrogate_pair() {
        assert_eq!(parse("\"\\u0041\"").unwrap().as_str(), Some("A"));
        assert_eq!(parse("\"\\u00e9\"").unwrap().as_str(), Some("é"));
        assert_eq!(parse("\"\\uD83D\\uDE00\"").unwrap().as_str(), Some("😀"));
    }

    #[test]
    fn rejects_lone_surrogates() {
        assert!(matches!(
            parse("\"\\uD83D\""),
            Err(JsonError {
                kind: JsonErrorKind::LoneSurrogate(0xD83D),
                ..
            })
        ));
        assert!(matches!(
            parse("\"\\uDE00\""),
            Err(JsonError {
                kind: JsonErrorKind::LoneSurrogate(0xDE00),
                ..
            })
        ));
    }

    #[test]
    fn rejects_invalid_escapes_and_control_characters() {
        assert!(matches!(
            parse("\"\\q\""),
            Err(JsonError {
                kind: JsonErrorKind::InvalidEscape('q'),
                ..
            })
        ));
        assert!(matches!(
            parse("\"a\nb\""),
            Err(JsonError {
                kind: JsonErrorKind::ControlCharacterInString,
                ..
            })
        ));
        assert!(matches!(
            parse("\"\\u12\""),
            Err(JsonError {
                kind: JsonErrorKind::InvalidUnicodeEscape,
                ..
            })
        ));
    }

    #[test]
    fn rejects_malformed_numbers() {
        for input in ["01", "-", "1.", "1e", "1e+", "-01"] {
            assert!(
                matches!(
                    parse(input),
                    Err(JsonError {
                        kind: JsonErrorKind::InvalidNumber,
                        ..
                    })
                ),
                "input {:?} should be rejected",
                input
            );
        }
    }

    #[test]
    fn rejects_duplicate_keys_trailing_data_and_bad_structure() {
        assert!(matches!(
            parse("{\"a\":1,\"a\":2}"),
            Err(JsonError {
                kind: JsonErrorKind::DuplicateKey(_),
                ..
            })
        ));
        assert!(matches!(
            parse("1 2"),
            Err(JsonError {
                kind: JsonErrorKind::TrailingCharacters,
                ..
            })
        ));
        assert!(matches!(
            parse("{\"a\" 1}"),
            Err(JsonError {
                kind: JsonErrorKind::ExpectedColon,
                ..
            })
        ));
        assert!(matches!(
            parse("[1 2]"),
            Err(JsonError {
                kind: JsonErrorKind::ExpectedCommaOrClose,
                ..
            })
        ));
        assert!(matches!(
            parse("tru"),
            Err(JsonError {
                kind: JsonErrorKind::InvalidLiteral,
                ..
            })
        ));
    }

    #[test]
    fn stringify_escapes_strings() {
        let value = Json::String("quote:\" slash:\\ tab:\t nul:\u{0000} emoji:😀".into());
        assert_eq!(
            stringify(&value),
            "\"quote:\\\" slash:\\\\ tab:\\t nul:\\u0000 emoji:😀\""
        );
    }

    #[test]
    fn stringify_is_deterministic_and_round_trips() {
        let value = parse("{\"z\":[true,null,1.0],\"a\":{\"k\":\"v\"}}").unwrap();
        let text = stringify(&value);
        assert_eq!(text, "{\"a\":{\"k\":\"v\"},\"z\":[true,null,1.0]}");
        assert_eq!(parse(&text).unwrap(), value);
    }

    #[test]
    fn round_trips_every_escape_and_high_code_point() {
        let original =
            "line\nfeed\tcarriage\rback\u{08}space\u{0c}form\\slash/quote\"\u{1f}\u{7f}😀é";
        let value = Json::String(original.into());
        let reparsed = parse(&stringify(&value)).unwrap();
        assert_eq!(reparsed.as_str(), Some(original));
    }

    #[test]
    fn preserves_number_lexemes() {
        let value = parse("{\"a\":1.0,\"b\":1e+09,\"c\":-0}").unwrap();
        assert_eq!(value.get("a").unwrap().as_number(), Some("1.0"));
        assert_eq!(value.get("b").unwrap().as_number(), Some("1e+09"));
        assert_eq!(value.get("c").unwrap().as_number(), Some("-0"));
        assert_eq!(stringify(&value), "{\"a\":1.0,\"b\":1e+09,\"c\":-0}");
    }
}
