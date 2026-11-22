//! GPU back end tests.
//!
//! The command → quad translation tests need **no adapter** and always run;
//! they use the wgpu-free `translate` layer (sometimes through the `FnSink`
//! fake). Tests that actually submit GPU work are `#[ignore]`d with an
//! explicit reason and panic (rather than silently passing) when no headless
//! adapter exists.

use std::cell::Cell;
use std::sync::Arc;

use gudea_engine::style::{BorderColors, Color, EdgeF32};
use gudea_layout::Rect;

use crate::display_list::{
    DisplayCommand, DisplayList, Gradient, ImageFilter, LinearGradient, Transform,
};
use crate::gpu::translate::{translate_display_list, translate_to_quads, FnSink};
use crate::gpu::{GpuError, GpuSurface, PixelRect};
use crate::image::RgbaImage;

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

fn fill(x: f32, y: f32, w: f32, h: f32, color: Color) -> DisplayCommand {
    DisplayCommand::FillRect {
        rect: Rect::new(x, y, w, h),
        color,
    }
}

fn image_quad(w: u32, h: u32, pixel: [u8; 4]) -> Arc<RgbaImage> {
    Arc::new(RgbaImage::from_pixel(w, h, image::Rgba(pixel)))
}

// ---------------------------------------------------------------------------
// Pure translation tests — always run, no GPU needed.
// ---------------------------------------------------------------------------

#[test]
fn gpu_translate_empty_list_has_no_quads() {
    assert!(translate_to_quads(&DisplayList::new(), 100, 100).is_empty());
}

#[test]
fn gpu_translate_single_fill_is_one_solid_quad() {
    let list = DisplayList::from(vec![fill(10.0, 20.0, 30.0, 40.0, rgb(255, 0, 0))]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].rect, Rect::new(10.0, 20.0, 30.0, 40.0));
    assert_eq!(quads[0].color, rgb(255, 0, 0));
    assert_eq!(quads[0].alpha, 1.0);
    assert!(!quads[0].is_textured());
    assert_eq!(quads[0].scissor, None);
}

#[test]
fn gpu_translate_scissor_uses_pixel_centre_coverage() {
    let list = DisplayList::from(vec![fill(10.0, 20.0, 30.0, 40.0, rgb(1, 2, 3))]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, None, "unclipped draws carry no scissor");
    // A clipped draw does: pixel bounds are ceil(edge - 0.5).
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(5.0, 5.0, 20.0, 20.0),
        },
        fill(0.0, 0.0, 100.0, 100.0, rgb(1, 2, 3)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(5, 5, 20, 20)));
}

#[test]
fn gpu_translate_fill_skips_zero_width_rect() {
    let list = DisplayList::from(vec![fill(0.0, 0.0, 0.0, 10.0, rgb(1, 2, 3))]);
    assert!(translate_to_quads(&list, 10, 10).is_empty());
}

#[test]
fn gpu_translate_fill_skips_nonfinite_rect() {
    let list = DisplayList::from(vec![fill(f32::NAN, 0.0, 10.0, 10.0, rgb(1, 2, 3))]);
    assert!(translate_to_quads(&list, 10, 10).is_empty());
}

#[test]
fn gpu_translate_border_lowers_to_four_rects() {
    let list = DisplayList::from(vec![DisplayCommand::DrawBorder {
        rect: Rect::new(10.0, 10.0, 40.0, 30.0),
        widths: EdgeF32 {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        },
        colors: BorderColors {
            top: rgb(1, 0, 0),
            right: rgb(0, 2, 0),
            bottom: rgb(0, 0, 3),
            left: rgb(4, 4, 0),
        },
    }]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 4, "border is four rects, not a special shape");
    // Software order: top, bottom, left, right.
    assert_eq!(quads[0].rect, Rect::new(10.0, 10.0, 40.0, 2.0));
    assert_eq!(quads[1].rect, Rect::new(10.0, 38.0, 40.0, 2.0));
    assert_eq!(quads[2].rect, Rect::new(10.0, 12.0, 2.0, 26.0));
    assert_eq!(quads[3].rect, Rect::new(48.0, 12.0, 2.0, 26.0));
    assert_eq!(quads[0].color, rgb(1, 0, 0));
    assert_eq!(quads[1].color, rgb(0, 0, 3));
    assert_eq!(quads[2].color, rgb(4, 4, 0));
    assert_eq!(quads[3].color, rgb(0, 2, 0));
}

#[test]
fn gpu_translate_border_skips_zero_width_sides() {
    let list = DisplayList::from(vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 20.0, 20.0),
        widths: EdgeF32 {
            top: 1.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        },
        colors: BorderColors {
            top: rgb(255, 0, 0),
            right: rgb(255, 0, 0),
            bottom: rgb(255, 0, 0),
            left: rgb(255, 0, 0),
        },
    }]);
    let quads = translate_to_quads(&list, 20, 20);
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].rect, Rect::new(0.0, 0.0, 20.0, 1.0));
}

#[test]
fn gpu_translate_border_skips_transparent_sides() {
    let list = DisplayList::from(vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 20.0, 20.0),
        widths: EdgeF32 {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        },
        colors: BorderColors {
            top: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 0,
            },
            right: rgb(0, 255, 0),
            bottom: rgb(0, 0, 255),
            left: rgb(255, 0, 0),
        },
    }]);
    let quads = translate_to_quads(&list, 20, 20);
    assert_eq!(quads.len(), 3);
    assert!(quads.iter().all(|q| q.color != Color::TRANSPARENT));
}

#[test]
fn gpu_translate_border_width_is_clamped_to_rect() {
    let list = DisplayList::from(vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        widths: EdgeF32 {
            top: 100.0,
            right: 100.0,
            bottom: 100.0,
            left: 100.0,
        },
        colors: BorderColors {
            top: rgb(1, 1, 1),
            right: rgb(2, 2, 2),
            bottom: rgb(3, 3, 3),
            left: rgb(4, 4, 4),
        },
    }]);
    let quads = translate_to_quads(&list, 10, 10);
    // Top and bottom fill the whole rect; left/right collapse to zero height
    // (no middle band) and are skipped.
    assert_eq!(quads.len(), 2);
    assert_eq!(quads[0].rect, Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(quads[1].rect, Rect::new(0.0, 0.0, 10.0, 10.0));
}

#[test]
fn gpu_translate_nested_clips_intersect() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
        },
        DisplayCommand::PushClip {
            rect: Rect::new(10.0, 10.0, 50.0, 50.0),
        },
        fill(0.0, 0.0, 100.0, 100.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(10, 10, 40, 40)));
}

#[test]
fn gpu_translate_pop_clip_restores_outer_clip() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
        },
        DisplayCommand::PushClip {
            rect: Rect::new(10.0, 10.0, 30.0, 30.0),
        },
        DisplayCommand::PopClip,
        fill(0.0, 0.0, 100.0, 100.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(0, 0, 50, 50)));
}

#[test]
fn gpu_translate_unbalanced_pop_clip_is_ignored() {
    let list = DisplayList::from(vec![
        DisplayCommand::PopClip,
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].scissor, None);
}

#[test]
fn gpu_translate_clip_is_clamped_to_surface() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(-10.0, -10.0, 20.0, 20.0),
        },
        fill(0.0, 0.0, 100.0, 100.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(0, 0, 10, 10)));
}

#[test]
fn gpu_translate_empty_clip_suppresses_draws() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(-100.0, -100.0, 10.0, 10.0),
        },
        fill(0.0, 0.0, 100.0, 100.0, rgb(1, 1, 1)),
    ]);
    assert!(translate_to_quads(&list, 100, 100).is_empty());
}

#[test]
fn gpu_translate_layer_opacity_becomes_per_draw_alpha() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 2);
    assert!((quads[0].alpha - 0.5).abs() < 1e-6);
    assert_eq!(quads[1].alpha, 1.0, "pop restores alpha");
}

#[test]
fn gpu_translate_nested_layers_multiply_alpha() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert!((quads[0].alpha - 0.25).abs() < 1e-6);
}

#[test]
fn gpu_translate_zero_opacity_layer_still_emits_quad() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.0 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].alpha, 0.0);
}

#[test]
fn gpu_translate_draw_image_is_textured_quad() {
    let image = image_quad(2, 2, [0, 255, 0, 255]);
    let list = DisplayList::from(vec![DisplayCommand::DrawImage {
        rect: Rect::new(1.0, 2.0, 8.0, 9.0),
        image: Arc::clone(&image),
        opacity: 1.0,
        filter: ImageFilter::Bilinear,
    }]);
    let quads = translate_to_quads(&list, 20, 20);
    assert_eq!(quads.len(), 1);
    assert!(quads[0].is_textured());
    assert_eq!(quads[0].filter, ImageFilter::Bilinear);
    assert_eq!(quads[0].rect, Rect::new(1.0, 2.0, 8.0, 9.0));
    assert_eq!(quads[0].image.as_deref(), Some(image.as_ref()));
}

#[test]
fn gpu_translate_image_alpha_combines_layer_and_opacity() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            image: image_quad(1, 1, [255, 255, 255, 255]),
            opacity: 0.8,
            filter: ImageFilter::Nearest,
        },
    ]);
    let quads = translate_to_quads(&list, 10, 10);
    assert!((quads[0].alpha - 0.4).abs() < 1e-6);
}

#[test]
fn gpu_translate_image_opacity_is_clamped() {
    for opacity in [-1.0, 2.0] {
        let list = DisplayList::from(vec![DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            image: image_quad(1, 1, [1, 2, 3, 4]),
            opacity,
            filter: ImageFilter::Nearest,
        }]);
        let quads = translate_to_quads(&list, 10, 10);
        assert_eq!(quads[0].alpha, opacity.clamp(0.0, 1.0));
    }
}

#[test]
fn gpu_translate_image_respects_clip() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(2.0, 2.0, 3.0, 3.0),
        },
        DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            image: image_quad(1, 1, [1, 2, 3, 4]),
            opacity: 1.0,
            filter: ImageFilter::Nearest,
        },
    ]);
    let quads = translate_to_quads(&list, 10, 10);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(2, 2, 3, 3)));
}

#[test]
fn gpu_translate_text_is_skipped_unconditionally() {
    let list = DisplayList::from(vec![DisplayCommand::DrawText {
        x: 0.0,
        y: 0.0,
        text: "hello".to_string(),
        font_size: 12.0,
        color: rgb(255, 255, 255),
    }]);
    assert!(
        translate_to_quads(&list, 100, 100).is_empty(),
        "text is a documented GPU non-goal; skipping is not faked"
    );
}

#[test]
fn gpu_translate_gradient_is_skipped_unconditionally() {
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        gradient: Gradient::Linear(LinearGradient {
            start: (0.0, 0.0),
            end: (10.0, 0.0),
            stops: Vec::new(),
        }),
        opacity: 1.0,
    }]);
    assert!(translate_to_quads(&list, 10, 10).is_empty());
}

#[test]
fn gpu_translate_shadow_is_skipped_unconditionally() {
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        offset: (1.0, 1.0),
        blur: 2.0,
        spread: 0.0,
        color: rgb(0, 0, 0),
    }]);
    assert!(translate_to_quads(&list, 10, 10).is_empty());
}

#[test]
fn gpu_translate_preserves_paint_order() {
    let list = DisplayList::from(vec![
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 0, 0)),
        fill(1.0, 1.0, 4.0, 4.0, rgb(0, 255, 0)),
        fill(2.0, 2.0, 4.0, 4.0, rgb(0, 0, 255)),
    ]);
    let quads = translate_to_quads(&list, 10, 10);
    assert_eq!(quads.len(), 3);
    assert_eq!(quads[0].color, rgb(1, 0, 0));
    assert_eq!(quads[1].color, rgb(0, 255, 0));
    assert_eq!(quads[2].color, rgb(0, 0, 255));
}

#[test]
fn gpu_translate_transform_translates_rect() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushTransform {
            transform: Transform::translate(5.0, 7.0),
        },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].rect, Rect::new(5.0, 7.0, 10.0, 10.0));
}

#[test]
fn gpu_translate_transform_scales_rect() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushTransform {
            transform: Transform::scale(2.0, 2.0),
        },
        fill(1.0, 2.0, 3.0, 4.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].rect, Rect::new(2.0, 4.0, 6.0, 8.0));
}

#[test]
fn gpu_translate_nested_transforms_compose() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushTransform {
            transform: Transform::translate(5.0, 0.0),
        },
        DisplayCommand::PushTransform {
            transform: Transform::scale(2.0, 2.0),
        },
        fill(0.0, 0.0, 1.0, 1.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].rect, Rect::new(5.0, 0.0, 2.0, 2.0));
}

#[test]
fn gpu_translate_pop_transform_restores() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushTransform {
            transform: Transform::translate(5.0, 5.0),
        },
        DisplayCommand::PopTransform,
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].rect, Rect::new(0.0, 0.0, 4.0, 4.0));
}

#[test]
fn gpu_translate_unbalanced_pop_transform_is_ignored() {
    let list = DisplayList::from(vec![
        DisplayCommand::PopTransform,
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].rect, Rect::new(0.0, 0.0, 4.0, 4.0));
}

#[test]
fn gpu_translate_is_deterministic() {
    let image = image_quad(2, 2, [9, 8, 7, 6]);
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.75 },
        DisplayCommand::PushClip {
            rect: Rect::new(1.0, 1.0, 5.0, 5.0),
        },
        DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 6.0, 6.0),
            image,
            opacity: 0.5,
            filter: ImageFilter::Nearest,
        },
    ]);
    assert_eq!(
        translate_to_quads(&list, 10, 10),
        translate_to_quads(&list, 10, 10)
    );
}

#[test]
fn gpu_translate_injected_fake_sink_receives_quads() {
    let calls = Cell::new(0usize);
    let list = DisplayList::from(vec![
        fill(0.0, 0.0, 2.0, 2.0, rgb(1, 1, 1)),
        fill(1.0, 1.0, 2.0, 2.0, rgb(2, 2, 2)),
        fill(2.0, 2.0, 2.0, 2.0, rgb(3, 3, 3)),
    ]);
    let mut sink = FnSink(|_quad: &crate::gpu::GpuQuad| calls.set(calls.get() + 1));
    translate_display_list(&list, 10, 10, &mut sink);
    assert_eq!(calls.get(), 3, "FnSink fake backend saw every draw");
}

#[test]
fn gpu_translate_clip_entirely_outside_surface_suppresses_draws() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(50.0, 50.0, 10.0, 10.0),
        },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    assert!(
        translate_to_quads(&list, 20, 20).is_empty(),
        "a clip with no pixel coverage must not produce a draw"
    );
}

// ---------------------------------------------------------------------------
// Real GPU tests — ignored by default with an explicit reason.
// They panic (never silently pass) when no adapter is available.
// ---------------------------------------------------------------------------

fn surface_or_panic() -> GpuSurface {
    GpuSurface::with_default_adapter()
        .unwrap_or_else(|e| panic!("headless GPU adapter required but unavailable: {e}"))
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_fill_rect_readback_is_rgba() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![fill(1.0, 1.0, 2.0, 2.0, rgb(255, 0, 0))]);
    let px = surface.render(&list, 4, 4);
    assert_eq!(px.len(), 4 * 4 * 4);
    assert_eq!(&px[0..4], &[0, 0, 0, 0], "clear is transparent");
    let center = (2 * 4 + 2) * 4;
    assert_eq!(&px[center..center + 4], &[255, 0, 0, 255]);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_border_four_rects() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::DrawBorder {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        widths: EdgeF32 {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        },
        colors: BorderColors {
            top: rgb(255, 0, 0),
            right: rgb(0, 255, 0),
            bottom: rgb(0, 0, 255),
            left: rgb(255, 255, 0),
        },
    }]);
    let px = surface.render(&list, 8, 8);
    let at = |x: usize, y: usize| &px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
    assert_eq!(at(4, 0), &[255, 0, 0, 255]);
    assert_eq!(at(4, 7), &[0, 0, 255, 255]);
    assert_eq!(at(0, 4), &[255, 255, 0, 255]);
    assert_eq!(at(7, 4), &[0, 255, 0, 255]);
    assert_eq!(at(4, 4), &[0, 0, 0, 0], "border interior is untouched");
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_clip_is_a_scissor() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(2.0, 2.0, 2.0, 2.0),
        },
        fill(0.0, 0.0, 8.0, 8.0, rgb(0, 255, 0)),
    ]);
    let px = surface.render(&list, 8, 8);
    let at = |x: usize, y: usize| px[(y * 8 + x) * 4 + 3];
    assert_eq!(at(2, 2), 255);
    assert_eq!(at(3, 3), 255);
    assert_eq!(at(1, 2), 0, "outside the scissor stays clear");
    assert_eq!(at(4, 3), 0);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_layer_opacity_is_per_draw_alpha() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 4.0, 4.0, rgb(255, 255, 255)),
    ]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!(
        (120..=135).contains(&a),
        "0.5 alpha reads back near 128, got {a}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_image_is_textured_quad() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::DrawImage {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        image: image_quad(1, 1, [10, 20, 30, 255]),
        opacity: 1.0,
        filter: ImageFilter::Nearest,
    }]);
    let px = surface.render(&list, 4, 4);
    for chunk in px.chunks_exact(4) {
        assert_eq!(chunk, &[10, 20, 30, 255]);
    }
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_text_and_effects_are_skipped_not_faked() {
    let surface = surface_or_panic();
    let plain = DisplayList::from(vec![fill(0.0, 0.0, 4.0, 4.0, rgb(1, 2, 3))]);
    let with_extras = DisplayList::from(vec![
        DisplayCommand::DrawText {
            x: 0.0,
            y: 0.0,
            text: "abc".into(),
            font_size: 8.0,
            color: rgb(255, 255, 255),
        },
        DisplayCommand::DrawShadow {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            offset: (1.0, 1.0),
            blur: 2.0,
            spread: 0.0,
            color: rgb(0, 0, 0),
        },
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 2, 3)),
    ]);
    assert_eq!(
        surface.render(&plain, 4, 4),
        surface.render(&with_extras, 4, 4)
    );
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_rejects_unsupported_format_and_zero_size() {
    let (device, queue) = crate::gpu::backend::request_headless_device()
        .unwrap_or_else(|e| panic!("headless GPU adapter required but unavailable: {e}"));
    let surface = GpuSurface::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb);
    let err = surface
        .try_render(&DisplayList::new(), 2, 2)
        .expect_err("sRGB target format is not supported for raw RGBA readback");
    assert_eq!(
        err,
        GpuError::UnsupportedFormat(wgpu::TextureFormat::Rgba8UnormSrgb)
    );

    let surface = surface_or_panic();
    assert_eq!(
        surface.try_render(&DisplayList::new(), 0, 4),
        Err(GpuError::InvalidDimensions(0, 4))
    );
}
