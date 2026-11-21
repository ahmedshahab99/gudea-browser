//! Paint-effect tests: linear/radial gradients, box shadows and 2D transforms.
//!
//! Every expected pixel below was derived by hand from the documented
//! sRGB-stop interpolation, separable box blur and pixel-centre coverage
//! rules (see `crate::raster`), then checked with `cargo test -p
//! gudea-renderer`.

use gudea_layout::Rect;

use crate::display_list::{
    ColorStop, DisplayCommand, DisplayList, Gradient, LinearGradient, RadialGradient, Transform,
};
use crate::raster::{self, Canvas, MAX_TRANSFORM_STACK};

use super::{assert_px, raster, rgb, rgba};

fn stop(offset: f32, color: crate::Color) -> ColorStop {
    ColorStop { offset, color }
}

fn linear(start: (f32, f32), end: (f32, f32), stops: Vec<ColorStop>) -> Gradient {
    Gradient::Linear(LinearGradient { start, end, stops })
}

fn radial(center: (f32, f32), radius: f32, stops: Vec<ColorStop>) -> Gradient {
    Gradient::Radial(RadialGradient {
        center,
        radius,
        stops,
    })
}

fn fill_gradient(rect: Rect, gradient: Gradient, opacity: f32) -> DisplayCommand {
    DisplayCommand::FillGradient {
        rect,
        gradient,
        opacity,
    }
}

// ---------------------------------------------------------------------------
// Linear gradients
// ---------------------------------------------------------------------------

#[test]
fn linear_gradient_horizontal_exact_pixels() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 4.0, 1.0),
            linear(
                (0.0, 0.0),
                (4.0, 0.0),
                vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
            ),
            1.0,
        )],
        4,
        1,
        None,
    );
    // t = 0.125 / 0.375 / 0.625 / 0.875 → sRGB lerp of red → blue.
    assert_px(&canvas, 0, 0, rgb(223, 0, 32));
    assert_px(&canvas, 1, 0, rgb(159, 0, 96));
    assert_px(&canvas, 2, 0, rgb(96, 0, 159));
    assert_px(&canvas, 3, 0, rgb(32, 0, 223));
}

#[test]
fn linear_gradient_vertical_exact_pixels() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 2.0),
            linear(
                (0.0, 0.0),
                (0.0, 2.0),
                vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
            ),
            1.0,
        )],
        2,
        2,
        None,
    );
    // t = 0.25 in the top row, 0.75 in the bottom row; both columns equal.
    assert_px(&canvas, 0, 0, rgb(191, 0, 64));
    assert_px(&canvas, 1, 0, rgb(191, 0, 64));
    assert_px(&canvas, 0, 1, rgb(64, 0, 191));
    assert_px(&canvas, 1, 1, rgb(64, 0, 191));
}

#[test]
fn linear_gradient_clamps_projection_outside_line() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 6.0, 1.0),
            linear(
                (2.0, 0.0),
                (4.0, 0.0),
                vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
            ),
            1.0,
        )],
        6,
        1,
        None,
    );
    assert_px(&canvas, 0, 0, rgb(255, 0, 0)); // t < 0 → first stop
    assert_px(&canvas, 1, 0, rgb(255, 0, 0));
    assert_px(&canvas, 2, 0, rgb(191, 0, 64)); // t = 0.25
    assert_px(&canvas, 3, 0, rgb(64, 0, 191)); // t = 0.75
    assert_px(&canvas, 4, 0, rgb(0, 0, 255)); // t > 1 → last stop
    assert_px(&canvas, 5, 0, rgb(0, 0, 255));
}

#[test]
fn linear_gradient_intermediate_stop() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 4.0, 1.0),
            linear(
                (0.0, 0.0),
                (4.0, 0.0),
                vec![
                    stop(0.0, rgb(255, 0, 0)),
                    stop(0.5, rgb(0, 255, 0)),
                    stop(1.0, rgb(0, 0, 255)),
                ],
            ),
            1.0,
        )],
        4,
        1,
        None,
    );
    // t = 0.125 / 0.375 / 0.625 / 0.875. Red→green on [0, 0.5],
    // green→blue on [0.5, 1], so the local factors are 0.25 / 0.75 /
    // 0.25 / 0.75 respectively.
    assert_px(&canvas, 0, 0, rgb(191, 64, 0));
    assert_px(&canvas, 1, 0, rgb(64, 191, 0));
    assert_px(&canvas, 2, 0, rgb(0, 191, 64));
    assert_px(&canvas, 3, 0, rgb(0, 64, 191));
}

#[test]
fn gradient_stops_are_sorted_by_offset() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            linear(
                (0.0, 0.0),
                (1.0, 0.0),
                vec![stop(1.0, rgb(0, 0, 255)), stop(0.0, rgb(255, 0, 0))],
            ),
            1.0,
        )],
        1,
        1,
        None,
    );
    assert_px(&canvas, 0, 0, rgb(128, 0, 128));
}

#[test]
fn gradient_empty_stops_paints_nothing() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 2.0),
            linear((0.0, 0.0), (2.0, 0.0), vec![]),
            1.0,
        )],
        2,
        2,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
    assert_px(&canvas, 1, 1, rgb(255, 255, 255));
}

#[test]
fn gradient_single_stop_is_constant() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 1.0),
            linear((0.0, 0.0), (2.0, 0.0), vec![stop(0.3, rgb(7, 8, 9))]),
            1.0,
        )],
        2,
        1,
        None,
    );
    assert_px(&canvas, 0, 0, rgb(7, 8, 9));
    assert_px(&canvas, 1, 0, rgb(7, 8, 9));
}

#[test]
fn gradient_degenerate_line_uses_first_color() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            linear(
                (0.5, 0.5),
                (0.5, 0.5),
                vec![stop(0.0, rgb(1, 2, 3)), stop(1.0, rgb(9, 9, 9))],
            ),
            1.0,
        )],
        1,
        1,
        None,
    );
    assert_px(&canvas, 0, 0, rgb(1, 2, 3));
}

#[test]
fn gradient_offsets_outside_range_are_clamped() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 1.0),
            linear(
                (0.0, 0.0),
                (2.0, 0.0),
                vec![stop(-3.0, rgb(0, 0, 0)), stop(5.0, rgb(255, 255, 255))],
            ),
            1.0,
        )],
        2,
        1,
        None,
    );
    // Offsets normalize to 0 and 1, so t=0.25 → 64, t=0.75 → 191.
    assert_px(&canvas, 0, 0, rgb(64, 64, 64));
    assert_px(&canvas, 1, 0, rgb(191, 191, 191));
}

#[test]
fn linear_gradient_opacity_scales_over_background() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            linear(
                (0.0, 0.0),
                (1.0, 0.0),
                vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
            ),
            0.5,
        )],
        1,
        1,
        Some(rgb(255, 255, 255)),
    );
    // Sample (128,0,128) at 50 % over white → (192,128,192).
    assert_px(&canvas, 0, 0, rgb(192, 128, 192));
}

#[test]
fn linear_gradient_respects_clip() {
    let canvas = raster(
        vec![
            DisplayCommand::PushClip {
                rect: Rect::new(2.0, 0.0, 1.0, 1.0),
            },
            fill_gradient(
                Rect::new(0.0, 0.0, 4.0, 1.0),
                linear(
                    (0.0, 0.0),
                    (4.0, 0.0),
                    vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
                ),
                1.0,
            ),
            DisplayCommand::PopClip,
        ],
        4,
        1,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 2, 0, rgb(96, 0, 159)); // t = 0.625
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
    assert_px(&canvas, 3, 0, rgb(255, 255, 255));
}

#[test]
fn linear_gradient_fractional_rect_pixel_centre_coverage() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.5, 0.0, 1.0, 1.0),
            linear(
                (0.0, 0.0),
                (1.0, 0.0),
                vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
            ),
            1.0,
        )],
        2,
        1,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 0, 0, rgb(128, 0, 128)); // centre 0.5 ∈ [0.5, 1.5)
    assert_px(&canvas, 1, 0, rgb(255, 255, 255)); // centre 1.5 outside
}

// ---------------------------------------------------------------------------
// Radial gradients
// ---------------------------------------------------------------------------

#[test]
fn radial_gradient_exact_pixels() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 5.0, 5.0),
            radial(
                (2.5, 2.5),
                2.0,
                vec![stop(0.0, rgb(0, 0, 0)), stop(1.0, rgb(255, 255, 255))],
            ),
            1.0,
        )],
        5,
        5,
        None,
    );
    assert_px(&canvas, 2, 2, rgb(0, 0, 0)); // distance 0 → black
    assert_px(&canvas, 3, 2, rgb(128, 128, 128)); // distance 1 → t = 0.5
    assert_px(&canvas, 1, 2, rgb(128, 128, 128));
    assert_px(&canvas, 2, 1, rgb(128, 128, 128));
    assert_px(&canvas, 4, 2, rgb(255, 255, 255)); // distance 2 → white
}

#[test]
fn radial_gradient_clamps_beyond_radius() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 5.0, 5.0),
            radial(
                (2.5, 2.5),
                1.0,
                vec![stop(0.0, rgb(0, 0, 0)), stop(1.0, rgb(255, 255, 255))],
            ),
            1.0,
        )],
        5,
        5,
        None,
    );
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255)); // distance > radius
    assert_px(&canvas, 4, 4, rgb(255, 255, 255));
}

#[test]
fn radial_gradient_zero_radius_uses_first_color() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 1.0),
            radial(
                (1.0, 0.5),
                0.0,
                vec![stop(0.0, rgb(10, 20, 30)), stop(1.0, rgb(255, 255, 255))],
            ),
            1.0,
        )],
        2,
        1,
        None,
    );
    assert_px(&canvas, 0, 0, rgb(10, 20, 30));
    assert_px(&canvas, 1, 0, rgb(10, 20, 30));
}

#[test]
fn gradient_stop_alpha_is_interpolated() {
    let canvas = raster(
        vec![fill_gradient(
            Rect::new(0.0, 0.0, 2.0, 1.0),
            linear(
                (0.0, 0.0),
                (2.0, 0.0),
                vec![stop(0.0, rgba(0, 0, 0, 0)), stop(1.0, rgba(0, 0, 0, 255))],
            ),
            1.0,
        )],
        2,
        1,
        None,
    );
    // Straight-alpha interpolated on a transparent canvas: channels stay 0.
    assert_px(&canvas, 0, 0, rgba(0, 0, 0, 64)); // t = 0.25 → a = 64
    assert_px(&canvas, 1, 0, rgba(0, 0, 0, 191)); // t = 0.75 → a = 191
}

// ---------------------------------------------------------------------------
// Box shadows
// ---------------------------------------------------------------------------

fn shadow(
    rect: Rect,
    offset: (f32, f32),
    blur: f32,
    spread: f32,
    color: crate::Color,
) -> DisplayCommand {
    DisplayCommand::DrawShadow {
        rect,
        offset,
        blur,
        spread,
        color,
    }
}

#[test]
fn shadow_without_blur_or_spread_is_crisp() {
    let canvas = raster(
        vec![shadow(
            Rect::new(1.0, 1.0, 2.0, 2.0),
            (1.0, 0.0),
            0.0,
            0.0,
            rgb(0, 0, 0),
        )],
        5,
        4,
        Some(rgb(255, 255, 255)),
    );
    // Shadow rect is (2,1,2,2): pixels x∈{2,3}, y∈{1,2}.
    assert_px(&canvas, 2, 1, rgb(0, 0, 0));
    assert_px(&canvas, 3, 2, rgb(0, 0, 0));
    assert_px(&canvas, 1, 1, rgb(255, 255, 255));
    assert_px(&canvas, 2, 0, rgb(255, 255, 255));
    assert_px(&canvas, 4, 1, rgb(255, 255, 255));
}

#[test]
fn shadow_spread_expands_the_shape() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 1.0, 1.0),
            (0.0, 0.0),
            0.0,
            1.0,
            rgb(0, 0, 0),
        )],
        6,
        6,
        Some(rgb(255, 255, 255)),
    );
    // Expanded to (1,1,3,3): pixels 1..3 in both axes.
    assert_px(&canvas, 1, 1, rgb(0, 0, 0));
    assert_px(&canvas, 3, 3, rgb(0, 0, 0));
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 0, 2, rgb(255, 255, 255));
    assert_px(&canvas, 4, 2, rgb(255, 255, 255));
}

#[test]
fn shadow_negative_spread_shrinks_the_shape() {
    let canvas = raster(
        vec![shadow(
            Rect::new(1.0, 1.0, 4.0, 4.0),
            (0.0, 0.0),
            0.0,
            -1.0,
            rgb(0, 0, 0),
        )],
        6,
        6,
        Some(rgb(255, 255, 255)),
    );
    // Shrunk to (2,2,2,2): pixels x∈{2,3}, y∈{2,3}.
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 3, 3, rgb(0, 0, 0));
    assert_px(&canvas, 1, 1, rgb(255, 255, 255));
    assert_px(&canvas, 4, 4, rgb(255, 255, 255));

    // A spread that collapses the shape is a no-op.
    let none = raster(
        vec![shadow(
            Rect::new(0.0, 0.0, 2.0, 2.0),
            (0.0, 0.0),
            0.0,
            -2.0,
            rgb(0, 0, 0),
        )],
        2,
        2,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&none, 0, 0, rgb(255, 255, 255));
}

#[test]
fn shadow_box_blur_exact_pixels() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 1.0, 1.0),
            (0.0, 0.0),
            2.0,
            0.0,
            rgb(0, 0, 0),
        )],
        6,
        6,
        Some(rgb(255, 255, 255)),
    );
    // radius = round(2/2) = 1. Each box-blur pass averages a clamped
    // 3-pixel window: 255/3 → 85 (half-up), then 85/3 → 28. The whole
    // 3×3 neighbourhood therefore has coverage 28; black over white →
    // 255 − 28 = 227.
    assert_px(&canvas, 2, 2, rgb(227, 227, 227));
    assert_px(&canvas, 1, 2, rgb(227, 227, 227));
    assert_px(&canvas, 2, 1, rgb(227, 227, 227));
    assert_px(&canvas, 1, 1, rgb(227, 227, 227));
    assert_px(&canvas, 3, 3, rgb(227, 227, 227));
    assert_px(&canvas, 4, 4, rgb(255, 255, 255));
}

#[test]
fn shadow_blur_spreads_beyond_the_core_rect() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 2.0, 2.0),
            (0.0, 0.0),
            2.0,
            0.0,
            rgb(0, 0, 0),
        )],
        8,
        8,
        Some(rgb(255, 255, 255)),
    );
    // A 2×2 core with radius 1: horizontal averages 510/3 → 170 in the
    // core columns and 255/3 → 85 just outside; the vertical pass then
    // gives 340/3 → 113 inside and 170/3 → 57 just outside. Black over
    // white → 142 inside, 198 just outside.
    assert_px(&canvas, 2, 2, rgb(142, 142, 142));
    assert_px(&canvas, 3, 3, rgb(142, 142, 142));
    assert_px(&canvas, 1, 2, rgb(198, 198, 198));
    assert!(
        canvas.pixel(1, 2).unwrap().r < 255,
        "blur must reach outside the core"
    );
    assert_px(&canvas, 7, 7, rgb(255, 255, 255));
}

#[test]
fn shadow_color_alpha_composites() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 1.0, 1.0),
            (0.0, 0.0),
            0.0,
            0.0,
            rgba(255, 0, 0, 128),
        )],
        4,
        4,
        Some(rgb(255, 255, 255)),
    );
    // Red at 128/255 alpha over white → (255, 127, 127).
    assert_px(&canvas, 2, 2, rgb(255, 127, 127));
    assert_px(&canvas, 1, 1, rgb(255, 255, 255));
}

#[test]
fn shadow_is_clipped() {
    let canvas = raster(
        vec![
            DisplayCommand::PushClip {
                rect: Rect::new(2.0, 2.0, 1.0, 1.0),
            },
            shadow(
                Rect::new(0.0, 0.0, 4.0, 4.0),
                (0.0, 0.0),
                0.0,
                0.0,
                rgb(0, 0, 0),
            ),
            DisplayCommand::PopClip,
        ],
        4,
        4,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 1, 2, rgb(255, 255, 255));
    assert_px(&canvas, 3, 2, rgb(255, 255, 255));
    assert_px(&canvas, 2, 3, rgb(255, 255, 255));
}

#[test]
fn shadow_negative_offset() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 2.0, 2.0),
            (-1.0, -1.0),
            0.0,
            0.0,
            rgb(0, 0, 0),
        )],
        5,
        5,
        Some(rgb(255, 255, 255)),
    );
    // Shadow rect is (1,1,2,2).
    assert_px(&canvas, 1, 1, rgb(0, 0, 0));
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 3, 3, rgb(255, 255, 255));
}

#[test]
fn shadow_on_transparent_canvas_keeps_straight_alpha() {
    let canvas = raster(
        vec![shadow(
            Rect::new(1.0, 1.0, 1.0, 1.0),
            (0.0, 0.0),
            0.0,
            0.0,
            rgb(0, 0, 0),
        )],
        3,
        3,
        None,
    );
    assert_px(&canvas, 1, 1, rgb(0, 0, 0));
    assert_px(&canvas, 0, 0, rgba(0, 0, 0, 0));
}

#[test]
fn shadow_spread_and_blur_combined() {
    let canvas = raster(
        vec![shadow(
            Rect::new(2.0, 2.0, 2.0, 2.0),
            (0.0, 0.0),
            2.0,
            1.0,
            rgb(0, 0, 0),
        )],
        8,
        8,
        Some(rgb(255, 255, 255)),
    );
    // Spread → (1,1,4,4); deep interior is fully covered.
    assert_px(&canvas, 2, 2, rgb(0, 0, 0));
    assert_px(&canvas, 3, 3, rgb(0, 0, 0));
    assert_px(&canvas, 7, 7, rgb(255, 255, 255));
}

// ---------------------------------------------------------------------------
// Transforms
// ---------------------------------------------------------------------------

fn push(t: Transform) -> DisplayCommand {
    DisplayCommand::PushTransform { transform: t }
}

fn fill(rect: Rect, color: crate::Color) -> DisplayCommand {
    DisplayCommand::FillRect { rect, color }
}

/// Exact 90° rotation matrix (a=0, b=1, c=-1, d=0) for pixel-exact tests;
/// avoids f32 `sin(π/2)` rounding.
fn rot90() -> Transform {
    Transform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        ..Transform::IDENTITY
    }
}

#[test]
fn transform_translate_moves_fill() {
    let canvas = raster(
        vec![
            push(Transform::translate(2.0, 3.0)),
            fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(255, 0, 0)),
            DisplayCommand::PopTransform,
        ],
        6,
        6,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 2, 3, rgb(255, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
    assert_px(&canvas, 3, 3, rgb(255, 255, 255));
}

#[test]
fn transform_scale_doubles_size() {
    let canvas = raster(
        vec![
            push(Transform::scale(2.0, 2.0)),
            fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(255, 0, 0)),
            DisplayCommand::PopTransform,
        ],
        4,
        4,
        Some(rgb(255, 255, 255)),
    );
    for x in 0..2 {
        for y in 0..2 {
            assert_px(&canvas, x, y, rgb(255, 0, 0));
        }
    }
    assert_px(&canvas, 2, 0, rgb(255, 255, 255));
    assert_px(&canvas, 0, 2, rgb(255, 255, 255));
}

#[test]
fn transform_rotate_90_exact_pixels() {
    // translate(4,0) ∘ rot90 maps (x,y) → (4−y, x).
    let canvas = raster(
        vec![
            push(Transform::translate(4.0, 0.0).concat(rot90())),
            fill(Rect::new(0.0, 0.0, 2.0, 1.0), rgb(255, 0, 0)),
            DisplayCommand::PopTransform,
        ],
        6,
        4,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 3, 0, rgb(255, 0, 0));
    assert_px(&canvas, 3, 1, rgb(255, 0, 0));
    assert_px(&canvas, 4, 0, rgb(255, 255, 255));
    assert_px(&canvas, 2, 0, rgb(255, 255, 255));
}

#[test]
fn transform_composition_translate_then_scale() {
    // translate(2,0) ∘ scale(2,2): (x,y) → (2+2x, 2y).
    let canvas = raster(
        vec![
            push(Transform::translate(2.0, 0.0)),
            push(Transform::scale(2.0, 2.0)),
            fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(255, 0, 0)),
            DisplayCommand::PopTransform,
            DisplayCommand::PopTransform,
        ],
        6,
        4,
        Some(rgb(255, 255, 255)),
    );
    for x in 2..4 {
        for y in 0..2 {
            assert_px(&canvas, x, y, rgb(255, 0, 0));
        }
    }
    assert_px(&canvas, 1, 0, rgb(255, 255, 255));
    assert_px(&canvas, 4, 0, rgb(255, 255, 255));
}

#[test]
fn transform_pop_restores_previous_state() {
    let canvas = raster(
        vec![
            push(Transform::translate(5.0, 0.0)),
            fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(255, 0, 0)),
            DisplayCommand::PopTransform,
            fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(0, 0, 255)),
        ],
        7,
        2,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 5, 0, rgb(255, 0, 0));
    assert_px(&canvas, 0, 0, rgb(0, 0, 255));
}

#[test]
fn transform_inverse_maps_point_back() {
    // (x,y) → (3+2x, 4+2y); inverse maps (5,8) → (1,2).
    let t = Transform::translate(3.0, 4.0).concat(Transform::scale(2.0, 2.0));
    assert_eq!(t.map_point(1.0, 2.0), (5.0, 8.0));
    assert_eq!(t.map_point_inverse(5.0, 8.0), Some((1.0, 2.0)));
    assert_eq!(t.inverse().unwrap().map_point(5.0, 8.0), (1.0, 2.0));
}

#[test]
fn transform_inverse_of_rotation_is_approximate() {
    let t = Transform::rotate(std::f32::consts::FRAC_PI_2);
    let (x, y) = t.map_point(1.0, 0.0);
    assert!((x - 0.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5);
    let back = t.map_point_inverse(0.0, 1.0).unwrap();
    assert!((back.0 - 1.0).abs() < 1e-5 && (back.1 - 0.0).abs() < 1e-5);
}

#[test]
fn transform_singular_has_no_inverse() {
    let t = Transform::scale(0.0, 1.0);
    assert_eq!(t.inverse(), None);
    assert_eq!(t.map_point_inverse(3.0, 4.0), None);
}

#[test]
fn transform_map_rect_returns_axis_aligned_bounds() {
    // translate(1,2) ∘ rot90 maps (x,y) → (1−y, 2+x).
    let t = Transform::translate(1.0, 2.0).concat(rot90());
    assert_eq!(
        t.map_rect(Rect::new(0.0, 0.0, 2.0, 1.0)),
        Rect::new(0.0, 2.0, 1.0, 2.0)
    );
}

#[test]
fn transform_stack_depth_is_bounded() {
    let mut commands = Vec::new();
    for _ in 0..(MAX_TRANSFORM_STACK + 8) {
        commands.push(push(Transform::translate(1.0, 0.0)));
    }
    commands.push(fill(Rect::new(0.0, 0.0, 1.0, 1.0), rgb(255, 0, 0)));
    let canvas = raster(
        commands,
        MAX_TRANSFORM_STACK + 4,
        2,
        Some(rgb(255, 255, 255)),
    );
    // Only the first MAX_TRANSFORM_STACK pushes are applied.
    assert_px(&canvas, MAX_TRANSFORM_STACK, 0, rgb(255, 0, 0));
    assert_px(&canvas, MAX_TRANSFORM_STACK + 1, 0, rgb(255, 255, 255));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

#[test]
fn transform_applies_to_gradient() {
    let canvas = raster(
        vec![
            push(Transform::translate(2.0, 0.0)),
            fill_gradient(
                Rect::new(0.0, 0.0, 4.0, 1.0),
                linear(
                    (0.0, 0.0),
                    (4.0, 0.0),
                    vec![stop(0.0, rgb(255, 0, 0)), stop(1.0, rgb(0, 0, 255))],
                ),
                1.0,
            ),
            DisplayCommand::PopTransform,
        ],
        6,
        1,
        Some(rgb(255, 255, 255)),
    );
    // Device x=2,3,4 inverse-map to local x=0.5,1.5,2.5.
    assert_px(&canvas, 2, 0, rgb(223, 0, 32));
    assert_px(&canvas, 3, 0, rgb(159, 0, 96));
    assert_px(&canvas, 4, 0, rgb(96, 0, 159));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

#[test]
fn transform_applies_to_shadow() {
    let canvas = raster(
        vec![
            push(Transform::translate(3.0, 1.0)),
            shadow(
                Rect::new(0.0, 0.0, 1.0, 1.0),
                (0.0, 0.0),
                0.0,
                0.0,
                rgb(0, 0, 0),
            ),
            DisplayCommand::PopTransform,
        ],
        5,
        3,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 3, 1, rgb(0, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

#[test]
fn transform_applies_to_border() {
    let widths = gudea_engine::style::EdgeF32 {
        top: 1.0,
        right: 1.0,
        bottom: 1.0,
        left: 1.0,
    };
    let colors = gudea_engine::style::BorderColors {
        top: rgb(255, 0, 0),
        right: rgb(255, 0, 0),
        bottom: rgb(255, 0, 0),
        left: rgb(255, 0, 0),
    };
    let canvas = raster(
        vec![
            push(Transform::translate(2.0, 1.0)),
            DisplayCommand::DrawBorder {
                rect: Rect::new(0.0, 0.0, 2.0, 2.0),
                widths,
                colors,
            },
            DisplayCommand::PopTransform,
        ],
        5,
        4,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 2, 1, rgb(255, 0, 0));
    assert_px(&canvas, 3, 2, rgb(255, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

#[test]
fn transform_applies_to_text() {
    let canvas = raster(
        vec![
            push(Transform::translate(1.0, 0.0)),
            DisplayCommand::DrawText {
                x: 0.0,
                y: 0.0,
                text: "H".to_string(),
                font_size: 7.0,
                color: rgb(0, 0, 0),
            },
            DisplayCommand::PopTransform,
        ],
        8,
        8,
        Some(rgb(255, 255, 255)),
    );
    // 'H' row 0 is 10001: shifted one pixel right.
    assert_px(&canvas, 1, 0, rgb(0, 0, 0));
    assert_px(&canvas, 5, 0, rgb(0, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
    assert_px(&canvas, 4, 0, rgb(255, 255, 255));
}

#[test]
fn transform_applies_to_image() {
    use std::sync::Arc;

    use crate::RgbaImage;

    let mut image = RgbaImage::new(1, 1);
    image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    let canvas = raster(
        vec![
            push(Transform::translate(2.0, 1.0)),
            DisplayCommand::DrawImage {
                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                image: Arc::new(image),
                opacity: 1.0,
                filter: crate::ImageFilter::Nearest,
            },
            DisplayCommand::PopTransform,
        ],
        4,
        3,
        Some(rgb(255, 255, 255)),
    );
    assert_px(&canvas, 2, 1, rgb(255, 0, 0));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

#[test]
fn transform_rotate_method_basics() {
    assert_eq!(Transform::rotate(0.0).map_point(3.0, 4.0), (3.0, 4.0));
    let t = Transform::rotate(std::f32::consts::FRAC_PI_2);
    let (x, y) = t.map_point(0.0, 1.0);
    assert!((x + 1.0).abs() < 1e-5 && (y - 0.0).abs() < 1e-5);
}

// ---------------------------------------------------------------------------
// Command-model checks
// ---------------------------------------------------------------------------

#[test]
fn effect_commands_carry_their_fields() {
    let list = DisplayList::from(vec![
        fill_gradient(
            Rect::new(1.0, 2.0, 3.0, 4.0),
            radial((5.0, 6.0), 7.0, vec![stop(0.5, rgb(8, 9, 10))]),
            0.25,
        ),
        shadow(
            Rect::new(1.0, 2.0, 3.0, 4.0),
            (5.0, 6.0),
            7.0,
            8.0,
            rgb(9, 9, 9),
        ),
        push(Transform::translate(1.0, 2.0)),
        DisplayCommand::PopTransform,
    ]);
    assert_eq!(list.len(), 4);
    match &list.commands()[0] {
        DisplayCommand::FillGradient {
            rect,
            gradient,
            opacity,
        } => {
            assert_eq!(*rect, Rect::new(1.0, 2.0, 3.0, 4.0));
            assert_eq!(*opacity, 0.25);
            assert_eq!(
                *gradient,
                radial((5.0, 6.0), 7.0, vec![stop(0.5, rgb(8, 9, 10))])
            );
        }
        other => panic!("expected FillGradient, got {:?}", other),
    }
    match &list.commands()[1] {
        DisplayCommand::DrawShadow {
            rect,
            offset,
            blur,
            spread,
            color,
        } => {
            assert_eq!(*rect, Rect::new(1.0, 2.0, 3.0, 4.0));
            assert_eq!(*offset, (5.0, 6.0));
            assert_eq!(*blur, 7.0);
            assert_eq!(*spread, 8.0);
            assert_eq!(*color, rgb(9, 9, 9));
        }
        other => panic!("expected DrawShadow, got {:?}", other),
    }
    assert!(matches!(
        list.commands()[2],
        DisplayCommand::PushTransform { .. }
    ));
    assert!(matches!(list.commands()[3], DisplayCommand::PopTransform));
}

#[test]
fn transform_constructors_have_expected_matrix_values() {
    assert_eq!(Transform::identity(), Transform::IDENTITY);
    assert_eq!(
        Transform::translate(3.0, 4.0),
        Transform {
            e: 3.0,
            f: 4.0,
            ..Transform::IDENTITY
        }
    );
    assert_eq!(
        Transform::scale(2.0, 5.0),
        Transform {
            a: 2.0,
            d: 5.0,
            ..Transform::IDENTITY
        }
    );
    assert!(Transform::IDENTITY.is_identity());
    assert!(!Transform::translate(1.0, 0.0).is_identity());
}

#[test]
fn gradient_and_stop_types_are_value_comparable() {
    let a = linear((0.0, 0.0), (1.0, 0.0), vec![stop(0.0, rgb(1, 2, 3))]);
    let b = a.clone();
    assert_eq!(a, b);
    let c = radial((0.0, 0.0), 1.0, vec![stop(0.0, rgb(1, 2, 3))]);
    assert_ne!(a, c);
    // Canvas construction is still deterministic and independent of effects.
    let blank = Canvas::new(2, 2);
    assert_eq!(blank.pixels(), &[0u8; 16]);
    assert_eq!(raster::src_over(rgb(0, 0, 0), rgb(0, 0, 0)), rgb(0, 0, 0));
}
