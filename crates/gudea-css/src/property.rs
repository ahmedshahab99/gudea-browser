//! Structured `@property` data (custom property registration) parsed as
//! **data only**.
//!
//! The stylesheet AST keeps at-rule blocks that are not rule lists as verbatim
//! raw text so that `parse -> to_css -> parse -> to_css` stays a fixed point.
//! `@property` bodies are descriptor lists (like `@page`), so they are stored
//! that way too; this module adds an *additive* structured view:
//! [`AtRule::property_rule`](crate::stylesheet::AtRule::property_rule) is
//! `Some` for `@property` rules whose descriptors were recognized, and
//! [`Stylesheet::property_rules`](crate::Stylesheet::property_rules) collects
//! them. Registration semantics (inheritance, initial values, syntax
//! validation) are applied by `gudea-engine`, not here.
//!
//! # Documented subset
//!
//! ```text
//! @property <custom-property-name> {
//!   syntax: "<syntax-string>";
//!   inherits: <true|false>;
//!   initial-value: <value>;   /* optional in this subset */
//! }
//! ```
//!
//! - The prelude must be a single unescaped custom property name (`--` plus
//!   at least one ident code point, no whitespace). Escaped names are
//!   rejected in this subset.
//! - `syntax` is required and must be a single string token; the stored
//!   [`PropertyRule::syntax`] is the string *content* (quotes stripped,
//!   escapes processed by the tokenizer), e.g. `"*"`, `"<length>"`.
//! - `inherits` is required and must be a single `true`/`false` ident
//!   (case-insensitive).
//! - `initial-value` is stored as verbatim source text (trimmed at token
//!   boundaries). It is optional in this subset (the CSS specification
//!   requires it for non-`"*"` syntaxes; requiring it is a planned
//!   strictness). An empty `initial-value` is an error.
//! - Descriptor names are ASCII case-insensitive. Unknown descriptors are
//!   ignored. A repeated recognized descriptor replaces the earlier one
//!   (last wins, matching CSS descriptor cascading for this subset).
//! - A malformed rule (bad name, missing/invalid `syntax` or `inherits`,
//!   empty `initial-value`, or a non-empty descriptor without `:`) yields a
//!   [`PropertyParseError`]; the parser records it and stores
//!   `property_rule: None`, which the engine treats as "not registered".
//!   The rule itself is never dropped from the stylesheet AST, so
//!   serialization round-trips regardless.

use crate::token::{is_ident_code_point, SpannedToken, Token};
use crate::Tokenizer;

/// A parse error in an `@property` rule, with a byte offset into the raw
/// block text (or `0` for prelude/name errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyParseError {
    /// Byte offset where the problem was detected.
    pub position: usize,
    /// Human-readable diagnostic.
    pub message: String,
}

impl std::fmt::Display for PropertyParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "@property error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for PropertyParseError {}

/// Structured data of one `@property` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyRule {
    /// The custom property name, e.g. `--brand-color` (case preserved,
    /// unescaped literal form only — see module docs).
    pub name: String,
    /// The `syntax` descriptor string content (quotes stripped), e.g.
    /// `"*"`, `"<length>"`, `"<color> | <number>"`.
    pub syntax: String,
    /// The `inherits` descriptor: whether the property inherits.
    pub inherits: bool,
    /// The `initial-value` descriptor as verbatim source text, if present.
    pub initial_value: Option<String>,
}

fn err(position: usize, message: impl Into<String>) -> PropertyParseError {
    PropertyParseError {
        position,
        message: message.into(),
    }
}

/// Parses the prelude and raw body (including its outer braces) of an
/// `@property` rule.
///
/// `raw_block` is the verbatim block text as stored in
/// [`crate::stylesheet::AtRuleBlock::Raw`] (braces included). The original
/// raw text is still used for serialization, so this never affects the
/// fixed point.
pub fn parse_property_rule(
    prelude: &str,
    raw_block: &str,
) -> Result<PropertyRule, PropertyParseError> {
    let name = prelude.trim();
    if !valid_custom_name(name) {
        return Err(err(
            0,
            format!(
                "@property name must be a custom property name like `--x`, got {:?}",
                name
            ),
        ));
    }

    let result = Tokenizer::tokenize(raw_block);
    if let Some(e) = result.errors.first() {
        return Err(err(e.position, e.message.clone()));
    }
    let toks = &result.tokens;
    let (mut start, mut end) = (0usize, toks.len());
    if matches!(toks.first().map(|t| &t.token), Some(Token::LBrace)) {
        start += 1;
    }
    if end > start && matches!(toks.get(end - 1).map(|t| &t.token), Some(Token::RBrace)) {
        end -= 1;
    }
    if start > end {
        return Err(err(0, "missing @property block"));
    }
    let body = &toks[start..end];

    let mut syntax: Option<String> = None;
    let mut inherits: Option<bool> = None;
    let mut initial_value: Option<String> = None;

    for group in split_descriptors(body) {
        let sig: Vec<&SpannedToken> = group
            .iter()
            .filter(|t| !matches!(t.token, Token::Whitespace))
            .collect();
        if sig.is_empty() {
            continue; // trailing `;` / whitespace-only chunk
        }
        let colon = match top_level_colon(&sig) {
            Some(c) => c,
            None => return Err(err(sig[0].start, "expected ':' in @property descriptor")),
        };
        if colon != 1 {
            return Err(err(
                sig[0].start,
                "expected a single descriptor name in @property",
            ));
        }
        let descriptor = match &sig[0].token {
            Token::Ident(n) => n.to_ascii_lowercase(),
            _ => return Err(err(sig[0].start, "expected a descriptor name in @property")),
        };
        let value = &sig[colon + 1..];
        match descriptor.as_str() {
            "syntax" => {
                syntax = Some(match value {
                    [t] => match &t.token {
                        Token::String(s) => s.clone(),
                        _ => return Err(err(t.start, "@property syntax must be a single string")),
                    },
                    [] => return Err(err(sig[0].start, "missing @property syntax value")),
                    _ => {
                        return Err(err(
                            sig[0].start,
                            "@property syntax must be a single string",
                        ))
                    }
                });
            }
            "inherits" => {
                inherits = Some(match value {
                    [t] => match &t.token {
                        Token::Ident(v) if v.eq_ignore_ascii_case("true") => true,
                        Token::Ident(v) if v.eq_ignore_ascii_case("false") => false,
                        _ => {
                            return Err(err(
                                t.start,
                                "@property inherits must be `true` or `false`",
                            ))
                        }
                    },
                    [] => return Err(err(sig[0].start, "missing @property inherits value")),
                    _ => {
                        return Err(err(
                            sig[0].start,
                            "@property inherits must be `true` or `false`",
                        ))
                    }
                });
            }
            "initial-value" => {
                if value.is_empty() {
                    return Err(err(sig[0].start, "empty @property initial-value"));
                }
                let from = value.first().map(|t| t.start).unwrap_or(0);
                let to = value.last().map(|t| t.end).unwrap_or(from);
                initial_value = Some(raw_block[from..to].to_string());
            }
            _ => {} // unknown descriptor: ignored (normal CSS behavior)
        }
    }

    let syntax = match syntax {
        Some(s) => s,
        None => return Err(err(0, "missing @property syntax descriptor")),
    };
    let inherits = match inherits {
        Some(b) => b,
        None => return Err(err(0, "missing @property inherits descriptor")),
    };
    Ok(PropertyRule {
        name: name.to_string(),
        syntax,
        inherits,
        initial_value,
    })
}

/// True for an unescaped literal custom property name: `--` followed by at
/// least one ident code point and nothing else.
fn valid_custom_name(name: &str) -> bool {
    name.starts_with("--") && name.len() > 2 && name.chars().all(is_ident_code_point)
}

fn depth_delta(token: &Token) -> i32 {
    match token {
        Token::LBrace | Token::LBracket | Token::LParen | Token::Function(_) => 1,
        Token::RBrace | Token::RBracket | Token::RParen => -1,
        _ => 0,
    }
}

/// Splits descriptor tokens on top-level `;` (depth-aware, so a semicolon
/// inside a function/block/string in a value cannot split).
fn split_descriptors(body: &[SpannedToken]) -> Vec<&[SpannedToken]> {
    let mut groups = Vec::new();
    let mut depth = 0i32;
    let mut group_start = 0usize;
    for (i, t) in body.iter().enumerate() {
        match &t.token {
            Token::Semicolon if depth == 0 => {
                groups.push(&body[group_start..i]);
                group_start = i + 1;
            }
            token => depth = (depth + depth_delta(token)).max(0),
        }
    }
    groups.push(&body[group_start..]);
    groups
}

/// Index in `sig` of the first top-level `:`.
fn top_level_colon(sig: &[&SpannedToken]) -> Option<usize> {
    let mut depth = 0i32;
    for (i, t) in sig.iter().enumerate() {
        match &t.token {
            Token::Colon if depth == 0 => return Some(i),
            token => depth = (depth + depth_delta(token)).max(0),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(prelude: &str, block: &str) -> PropertyRule {
        parse_property_rule(prelude, block).unwrap_or_else(|e| panic!("parse: {}", e))
    }

    #[test]
    fn full_rule() {
        let r = parse(
            "--gap",
            "{ syntax: \"<length>\"; inherits: false; initial-value: 0px }",
        );
        assert_eq!(r.name, "--gap");
        assert_eq!(r.syntax, "<length>");
        assert!(!r.inherits);
        assert_eq!(r.initial_value.as_deref(), Some("0px"));
    }

    #[test]
    fn universal_syntax_without_initial_value() {
        let r = parse("--x", "{ syntax: '*'; inherits: TRUE }");
        assert_eq!(r.syntax, "*");
        assert!(r.inherits);
        assert_eq!(r.initial_value, None);
    }

    #[test]
    fn initial_value_keeps_function_text_verbatim() {
        let r = parse(
            "--c",
            "{ syntax: \"<color>\"; inherits: true; initial-value: rgb(1, 2, 3) }",
        );
        assert_eq!(r.initial_value.as_deref(), Some("rgb(1, 2, 3)"));
    }

    #[test]
    fn unknown_and_repeated_descriptors() {
        let r = parse(
            "--x",
            "{ syntax: \"*\"; frobnicate: 1; syntax: \"<number>\"; inherits: false; \
             initial-value: 1; initial-value: 2 }",
        );
        assert_eq!(r.syntax, "<number>");
        assert_eq!(r.initial_value.as_deref(), Some("2"));
    }

    #[test]
    fn malformed_rules_are_rejected() {
        for (prelude, block) in [
            ("x", "{ syntax: \"*\"; inherits: true }"),
            ("--", "{ syntax: \"*\"; inherits: true }"),
            ("--x y", "{ syntax: \"*\"; inherits: true }"),
            ("--x", "{ inherits: true }"),
            ("--x", "{ syntax: \"*\" }"),
            ("--x", "{ syntax: *; inherits: true }"),
            ("--x", "{ syntax: \"*\"; inherits: yes }"),
            ("--x", "{ syntax: \"*\"; inherits: true; initial-value: }"),
            ("--x", "{ syntax \"*\"; inherits: true }"),
        ] {
            assert!(
                parse_property_rule(prelude, block).is_err(),
                "{:?} {} should be rejected",
                prelude,
                block
            );
        }
    }
}
