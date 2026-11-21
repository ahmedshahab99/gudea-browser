//! Token definitions for the GUDEA CSS tokenizer (CSS Syntax Level 3 subset).
//!
//! [`Token`] is the token kind produced by [`crate::tokenizer::Tokenizer`].
//! [`SpannedToken`] pairs a token with its byte span in the source text.
//! The module also provides the spec character classifiers
//! ([`is_whitespace`], [`is_newline`], [`is_ident_start`], [`is_ident_code_point`])
//! and the CSS identifier/string serialization helpers used by the
//! selector serializer.
//!
//! # Coverage and status
//!
//! - ident / function / at-keyword / hash (id + unrestricted) — **Implemented and tested**.
//! - string / bad-string / url / bad-url — **Implemented and tested**.
//! - number / percentage / dimension with integer-vs-number type flag and
//!   the verbatim numeric representation (for exact round-tripping) — **Implemented and tested**.
//! - whitespace, CDO (`<!--`), CDC (`-->`), colon, semicolon, comma,
//!   brackets, braces, parens, delim — **Implemented and tested**.
//! - Escapes (`\XX` hex, `\<char>`) live in the tokenizer — **Implemented and tested**.
//! - Ident/ident-part classification: CSS Syntax L3 rules (ASCII letters,
//!   `_`, `-`, digits, and every non-ASCII code point `>= U+0080`). This is
//!   exactly what CSS Syntax Level 3 specifies (CSS deliberately accepts all
//!   non-ASCII in identifiers), so no Unicode XID tables are needed or used —
//!   **Implemented and tested** (ASCII + selected non-ASCII cases).
//! - `to_css` for generic component values (token-level re-serialization) —
//!   **Planned** (not needed this milestone: declarations and at-rule
//!   preludes/blocks are preserved verbatim as raw text).
//!
//! NOT in this milestone: token-level serialization round-trip of arbitrary
//! component-value streams — **Planned**.

/// A CSS token (CSS Syntax Level 3 subset).
///
/// Number-ish tokens keep the verbatim source representation in `repr` so
/// that serialization round-trips exactly (`1.50` stays `1.50`).
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// `<ident-token>` with its unescaped value.
    Ident(String),
    /// `<function-token>`: the unescaped name; the `(` has been consumed.
    Function(String),
    /// `<at-keyword-token>`: the unescaped name without `@`.
    AtKeyword(String),
    /// `<hash-token>`: `is_id` is the "id" type flag (vs "unrestricted").
    Hash {
        /// Unescaped hash value (without `#`).
        value: String,
        /// `true` for the "id" type flag, `false` for "unrestricted".
        is_id: bool,
    },
    /// `<string-token>` with its unescaped value (quotes stripped).
    String(String),
    /// `<bad-string-token>`.
    BadString,
    /// `<url-token>` with its unescaped value.
    Url(String),
    /// `<bad-url-token>`.
    BadUrl,
    /// `<number-token>`.
    Number {
        /// Parsed numeric value.
        value: f64,
        /// Verbatim source text of the number.
        repr: String,
        /// "integer" type flag (no `.` and no exponent).
        integer: bool,
    },
    /// `<percentage-token>`.
    Percentage {
        /// Parsed numeric value (e.g. `50` for `50%`).
        value: f64,
        /// Verbatim source text of the numeric part (without `%`).
        repr: String,
        /// "integer" type flag (no `.` and no exponent).
        integer: bool,
    },
    /// `<dimension-token>`.
    Dimension {
        /// Parsed numeric value.
        value: f64,
        /// Verbatim source text of the numeric part (without the unit).
        repr: String,
        /// Unescaped unit (an ident), e.g. `px`.
        unit: String,
        /// "integer" type flag (no `.` and no exponent).
        integer: bool,
    },
    /// `<whitespace-token>` (one per whitespace run).
    Whitespace,
    /// `<!--`.
    Cdo,
    /// `-->`.
    Cdc,
    /// `:`.
    Colon,
    /// `;`.
    Semicolon,
    /// `,`.
    Comma,
    /// `[`.
    LBracket,
    /// `]`.
    RBracket,
    /// `(`.
    LParen,
    /// `)`.
    RParen,
    /// `{`.
    LBrace,
    /// `}`.
    RBrace,
    /// Any other single code point.
    Delim(char),
}

/// A token plus its byte span `[start, end)` in the source text.
#[derive(Debug, Clone, PartialEq)]
pub struct SpannedToken {
    /// The token kind.
    pub token: Token,
    /// Inclusive byte offset of the first code point of the token.
    pub start: usize,
    /// Exclusive byte offset one past the last code point of the token.
    pub end: usize,
}

/// True for CSS whitespace (space, tab, CR, LF, FF).
pub fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// True for a CSS newline (CR, LF, FF).
pub fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{c}')
}

/// True for an ident-start code point per CSS Syntax L3:
/// `[a-zA-Z_]` or any non-ASCII code point (`>= U+0080`).
pub fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

/// True for an ident code point per CSS Syntax L3:
/// ident-start, digit, or `-`.
pub fn is_ident_code_point(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit() || c == '-'
}

/// True for a CSS "non-printable" code point (used by the url tokenizer).
pub fn is_non_printable(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{e}'..='\u{1f}' | '\u{7f}')
}

fn hex_escape(c: char) -> String {
    format!("\\{:x} ", c as u32)
}

/// Serialize an identifier so that it re-parses to `name`.
///
/// Special code points are backslash-escaped; leading digits and other
/// invalid ident-starts are hex-escaped (with the mandatory trailing space).
/// Newlines and control code points are hex-escaped.
pub fn serialize_ident(name: &str) -> String {
    if name.is_empty() {
        // Unreachable from tokenization (idents always have >= 1 code point);
        // emit a well-formed non-empty ident rather than invalid CSS.
        return "\u{fffd}".to_string();
    }
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        let first = i == 0;
        let need_escape = if first {
            c.is_ascii_digit()
                || (c == '-'
                    && !matches!(name.chars().nth(1), Some(n) if is_ident_start(n) || n == '-'))
                || !is_ident_code_point(c)
        } else {
            !is_ident_code_point(c)
        };
        if need_escape {
            // ASCII hex digits must be hex-escaped (with the mandatory
            // trailing space) because a backslash escape of a hex digit
            // would start a hex escape and swallow following digits.
            if c.is_ascii_hexdigit() || c == '\0' || (c < ' ' && c != '\t') || c == '\u{7f}' {
                out.push_str(&hex_escape(c));
            } else {
                out.push('\\');
                out.push(c);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Serialize a string token value as a double-quoted CSS string that
/// re-parses to `value`.
pub fn serialize_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c == '\0' || c == '\u{7f}' || (c < ' ' && c != '\t') => {
                out.push_str(&hex_escape(c))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
