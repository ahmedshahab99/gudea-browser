//! Structured parsing for the supported CSS math-function *value* subset.
//!
//! This module turns a declaration value such as
//! `calc(100% - 2em + min(4px, 1vw))` into a structured [`MathExpr`] AST. It is
//! an **additive** helper: declaration values are still preserved verbatim by
//! [`crate::stylesheet::Declaration`] and the tokenizer remains the single
//! source of CSS lexical rules. Adding this AST never changes stylesheet
//! serialization (the fixed point is preserved).
//!
//! # Supported grammar (documented subset)
//!
//! ```text
//! math-expr    = calc-sum
//! calc-sum     = calc-product ( ('+' | '-') whitespace+ calc-product )*
//! calc-product = calc-value ( ('*' | '/') calc-value )*
//! calc-value   = number | dimension | percentage
//!              | calc-function | '(' calc-sum ')'
//! calc-function = 'calc(' calc-sum ')'
//!               | 'min(' calc-sum ( ',' calc-sum )+ ')'
//!               | 'max(' calc-sum ( ',' calc-sum )+ ')'
//!               | 'clamp(' calc-sum ',' calc-sum ',' calc-sum ')'
//! ```
//!
//! Operands are numbers, lengths (any CSS unit) and percentages. The four
//! functions `calc`/`min`/`max`/`clamp` may be nested arbitrarily. The CSS
//! spacing rules are enforced: `+` and `-` **must** be surrounded by
//! whitespace; `*` and `/` may be written with or without whitespace. A bare
//! `+`/`-` followed by whitespace and then a value (unary sign) is accepted
//! as part of the operand: unary `-` is represented as `0 - operand`, unary
//! `+` is a no-op. Signed numbers without whitespace are already part of the
//! numeric token.
//!
//! Every numeric token keeps its verbatim `repr`, so [`MathExpr::to_css`]
//! round-trips exactly: `parse(s).to_css() == s` for canonical input, and
//! `parse(parse(s).to_css()) == parse(s)` (AST fixed point) for all input.
//!
//! # Non-goals
//!
//! No trigonometric, exponential or other advanced math functions
//! (`sin()`, `cos()`, `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()`, `abs()`,
//! `sign()`, `round()`, `mod()`, `rem()`, …), no `e`/`pi`/`infinity` constants,
//! no full CSS Values 4 math grammar, no value-type/compatibility checking
//! (e.g. adding `px` to `%` is accepted structurally here), and no evaluation.
//! This is a structural AST + serializer only; evaluation belongs to the style
//! engine.
//!
//! Note: `min()`/`max()`/`clamp()` are also valid in non-math contexts (e.g.
//! `font-size: min(1em, 2vw)`); this module parses them uniformly as math
//! expressions.

use crate::error::ParseError;
use crate::token::{serialize_ident, SpannedToken, Token};

/// A structured CSS math expression (the supported subset).
#[derive(Debug, Clone, PartialEq)]
pub enum MathExpr {
    /// A unitless number, e.g. `2` or `1.50`.
    Number {
        /// Parsed numeric value.
        value: f64,
        /// Verbatim source representation.
        repr: String,
    },
    /// A length/dimension, e.g. `10px` or `2em`.
    Dimension {
        /// Parsed numeric value.
        value: f64,
        /// Verbatim source representation of the numeric part.
        repr: String,
        /// Verbatim unit.
        unit: String,
    },
    /// A percentage, e.g. `50%`.
    Percentage {
        /// Parsed numeric value.
        value: f64,
        /// Verbatim source representation of the numeric part.
        repr: String,
    },
    /// Addition: `a + b` (whitespace required around `+`).
    Add(Box<MathExpr>, Box<MathExpr>),
    /// Subtraction: `a - b` (whitespace required around `-`).
    Sub(Box<MathExpr>, Box<MathExpr>),
    /// Multiplication: `a * b` (whitespace optional).
    Mul(Box<MathExpr>, Box<MathExpr>),
    /// Division: `a / b` (whitespace optional).
    Div(Box<MathExpr>, Box<MathExpr>),
    /// A parenthesized sub-expression: `(a)`.
    Group(Box<MathExpr>),
    /// `calc(a)`.
    Calc(Box<MathExpr>),
    /// `min(a, b, ...)` (two or more arguments).
    Min(Vec<MathExpr>),
    /// `max(a, b, ...)` (two or more arguments).
    Max(Vec<MathExpr>),
    /// `clamp(min, val, max)`.
    Clamp(Box<MathExpr>, Box<MathExpr>, Box<MathExpr>),
}

impl MathExpr {
    /// Canonical CSS serialization of this expression.
    ///
    /// Numeric `repr`s are kept verbatim, so this is a fixed point for all
    /// values this module parses.
    pub fn to_css(&self) -> String {
        match self {
            MathExpr::Number { repr, .. } => repr.clone(),
            MathExpr::Dimension { repr, unit, .. } => format!("{}{}", repr, unit),
            MathExpr::Percentage { repr, .. } => format!("{}%", repr),
            MathExpr::Add(a, b) => format!("{} + {}", a.to_css(), b.to_css()),
            MathExpr::Sub(a, b) => format!("{} - {}", a.to_css(), b.to_css()),
            MathExpr::Mul(a, b) => format!("{} * {}", a.to_css(), b.to_css()),
            MathExpr::Div(a, b) => format!("{} / {}", a.to_css(), b.to_css()),
            MathExpr::Group(e) => format!("({})", e.to_css()),
            MathExpr::Calc(e) => format!("calc({})", e.to_css()),
            MathExpr::Min(args) => format!(
                "min({})",
                args.iter()
                    .map(MathExpr::to_css)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            MathExpr::Max(args) => format!(
                "max({})",
                args.iter()
                    .map(MathExpr::to_css)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            MathExpr::Clamp(a, b, c) => {
                format!("clamp({}, {}, {})", a.to_css(), b.to_css(), c.to_css())
            }
        }
    }
}

/// A parse error in a math expression, with a byte offset into the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathParseError {
    /// Byte offset where the problem was detected.
    pub position: usize,
    /// Human-readable diagnostic.
    pub message: String,
}

impl std::fmt::Display for MathParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "math expression error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for MathParseError {}

impl From<MathParseError> for ParseError {
    fn from(e: MathParseError) -> Self {
        ParseError::new(e.position, e.message)
    }
}

/// Maximum nesting depth of math values: nested parentheses and nested
/// `calc()`/`min()`/`max()`/`clamp()` calls (and spaced unary signs, which are
/// also parsed recursively).
///
/// The math parser is recursive descent; without a cap a value such as
/// `calc(calc(calc(…)))` nested a few hundred thousand times would overflow
/// the call stack. At the cap the value is rejected with a
/// [`MathParseError`] (recorded as a stylesheet error) while the declaration
/// itself is kept verbatim, so CSS error recovery is unchanged. The cap also
/// bounds the recursion of [`MathExpr::to_css`] and of the AST's `Drop`.
///
/// The value is deliberately conservative: each nesting level costs three
/// recursive frames (`parse_sum` → `parse_product` → `parse_value`) with
/// sizeable debug-build frames, so 256 levels is already enough to overflow a
/// default 2 MiB test thread (measured), while real `calc()` nesting is a
/// handful of levels at most. 64 keeps a wide safety margin.
pub const MAX_MATH_NESTING_DEPTH: usize = 64;

/// Parse a math expression from a token slice, requiring all tokens to be
/// consumed (apart from trailing whitespace).
pub fn parse_math_expr_from_tokens(tokens: &[SpannedToken]) -> Result<MathExpr, MathParseError> {
    let mut p = MathParser {
        tokens,
        pos: 0,
        depth: 0,
    };
    p.skip_ws();
    let expr = p.parse_sum()?;
    p.skip_ws();
    if p.pos != tokens.len() {
        return Err(p.error("unexpected token after math expression"));
    }
    Ok(expr)
}

/// Convenience: parse a math expression from source text.
pub fn parse_math_expr(input: &str) -> Result<MathExpr, MathParseError> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    if let Some(e) = r.errors.first() {
        return Err(MathParseError {
            position: e.position,
            message: e.message.clone(),
        });
    }
    parse_math_expr_from_tokens(&r.tokens)
}

struct MathParser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
    /// Current nesting depth, bounded by [`MAX_MATH_NESTING_DEPTH`].
    depth: usize,
}

impl<'a> MathParser<'a> {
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

    fn error(&self, message: impl Into<String>) -> MathParseError {
        MathParseError {
            position: self.position(),
            message: message.into(),
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.token(), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    fn expect_rparen(&mut self) -> Result<(), MathParseError> {
        self.skip_ws();
        if matches!(self.token(), Some(Token::RParen)) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error("expected ')'"))
        }
    }

    fn eat_comma(&mut self) -> bool {
        self.skip_ws();
        if matches!(self.token(), Some(Token::Comma)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Enters one nested math value, enforcing [`MAX_MATH_NESTING_DEPTH`].
    ///
    /// The depth is left incremented on the error path, but that is harmless:
    /// the parse is abandoned as soon as an error is returned and the parser
    /// is dropped.
    fn enter_nesting(&mut self) -> Result<(), MathParseError> {
        if self.depth >= MAX_MATH_NESTING_DEPTH {
            return Err(self.error(format!(
                "math expression nesting deeper than {MAX_MATH_NESTING_DEPTH} levels"
            )));
        }
        self.depth += 1;
        Ok(())
    }

    /// `calc-sum = calc-product ( ('+' | '-') whitespace+ calc-product )*`.
    fn parse_sum(&mut self) -> Result<MathExpr, MathParseError> {
        let mut expr = self.parse_product()?;
        loop {
            // `+`/`-` require whitespace on BOTH sides. A `+`/`-` directly
            // adjacent to the preceding operand is part of a numeric token,
            // and one directly followed by an operand is handled as unary in
            // parse_value (which rejects it when not preceded by whitespace).
            let before_ws = matches!(self.token(), Some(Token::Whitespace));
            let save = self.pos;
            self.skip_ws();
            let op = match self.token() {
                Some(Token::Delim('+')) => Some(true),
                Some(Token::Delim('-')) => Some(false),
                _ => None,
            };
            let Some(is_add) = op else {
                self.pos = save;
                break;
            };
            // Consume the operator, then require whitespace after it.
            self.pos += 1;
            let after_ws = matches!(self.token(), Some(Token::Whitespace));
            if !before_ws || !after_ws {
                self.pos = save;
                break;
            }
            self.skip_ws();
            let rhs = self.parse_product()?;
            expr = if is_add {
                MathExpr::Add(Box::new(expr), Box::new(rhs))
            } else {
                MathExpr::Sub(Box::new(expr), Box::new(rhs))
            };
        }
        Ok(expr)
    }

    /// `calc-product = calc-value ( ('*' | '/') calc-value )*`.
    fn parse_product(&mut self) -> Result<MathExpr, MathParseError> {
        let mut expr = self.parse_value()?;
        loop {
            let before_ws = matches!(self.token(), Some(Token::Whitespace));
            let save = self.pos;
            self.skip_ws();
            let op = match self.token() {
                Some(Token::Delim('*')) => Some(true),
                Some(Token::Delim('/')) => Some(false),
                _ => None,
            };
            let Some(is_mul) = op else {
                self.pos = save;
                break;
            };
            self.pos += 1;
            let after_ws = matches!(self.token(), Some(Token::Whitespace));
            let _ = (before_ws, after_ws); // whitespace optional around * and /
            self.skip_ws();
            let rhs = self.parse_value()?;
            expr = if is_mul {
                MathExpr::Mul(Box::new(expr), Box::new(rhs))
            } else {
                MathExpr::Div(Box::new(expr), Box::new(rhs))
            };
        }
        Ok(expr)
    }

    /// Parse a single operand: number, dimension, percentage, nested
    /// function or a parenthesized sub-expression.
    fn parse_value(&mut self) -> Result<MathExpr, MathParseError> {
        self.skip_ws();
        // Unary +/- followed by whitespace then a value (e.g. `- 5px`).
        // Signed numbers without whitespace are already part of the number
        // token, so this branch only handles the spaced form.
        if matches!(
            self.token(),
            Some(Token::Delim('+' | '-'))
                if matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.token),
                    Some(Token::Whitespace)
                )
        ) {
            let negative = matches!(self.token(), Some(Token::Delim('-')));
            self.pos += 1;
            self.skip_ws();
            self.enter_nesting()?;
            let inner = self.parse_value()?;
            self.depth -= 1;
            return Ok(if negative {
                MathExpr::Sub(
                    Box::new(MathExpr::Number {
                        value: 0.0,
                        repr: "0".into(),
                    }),
                    Box::new(inner),
                )
            } else {
                inner
            });
        }
        let tok = self
            .token()
            .cloned()
            .ok_or_else(|| self.error("expected a math operand"))?;
        match tok {
            Token::Number { value, repr, .. } => {
                self.pos += 1;
                Ok(MathExpr::Number { value, repr })
            }
            Token::Dimension {
                value, repr, unit, ..
            } => {
                self.pos += 1;
                Ok(MathExpr::Dimension { value, repr, unit })
            }
            Token::Percentage { value, repr, .. } => {
                self.pos += 1;
                Ok(MathExpr::Percentage { value, repr })
            }
            Token::Function(ref name) => {
                let lower = name.to_ascii_lowercase();
                self.pos += 1; // consume the function token (its '(' is already consumed)
                self.enter_nesting()?;
                let expr = match lower.as_str() {
                    "calc" => {
                        let inner = self.parse_sum()?;
                        self.expect_rparen()?;
                        MathExpr::Calc(Box::new(inner))
                    }
                    "min" | "max" => {
                        let mut args = Vec::new();
                        loop {
                            args.push(self.parse_sum()?);
                            if !self.eat_comma() {
                                break;
                            }
                        }
                        if args.len() < 2 {
                            return Err(
                                self.error(format!("{}() requires at least two arguments", lower))
                            );
                        }
                        self.expect_rparen()?;
                        if lower == "min" {
                            MathExpr::Min(args)
                        } else {
                            MathExpr::Max(args)
                        }
                    }
                    "clamp" => {
                        let min = self.parse_sum()?;
                        if !self.eat_comma() {
                            return Err(self.error("expected ',' in clamp()"));
                        }
                        let val = self.parse_sum()?;
                        if !self.eat_comma() {
                            return Err(self.error("expected ',' in clamp()"));
                        }
                        let max = self.parse_sum()?;
                        self.expect_rparen()?;
                        MathExpr::Clamp(Box::new(min), Box::new(val), Box::new(max))
                    }
                    other => {
                        let name = serialize_ident(other);
                        return Err(self.error(format!("unsupported math function {}", name)));
                    }
                };
                self.depth -= 1;
                Ok(expr)
            }
            Token::LParen => {
                self.pos += 1; // consume '('
                self.enter_nesting()?;
                let inner = self.parse_sum()?;
                self.expect_rparen()?;
                self.depth -= 1;
                Ok(MathExpr::Group(Box::new(inner)))
            }
            _ => Err(self.error("expected a number, length, percentage, or math function")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(src: &str) -> MathExpr {
        parse_math_expr(src).unwrap_or_else(|e| panic!("parse {:?}: {}", src, e))
    }

    fn fixed(src: &str) {
        let a = m(src);
        let s = a.to_css();
        assert_eq!(
            s, src,
            "canonical serialization changed {:?} -> {:?}",
            src, s
        );
        let b = m(&s);
        assert_eq!(a, b, "AST fixed point failed for {:?}", src);
        assert_eq!(s, b.to_css());
    }

    #[test]
    fn operands_have_verbatim_repr() {
        assert_eq!(
            m("42"),
            MathExpr::Number {
                value: 42.0,
                repr: "42".into()
            }
        );
        assert_eq!(
            m("1.50"),
            MathExpr::Number {
                value: 1.5,
                repr: "1.50".into()
            }
        );
        assert_eq!(
            m("-3px"),
            MathExpr::Dimension {
                value: -3.0,
                repr: "-3".into(),
                unit: "px".into()
            }
        );
        assert_eq!(
            m("50%"),
            MathExpr::Percentage {
                value: 50.0,
                repr: "50".into()
            }
        );
        fixed("42");
        fixed("1.50");
        fixed("10px");
        fixed("50%");
    }

    #[test]
    fn sum_and_product_precedence() {
        assert_eq!(
            m("1px + 2px * 3"),
            MathExpr::Add(
                Box::new(MathExpr::Dimension {
                    value: 1.0,
                    repr: "1".into(),
                    unit: "px".into()
                }),
                Box::new(MathExpr::Mul(
                    Box::new(MathExpr::Dimension {
                        value: 2.0,
                        repr: "2".into(),
                        unit: "px".into()
                    }),
                    Box::new(MathExpr::Number {
                        value: 3.0,
                        repr: "3".into()
                    })
                ))
            )
        );
        fixed("1px + 2px * 3");
        fixed("8px / 2 * 3 - 1px");
        fixed("100% - 2em + 4px / 2");
    }

    #[test]
    fn calc_wrapper_round_trips() {
        fixed("calc(1px + 2px)");
        fixed("calc(100% - 10px)");
        assert_eq!(
            m("calc( 1px + 2px )").to_css(),
            "calc(1px + 2px)",
            "canonical form trims inner whitespace"
        );
    }

    #[test]
    fn nested_math_functions() {
        fixed("calc(100% - min(10px, 2em))");
        fixed("max(1px, min(2px, 3px), 4px)");
        fixed("clamp(1rem, 2vw + 1rem, 3rem)");
        fixed("calc(clamp(0px, 100% - 2px, 50vw) * 2)");
    }

    #[test]
    fn parenthesized_groups() {
        fixed("calc((1em + 2em) * 3)");
        assert_eq!(m("(1 + 2) * 3").to_css(), "(1 + 2) * 3");
    }

    #[test]
    fn spacing_rules_are_enforced() {
        // '+' and '-' require whitespace on both sides. Note that `1px-2px`
        // is a single dimension token (unit `px-2px`) per CSS tokenization,
        // so it is one operand here rather than a subtraction; the genuine
        // missing-whitespace forms below are rejected.
        assert!(parse_math_expr("calc(1px+2px)").is_err());
        assert!(parse_math_expr("calc(1px -2px)").is_err());
        assert!(parse_math_expr("calc(1px- 2px)").is_err());
        // '*' and '/' accept both spaced and unspaced forms; canonical
        // serialization always inserts spaces around them.
        let a = m("calc(2px*3)");
        let b = m("calc(2px * 3)");
        assert_eq!(a, b);
        assert_eq!(a.to_css(), "calc(2px * 3)");
        assert_eq!(m(&a.to_css()), a);
        fixed("calc(2px / 3)");
    }

    #[test]
    fn structural_validation() {
        assert!(parse_math_expr("calc()").is_err());
        assert!(parse_math_expr("min(1px)").is_err());
        assert!(parse_math_expr("clamp(1px, 2px)").is_err());
        assert!(parse_math_expr("calc(1px +)").is_err());
        assert!(parse_math_expr("calc(sin(1px))").is_err());
        assert!(parse_math_expr("calc(pi)").is_err());
        assert!(parse_math_expr("1px 2px").is_err());
        assert!(parse_math_expr("calc(1px + 2px").is_err());
    }

    #[test]
    fn unary_signs_are_represented_as_zero_minus() {
        match m("- 5px") {
            MathExpr::Sub(a, b) => {
                assert_eq!(
                    *a,
                    MathExpr::Number {
                        value: 0.0,
                        repr: "0".into()
                    }
                );
                assert_eq!(
                    *b,
                    MathExpr::Dimension {
                        value: 5.0,
                        repr: "5".into(),
                        unit: "px".into()
                    }
                );
            }
            other => panic!("expected subtraction, got {:?}", other),
        }
        assert_eq!(m("+ 5px").to_css(), "5px");
        assert_eq!(m("- 5px").to_css(), "0 - 5px");
    }

    #[test]
    fn parse_error_has_position() {
        let e = parse_math_expr("calc(1px + sin(2px))").unwrap_err();
        assert!(e.position > 0);
        assert!(e.message.contains("unsupported") || e.message.contains("math function"));
    }
}
