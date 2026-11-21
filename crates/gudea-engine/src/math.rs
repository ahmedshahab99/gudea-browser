//! First-party evaluator for the CSS `calc()` / `min()` / `max()` /
//! `clamp()` subset, producing computed [`SizeValue`]s.
//!
//! # Why this module exists (documented fallback)
//!
//! `gudea-css` may grow a structured math AST. This engine deliberately does
//! **not** depend on that AST: the style pipeline needs a small, `Copy`,
//! basis-resolving, unit-checking evaluator, and the `gudea-css` AST (when
//! present) is a *structural* parser that explicitly performs no type
//! checking and no evaluation. To keep the engine stage self-contained and
//! deterministic, this module parses the real `gudea-css` token stream
//! directly into a compact `Copy` AST ([`MathExpr`]) and evaluates it here.
//! If a stable structured AST lands later, [`MathExpr::parse_tokens`] is the
//! single seam that would be replaced — nothing else in the engine changes.
//!
//! # Supported grammar
//!
//! ```text
//! expr    = sum
//! sum     = product ( ('+' | '-') product )*
//! product = atom ( ('*' | '/') atom )*
//! atom    = number | dimension | percentage
//!         | '(' sum ')'
//!         | 'calc(' sum ')' | 'min(' sum (',' sum)+ ')'
//!         | 'max(' sum (',' sum)+ ')' | 'clamp(' sum ',' sum ',' sum ')'
//!         | ('+'|'-') atom          /* unary */
//! ```
//!
//! Only `px`, `em`, `rem` dimensions are supported; any other unit is a
//! deterministic [`MathError::UnsupportedUnit`] (never guessed). Functions
//! may be nested arbitrarily up to [`MAX_MATH_NODES`] nodes.
//!
//! # Type and division rules
//!
//! Values carry one of four dimensions: `<number>`, `<length>`,
//! `<percentage>`, or `<length-percentage>`.
//!
//! - `+` / `-`: operands must have the *same* dimension, except that a
//!   `<length>` and a `<percentage>` may be mixed, yielding a
//!   `<length-percentage>`. Mixing a `<number>` with a length or percentage
//!   is a [`MathError::TypeMismatch`].
//! - `*`: at most one operand may be non-number; a `<number>` scales the
//!   other operand. `<length> * <length>` etc. are type errors.
//! - `/`: the divisor **must** be a non-zero `<number>`. Dividing by a
//!   length, a percentage or zero is a deterministic error
//!   ([`MathError::DivisionByNonNumber`] / [`MathError::DivisionByZero`]).
//! - `min()` / `max()` / `clamp()`: all arguments share a compatible
//!   dimension (numbers only with numbers; lengths and percentages may mix).
//!   Comparing a `<length-percentage>` (or a length against a percentage)
//!   needs a [`MathBasis`] size for the active [`MathAxis`]; without one the
//!   evaluation fails with [`MathError::NeedsBasis`].
//!
//! # Final conversion to [`SizeValue`]
//!
//! - `<number>`: only unitless `0` is a valid length
//!   ([`MathError::NotALength`] otherwise).
//! - `<length>` → `SizeValue::Px`; `<percentage>` → `SizeValue::Percent`
//!   (preserved for layout, as elsewhere in this crate).
//! - `<length-percentage>`: resolved to pixels using the basis size for the
//!   active axis (`inline_size` for widths/columns, `block_size` for
//!   heights/rows). Without a basis this fails deterministically
//!   ([`MathError::NeedsBasis`]); the cascade then falls through to the
//!   property's initial value.
//!
//! Non-finite results are rejected ([`MathError::NonFinite`]). All failures
//! are deterministic: the same expression and basis always give the same
//! result or the same error.

use gudea_css::{Token, Tokenizer};

use crate::style::SizeValue;

/// Maximum number of AST nodes in one expression (keeps [`MathExpr`] `Copy`).
pub const MAX_MATH_NODES: usize = 48;

/// A dimension token unit understood by the evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathUnit {
    Px,
    Em,
    Rem,
    /// A unit outside the documented subset (e.g. `vw`, `pt`).
    Other,
}

/// Deterministic failure modes of parsing/evaluating a math expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MathError {
    /// Token stream is not a valid expression in the documented grammar.
    Syntax,
    /// The expression needs more than [`MAX_MATH_NODES`] nodes.
    TooComplex,
    /// A dimension other than `px`/`em`/`rem` was used.
    UnsupportedUnit(String),
    /// Incompatible dimensions were combined (e.g. `1px + 2`).
    TypeMismatch,
    /// Division by a length/percentage instead of a number.
    DivisionByNonNumber,
    /// Division by a number that is zero.
    DivisionByZero,
    /// Resolving a percentage needs a basis size that was not supplied.
    NeedsBasis,
    /// A non-zero unitless number cannot be used as a size.
    NotALength,
    /// An operation produced `NaN` or an infinity.
    NonFinite,
}

impl std::fmt::Display for MathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MathError::Syntax => write!(f, "invalid math expression"),
            MathError::TooComplex => write!(f, "math expression exceeds {} nodes", MAX_MATH_NODES),
            MathError::UnsupportedUnit(u) => write!(f, "unsupported math unit '{}'", u),
            MathError::TypeMismatch => write!(f, "incompatible dimensions in math expression"),
            MathError::DivisionByNonNumber => write!(f, "math division requires a number divisor"),
            MathError::DivisionByZero => write!(f, "math division by zero"),
            MathError::NeedsBasis => write!(f, "percentage resolution needs a container basis"),
            MathError::NotALength => write!(f, "non-zero unitless number is not a length"),
            MathError::NonFinite => write!(f, "math expression produced a non-finite value"),
        }
    }
}

impl std::error::Error for MathError {}

/// Which containing-block size a percentage resolves against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathAxis {
    /// Container width (e.g. `width`, horizontal margins, columns).
    Inline,
    /// Container height (e.g. `height`, vertical margins, rows).
    Block,
}

/// Basis supplied by the caller for unit resolution.
///
/// `font_size` / `root_font` are always supplied by the style engine;
/// `inline_size` / `block_size` are the containing-block dimensions, which
/// are optional (the style stage intentionally keeps pure percentages for
/// layout to resolve later).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathBasis {
    pub font_size: f32,
    pub root_font: f32,
    pub inline_size: Option<f32>,
    pub block_size: Option<f32>,
}

impl Default for MathBasis {
    fn default() -> Self {
        MathBasis {
            font_size: 16.0,
            root_font: 16.0,
            inline_size: None,
            block_size: None,
        }
    }
}

impl MathBasis {
    pub const fn new(
        font_size: f32,
        root_font: f32,
        inline_size: Option<f32>,
        block_size: Option<f32>,
    ) -> Self {
        MathBasis {
            font_size,
            root_font,
            inline_size,
            block_size,
        }
    }

    /// The basis size for an axis (used to resolve percentages).
    pub fn size_for(self, axis: MathAxis) -> Option<f32> {
        match axis {
            MathAxis::Inline => self.inline_size,
            MathAxis::Block => self.block_size,
        }
    }
}

// ---------------------------------------------------------------------------
// Compact, Copy AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Node {
    Number(f32),
    Dim(f32, MathUnit),
    Percent(f32),
    Add(u8, u8),
    Sub(u8, u8),
    Mul(u8, u8),
    Div(u8, u8),
    Neg(u8),
    Min(u8, u8),
    Max(u8, u8),
    Clamp(u8, u8, u8),
}

/// A parsed, `Copy` math expression. Evaluate it with [`MathExpr::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathExpr {
    nodes: [Node; MAX_MATH_NODES],
    len: u8,
    root: u8,
}

struct Builder {
    nodes: [Node; MAX_MATH_NODES],
    len: u8,
}

impl Builder {
    fn new() -> Self {
        Builder {
            nodes: [Node::Number(0.0); MAX_MATH_NODES],
            len: 0,
        }
    }

    fn push(&mut self, node: Node) -> Result<u8, MathError> {
        if self.len as usize >= MAX_MATH_NODES {
            return Err(MathError::TooComplex);
        }
        let i = self.len;
        self.nodes[i as usize] = node;
        self.len += 1;
        Ok(i)
    }

    fn finish(self, root: u8) -> MathExpr {
        MathExpr {
            nodes: self.nodes,
            len: self.len,
            root,
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing over real gudea-css tokens
// ---------------------------------------------------------------------------

struct Cursor<'a> {
    toks: &'a [Token],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) {
        self.pos += 1;
    }
}

impl MathExpr {
    /// Parse a raw declaration value. All tokens must form one expression.
    pub fn parse(raw: &str) -> Result<Self, MathError> {
        let r = Tokenizer::tokenize(raw);
        if !r.errors.is_empty() {
            return Err(MathError::Syntax);
        }
        let toks: Vec<Token> = r
            .tokens
            .into_iter()
            .map(|t| t.token)
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect();
        Self::parse_all(&toks)
    }

    /// Parse one expression from the front of a token slice; returns the
    /// expression and the number of tokens consumed.
    pub fn parse_tokens(toks: &[Token]) -> Result<(Self, usize), MathError> {
        let mut c = Cursor { toks, pos: 0 };
        let mut b = Builder::new();
        let root = parse_sum(&mut c, &mut b)?;
        Ok((b.finish(root), c.pos))
    }

    /// Parse a single expression that must consume the whole token slice.
    pub fn parse_all(toks: &[Token]) -> Result<Self, MathError> {
        let (expr, used) = Self::parse_tokens(toks)?;
        if used != toks.len() {
            return Err(MathError::Syntax);
        }
        Ok(expr)
    }
}

fn parse_sum(c: &mut Cursor<'_>, b: &mut Builder) -> Result<u8, MathError> {
    let mut left = parse_product(c, b)?;
    loop {
        let is_add = match c.peek() {
            Some(Token::Delim('+')) => true,
            Some(Token::Delim('-')) => false,
            _ => break,
        };
        c.bump();
        let right = parse_product(c, b)?;
        left = b.push(if is_add {
            Node::Add(left, right)
        } else {
            Node::Sub(left, right)
        })?;
    }
    Ok(left)
}

fn parse_product(c: &mut Cursor<'_>, b: &mut Builder) -> Result<u8, MathError> {
    let mut left = parse_atom(c, b)?;
    loop {
        let is_mul = match c.peek() {
            Some(Token::Delim('*')) => true,
            Some(Token::Delim('/')) => false,
            _ => break,
        };
        c.bump();
        let right = parse_atom(c, b)?;
        left = b.push(if is_mul {
            Node::Mul(left, right)
        } else {
            Node::Div(left, right)
        })?;
    }
    Ok(left)
}

fn parse_atom(c: &mut Cursor<'_>, b: &mut Builder) -> Result<u8, MathError> {
    match c.peek() {
        Some(Token::Number { value, .. }) => {
            let v = *value as f32;
            c.bump();
            b.push(Node::Number(v))
        }
        Some(Token::Dimension { value, unit, .. }) => {
            let v = *value as f32;
            let unit = match unit.to_ascii_lowercase().as_str() {
                "px" => MathUnit::Px,
                "em" => MathUnit::Em,
                "rem" => MathUnit::Rem,
                _ => MathUnit::Other,
            };
            c.bump();
            b.push(Node::Dim(v, unit))
        }
        Some(Token::Percentage { value, .. }) => {
            let v = *value as f32;
            c.bump();
            b.push(Node::Percent(v))
        }
        Some(Token::Delim('-')) => {
            c.bump();
            let inner = parse_atom(c, b)?;
            b.push(Node::Neg(inner))
        }
        Some(Token::Delim('+')) => {
            c.bump();
            parse_atom(c, b)
        }
        Some(Token::LParen) => {
            c.bump();
            let inner = parse_sum(c, b)?;
            if !matches!(c.peek(), Some(Token::RParen)) {
                return Err(MathError::Syntax);
            }
            c.bump();
            Ok(inner)
        }
        Some(Token::Function(name)) => {
            let lower = name.to_ascii_lowercase();
            c.bump(); // the function token includes its '('
            match lower.as_str() {
                "calc" => {
                    let inner = parse_sum(c, b)?;
                    if !matches!(c.peek(), Some(Token::RParen)) {
                        return Err(MathError::Syntax);
                    }
                    c.bump();
                    Ok(inner)
                }
                "min" | "max" => {
                    let mut args = vec![parse_sum(c, b)?];
                    while matches!(c.peek(), Some(Token::Comma)) {
                        c.bump();
                        args.push(parse_sum(c, b)?);
                    }
                    if args.len() < 2 {
                        return Err(MathError::Syntax);
                    }
                    if !matches!(c.peek(), Some(Token::RParen)) {
                        return Err(MathError::Syntax);
                    }
                    c.bump();
                    // Fold n-ary min/max into a left-associated binary chain.
                    let mut acc = args[0];
                    for &arg in &args[1..] {
                        acc = b.push(if lower == "min" {
                            Node::Min(acc, arg)
                        } else {
                            Node::Max(acc, arg)
                        })?;
                    }
                    Ok(acc)
                }
                "clamp" => {
                    let lo = parse_sum(c, b)?;
                    if !matches!(c.peek(), Some(Token::Comma)) {
                        return Err(MathError::Syntax);
                    }
                    c.bump();
                    let val = parse_sum(c, b)?;
                    if !matches!(c.peek(), Some(Token::Comma)) {
                        return Err(MathError::Syntax);
                    }
                    c.bump();
                    let hi = parse_sum(c, b)?;
                    if !matches!(c.peek(), Some(Token::RParen)) {
                        return Err(MathError::Syntax);
                    }
                    c.bump();
                    b.push(Node::Clamp(lo, val, hi))
                }
                _ => Err(MathError::Syntax),
            }
        }
        _ => Err(MathError::Syntax),
    }
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dim {
    Number,
    Length,
    Percent,
    LengthPercent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Val {
    dim: Dim,
    /// unitless value / px value / percent units / px part of a mix.
    value: f32,
    /// percent part of a `<length-percentage>`.
    percent: f32,
}

impl Val {
    fn number(v: f32) -> Self {
        Val {
            dim: Dim::Number,
            value: v,
            percent: 0.0,
        }
    }
    fn length(v: f32) -> Self {
        Val {
            dim: Dim::Length,
            value: v,
            percent: 0.0,
        }
    }
    fn percent(v: f32) -> Self {
        Val {
            dim: Dim::Percent,
            value: v,
            percent: 0.0,
        }
    }

    /// Split into `(px, percent-units)`; numbers are not splittable.
    fn parts(self) -> (f32, f32) {
        match self.dim {
            Dim::Number => (self.value, 0.0),
            Dim::Length => (self.value, 0.0),
            Dim::Percent => (0.0, self.value),
            Dim::LengthPercent => (self.value, self.percent),
        }
    }

    fn mixed(self, value: f32, percent: f32) -> Self {
        Val {
            dim: Dim::LengthPercent,
            value,
            percent,
        }
    }

    /// Resolve a value to pixels given the basis size for `axis`.
    fn px(self, basis: MathBasis, axis: MathAxis) -> Result<f32, MathError> {
        match self.dim {
            Dim::Number | Dim::Length => Ok(self.value),
            Dim::Percent => basis
                .size_for(axis)
                .map(|b| self.value / 100.0 * b)
                .ok_or(MathError::NeedsBasis),
            Dim::LengthPercent => basis
                .size_for(axis)
                .map(|b| self.value + self.percent / 100.0 * b)
                .ok_or(MathError::NeedsBasis),
        }
    }
}

fn finite(v: f32) -> Result<f32, MathError> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(MathError::NonFinite)
    }
}

impl MathExpr {
    /// Evaluate this expression into a computed [`SizeValue`].
    pub fn evaluate(self, basis: MathBasis, axis: MathAxis) -> Result<SizeValue, MathError> {
        let v = self.eval_node(self.root, basis, axis)?;
        match v.dim {
            Dim::Number => {
                finite(v.value)?;
                if v.value == 0.0 {
                    Ok(SizeValue::Px(0.0))
                } else {
                    Err(MathError::NotALength)
                }
            }
            Dim::Length => Ok(SizeValue::Px(finite(v.value)?)),
            Dim::Percent => Ok(SizeValue::Percent(finite(v.value)?)),
            Dim::LengthPercent => Ok(SizeValue::Px(finite(v.px(basis, axis)?)?)),
        }
    }

    fn eval_node(self, i: u8, basis: MathBasis, axis: MathAxis) -> Result<Val, MathError> {
        match self.nodes[i as usize] {
            Node::Number(v) => Ok(Val::number(finite(v)?)),
            Node::Dim(v, unit) => {
                let v = finite(v)?;
                Ok(Val::length(match unit {
                    MathUnit::Px => v,
                    MathUnit::Em => finite(v * basis.font_size)?,
                    MathUnit::Rem => finite(v * basis.root_font)?,
                    MathUnit::Other => {
                        return Err(MathError::UnsupportedUnit("non-px/em/rem".into()))
                    }
                }))
            }
            Node::Percent(v) => Ok(Val::percent(finite(v)?)),
            Node::Neg(a) => {
                let a = self.eval_node(a, basis, axis)?;
                Ok(match a.dim {
                    Dim::Number => Val::number(finite(-a.value)?),
                    Dim::Length => Val::length(finite(-a.value)?),
                    Dim::Percent => Val::percent(finite(-a.value)?),
                    Dim::LengthPercent => a.mixed(finite(-a.value)?, finite(-a.percent)?),
                })
            }
            Node::Add(a, b) => self.add_sub(a, b, true, basis, axis),
            Node::Sub(a, b) => self.add_sub(a, b, false, basis, axis),
            Node::Mul(a, b) => {
                let a = self.eval_node(a, basis, axis)?;
                let b = self.eval_node(b, basis, axis)?;
                self.mul(a, b)
            }
            Node::Div(a, b) => {
                let a = self.eval_node(a, basis, axis)?;
                let b = self.eval_node(b, basis, axis)?;
                self.div(a, b)
            }
            Node::Min(a, b) | Node::Max(a, b) => {
                let a = self.eval_node(a, basis, axis)?;
                let b = self.eval_node(b, basis, axis)?;
                let dim = common_dim(a.dim, b.dim)?;
                let (ka, kb) = compare_keys(a, b, dim, basis, axis)?;
                let chosen = if matches!(self.nodes[i as usize], Node::Min(_, _)) {
                    if ka <= kb {
                        a
                    } else {
                        b
                    }
                } else if ka >= kb {
                    a
                } else {
                    b
                };
                Ok(chosen.with_dim(dim))
            }
            Node::Clamp(lo, val, hi) => {
                let lo = self.eval_node(lo, basis, axis)?;
                let val = self.eval_node(val, basis, axis)?;
                let hi = self.eval_node(hi, basis, axis)?;
                let dim = common_dim(common_dim(lo.dim, val.dim)?, hi.dim)?;
                let (klo, kval, khi) = (
                    compare_key(lo, dim, basis, axis)?,
                    compare_key(val, dim, basis, axis)?,
                    compare_key(hi, dim, basis, axis)?,
                );
                // CSS: clamp(MIN, VAL, MAX) = max(MIN, min(VAL, MAX)).
                let out = if kval < klo {
                    lo
                } else if kval > khi {
                    hi
                } else {
                    val
                };
                Ok(out.with_dim(dim))
            }
        }
    }

    fn add_sub(
        self,
        ai: u8,
        bi: u8,
        add: bool,
        basis: MathBasis,
        axis: MathAxis,
    ) -> Result<Val, MathError> {
        let a = self.eval_node(ai, basis, axis)?;
        let b = self.eval_node(bi, basis, axis)?;
        let dim = common_dim(a.dim, b.dim)?;
        let sign = if add { 1.0 } else { -1.0 };
        Ok(match dim {
            Dim::Number => Val::number(finite(a.value + sign * b.value)?),
            Dim::Length => Val::length(finite(a.value + sign * b.value)?),
            Dim::Percent => Val::percent(finite(a.value + sign * b.value)?),
            Dim::LengthPercent => {
                let (al, ap) = a.parts();
                let (bl, bp) = b.parts();
                a.mixed(finite(al + sign * bl)?, finite(ap + sign * bp)?)
            }
        })
    }

    fn mul(self, a: Val, b: Val) -> Result<Val, MathError> {
        Ok(match (a.dim, b.dim) {
            (Dim::Number, Dim::Number) => Val::number(finite(a.value * b.value)?),
            (Dim::Number, _) => scale(b, a.value)?,
            (_, Dim::Number) => scale(a, b.value)?,
            _ => return Err(MathError::TypeMismatch),
        })
    }

    fn div(self, a: Val, b: Val) -> Result<Val, MathError> {
        if b.dim != Dim::Number {
            return Err(MathError::DivisionByNonNumber);
        }
        if b.value == 0.0 || !b.value.is_finite() {
            return Err(MathError::DivisionByZero);
        }
        Ok(match a.dim {
            Dim::Number => Val::number(finite(a.value / b.value)?),
            _ => scale(a, 1.0 / b.value)?,
        })
    }
}

impl Val {
    fn with_dim(self, dim: Dim) -> Self {
        if self.dim == dim {
            return self;
        }
        // Only invoked when `common_dim` says the types are compatible.
        let (px, pct) = self.parts();
        Val {
            dim,
            value: px,
            percent: pct,
        }
    }
}

fn scale(v: Val, k: f32) -> Result<Val, MathError> {
    Ok(match v.dim {
        Dim::Number => Val::number(finite(v.value * k)?),
        Dim::Length => Val::length(finite(v.value * k)?),
        Dim::Percent => Val::percent(finite(v.value * k)?),
        Dim::LengthPercent => v.mixed(finite(v.value * k)?, finite(v.percent * k)?),
    })
}

/// Result dimension of combining `a` and `b` with `+`/`-`/min/max/clamp.
fn common_dim(a: Dim, b: Dim) -> Result<Dim, MathError> {
    use Dim::*;
    Ok(match (a, b) {
        (Number, Number) => Number,
        (Number, _) | (_, Number) => return Err(MathError::TypeMismatch),
        (Length, Length) => Length,
        (Percent, Percent) => Percent,
        (Length, Percent) | (Percent, Length) | (LengthPercent, _) | (_, LengthPercent) => {
            LengthPercent
        }
    })
}

/// A comparable key for min/max/clamp. Mixed types need a basis size.
fn compare_key(v: Val, dim: Dim, basis: MathBasis, axis: MathAxis) -> Result<f32, MathError> {
    if dim == Dim::LengthPercent || v.dim == Dim::LengthPercent {
        return v.px(basis, axis);
    }
    if dim == Dim::Percent && v.dim == Dim::Percent {
        // Percent-only comparisons compare percentage units directly.
        return Ok(v.value);
    }
    if dim == Dim::Length && v.dim == Dim::Length {
        return Ok(v.value);
    }
    // A length compared against a percentage: common_dim made it
    // LengthPercent, handled above.
    v.px(basis, axis)
}

fn compare_keys(
    a: Val,
    b: Val,
    dim: Dim,
    basis: MathBasis,
    axis: MathAxis,
) -> Result<(f32, f32), MathError> {
    Ok((
        compare_key(a, dim, basis, axis)?,
        compare_key(b, dim, basis, axis)?,
    ))
}

/// Convenience: parse and evaluate a raw value in one call.
pub fn eval_math(raw: &str, basis: MathBasis, axis: MathAxis) -> Result<SizeValue, MathError> {
    MathExpr::parse(raw)?.evaluate(basis, axis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(inline: Option<f32>) -> MathBasis {
        MathBasis::new(16.0, 20.0, inline, inline)
    }

    fn px(raw: &str, basis: MathBasis) -> f32 {
        match eval_math(raw, basis, MathAxis::Inline).unwrap() {
            SizeValue::Px(v) => v,
            other => panic!("expected Px for {:?}, got {:?}", raw, other),
        }
    }

    #[test]
    fn simple_sum_and_precedence() {
        assert_eq!(px("calc(10px + 5px)", b(None)), 15.0);
        assert_eq!(px("calc(10px - 5px)", b(None)), 5.0);
        assert_eq!(px("calc(2px * 3 + 4px)", b(None)), 10.0);
        assert_eq!(px("calc(10px / 2)", b(None)), 5.0);
    }

    #[test]
    fn em_and_rem_resolve_from_basis() {
        assert_eq!(px("calc(2em + 1rem)", b(None)), 2.0 * 16.0 + 20.0);
        assert_eq!(px("1.5em", b(None)), 24.0);
    }

    #[test]
    fn pure_percentage_is_preserved() {
        assert_eq!(
            eval_math("calc(50% + 25%)", b(None), MathAxis::Inline),
            Ok(SizeValue::Percent(75.0))
        );
        assert_eq!(
            eval_math("min(50%, 80%)", b(None), MathAxis::Inline),
            Ok(SizeValue::Percent(50.0))
        );
    }

    #[test]
    fn mixed_length_percentage_needs_basis() {
        assert_eq!(
            eval_math("calc(100% - 10px)", b(None), MathAxis::Inline),
            Err(MathError::NeedsBasis)
        );
        assert_eq!(
            eval_math("calc(100% - 10px)", b(Some(200.0)), MathAxis::Inline),
            Ok(SizeValue::Px(190.0))
        );
    }

    #[test]
    fn axis_selects_basis() {
        let basis = MathBasis::new(16.0, 16.0, Some(200.0), Some(100.0));
        assert_eq!(
            eval_math("50%", basis, MathAxis::Inline),
            Ok(SizeValue::Percent(50.0))
        );
        assert_eq!(
            eval_math("calc(50% + 0px)", basis, MathAxis::Inline),
            Ok(SizeValue::Px(100.0))
        );
        assert_eq!(
            eval_math("calc(50% + 0px)", basis, MathAxis::Block),
            Ok(SizeValue::Px(50.0))
        );
    }

    #[test]
    fn min_max_clamp_lengths() {
        assert_eq!(px("min(10px, 4px)", b(None)), 4.0);
        assert_eq!(px("max(10px, 4px, 7px)", b(None)), 10.0);
        assert_eq!(px("clamp(5px, 20px, 10px)", b(None)), 10.0);
        assert_eq!(px("clamp(5px, 2px, 10px)", b(None)), 5.0);
        assert_eq!(px("clamp(5px, 8px, 10px)", b(None)), 8.0);
    }

    #[test]
    fn nested_functions() {
        assert_eq!(px("calc(min(10px, 4px) * 2)", b(None)), 8.0);
        assert_eq!(px("max(1px, min(2px, 3px))", b(None)), 2.0);
        assert_eq!(px("calc((2px + 3px) * 2)", b(None)), 10.0);
    }

    #[test]
    fn unitless_zero_is_a_length_nonzero_is_not() {
        assert_eq!(px("0", b(None)), 0.0);
        assert_eq!(px("calc(0px + 2px)", b(None)), 2.0);
        // Numbers cannot be added to lengths (CSS type rules).
        assert_eq!(
            eval_math("calc(0 + 2px)", b(None), MathAxis::Inline),
            Err(MathError::TypeMismatch)
        );
        assert_eq!(
            eval_math("calc(2 + 3)", b(None), MathAxis::Inline),
            Err(MathError::NotALength)
        );
    }

    #[test]
    fn type_mismatch_is_deterministic() {
        assert_eq!(
            eval_math("calc(1px + 2)", b(None), MathAxis::Inline),
            Err(MathError::TypeMismatch)
        );
        assert_eq!(
            eval_math("calc(2px * 3px)", b(None), MathAxis::Inline),
            Err(MathError::TypeMismatch)
        );
        assert_eq!(
            eval_math("min(1px, 2)", b(None), MathAxis::Inline),
            Err(MathError::TypeMismatch)
        );
    }

    #[test]
    fn division_rules() {
        assert_eq!(
            eval_math("calc(10px / 0)", b(None), MathAxis::Inline),
            Err(MathError::DivisionByZero)
        );
        assert_eq!(
            eval_math("calc(10px / 2px)", b(None), MathAxis::Inline),
            Err(MathError::DivisionByNonNumber)
        );
        assert_eq!(
            eval_math("calc(10px / 50%)", b(None), MathAxis::Inline),
            Err(MathError::DivisionByNonNumber)
        );
        assert_eq!(px("calc(10px / 2 * 3)", b(None)), 15.0);
    }

    #[test]
    fn unsupported_units_are_errors() {
        assert!(matches!(
            eval_math("10vw", b(None), MathAxis::Inline),
            Err(MathError::UnsupportedUnit(_))
        ));
        assert!(matches!(
            eval_math("calc(1pt + 2px)", b(None), MathAxis::Inline),
            Err(MathError::UnsupportedUnit(_))
        ));
    }

    #[test]
    fn syntax_errors_are_deterministic() {
        assert_eq!(
            eval_math("not-a-number", b(None), MathAxis::Inline),
            Err(MathError::Syntax)
        );
        assert_eq!(
            eval_math("calc(10px +)", b(None), MathAxis::Inline),
            Err(MathError::Syntax)
        );
        assert_eq!(
            eval_math("min(1px)", b(None), MathAxis::Inline),
            Err(MathError::Syntax)
        );
        assert_eq!(
            eval_math("calc(sin(1px))", b(None), MathAxis::Inline),
            Err(MathError::Syntax)
        );
    }

    #[test]
    fn token_parser_reports_consumed_length() {
        let toks: Vec<Token> = Tokenizer::tokenize("calc(1px + 2px) 5px")
            .tokens
            .into_iter()
            .map(|t| t.token)
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect();
        let (expr, used) = MathExpr::parse_tokens(&toks).unwrap();
        assert_eq!(used, toks.len() - 1);
        assert_eq!(
            expr.evaluate(b(None), MathAxis::Inline),
            Ok(SizeValue::Px(3.0))
        );
    }
}
