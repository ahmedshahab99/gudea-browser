//! Text measurement abstraction.
//!
//! Layout never measures glyphs itself: every width computation goes through
//! a [`TextMeasurer`]. The engine currently ships one implementation,
//! [`FixedWidthMeasurer`], which is an **honest placeholder** until the font
//! stack lands (see the crate-level docs, coverage section).

/// Measures the advance width of a text run at a given used font size.
///
/// Implementations must be deterministic and side-effect free; layout calls
/// them many times for the same string.
pub trait TextMeasurer {
    /// Returns the advance width in CSS pixels of `text` rendered at
    /// `font_size` pixels.
    fn measure(&self, text: &str, font_size: f32) -> f32;
}

/// Fixed-width **placeholder** text metrics — NOT a real font.
///
/// Status: *Implemented but not fully tested* (it is a stand-in, not a font).
/// Every Unicode scalar value advances by `char_width_ratio × font_size`
/// pixels (default ratio `0.5`, i.e. 8 px at the default 16 px font size).
/// This produces deterministic, easily-checked geometry for layout tests and
/// for early compositing work. It deliberately does **not** model kerning,
/// ligatures, shaping, hinting, or per-glyph advances; those belong to the
/// real font stack and are tracked as *Planned*.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedWidthMeasurer {
    /// Advance width of one character, as a fraction of the font size.
    pub char_width_ratio: f32,
}

impl FixedWidthMeasurer {
    /// The default character advance ratio (`0.5`).
    pub const DEFAULT_RATIO: f32 = 0.5;

    /// Creates a measurer with the default `0.5` character advance ratio.
    pub fn new() -> Self {
        FixedWidthMeasurer {
            char_width_ratio: Self::DEFAULT_RATIO,
        }
    }

    /// Creates a measurer with a custom character advance ratio.
    pub fn with_ratio(char_width_ratio: f32) -> Self {
        FixedWidthMeasurer { char_width_ratio }
    }
}

impl Default for FixedWidthMeasurer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextMeasurer for FixedWidthMeasurer {
    fn measure(&self, text: &str, font_size: f32) -> f32 {
        text.chars().count() as f32 * self.char_width_ratio * font_size
    }
}
