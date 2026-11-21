//! Rasterizer tests: exact-pixel blending arithmetic, clipping, z order,
//! layer opacity and micro-font text. Expected pixel values were computed
//! by hand from the documented src-over formula (see `crate::raster`).

use gudea_layout::Rect;

use crate::display_list::DisplayCommand;
use crate::raster::{self, Canvas};

use super::{assert_px, raster, rgb, rgba};

/// Rect fills respect the pixel-centre coverage rule and bounds.
#[test]
fn fill_rect_covers_exact_pixels() {
    let mut canvas = Canvas::new(8, 8);
    canvas.fill_rect(Rect::new(2.0, 3.0, 3.0, 2.0), rgb(9, 9, 9), None);
    // Covered: x ∈ {2,3,4}, y ∈ {3,4}.
    assert_px(&canvas, 2, 3, rgb(9, 9, 9));
    assert_px(&canvas, 4, 4, rgb(9, 9, 9));
    assert_px(&canvas, 1, 3, rgba(0, 0, 0, 0));
    assert_px(&canvas, 5, 3, rgba(0, 0, 0, 0));
    assert_px(&canvas, 2, 2, rgba(0, 0, 0, 0));
    assert_px(&canvas, 2, 5, rgba(0, 0, 0, 0));

    // Fractional rect: [0.5, 2.5) covers pixel centres 0.5, 1.5 → pixels 0,1.
    let mut c2 = Canvas::new(4, 1);
    c2.fill_rect(Rect::new(0.5, 0.0, 2.0, 1.0), rgb(1, 2, 3), None);
    assert_px(&c2, 0, 0, rgb(1, 2, 3));
    assert_px(&c2, 1, 0, rgb(1, 2, 3));
    assert_px(&c2, 2, 0, rgba(0, 0, 0, 0));
}

/// Src-over arithmetic at exact sample pixels:
/// black a=128 over opaque white → 255·(127/255) = 127 per channel;
/// blue a=128 over opaque red → (127, 0, 128, 255).
#[test]
fn src_over_blend_arithmetic() {
    let mut canvas = Canvas::new(2, 1);
    canvas.clear(rgb(255, 255, 255));
    canvas.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), rgba(0, 0, 0, 128), None);
    assert_px(&canvas, 0, 0, rgb(127, 127, 127));
    assert_px(&canvas, 1, 0, rgb(255, 255, 255));

    let mut c2 = Canvas::new(1, 1);
    c2.clear(rgb(255, 0, 0));
    c2.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), rgba(0, 0, 255, 128), None);
    assert_px(&c2, 0, 0, rgb(127, 0, 128));

    // The pure function agrees with the canvas path.
    let blended = raster::src_over(rgb(255, 0, 0), rgba(0, 0, 255, 128));
    assert_eq!(blended, rgb(127, 0, 128));
}

/// Blending onto a transparent canvas keeps straight-alpha semantics:
/// out_a = 128, color channels unchanged.
#[test]
fn blend_onto_transparent() {
    let mut canvas = Canvas::new(1, 1);
    canvas.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), rgba(255, 0, 0, 128), None);
    assert_px(&canvas, 0, 0, rgba(255, 0, 0, 128));

    // A second identical fill raises the alpha: sa + sa(1-sa) = 0.7520
    // → a = 192; r stays 255.
    canvas.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), rgba(255, 0, 0, 128), None);
    assert_px(&canvas, 0, 0, rgba(255, 0, 0, 192));
}

/// Pixels outside the active clip are never touched.
#[test]
fn clip_enforcement_leaves_outside_untouched() {
    let commands = vec![
        DisplayCommand::PushClip {
            rect: Rect::new(2.0, 2.0, 2.0, 2.0),
        },
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 8.0, 8.0),
            color: rgb(0, 0, 0),
        },
        DisplayCommand::PopClip,
    ];
    let canvas = raster(commands, 8, 8, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 3, 3, rgb(0, 0, 0));
    assert_px(&canvas, 1, 2, rgb(255, 255, 255));
    assert_px(&canvas, 2, 1, rgb(255, 255, 255));
    assert_px(&canvas, 4, 2, rgb(255, 255, 255));
    assert_px(&canvas, 2, 4, rgb(255, 255, 255));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

/// Nested clips intersect.
#[test]
fn clip_stack_intersects() {
    let commands = vec![
        DisplayCommand::PushClip {
            rect: Rect::new(2.0, 2.0, 6.0, 6.0),
        },
        DisplayCommand::PushClip {
            rect: Rect::new(5.0, 5.0, 6.0, 6.0),
        },
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 20.0, 20.0),
            color: rgb(0, 0, 0),
        },
        DisplayCommand::PopClip,
        DisplayCommand::PopClip,
    ];
    let canvas = raster(commands, 12, 12, Some(rgb(255, 255, 255)));
    // Intersection is [5, 8) × [5, 8).
    assert_px(&canvas, 5, 5, rgb(0, 0, 0));
    assert_px(&canvas, 7, 7, rgb(0, 0, 0));
    assert_px(&canvas, 4, 6, rgb(255, 255, 255));
    assert_px(&canvas, 6, 4, rgb(255, 255, 255));
    assert_px(&canvas, 8, 6, rgb(255, 255, 255));
    assert_px(&canvas, 6, 8, rgb(255, 255, 255));
}

/// Later commands overwrite earlier ones (later siblings paint above).
#[test]
fn later_commands_paint_above() {
    let commands = vec![
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            color: rgb(255, 0, 0),
        },
        DisplayCommand::FillRect {
            rect: Rect::new(2.0, 0.0, 4.0, 4.0),
            color: rgb(0, 0, 255),
        },
    ];
    let canvas = raster(commands, 8, 4, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 0, 0, rgb(255, 0, 0));
    assert_px(&canvas, 1, 3, rgb(255, 0, 0));
    assert_px(&canvas, 2, 0, rgb(0, 0, 255));
    assert_px(&canvas, 5, 3, rgb(0, 0, 255));
    assert_px(&canvas, 6, 0, rgb(255, 255, 255));
}

/// Border edges paint inward from the rect with per-edge widths.
#[test]
fn draw_border_edges() {
    let widths = gudea_engine::style::EdgeF32 {
        top: 2.0,
        right: 2.0,
        bottom: 2.0,
        left: 2.0,
    };
    let commands = vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        widths,
        colors: gudea_engine::style::BorderColors::default(),
    }];
    let canvas = raster(commands, 10, 10, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 0, 0, rgb(0, 0, 0));
    assert_px(&canvas, 9, 1, rgb(0, 0, 0));
    assert_px(&canvas, 0, 9, rgb(0, 0, 0));
    assert_px(&canvas, 1, 8, rgb(0, 0, 0));
    assert_px(&canvas, 2, 2, rgb(255, 255, 255));
    assert_px(&canvas, 7, 7, rgb(255, 255, 255));

    // Uneven widths: only the top edge.
    let top_only = gudea_engine::style::EdgeF32 {
        top: 1.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    let commands = vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        widths: top_only,
        colors: gudea_engine::style::BorderColors {
            top: rgb(7, 7, 7),
            right: rgb(7, 7, 7),
            bottom: rgb(7, 7, 7),
            left: rgb(7, 7, 7),
        },
    }];
    let c2 = raster(commands, 4, 4, Some(rgb(255, 255, 255)));
    assert_px(&c2, 3, 0, rgb(7, 7, 7));
    assert_px(&c2, 0, 1, rgb(255, 255, 255));
}

/// Per-side border colors paint each edge in its declared color
/// (border pixels sampled in a rendered canvas).
#[test]
fn draw_border_per_side_colors() {
    let commands = vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        widths: gudea_engine::style::EdgeF32 {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        },
        colors: gudea_engine::style::BorderColors {
            top: rgb(255, 0, 0),
            right: rgb(0, 255, 0),
            bottom: rgb(0, 0, 255),
            left: rgb(255, 255, 0),
        },
    }];
    let canvas = raster(commands, 8, 8, Some(rgb(255, 255, 255)));
    // Top edge strip (y 0..2, full width) is red.
    assert_px(&canvas, 3, 0, rgb(255, 0, 0));
    assert_px(&canvas, 4, 1, rgb(255, 0, 0));
    // Right edge strip (x 6..8, between top and bottom) is green.
    assert_px(&canvas, 7, 3, rgb(0, 255, 0));
    assert_px(&canvas, 6, 4, rgb(0, 255, 0));
    // Bottom edge strip (y 6..8, full width) is blue.
    assert_px(&canvas, 3, 7, rgb(0, 0, 255));
    assert_px(&canvas, 2, 6, rgb(0, 0, 255));
    // Left edge strip (x 0..2, between top and bottom) is yellow.
    assert_px(&canvas, 0, 3, rgb(255, 255, 0));
    assert_px(&canvas, 1, 4, rgb(255, 255, 0));
    // Interior is untouched.
    assert_px(&canvas, 3, 3, rgb(255, 255, 255));
    assert_px(&canvas, 4, 4, rgb(255, 255, 255));
}

/// A 50 % layer over opaque white: opaque red inside → (255, 128, 128).
#[test]
fn layer_opacity_scales_the_group() {
    let commands = vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
            color: rgb(255, 0, 0),
        },
        DisplayCommand::PopLayer,
    ];
    let canvas = raster(commands, 4, 4, Some(rgb(255, 255, 255)));
    // 255·0.5 + 255·0.5 = 255 for red; 255·0.5 = 127.5 → 128 for green/blue.
    assert_px(&canvas, 0, 0, rgb(255, 128, 128));
    assert_px(&canvas, 1, 1, rgb(255, 128, 128));
    assert_px(&canvas, 2, 0, rgb(255, 255, 255));
}

/// Nested layers multiply: 0.5 × 0.5 = 0.25 effective opacity over white
/// gives (255, 191, 191) — the intermediate buffer stores alpha 128
/// (round(255·0.5)), then 255·(1 − 128/510) = 191 exactly.
#[test]
fn nested_layer_opacity_multiplies() {
    let commands = vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
            color: rgb(255, 0, 0),
        },
        DisplayCommand::PopLayer,
        DisplayCommand::PopLayer,
    ];
    let canvas = raster(commands, 4, 4, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 0, 0, rgb(255, 191, 191));
    assert_px(&canvas, 1, 1, rgb(255, 191, 191));
    assert_px(&canvas, 2, 2, rgb(255, 255, 255));
}

/// Group opacity: overlapping fills inside one layer do not double-blend —
/// the whole group is composited once.
#[test]
fn layer_is_group_opacity_not_per_primitive() {
    let commands = vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 4.0, 2.0),
            color: rgb(255, 0, 0),
        },
        DisplayCommand::FillRect {
            rect: Rect::new(2.0, 0.0, 4.0, 2.0),
            color: rgb(255, 0, 0),
        },
        DisplayCommand::PopLayer,
    ];
    let canvas = raster(commands, 8, 4, Some(rgb(255, 255, 255)));
    // Single-fill region and overlap region are identical.
    assert_px(&canvas, 0, 0, rgb(255, 128, 128));
    assert_px(&canvas, 3, 1, rgb(255, 128, 128));
    assert_px(&canvas, 5, 0, rgb(255, 128, 128));
    assert_px(&canvas, 6, 0, rgb(255, 255, 255));
}

/// Micro-font text: 'H' and 'I' render distinct, hand-checked bitmaps.
#[test]
fn draw_text_renders_glyphs() {
    let black = rgb(0, 0, 0);
    let white = rgb(255, 255, 255);
    let h = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "H".to_string(),
            font_size: 7.0,
            color: black,
        }],
        8,
        9,
        Some(white),
    );
    // 'H' = 10001 / 10001 / 10001 / 11111 / 10001 / 10001 / 10001.
    assert_px(&h, 0, 0, black);
    assert_px(&h, 1, 0, white);
    assert_px(&h, 4, 0, black);
    assert_px(&h, 0, 3, black);
    assert_px(&h, 2, 3, black);
    assert_px(&h, 4, 6, black);

    let i = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "I".to_string(),
            font_size: 7.0,
            color: black,
        }],
        8,
        9,
        Some(white),
    );
    // 'I' = 01110 / 00100 × 5 / 01110.
    assert_px(&i, 0, 0, white);
    assert_px(&i, 1, 0, black);
    assert_px(&i, 0, 3, white);
    assert_px(&i, 2, 3, black);
    // Distinct bitmaps: for example (0, 3) differs between H and I.
    assert_ne!(h.pixels(), i.pixels());
}

/// Multi-character strings advance by 6 pixels per glyph at scale 1, and
/// scale 2 doubles everything (font_size 14 → scale 2).
#[test]
fn draw_text_advance_and_scale() {
    let black = rgb(0, 0, 0);
    let white = rgb(255, 255, 255);
    let two = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "HI".to_string(),
            font_size: 7.0,
            color: black,
        }],
        14,
        9,
        Some(white),
    );
    // 'I' starts at x = 6: its row 0 is 01110 → (7, 0) set, (6, 0) clear.
    assert_px(&two, 6, 0, white);
    assert_px(&two, 7, 0, black);

    let scaled = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "H".to_string(),
            font_size: 14.0,
            color: black,
        }],
        16,
        16,
        Some(white),
    );
    // Scale 2: font pixel (0,0) → dest block (0..2, 0..2); (1,0) is clear
    // in 'H', so dest (2, 0) is clear; row 3 crossbar → dest rows 6..8.
    assert_px(&scaled, 1, 1, black);
    assert_px(&scaled, 2, 0, white);
    assert_px(&scaled, 5, 6, black);
    assert_px(&scaled, 9, 7, black);
}

/// Spaces draw nothing; unmapped characters draw the tofu box.
#[test]
fn draw_text_space_and_tofu() {
    let black = rgb(0, 0, 0);
    let white = rgb(255, 255, 255);
    let blank = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: " ".to_string(),
            font_size: 7.0,
            color: black,
        }],
        8,
        8,
        Some(white),
    );
    assert_px(&blank, 0, 0, white);
    assert_px(&blank, 4, 4, white);

    let tofu = raster(
        vec![DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "é".to_string(),
            font_size: 7.0,
            color: black,
        }],
        8,
        8,
        Some(white),
    );
    // Tofu = 11111 / 10001 × 5 / 11111.
    assert_px(&tofu, 0, 0, black);
    assert_px(&tofu, 4, 0, black);
    assert_px(&tofu, 1, 1, white);
    assert_px(&tofu, 2, 3, white);
    assert_px(&tofu, 0, 6, black);
}
