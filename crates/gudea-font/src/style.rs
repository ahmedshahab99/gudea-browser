//! Text style requested from a [`FontBook`](crate::FontBook).

/// The style of a text run: family, font size in CSS pixels, CSS font weight
/// (1–1000) and italic flag.
///
/// `family` may be a concrete family name (`"Segoe UI"`, `"DejaVu Sans"`) or
/// one of the generic names [`crate::GENERIC_SANS`], [`crate::GENERIC_SERIF`]
/// or [`crate::GENERIC_MONO`]. Generic names are resolved against the
/// discovered faces in a documented preference order; if no face matches at
/// all, the book picks its default face (never a silent failure).
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub family: String,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
}

impl TextStyle {
    /// A style with the given family and size, normal weight (400), upright.
    pub fn new(family: impl Into<String>, size: f32) -> TextStyle {
        TextStyle {
            family: family.into(),
            size,
            weight: 400,
            italic: false,
        }
    }

    /// A generic sans-serif style at `size` pixels.
    pub fn sans(size: f32) -> TextStyle {
        TextStyle::new(crate::GENERIC_SANS, size)
    }

    /// Sets the CSS weight (clamped to 1–1000 by the caller's own CSS layer;
    /// selection treats any `u16` as a numeric weight).
    pub fn with_weight(mut self, weight: u16) -> TextStyle {
        self.weight = weight;
        self
    }

    /// Sets the italic flag.
    pub fn with_italic(mut self, italic: bool) -> TextStyle {
        self.italic = italic;
        self
    }

    /// A finite, positive size, or `false` for zero/negative/NaN/infinity.
    pub fn is_valid(&self) -> bool {
        self.size.is_finite() && self.size > 0.0
    }
}

impl Default for TextStyle {
    fn default() -> TextStyle {
        TextStyle::sans(16.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_style_defaults_and_builders() {
        let s = TextStyle::default();
        assert_eq!(s.family, "sans-serif");
        assert_eq!(s.size, 16.0);
        assert_eq!(s.weight, 400);
        assert!(!s.italic);
        assert!(s.is_valid());

        let b = TextStyle::new("Georgia", 24.0)
            .with_weight(700)
            .with_italic(true);
        assert_eq!(b.family, "Georgia");
        assert_eq!(b.weight, 700);
        assert!(b.italic);
        assert!(!TextStyle::new("x", 0.0).is_valid());
        assert!(!TextStyle::new("x", f32::NAN).is_valid());
    }
}
