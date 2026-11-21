//! Shared, dependency-free formatting helpers for the inspector views.
//!
//! These functions only format values that already exist in the engine types.
//! They never parse CSS, guess a value, or invent a number.

use gudea_engine::style::{BorderColors, Color, EdgeF32, EdgeSizes, SizeValue};
use gudea_layout::Rect;

/// Formats a finite `f32` without trailing fractional zeros (`16` → `"16"`,
/// `19.2` → `"19.2"`).
pub(crate) fn fmt_f32(value: f32) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

/// `SizeValue` → `auto`, `Npx` or `N%`.
pub(crate) fn fmt_size(value: SizeValue) -> String {
    match value {
        SizeValue::Auto => "auto".to_string(),
        SizeValue::Px(v) => format!("{}px", fmt_f32(v)),
        SizeValue::Percent(v) => format!("{}%", fmt_f32(v)),
    }
}

/// Four `SizeValue` edges in CSS `top right bottom left` order.
pub(crate) fn fmt_edge_sizes(edges: EdgeSizes) -> String {
    format!(
        "{} {} {} {}",
        fmt_size(edges.top),
        fmt_size(edges.right),
        fmt_size(edges.bottom),
        fmt_size(edges.left)
    )
}

/// Four resolved pixel edges in CSS `top right bottom left` order.
pub(crate) fn fmt_edge_f32(edges: EdgeF32) -> String {
    format!(
        "{}px {}px {}px {}px",
        fmt_f32(edges.top),
        fmt_f32(edges.right),
        fmt_f32(edges.bottom),
        fmt_f32(edges.left)
    )
}

/// sRGBA with alpha carried verbatim in the engine's `0..=255` range.
pub(crate) fn fmt_color(color: Color) -> String {
    format!("rgba({}, {}, {}, {})", color.r, color.g, color.b, color.a)
}

/// Per-side border colors, explicitly labelled (no shorthand implied).
pub(crate) fn fmt_border_colors(colors: BorderColors) -> String {
    format!(
        "top={} right={} bottom={} left={}",
        fmt_color(colors.top),
        fmt_color(colors.right),
        fmt_color(colors.bottom),
        fmt_color(colors.left)
    )
}

/// `(x, y, width, height)` in CSS pixels.
pub(crate) fn fmt_rect(rect: Rect) -> String {
    format!(
        "({}, {}, {}, {})",
        fmt_f32(rect.x),
        fmt_f32(rect.y),
        fmt_f32(rect.width),
        fmt_f32(rect.height)
    )
}

/// Truncates by Unicode scalar values (never splits a UTF-8 code point) and
/// appends a single ellipsis when the input was longer than `max_chars`.
pub(crate) fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        out.push('\u{2026}');
    }
    out
}
