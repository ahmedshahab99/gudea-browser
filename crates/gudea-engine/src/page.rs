//! Resolving parsed `@page` data (from `gudea-css`) into numeric page geometry.
//!
//! `gudea-css` parses `@page` `size`/`margin` descriptors into verbatim
//! [`gudea_css::PageRule`] data; this module turns that data into
//! [`PageStyle`] (absolute CSS pixels) for the layout paginator. It is a pure
//! data bridge: no cascade, no stylesheet mutation, no layout dependency.
//!
//! # Documented subset
//!
//! - Absolute length units `px`, `in`, `cm`, `mm`, `pt`, `pc`, `q` are resolved
//!   at the CSS reference density of 96 CSS px per inch. Percentages, `em` and
//!   viewport units have no page context here and are treated as `0` (never
//!   guessed); `auto` margins are `0`.
//! - Named sizes: `a3`, `a4`, `a5`, `letter`, `legal`, `ledger` (with the
//!   standard inch/mm dimensions). Unknown names fall back to the caller's
//!   width/height.
//! - `landscape`/`portrait` orientation modifiers swap dimensions when needed.
//! - Page selector matching is exact (case-insensitive) on the raw selector
//!   string (`""`, `:left`, `:right`, `:first`, named); `:first` falls back to
//!   the unnamed rule when no explicit rule exists. Full CSS page-selector
//!   cascade (`:left`/`:right` inheritance from unnamed) is **not** modeled
//!   beyond that fallback (documented, never faked).

use gudea_css::{PageRule, PageSize, Stylesheet};

use crate::style::{PageMargins, PageStyle};

const PX_PER_INCH: f32 = 96.0;

/// Resolves one verbatim absolute length to CSS pixels.
///
/// Returns `None` for unknown units, percentages, relative units and `auto`
/// so callers can fall back deterministically instead of guessing.
pub fn resolve_length(value: &str) -> Option<f32> {
    let s = value.trim();
    let split = s
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+'))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    let (number, unit) = s.split_at(split);
    let n: f32 = number.parse().ok()?;
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "px" | "" => 1.0,
        "in" => PX_PER_INCH,
        "cm" => PX_PER_INCH / 2.54,
        "mm" => PX_PER_INCH / 25.4,
        "q" => PX_PER_INCH / 101.6,
        "pt" => PX_PER_INCH / 72.0,
        "pc" => PX_PER_INCH / 6.0,
        _ => return None,
    };
    Some(n * factor)
}

fn named_size(name: &str) -> Option<(f32, f32)> {
    let (w_mm, h_mm) = match name.to_ascii_lowercase().as_str() {
        "a3" => (297.0, 420.0),
        "a4" => (210.0, 297.0),
        "a5" => (148.0, 210.0),
        "b4" => (250.0, 353.0),
        "b5" => (176.0, 250.0),
        "letter" => (215.9, 279.4),
        "legal" => (215.9, 355.6),
        "ledger" => (279.4, 431.8),
        _ => return None,
    };
    Some((w_mm * PX_PER_INCH / 25.4, h_mm * PX_PER_INCH / 25.4))
}

fn size_px(size: &PageSize, fallback: (f32, f32)) -> (f32, f32) {
    match size {
        PageSize::Auto => fallback,
        PageSize::Named(name) => named_size(name).unwrap_or(fallback),
        PageSize::Lengths { width, height } => {
            match (resolve_length(width), resolve_length(height)) {
                (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (w, h),
                _ => fallback,
            }
        }
        PageSize::Landscape(inner) => {
            let (mut w, mut h) = size_px(inner, fallback);
            if w < h {
                std::mem::swap(&mut w, &mut h);
            }
            (w, h)
        }
        PageSize::Portrait(inner) => {
            let (mut w, mut h) = size_px(inner, fallback);
            if w > h {
                std::mem::swap(&mut w, &mut h);
            }
            (w, h)
        }
    }
}

/// Builds a [`PageStyle`] from one parsed `@page` rule.
///
/// `fallback_width`/`fallback_height` are used when the rule has no usable
/// `size` descriptor; unresolvable margins become `0`.
pub fn page_style_from_rule(
    rule: &PageRule,
    fallback_width: f32,
    fallback_height: f32,
) -> PageStyle {
    let (width, height) = match &rule.size {
        Some(size) => size_px(size, (fallback_width, fallback_height)),
        None => (fallback_width, fallback_height),
    };
    let edge = |v: &Option<String>| v.as_ref().and_then(|s| resolve_length(s)).unwrap_or(0.0);
    PageStyle {
        width,
        height,
        margin: PageMargins {
            top: edge(&rule.margin.top),
            right: edge(&rule.margin.right),
            bottom: edge(&rule.margin.bottom),
            left: edge(&rule.margin.left),
        },
    }
}

/// Finds the first `@page` rule in `sheets` whose selector matches
/// `selector` (case-insensitive) and resolves it. `:first` falls back to the
/// unnamed rule when no explicit `:first` rule exists.
///
/// When no rule matches, returns a zero-margin [`PageStyle`] with the
/// caller's dimensions. This never invents page data.
pub fn page_style(
    sheets: &[Stylesheet],
    selector: &str,
    fallback_width: f32,
    fallback_height: f32,
) -> PageStyle {
    let want = selector.trim().to_ascii_lowercase();
    let rules: Vec<&PageRule> = sheets.iter().flat_map(|s| s.page_rules()).collect();
    let exact = rules
        .iter()
        .find(|r| r.selector.eq_ignore_ascii_case(&want));
    let chosen = match exact {
        Some(r) => Some(*r),
        None if want == ":first" => rules.iter().find(|r| r.selector.is_empty()).copied(),
        None => None,
    };
    match chosen {
        Some(rule) => page_style_from_rule(rule, fallback_width, fallback_height),
        None => PageStyle::new(fallback_width, fallback_height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(css: &str) -> Stylesheet {
        let parsed = gudea_css::parse_stylesheet(css);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        parsed.stylesheet
    }

    #[test]
    fn resolves_named_size_and_margin() {
        let sheets = vec![sheet("@page { size: A4; margin: 1cm }")];
        let style = page_style(&sheets, "", 800.0, 600.0);
        assert!((style.width - 210.0 * 96.0 / 25.4).abs() < 0.01);
        assert!((style.height - 297.0 * 96.0 / 25.4).abs() < 0.01);
        assert!((style.margin.top - 96.0 / 2.54).abs() < 0.01);
        assert_eq!(style.margin.left, style.margin.top);
    }

    #[test]
    fn landscape_swaps_explicit_lengths() {
        let sheets = vec![sheet("@page { size: 20mm 10mm landscape }")];
        let style = page_style(&sheets, "", 800.0, 600.0);
        assert!(style.width > style.height);
    }

    #[test]
    fn no_matching_rule_uses_fallback() {
        let sheets = vec![sheet("@page :left { size: A4 }")];
        let style = page_style(&sheets, "", 640.0, 480.0);
        assert_eq!(style, PageStyle::new(640.0, 480.0));
    }

    #[test]
    fn first_falls_back_to_unnamed() {
        let sheets = vec![sheet("@page { size: letter }")];
        let style = page_style(&sheets, ":first", 800.0, 600.0);
        assert!((style.width - 8.5 * 96.0).abs() < 0.01);
    }

    #[test]
    fn unknown_units_become_zero_margin() {
        assert_eq!(resolve_length("10%"), None);
        assert_eq!(resolve_length("2em"), None);
        let sheets = vec![sheet("@page { margin: 10% 1in }")];
        let style = page_style(&sheets, "", 800.0, 600.0);
        assert_eq!(style.margin.top, 0.0);
        assert_eq!(style.margin.right, 96.0);
    }
}
