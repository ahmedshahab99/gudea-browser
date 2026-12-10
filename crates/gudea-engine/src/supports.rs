//! `@supports` condition evaluation against the engine's property registry.
//!
//! The AST comes from `gudea_css::supports` (parsed in `@supports` preludes);
//! this module is the pure evaluator the cascade uses to gate rules, exactly
//! as [`crate::media`] gates `@media` blocks. A malformed prelude yields
//! `supports: None` in the AST and the cascade never matches such a block
//! (it is never treated as "always true").
//!
//! # Evaluated subset (documented)
//!
//! Grammar: property declarations `(prop: value)`, `not`, `and`, `or`, and
//! parenthesized nested conditions — the full grammar the CSS parser
//! accepts. No `selector()` / `font-tech()` / `font-format()` tests exist in
//! the AST (those preludes fail to parse, yielding `supports: None`).
//!
//! A declaration test is supported **iff**:
//!
//! 1. the property name (ASCII case-insensitive) is in the engine's known
//!    property registry — the frozen longhand set plus its supported
//!    shorthands ([`crate::values::target_for`]). Anything else, including
//!    real CSS properties GUDEA does not implement (e.g. `opacity`,
//!    `font`, `background`) and vendor-prefixed names, is **not** supported;
//! 2. **and** the value is valid for that property. Every registered
//!    longhand has a value validator ([`crate::values::parse_value`]), so
//!    the value must parse for it (CSS-wide keywords `inherit`/`initial`/
//!    `unset` are valid everywhere). Shorthands are validated by expanding
//!    them ([`crate::values::expand_shorthand`]) and parsing each resulting
//!    longhand component.
//!
//! Documented exceptions to (2), where validation is deferred:
//!
//! - A value containing a `var()` or `env()` function counts as supported
//!   for a known property: its real validation can only happen after
//!   substitution at computed-value time (the same reason browsers accept
//!   `@supports (color: var(--x))`).
//! - Custom property tests (`--x: …`) are **never** supported in this
//!   subset, registered via `@property` or not: custom properties are not
//!   members of the frozen registry validated in (1).
//!
//! # Non-goals
//!
//! No `selector()`/`font-tech()` evaluation, no property *value* support
//! beyond what the frozen validators accept (e.g. `display: contents`
//! stays unsupported because the frozen `DisplayMode` cannot represent
//! it), and no interaction with the caller's viewport.

use gudea_css::supports::{SupportsCondition, SupportsDecl};
use gudea_css::Token;

use crate::values::{self, Target};

/// Whether a parsed `@supports` condition holds for this engine.
pub fn matches_supports_condition(cond: &SupportsCondition) -> bool {
    match cond {
        SupportsCondition::Decl(decl) => decl_supported(decl),
        SupportsCondition::Not(inner) => !matches_supports_condition(inner),
        SupportsCondition::And(a, b) => {
            matches_supports_condition(a) && matches_supports_condition(b)
        }
        SupportsCondition::Or(a, b) => {
            matches_supports_condition(a) || matches_supports_condition(b)
        }
        SupportsCondition::Nested(inner) => matches_supports_condition(inner),
    }
}

/// Whether one `(property: value)` declaration test is supported.
fn decl_supported(decl: &SupportsDecl) -> bool {
    let name = decl.property.to_ascii_lowercase();
    if name.starts_with("--") {
        return false; // documented subset: custom properties are not tested
    }
    let target = match values::target_for(&name) {
        Some(t) => t,
        None => return false, // unknown property: never supported
    };
    // Deferred validation: var()/env() can only be checked after
    // substitution, so a known property with such a value counts.
    if decl
        .value
        .iter()
        .any(|t| matches!(t, Token::Function(f) if f.eq_ignore_ascii_case("var") || f.eq_ignore_ascii_case("env")))
    {
        return true;
    }
    let value = decl.value_to_css();
    match target {
        Target::Long(prop) => values::parse_value(prop, &value).is_some(),
        Target::ShBorderStyle => {
            // Accepted-and-ignored shorthand: expansion validates the
            // `border-style` keywords and yields no longhands.
            values::expand_shorthand(target, &value).is_some()
        }
        shorthand => match values::expand_shorthand(shorthand, &value) {
            Some(pairs) => {
                !pairs.is_empty()
                    && pairs
                        .iter()
                        .all(|(prop, raw)| values::parse_value(*prop, raw).is_some())
            }
            None => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_css::parse_supports_condition_from_str;

    fn eval(src: &str) -> bool {
        let cond = parse_supports_condition_from_str(src).unwrap();
        matches_supports_condition(&cond)
    }

    #[test]
    fn known_property_with_valid_value() {
        assert!(eval("(display: grid)"));
        assert!(eval("(display: GRID)"));
        assert!(eval("(DISPLAY: grid)"));
        assert!(eval("(color: red)"));
        assert!(eval("(width: 10px)"));
        assert!(eval("(width: calc(1px + 2px))"));
        assert!(eval("(margin: 1px 2px)"));
        assert!(eval("(border: 1px solid red)"));
        assert!(eval("(overflow: hidden auto)"));
        assert!(eval("(gap: 1px 2px)"));
        assert!(eval("(color: inherit)"));
    }

    #[test]
    fn invalid_value_for_known_property_is_unsupported() {
        assert!(!eval("(display: banana)"));
        assert!(!eval("(color: notacolor)"));
        assert!(!eval("(width: banana)"));
        assert!(!eval("(width: -5px)"));
        assert!(!eval("(margin: 1px 2px 3px 4px 5px)"));
        assert!(!eval("(border: 1px 2px solid)"));
    }

    #[test]
    fn unknown_property_is_unsupported() {
        assert!(!eval("(frobnicate: 1)"));
        assert!(!eval("(opacity: 0.5)")); // real CSS, but not in the frozen registry
        assert!(!eval("(font: 12px serif)")); // shorthand not implemented
        assert!(!eval("(-webkit-transform: x)"));
    }

    #[test]
    fn not_and_or_compose() {
        assert!(!eval("not (display: grid)"));
        assert!(eval("not (display: banana)"));
        assert!(eval("(display: grid) and (color: red)"));
        assert!(!eval("(display: grid) and (color: notacolor)"));
        assert!(eval("(display: banana) or (color: red)"));
        assert!(!eval("(display: banana) or (frobnicate: 1)"));
        assert!(eval(
            "((display: grid) or (display: banana)) and not (frobnicate: 1)"
        ));
        assert!(!eval("not ((display: grid) and (color: red))"));
    }

    #[test]
    fn deferred_var_and_env_values_count_for_known_properties() {
        assert!(eval("(color: var(--brand))"));
        assert!(eval("(width: env(safe-area-inset-top))"));
        assert!(!eval("(frobnicate: var(--x))"));
    }

    #[test]
    fn custom_property_tests_are_unsupported() {
        assert!(!eval("(--brand: red)"));
        assert!(eval("not (--brand: red)"));
    }
}
