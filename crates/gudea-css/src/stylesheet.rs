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
//! - Nested rule lists in `@media` / `@supports` / `@container` / `@layer`
//!   blocks — **Implemented and tested**.
//! - CSS Nesting: declaration blocks carry a structured [`NestedRule`] list
//!   alongside declarations; `&` selectors are kept in the selector AST and
//!   their specificity is computed by
//!   [`crate::selector::SelectorList::specificity_with_parent`] —
//!   **Implemented and tested**.
//! - Structured [`MediaQueryList`] on `@media` at-rules and
//!   [`crate::supports::SupportsCondition`] on `@supports` at-rules (raw
//!   prelude retained for serialization) — **Implemented and tested**.
//! - Structured [`crate::layer::LayerPrelude`] on `@layer` rules and
//!   [`crate::container::ContainerCondition`] on `@container` rules, plus
//!   [`Stylesheet::layer_order`] deriving layer order from source order —
//!   **Implemented and tested**.
//! - Structured [`crate::math::MathExpr`] on declarations whose value starts
//!   with `calc()`/`min()`/`max()`/`clamp()` (raw value retained for
//!   serialization) — **Implemented and tested**.
//! - Structured [`crate::property::PropertyRule`] on `@property` at-rules
//!   (raw prelude/block retained for serialization) — **Implemented and
//!   tested**.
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
//!   parsed here — **Implemented there**. Container conditions and cascade
//!   layer priority are also applied there — **Implemented there**.
//! - Animations / transitions — **Planned**.
//! - Flex / grid / math / any property *value semantics*: declaration values
//!   are stored as raw text only; [`crate::grid`] and [`crate::math`] parse
//!   documented subsets into additive structured helpers only.
//! - Selector matching against a DOM — **Planned**.
//! - Full `:has()` semantics and `@scope` — **Planned**. Cascade layer
//!   priority and container query evaluation are implemented in
//!   `gudea-engine` using the prelude ASTs and [`Stylesheet::layer_order`]
//!   parsed here.

use std::collections::HashSet;

use crate::container::ContainerCondition;
use crate::layer::LayerPrelude;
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
    /// An at-rule. Boxed: `AtRule` is far larger than `QualifiedRule`, and
    /// boxing keeps `Rule` small without changing serialization.
    At(Box<AtRule>),
}

/// A qualified rule (`selector { declarations and nested rules }`).
#[derive(Debug, Clone, PartialEq)]
pub struct QualifiedRule {
    /// Parsed selector list. May contain `&` ([`crate::selector::SimpleSelector::Nesting`]).
    pub selector_list: SelectorList,
    /// Declarations of the block, in source order (invalid ones dropped
    /// during parsing and recorded as errors).
    pub declarations: Vec<Declaration>,
    /// Rules nested inside this style rule (CSS Nesting), in source order.
    /// These are kept structurally — declarations are never mixed into them.
    pub nested_rules: Vec<NestedRule>,
}

/// A rule nested inside a style rule's declaration block.
#[derive(Debug, Clone, PartialEq)]
pub enum NestedRule {
    /// A nested style rule (e.g. `&:hover { … }` or `.child { … }`).
    Style(QualifiedRule),
    /// A nested at-rule (e.g. `@media … { … }`, `@layer …;`). Boxed for the
    /// same reason as [`Rule::At`].
    At(Box<AtRule>),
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
    /// Structured [`LayerPrelude`], present only for `@layer` rules whose
    /// prelude parsed successfully. Serialization always uses `prelude`.
    pub layer: Option<LayerPrelude>,
    /// Structured [`ContainerCondition`], present only for `@container` rules
    /// whose prelude parsed successfully. `None` on a malformed prelude (a
    /// parse error is recorded) must never be treated as "matches all".
    /// Serialization always uses `prelude`.
    pub container: Option<ContainerCondition>,
    /// Structured [`crate::page::PageRule`], present only for `@page` rules
    /// whose `size`/`margin` descriptors were recognized as data. Additive:
    /// serialization always uses `prelude` and `block` verbatim.
    pub page: Option<crate::page::PageRule>,
    /// Structured [`crate::property::PropertyRule`], present only for
    /// `@property` rules whose `syntax`/`inherits`/`initial-value`
    /// descriptors were recognized as data. `None` on a malformed rule (a
    /// parse error is recorded) means "not registered" to the engine.
    /// Serialization always uses `prelude` and `block` verbatim.
    pub property_rule: Option<crate::property::PropertyRule>,
    /// The block, if any.
    pub block: AtRuleBlock,
}

/// The block of an at-rule.
#[derive(Debug, Clone, PartialEq)]
pub enum AtRuleBlock {
    /// No block (the at-rule ended with `;` or EOF).
    None,
    /// A nested rule list — used for `@media`, `@supports`, `@container`,
    /// `@layer`.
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

    /// Layer names in cascade order: the order of first appearance in the
    /// stylesheet, walking top-level rules and every nested rule (in style
    /// rules and at-rule blocks) in source order. Anonymous `@layer { … }`
    /// blocks have no name and are omitted.
    ///
    /// This records layer order as data derived from the parsed AST; it does
    /// not apply any cascade priority.
    pub fn layer_order(&self) -> Vec<String> {
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        collect_layer_rules(&self.rules, &mut order, &mut seen);
        order
    }

    /// Structured `@page` rules in source order (top-level and nested inside
    /// other at-rule blocks), in the same order the stylesheet serializes.
    /// This exposes parsed `size`/`margin` **data**; it does not apply any
    /// cascade or page selection.
    pub fn page_rules(&self) -> Vec<&crate::page::PageRule> {
        let mut out = Vec::new();
        collect_page_rules(&self.rules, &mut out);
        out
    }

    /// Structured `@property` rules in source order (top-level and nested
    /// inside other at-rule blocks or style rules), in the same order the
    /// stylesheet serializes. This exposes registration **data**; applying
    /// it (initial values, inheritance, syntax validation) is the style
    /// engine's job (`gudea-engine`).
    pub fn property_rules(&self) -> Vec<&crate::property::PropertyRule> {
        let mut out = Vec::new();
        collect_property_rules(&self.rules, &mut out);
        out
    }
}

fn collect_page_at<'a>(at: &'a AtRule, out: &mut Vec<&'a crate::page::PageRule>) {
    if at.name.eq_ignore_ascii_case("page") {
        if let Some(p) = &at.page {
            out.push(p);
        }
    }
    if let AtRuleBlock::Rules(rules) = &at.block {
        collect_page_rules(rules, out);
    }
}

fn collect_page_rules<'a>(rules: &'a [Rule], out: &mut Vec<&'a crate::page::PageRule>) {
    for rule in rules {
        match rule {
            Rule::At(at) => collect_page_at(at, out),
            Rule::Qualified(style) => {
                for nested in &style.nested_rules {
                    if let NestedRule::At(at) = nested {
                        collect_page_at(at, out);
                    }
                }
            }
        }
    }
}

fn collect_property_at<'a>(at: &'a AtRule, out: &mut Vec<&'a crate::property::PropertyRule>) {
    if at.name.eq_ignore_ascii_case("property") {
        if let Some(p) = &at.property_rule {
            out.push(p);
        }
    }
    if let AtRuleBlock::Rules(rules) = &at.block {
        collect_property_rules(rules, out);
    }
}

fn collect_property_rules<'a>(rules: &'a [Rule], out: &mut Vec<&'a crate::property::PropertyRule>) {
    for rule in rules {
        match rule {
            Rule::At(at) => collect_property_at(at, out),
            Rule::Qualified(style) => {
                for nested in &style.nested_rules {
                    if let NestedRule::At(at) = nested {
                        collect_property_at(at, out);
                    }
                }
            }
        }
    }
}

fn push_layer_name(
    prelude: &Option<LayerPrelude>,
    order: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let names: &[String] = match prelude {
        Some(LayerPrelude::Statement(names)) => names,
        Some(LayerPrelude::Block(Some(name))) => std::slice::from_ref(name),
        Some(LayerPrelude::Block(None)) | None => return,
    };
    for name in names {
        if seen.insert(name.clone()) {
            order.push(name.clone());
        }
    }
}

fn collect_layer_at(at: &AtRule, order: &mut Vec<String>, seen: &mut HashSet<String>) {
    if at.name.eq_ignore_ascii_case("layer") {
        push_layer_name(&at.layer, order, seen);
    }
    if let AtRuleBlock::Rules(rules) = &at.block {
        collect_layer_rules(rules, order, seen);
    }
}

fn collect_layer_nested(rules: &[NestedRule], order: &mut Vec<String>, seen: &mut HashSet<String>) {
    for rule in rules {
        match rule {
            NestedRule::At(at) => collect_layer_at(at, order, seen),
            NestedRule::Style(style) => collect_layer_nested(&style.nested_rules, order, seen),
        }
    }
}

fn collect_layer_rules(rules: &[Rule], order: &mut Vec<String>, seen: &mut HashSet<String>) {
    for rule in rules {
        match rule {
            Rule::At(at) => collect_layer_at(at, order, seen),
            Rule::Qualified(style) => collect_layer_nested(&style.nested_rules, order, seen),
        }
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
    /// Serialize `selectors { decl; decl nested-rule… }`.
    ///
    /// A `;` is emitted after the declarations when nested rules follow, so
    /// the output always re-parses to the same AST (fixed point).
    pub fn to_css(&self) -> String {
        let mut s = self.selector_list.to_css();
        s.push_str(" {");
        if self.declarations.is_empty() && self.nested_rules.is_empty() {
            s.push_str(" }");
            return s;
        }
        let decls: Vec<String> = self.declarations.iter().map(|d| d.to_css()).collect();
        let mut body = decls.join("; ");
        for (i, rule) in self.nested_rules.iter().enumerate() {
            if i == 0 && !decls.is_empty() {
                // A declaration must be terminated before a nested rule.
                body.push_str("; ");
            } else if i > 0 {
                body.push(' ');
            }
            body.push_str(&rule.to_css());
        }
        s.push(' ');
        s.push_str(&body);
        s.push_str(" }");
        s
    }
}

impl NestedRule {
    /// Serialize this nested rule.
    pub fn to_css(&self) -> String {
        match self {
            NestedRule::Style(rule) => rule.to_css(),
            NestedRule::At(rule) => rule.to_css(),
        }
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

    #[test]
    fn nested_rule_serialization_shape() {
        let rule = QualifiedRule {
            selector_list: crate::selector::parse_selectors("a").unwrap(),
            declarations: vec![Declaration {
                name: "color".into(),
                value_raw: "red".into(),
                value: vec![],
                math: None,
                important: false,
                is_custom_property: false,
            }],
            nested_rules: vec![NestedRule::Style(QualifiedRule {
                selector_list: crate::selector::parse_selectors("& .child").unwrap(),
                declarations: vec![],
                nested_rules: vec![],
            })],
        };
        assert_eq!(rule.to_css(), "a { color: red; & .child { } }");
    }

    #[test]
    fn layer_order_is_source_order_of_first_appearance() {
        let parsed = crate::parser::parse_stylesheet(
            "@layer a, b; @layer theme { } @layer a; @layer { } @layer c;",
        );
        assert!(parsed.errors.is_empty());
        assert_eq!(
            parsed.stylesheet.layer_order(),
            vec!["a", "b", "theme", "c"]
        );
    }
}
