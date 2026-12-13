//! Media query AST and parser for the documented GUDEA subset.
//!
//! This module turns the *prelude* of an `@media` rule into a structured
//! [`MediaQueryList`] AST. It deliberately does **not** evaluate conditions —
//! evaluation belongs to the style engine (`gudea-engine::media`), which has
//! the viewport context. The original prelude is still kept verbatim by
//! [`crate::stylesheet::AtRule`], so stylesheet serialization stays a
//! fixed point regardless of what this parser understands.
//!
//! # Supported grammar (documented subset)
//!
//! ```text
//! query-list   = query ( ',' query )*
//! query        = [ 'not' | 'only' ] [ media-type ] [ 'and' condition ]*
//! media-type   = 'all' | 'screen' | 'print' | <ident>
//! condition    = feature | range
//! feature      = '(' <ident> [ ':' value ] ')'
//! range        = '(' <ident> cmp value [ cmp value ] ')'
//!              | '(' value cmp <ident> [ cmp value ] ')'
//! cmp          = '<' | '<=' | '>' | '>='          (adjacent, no space after < or >)
//! value        = <dimension> | <number> | <percentage> | <ident>
//! ```
//!
//! Feature *names* are not validated here (any ident is accepted); only the
//! engine interprets the supported names (`min-width`, `max-width`,
//! `min-height`, `max-height`, `orientation`, `min-resolution`,
//! `max-resolution`). A feature without a value is a boolean-context feature
//! and evaluates to `false` in the engine (documented: no device-capability
//! model). `calc()` and other functional values are rejected.
//!
//! Anything that does not fit the grammar produces a [`MediaParseError`] with
//! a byte offset; the caller records it as a normal [`crate::ParseError`] and
//! the affected `@media` rule carries `media: None`, which the engine treats
//! as "does not match" (never as "matches everything").
//!
//! # Non-goals
//!
//! No `@supports` here (see [`crate::supports`]), no container queries,
//! no `or`/`not` *conditions* (only the
//! legacy `not`/`only` query modifiers), no `layer`, no `calc()`, no full
//! CSS Media Queries Level 4/5 feature set. Range syntax supports only the
//! simple single- or double-bound forms above (no `or`, no parentheses in
//! the value).

use crate::token::{serialize_ident, SpannedToken, Token};

/// A parse error in a media query prelude, with a byte offset into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaParseError {
    pub position: usize,
    pub message: String,
}

impl std::fmt::Display for MediaParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "media query error at byte {}: {}",
            self.position, self.message
        )
    }
}

/// A comma-separated list of media queries (the `@media` prelude).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaQueryList {
    pub queries: Vec<MediaQuery>,
}

/// One media query: optional modifier, optional media type, optional condition.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaQuery {
    pub modifier: Option<MediaModifier>,
    pub media_type: Option<MediaType>,
    pub condition: Option<MediaCondition>,
}

/// Legacy query modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaModifier {
    /// `not` inverts the whole query.
    Not,
    /// `only` is accepted for legacy reasons and has no effect in GUDEA.
    Only,
}

/// A media type. Unknown identifiers are preserved for round-tripping and
/// evaluate to `false` in the engine (documented).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaType {
    All,
    Screen,
    Print,
    Unknown(String),
}

/// A media condition. Only `and` is supported in this subset.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCondition {
    Feature(MediaFeature),
    Range(MediaRangeFeature),
    And(Box<MediaCondition>, Box<MediaCondition>),
}

/// A range comparison operator: `<`, `<=`, `>` or `>=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaComparison {
    Lt,
    Le,
    Gt,
    Ge,
}

impl MediaComparison {
    /// Canonical CSS spelling.
    pub fn to_css(self) -> &'static str {
        match self {
            MediaComparison::Lt => "<",
            MediaComparison::Le => "<=",
            MediaComparison::Gt => ">",
            MediaComparison::Ge => ">=",
        }
    }
}

/// A media feature expressed with range syntax, at least one bound present:
/// `(width >= 600px)`, `(600px <= width)` or `(400px <= width <= 800px)`.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaRangeFeature {
    pub name: String,
    /// `value op name` (e.g. `400px <=` in `(400px <= width <= 800px)`).
    pub left: Option<(MediaValue, MediaComparison)>,
    /// `name op value` (e.g. `<= 800px` in the same example).
    pub right: Option<(MediaComparison, MediaValue)>,
}

/// A media feature expression: `(name)` or `(name: value)`.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaFeature {
    pub name: String,
    /// `None` means boolean context, e.g. `(color)`.
    pub value: Option<MediaValue>,
}

/// A feature value. The numeric `repr` is kept so serialization is exact.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaValue {
    /// A number with a unit, e.g. `800px` or `2dppx` (also used for `%`).
    Dimension {
        value: f64,
        repr: String,
        unit: String,
    },
    /// A unitless number, e.g. `(min-resolution: 2)`.
    Number { value: f64, repr: String },
    /// An identifier, e.g. `portrait`.
    Ident(String),
}

// ---- parsing -------------------------------------------------------------

/// Parse a media query list from tokenizer output.
pub fn parse_media_query_list(tokens: &[SpannedToken]) -> Result<MediaQueryList, MediaParseError> {
    let mut p = MediaParser { tokens, pos: 0 };
    p.skip_ws();
    let mut queries = Vec::new();
    if p.peek().is_none() {
        // An empty prelude is the query `all` (CSS semantics).
        return Ok(MediaQueryList { queries });
    }
    loop {
        p.skip_ws();
        queries.push(p.parse_query()?);
        p.skip_ws();
        match p.peek() {
            None => break,
            Some(t) if matches!(t.token, Token::Comma) => {
                p.pos += 1;
                p.skip_ws();
                if p.peek().is_none() {
                    return Err(p.error("expected a media query after ','"));
                }
            }
            Some(_) => return Err(p.error("expected ',' between media queries")),
        }
    }
    Ok(MediaQueryList { queries })
}

/// Convenience: parse a media query list from source text.
pub fn parse_media_query_list_from_str(input: &str) -> Result<MediaQueryList, MediaParseError> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    parse_media_query_list(&r.tokens)
}

/// Maximum number of `and`-joined feature terms in one media query
/// (`screen and (a) and (b) …`).
///
/// A media query's condition chain is stored as a left-nested binary AST, so
/// its depth equals the number of terms. `@media` preludes are otherwise
/// parsed iteratively, but an unbounded chain would still make `Drop` and
/// [`MediaQueryList::to_css`] recurse without bound — a stack overflow on
/// input that the parser accepts. At the cap the prelude is rejected with a
/// [`MediaParseError`]; the stylesheet parser records it and keeps the
/// at-rule with a raw prelude, so error recovery is unchanged.
pub const MAX_MEDIA_CONDITION_TERMS: usize = 256;

struct MediaParser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
}

impl<'a> MediaParser<'a> {
    fn peek(&self) -> Option<&SpannedToken> {
        self.tokens.get(self.pos)
    }

    fn pos(&self) -> usize {
        self.peek()
            .map(|t| t.start)
            .or_else(|| self.tokens.last().map(|t| t.end))
            .unwrap_or(0)
    }

    fn error(&self, message: impl Into<String>) -> MediaParseError {
        MediaParseError {
            position: self.pos(),
            message: message.into(),
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek().map(|t| &t.token), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    fn eat_ident(&mut self, word: &str) -> bool {
        match self.peek().map(|t| &t.token) {
            Some(Token::Ident(name)) if name.eq_ignore_ascii_case(word) => {
                self.pos += 1;
                true
            }
            _ => false,
        }
    }

    fn parse_query(&mut self) -> Result<MediaQuery, MediaParseError> {
        self.skip_ws();
        let modifier = if self.eat_ident("not") {
            Some(MediaModifier::Not)
        } else if self.eat_ident("only") {
            Some(MediaModifier::Only)
        } else {
            None
        };
        self.skip_ws();

        // A media type is an ident that is not the `and` keyword. A feature
        // starts with `(` and implies the `all` type.
        let media_type = match self.peek().map(|t| &t.token) {
            Some(Token::Ident(name)) if !name.eq_ignore_ascii_case("and") => {
                let name = name.clone();
                self.pos += 1;
                self.skip_ws();
                Some(match name.to_ascii_lowercase().as_str() {
                    "all" => MediaType::All,
                    "screen" => MediaType::Screen,
                    "print" => MediaType::Print,
                    _ => MediaType::Unknown(name),
                })
            }
            _ => None,
        };

        let mut condition: Option<MediaCondition> = None;
        // With no media type a query may start directly with a feature, e.g.
        // `(min-width: 800px)`. With a type, features must be joined by `and`.
        self.skip_ws();
        if media_type.is_none() && matches!(self.peek().map(|t| &t.token), Some(Token::LParen)) {
            condition = Some(self.parse_feature_condition()?);
        }
        // Count the operands of the `and` chain, not the `and` keywords: a
        // query with the media type plus `n` features has `n + 1` terms.
        let mut terms = 1usize;
        loop {
            self.skip_ws();
            if !self.eat_ident("and") {
                break;
            }
            terms += 1;
            if terms > MAX_MEDIA_CONDITION_TERMS {
                return Err(self.error(format!(
                    "media query has more than {MAX_MEDIA_CONDITION_TERMS} 'and' terms"
                )));
            }
            self.skip_ws();
            if !matches!(self.peek().map(|t| &t.token), Some(Token::LParen)) {
                return Err(self.error("expected '(' after 'and'"));
            }
            let next = self.parse_feature_condition()?;
            condition = Some(match condition {
                None => next,
                Some(prev) => MediaCondition::And(Box::new(prev), Box::new(next)),
            });
        }
        Ok(MediaQuery {
            modifier,
            media_type,
            condition,
        })
    }

    /// `(min-width: 800px)`, `(color)` or range forms such as
    /// `(width >= 700px)` / `(400px <= width <= 800px)`.
    fn parse_feature_condition(&mut self) -> Result<MediaCondition, MediaParseError> {
        // Current token is `(`.
        let open = self.pos();
        self.pos += 1;
        self.skip_ws();
        match self.peek().map(|t| t.token.clone()) {
            Some(Token::Ident(name)) => {
                self.pos += 1;
                self.skip_ws();
                if self.at_comparison() {
                    let op = self.parse_comparison()?;
                    self.skip_ws();
                    let value = self.parse_value()?;
                    self.expect_rparen()?;
                    return Ok(MediaCondition::Range(MediaRangeFeature {
                        name,
                        left: None,
                        right: Some((op, value)),
                    }));
                }
                let value = if matches!(self.peek().map(|t| &t.token), Some(Token::Colon)) {
                    self.pos += 1;
                    self.skip_ws();
                    Some(self.parse_value()?)
                } else {
                    None
                };
                self.expect_rparen()?;
                Ok(MediaCondition::Feature(MediaFeature { name, value }))
            }
            Some(Token::Dimension { .. } | Token::Number { .. } | Token::Percentage { .. }) => {
                let first = self.parse_value()?;
                let first_op = self.parse_comparison()?;
                self.skip_ws();
                let name = match self.peek().map(|t| &t.token) {
                    Some(Token::Ident(name)) => name.clone(),
                    _ => {
                        self.pos = open;
                        return Err(self.error("expected a media feature name"));
                    }
                };
                self.pos += 1;
                self.skip_ws();
                let mut right = None;
                if self.at_comparison() {
                    let second_op = self.parse_comparison()?;
                    self.skip_ws();
                    let second = self.parse_value()?;
                    // MQ4: both comparators must point the same way
                    // (`400px < width < 800px` or `800px > width > 400px`).
                    let ascending = matches!(first_op, MediaComparison::Lt | MediaComparison::Le);
                    let second_ascending =
                        matches!(second_op, MediaComparison::Lt | MediaComparison::Le);
                    if ascending != second_ascending {
                        self.pos = open;
                        return Err(self.error("inconsistent range comparison directions"));
                    }
                    right = Some((second_op, second));
                }
                self.expect_rparen()?;
                Ok(MediaCondition::Range(MediaRangeFeature {
                    name,
                    left: Some((first, first_op)),
                    right,
                }))
            }
            _ => {
                self.pos = open;
                Err(self.error("expected a media feature name"))
            }
        }
    }

    fn at_comparison(&self) -> bool {
        matches!(
            self.peek().map(|t| &t.token),
            Some(Token::Delim('<')) | Some(Token::Delim('>'))
        )
    }

    /// Parse `<`, `<=`, `>` or `>=`. `=` must be immediately adjacent to the
    /// angle bracket (`< =` is an error).
    fn parse_comparison(&mut self) -> Result<MediaComparison, MediaParseError> {
        let (base, end) = match self.peek() {
            Some(t) => match t.token {
                Token::Delim('<') => (MediaComparison::Lt, t.end),
                Token::Delim('>') => (MediaComparison::Gt, t.end),
                _ => return Err(self.error("expected a range comparison operator")),
            },
            None => return Err(self.error("expected a range comparison operator")),
        };
        self.pos += 1;
        if let Some(t) = self.peek() {
            if matches!(t.token, Token::Delim('=')) && t.start == end {
                self.pos += 1;
                return Ok(match base {
                    MediaComparison::Lt => MediaComparison::Le,
                    _ => MediaComparison::Ge,
                });
            }
        }
        Ok(base)
    }

    fn expect_rparen(&mut self) -> Result<(), MediaParseError> {
        self.skip_ws();
        if !matches!(self.peek().map(|t| &t.token), Some(Token::RParen)) {
            return Err(self.error("expected ')' to close media feature"));
        }
        self.pos += 1;
        Ok(())
    }

    fn parse_value(&mut self) -> Result<MediaValue, MediaParseError> {
        let t = match self.peek() {
            Some(t) => t.clone(),
            None => return Err(self.error("expected a media feature value")),
        };
        let value = match t.token {
            Token::Dimension {
                value, repr, unit, ..
            } => MediaValue::Dimension { value, repr, unit },
            Token::Number { value, repr, .. } => MediaValue::Number { value, repr },
            Token::Percentage { value, repr, .. } => MediaValue::Dimension {
                value,
                repr,
                unit: "%".to_string(),
            },
            Token::Ident(name) => MediaValue::Ident(name),
            _ => return Err(self.error("unsupported media feature value")),
        };
        self.pos += 1;
        self.skip_ws();
        Ok(value)
    }
}

// ---- serialization -------------------------------------------------------

impl MediaQueryList {
    /// Canonical CSS serialization of the parsed AST.
    pub fn to_css(&self) -> String {
        self.queries
            .iter()
            .map(MediaQuery::to_css)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl MediaQuery {
    /// Canonical CSS serialization of one query.
    pub fn to_css(&self) -> String {
        let mut s = String::new();
        if let Some(m) = self.modifier {
            s.push_str(match m {
                MediaModifier::Not => "not ",
                MediaModifier::Only => "only ",
            });
        }
        match &self.media_type {
            Some(t) => s.push_str(&t.to_css()),
            None => {
                if self.condition.is_none() {
                    s.push_str("all");
                }
            }
        }
        if let Some(cond) = &self.condition {
            if self.media_type.is_some() {
                s.push_str(" and ");
            }
            s.push_str(&cond.to_css());
        }
        s
    }
}

impl MediaType {
    /// Canonical CSS serialization of a media type.
    pub fn to_css(&self) -> String {
        match self {
            MediaType::All => "all".to_string(),
            MediaType::Screen => "screen".to_string(),
            MediaType::Print => "print".to_string(),
            MediaType::Unknown(name) => serialize_ident(name),
        }
    }
}

impl MediaCondition {
    /// Canonical CSS serialization of a condition.
    pub fn to_css(&self) -> String {
        match self {
            MediaCondition::Feature(f) => f.to_css(),
            MediaCondition::Range(r) => r.to_css(),
            MediaCondition::And(a, b) => {
                format!("{} and {}", a.to_css(), b.to_css())
            }
        }
    }
}

impl MediaRangeFeature {
    /// Canonical CSS serialization: `(name op value)`, `(value op name)` or
    /// `(value op name op value)`.
    pub fn to_css(&self) -> String {
        match (&self.left, &self.right) {
            (Some((value, op)), Some((op2, value2))) => format!(
                "({} {} {} {} {})",
                value.to_css(),
                op.to_css(),
                self.name,
                op2.to_css(),
                value2.to_css()
            ),
            (Some((value, op)), None) => {
                format!("({} {} {})", value.to_css(), op.to_css(), self.name)
            }
            (None, Some((op, value))) => {
                format!("({} {} {})", self.name, op.to_css(), value.to_css())
            }
            (None, None) => format!("({})", self.name),
        }
    }
}

impl MediaFeature {
    /// Canonical CSS serialization of a feature.
    pub fn to_css(&self) -> String {
        match &self.value {
            Some(v) => format!("({}: {})", self.name, v.to_css()),
            None => format!("({})", self.name),
        }
    }
}

impl MediaValue {
    /// Canonical CSS serialization of a feature value.
    pub fn to_css(&self) -> String {
        match self {
            MediaValue::Dimension { repr, unit, .. } => format!("{}{}", repr, unit),
            MediaValue::Number { repr, .. } => repr.clone(),
            MediaValue::Ident(name) => name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_serialize_all_shapes() {
        for src in [
            "all",
            "screen",
            "print",
            "not screen",
            "only print",
            "(min-width: 800px)",
            "screen and (min-width: 800px)",
            "screen and (min-width: 800px) and (orientation: portrait)",
            "screen, print",
            "(color)",
            "(min-resolution: 2dppx)",
            "(min-resolution: 2)",
            "(width >= 700px)",
            "(width > 700px)",
            "(600px <= width)",
            "(400px <= width <= 800px)",
            "(800px > width > 400px)",
            "screen and (width <= 500px)",
            "",
        ] {
            let list = parse_media_query_list_from_str(src).unwrap();
            let rendered = list.to_css();
            let again = parse_media_query_list_from_str(&rendered).unwrap();
            assert_eq!(
                list, again,
                "AST fixed point failed for {:?} -> {:?}",
                src, rendered
            );
            assert_eq!(rendered, again.to_css());
        }
    }

    #[test]
    fn invalid_query_reports_error() {
        assert!(parse_media_query_list_from_str("screen and").is_err());
        assert!(parse_media_query_list_from_str("screen, ").is_err());
        assert!(parse_media_query_list_from_str("(min-width calc(1px))").is_err());
        assert!(parse_media_query_list_from_str("screen (min-width: 1px)").is_err());
    }

    #[test]
    fn invalid_range_syntax_reports_error() {
        for src in [
            "(width >=)",
            "(width => 700px)",
            "(width > = 700px)",
            "(400px <= width >= 700px)",
            "(400px <= 700px)",
            "(width >= 700px <= 400px)",
        ] {
            assert!(
                parse_media_query_list_from_str(src).is_err(),
                "expected an error for {src:?}"
            );
        }
    }

    #[test]
    fn range_forms_keep_their_shape() {
        let list = parse_media_query_list_from_str("(400px <= width <= 800px)").unwrap();
        let MediaCondition::Range(range) = &list.queries[0].condition.as_ref().unwrap() else {
            panic!("expected a range condition");
        };
        assert_eq!(range.name, "width");
        assert_eq!(
            range.left.as_ref().map(|(_, op)| *op),
            Some(MediaComparison::Le)
        );
        assert_eq!(
            range.right.as_ref().map(|(op, _)| *op),
            Some(MediaComparison::Le)
        );
    }
}
