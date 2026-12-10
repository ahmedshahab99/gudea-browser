//! Media-query evaluation against a caller-supplied viewport context.
//!
//! The AST comes from `gudea_css::media` (parsed in `@media` preludes); this
//! module supplies the *context* the CSS crate deliberately does not have:
//! viewport width/height in CSS pixels and the device pixel ratio.
//!
//! # Evaluated subset (documented)
//!
//! - Media types: `all` and `screen` match (GUDEA is a screen browser);
//!   `print` and unknown types do not match.
//! - `not` inverts the whole query; `only` has no effect.
//! - `and` requires every feature to match.
//! - `(min-width: Npx)` / `(max-width: Npx)` and the `min-height` /
//!   `max-height` counterparts compare against the viewport in CSS px.
//!   Boundaries are inclusive (`>=` / `<=`).
//! - `(orientation: portrait)` matches when `height >= width`;
//!   `(orientation: landscape)` when `width > height` (square = portrait,
//!   per CSS Media Queries).
//! - `(min-resolution: X)` / `(max-resolution: X)` compare the caller's
//!   device pixel ratio. `dppx`, `x`, `px` and a plain number are all read
//!   as the ratio itself; `dpi` is divided by 96. Other units are invalid
//!   and evaluate to `false`. This "plain-px" acceptance is a documented
//!   GUDEA simplification, not full `<resolution>` semantics.
//! - Range syntax `(width >= 700px)`, `(600px <= width)` and double-bound
//!   forms compare the same viewport values (`width`, `height`) or the
//!   device pixel ratio (`resolution`). Any other feature name evaluates to
//!   `false`.
//! - An empty query list matches (CSS treats an empty `@media` prelude as
//!   `all`). A query with no type and no condition matches too.
//! - Boolean-context features such as `(color)` or `(hover)` evaluate to
//!   `false`: GUDEA has no device-capability model yet.
//!
//! A malformed prelude yields `media: None` in the AST; the cascade **skips**
//! such a rule (it never matches "everything").
//!
//! # Non-goals
//!
//! No container queries, no `or`/`not` *conditions*, no
//! `calc()`, no full Media Queries L4 feature set, no
//! `resolution` unit table beyond the four above, and no reactive
//! re-evaluation on viewport resize (the caller supplies the viewport for
//! each `compute()` call). `@supports` conditions are evaluated separately
//! by [`crate::supports`]; the viewport's safe-area insets only feed the
//! `env()` subset in [`crate::variables`].

use gudea_css::media::{
    MediaComparison, MediaCondition, MediaFeature, MediaModifier, MediaQuery, MediaQueryList,
    MediaRangeFeature, MediaType, MediaValue,
};

/// Viewport context supplied by the caller for media-query evaluation.
///
/// `width`/`height` are CSS pixels; `device_pixel_ratio` is physical pixels
/// per CSS pixel (e.g. `2.0` for a HiDPI display). The default is an
/// 800×600 CSS-pixel viewport at DPR 1.
///
/// `safe_area_inset_*` are the CSS `env()` safe-area insets in CSS pixels
/// (see [`crate::variables`] for the `env()` subset). They default to `0`,
/// which the `env()` evaluator also treats as "not provided" (an explicit
/// `0` inset therefore does not shadow an `env()` fallback — a documented
/// subset divergence, since a plain `f32` cannot distinguish the two).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
    /// `env(safe-area-inset-top)` in CSS px (default `0`).
    pub safe_area_inset_top: f32,
    /// `env(safe-area-inset-right)` in CSS px (default `0`).
    pub safe_area_inset_right: f32,
    /// `env(safe-area-inset-bottom)` in CSS px (default `0`).
    pub safe_area_inset_bottom: f32,
    /// `env(safe-area-inset-left)` in CSS px (default `0`).
    pub safe_area_inset_left: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
            safe_area_inset_top: 0.0,
            safe_area_inset_right: 0.0,
            safe_area_inset_bottom: 0.0,
            safe_area_inset_left: 0.0,
        }
    }
}

/// Whether a comma-separated media query list matches this viewport.
///
/// An empty list matches (`all`). The list is an OR: any query matching is
/// enough.
pub fn matches_media_query_list(list: &MediaQueryList, vp: Viewport) -> bool {
    list.queries.is_empty() || list.queries.iter().any(|q| matches_query(q, vp))
}

/// Whether one media query matches this viewport.
pub fn matches_query(query: &MediaQuery, vp: Viewport) -> bool {
    let base = match &query.media_type {
        None => true, // implicit `all`
        Some(MediaType::All) | Some(MediaType::Screen) => true,
        Some(MediaType::Print) | Some(MediaType::Unknown(_)) => false,
    };
    let with_condition = match &query.condition {
        None => base,
        Some(c) => base && matches_condition(c, vp),
    };
    match query.modifier {
        Some(MediaModifier::Not) => !with_condition,
        Some(MediaModifier::Only) | None => with_condition,
    }
}

/// Whether a media condition matches this viewport.
pub fn matches_condition(cond: &MediaCondition, vp: Viewport) -> bool {
    match cond {
        MediaCondition::Feature(f) => matches_feature(f, vp),
        MediaCondition::Range(r) => matches_range_feature(r, vp),
        MediaCondition::And(a, b) => matches_condition(a, vp) && matches_condition(b, vp),
    }
}

/// Whether a range feature matches. Both bounds must hold when present.
pub fn matches_range_feature(range: &MediaRangeFeature, vp: Viewport) -> bool {
    let actual = match range.name.to_ascii_lowercase().as_str() {
        "width" => vp.width,
        "height" => vp.height,
        "resolution" => vp.device_pixel_ratio,
        _ => return false,
    };
    let bound = |value: &MediaValue| match range.name.to_ascii_lowercase().as_str() {
        "resolution" => resolution(value),
        _ => px(value),
    };
    let holds = |op: MediaComparison, a: f32, b: f32| match op {
        MediaComparison::Lt => a < b,
        MediaComparison::Le => a <= b,
        MediaComparison::Gt => a > b,
        MediaComparison::Ge => a >= b,
    };
    if let Some((value, op)) = &range.left {
        // `400px <= width`: the value is the left operand.
        match bound(value) {
            Some(v) if holds(*op, v, actual) => {}
            _ => return false,
        }
    }
    if let Some((op, value)) = &range.right {
        match bound(value) {
            Some(v) if holds(*op, actual, v) => {}
            _ => return false,
        }
    }
    range.left.is_some() || range.right.is_some()
}

/// Whether one media feature matches this viewport.
pub fn matches_feature(feature: &MediaFeature, vp: Viewport) -> bool {
    let value = match &feature.value {
        None => return false, // boolean-context features: no device model
        Some(v) => v,
    };
    let name = feature.name.to_ascii_lowercase();
    match name.as_str() {
        "min-width" => px(value).map_or(false, |n| vp.width >= n),
        "max-width" => px(value).map_or(false, |n| vp.width <= n),
        "min-height" => px(value).map_or(false, |n| vp.height >= n),
        "max-height" => px(value).map_or(false, |n| vp.height <= n),
        "orientation" => match value {
            MediaValue::Ident(ident) if ident.eq_ignore_ascii_case("portrait") => {
                vp.height >= vp.width
            }
            MediaValue::Ident(ident) if ident.eq_ignore_ascii_case("landscape") => {
                vp.width > vp.height
            }
            _ => false,
        },
        "min-resolution" => resolution(value).map_or(false, |r| vp.device_pixel_ratio >= r),
        "max-resolution" => resolution(value).map_or(false, |r| vp.device_pixel_ratio <= r),
        // Any other feature (including boolean ones) is unsupported.
        _ => false,
    }
}

/// Read a feature value as a CSS-pixel length. Only `px` is meaningful for
/// viewport comparisons in this subset.
fn px(value: &MediaValue) -> Option<f32> {
    match value {
        MediaValue::Number { value, .. } if *value == 0.0 => Some(0.0),
        MediaValue::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => {
            Some(*value as f32)
        }
        _ => None,
    }
}

/// Read a feature value as a device-pixel ratio (see module docs).
fn resolution(value: &MediaValue) -> Option<f32> {
    match value {
        MediaValue::Number { value, .. } => Some(*value as f32),
        MediaValue::Dimension { value, unit, .. } => {
            let v = *value as f32;
            match unit.to_ascii_lowercase().as_str() {
                "dppx" | "x" | "px" => Some(v), // documented plain-px form
                "dpi" => Some(v / 96.0),
                _ => None,
            }
        }
        MediaValue::Ident(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_css::parse_media_query_list_from_str;

    fn matches(src: &str, vp: Viewport) -> bool {
        matches_media_query_list(&parse_media_query_list_from_str(src).unwrap(), vp)
    }

    #[test]
    fn types_and_modifiers() {
        let vp = Viewport::default();
        assert!(matches("all", vp));
        assert!(matches("screen", vp));
        assert!(!matches("print", vp));
        assert!(!matches("braille", vp));
        assert!(!matches("not screen", vp));
        assert!(matches("not print", vp));
        assert!(matches("only screen", vp));
    }

    #[test]
    fn width_boundaries() {
        let vp = Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 2.0,
            ..Viewport::default()
        };
        assert!(matches("(min-width: 800px)", vp));
        assert!(matches("(max-width: 800px)", vp));
        assert!(!matches("(min-width: 801px)", vp));
        assert!(!matches("(max-width: 799px)", vp));
    }

    #[test]
    fn orientation_and_resolution() {
        let portrait = Viewport {
            width: 600.0,
            height: 800.0,
            device_pixel_ratio: 1.0,
            ..Viewport::default()
        };
        let landscape = Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
            ..Viewport::default()
        };
        assert!(matches("(orientation: portrait)", portrait));
        assert!(!matches("(orientation: landscape)", portrait));
        assert!(matches("(orientation: landscape)", landscape));
        assert!(matches("(min-resolution: 2px)", landscape.with_dpr(2.0)));
        assert!(!matches("(min-resolution: 3dppx)", landscape.with_dpr(2.0)));
        assert!(matches("(max-resolution: 192dpi)", landscape.with_dpr(2.0)));
    }

    impl Viewport {
        fn with_dpr(self, device_pixel_ratio: f32) -> Viewport {
            Viewport {
                device_pixel_ratio,
                ..self
            }
        }
    }

    #[test]
    fn range_syntax_boundaries() {
        let vp = Viewport {
            width: 700.0,
            height: 500.0,
            device_pixel_ratio: 2.0,
            ..Viewport::default()
        };
        assert!(matches("(width >= 700px)", vp));
        assert!(matches("(width >= 699px)", vp));
        assert!(!matches("(width >= 701px)", vp));
        assert!(!matches("(width > 700px)", vp));
        assert!(matches("(width <= 700px)", vp));
        assert!(!matches("(width < 700px)", vp));
        // value-first forms are the mirror image
        assert!(matches("(700px <= width)", vp));
        assert!(!matches("(701px <= width)", vp));
        assert!(matches("(700px >= width)", vp));
        assert!(!matches("(699px >= width)", vp));
        // double bounds: inside, endpoints, outside
        assert!(matches("(400px <= width <= 800px)", vp));
        assert!(matches("(700px <= width <= 700px)", vp));
        assert!(!matches("(701px <= width <= 800px)", vp));
        assert!(!matches("(400px <= width <= 699px)", vp));
        assert!(matches("(800px >= width >= 400px)", vp));
        // height and resolution use the same table
        assert!(matches("(height >= 500px)", vp));
        assert!(matches("(resolution >= 2dppx)", vp));
        assert!(!matches("(resolution > 2dppx)", vp));
        // unknown feature or unit never matches
        assert!(!matches("(orientation >= 1px)", vp));
        assert!(!matches("(width >= 60rem)", vp));
        // composes with `and` and `not`
        assert!(matches(
            "screen and (width >= 700px) and (height <= 500px)",
            vp
        ));
        assert!(!matches("not (width >= 700px)", vp));
    }
}
