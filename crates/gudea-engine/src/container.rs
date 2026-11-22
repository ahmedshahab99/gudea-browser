//! `@container` size-condition evaluation against a caller-supplied container.
//!
//! The prelude AST ([`gudea_css::ContainerCondition`]) is parsed by
//! `gudea-css`; this module evaluates it against a single container whose
//! content-box size is supplied by the caller
//! ([`StyleEngine::with_container_size`](crate::StyleEngine::with_container_size)).
//! The cascade uses the result to include or exclude rules nested in an
//! `@container` block.
//!
//! # Semantics implemented
//!
//! - Features `width`, `height`, `min-width`, `max-width`, `min-height`,
//!   `max-height` (ASCII case-insensitive).
//! - Values with `px` and `%` units. A percentage resolves against the
//!   corresponding dimension of the supplied container size.
//! - Boolean features (`(width)`, `(height)`) are true when that dimension is
//!   positive.
//! - `not`, `and`, `or` and parenthesized nested conditions compose with CSS
//!   precedence (already baked into the AST by the parser).
//! - A prelude with no query (`@container { … }`) matches the single container.
//!
//! # Non-goals (documented, not faked)
//!
//! - No units other than `px`/`%` (`em`, `rem`, `ch`, `cqw`, … all evaluate to
//!   `false` rather than being guessed).
//! - No `inline-size`/`block-size`/`aspect-ratio`/`orientation` features and
//!   no `style()` queries — an unsupported feature evaluates to `false`.
//! - No container-name resolution: there is exactly one implicit container,
//!   so a name in the prelude cannot be verified and is treated as matching.
//! - No range syntax (`(width > 400px)`); the parser rejects it.
//! - A malformed prelude (`container: None`) is never passed here: the cascade
//!   skips such rules so they can never be treated as "matches all".

use gudea_css::{ContainerCondition, ContainerFeature, ContainerQuery, ContainerValue};

/// The content-box size of the single query container, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContainerSize {
    pub width: f32,
    pub height: f32,
}

impl ContainerSize {
    pub fn new(width: f32, height: f32) -> Self {
        ContainerSize { width, height }
    }
}

/// Evaluate a parsed `@container` prelude against `size`.
pub fn matches_container_condition(cond: &ContainerCondition, size: ContainerSize) -> bool {
    match &cond.query {
        Some(q) => matches_query(q, size),
        None => true,
    }
}

fn matches_query(query: &ContainerQuery, size: ContainerSize) -> bool {
    match query {
        ContainerQuery::Feature(f) => matches_feature(f, size),
        ContainerQuery::Not(inner) => !matches_query(inner, size),
        ContainerQuery::And(a, b) => matches_query(a, size) && matches_query(b, size),
        ContainerQuery::Or(a, b) => matches_query(a, size) || matches_query(b, size),
        ContainerQuery::Nested(inner) => matches_query(inner, size),
    }
}

fn matches_feature(feature: &ContainerFeature, size: ContainerSize) -> bool {
    let name = feature.name.to_ascii_lowercase();
    let value = match &feature.value {
        None => {
            return match name.as_str() {
                "width" => size.width > 0.0,
                "height" => size.height > 0.0,
                _ => false,
            }
        }
        Some(v) => v,
    };
    let threshold = match resolve_value(value, size, &name) {
        Some(v) => v,
        None => return false,
    };
    match name.as_str() {
        "min-width" => size.width >= threshold,
        "max-width" => size.width <= threshold,
        "width" => nearly_equal(size.width, threshold),
        "min-height" => size.height >= threshold,
        "max-height" => size.height <= threshold,
        "height" => nearly_equal(size.height, threshold),
        _ => false,
    }
}

fn resolve_value(value: &ContainerValue, size: ContainerSize, feature: &str) -> Option<f32> {
    let axis_base = if feature.ends_with("width") {
        Some(size.width)
    } else if feature.ends_with("height") {
        Some(size.height)
    } else {
        None
    };
    match value {
        ContainerValue::Dimension { value, unit, .. } => {
            if unit.eq_ignore_ascii_case("px") {
                Some(*value as f32)
            } else if unit == "%" {
                Some((*value as f32) / 100.0 * axis_base?)
            } else {
                None
            }
        }
        // Unitless numbers are not valid size-feature values; identifiers
        // would be style queries or keywords — all documented non-goals.
        ContainerValue::Number { .. } | ContainerValue::Ident(_) => None,
    }
}

fn nearly_equal(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_css::parse_container_condition_from_str;

    fn matches(src: &str, w: f32, h: f32) -> bool {
        let cond = parse_container_condition_from_str(src)
            .unwrap_or_else(|e| panic!("parse {:?}: {}", src, e));
        matches_container_condition(&cond, ContainerSize::new(w, h))
    }

    #[test]
    fn min_width_boundary() {
        assert!(matches("(min-width: 400px)", 400.0, 100.0));
        assert!(matches("(min-width: 400px)", 401.0, 100.0));
        assert!(!matches("(min-width: 400px)", 399.9, 100.0));
    }

    #[test]
    fn max_width_boundary() {
        assert!(matches("(max-width: 400px)", 400.0, 100.0));
        assert!(matches("(max-width: 400px)", 399.9, 100.0));
        assert!(!matches("(max-width: 400px)", 401.0, 100.0));
    }

    #[test]
    fn exact_width_and_height() {
        assert!(matches("(width: 400px)", 400.0, 100.0));
        assert!(!matches("(width: 400px)", 401.0, 100.0));
        assert!(matches("(height: 100px)", 400.0, 100.0));
        assert!(!matches("(height: 100px)", 400.0, 99.0));
    }

    #[test]
    fn height_features() {
        assert!(matches("(min-height: 100px)", 400.0, 100.0));
        assert!(!matches("(min-height: 101px)", 400.0, 100.0));
        assert!(matches("(max-height: 100px)", 400.0, 100.0));
        assert!(!matches("(max-height: 99px)", 400.0, 100.0));
    }

    #[test]
    fn percentage_resolves_against_matching_axis() {
        // Percentages resolve against the query container's own corresponding
        // dimension. `(min-width: 50%)` is therefore true for any positive
        // width; what matters here is that `%` is accepted and uses the
        // matching axis (unlike the unsupported `em` unit).
        assert!(matches("(min-width: 50%)", 400.0, 100.0));
        assert!(matches("(min-width: 50%)", 1.0, 100.0));
        assert!(matches("(min-height: 50%)", 400.0, 1.0));
        // A threshold above 100% cannot be met by a positive container, on
        // either axis.
        assert!(!matches("(min-width: 150%)", 400.0, 100.0));
        assert!(!matches("(min-height: 150%)", 400.0, 100.0));
    }

    #[test]
    fn boolean_features() {
        assert!(matches("(width)", 1.0, 0.0));
        assert!(!matches("(width)", 0.0, 0.0));
        assert!(matches("(height)", 0.0, 1.0));
        assert!(!matches("(height)", 1.0, 0.0));
    }

    #[test]
    fn not_and_or_and_nesting() {
        assert!(matches("not (min-width: 400px)", 399.0, 100.0));
        assert!(!matches("not (min-width: 400px)", 400.0, 100.0));
        assert!(matches(
            "(min-width: 300px) and (max-width: 500px)",
            400.0,
            100.0
        ));
        assert!(!matches(
            "(min-width: 300px) and (max-width: 500px)",
            501.0,
            100.0
        ));
        assert!(matches("(width: 100px) or (width: 400px)", 400.0, 100.0));
        assert!(!matches("(width: 100px) or (width: 200px)", 400.0, 100.0));
        assert!(matches("((min-width: 300px))", 400.0, 100.0));
    }

    #[test]
    fn no_query_matches_the_single_container() {
        assert!(matches("", 400.0, 100.0));
        assert!(matches("sidebar", 400.0, 100.0));
        assert!(matches("sidebar (min-width: 300px)", 400.0, 100.0));
    }

    #[test]
    fn unsupported_values_and_features_never_match() {
        assert!(!matches("(min-width: 40em)", 400.0, 100.0));
        assert!(!matches("(min-inline-size: 400px)", 400.0, 100.0));
        assert!(!matches("(orientation: horizontal)", 400.0, 100.0));
        assert!(!matches("(min-width: 400)", 400.0, 100.0));
    }
}
