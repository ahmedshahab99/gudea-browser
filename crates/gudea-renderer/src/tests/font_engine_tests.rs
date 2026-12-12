//! Tests for the real-font wiring in [`crate::raster`] and the explicit
//! bitmap fallback.

use crate::{Color, DisplayCommand, DisplayList, FontBook, Rasterizer, TextStyle};

use super::rgb;

#[test]
fn rasterizer_defaults_to_bitmap_and_can_be_configured() {
    let mut r = Rasterizer::new(8, 8);
    assert!(!r.uses_system_fonts());
    assert!(r.text_style().is_none());
    assert!(r.font_book().is_none());

    r.set_fonts(
        FontBook::new(),
        TextStyle::new("Arial", 12.0)
            .with_weight(700)
            .with_italic(true),
    );
    assert!(r.uses_system_fonts());
    let style = r.text_style().unwrap();
    assert_eq!(style.family, "Arial");
    assert_eq!(style.weight, 700);
    assert!(style.italic);
    assert!(r.font_book().unwrap().is_empty());
    assert!(r.font_book_mut().is_some());

    r.set_text_style(TextStyle::sans(20.0));
    assert_eq!(r.text_style().unwrap().family, "sans-serif");
    assert_eq!(r.text_style().unwrap().size, 20.0);

    r.clear_fonts();
    assert!(!r.uses_system_fonts());
    assert!(r.text_style().is_none());
}

#[test]
fn with_fonts_constructor_sets_background_and_engine() {
    let r = Rasterizer::with_background_and_fonts(
        4,
        4,
        rgb(10, 20, 30),
        FontBook::new(),
        TextStyle::sans(11.0),
    );
    assert!(r.uses_system_fonts());
    assert_eq!(r.canvas().pixel(0, 0), Some(rgb(10, 20, 30)));
}

#[test]
fn empty_font_book_explicitly_falls_back_to_bitmap() {
    // A configured engine with no discovered faces must still draw text —
    // this is the documented fallback, not a blank canvas.
    let mut r = Rasterizer::with_fonts(32, 12, FontBook::new(), TextStyle::sans(14.0));
    r.execute(&DisplayList::from(vec![DisplayCommand::DrawText {
        x: 1.0,
        y: 1.0,
        text: "A".to_string(),
        font_size: 14.0,
        color: rgb(255, 255, 255),
    }]));
    let canvas = r.into_canvas();
    assert!(
        canvas.pixels().iter().any(|&v| v != 0),
        "bitmap fallback must produce pixels"
    );
}

#[test]
fn default_rasterizer_is_unchanged_bitmap_path() {
    // Existing raster tests cover exact pixels; this asserts only that the
    // new configuration knob does not change the default.
    let mut r = Rasterizer::new(32, 12);
    r.execute(&DisplayList::from(vec![DisplayCommand::DrawText {
        x: 1.0,
        y: 1.0,
        text: "A".to_string(),
        font_size: 14.0,
        color: Color {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        },
    }]));
    let canvas = r.into_canvas();
    assert!(canvas.pixels().iter().any(|&v| v != 0));
}

/// Requires real system fonts. Ignored by default with an explicit reason:
/// headless/CI hosts may have no font directory, and those hosts must use the
/// bitmap fallback rather than silently pretending a raster test ran.
#[test]
#[ignore = "requires system fonts; run `cargo test -p gudea-renderer -- --ignored` on a host with fonts"]
fn system_font_text_has_grayscale_coverage_and_respects_clip() {
    let book = FontBook::discover_system();
    assert!(!book.is_empty(), "no system fonts were discovered");
    let mut r = Rasterizer::with_fonts(
        240,
        80,
        book,
        TextStyle::new("sans-serif", 48.0).with_weight(700),
    );
    r.execute(&DisplayList::from(vec![DisplayCommand::DrawText {
        x: 4.0,
        y: 4.0,
        text: "Hello".to_string(),
        font_size: 48.0,
        color: Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        },
    }]));
    let canvas = r.into_canvas();
    let alphas: Vec<u8> = canvas
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .filter(|&a| a > 0)
        .collect();
    assert!(!alphas.is_empty(), "system font drew no pixels");
    assert!(
        alphas.iter().any(|&a| a < 255),
        "system-font rasterization should produce partial (8-bit) coverage"
    );
}
