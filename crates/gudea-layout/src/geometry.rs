//! Geometry primitives used throughout the layout engine.

use gudea_engine::style::{BoxSizing, ComputedStyle, SizeValue};

/// An axis-aligned rectangle in CSS pixels.
///
/// Coordinates use the screen convention: `x` grows right, `y` grows down.
/// The rectangle spans `[x, x + width) × [y, y + height)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// The zero rectangle at the origin.
    pub const ZERO: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    /// Creates a rectangle from its top-left corner and size.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The x coordinate of the right edge.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// The y coordinate of the bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Moves the rectangle by `(dx, dy)` in place.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
    }

    /// Returns this rectangle moved by `(dx, dy)`.
    pub fn translated(&self, dx: f32, dy: f32) -> Rect {
        Rect {
            x: self.x + dx,
            y: self.y + dy,
            width: self.width,
            height: self.height,
        }
    }

    /// `true` when the rectangle has no area and no extent.
    ///
    /// Used when unioning line fragments: zero-sized rectangles contribute
    /// nothing.
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 && self.height <= 0.0
    }

    /// The smallest rectangle containing both `self` and `other`.
    ///
    /// Empty rectangles are ignored (the non-empty one is returned).
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Rect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }
}

impl Default for Rect {
    fn default() -> Self {
        Rect::ZERO
    }
}

/// Resolves a [`SizeValue`] to pixels against a percentage basis.
///
/// Returns `None` for `SizeValue::Auto`. Percentages use `basis` as the
/// 100 % reference (`basis` is the containing-block width or height,
/// whichever the property resolves against).
pub fn resolve_px(value: SizeValue, basis: f32) -> Option<f32> {
    match value {
        SizeValue::Auto => None,
        SizeValue::Px(v) => Some(v),
        SizeValue::Percent(p) => Some(p * basis / 100.0),
    }
}

/// Resolves a [`SizeValue`] to pixels; `SizeValue::Auto` resolves to `0.0`.
pub fn resolve_or_zero(value: SizeValue, basis: f32) -> f32 {
    resolve_px(value, basis).unwrap_or(0.0)
}

/// The content width implied by `style.width`, after `box-sizing`, or `None`
/// for `width: auto`. `border_pad_h` is the box's horizontal border + padding
/// sum. Percentages resolve against `cb_width`.
pub(crate) fn specified_content_width(
    style: &ComputedStyle,
    cb_width: f32,
    border_pad_h: f32,
) -> Option<f32> {
    let raw = match style.width {
        SizeValue::Auto => return None,
        SizeValue::Px(v) => v,
        SizeValue::Percent(p) => p * cb_width / 100.0,
    };
    Some(match style.box_sizing {
        BoxSizing::ContentBox => raw.max(0.0),
        BoxSizing::BorderBox => (raw - border_pad_h).max(0.0),
    })
}

/// The content height implied by `style.height`, after `box-sizing`, or
/// `None` for `height: auto` (including percentages against an auto-height
/// containing block). `border_pad_v` is the vertical border + padding sum.
pub(crate) fn specified_content_height(
    style: &ComputedStyle,
    cb_height: Option<f32>,
    border_pad_v: f32,
) -> Option<f32> {
    let raw = match style.height {
        SizeValue::Auto => return None,
        SizeValue::Px(v) => v,
        SizeValue::Percent(p) => match cb_height {
            Some(h) => p * h / 100.0,
            None => return None,
        },
    };
    Some(match style.box_sizing {
        BoxSizing::ContentBox => raw.max(0.0),
        BoxSizing::BorderBox => (raw - border_pad_v).max(0.0),
    })
}

/// CSS shrink-to-fit width: `min(max(min_content, available), max_content)`.
pub(crate) fn shrink_to_fit(min_content: f32, max_content: f32, available: f32) -> f32 {
    min_content.max(available).min(max_content.max(min_content))
}
