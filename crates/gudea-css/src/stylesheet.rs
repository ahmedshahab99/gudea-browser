//! Stylesheet AST and CSS serialization.
//!
//! The AST stores at-rule preludes and blocks that are not rule lists
//! (e.g. `@font-face` bodies) as **verbatim raw text** slices of the source,
//! and declaration values likewise keep their verbatim raw text. This makes
//! `parse -> to_css -> parse -> to_css` an exact fixed point while never
//! inventing semantics GUDEA does not implement.
//!
//! [`Stylesheet::to_css`] always produces valid CSS that re-parses to the
//! same AST (the fixed-point property is tested).
//!
//! # Coverage and status
//!
//! - `Stylesheet` / `Rule` / `QualifiedRule` / `AtRule` / `Declaration`
//!   AST — **Implemented and tested**.
//! - `to_css()` serialization with parse→serialize→parse→serialize fixed
//!   point — **Implemented and tested**.
//! - Nested rule lists in `@media` / `@supports` / `@container` blocks —
//!   **Implemented and tested**.
//! - Structured [`MediaQueryList`] on `@media` at-rules and
//!   [`crate::supports::SupportsCondition`] on `@supports` at-rules (raw
//!   prelude retained for serialization) — **Implemented and tested**.
//! - Structured [`crate::math::MathExpr`] on declarations whose value starts
//!   with `calc()`/`min()`/`max()`/`clamp()` (raw value retained for
//!   serialization) — **Implemented and tested**.
//! - `@import` / `@charset` / `@namespace` stored as at-rules with raw
//!   preludes — **Implemented and tested** (preludes are not interpreted).
//! - Custom property values preserved verbatim (raw source text) —
//!   **Implemented and tested**.
//! - `!important` detection (flagged and stripped from the raw value) —
//!   **Implemented and tested**.
//!
//! NOT in this milestone (documented, not faked):
//! - Cascade and computed-style resolution — **Planned**.
//! - Inheritance — **Planned**.
//! - Media-query condition *evaluation* happens in `gudea-engine`; the AST is
//!   parsed here — **Implemented there**.
//! - Supports condition evaluation happens in `gudea-engine`; the AST is
//!   parsed here — **Implemented there**. Container conditions — **Planned**.
//! - Animations / transitions — **Planned**.
//! - Flex / grid / math / any property *value semantics*: declaration values
//!   are stored as raw text only; [`crate::grid`] and [`crate::math`] parse
//!   documented subsets into additive structured helpers only.
//! - Selector matching against a DOM — **Planned**.

use crate::media::MediaQueryList;
use crate::selector::SelectorList;
use crate::supports::SupportsCondition;
use crate::token::{serialize_ident, Token};

/// A parsed stylesheet: an ordered list of rules.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stylesheet {
    /// Top-level rules in source order.
    pub rules: Vec<Rule>,
}

/// A top-level or nested rule.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// A qualified rule: selector prelude + declaration block.
    Qualified(QualifiedRule),
    /// An at-rule.
    At(AtRule),
}

/// A qualified rule (`selector { declarations }`).
#[derive(Debug, Clone, PartialEq)]
pub struct QualifiedRule {
    /// Parsed selector list.
    pub selector_list: SelectorList,
    /// Declarations of the block, in source order (invalid ones dropped
    /// during parsing and recorded as errors).
    pub declarations: Vec<Declaration>,
}

/// An at-rule (`@name prelude;` or `@name prelude { block }`).
#[derive(Debug, Clone, PartialEq)]
pub struct AtRule {
    /// Name without the `@` (unescaped, case preserved).
    pub name: String,
    /// Verbatim source text of the prelude (whitespace-trimmed at token
    /// boundaries); empty when the prelude has no tokens.
    pub prelude: String,
    /// Structured media query AST, present only for `@media` rules whose
    /// prelude parsed successfully. `None` on a malformed prelude (a parse
    /// error is recorded) means "do not apply" to the engine; it is never
    /// treated as "matches all". Serialization always uses `prelude`, so
    /// adding this field does not affect the fixed point.
    pub media: Option<MediaQueryList>,
    /// Structured `@supports` condition AST, present only for `@supports`
    /// rules whose prelude parsed successfully. `None` for every other
    /// at-rule and on a malformed prelude (a parse error is recorded); it is
    /// never treated as "always true". Serialization always uses `prelude`,
    /// so adding this field does not affect the fixed point.
    pub supports: Option<SupportsCondition>,
    /// The block, if any.
    pub block: AtRuleBlock,
}

/// The block of an at-rule.
#[derive(Debug, Clone, PartialEq)]
pub enum AtRuleBlock {
    /// No block (the at-rule ended with `;` or EOF).
    None,
    /// A nested rule list — used for `@media`, `@supports`, `@container`.
    Rules(Vec<Rule>),
    /// Verbatim raw source text of the block, including the braces
    /// (used for at-rules whose bodies are not rule lists, e.g. `@font-face`).
    Raw(String),
}

/// A single declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Property name (unescaped, case preserved).
    pub name: String,
    /// Verbatim source text of the value (whitespace-trimmed at token
    /// boundaries, `!important` removed). Custom property values are
    /// preserved exactly; other values are too (no value parsing happens
    /// in this milestone).
    pub value_raw: String,
    /// The value as component-value tokens (whitespace tokens included).
    pub value: Vec<Token>,
    /// Structured math expression when the value starts with `calc()`,
    /// `min()`, `max()` or `clamp()` (see [`crate::math`]). `None` for all
    /// other values, or when a math-function value is malformed (a parse
    /// error is recorded in that case). Purely additive: serialization
    /// always uses `value_raw`, never this field.
    pub math: Option<crate::math::MathExpr>,
    /// `!important` flag.
    pub important: bool,
    /// True when the name starts with `--`.
    pub is_custom_property: bool,
}

impl Stylesheet {
    /// Serialize this stylesheet to CSS text.
    ///
    /// Property: `parse(to_css(parse(s).stylesheet))` equals
    /// `parse(s).stylesheet` for everything this parser accepts, and
    /// `to_css` of both parses is byte-identical.
    pub fn to_css(&self) -> String {
        let mut out = String::new();
        for (i, rule) in self.rules.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&rule.to_css());
        }
        out
    }
}

impl Rule {
    /// Serialize this rule to CSS text.
    pub fn to_css(&self) -> String {
        match self {
            Rule::Qualified(q) => q.to_css(),
            Rule::At(a) => a.to_css(),
        }
    }
}

impl QualifiedRule {
    /// Serialize `selectors { decl; decl }`.
    pub fn to_css(&self) -> String {
        let mut s = self.selector_list.to_css();
        s.push_str(" {");
        if self.declarations.is_empty() {
            s.push_str(" }");
        } else {
            let decls: Vec<String> = self.declarations.iter().map(|d| d.to_css()).collect();
            s.push(' ');
            s.push_str(&decls.join("; "));
            s.push_str(" }");
        }
        s
    }
}

impl AtRule {
    /// Serialize `@name prelude;` or `@name prelude { ... }`.
    pub fn to_css(&self) -> String {
        let mut s = String::from("@");
        s.push_str(&serialize_ident(&self.name));
        if !self.prelude.is_empty() {
            s.push(' ');
            s.push_str(&self.prelude);
        }
        match &self.block {
            AtRuleBlock::None => {
                s.push(';');
            }
            AtRuleBlock::Rules(rules) => {
                if rules.is_empty() {
                    s.push_str(" { }");
                } else {
                    let parts: Vec<String> = rules.iter().map(|r| r.to_css()).collect();
                    s.push_str(" { ");
                    s.push_str(&parts.join(" "));
                    s.push_str(" }");
                }
            }
            AtRuleBlock::Raw(text) => {
                s.push(' ');
                s.push_str(text);
            }
        }
        s
    }
}

impl Declaration {
    /// Serialize `name: value` with optional `!important`.
    pub fn to_css(&self) -> String {
        let name = serialize_ident(&self.name);
        if self.value_raw.is_empty() {
            if self.important {
                return format!("{}: !important", name);
            }
            return format!("{}: ", name);
        }
        let mut s = format!("{}: {}", name, self.value_raw);
        if self.important {
            s.push_str(" !important");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_stylesheet_serializes_to_empty_string() {
        assert_eq!(Stylesheet::default().to_css(), "");
    }

    #[test]
    fn declaration_serialization() {
        let d = Declaration {
            name: "color".into(),
            value_raw: "red".into(),
            value: vec![Token::Ident("red".into())],
            math: None,
            important: true,
            is_custom_property: false,
        };
        assert_eq!(d.to_css(), "color: red !important");
        let c = Declaration {
            name: "--x".into(),
            value_raw: "a/*keep*/b".into(),
            value: vec![],
            math: None,
            important: false,
            is_custom_property: true,
        };
        assert_eq!(c.to_css(), "--x: a/*keep*/b");
    }
}
