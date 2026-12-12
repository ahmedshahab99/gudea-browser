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
use gudea_font::{CoverageMask, FontBook, TextStyle};
use gudea_layout::Rect;

use crate::display_list::{
    ColorStop, DisplayCommand, DisplayList, Gradient, ImageFilter, LinearGradient, RadialGradient,
    Transform,
};
use crate::gpu::translate::{
    build_gpu_passes, group_quads, lower_glyphs, translate_display_list, translate_to_quads,
    translate_to_quads_with_fonts, FnSink, FontContext, GlyphAtlas, GpuNode, GpuQuadKind,
    PlacedGlyph, GLYPH_ATLAS_HEIGHT, GLYPH_ATLAS_WIDTH, MAX_GRADIENT_STOPS,
};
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

fn coverage(seed: u8) -> Arc<CoverageMask> {
    Arc::new(CoverageMask {
        width: 2,
        height: 2,
        data: vec![seed, seed.wrapping_add(40), seed.wrapping_add(80), 255],
        left: 0.0,
        top: 0.0,
    })
}

fn linear(start: (f32, f32), end: (f32, f32), stops: Vec<ColorStop>) -> Gradient {
    Gradient::Linear(LinearGradient { start, end, stops })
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
    assert_eq!(quads[0].kind, GpuQuadKind::Solid);
    assert!(!quads[0].is_textured());
    assert_eq!(quads[0].scissor, None);
}

#[test]
fn gpu_translate_solid_color_alpha_is_folded_into_source_alpha() {
    let list = DisplayList::from(vec![fill(0.0, 0.0, 4.0, 4.0, rgba(255, 0, 0, 128))]);
    let quads = translate_to_quads(&list, 8, 8);
    assert!((quads[0].alpha - 128.0 / 255.0).abs() < 1e-6);
    assert_eq!(quads[0].color, rgb(255, 0, 0));
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

#[test]
fn gpu_translate_scissor_uses_pixel_centre_coverage() {
    let list = DisplayList::from(vec![fill(10.0, 20.0, 30.0, 40.0, rgb(1, 2, 3))]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].scissor, None, "unclipped draws carry no scissor");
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
    assert_eq!(quads.len(), 4);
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
            top: Color::TRANSPARENT,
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
fn gpu_translate_group_markers_replace_per_draw_alpha() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads.len(), 4);
    assert_eq!(quads[0].kind, GpuQuadKind::GroupBegin { opacity: 0.5 });
    assert_eq!(quads[1].kind, GpuQuadKind::Solid);
    assert_eq!(
        quads[1].alpha, 1.0,
        "group opacity must not be folded into child draws"
    );
    assert_eq!(quads[2].kind, GpuQuadKind::GroupEnd { opacity: 0.5 });
    assert_eq!(quads[3].alpha, 1.0);
}

#[test]
fn gpu_translate_nested_groups_keep_each_opacity() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::PushLayer { opacity: 0.25 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        DisplayCommand::PopLayer,
    ]);
    let quads = translate_to_quads(&list, 100, 100);
    assert_eq!(quads[0].kind, GpuQuadKind::GroupBegin { opacity: 0.5 });
    assert_eq!(quads[1].kind, GpuQuadKind::GroupBegin { opacity: 0.25 });
    assert_eq!(quads[2].alpha, 1.0);
    assert_eq!(quads[3].kind, GpuQuadKind::GroupEnd { opacity: 0.25 });
    assert_eq!(quads[4].kind, GpuQuadKind::GroupEnd { opacity: 0.5 });
}

#[test]
fn gpu_translate_zero_opacity_group_still_creates_offscreen_pass() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.0 },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
    ]);
    let quads = translate_to_quads(&list, 10, 10);
    assert_eq!(quads.len(), 3);
    let frame = build_gpu_passes(&quads, 10, 10);
    assert_eq!(frame.group_count, 1);
    assert!(frame.passes.iter().any(|p| p.target == 1 && p.clear));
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
    assert_eq!(quads[0].kind, GpuQuadKind::Image);
    assert_eq!(quads[0].filter, ImageFilter::Bilinear);
    assert_eq!(quads[0].rect, Rect::new(1.0, 2.0, 8.0, 9.0));
    assert_eq!(quads[0].image.as_deref(), Some(image.as_ref()));
}

#[test]
fn gpu_translate_image_alpha_is_command_opacity_not_group_alpha() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            image: image_quad(1, 1, [255, 255, 255, 255]),
            opacity: 0.8,
            filter: ImageFilter::Nearest,
        },
        DisplayCommand::PopLayer,
    ]);
    let quads = translate_to_quads(&list, 10, 10);
    assert!((quads[1].alpha - 0.8).abs() < 1e-6);
    let frame = build_gpu_passes(&quads, 10, 10);
    let composite = frame
        .passes
        .iter()
        .flat_map(|p| p.draws.iter())
        .find(|d| matches!(d.quad.kind, GpuQuadKind::GroupComposite { .. }))
        .expect("a group must be composited");
    assert!((composite.quad.alpha - 0.5).abs() < 1e-6);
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
fn gpu_translate_text_without_a_font_engine_is_skipped_not_faked() {
    let list = DisplayList::from(vec![DisplayCommand::DrawText {
        x: 0.0,
        y: 0.0,
        text: "hello".to_string(),
        font_size: 12.0,
        color: rgb(255, 255, 255),
    }]);
    assert!(
        translate_to_quads(&list, 100, 100).is_empty(),
        "no font engine means no text on the GPU path — documented, not blank pixels"
    );
}

#[test]
fn gpu_translate_glyph_atlas_caches_by_face_size_and_glyph() {
    let atlas = GlyphAtlas::new();
    let mask = coverage(200);
    let a = atlas.insert((7, 768, 42), &mask).expect("first insert");
    let b = atlas.insert((7, 768, 42), &mask).expect("cached insert");
    assert_eq!(a, b);
    assert_eq!(atlas.len(), 1);
    let c = atlas.insert((7, 832, 42), &mask).expect("different size");
    let d = atlas.insert((8, 768, 42), &mask).expect("different face");
    let e = atlas.insert((7, 768, 43), &mask).expect("different glyph");
    assert_ne!(c, a);
    assert_ne!(d, a);
    assert_ne!(e, a);
    assert_eq!(atlas.len(), 4);
    assert_eq!(atlas.overflow(), 0);
}

#[test]
fn gpu_translate_glyph_atlas_uv_tracks_insertion_order() {
    let atlas = GlyphAtlas::new();
    let first = atlas.insert((1, 1024, 1), &coverage(50)).expect("first");
    let second = atlas.insert((1, 1024, 2), &coverage(60)).expect("second");
    let r1 = atlas.rect_of(first).expect("first rect");
    let r2 = atlas.rect_of(second).expect("second rect");
    assert!(r2.x > r1.x, "shelf packing advances along x");
    let uv1 = atlas.uv_of(first).expect("first uv");
    let uv2 = atlas.uv_of(second).expect("second uv");
    assert!(uv2.0 > uv1.0);
    assert_eq!(uv1.0, r1.x as f32 / GLYPH_ATLAS_WIDTH as f32);
    assert_eq!(uv1.1, r1.y as f32 / GLYPH_ATLAS_HEIGHT as f32);
}

#[test]
fn gpu_translate_glyph_atlas_is_bounded() {
    let atlas = GlyphAtlas::new();
    // 40×40-byte masks cannot all fit in a 512×512 atlas; the rest must be
    // counted as overflow rather than growing memory without bound.
    let big = Arc::new(CoverageMask {
        width: 60,
        height: 60,
        data: vec![255; 3600],
        left: 0.0,
        top: 0.0,
    });
    for id in 0..200u32 {
        atlas.insert((1, 1024, id), &big);
    }
    assert!(!atlas.is_empty());
    assert!(atlas.overflow() > 0, "bounded atlas must report overflow");
    assert!(atlas.len() <= (GLYPH_ATLAS_WIDTH / 61 * GLYPH_ATLAS_HEIGHT / 61) as usize);
}

#[test]
fn gpu_translate_glyph_atlas_snapshot_is_white_rgb_with_coverage_alpha() {
    let atlas = GlyphAtlas::new();
    let idx = atlas.insert((1, 1024, 1), &coverage(100)).expect("insert");
    let rect = atlas.rect_of(idx).expect("entry");
    assert_eq!((rect.width, rect.height), (2, 2));
    let image = atlas.image_snapshot();
    let px = image.get_pixel(rect.x, rect.y);
    assert_eq!(&px.0, &[255, 255, 255, 100]);
    let uv = atlas.uv_of(idx).expect("uv");
    assert!(uv.0 >= 0.0 && uv.1 >= 0.0 && uv.2 <= 1.0 && uv.3 <= 1.0);
}

#[test]
fn gpu_translate_lower_glyphs_emits_textured_atlas_quads() {
    let atlas = Arc::new(GlyphAtlas::new());
    let glyphs = vec![PlacedGlyph {
        key: (1, 1024, 1),
        mask: coverage(180),
        rect: Rect::new(3.0, 4.0, 2.0, 2.0),
    }];
    let mut quads = Vec::new();
    lower_glyphs(&glyphs, &atlas, rgb(255, 0, 0), 1.0, None, &mut quads);
    assert_eq!(quads.len(), 1);
    assert!(quads[0].is_textured());
    assert_eq!(quads[0].rect, Rect::new(3.0, 4.0, 2.0, 2.0));
    assert_eq!(quads[0].color, rgb(255, 0, 0));
    assert!(matches!(quads[0].kind, GpuQuadKind::Text { glyph: 0, .. }));
    assert!(quads[0].uv.is_some());
}

#[test]
fn gpu_translate_lower_glyphs_reuses_cached_entries() {
    let atlas = Arc::new(GlyphAtlas::new());
    let glyphs = vec![
        PlacedGlyph {
            key: (1, 1024, 1),
            mask: coverage(10),
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
        },
        PlacedGlyph {
            key: (1, 1024, 1),
            mask: coverage(10),
            rect: Rect::new(4.0, 0.0, 2.0, 2.0),
        },
    ];
    let mut quads = Vec::new();
    lower_glyphs(&glyphs, &atlas, rgb(1, 1, 1), 1.0, None, &mut quads);
    assert_eq!(quads.len(), 2);
    assert_eq!(atlas.len(), 1);
    assert_eq!(quads[0].uv, quads[1].uv);
}

#[test]
fn gpu_translate_lower_glyphs_respects_empty_scissor() {
    let atlas = Arc::new(GlyphAtlas::new());
    let glyphs = vec![PlacedGlyph {
        key: (1, 1024, 1),
        mask: coverage(10),
        rect: Rect::new(0.0, 0.0, 2.0, 2.0),
    }];
    let mut quads = Vec::new();
    lower_glyphs(
        &glyphs,
        &atlas,
        rgb(1, 1, 1),
        1.0,
        Some(PixelRect::new(0, 0, 0, 0)),
        &mut quads,
    );
    assert!(quads.is_empty());
    assert_eq!(atlas.len(), 0, "clipped glyphs are not uploaded");
}

#[test]
fn gpu_translate_gradient_lowers_to_shader_quad_with_sorted_stops() {
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(1.0, 2.0, 8.0, 4.0),
        gradient: linear(
            (0.0, 0.0),
            (8.0, 0.0),
            vec![
                ColorStop {
                    offset: 1.0,
                    color: rgb(0, 0, 255),
                },
                ColorStop {
                    offset: 0.0,
                    color: rgb(255, 0, 0),
                },
            ],
        ),
        opacity: 0.5,
    }]);
    let quads = translate_to_quads(&list, 20, 20);
    assert_eq!(quads.len(), 1);
    assert!((quads[0].alpha - 0.5).abs() < 1e-6);
    let GpuQuadKind::Gradient {
        gradient,
        local_rect,
    } = &quads[0].kind
    else {
        panic!("expected a gradient quad");
    };
    assert_eq!(*local_rect, Rect::new(1.0, 2.0, 8.0, 4.0));
    let Gradient::Linear(g) = gradient.as_ref() else {
        panic!("expected a linear gradient");
    };
    assert_eq!(g.stops[0].color, rgb(255, 0, 0));
    assert_eq!(g.stops[1].color, rgb(0, 0, 255));
}

#[test]
fn gpu_translate_gradient_truncates_stops_to_shader_bound() {
    let stops = (0..20)
        .map(|i| ColorStop {
            offset: i as f32 / 20.0,
            color: rgb(i as u8, 0, 0),
        })
        .collect();
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        gradient: linear((0.0, 0.0), (10.0, 0.0), stops),
        opacity: 1.0,
    }]);
    let quads = translate_to_quads(&list, 10, 10);
    let GpuQuadKind::Gradient { gradient, .. } = &quads[0].kind else {
        panic!("expected a gradient quad");
    };
    let Gradient::Linear(g) = gradient.as_ref() else {
        panic!("linear");
    };
    assert_eq!(g.stops.len(), MAX_GRADIENT_STOPS);
}

#[test]
fn gpu_translate_gradient_respects_transform_bbox_and_clip() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushTransform {
            transform: Transform::translate(5.0, 0.0),
        },
        DisplayCommand::PushClip {
            rect: Rect::new(6.0, 0.0, 4.0, 10.0),
        },
        DisplayCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 4.0, 10.0),
            gradient: linear(
                (0.0, 0.0),
                (4.0, 0.0),
                vec![ColorStop {
                    offset: 0.0,
                    color: rgb(1, 1, 1),
                }],
            ),
            opacity: 1.0,
        },
    ]);
    let quads = translate_to_quads(&list, 20, 20);
    assert_eq!(quads[0].rect, Rect::new(5.0, 0.0, 4.0, 10.0));
    assert_eq!(quads[0].scissor, Some(PixelRect::new(6, 0, 4, 10)));
    let GpuQuadKind::Gradient { local_rect, .. } = &quads[0].kind else {
        panic!("gradient");
    };
    assert_eq!(*local_rect, Rect::new(0.0, 0.0, 4.0, 10.0));
}

#[test]
fn gpu_translate_gradient_zero_opacity_is_skipped() {
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        gradient: linear((0.0, 0.0), (10.0, 0.0), Vec::new()),
        opacity: 0.0,
    }]);
    assert!(translate_to_quads(&list, 10, 10).is_empty());
}

#[test]
fn gpu_translate_shadow_lowers_to_cpu_blurred_mask_quad() {
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(2.0, 2.0, 4.0, 4.0),
        offset: (1.0, 1.0),
        blur: 0.0,
        spread: 0.0,
        color: rgb(0, 0, 0),
    }]);
    let quads = translate_to_quads(&list, 16, 16);
    assert_eq!(quads.len(), 1);
    assert!(quads[0].is_textured());
    assert_eq!(quads[0].color, rgb(0, 0, 0));
    let GpuQuadKind::Shadow { mask } = &quads[0].kind else {
        panic!("expected a shadow mask quad");
    };
    // The CPU helper crops to the core expanded by `blur + 1` pixels, so a
    // blur-free shadow still carries a one-pixel margin for the blur kernel.
    assert_eq!(mask.dimensions(), (6, 6));
    assert_eq!(quads[0].rect, Rect::new(2.0, 2.0, 6.0, 6.0));
}

#[test]
fn gpu_translate_shadow_mask_uses_white_rgb_and_blurred_alpha() {
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(2.0, 2.0, 4.0, 4.0),
        offset: (0.0, 0.0),
        blur: 4.0,
        spread: 0.0,
        color: rgb(0, 0, 0),
    }]);
    let quads = translate_to_quads(&list, 16, 16);
    let GpuQuadKind::Shadow { mask } = &quads[0].kind else {
        panic!("shadow");
    };
    // The blur extends the cropped mask beyond the 4×4 core.
    assert!(mask.width() > 4 && mask.height() > 4);
    let center = mask.get_pixel(mask.width() / 2, mask.height() / 2);
    assert_eq!(&center.0[0..3], &[255, 255, 255]);
    let corner = mask.get_pixel(0, 0);
    assert!(center.0[3] > 0, "blur keeps coverage in the core");
    assert!(
        center.0[3] > corner.0[3],
        "blur must soften the edges: centre {} corner {}",
        center.0[3],
        corner.0[3]
    );
}

#[test]
fn gpu_translate_shadow_respects_clip_and_transparent_color() {
    let clipped = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(3.0, 3.0, 1.0, 1.0),
        },
        DisplayCommand::DrawShadow {
            rect: Rect::new(0.0, 0.0, 8.0, 8.0),
            offset: (0.0, 0.0),
            blur: 0.0,
            spread: 0.0,
            color: rgb(0, 0, 0),
        },
    ]);
    let quads = translate_to_quads(&clipped, 16, 16);
    assert_eq!(quads[0].scissor, Some(PixelRect::new(3, 3, 1, 1)));
    let invisible = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        offset: (0.0, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: Color::TRANSPARENT,
    }]);
    assert!(translate_to_quads(&invisible, 16, 16).is_empty());
}

#[test]
fn gpu_translate_group_quads_pairs_markers_into_tree() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 2.0, 2.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        fill(4.0, 4.0, 2.0, 2.0, rgb(2, 2, 2)),
    ]);
    let nodes = group_quads(&translate_to_quads(&list, 8, 8));
    assert_eq!(nodes.len(), 2);
    assert!(matches!(
        &nodes[0],
        GpuNode::Group {
            opacity,
            children,
            ..
        } if (*opacity - 0.5).abs() < 1e-6 && children.len() == 1
    ));
    assert!(matches!(&nodes[1], GpuNode::Draw(_)));
}

#[test]
fn gpu_translate_build_gpu_passes_uses_offscreen_target_then_composites() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.25 },
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
    ]);
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    assert_eq!(frame.group_count, 1);
    assert_eq!(frame.passes.len(), 4);
    let offscreen = frame
        .passes
        .iter()
        .find(|p| p.target == 1)
        .expect("offscreen pass");
    assert!(offscreen.clear);
    assert_eq!(offscreen.draws.len(), 1);
    let composite = frame
        .passes
        .iter()
        .flat_map(|p| p.draws.iter())
        .find(|d| matches!(d.quad.kind, GpuQuadKind::GroupComposite { group: 1 }))
        .expect("group composite draw");
    assert_eq!(composite.quad.rect, Rect::new(0.0, 0.0, 8.0, 8.0));
    assert!((composite.quad.alpha - 0.25).abs() < 1e-6);
}

#[test]
fn gpu_translate_group_composite_uses_clip_active_at_pop() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(1.0, 1.0, 4.0, 4.0),
        },
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 8.0, 8.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        DisplayCommand::PopClip,
    ]);
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    let composite = frame
        .passes
        .iter()
        .flat_map(|p| p.draws.iter())
        .find(|d| matches!(d.quad.kind, GpuQuadKind::GroupComposite { .. }))
        .expect("composite");
    assert_eq!(composite.quad.scissor, Some(PixelRect::new(1, 1, 4, 4)));
}

#[test]
fn gpu_translate_nested_groups_get_distinct_offscreen_targets() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 4.0, 4.0, rgb(1, 1, 1)),
        DisplayCommand::PopLayer,
        DisplayCommand::PopLayer,
    ]);
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    assert_eq!(frame.group_count, 2);
    let targets: std::collections::BTreeSet<usize> =
        frame.passes.iter().map(|p| p.target).collect();
    let expected: std::collections::BTreeSet<usize> = [0, 1, 2].into_iter().collect();
    assert_eq!(targets, expected);
}

#[test]
fn gpu_translate_vertex_ranges_are_contiguous_per_draw() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 2.0, 2.0, rgb(1, 1, 1)),
        fill(4.0, 4.0, 2.0, 2.0, rgb(2, 2, 2)),
        DisplayCommand::PopLayer,
    ]);
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    let starts: Vec<u32> = frame
        .passes
        .iter()
        .flat_map(|p| p.draws.iter())
        .map(|d| d.vertex_start)
        .collect();
    assert_eq!(starts, vec![0, 6, 12]);
}

#[test]
fn gpu_translate_unbalanced_group_end_is_not_faked() {
    let list = DisplayList::from(vec![
        DisplayCommand::PopLayer,
        fill(0.0, 0.0, 2.0, 2.0, rgb(1, 1, 1)),
    ]);
    let nodes = group_quads(&translate_to_quads(&list, 8, 8));
    assert_eq!(nodes.len(), 1);
    assert!(matches!(&nodes[0], GpuNode::Draw(_)));
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    assert_eq!(frame.group_count, 0);
}

#[test]
fn gpu_translate_group_end_without_begin_creates_no_offscreen_target() {
    let list = DisplayList::from(vec![
        DisplayCommand::PopLayer,
        DisplayCommand::PopLayer,
        fill(0.0, 0.0, 2.0, 2.0, rgb(1, 1, 1)),
    ]);
    let frame = build_gpu_passes(&translate_to_quads(&list, 8, 8), 8, 8);
    assert_eq!(frame.group_count, 0);
    assert!(frame.passes.iter().all(|p| p.target == 0));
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
        fill(2.0, 2.0, 4.0, 4.0, rgb(3, 3, 3)),
    ]);
    let mut sink = FnSink(|_quad: &crate::gpu::GpuQuad| calls.set(calls.get() + 1));
    translate_display_list(&list, 10, 10, &mut sink);
    assert_eq!(calls.get(), 3);
}

#[test]
fn gpu_translate_clip_entirely_outside_surface_suppresses_draws() {
    let list = DisplayList::from(vec![
        DisplayCommand::PushClip {
            rect: Rect::new(50.0, 50.0, 10.0, 10.0),
        },
        fill(0.0, 0.0, 10.0, 10.0, rgb(1, 1, 1)),
    ]);
    assert!(translate_to_quads(&list, 20, 20).is_empty());
}

// ---------------------------------------------------------------------------
// Real GPU tests — ignored by default with an explicit reason.
// They panic (never silently pass) when a required adapter/font is unavailable.
// ---------------------------------------------------------------------------

fn surface_or_panic() -> GpuSurface {
    GpuSurface::with_default_adapter()
        .unwrap_or_else(|e| panic!("headless GPU adapter required but unavailable: {e}"))
}

fn font_book_or_panic() -> FontBook {
    let book = FontBook::discover_system();
    assert!(
        !book.is_empty(),
        "system fonts required but none discovered"
    );
    book
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_fill_rect_readback_is_rgba() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![fill(1.0, 1.0, 2.0, 2.0, rgb(255, 0, 0))]);
    let px = surface.render(&list, 4, 4);
    assert_eq!(px.len(), 4 * 4 * 4);
    assert_eq!(&px[0..4], &[0, 0, 0, 0]);
    let center = (2 * 4 + 2) * 4;
    assert_eq!(&px[center..center + 4], &[255, 0, 0, 255]);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_solid_color_alpha_is_respected() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![fill(0.0, 0.0, 4.0, 4.0, rgba(255, 0, 0, 128))]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!((120..=135).contains(&a), "semi-transparent fill alpha {a}");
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
    assert_eq!(at(4, 4), &[0, 0, 0, 0]);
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
    assert_eq!(at(1, 2), 0);
    assert_eq!(at(4, 3), 0);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_group_opacity_is_true_group_compositing() {
    let surface = surface_or_panic();
    // Two overlapping opaque white rects inside a 0.5 layer. Per-draw alpha
    // would read ~191 in the overlap; real group opacity reads ~128.
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 4.0, 4.0, rgb(255, 255, 255)),
        fill(1.0, 1.0, 4.0, 4.0, rgb(255, 255, 255)),
        DisplayCommand::PopLayer,
    ]);
    let px = surface.render(&list, 8, 8);
    let at = |x: usize, y: usize| px[(y * 8 + x) * 4 + 3];
    assert!(
        (120..=135).contains(&at(2, 2)),
        "overlap alpha {}",
        at(2, 2)
    );
    assert!((120..=135).contains(&at(0, 0)), "single alpha {}", at(0, 0));
    assert_eq!(at(7, 7), 0);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_group_composite_keeps_clip_at_pop() {
    let surface = surface_or_panic();
    // The clip is pushed *inside* the layer, just before the pop: content
    // itself is unclipped, but the group composite must honour the pop-time
    // clip so only the right half of the offscreen texture is copied back.
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 1.0 },
        fill(0.0, 0.0, 8.0, 8.0, rgb(255, 0, 0)),
        DisplayCommand::PushClip {
            rect: Rect::new(4.0, 0.0, 4.0, 8.0),
        },
        DisplayCommand::PopLayer,
        DisplayCommand::PopClip,
    ]);
    let px = surface.render(&list, 8, 8);
    // Pixel (x, y) in an 8-wide RGBA buffer: index `(y * 8 + x) * 4 + ch`.
    let (top, left) = (0usize, 0usize);
    let right = 6usize;
    assert_eq!(
        px[(top * 8 + left) * 4 + 3],
        0,
        "left half was clipped at pop"
    );
    assert_eq!(
        px[(top * 8 + right) * 4],
        255,
        "right half shows group content"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_nested_group_opacity_multiplies_at_composite() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::PushLayer { opacity: 0.5 },
        fill(0.0, 0.0, 4.0, 4.0, rgb(255, 255, 255)),
        DisplayCommand::PopLayer,
        DisplayCommand::PopLayer,
    ]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!(
        (55..=75).contains(&a),
        "0.25 alpha reads back near 64, got {a}"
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
    for chunk in px.as_chunks::<4>().0 {
        assert_eq!(chunk, &[10, 20, 30, 255]);
    }
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_linear_gradient_is_shader_interpolated_in_srgb() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        gradient: linear(
            (0.0, 0.0),
            (4.0, 0.0),
            vec![
                ColorStop {
                    offset: 0.0,
                    color: rgb(0, 0, 0),
                },
                ColorStop {
                    offset: 1.0,
                    color: rgb(255, 255, 255),
                },
            ],
        ),
        opacity: 1.0,
    }]);
    let px = surface.render(&list, 4, 4);
    let at = |x: usize| px[(2 * 4 + x) * 4];
    assert!(at(0) < 80, "left end is near black: {}", at(0));
    assert!(at(3) > 175, "right end is near white: {}", at(3));
    assert!(at(1) > at(0) && at(2) > at(1), "monotone sRGB ramp");
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_radial_gradient_is_shader_interpolated() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        gradient: Gradient::Radial(RadialGradient {
            center: (4.0, 4.0),
            radius: 4.0,
            stops: vec![
                ColorStop {
                    offset: 0.0,
                    color: rgb(255, 0, 0),
                },
                ColorStop {
                    offset: 1.0,
                    color: rgb(0, 0, 0),
                },
            ],
        }),
        opacity: 1.0,
    }]);
    let px = surface.render(&list, 8, 8);
    let at = |x: usize, y: usize| px[(y * 8 + x) * 4];
    assert!(at(4, 4) > 200, "centre is red: {}", at(4, 4));
    assert!(at(0, 0) < 80, "corner is near black: {}", at(0, 0));
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_gradient_opacity_scales_alpha() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        gradient: linear(
            (0.0, 0.0),
            (4.0, 0.0),
            vec![ColorStop {
                offset: 0.0,
                color: rgb(255, 0, 0),
            }],
        ),
        opacity: 0.5,
    }]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!((120..=135).contains(&a), "gradient opacity alpha {a}");
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_gradient_inside_group_composites_with_group_opacity() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![
        DisplayCommand::PushLayer { opacity: 0.5 },
        DisplayCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 4.0, 4.0),
            gradient: linear(
                (0.0, 0.0),
                (4.0, 0.0),
                vec![ColorStop {
                    offset: 0.0,
                    color: rgb(255, 0, 0),
                }],
            ),
            opacity: 1.0,
        },
        DisplayCommand::PopLayer,
    ]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!((120..=135).contains(&a), "gradient group alpha {a}");
    // The blend equation stores `src.rgb * src.a` over a transparent clear,
    // so the readback red channel is scaled by the composited alpha.
    assert!(
        (120..=135).contains(&px[0]),
        "premultiplied readback {}",
        px[0]
    );
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_shadow_uses_cpu_blurred_mask_texture() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(2.0, 2.0, 4.0, 4.0),
        offset: (1.0, 1.0),
        blur: 0.0,
        spread: 0.0,
        color: rgb(255, 0, 0),
    }]);
    let px = surface.render(&list, 8, 8);
    let at = |x: usize, y: usize| &px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
    assert_eq!(at(2, 2), &[0, 0, 0, 0]);
    assert_eq!(at(6, 6), &[255, 0, 0, 255]);
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_shadow_blur_softens_edges() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(2.0, 2.0, 4.0, 4.0),
        offset: (0.0, 0.0),
        blur: 4.0,
        spread: 0.0,
        color: rgb(0, 0, 0),
    }]);
    let px = surface.render(&list, 12, 12);
    let at = |x: usize, y: usize| px[(y * 12 + x) * 4 + 3];
    assert_eq!(at(4, 4), 255, "shadow core is opaque");
    assert!(at(0, 0) < 255, "blur softens the edge");
}

#[test]
#[ignore = "requires a headless GPU adapter; run with --ignored only where a driver is available"]
fn gpu_render_shadow_color_alpha_scales_the_mask() {
    let surface = surface_or_panic();
    let list = DisplayList::from(vec![DisplayCommand::DrawShadow {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        offset: (0.0, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: rgba(0, 0, 0, 64),
    }]);
    let px = surface.render(&list, 4, 4);
    let a = px[3];
    assert!(
        (55..=75).contains(&a),
        "shadow colour alpha must scale coverage: {a}"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter AND system fonts; run with --ignored only on a host with both"]
fn gpu_render_text_uses_glyph_atlas_texture() {
    let book = font_book_or_panic();
    let surface = GpuSurface::with_default_adapter_and_fonts(
        book,
        TextStyle::new("sans-serif", 48.0).with_weight(700),
    )
    .unwrap_or_else(|e| panic!("headless GPU adapter required but unavailable: {e}"));
    let list = DisplayList::from(vec![DisplayCommand::DrawText {
        x: 2.0,
        y: 2.0,
        text: "Hello".to_string(),
        font_size: 48.0,
        color: rgb(255, 255, 255),
    }]);
    let px = surface.render(&list, 200, 80);
    assert!(
        px.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
        "CPU coverage masks uploaded to the atlas must draw text pixels"
    );
    assert!(
        px.as_chunks::<4>().0.iter().any(|p| p[3] > 0 && p[3] < 255),
        "coverage masks must produce grayscale antialiasing"
    );
}

#[test]
#[ignore = "requires a headless GPU adapter AND system fonts; run with --ignored only on a host with both"]
fn gpu_render_text_atlas_reuses_glyph_entries() {
    let book = font_book_or_panic();
    let style = TextStyle::new("sans-serif", 48.0);
    let list = DisplayList::from(vec![
        DisplayCommand::DrawText {
            x: 2.0,
            y: 2.0,
            text: "AB".to_string(),
            font_size: 48.0,
            color: rgb(255, 255, 255),
        },
        DisplayCommand::DrawText {
            x: 2.0,
            y: 2.0,
            text: "AB".to_string(),
            font_size: 48.0,
            color: rgb(255, 255, 255),
        },
    ]);
    let context = FontContext {
        book: &book,
        style: &style,
    };
    let quads = translate_to_quads_with_fonts(&list, 200, 80, Some(context));
    assert!(!quads.is_empty(), "font engine must produce glyph quads");
    let mut entries = 0usize;
    for quad in &quads {
        if let GpuQuadKind::Text { atlas, .. } = &quad.kind {
            entries = atlas.len();
            assert_eq!(atlas.overflow(), 0);
        }
    }
    assert!(
        entries > 0 && entries < quads.len(),
        "repeated glyphs must share atlas entries ({entries} entries / {} quads)",
        quads.len()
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
