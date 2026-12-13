//! `@container` prelude AST and parser (no query evaluation).
//!
//! This module turns the *prelude* of an `@container` rule into a structured
//! [`ContainerCondition`]. It deliberately does **not** evaluate conditions —
//! evaluation needs a container context and belongs to the style engine. The
//! original prelude is still kept verbatim by [`crate::stylesheet::AtRule`],
//! so stylesheet serialization stays a fixed point regardless of what this
//! parser understands.
//!
//! # Supported grammar (documented subset)
//!
//! ```text
//! prelude    = [ name ] [ query ]?
//! name       = <ident>                       /* not `not`, `and` or `or` */
//! query      = or-condition
//! or-condition  = and-condition ( 'or' and-condition )*
//! and-condition = negation ( 'and' negation )*
//! negation      = 'not' negation | atom
//! atom          = '(' condition ')' | feature
//! feature      = '(' <ident> [ ':' value ] ')'
//! value        = <dimension> | <number> | <percentage> | <ident>
//! ```
//!
//! `not`/`and`/`or` are case-insensitive; `and` binds tighter than `or` and
//! `not` binds tightest. Names and numeric representations are preserved for
//! exact round-tripping.
//!
//! # Non-goals
//!
//! No size range syntax (`(width > 400px)`), no `style()` features, no
//! `calc()` values, no container-name resolution, and no evaluation. A
//! malformed prelude records a [`crate::ParseError`] and yields
//! `container: None`, which the engine must treat as "does not match" (never
//! as "matches every container").

use crate::token::{serialize_ident, SpannedToken, Token};

/// A parse error in a `@container` prelude, with a byte offset into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerParseError {
    pub position: usize,
    pub message: String,
}

impl std::fmt::Display for ContainerParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "@container prelude error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for ContainerParseError {}

/// The parsed prelude of an `@container` rule.
///
/// Both halves are optional: `@container { … }` has neither, `@container
/// sidebar { … }` has only a name, `@container (min-width: 40em) { … }` has
/// only a query, and `@container sidebar (min-width: 40em) { … }` has both.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerCondition {
    /// Optional container name.
    pub name: Option<String>,
    /// Optional query condition.
    pub query: Option<ContainerQuery>,
}

/// A container query condition.
#[derive(Debug, Clone, PartialEq)]
pub enum ContainerQuery {
    /// A size feature test: `(name)` or `(name: value)`.
    Feature(ContainerFeature),
    /// `not <query>`.
    Not(Box<ContainerQuery>),
    /// `<query> and <query>` (left associative).
    And(Box<ContainerQuery>, Box<ContainerQuery>),
    /// `<query> or <query>` (left associative).
    Or(Box<ContainerQuery>, Box<ContainerQuery>),
    /// A parenthesized nested condition: `(<query>)`.
    Nested(Box<ContainerQuery>),
}

/// One container size feature test.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerFeature {
    /// Feature name (case preserved, e.g. `min-width`).
    pub name: String,
    /// `None` for the boolean form `(name)`.
    pub value: Option<ContainerValue>,
}

/// A container feature value. Numeric representations are preserved verbatim.
#[derive(Debug, Clone, PartialEq)]
pub enum ContainerValue {
    /// A number with a unit, e.g. `40em` (also used for `%`).
    Dimension {
        value: f64,
        repr: String,
        unit: String,
    },
    /// A unitless number.
    Number { value: f64, repr: String },
    /// An identifier, e.g. `horizontal`.
    Ident(String),
}

// ---- parsing -------------------------------------------------------------

/// Parse a `@container` prelude from tokenizer output.
pub fn parse_container_condition(
    tokens: &[SpannedToken],
) -> Result<ContainerCondition, ContainerParseError> {
    let mut p = ContainerParser {
        tokens,
        pos: 0,
        depth: 0,
    };
    p.skip_ws();
    if p.token().is_none() {
        return Ok(ContainerCondition {
            name: None,
            query: None,
        });
    }

    // A leading identifier that is not a query keyword is a container name.
    let name = match p.token() {
        Some(Token::Ident(word))
            if !word.eq_ignore_ascii_case("not")
                && !word.eq_ignore_ascii_case("and")
                && !word.eq_ignore_ascii_case("or") =>
        {
            let name = word.clone();
            p.pos += 1;
            p.skip_ws();
            Some(name)
        }
        _ => None,
    };

    let query = if p.token().is_some() {
        Some(p.parse_or()?)
    } else {
        None
    };
    p.skip_ws();
    if p.pos != tokens.len() {
        return Err(p.error("unexpected token after @container prelude"));
    }
    Ok(ContainerCondition { name, query })
}

/// Convenience: parse a `@container` prelude from source text.
pub fn parse_container_condition_from_str(
    input: &str,
) -> Result<ContainerCondition, ContainerParseError> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    if let Some(e) = r.errors.first() {
        return Err(ContainerParseError {
            position: e.position,
            message: e.message.clone(),
        });
    }
    parse_container_condition(&r.tokens)
}

/// Maximum nesting depth of `@container` queries: nested parenthesised
/// conditions and nested `not` operators.
///
/// The prelude parser is recursive descent; without a cap a hostile prelude
/// such as `((((…))))` nested a few hundred thousand times would overflow the
/// call stack instead of producing a parse error. At the cap the prelude is
/// rejected with a [`ContainerParseError`]; the stylesheet parser records it
/// and keeps the at-rule, so error recovery is unchanged. The cap also bounds
/// the recursion of [`ContainerCondition::to_css`] and of the AST's `Drop`.
pub const MAX_CONTAINER_NESTING_DEPTH: usize = 256;

/// Maximum number of terms in one `and`/`or` chain of a `@container` query.
///
/// The chain is stored as a left-nested binary AST, so its depth equals the
/// number of terms; an unbounded chain would make `Drop` and
/// [`ContainerCondition::to_css`] recurse without bound. At the cap the
/// prelude is rejected with a [`ContainerParseError`].
pub const MAX_CONDITION_TERMS: usize = 256;

struct ContainerParser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
    /// Current query nesting depth, bounded by
    /// [`MAX_CONTAINER_NESTING_DEPTH`].
    depth: usize,
}

impl<'a> ContainerParser<'a> {
    fn token(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|t| &t.token)
    }

    fn error(&self, message: impl Into<String>) -> ContainerParseError {
        let position = self
            .tokens
            .get(self.pos)
            .map(|t| t.start)
            .or_else(|| self.tokens.last().map(|t| t.end))
            .unwrap_or(0);
        ContainerParseError {
            position,
            message: message.into(),
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.token(), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    /// Enters one nested query level, enforcing
    /// [`MAX_CONTAINER_NESTING_DEPTH`]. The depth is left incremented on the
    /// error path only, where parsing is abandoned.
    fn enter_nesting(&mut self) -> Result<(), ContainerParseError> {
        if self.depth >= MAX_CONTAINER_NESTING_DEPTH {
            return Err(self.error(format!(
                "@container query nesting deeper than {MAX_CONTAINER_NESTING_DEPTH} levels"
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

    fn parse_or(&mut self) -> Result<ContainerQuery, ContainerParseError> {
        let mut query = self.parse_and()?;
        let mut terms = 1usize;
        loop {
            self.skip_ws();
            if !self.eat_ident("or") {
                break;
            }
            terms += 1;
            if terms > MAX_CONDITION_TERMS {
                return Err(self.error(format!(
                    "@container query has more than {MAX_CONDITION_TERMS} 'or' terms"
                )));
            }
            self.skip_ws();
            let rhs = self.parse_and()?;
            query = ContainerQuery::Or(Box::new(query), Box::new(rhs));
        }
        Ok(query)
    }

    fn parse_and(&mut self) -> Result<ContainerQuery, ContainerParseError> {
        let mut query = self.parse_negation()?;
        let mut terms = 1usize;
        loop {
            self.skip_ws();
            if !self.eat_ident("and") {
                break;
            }
            terms += 1;
            if terms > MAX_CONDITION_TERMS {
                return Err(self.error(format!(
                    "@container query has more than {MAX_CONDITION_TERMS} 'and' terms"
                )));
            }
            self.skip_ws();
            let rhs = self.parse_negation()?;
            query = ContainerQuery::And(Box::new(query), Box::new(rhs));
        }
        Ok(query)
    }

    fn parse_negation(&mut self) -> Result<ContainerQuery, ContainerParseError> {
        self.skip_ws();
        if self.eat_ident("not") {
            self.skip_ws();
            self.enter_nesting()?;
            let inner = self.parse_negation()?;
            self.depth -= 1;
            Ok(ContainerQuery::Not(Box::new(inner)))
        } else {
            self.parse_atom()
        }
    }

    fn parse_atom(&mut self) -> Result<ContainerQuery, ContainerParseError> {
        self.skip_ws();
        if !matches!(self.token(), Some(Token::LParen)) {
            return Err(self.error("expected '(' to start a container query"));
        }
        // `(` ident [ ':' | ')' ] is a feature; otherwise it is a nested
        // parenthesized condition.
        let is_feature = matches!(
            self.tokens.get(self.pos + 1).map(|t| &t.token),
            Some(Token::Ident(_))
        ) && matches!(
            self.tokens.get(self.pos + 2).map(|t| &t.token),
            Some(Token::Colon) | Some(Token::RParen)
        );
        if is_feature {
            return Ok(ContainerQuery::Feature(self.parse_feature()?));
        }
        self.pos += 1; // consume '('
        self.skip_ws();
        self.enter_nesting()?;
        let inner = self.parse_or()?;
        self.depth -= 1;
        self.skip_ws();
        if !matches!(self.token(), Some(Token::RParen)) {
            return Err(self.error("expected ')' to close container query"));
        }
        self.pos += 1;
        Ok(ContainerQuery::Nested(Box::new(inner)))
    }

    fn parse_feature(&mut self) -> Result<ContainerFeature, ContainerParseError> {
        self.pos += 1; // consume '('
        self.skip_ws();
        let name = match self.token() {
            Some(Token::Ident(name)) => name.clone(),
            _ => return Err(self.error("expected a container feature name")),
        };
        self.pos += 1;
        self.skip_ws();
        let value = if matches!(self.token(), Some(Token::Colon)) {
            self.pos += 1;
            self.skip_ws();
            Some(self.parse_value()?)
        } else {
            None
        };
        self.skip_ws();
        if !matches!(self.token(), Some(Token::RParen)) {
            return Err(self.error("expected ')' to close container feature"));
        }
        self.pos += 1;
        Ok(ContainerFeature { name, value })
    }

    fn parse_value(&mut self) -> Result<ContainerValue, ContainerParseError> {
        let token = self
            .token()
            .cloned()
            .ok_or_else(|| self.error("expected a container feature value"))?;
        let value = match token {
            Token::Dimension {
                value, repr, unit, ..
            } => ContainerValue::Dimension { value, repr, unit },
            Token::Number { value, repr, .. } => ContainerValue::Number { value, repr },
            Token::Percentage { value, repr, .. } => ContainerValue::Dimension {
                value,
                repr,
                unit: "%".to_string(),
            },
            Token::Ident(name) => ContainerValue::Ident(name),
            _ => return Err(self.error("unsupported container feature value")),
        };
        self.pos += 1;
        self.skip_ws();
        Ok(value)
    }
}

// ---- serialization -------------------------------------------------------

impl ContainerCondition {
    /// Canonical CSS serialization of the parsed prelude.
    pub fn to_css(&self) -> String {
        match (&self.name, &self.query) {
            (Some(name), Some(query)) => format!("{} {}", serialize_ident(name), query.to_css()),
            (Some(name), None) => serialize_ident(name),
            (None, Some(query)) => query.to_css(),
            (None, None) => String::new(),
        }
    }
}

impl ContainerQuery {
    /// Canonical CSS serialization of this condition.
    pub fn to_css(&self) -> String {
        match self {
            ContainerQuery::Feature(feature) => feature.to_css(),
            ContainerQuery::Not(query) => format!("not {}", query.to_css()),
            ContainerQuery::And(left, right) => format!("{} and {}", left.to_css(), right.to_css()),
            ContainerQuery::Or(left, right) => format!("{} or {}", left.to_css(), right.to_css()),
            ContainerQuery::Nested(query) => format!("({})", query.to_css()),
        }
    }
}

impl ContainerFeature {
    /// Canonical CSS serialization of this feature test.
    pub fn to_css(&self) -> String {
        match &self.value {
            Some(value) => format!("({}: {})", serialize_ident(&self.name), value.to_css()),
            None => format!("({})", serialize_ident(&self.name)),
        }
    }
}

impl ContainerValue {
    /// Canonical CSS serialization of this feature value.
    pub fn to_css(&self) -> String {
        match self {
            ContainerValue::Dimension { repr, unit, .. } => format!("{}{}", repr, unit),
            ContainerValue::Number { repr, .. } => repr.clone(),
            ContainerValue::Ident(name) => serialize_ident(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(src: &str) -> ContainerCondition {
        parse_container_condition_from_str(src).unwrap_or_else(|e| panic!("parse {:?}: {}", src, e))
    }

    fn fixed(src: &str) {
        let first = cond(src);
        let rendered = first.to_css();
        assert_eq!(
            rendered, src,
            "serialization changed {:?} -> {:?}",
            src, rendered
        );
        let second = cond(&rendered);
        assert_eq!(first, second, "AST fixed point failed for {:?}", src);
        assert_eq!(rendered, second.to_css());
    }

    #[test]
    fn empty_prelude_has_no_name_and_no_query() {
        assert_eq!(
            cond(""),
            ContainerCondition {
                name: None,
                query: None
            }
        );
    }

    #[test]
    fn named_and_unnamed_preludes() {
        fixed("(min-width: 40em)");
        fixed("sidebar (min-width: 40em)");
        fixed("sidebar");
        assert_eq!(
            cond("sidebar (min-width: 40em)").name.as_deref(),
            Some("sidebar")
        );
        assert!(cond("sidebar (min-width: 40em)").query.is_some());
        assert_eq!(cond("(min-width: 40em)").name, None);
    }

    #[test]
    fn not_and_and_or_precedence() {
        fixed("not (min-width: 40em)");
        fixed("(min-width: 40em) and (max-width: 60em)");
        fixed("(min-width: 40em) or (max-width: 60em)");
        let c = cond("(a: 1) or (b: 2) and (c: 3)");
        match c.query.unwrap() {
            ContainerQuery::Or(_, right) => assert!(matches!(*right, ContainerQuery::And(_, _))),
            other => panic!("expected or-condition, got {:?}", other),
        }
    }

    #[test]
    fn boolean_feature_and_nested_condition() {
        fixed("(width)");
        fixed("((min-width: 40em) and (orientation: horizontal))");
        assert!(matches!(
            cond("((min-width: 40em))").query.unwrap(),
            ContainerQuery::Nested(_)
        ));
    }

    #[test]
    fn values_keep_verbatim_representations() {
        fixed("(min-width: 0800.50px)");
        fixed("(min-width: 50%)");
        fixed("(min-width: 2)");
        fixed("(orientation: horizontal)");
    }

    #[test]
    fn malformed_preludes_are_rejected() {
        assert!(parse_container_condition_from_str("sidebar extra tokens").is_err());
        assert!(parse_container_condition_from_str("(min-width 40em)").is_err());
        assert!(parse_container_condition_from_str("(min-width: )").is_err());
        assert!(parse_container_condition_from_str("(min-width: 40em").is_err());
        assert!(parse_container_condition_from_str("not").is_err());
        assert!(parse_container_condition_from_str("(min-width: 40em) and").is_err());
    }
}
