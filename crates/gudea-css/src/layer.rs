//! `@layer` prelude AST and parser (declaration support only — no cascade).
//!
//! This module turns the *prelude* of an `@layer` rule into a structured
//! [`LayerPrelude`]. It deliberately does **not** evaluate the cascade or
//! assign an order-dependent priority to declarations. The original prelude
//! is still kept verbatim by [`crate::stylesheet::AtRule`], so stylesheet
//! serialization stays a fixed point regardless of what this parser accepts.
//!
//! # Supported grammar
//!
//! ```text
//! statement = ident ( ',' ident )*      /* `@layer a, b;`      */
//! block     = [ ident ]                 /* `@layer theme { … }`, `@layer { … }` */
//! ```
//!
//! Layer *order* is a property of the whole stylesheet, not of one rule.
//! [`crate::stylesheet::Stylesheet::layer_order`] derives it from the AST by
//! walking rules in source order and recording each layer name the first time
//! it appears (in a `@layer` statement or a `@layer name { … }` block).
//!
//! Anything outside the grammar produces a [`LayerParseError`] with a byte
//! offset; the caller records it as a normal [`crate::ParseError`] and the
//! affected `@layer` rule carries `layer: None` (error recovery keeps the rest
//! of the stylesheet).

use crate::token::{serialize_ident, SpannedToken, Token};

/// A parse error in an `@layer` prelude, with a byte offset into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerParseError {
    pub position: usize,
    pub message: String,
}

impl std::fmt::Display for LayerParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "@layer prelude error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for LayerParseError {}

/// The structured prelude of an `@layer` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerPrelude {
    /// The statement form `@layer a, b;`: an ordered list of layer names.
    /// Their order of first appearance in the stylesheet defines layer order.
    Statement(Vec<String>),
    /// The block form `@layer theme { … }`. `None` is an anonymous layer
    /// (`@layer { … }`), which has no name to contribute to layer order.
    Block(Option<String>),
}

impl LayerPrelude {
    /// Canonical CSS serialization of just the prelude (without `@layer`,
    /// the block, or the terminating `;`).
    pub fn to_css(&self) -> String {
        match self {
            LayerPrelude::Statement(names) => names.join(", "),
            LayerPrelude::Block(Some(name)) => serialize_ident(name),
            LayerPrelude::Block(None) => String::new(),
        }
    }
}

/// Parse an `@layer` prelude from tokenizer output.
///
/// `is_statement` must be `true` when the at-rule ended with `;` (no block)
/// and `false` when it has a `{ … }` block. Token spans are absolute byte
/// offsets into the original source, so error positions need no adjustment.
pub fn parse_layer_prelude(
    tokens: &[SpannedToken],
    is_statement: bool,
) -> Result<LayerPrelude, LayerParseError> {
    let mut a = 0usize;
    let mut b = tokens.len();
    while a < b && matches!(tokens[a].token, Token::Whitespace) {
        a += 1;
    }
    while b > a && matches!(tokens[b - 1].token, Token::Whitespace) {
        b -= 1;
    }
    let tokens = &tokens[a..b];

    let position_of = |idx: usize| -> usize {
        tokens
            .get(idx)
            .map(|t| t.start)
            .or_else(|| tokens.last().map(|t| t.end))
            .unwrap_or(0)
    };
    let error = |idx: usize, message: &str| LayerParseError {
        position: position_of(idx),
        message: message.to_string(),
    };

    expect_only_idents(tokens, &error)?;

    if is_statement {
        if tokens.is_empty() {
            return Err(error(
                0,
                "expected at least one layer name in @layer statement",
            ));
        }
        let names: Vec<String> = tokens
            .iter()
            .filter_map(|t| match &t.token {
                Token::Ident(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        Ok(LayerPrelude::Statement(names))
    } else if tokens.is_empty() {
        Ok(LayerPrelude::Block(None))
    } else if tokens.len() > 1 {
        Err(error(
            1,
            "expected a single layer name before the @layer block",
        ))
    } else {
        match &tokens[0].token {
            Token::Ident(name) => Ok(LayerPrelude::Block(Some(name.clone()))),
            _ => Err(error(0, "expected a layer name before the @layer block")),
        }
    }
}

/// Convenience: parse a layer prelude from source text. `is_statement`
/// selects the `@layer a, b;` form over the `@layer name { … }` form.
pub fn parse_layer_prelude_from_str(
    input: &str,
    is_statement: bool,
) -> Result<LayerPrelude, LayerParseError> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    if let Some(e) = r.errors.first() {
        return Err(LayerParseError {
            position: e.position,
            message: e.message.clone(),
        });
    }
    parse_layer_prelude(&r.tokens, is_statement)
}

/// Verify the token slice is a whitespace-separated, comma-delimited list of
/// identifiers with no empty items or stray tokens.
fn expect_only_idents(
    tokens: &[SpannedToken],
    error: &impl Fn(usize, &str) -> LayerParseError,
) -> Result<(), LayerParseError> {
    let mut expect_name = true;
    for (i, t) in tokens.iter().enumerate() {
        match &t.token {
            Token::Whitespace => {}
            Token::Comma if !expect_name => expect_name = true,
            Token::Ident(_) if expect_name => expect_name = false,
            _ => return Err(error(i, "expected an identifier in @layer prelude")),
        }
    }
    if expect_name && !tokens.is_empty() {
        return Err(error(tokens.len(), "expected a layer name after ','"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_form_records_names_in_order() {
        assert_eq!(
            parse_layer_prelude_from_str("a, b, c", true).unwrap(),
            LayerPrelude::Statement(vec!["a".into(), "b".into(), "c".into()])
        );
        assert_eq!(
            parse_layer_prelude_from_str("  reset  ,  theme ", true).unwrap(),
            LayerPrelude::Statement(vec!["reset".into(), "theme".into()])
        );
    }

    #[test]
    fn block_form_named_and_anonymous() {
        assert_eq!(
            parse_layer_prelude_from_str("theme", false).unwrap(),
            LayerPrelude::Block(Some("theme".into()))
        );
        assert_eq!(
            parse_layer_prelude_from_str("", false).unwrap(),
            LayerPrelude::Block(None)
        );
    }

    #[test]
    fn serialization_is_a_fixed_point() {
        for (src, statement) in [("a, b, c", true), ("theme", false), ("", false)] {
            let p = parse_layer_prelude_from_str(src, statement).unwrap();
            let rendered = p.to_css();
            let again = parse_layer_prelude_from_str(&rendered, statement).unwrap();
            assert_eq!(p, again);
            assert_eq!(rendered, again.to_css());
        }
    }

    #[test]
    fn malformed_preludes_are_rejected() {
        assert!(parse_layer_prelude_from_str("", true).is_err());
        assert!(parse_layer_prelude_from_str("a,", true).is_err());
        assert!(parse_layer_prelude_from_str("a b", false).is_err());
        assert!(parse_layer_prelude_from_str("a, b", false).is_err());
        assert!(parse_layer_prelude_from_str("1a", true).is_err());
    }
}
