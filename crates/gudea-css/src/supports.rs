//! `@supports` condition AST and parser for the documented GUDEA subset.
//!
//! This module turns the *prelude* of an `@supports` rule into a structured
//! [`SupportsCondition`] AST. It deliberately does **not** evaluate conditions —
//! evaluation belongs to the style engine. The original prelude is still kept
//! verbatim by [`crate::stylesheet::AtRule`], so stylesheet serialization
//! stays a fixed point regardless of what this parser understands.
//!
//! # Supported grammar (documented subset)
//!
//! ```text
//! condition   = or-condition
//! or-condition  = and-condition ( 'or' and-condition )*
//! and-condition = negation ( 'and' negation )*
//! negation      = 'not' negation | atom
//! atom          = '(' condition ')' | declaration
//! declaration  = '(' <ident> ':' value ')'
//! value        = component values (numbers, lengths, percentages, idents,
//!                strings, balanced functions, operators, commas, spaces)
//! ```
//!
//! `not`, `and` and `or` are recognized case-insensitively. `and` binds
//! tighter than `or`, and `not` binds tightest. Parentheses group nested
//! conditions; a parenthesized `ident: value` pair is a declaration test.
//! Numeric token representations are preserved verbatim so that
//! [`SupportsCondition::to_css`] is a fixed point.
//!
//! Anything that does not fit the grammar produces a [`SupportsParseError`]
//! with a byte offset; the caller records it as a normal
//! [`crate::ParseError`] and the affected `@supports` rule carries
//! `supports: None`, which the engine treats as "condition unsupported"
//! (never as "always true").
//!
//! # Non-goals
//!
//! No `selector()` tests, no `font-tech()`/`font-format()` tests, no general
//! `<general-enclosed>` fallback syntax, no condition evaluation, no full CSS
//! Conditional Rules Level 3 grammar. `calc()`/`min()`/`max()`/`clamp()` are
//! accepted as ordinary component values inside a declaration test (they are
//! serialized verbatim, not structurally parsed here; use [`crate::math`] for
//! their AST).

use crate::token::{serialize_ident, serialize_string, SpannedToken, Token};

/// A parse error in an `@supports` prelude, with a byte offset into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportsParseError {
    /// Byte offset where the problem was detected.
    pub position: usize,
    /// Human-readable diagnostic.
    pub message: String,
}

impl std::fmt::Display for SupportsParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "@supports condition error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for SupportsParseError {}

/// A parsed `@supports` condition.
#[derive(Debug, Clone, PartialEq)]
pub enum SupportsCondition {
    /// A declaration test: `(property: value)`.
    Decl(SupportsDecl),
    /// `not <condition>`.
    Not(Box<SupportsCondition>),
    /// `<condition> and <condition>` (left associative).
    And(Box<SupportsCondition>, Box<SupportsCondition>),
    /// `<condition> or <condition>` (left associative).
    Or(Box<SupportsCondition>, Box<SupportsCondition>),
    /// A parenthesized nested condition: `(<condition>)`.
    Nested(Box<SupportsCondition>),
}

/// One declaration test inside `@supports`.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportsDecl {
    /// Property name (unescaped, case preserved).
    pub property: String,
    /// The value as component-value tokens, whitespace included, trimmed at
    /// the ends. Kept verbatim (numeric `repr`s included) for exact
    /// serialization.
    pub value: Vec<Token>,
}

// ---- parsing -------------------------------------------------------------

/// Parse a supports condition from tokenizer output.
pub fn parse_supports_condition(
    tokens: &[SpannedToken],
) -> Result<SupportsCondition, SupportsParseError> {
    let mut p = SupportsParser {
        tokens,
        pos: 0,
        depth: 0,
    };
    p.skip_ws();
    if p.token().is_none() {
        return Err(p.error("empty @supports condition"));
    }
    let condition = p.parse_or()?;
    p.skip_ws();
    if p.pos != tokens.len() {
        return Err(p.error("unexpected token after @supports condition"));
    }
    Ok(condition)
}

/// Convenience: parse a supports condition from source text.
pub fn parse_supports_condition_from_str(
    input: &str,
) -> Result<SupportsCondition, SupportsParseError> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    if let Some(e) = r.errors.first() {
        return Err(SupportsParseError {
            position: e.position,
            message: e.message.clone(),
        });
    }
    parse_supports_condition(&r.tokens)
}

/// Maximum nesting depth of `@supports` conditions: nested parenthesised
/// conditions and nested `not` operators.
///
/// `@supports` preludes are parsed by recursive descent; without a cap a
/// hostile prelude such as `(not (not (not (…))))` nested a few hundred
/// thousand times would overflow the call stack instead of producing a parse
/// error. At the cap the prelude is rejected with a
/// [`SupportsParseError`]; the stylesheet parser records it and keeps the
/// at-rule with a raw prelude, so error recovery is unchanged. The cap also
/// bounds the recursion of [`SupportsCondition::to_css`] and of the AST's
/// `Drop`.
///
/// The value is measured rather than guessed: this parser's frames are much
/// heavier than the rule parser's (each `not`/paren level builds and returns a
/// boxed condition), and 256 levels overflowed a 768 KiB test-thread stack.
/// 32 levels is safe with margin on a 512 KiB stack and still far beyond any
/// real prelude (the deepest realistic form is
/// `not (not (display: grid))`).
pub const MAX_SUPPORTS_NESTING_DEPTH: usize = 32;

/// Maximum number of terms in one `and`/`or` chain of a `@supports`
/// condition (`a and b and c …`).
///
/// The chain is stored as a left-nested binary AST, so its depth equals the
/// number of terms: an unbounded chain would make `Drop` and
/// [`SupportsCondition::to_css`] recurse without bound (a stack overflow on
/// otherwise-accepted input). At the cap the prelude is rejected with a
/// [`SupportsParseError`].
pub const MAX_CONDITION_TERMS: usize = 256;

struct SupportsParser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
    /// Current condition nesting depth, bounded by
    /// [`MAX_SUPPORTS_NESTING_DEPTH`].
    depth: usize,
}

impl<'a> SupportsParser<'a> {
    fn token(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|t| &t.token)
    }

    fn position(&self) -> usize {
        self.tokens
            .get(self.pos)
            .map(|t| t.start)
            .or_else(|| self.tokens.last().map(|t| t.end))
            .unwrap_or(0)
    }

    fn error(&self, message: impl Into<String>) -> SupportsParseError {
        SupportsParseError {
            position: self.position(),
            message: message.into(),
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.token(), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    /// Enters one nested condition level, enforcing
    /// [`MAX_SUPPORTS_NESTING_DEPTH`].
    ///
    /// Supports conditions are parsed by recursive descent (parenthesised
    /// conditions and `not` chains), so without a bound a prelude such as
    /// `(not (not (not (…))))` would overflow the call stack. The depth is
    /// left incremented on the error path only, where parsing is abandoned.
    fn enter_nesting(&mut self) -> Result<(), SupportsParseError> {
        if self.depth >= MAX_SUPPORTS_NESTING_DEPTH {
            return Err(self.error(format!(
                "@supports condition nesting deeper than {MAX_SUPPORTS_NESTING_DEPTH} levels"
            )));
        }
        self.depth += 1;
        Ok(())
    }

    fn eat_ident(&mut self, word: &str) -> bool {
        match self.token() {
            Some(Token::Ident(name)) if name.eq_ignore_ascii_case(word) => {
                self.pos += 1;
                true
            }
            _ => false,
        }
    }

    fn parse_or(&mut self) -> Result<SupportsCondition, SupportsParseError> {
        let mut cond = self.parse_and()?;
        let mut terms = 1usize;
        loop {
            self.skip_ws();
            if !self.eat_ident("or") {
                break;
            }
            terms += 1;
            if terms > MAX_CONDITION_TERMS {
                return Err(self.error(format!(
                    "@supports condition has more than {MAX_CONDITION_TERMS} 'or' terms"
                )));
            }
            self.skip_ws();
            let rhs = self.parse_and()?;
            cond = SupportsCondition::Or(Box::new(cond), Box::new(rhs));
        }
        Ok(cond)
    }

    fn parse_and(&mut self) -> Result<SupportsCondition, SupportsParseError> {
        let mut cond = self.parse_negation()?;
        let mut terms = 1usize;
        loop {
            self.skip_ws();
            if !self.eat_ident("and") {
                break;
            }
            terms += 1;
            if terms > MAX_CONDITION_TERMS {
                return Err(self.error(format!(
                    "@supports condition has more than {MAX_CONDITION_TERMS} 'and' terms"
                )));
            }
            self.skip_ws();
            let rhs = self.parse_negation()?;
            cond = SupportsCondition::And(Box::new(cond), Box::new(rhs));
        }
        Ok(cond)
    }

    fn parse_negation(&mut self) -> Result<SupportsCondition, SupportsParseError> {
        self.skip_ws();
        if self.eat_ident("not") {
            self.skip_ws();
            self.enter_nesting()?;
            let inner = self.parse_negation()?;
            self.depth -= 1;
            Ok(SupportsCondition::Not(Box::new(inner)))
        } else {
            self.parse_atom()
        }
    }

    fn parse_atom(&mut self) -> Result<SupportsCondition, SupportsParseError> {
        self.skip_ws();
        if !matches!(self.token(), Some(Token::LParen)) {
            return Err(self.error("expected '(' to start a supports condition"));
        }
        // Look ahead: `(` ident `:` is a declaration test; otherwise it is a
        // parenthesized condition.
        if matches!(
            self.tokens.get(self.pos + 1).map(|t| &t.token),
            Some(Token::Ident(_))
        ) && matches!(
            self.tokens.get(self.pos + 2).map(|t| &t.token),
            Some(Token::Colon)
        ) {
            return Ok(SupportsCondition::Decl(self.parse_decl()?));
        }
        self.pos += 1; // consume '('
        self.skip_ws();
        self.enter_nesting()?;
        let inner = self.parse_or()?;
        self.depth -= 1;
        self.skip_ws();
        if !matches!(self.token(), Some(Token::RParen)) {
            return Err(self.error("expected ')' to close supports condition"));
        }
        self.pos += 1;
        Ok(SupportsCondition::Nested(Box::new(inner)))
    }

    /// Parse `(property: value)`; current token is `(`.
    fn parse_decl(&mut self) -> Result<SupportsDecl, SupportsParseError> {
        self.pos += 1; // consume '('
        self.skip_ws();
        let property = match self.token() {
            Some(Token::Ident(name)) => name.clone(),
            _ => return Err(self.error("expected a property name in supports declaration")),
        };
        self.pos += 1;
        self.skip_ws();
        if !matches!(self.token(), Some(Token::Colon)) {
            return Err(self.error("expected ':' in supports declaration"));
        }
        self.pos += 1;

        // Collect value tokens up to the matching top-level ')', tracking
        // balanced functions/brackets/braces inside the value.
        let value_start = self.pos;
        let mut depth = 0usize;
        loop {
            match self.token() {
                None => return Err(self.error("unexpected EOF in supports declaration")),
                Some(Token::RParen) if depth == 0 => break,
                Some(Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace) => {
                    depth += 1;
                    self.pos += 1;
                }
                Some(Token::RParen | Token::RBracket | Token::RBrace) => {
                    depth = depth.saturating_sub(1);
                    self.pos += 1;
                }
                Some(Token::Semicolon) => {
                    return Err(self.error("unexpected ';' in supports declaration"));
                }
                Some(Token::BadString | Token::BadUrl) => {
                    return Err(self.error("bad string or url in supports declaration"));
                }
                Some(_) => self.pos += 1,
            }
        }
        let value_end = self.pos;
        self.pos += 1; // consume ')'

        let mut a = value_start;
        let mut b = value_end;
        while a < b && matches!(self.tokens[a].token, Token::Whitespace) {
            a += 1;
        }
        while b > a && matches!(self.tokens[b - 1].token, Token::Whitespace) {
            b -= 1;
        }
        let value: Vec<Token> = self.tokens[a..b].iter().map(|t| t.token.clone()).collect();
        if value.is_empty() {
            return Err(self.error("empty value in supports declaration"));
        }
        Ok(SupportsDecl { property, value })
    }
}

// ---- serialization -------------------------------------------------------

impl SupportsCondition {
    /// Canonical CSS serialization of this condition.
    pub fn to_css(&self) -> String {
        match self {
            SupportsCondition::Decl(d) => d.to_css(),
            SupportsCondition::Not(c) => format!("not {}", c.to_css()),
            SupportsCondition::And(a, b) => format!("{} and {}", a.to_css(), b.to_css()),
            SupportsCondition::Or(a, b) => format!("{} or {}", a.to_css(), b.to_css()),
            SupportsCondition::Nested(c) => format!("({})", c.to_css()),
        }
    }
}

impl SupportsDecl {
    /// Canonical CSS serialization of just the value part (no parentheses,
    /// no property name). The style engine feeds this to its property value
    /// validators when evaluating a declaration test; re-tokenizing it
    /// yields the same token sequence as [`SupportsDecl::value`].
    pub fn value_to_css(&self) -> String {
        tokens_to_css(&self.value)
    }

    /// Canonical CSS serialization of `(property: value)`.
    pub fn to_css(&self) -> String {
        format!(
            "({}: {})",
            serialize_ident(&self.property),
            tokens_to_css(&self.value)
        )
    }
}

/// Serialize component-value tokens back to CSS. Numeric `repr`s and string
/// contents are preserved, so re-tokenizing the result yields the same token
/// sequence (the AST serialization is a fixed point).
fn tokens_to_css(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Ident(name) => out.push_str(&serialize_ident(name)),
            Token::Function(name) => {
                out.push_str(&serialize_ident(name));
                out.push('(');
            }
            Token::AtKeyword(name) => {
                out.push('@');
                out.push_str(&serialize_ident(name));
            }
            Token::Hash { value, .. } => {
                out.push('#');
                out.push_str(value);
            }
            Token::String(value) => out.push_str(&serialize_string(value)),
            Token::Url(value) => {
                out.push_str("url(");
                out.push_str(&serialize_string(value));
                out.push(')');
            }
            Token::Number { repr, .. } => out.push_str(repr),
            Token::Percentage { repr, .. } => {
                out.push_str(repr);
                out.push('%');
            }
            Token::Dimension { repr, unit, .. } => {
                out.push_str(repr);
                out.push_str(unit);
            }
            Token::Whitespace => out.push(' '),
            Token::Cdo => out.push_str("<!--"),
            Token::Cdc => out.push_str("-->"),
            Token::Colon => out.push(':'),
            Token::Semicolon => out.push(';'),
            Token::Comma => out.push(','),
            Token::LBracket => out.push('['),
            Token::RBracket => out.push(']'),
            Token::LParen => out.push('('),
            Token::RParen => out.push(')'),
            Token::LBrace => out.push('{'),
            Token::RBrace => out.push('}'),
            Token::Delim(c) => out.push(*c),
            // Rejected during parsing; emitted as a no-op rather than faking.
            Token::BadString | Token::BadUrl => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(css: &str) -> SupportsCondition {
        parse_supports_condition_from_str(css).unwrap_or_else(|e| panic!("parse {:?}: {}", css, e))
    }

    fn fixed(src: &str) {
        let a = c(src);
        let rendered = a.to_css();
        assert_eq!(
            rendered, src,
            "serialization changed {:?} -> {:?}",
            src, rendered
        );
        let b = c(&rendered);
        assert_eq!(a, b, "AST fixed point failed for {:?}", src);
        assert_eq!(rendered, b.to_css());
    }

    #[test]
    fn single_declaration() {
        let cond = c("(display: grid)");
        match cond {
            SupportsCondition::Decl(d) => {
                assert_eq!(d.property, "display");
                assert_eq!(d.value, vec![Token::Ident("grid".into())]);
            }
            other => panic!("expected declaration, got {:?}", other),
        }
        fixed("(display: grid)");
    }

    #[test]
    fn not_and_and() {
        let cond = c("not (display: grid)");
        assert!(matches!(cond, SupportsCondition::Not(_)));
        fixed("not (display: grid)");
        fixed("(display: grid) and (color: red)");
        fixed("not (display: grid) and (color: red)");
    }

    #[test]
    fn or_is_left_associative_and_lower_precedence_than_and() {
        fixed("(display: grid) or (color: red)");
        let cond = c("(a: 1) or (b: 2) and (c: 3)");
        match cond {
            SupportsCondition::Or(left, right) => {
                assert!(matches!(left.as_ref(), SupportsCondition::Decl(_)));
                assert!(matches!(right.as_ref(), SupportsCondition::And(_, _)));
            }
            other => panic!("expected or-condition, got {:?}", other),
        }
        assert_eq!(
            c("(a: 1) or (b: 2) and (c: 3)").to_css(),
            "(a: 1) or (b: 2) and (c: 3)"
        );
    }

    #[test]
    fn nested_parentheses() {
        fixed("((display: grid) and (color: red))");
        fixed("not ((display: grid) or (color: red))");
        assert!(matches!(
            c("((display: grid))"),
            SupportsCondition::Nested(_)
        ));
    }

    #[test]
    fn numeric_and_functional_values_round_trip() {
        fixed("(width: 0800.50px)");
        fixed("(margin: calc(1px + 2px))");
        fixed("(grid-template-columns: repeat(2, 50%) 1fr)");
        fixed("(content: \"a\\\"b\")");
    }

    #[test]
    fn case_insensitive_keywords() {
        let cond = c("NOT (DISPLAY: GRID) AND (COLOR: RED)");
        assert_eq!(cond.to_css(), "not (DISPLAY: GRID) and (COLOR: RED)");
        assert_eq!(c(&cond.to_css()), cond);
    }

    #[test]
    fn malformed_conditions_are_rejected() {
        assert!(parse_supports_condition_from_str("").is_err());
        assert!(parse_supports_condition_from_str("display: grid").is_err());
        assert!(parse_supports_condition_from_str("(display)").is_err());
        assert!(parse_supports_condition_from_str("(display: )").is_err());
        assert!(parse_supports_condition_from_str("(display: grid").is_err());
        assert!(parse_supports_condition_from_str("not").is_err());
        assert!(parse_supports_condition_from_str("(a: 1) and").is_err());
        assert!(parse_supports_condition_from_str("selector(:has(*))").is_err());
        assert!(parse_supports_condition_from_str("(a: 1) foo").is_err());
    }

    #[test]
    fn parse_error_has_position() {
        let e = parse_supports_condition_from_str("(a: 1) and").unwrap_err();
        assert!(e.position > 0);
        assert!(!e.message.is_empty());
    }
}
