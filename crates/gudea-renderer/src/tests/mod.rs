//! Tests for gudea-renderer. All expectations in these files were derived
//! by hand from the documented blending/coverage rules and verified by real
//! `cargo test -p gudea-renderer` output.

pub mod display_tests;
pub mod e2e_tests;
pub mod effects_tests;
pub mod font_engine_tests;
pub mod font_tests;
pub mod gpu_tests;
pub mod image_decode_tests;
pub mod image_tests;
pub mod png_decode_tests;
pub mod raster_tests;

use gudea_engine::style::{BorderColors, Color, ComputedStyle, EdgeF32};
use gudea_layout::{BoxKind, LayoutBox, Rect, TextFragment};

use crate::display_list::{DisplayCommand, DisplayList};
use crate::raster::{Canvas, Rasterizer};

/// Opaque color shorthand.
pub(crate) fn rgb(r: u8, g: u8, b: u8) -> Color {
    rgba(r, g, b, 255)
}

/// Color with alpha shorthand.
pub(crate) fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

/// Asserts the exact color of one canvas pixel.
pub(crate) fn assert_px(canvas: &Canvas, x: usize, y: usize, expected: Color) {
    assert_eq!(
        canvas.pixel(x, y),
        Some(expected),
        "pixel ({}, {}) mismatch",
        x,
        y
    );
}

/// Rasterizes `commands` onto a `width` × `height` canvas (optional
/// background clear) and returns it.
pub(crate) fn raster(
    commands: Vec<DisplayCommand>,
    width: usize,
    height: usize,
    background: Option<Color>,
) -> Canvas {
    let mut rasterizer = match background {
        Some(c) => Rasterizer::with_background(width, height, c),
        None => Rasterizer::new(width, height),
    };
    rasterizer.execute(&DisplayList::from(commands));
    rasterizer.into_canvas()
}

/// A style with background/text color and a uniform border width. Border
/// colors follow the CSS initial value `currentColor` (= `color`).
pub(crate) fn style_with(bg: Color, color: Color, border: f32) -> ComputedStyle {
    ComputedStyle {
        background_color: bg,
        color,
        border_width: EdgeF32 {
            top: border,
            right: border,
            bottom: border,
            left: border,
        },
        border_color: BorderColors {
            top: color,
            right: color,
            bottom: color,
            left: color,
        },
        ..ComputedStyle::default()
    }
}

/// A box of `kind` with `style` and the given border box (padding/content
/// boxes are derived: padding box shrinks by 2px, content by 4px — the
/// exact values only matter where a test asserts them).
pub(crate) fn make_box(kind: BoxKind, style: ComputedStyle, border_box: Rect) -> LayoutBox {
    let mut b = LayoutBox::new(kind, style, None);
    b.border_box = border_box;
    b.padding_box = Rect::new(
        border_box.x + 2.0,
        border_box.y + 2.0,
        (border_box.width - 4.0).max(0.0),
        (border_box.height - 4.0).max(0.0),
    );
    b.content_box = Rect::new(
        border_box.x + 4.0,
        border_box.y + 4.0,
        (border_box.width - 8.0).max(0.0),
        (border_box.height - 8.0).max(0.0),
    );
    b
}

/// A text fragment at (`x`, `y`) with the given text and font size.
pub(crate) fn fragment(x: f32, y: f32, text: &str, font_size: f32) -> TextFragment {
    TextFragment {
        x,
        y,
        width: text.chars().count() as f32 * font_size * 0.5,
        height: font_size,
        font_size,
        text: text.to_string(),
        node: None,
    }
}
