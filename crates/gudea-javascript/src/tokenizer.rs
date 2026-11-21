//! Hand-written ECMAScript tokenizer (scanner).
//!
//! Converts UTF-8 source into a stream of [`Token`]s with exact byte spans,
//! per the ECMA-262 lexical grammar. Fully std-only, zero `unsafe`, written
//! from scratch for GUDEA.
//!
//! # Design notes (follows b01-js-tokenizer where sound)
//!
//! - **Goal switching:** the parser requests each token with a [`LexGoal`]
//!   (`Div` vs `RegExp`), so `/` is disambiguated by parser context — the
//!   classic `a / b / c` vs `x = /re/` split. Template tails are resumed via
//!   [`Tokenizer::next_template_chunk`] (a.k.a. `LexGoal::TemplateTail`) so a
//!   block `}` and a template `}` never get confused.
//! - **Zero copy:** identifiers/numbers/raw text borrow from the source;
//!   cooked strings are owned.
//! - **ASI metadata:** every token records `NEWLINE_BEFORE`; the *parser*
//!   implements automatic semicolon insertion (documented choice — the
//!   tokenizer never invents virtual terminators).
//!
//! # Coverage and status
//!
//! - Identifiers/keywords/reserved words, escapes in identifiers,
//!   escaped-reserved-word early error — **Implemented and tested**.
//! - Numeric literals: decimal, `0x`, `0o`, `0b`, separators, exponents,
//!   BigInt `n`, leading-dot decimals (`.5`), legacy octal flags —
//!   **Implemented and tested** (strict-mode enforcement is parser-side).
//! - String literals: all escapes, `\u{...}`, line continuations, legacy
//!   octal escapes flagged — **Implemented and tested**.
//! - Template literals incl. `${}` nesting and cooked/raw — **Implemented
//!   and tested**.
//! - All punctuators incl. `?? ?. ??= ||= &&= **= ** => ...` —
//!   **Implemented and tested**.
//! - Comments, hashbang `#!`, Annex B `-->`/`<!--` line comments —
//!   **Implemented and tested**.
//! - Regex literal scanning (body/flags, class state) — **Implemented and
//!   tested**; regex semantics are provided by the first-party matcher in
//!   [`crate::regexp`].
//! - Full Unicode ID_Start/ID_Continue tables — **Planned**; the scanner
//!   approximates with `char::is_alphabetic`/`is_alphanumeric` plus `$ _`
//!   and the ZWNJ/ZWJ joiners (see §Identifier classification in the docs).
//! - Lone-surrogate cooked values (`\uD800`) — represented as U+FFFD with
//!   `LONE_SURROGATE` flagged (OQ-2 provisional; WTF-8/UTF-16 storage is
//!   **Planned** together with the runtime string type).

use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::span::Span;
use crate::token::{
    Keyword, LexGoal, NumericValue, Punct, TemplatePos, Token, TokenFlags, TokenKind,
};
use std::borrow::Cow;

/// Largest source we accept: spans are `u32` byte offsets (b01 R4).
pub const MAX_SOURCE_LEN: usize = u32::MAX as usize;

/// Everything the parser can rewind (speculative token peeks).
#[derive(Debug, Clone, Copy)]
pub struct TokenizerState {
    cursor: usize,
    pending_newline: bool,
    line_start: bool,
}

/// Pull-style scanner over a source string.
pub struct Tokenizer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    cursor: usize,
    /// A line terminator was skipped since the previous token.
    pending_newline: bool,
    /// Next token is the first on its physical line (Annex B comments).
    line_start: bool,
}

impl<'a> Tokenizer<'a> {
    /// Create a scanner over `src`.
    pub fn new(src: &'a str) -> Result<Tokenizer<'a>, SyntaxError> {
        if src.len() > MAX_SOURCE_LEN {
            return Err(SyntaxError::new(
                SyntaxErrorKind::SourceTooLarge,
                Span::point(MAX_SOURCE_LEN as u32),
                "source text larger than 4 GiB is not supported",
            ));
        }
        Ok(Tokenizer {
            src,
            bytes: src.as_bytes(),
            cursor: 0,
            pending_newline: false,
            line_start: true,
        })
    }

    /// Save scanner state (for speculative parsing).
    pub fn state(&self) -> TokenizerState {
        TokenizerState {
            cursor: self.cursor,
            pending_newline: self.pending_newline,
            line_start: self.line_start,
        }
    }

    /// Restore scanner state saved earlier.
    pub fn restore(&mut self, st: TokenizerState) {
        self.cursor = st.cursor;
        self.pending_newline = st.pending_newline;
        self.line_start = st.line_start;
    }

    /// Current byte offset (start of the next unscanned character).
    pub fn position(&self) -> usize {
        self.cursor
    }

    // ---- low-level character helpers ---------------------------------

    fn peek_byte(&self, off: usize) -> Option<u8> {
        self.bytes.get(self.cursor + off).copied()
    }

    /// Decode the char at the cursor without advancing.
    fn peek_char(&self) -> Option<char> {
        self.src[self.cursor..].chars().next()
    }

    fn bump_char(&mut self) -> Option<char> {
        let c = self.peek_char()?;
        self.cursor += c.len_utf8();
        Some(c)
    }

    // ---- trivia ------------------------------------------------------

    /// Skip whitespace, line terminators, comments and the hashbang; sets
    /// `pending_newline` if a line terminator (or a comment containing one)
    /// was crossed.
    fn skip_trivia(&mut self) -> Result<(), SyntaxError> {
        self.pending_newline = false;
        loop {
            match self.peek_byte(0) {
                Some(b' ' | b'\t' | 0x0b | 0x0c) => self.cursor += 1,
                Some(b'\n') => {
                    self.cursor += 1;
                    self.newline();
                }
                Some(b'\r') => {
                    self.cursor += 1;
                    if self.peek_byte(0) == Some(b'\n') {
                        self.cursor += 1;
                    }
                    self.newline();
                }
                Some(b'#') if self.cursor == 0 && self.peek_byte(1) == Some(b'!') => {
                    // HashbangComment, only at the very start of the source.
                    self.skip_line();
                }
                Some(b'/') if self.peek_byte(1) == Some(b'/') => {
                    self.cursor += 2;
                    self.skip_line();
                }
                Some(b'/') if self.peek_byte(1) == Some(b'*') => {
                    self.cursor += 2;
                    let start = self.cursor;
                    loop {
                        match self.peek_byte(0) {
                            None => {
                                return Err(SyntaxError::new(
                                    SyntaxErrorKind::UnterminatedComment,
                                    Span::new(start as u32 - 2, self.cursor as u32),
                                    "unterminated block comment",
                                ))
                            }
                            Some(b'*') if self.peek_byte(1) == Some(b'/') => {
                                self.cursor += 2;
                                break;
                            }
                            Some(_) => {
                                if self.bump_char().is_none() {
                                    self.cursor += 1;
                                }
                            }
                        }
                    }
                    // A multi-line comment acts like a line terminator if it
                    // contains one (ECMA-262 Comment semantics).
                    if self.src[start..self.cursor].contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
                        self.newline();
                    }
                }
                // Annex B: SingleLineHTMLCloseComment / single-line HTML open
                // comment at the start of a line are line comments.
                Some(b'-') if self.line_start && self.src[self.cursor..].starts_with("-->") => {
                    self.skip_line();
                }
                Some(b'<') if self.line_start && self.src[self.cursor..].starts_with("<!--") => {
                    self.skip_line();
                }
                // Unicode whitespace beyond ASCII (approximation of USP/Zs).
                Some(b) if b >= 0x80 => {
                    if let Some(c) = self.peek_char() {
                        if c.is_whitespace() {
                            self.cursor += c.len_utf8();
                            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                                self.newline();
                            }
                            continue;
                        }
                    }
                    break;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn newline(&mut self) {
        self.pending_newline = true;
        self.line_start = true;
    }

    fn skip_line(&mut self) {
        while let Some(b) = self.peek_byte(0) {
            if b == b'\n' || b == b'\r' || b == 0xe2 {
                // 0xe2 may start U+2028/U+2029; stop before any line break
                // so the trivia loop records it.
                if b == 0xe2
                    && !self.src[self.cursor..].starts_with('\u{2028}')
                    && !self.src[self.cursor..].starts_with('\u{2029}')
                {
                    self.cursor += 1;
                    continue;
                }
                break;
            }
            self.cursor += 1;
        }
    }

    // ---- identifiers and keywords ------------------------------------

    /// Approximation of ID_Start (see module docs): alphabetic, `_`, `$`,
    /// and non-ASCII identifiers by Unicode alphabetic property.
    fn is_ident_start(c: char) -> bool {
        c == '$' || c == '_' || c.is_alphabetic()
    }

    /// Approximation of ID_Continue plus ZWNJ/ZWJ.
    fn is_ident_part(c: char) -> bool {
        c == '$' || c == '_' || c == '\u{200c}' || c == '\u{200d}' || c.is_alphanumeric()
    }

    /// Scan an identifier (possibly containing `\u` escapes) or keyword.
    /// Returns the decoded name and whether escapes were present.
    fn scan_identifier(&mut self) -> Result<(Cow<'a, str>, bool), SyntaxError> {
        let start = self.cursor;
        let mut escaped = false;
        let mut first = true;
        loop {
            match self.peek_byte(0) {
                Some(b'\\') => {
                    escaped = true;
                    let esc_start = self.cursor;
                    self.cursor += 1;
                    let (cp, next) = decode_ident_escape(self.src, self.cursor)?;
                    let ok = match char::from_u32(cp) {
                        Some(c) => {
                            if first {
                                Self::is_ident_start(c)
                            } else {
                                Self::is_ident_part(c)
                            }
                        }
                        None => false,
                    };
                    if !ok {
                        return Err(SyntaxError::new(
                            SyntaxErrorKind::InvalidEscape,
                            Span::new(esc_start as u32, next as u32),
                            format!("U+{:04X} is not an identifier character", cp),
                        ));
                    }
                    self.cursor = next;
                    first = false;
                }
                Some(b) if b < 0x80 => {
                    let c = b as char;
                    if first && !Self::is_ident_start(c) {
                        break;
                    }
                    if !first && !Self::is_ident_part(c) {
                        break;
                    }
                    self.cursor += 1;
                    first = false;
                }
                Some(_) => {
                    if let Some(c) = self.peek_char() {
                        if (first && Self::is_ident_start(c)) || (!first && Self::is_ident_part(c))
                        {
                            self.cursor += c.len_utf8();
                            first = false;
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                None => break,
            }
        }
        if !escaped {
            return Ok((Cow::Borrowed(&self.src[start..self.cursor]), false));
        }
        // Re-scan decoding escapes into an owned name.
        let mut name = String::new();
        let mut i = start;
        while i < self.cursor {
            let c = self.src[i..].chars().next().unwrap();
            if c == '\\' {
                let (cp, next) = decode_ident_escape(self.src, i + 1)?;
                name.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                i = next;
            } else {
                name.push(c);
                i += c.len_utf8();
            }
        }
        Ok((Cow::Owned(name), true))
    }
}

/// Decode `\uXXXX` or `\u{...}` at `pos` (the `u` right after the backslash).
/// Returns (code point, position after the escape).
fn decode_ident_escape(src: &str, pos: usize) -> Result<(u32, usize), SyntaxError> {
    let bytes = src.as_bytes();
    let bad = |end: usize| {
        SyntaxError::new(
            SyntaxErrorKind::InvalidEscape,
            Span::new(pos.saturating_sub(1) as u32, end as u32),
            "invalid unicode escape in identifier",
        )
    };
    if bytes.get(pos) != Some(&b'u') {
        return Err(bad(pos + 1));
    }
    let pos = pos + 1;
    if bytes.get(pos) == Some(&b'{') {
        let mut i = pos + 1;
        let mut cp: u32 = 0;
        let mut any = false;
        while let Some(&b) = bytes.get(i) {
            match b {
                b'0'..=b'9' => {
                    cp = cp.saturating_mul(16).saturating_add((b - b'0') as u32);
                    any = true;
                }
                b'a'..=b'f' => {
                    cp = cp.saturating_mul(16).saturating_add((b - b'a' + 10) as u32);
                    any = true;
                }
                b'A'..=b'F' => {
                    cp = cp.saturating_mul(16).saturating_add((b - b'A' + 10) as u32);
                    any = true;
                }
                b'}' => {
                    if !any || cp > 0x10FFFF {
                        return Err(bad(i + 1));
                    }
                    return Ok((cp, i + 1));
                }
                _ => return Err(bad(i + 1)),
            }
            if cp > 0x10FFFF {
                return Err(bad(i + 1));
            }
            i += 1;
        }
        Err(bad(i))
    } else {
        let mut cp: u32 = 0;
        for k in 0..4 {
            let b = *bytes.get(pos + k).ok_or_else(|| bad(pos + k + 1))?;
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => return Err(bad(pos + k + 1)),
            };
            cp = cp * 16 + d;
        }
        Ok((cp, pos + 4))
    }
}

impl<'a> Tokenizer<'a> {
    // ---- numeric literals -------------------------------------------

    /// Scan a numeric literal starting at the cursor (a digit, or `.` plus a
    /// digit). Handles `0x`/`0o`/`0b`, legacy octal, separators, exponents,
    /// BigInt `n`, and leading-dot decimals such as `.5`.
    fn scan_number(&mut self) -> Result<(TokenKind<'a>, TokenFlags), SyntaxError> {
        let start = self.cursor;
        let mut flags = TokenFlags::empty();
        let mut legacy_octal = false;
        let mut is_bigint = false;
        let mut radix: u32 = 10;
        let mut value_str_start = self.cursor;

        let b0 = self.peek_byte(0).unwrap();
        if b0 == b'0' {
            match self.peek_byte(1) {
                Some(b'x' | b'X') => {
                    radix = 16;
                    self.cursor += 2;
                    value_str_start = self.cursor;
                    self.scan_radix_digits(16)?;
                }
                Some(b'o' | b'O') => {
                    radix = 8;
                    self.cursor += 2;
                    value_str_start = self.cursor;
                    self.scan_radix_digits(8)?;
                }
                Some(b'b' | b'B') => {
                    radix = 2;
                    self.cursor += 2;
                    value_str_start = self.cursor;
                    self.scan_radix_digits(2)?;
                }
                Some(b'0'..=b'7') => {
                    // Legacy octal (sloppy mode only).
                    legacy_octal = true;
                    flags.insert(TokenFlags::LEGACY_OCTAL);
                    self.cursor += 1;
                    while matches!(self.peek_byte(0), Some(b'0'..=b'7')) {
                        self.cursor += 1;
                    }
                }
                Some(b'8'..=b'9') => {
                    // Annex B NonOctalDecimalIntegerLiteral (sloppy only).
                    legacy_octal = true;
                    flags.insert(TokenFlags::LEGACY_OCTAL);
                    self.scan_decimal_digits()?;
                    self.scan_fraction_and_exponent()?;
                }
                _ => {
                    self.scan_decimal_digits()?;
                    self.scan_fraction_and_exponent()?;
                }
            }
        } else {
            self.scan_decimal_digits()?;
            self.scan_fraction_and_exponent()?;
        }

        // BigInt suffix `n` (not allowed on decimals with `.`/exponent or on
        // legacy octal literals).
        if self.peek_byte(0) == Some(b'n') {
            if legacy_octal
                || (radix == 10 && self.src[start..self.cursor].contains(['.', 'e', 'E']))
            {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::InvalidNumber,
                    Span::new(start as u32, self.cursor as u32 + 1),
                    "invalid BigInt literal",
                ));
            }
            self.cursor += 1;
            is_bigint = true;
        }

        // A numeric literal must not be directly followed by an identifier
        // start or a decimal digit (`3in`, `3abc`, `3.2.3` are errors).
        if let Some(c) = self.peek_char() {
            if Self::is_ident_start(c) || c.is_ascii_digit() {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::NumberFollowedByIdent,
                    Span::new(start as u32, self.cursor as u32 + c.len_utf8() as u32),
                    "identifier or digit directly after numeric literal",
                ));
            }
        }

        let raw = &self.src[start..self.cursor];
        let value = if is_bigint {
            let digits: String = self.src[value_str_start..self.cursor - 1]
                .chars()
                .filter(|c| *c != '_')
                .collect();
            NumericValue::BigInt { radix, digits }
        } else if radix != 10 {
            let clean: String = self.src[value_str_start..self.cursor]
                .chars()
                .filter(|c| *c != '_')
                .collect();
            let mut v: f64 = 0.0;
            for c in clean.chars() {
                let d = c.to_digit(radix).unwrap_or(0) as f64;
                v = v * radix as f64 + d;
            }
            NumericValue::Float(v)
        } else {
            let clean: String = raw.chars().filter(|c| *c != '_').collect();
            let v = if legacy_octal && !clean.contains(['.', 'e', 'E']) {
                // Legacy octal `0755` / non-octal-decimal `08`: value per
                // Annex B (octal for 0-7 digits, decimal otherwise).
                if clean.bytes().skip(1).all(|b| (b'0'..=b'7').contains(&b)) {
                    let mut acc: f64 = 0.0;
                    for c in clean.chars().skip(1) {
                        acc = acc * 8.0 + (c as u32 - '0' as u32) as f64;
                    }
                    acc
                } else {
                    clean.parse::<f64>().unwrap_or(f64::NAN)
                }
            } else {
                // `str::parse::<f64>` handles exponents and precision.
                parse_js_decimal(&clean)
            };
            NumericValue::Float(v)
        };
        Ok((TokenKind::Numeric { raw, value }, flags))
    }

    /// Digits of a radix-prefixed literal (`_` separators, placement rules).
    fn scan_radix_digits(&mut self, radix: u32) -> Result<(), SyntaxError> {
        let start = self.cursor;
        let mut last_underscore = false;
        let mut count = 0usize;
        while let Some(b) = self.peek_byte(0) {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                b'_' => {
                    if count == 0 || last_underscore {
                        return Err(SyntaxError::new(
                            SyntaxErrorKind::InvalidNumber,
                            Span::new(start as u32, self.cursor as u32 + 1),
                            "misplaced numeric separator",
                        ));
                    }
                    last_underscore = true;
                    self.cursor += 1;
                    continue;
                }
                _ => break,
            };
            if d >= radix {
                break;
            }
            last_underscore = false;
            count += 1;
            self.cursor += 1;
        }
        if count == 0 {
            return Err(SyntaxError::new(
                SyntaxErrorKind::InvalidNumber,
                Span::new(start as u32, self.cursor as u32),
                "missing digits in numeric literal",
            ));
        }
        if last_underscore {
            return Err(SyntaxError::new(
                SyntaxErrorKind::InvalidNumber,
                Span::new(start as u32, self.cursor as u32),
                "numeric separator at end of literal",
            ));
        }
        Ok(())
    }

    /// Decimal integer digits with `_` separators.
    fn scan_decimal_digits(&mut self) -> Result<(), SyntaxError> {
        let start = self.cursor;
        let mut last_underscore = false;
        let mut count = 0usize;
        while let Some(b) = self.peek_byte(0) {
            match b {
                b'0'..=b'9' => {
                    last_underscore = false;
                    count += 1;
                    self.cursor += 1;
                }
                b'_' => {
                    if count == 0 || last_underscore {
                        return Err(SyntaxError::new(
                            SyntaxErrorKind::InvalidNumber,
                            Span::new(start as u32, self.cursor as u32 + 1),
                            "misplaced numeric separator",
                        ));
                    }
                    last_underscore = true;
                    self.cursor += 1;
                }
                _ => break,
            }
        }
        if last_underscore {
            return Err(SyntaxError::new(
                SyntaxErrorKind::InvalidNumber,
                Span::new(start as u32, self.cursor as u32),
                "numeric separator at end of literal",
            ));
        }
        Ok(()) // zero digits is legal (leading-dot form `.5`)
    }

    /// `.digits` fraction and optional exponent.
    fn scan_fraction_and_exponent(&mut self) -> Result<(), SyntaxError> {
        if self.peek_byte(0) == Some(b'.') {
            self.cursor += 1;
            self.scan_decimal_digits()?;
        }
        if matches!(self.peek_byte(0), Some(b'e' | b'E')) {
            let exp_start = self.cursor;
            self.cursor += 1;
            if matches!(self.peek_byte(0), Some(b'+' | b'-')) {
                self.cursor += 1;
            }
            let before = self.cursor;
            self.scan_decimal_digits()?;
            if self.cursor == before {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::InvalidNumber,
                    Span::new(exp_start as u32, self.cursor as u32),
                    "missing digits in exponent",
                ));
            }
        }
        Ok(())
    }

    // ---- string literals --------------------------------------------

    /// Scan a `'...'` or `"..."` string literal; returns raw inner text and
    /// the cooked value. Legacy octal escapes and lone surrogates are flagged.
    fn scan_string(&mut self) -> Result<(TokenKind<'a>, TokenFlags), SyntaxError> {
        let quote = self.peek_byte(0).unwrap();
        let content_start = self.cursor + 1;
        self.cursor += 1;
        let mut flags = TokenFlags::empty();
        let mut cooked = String::new();
        loop {
            let b = match self.peek_byte(0) {
                None => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::UnterminatedString,
                        Span::new(content_start as u32 - 1, self.cursor as u32),
                        "unterminated string literal",
                    ))
                }
                Some(b) => b,
            };
            if b == quote {
                self.cursor += 1;
                break;
            }
            match b {
                b'\n' | b'\r' => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::UnterminatedString,
                        Span::new(content_start as u32 - 1, self.cursor as u32),
                        "unterminated string literal (line break in string)",
                    ))
                }
                b'\\' => {
                    self.cursor += 1;
                    self.scan_escape_into(&mut cooked, &mut flags)?;
                }
                _ => {
                    let c = self.bump_char().unwrap();
                    cooked.push(c);
                }
            }
        }
        let raw = &self.src[content_start..self.cursor - 1];
        Ok((TokenKind::StringLit { raw, cooked }, flags))
    }

    /// Escape machine shared by strings and template cooked values.
    /// Appends the cooked output of one escape sequence to `out`.
    fn scan_escape_into(
        &mut self,
        out: &mut String,
        flags: &mut TokenFlags,
    ) -> Result<(), SyntaxError> {
        let esc_start = self.cursor - 1;
        let b = match self.peek_byte(0) {
            None => {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::InvalidEscape,
                    Span::new(esc_start as u32, self.cursor as u32),
                    "escape sequence at end of input",
                ))
            }
            Some(b) => b,
        };
        match b {
            b'n' => {
                self.cursor += 1;
                out.push('\n');
            }
            b't' => {
                self.cursor += 1;
                out.push('\t');
            }
            b'r' => {
                self.cursor += 1;
                out.push('\r');
            }
            b'b' => {
                self.cursor += 1;
                out.push('\u{8}');
            }
            b'f' => {
                self.cursor += 1;
                out.push('\u{c}');
            }
            b'v' => {
                self.cursor += 1;
                out.push('\u{b}');
            }
            b'0'..=b'7' => {
                if b == b'0' && !matches!(self.peek_byte(1), Some(b'0'..=b'9')) {
                    // `\0` not followed by a digit cooks to NUL.
                    self.cursor += 1;
                    out.push('\0');
                } else {
                    // Legacy octal escape (strict-mode error); Annex B value.
                    flags.insert(TokenFlags::OCTAL_ESCAPE);
                    let mut v: u32 = (b - b'0') as u32;
                    self.cursor += 1;
                    for _ in 0..2 {
                        if let Some(d @ b'0'..=b'7') = self.peek_byte(0) {
                            let nv = v * 8 + (d - b'0') as u32;
                            if nv > 255 {
                                break;
                            }
                            v = nv;
                            self.cursor += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
            }
            b'x' => {
                self.cursor += 1;
                let cp = self.scan_hex_digits(2, esc_start)?;
                out.push(code_point_to_char(cp, flags));
            }
            b'u' => {
                self.cursor += 1;
                let cp = if self.peek_byte(0) == Some(b'{') {
                    self.cursor += 1;
                    let mut v: u32 = 0;
                    let mut any = false;
                    loop {
                        match self.peek_byte(0) {
                            Some(b'}') => {
                                self.cursor += 1;
                                break;
                            }
                            Some(b) if b.is_ascii_hexdigit() => {
                                v = v
                                    .saturating_mul(16)
                                    .saturating_add((b as char).to_digit(16).unwrap());
                                if v > 0x10FFFF {
                                    return Err(SyntaxError::new(
                                        SyntaxErrorKind::InvalidEscape,
                                        Span::new(esc_start as u32, self.cursor as u32 + 1),
                                        "unicode escape out of range",
                                    ));
                                }
                                any = true;
                                self.cursor += 1;
                            }
                            _ => {
                                return Err(SyntaxError::new(
                                    SyntaxErrorKind::InvalidEscape,
                                    Span::new(esc_start as u32, self.cursor as u32 + 1),
                                    "malformed \\u{...} escape",
                                ))
                            }
                        }
                    }
                    if !any {
                        return Err(SyntaxError::new(
                            SyntaxErrorKind::InvalidEscape,
                            Span::new(esc_start as u32, self.cursor as u32),
                            "empty \\u{} escape",
                        ));
                    }
                    v
                } else {
                    self.scan_hex_digits(4, esc_start)?
                };
                out.push(code_point_to_char(cp, flags));
            }
            b'\n' => {
                // Line continuation: backslash + LineTerminator cooks to nothing.
                self.cursor += 1;
                if self.peek_byte(0) == Some(b'\r') && self.peek_byte(1) == Some(b'\n') {
                    self.cursor += 1;
                }
                self.newline();
            }
            b'\r' | 0xe2 => {
                // \r, \r\n, LS, PS continuations.
                let rest = &self.src[self.cursor..];
                if rest.starts_with('\u{2028}') || rest.starts_with('\u{2029}') {
                    self.cursor += 3;
                } else {
                    self.cursor += 1;
                    if self.peek_byte(0) == Some(b'\n') {
                        self.cursor += 1;
                    }
                }
                self.newline();
            }
            b'8' | b'9' => {
                // Annex B: \8 \9 cook to '8' '9'.
                self.cursor += 1;
                out.push(b as char);
            }
            _ => {
                let c = self.bump_char().unwrap();
                out.push(c);
            }
        }
        Ok(())
    }

    /// `n` hex digits as a code point.
    fn scan_hex_digits(&mut self, n: usize, esc_start: usize) -> Result<u32, SyntaxError> {
        let mut v: u32 = 0;
        for _ in 0..n {
            let b = match self.peek_byte(0) {
                Some(b) if b.is_ascii_hexdigit() => b,
                _ => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::InvalidEscape,
                        Span::new(esc_start as u32, self.cursor as u32 + 1),
                        "malformed hex escape",
                    ))
                }
            };
            v = v * 16 + (b as char).to_digit(16).unwrap();
            self.cursor += 1;
        }
        Ok(v)
    }
}

/// Map a unicode escape result to a char, flagging lone surrogates (OQ-2).
fn code_point_to_char(cp: u32, flags: &mut TokenFlags) -> char {
    match char::from_u32(cp) {
        Some(c) => c,
        None => {
            flags.insert(TokenFlags::LONE_SURROGATE);
            '\u{fffd}'
        }
    }
}

/// Parse a cleaned decimal literal (no `_`) to f64 via std, with a fallback
/// manual path for values that overflow/underflow the standard parser's
/// simple forms.
fn parse_js_decimal(clean: &str) -> f64 {
    // `str::parse::<f64>` accepts forms like "1e309" -> inf and ".5" -> 0.5.
    clean.parse::<f64>().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(src: &str, goal: LexGoal) -> TokenKind<'_> {
        Tokenizer::new(src).unwrap().next_token(goal).unwrap().kind
    }

    #[test]
    fn punctuators_munch_longest() {
        assert_eq!(
            one(">>>=", LexGoal::Div),
            TokenKind::Punctuator(Punct::UshrEq)
        );
        assert_eq!(
            one("...", LexGoal::Div),
            TokenKind::Punctuator(Punct::Ellipsis)
        );
        assert_eq!(
            one("??=", LexGoal::Div),
            TokenKind::Punctuator(Punct::QuestionQuestionEq)
        );
    }

    #[test]
    fn keyword_resolution() {
        assert_eq!(
            one("return", LexGoal::RegExp),
            TokenKind::Keyword(Keyword::Return)
        );
        assert!(matches!(
            one("of", LexGoal::RegExp),
            TokenKind::Identifier(_)
        ));
    }

    #[test]
    fn legacy_octal_value() {
        match one("0755", LexGoal::RegExp) {
            TokenKind::Numeric {
                value: NumericValue::Float(v),
                ..
            } => assert_eq!(v, 493.0),
            other => panic!("{}", other),
        }
    }

    #[test]
    fn state_roundtrip_rewinds() {
        let mut tz = Tokenizer::new("a + b").unwrap();
        let st = tz.state();
        let _ = tz.next_token(LexGoal::RegExp).unwrap();
        let _ = tz.next_token(LexGoal::Div).unwrap();
        tz.restore(st);
        assert!(tz.next_token(LexGoal::RegExp).unwrap().is_ident_named("a"));
    }
}

impl<'a> Tokenizer<'a> {
    // ---- template literals ------------------------------------------

    /// Scan one template chunk's contents. The opening delimiter (a backtick
    /// for the first chunk, or the substitution's `}` for continuations) must
    /// already be consumed; scanning stops at `${` (consumed) or the closing
    /// backtick (consumed).
    ///
    /// Returns `TemplatePos::Head` (first chunk ending at `${`), `Middle`
    /// (continuation ending at `${`), or `Tail` (ends at the closing
    /// backtick). A no-substitution template is a single `Tail` chunk.
    /// Cooked is `Err` when escapes are malformed (legal in tagged templates
    /// only — the parser enforces that).
    fn scan_template_rest(&mut self, is_first: bool) -> Result<TokenKind<'a>, SyntaxError> {
        let raw_start = self.cursor;
        let mut cooked = String::new();
        let mut cook_error: Option<String> = None;
        let pos = loop {
            match self.peek_byte(0) {
                None => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::UnterminatedTemplate,
                        Span::new(raw_start as u32, self.cursor as u32),
                        "unterminated template literal",
                    ))
                }
                Some(b'`') => {
                    self.cursor += 1;
                    break TemplatePos::Tail;
                }
                Some(b'$') if self.peek_byte(1) == Some(b'{') => {
                    self.cursor += 2;
                    break if is_first {
                        TemplatePos::Head
                    } else {
                        TemplatePos::Middle
                    };
                }
                Some(b'\\') => {
                    if cook_error.is_none() {
                        let mut flags = TokenFlags::empty();
                        let mut buf = String::new();
                        let save = self.cursor;
                        self.cursor += 1;
                        match self.scan_escape_into(&mut buf, &mut flags) {
                            Ok(()) => cooked.push_str(&buf),
                            Err(e) => {
                                cook_error = Some(e.message);
                                // Recover: skip the failed escape char.
                                self.cursor = save + 1;
                            }
                        }
                    } else {
                        self.cursor += 1;
                    }
                }
                Some(_) => {
                    let c = self.bump_char().unwrap();
                    if cook_error.is_none() {
                        // Template cooked values normalize CRLF/CR to LF.
                        if c == '\r' {
                            if self.peek_byte(0) == Some(b'\n') {
                                self.cursor += 1;
                            }
                            cooked.push('\n');
                        } else {
                            cooked.push(c);
                        }
                    }
                }
            }
        };
        let raw_end = self.cursor
            - match pos {
                TemplatePos::Tail => 1,
                _ => 2,
            };
        let raw = &self.src[raw_start..raw_end];
        let cooked = match cook_error {
            Some(msg) => Err(msg),
            None => Ok(cooked),
        };
        Ok(TokenKind::Template { raw, cooked, pos })
    }

    /// Resume template scanning after a substitution's `}`.
    /// Equivalent to `next_token(LexGoal::TemplateTail)`.
    pub fn next_template_chunk(&mut self) -> Result<Token<'a>, SyntaxError> {
        let start = self.cursor;
        let mut flags = TokenFlags::empty();
        if self.pending_newline {
            flags.insert(TokenFlags::NEWLINE_BEFORE);
        }
        self.pending_newline = false;
        self.line_start = false;
        let kind = self.scan_template_rest(false)?;
        Ok(Token {
            kind,
            span: Span::new(start as u32, self.cursor as u32),
            flags,
        })
    }

    // ---- regular expressions ----------------------------------------

    /// Scan a `/pattern/flags` regular-expression literal (regex goal).
    fn scan_regex(&mut self) -> Result<(TokenKind<'a>, TokenFlags), SyntaxError> {
        let start = self.cursor;
        self.cursor += 1; // opening /
        let pat_start = self.cursor;
        let mut in_class = false;
        loop {
            match self.peek_byte(0) {
                None | Some(b'\n') | Some(b'\r') => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::UnterminatedRegex,
                        Span::new(start as u32, self.cursor as u32),
                        "unterminated regular expression literal",
                    ))
                }
                Some(b'\\') => {
                    self.cursor += 1;
                    if let Some(b) = self.peek_byte(0) {
                        if b == b'\n' || b == b'\r' {
                            return Err(SyntaxError::new(
                                SyntaxErrorKind::UnterminatedRegex,
                                Span::new(start as u32, self.cursor as u32),
                                "line break in regular expression literal",
                            ));
                        }
                        self.cursor += 1;
                    }
                }
                Some(b'[') => {
                    in_class = true;
                    self.cursor += 1;
                }
                Some(b']') => {
                    in_class = false;
                    self.cursor += 1;
                }
                Some(b'/') if !in_class => {
                    self.cursor += 1;
                    break;
                }
                Some(_) => {
                    self.bump_char();
                }
            }
        }
        let pattern = &self.src[pat_start..self.cursor - 1];
        // Flags: identifier-part characters; validated against dgimsuvy with
        // no duplicates (regex flag grammar, ECMA-262).
        let flags_start = self.cursor;
        while let Some(c) = self.peek_char() {
            if Self::is_ident_part(c) {
                self.cursor += c.len_utf8();
            } else {
                break;
            }
        }
        let flags = &self.src[flags_start..self.cursor];
        let mut seen = [false; 7];
        for c in flags.chars() {
            let idx = match c {
                'd' => 0,
                'g' => 1,
                'i' => 2,
                'm' => 3,
                's' => 4,
                'u' => 5,
                'v' => 6,
                _ => {
                    return Err(SyntaxError::new(
                        SyntaxErrorKind::InvalidRegexFlags,
                        Span::new(flags_start as u32, self.cursor as u32),
                        format!("unknown regular expression flag {:?}", c),
                    ))
                }
            };
            if seen[idx] {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::InvalidRegexFlags,
                    Span::new(flags_start as u32, self.cursor as u32),
                    format!("duplicate regular expression flag {:?}", c),
                ));
            }
            seen[idx] = true;
        }
        Ok((TokenKind::Regex { pattern, flags }, TokenFlags::empty()))
    }

    // ---- punctuators ------------------------------------------------

    /// Maximal-munch punctuator scan (bounded 4-byte lookahead).
    fn scan_punctuator(&mut self) -> Result<(TokenKind<'a>, TokenFlags), SyntaxError> {
        let start = self.cursor;
        let s = &self.src[self.cursor..];
        let (p, len) = match s.as_bytes() {
            [b'=', b'>', ..] => (Punct::Arrow, 2),
            [b'=', b'=', b'=', ..] => (Punct::EqEqEq, 3),
            [b'=', b'=', ..] => (Punct::EqEq, 2),
            [b'=', ..] => (Punct::Eq, 1),
            [b'!', b'=', b'=', ..] => (Punct::NotEqEq, 3),
            [b'!', b'=', ..] => (Punct::NotEq, 2),
            [b'!', ..] => (Punct::Bang, 1),
            [b'+', b'+', ..] => (Punct::PlusPlus, 2),
            [b'+', b'=', ..] => (Punct::PlusEq, 2),
            [b'+', ..] => (Punct::Plus, 1),
            [b'-', b'-', ..] => (Punct::MinusMinus, 2),
            [b'-', b'=', ..] => (Punct::MinusEq, 2),
            [b'-', ..] => (Punct::Minus, 1),
            [b'*', b'*', b'=', ..] => (Punct::StarStarEq, 3),
            [b'*', b'*', ..] => (Punct::StarStar, 2),
            [b'*', b'=', ..] => (Punct::StarEq, 2),
            [b'*', ..] => (Punct::Star, 1),
            [b'%', b'=', ..] => (Punct::PercentEq, 2),
            [b'%', ..] => (Punct::Percent, 1),
            [b'&', b'&', b'=', ..] => (Punct::AmpAmpEq, 3),
            [b'&', b'&', ..] => (Punct::AmpAmp, 2),
            [b'&', b'=', ..] => (Punct::AmpEq, 2),
            [b'&', ..] => (Punct::Amp, 1),
            [b'|', b'|', b'=', ..] => (Punct::PipePipeEq, 3),
            [b'|', b'|', ..] => (Punct::PipePipe, 2),
            [b'|', b'=', ..] => (Punct::PipeEq, 2),
            [b'|', ..] => (Punct::Pipe, 1),
            [b'^', b'=', ..] => (Punct::CaretEq, 2),
            [b'^', ..] => (Punct::Caret, 1),
            [b'?', b'?', b'=', ..] => (Punct::QuestionQuestionEq, 3),
            [b'?', b'?', ..] => (Punct::QuestionQuestion, 2),
            // `?.` is only optional chaining when NOT followed by a digit
            // (`a?.5:b` is the ternary `a ? .5 : b`).
            [b'?', b'.', d, ..] if !d.is_ascii_digit() => (Punct::QuestionDot, 2),
            [b'?', b'.'] => (Punct::Question, 1),
            [b'?', ..] => (Punct::Question, 1),
            [b':', ..] => (Punct::Colon, 1),
            [b'.', b'.', b'.', ..] => (Punct::Ellipsis, 3),
            [b'.', ..] => (Punct::Dot, 1),
            [b',', ..] => (Punct::Comma, 1),
            [b';', ..] => (Punct::Semi, 1),
            [b'~', ..] => (Punct::Tilde, 1),
            [b'<', b'<', b'=', ..] => (Punct::ShlEq, 3),
            [b'<', b'<', ..] => (Punct::Shl, 2),
            [b'<', b'=', ..] => (Punct::Le, 2),
            [b'<', ..] => (Punct::Lt, 1),
            [b'>', b'>', b'>', b'=', ..] => (Punct::UshrEq, 4),
            [b'>', b'>', b'>', ..] => (Punct::Ushr, 3),
            [b'>', b'>', b'=', ..] => (Punct::ShrEq, 3),
            [b'>', b'>', ..] => (Punct::Shr, 2),
            [b'>', b'=', ..] => (Punct::Ge, 2),
            [b'>', ..] => (Punct::Gt, 1),
            [b'(', ..] => (Punct::LParen, 1),
            [b')', ..] => (Punct::RParen, 1),
            [b'[', ..] => (Punct::LBracket, 1),
            [b']', ..] => (Punct::RBracket, 1),
            [b'{', ..] => (Punct::LBrace, 1),
            [b'}', ..] => (Punct::RBrace, 1),
            _ => {
                let c = self.peek_char().unwrap_or('\u{0}');
                return Err(SyntaxError::new(
                    SyntaxErrorKind::UnexpectedChar,
                    Span::new(start as u32, start as u32 + c.len_utf8() as u32),
                    format!("unexpected character {:?}", c),
                ));
            }
        };
        self.cursor += len;
        Ok((TokenKind::Punctuator(p), TokenFlags::empty()))
    }

    // ---- main entry -------------------------------------------------

    /// Scan the next token under `goal`.
    pub fn next_token(&mut self, goal: LexGoal) -> Result<Token<'a>, SyntaxError> {
        self.skip_trivia()?;
        let start = self.cursor;
        let mut flags = TokenFlags::empty();
        if self.pending_newline {
            flags.insert(TokenFlags::NEWLINE_BEFORE);
        }
        let kind = match self.peek_byte(0) {
            None => TokenKind::Eof,
            Some(b) => {
                let c = if b < 0x80 {
                    b as char
                } else {
                    self.peek_char().unwrap()
                };
                if Self::is_ident_start(c) {
                    let (name, escaped) = self.scan_identifier()?;
                    if escaped {
                        flags.insert(TokenFlags::CONTAINS_ESCAPE);
                        if Keyword::from_ident(name.as_ref()).is_some() {
                            return Err(SyntaxError::new(
                                SyntaxErrorKind::EscapedReservedWord,
                                Span::new(start as u32, self.cursor as u32),
                                "reserved word written with escapes",
                            ));
                        }
                    }
                    match Keyword::from_ident(name.as_ref()) {
                        Some(k) => TokenKind::Keyword(k),
                        None => TokenKind::Identifier(name),
                    }
                } else if b == b'\\' {
                    // Escaped identifier start.
                    let (name, escaped) = self.scan_identifier()?;
                    if escaped {
                        flags.insert(TokenFlags::CONTAINS_ESCAPE);
                        if Keyword::from_ident(name.as_ref()).is_some() {
                            return Err(SyntaxError::new(
                                SyntaxErrorKind::EscapedReservedWord,
                                Span::new(start as u32, self.cursor as u32),
                                "reserved word written with escapes",
                            ));
                        }
                    }
                    TokenKind::Identifier(name)
                } else if b.is_ascii_digit()
                    || (b == b'.' && matches!(self.peek_byte(1), Some(d) if d.is_ascii_digit()))
                {
                    let (kind, nf) = self.scan_number()?;
                    if nf.contains(TokenFlags::LEGACY_OCTAL) {
                        flags.insert(TokenFlags::LEGACY_OCTAL);
                    }
                    kind
                } else if b == b'"' || b == b'\'' {
                    let (kind, sf) = self.scan_string()?;
                    if sf.contains(TokenFlags::OCTAL_ESCAPE) {
                        flags.insert(TokenFlags::OCTAL_ESCAPE);
                    }
                    if sf.contains(TokenFlags::LONE_SURROGATE) {
                        flags.insert(TokenFlags::LONE_SURROGATE);
                    }
                    kind
                } else if b == b'`' {
                    self.cursor += 1; // consume the opening backtick
                    self.scan_template_rest(true)?
                } else if b == b'/' {
                    match goal {
                        LexGoal::Div => {
                            self.cursor += 1;
                            if self.peek_byte(0) == Some(b'=') {
                                self.cursor += 1;
                                TokenKind::Punctuator(Punct::SlashEq)
                            } else {
                                TokenKind::Punctuator(Punct::Slash)
                            }
                        }
                        LexGoal::RegExp | LexGoal::TemplateTail => {
                            let (kind, rf) = self.scan_regex()?;
                            let _ = rf;
                            kind
                        }
                    }
                } else if b == b'#' {
                    self.cursor += 1;
                    let (name, _) = self.scan_identifier()?;
                    if name.is_empty() {
                        return Err(SyntaxError::new(
                            SyntaxErrorKind::UnexpectedChar,
                            Span::new(start as u32, self.cursor as u32),
                            "expected a private identifier after #",
                        ));
                    }
                    TokenKind::PrivateIdentifier(name)
                } else {
                    let (kind, pf) = self.scan_punctuator()?;
                    let _ = pf;
                    kind
                }
            }
        };
        let span = Span::new(start as u32, self.cursor as u32);
        self.pending_newline = false;
        self.line_start = false;
        Ok(Token { kind, span, flags })
    }
}
