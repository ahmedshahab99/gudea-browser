//! CSS tokenizer (CSS Syntax Level 3 subset) for the GUDEA CSS engine.
//!
//! The tokenizer converts source text into [`SpannedToken`]s. Comments are
//! skipped but their byte spans are recorded in [`TokenizeResult::comments`]
//! so later stages can reference them in error messages. All spec token
//! kinds are produced: ident, function, at-keyword, hash (id/unrestricted),
//! string, bad-string, url, bad-url, number, percentage, dimension (with
//! integer-vs-number type flags and verbatim numeric representations),
//! whitespace, CDO, CDC, punctuation and delim tokens.
//!
//! Escapes are supported everywhere the spec allows them: `\XX` hex escapes
//! (1-6 hex digits with the optional trailing whitespace absorbed) and
//! `\<char>` escapes. A `\` + newline inside a string is a line continuation;
//! inside a name it is invalid and terminates the name (recorded as a parse
//! error when it occurs where an escape was expected).
//!
//! # Coverage and status
//!
//! - All token kinds listed above — **Implemented and tested**.
//! - Hex and single-code-point escapes, escaped newlines in strings —
//!   **Implemented and tested**.
//! - bad-string (newline in string) and bad-url recovery (remnants consumed
//!   up to `)` / EOF) — **Implemented and tested**.
//! - Number type flag (integer vs number: a `.` or exponent makes it
//!   "number") — **Implemented and tested**.
//! - Comment skipping with recorded byte spans — **Implemented and tested**.
//! - `url("string")` form normalized to `<url-token>` per spec —
//!   **Implemented and tested**.
//! - CR/LF and CR+LF treated as one newline for escapes/line continuations —
//!   **Implemented but not fully tested** (single LF tested).
//! - Non-printable rejection inside bare `url(...)` — **Implemented but not fully tested**.
//!
//! NOT in this milestone: re-serializing arbitrary token streams back to
//! CSS (`Token::to_css`) — **Planned** (raw-text preservation is used
//! instead for declarations and at-rule preludes/blocks).

use crate::error::ParseError;
use crate::token::{
    is_ident_code_point, is_ident_start, is_newline, is_non_printable, is_whitespace, SpannedToken,
    Token,
};

/// The complete result of tokenizing a source string.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenizeResult {
    /// All tokens in source order (comments excluded).
    pub tokens: Vec<SpannedToken>,
    /// Errors recorded while tokenizing, with byte positions.
    pub errors: Vec<ParseError>,
    /// Byte spans `(start, end)` of every comment encountered.
    pub comments: Vec<(usize, usize)>,
}

/// Streaming CSS tokenizer over a `&str` source.
pub struct Tokenizer<'a> {
    input: &'a str,
    pos: usize,
    errors: Vec<ParseError>,
    comments: Vec<(usize, usize)>,
}

impl<'a> Tokenizer<'a> {
    /// Create a tokenizer over `input`.
    pub fn new(input: &'a str) -> Self {
        Tokenizer {
            input,
            pos: 0,
            errors: Vec::new(),
            comments: Vec::new(),
        }
    }

    /// Tokenize `input` completely.
    pub fn tokenize(input: &'a str) -> TokenizeResult {
        let mut t = Tokenizer::new(input);
        let mut tokens = Vec::new();
        while let Some(tok) = t.next_token() {
            tokens.push(tok);
        }
        TokenizeResult {
            tokens,
            errors: t.errors,
            comments: t.comments,
        }
    }

    /// Comments seen so far, as byte spans.
    pub fn comments(&self) -> &[(usize, usize)] {
        &self.comments
    }

    /// Errors recorded so far.
    pub fn errors(&self) -> &[ParseError] {
        &self.errors
    }

    // ---- low-level input handling ------------------------------------

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.input[self.pos..].chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    /// Consume one newline, treating CR LF as a single newline.
    fn bump_newline(&mut self) {
        if self.peek() == Some('\r') && self.peek_at(1) == Some('\n') {
            self.pos += 2;
        } else {
            self.bump();
        }
    }

    fn err(&mut self, message: impl Into<String>) {
        self.errors.push(ParseError::new(self.pos, message));
    }

    fn valid_escape_at(&self, off: usize) -> bool {
        self.peek_at(off) == Some('\\')
            && !matches!(self.peek_at(off + 1), None | Some('\n' | '\r' | '\u{c}'))
    }

    /// "Three code points would start an ident sequence" at `off`.
    fn starts_ident_at(&self, off: usize) -> bool {
        match self.peek_at(off) {
            Some(c) if is_ident_start(c) => true,
            Some('-') => match self.peek_at(off + 1) {
                Some(c) if is_ident_start(c) => true,
                Some('-') => true,
                Some('\\') => self.valid_escape_at(off + 1),
                _ => false,
            },
            Some('\\') => self.valid_escape_at(off),
            _ => false,
        }
    }

    /// The next code point starts a *name* (ident code point or escape).
    fn starts_name_at(&self, off: usize) -> bool {
        matches!(self.peek_at(off), Some(c) if is_ident_code_point(c)) || self.valid_escape_at(off)
    }

    /// "The input stream starts with a number" at `off`.
    fn starts_number_at(&self, off: usize) -> bool {
        match self.peek_at(off) {
            Some(c) if c.is_ascii_digit() => true,
            Some('+' | '-') => match self.peek_at(off + 1) {
                Some(c) if c.is_ascii_digit() => true,
                Some('.') => matches!(self.peek_at(off + 2), Some(c) if c.is_ascii_digit()),
                _ => false,
            },
            Some('.') => matches!(self.peek_at(off + 1), Some(c) if c.is_ascii_digit()),
            _ => false,
        }
    }

    // ---- token production -------------------------------------------

    /// Produce the next token, or `None` at end of input.
    ///
    /// Comments are consumed and skipped (their spans are recorded); the
    /// method loops internally until it can return a real token.
    pub fn next_token(&mut self) -> Option<SpannedToken> {
        loop {
            let start = self.pos;
            let c = self.peek()?;
            let token = match c {
                c if is_whitespace(c) => {
                    while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                        self.bump();
                    }
                    Token::Whitespace
                }
                '/' if self.peek_at(1) == Some('*') => {
                    self.bump();
                    self.bump();
                    let cstart = start;
                    loop {
                        match self.peek() {
                            None => {
                                self.err("unexpected EOF inside comment");
                                break;
                            }
                            Some('*') if self.peek_at(1) == Some('/') => {
                                self.bump();
                                self.bump();
                                break;
                            }
                            Some(_) => {
                                self.bump();
                            }
                        }
                    }
                    self.comments.push((cstart, self.pos));
                    continue;
                }
                '"' | '\'' => {
                    self.bump();
                    self.consume_string_token(c)
                }
                '#' => {
                    self.bump();
                    if self.starts_name_at(0) {
                        let is_id = self.starts_ident_at(0);
                        let value = self.consume_name();
                        Token::Hash { value, is_id }
                    } else {
                        Token::Delim('#')
                    }
                }
                '(' => {
                    self.bump();
                    Token::LParen
                }
                ')' => {
                    self.bump();
                    Token::RParen
                }
                '[' => {
                    self.bump();
                    Token::LBracket
                }
                ']' => {
                    self.bump();
                    Token::RBracket
                }
                '{' => {
                    self.bump();
                    Token::LBrace
                }
                '}' => {
                    self.bump();
                    Token::RBrace
                }
                ',' => {
                    self.bump();
                    Token::Comma
                }
                ':' => {
                    self.bump();
                    Token::Colon
                }
                ';' => {
                    self.bump();
                    Token::Semicolon
                }
                '+' => {
                    if self.starts_number_at(0) {
                        self.consume_numeric_token()
                    } else {
                        self.bump();
                        Token::Delim('+')
                    }
                }
                '.' => {
                    if self.starts_number_at(0) {
                        self.consume_numeric_token()
                    } else {
                        self.bump();
                        Token::Delim('.')
                    }
                }
                '-' => {
                    if self.starts_number_at(0) {
                        self.consume_numeric_token()
                    } else if self.peek_at(1) == Some('-') && self.peek_at(2) == Some('>') {
                        self.bump();
                        self.bump();
                        self.bump();
                        Token::Cdc
                    } else if self.starts_ident_at(0) {
                        self.consume_ident_like()
                    } else {
                        self.bump();
                        Token::Delim('-')
                    }
                }
                '<' => {
                    if self.peek_at(1) == Some('!')
                        && self.peek_at(2) == Some('-')
                        && self.peek_at(3) == Some('-')
                    {
                        self.bump();
                        self.bump();
                        self.bump();
                        self.bump();
                        Token::Cdo
                    } else {
                        self.bump();
                        Token::Delim('<')
                    }
                }
                '@' => {
                    self.bump();
                    if self.starts_ident_at(0) {
                        let value = self.consume_name();
                        Token::AtKeyword(value)
                    } else {
                        Token::Delim('@')
                    }
                }
                '\\' => {
                    if self.valid_escape_at(0) {
                        self.consume_ident_like()
                    } else {
                        self.err("invalid escape sequence");
                        self.bump();
                        Token::Delim('\\')
                    }
                }
                c if c.is_ascii_digit() => self.consume_numeric_token(),
                c if is_ident_start(c) => self.consume_ident_like(),
                _ => {
                    self.bump();
                    Token::Delim(c)
                }
            };
            return Some(SpannedToken {
                token,
                start,
                end: self.pos,
            });
        }
    }

    // ---- names, numbers, escapes ------------------------------------

    /// Consume a *name* (unescaped), stopping at the first code point that
    /// is not part of it.
    fn consume_name(&mut self) -> String {
        let mut s = String::new();
        loop {
            match self.peek() {
                Some(c) if is_ident_code_point(c) => {
                    s.push(c);
                    self.bump();
                }
                Some('\\') if self.valid_escape_at(0) => {
                    self.bump();
                    s.push(self.consume_escaped());
                }
                _ => break,
            }
        }
        s
    }

    /// Consume an escaped code point. The `\` has already been consumed.
    fn consume_escaped(&mut self) -> char {
        match self.peek() {
            None => {
                self.err("unexpected EOF after backslash in escape");
                '\u{fffd}'
            }
            Some(c) if c.is_ascii_hexdigit() => {
                let mut digits = String::new();
                while digits.len() < 6 {
                    match self.peek() {
                        Some(c) if c.is_ascii_hexdigit() => {
                            digits.push(c);
                            self.bump();
                        }
                        _ => break,
                    }
                }
                if matches!(self.peek(), Some(c) if is_whitespace(c)) {
                    self.bump_newline();
                }
                let n = u32::from_str_radix(&digits, 16).unwrap_or(0);
                char::from_u32(n)
                    .filter(|c| *c != '\0')
                    .unwrap_or('\u{fffd}')
            }
            Some(c) => {
                self.bump();
                c
            }
        }
    }

    /// Consume a numeric token and dispatch to number/percentage/dimension.
    fn consume_numeric_token(&mut self) -> Token {
        let (value, repr, integer) = self.consume_number();
        if self.peek() == Some('%') {
            self.bump();
            Token::Percentage {
                value,
                repr,
                integer,
            }
        } else if self.starts_ident_at(0) {
            let unit = self.consume_name();
            Token::Dimension {
                value,
                repr,
                unit,
                integer,
            }
        } else {
            Token::Number {
                value,
                repr,
                integer,
            }
        }
    }

    /// Consume the number part of a numeric token.
    ///
    /// Returns `(value, verbatim representation, integer type flag)`.
    fn consume_number(&mut self) -> (f64, String, bool) {
        let start = self.pos;
        let mut integer = true;
        if matches!(self.peek(), Some('+' | '-')) {
            self.bump();
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if c.is_ascii_digit()) {
            integer = false;
            self.bump();
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.bump();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            let mut n = 1;
            if matches!(self.peek_at(1), Some('+' | '-')) {
                n = 2;
            }
            if matches!(self.peek_at(n), Some(c) if c.is_ascii_digit()) {
                integer = false;
                for _ in 0..n {
                    self.bump();
                }
                while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    self.bump();
                }
            }
        }
        let repr = self.input[start..self.pos].to_string();
        let value = repr.parse::<f64>().unwrap_or(0.0);
        (value, repr, integer)
    }

    // ---- ident-like, strings, urls ----------------------------------

    /// Consume an ident-like token (ident, function or url).
    fn consume_ident_like(&mut self) -> Token {
        let name = self.consume_name();
        if self.peek() == Some('(') {
            self.bump();
            if name.eq_ignore_ascii_case("url") {
                self.consume_url_token()
            } else {
                Token::Function(name)
            }
        } else {
            Token::Ident(name)
        }
    }

    /// Consume a string token. The opening quote has been consumed.
    fn consume_string_token(&mut self, quote: char) -> Token {
        let mut s = String::new();
        loop {
            match self.bump() {
                None => {
                    self.err("unexpected EOF inside string");
                    return Token::String(s);
                }
                Some(c) if c == quote => return Token::String(s),
                Some(c) if is_newline(c) => {
                    // Bad string: reconsume the newline.
                    self.pos -= c.len_utf8();
                    self.err("unexpected newline inside string");
                    return Token::BadString;
                }
                Some('\\') => match self.peek() {
                    None => { /* EOF after backslash: drop the backslash */ }
                    Some(c) if is_newline(c) => self.bump_newline(),
                    Some(_) => {
                        s.push(self.consume_escaped());
                    }
                },
                Some(c) => s.push(c),
            }
        }
    }

    /// Consume a url token. The `url(` has been consumed.
    fn consume_url_token(&mut self) -> Token {
        while matches!(self.peek(), Some(c) if is_whitespace(c)) {
            self.bump();
        }
        match self.peek() {
            Some('"' | '\'') => {
                let q = self.bump().unwrap();
                let value = match self.consume_string_token(q) {
                    Token::String(s) => s,
                    _ => {
                        self.err("bad string in url token");
                        self.consume_bad_url_remnants();
                        return Token::BadUrl;
                    }
                };
                while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                    self.bump();
                }
                match self.peek() {
                    Some(')') => {
                        self.bump();
                        Token::Url(value)
                    }
                    None => {
                        self.err("unexpected EOF inside url token");
                        Token::Url(value)
                    }
                    _ => {
                        self.err("unexpected code point in url token");
                        self.consume_bad_url_remnants();
                        Token::BadUrl
                    }
                }
            }
            _ => {
                let mut s = String::new();
                loop {
                    match self.peek() {
                        None => {
                            self.err("unexpected EOF inside url token");
                            return Token::Url(s);
                        }
                        Some(')') => {
                            self.bump();
                            return Token::Url(s);
                        }
                        Some(c) if is_whitespace(c) => {
                            while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                                self.bump();
                            }
                            match self.peek() {
                                Some(')') => {
                                    self.bump();
                                    return Token::Url(s);
                                }
                                None => {
                                    self.err("unexpected EOF inside url token");
                                    return Token::Url(s);
                                }
                                _ => {
                                    self.err("unexpected code point after whitespace in url token");
                                    self.consume_bad_url_remnants();
                                    return Token::BadUrl;
                                }
                            }
                        }
                        Some(c) if matches!(c, '"' | '\'' | '(') || is_non_printable(c) => {
                            self.err("invalid code point inside url token");
                            self.consume_bad_url_remnants();
                            return Token::BadUrl;
                        }
                        Some('\\') => {
                            if self.valid_escape_at(0) {
                                self.bump();
                                s.push(self.consume_escaped());
                            } else {
                                self.err("invalid escape inside url token");
                                self.consume_bad_url_remnants();
                                return Token::BadUrl;
                            }
                        }
                        Some(c) => {
                            s.push(c);
                            self.bump();
                        }
                    }
                }
            }
        }
    }

    /// Consume the remnants of a bad url: up to and including `)` or EOF.
    fn consume_bad_url_remnants(&mut self) {
        loop {
            match self.peek() {
                None => return,
                Some(')') => {
                    self.bump();
                    return;
                }
                Some('\\') if self.valid_escape_at(0) => {
                    self.bump();
                    self.consume_escaped();
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(input: &str) -> Vec<Token> {
        Tokenizer::tokenize(input)
            .tokens
            .into_iter()
            .map(|t| t.token)
            .collect()
    }

    fn one(input: &str) -> Token {
        let v = toks(input);
        assert_eq!(v.len(), 1, "expected exactly one token for {:?}", input);
        v.into_iter().next().unwrap()
    }

    #[test]
    fn idents_and_functions() {
        assert_eq!(one("foo"), Token::Ident("foo".into()));
        assert_eq!(one("_bar"), Token::Ident("_bar".into()));
        assert_eq!(one("--x"), Token::Ident("--x".into()));
        assert_eq!(one("rgb("), Token::Function("rgb".into()));
        assert_eq!(one("@media"), Token::AtKeyword("media".into()));
    }

    #[test]
    fn ident_escapes() {
        // Hex escape with absorbed trailing space, then more name chars.
        assert_eq!(one("\\41 bc"), Token::Ident("Abc".into()));
        // Backslash escape of a punctuation code point.
        assert_eq!(one("a\\.b"), Token::Ident("a.b".into()));
        // Non-ASCII is an ident-start per CSS Syntax L3.
        assert_eq!(one("\u{e9}t\u{e9}"), Token::Ident("\u{e9}t\u{e9}".into()));
    }

    #[test]
    fn hash_tokens() {
        assert_eq!(
            one("#foo"),
            Token::Hash {
                value: "foo".into(),
                is_id: true
            }
        );
        assert_eq!(
            one("#123"),
            Token::Hash {
                value: "123".into(),
                is_id: false
            }
        );
    }

    #[test]
    fn strings_escapes_and_line_continuation() {
        assert_eq!(one("\"a\\\"b\""), Token::String("a\"b".into()));
        // Escaped newline inside a string is a line continuation.
        assert_eq!(one("\"a\\\nb\""), Token::String("ab".into()));
        // Hex escape inside a string.
        assert_eq!(one("\"\\41 \""), Token::String("A".into()));
    }

    #[test]
    fn bad_string_recovery() {
        let v = toks("\"a\nb\" c");
        assert_eq!(v[0], Token::BadString);
        assert_eq!(v[1], Token::Whitespace);
        assert_eq!(v[2], Token::Ident("b".into()));
    }

    #[test]
    fn urls_and_bad_url() {
        assert_eq!(one("url(foo)"), Token::Url("foo".into()));
        assert_eq!(one("url(\"foo\")"), Token::Url("foo".into()));
        assert_eq!(one("url( a\\)b )"), Token::Url("a)b".into()));
        // Bad url: unquoted spaces terminate with BadUrl; remnants consumed.
        let v = toks("url(a b) ;");
        assert_eq!(v[0], Token::BadUrl);
        assert_eq!(v[1], Token::Whitespace);
        assert_eq!(v[2], Token::Semicolon);
    }

    #[test]
    fn numbers_percentages_dimensions() {
        assert_eq!(
            one("42"),
            Token::Number {
                value: 42.0,
                repr: "42".into(),
                integer: true
            }
        );
        assert_eq!(
            one("+3.5"),
            Token::Number {
                value: 3.5,
                repr: "+3.5".into(),
                integer: false
            }
        );
        assert_eq!(
            one("-1e3"),
            Token::Number {
                value: -1000.0,
                repr: "-1e3".into(),
                integer: false
            }
        );
        assert_eq!(
            one("50%"),
            Token::Percentage {
                value: 50.0,
                repr: "50".into(),
                integer: true
            }
        );
        assert_eq!(
            one("10px"),
            Token::Dimension {
                value: 10.0,
                repr: "10".into(),
                unit: "px".into(),
                integer: true
            }
        );
        // CSS tokenization quirk: the unit swallows `n-3` as one name.
        assert_eq!(
            one("2n-3"),
            Token::Dimension {
                value: 2.0,
                repr: "2".into(),
                unit: "n-3".into(),
                integer: true
            }
        );
    }

    #[test]
    fn punctuation_cdo_cdc_delims() {
        assert_eq!(
            toks("<!-- -->"),
            vec![Token::Cdo, Token::Whitespace, Token::Cdc,]
        );
        assert_eq!(one(":"), Token::Colon);
        assert_eq!(one(";"), Token::Semicolon);
        assert_eq!(one(","), Token::Comma);
        assert_eq!(one("["), Token::LBracket);
        assert_eq!(one("}"), Token::RBrace);
        assert_eq!(one("~"), Token::Delim('~'));
        assert_eq!(one("^"), Token::Delim('^'));
    }

    #[test]
    fn comments_are_skipped_but_recorded() {
        let r = Tokenizer::tokenize("a/*x*/b");
        assert_eq!(
            r.tokens.iter().map(|t| t.token.clone()).collect::<Vec<_>>(),
            vec![Token::Ident("a".into()), Token::Ident("b".into())]
        );
        assert_eq!(r.comments, vec![(1, 6)]);
    }

    #[test]
    fn unterminated_string_at_eof() {
        let r = Tokenizer::tokenize("\"abc");
        assert_eq!(r.tokens[0].token, Token::String("abc".into()));
        assert!(!r.errors.is_empty());
    }

    #[test]
    fn bad_url_recovery_keeps_following_tokens() {
        let v = toks("url(a b)color");
        assert_eq!(v[0], Token::BadUrl);
        assert_eq!(v[1], Token::Ident("color".into()));
    }
}
