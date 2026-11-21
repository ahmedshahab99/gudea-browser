//! End-to-end tests: LayoutBox/ComputedStyle values constructed directly
//! (no StyleEngine::compute — the renderer consumes laid-out trees), run
//! through the builder and rasterizer, with exact pixel assertions.

use gudea_engine::style::{BorderColors, Color, ComputedStyle, OverflowMode};
use gudea_layout::{BoxKind, Rect};

use crate::builder::build_display_list;
use crate::display_list::DisplayCommand;
use crate::image::{render_to_canvas, render_to_file};

use super::{assert_px, fragment, make_box, rgb, rgba, style_with};

/// A styled tree (backgrounds, border, text) paints at the documented
/// positions: border strip, padding gap, child fill, glyph pixels.
#[test]
fn end_to_end_styled_tree_pixels() {
    // Root: white background, 2px black border (border color = currentColor).
    let root_style = style_with(rgb(255, 255, 255), rgb(0, 0, 0), 2.0);
    let mut root = make_box(BoxKind::Block, root_style, Rect::new(0.0, 0.0, 40.0, 30.0));

    // Child: opaque red block, no border.
    let child_style = style_with(rgb(255, 0, 0), Color::TRANSPARENT, 0.0);
    root.children.push(make_box(
        BoxKind::Block,
        child_style,
        Rect::new(4.0, 4.0, 12.0, 8.0),
    ));

    // Text run "HI" at (4, 16), micro-font scale 1 (font_size 7).
    let text_style = style_with(Color::TRANSPARENT, rgb(0, 0, 0), 0.0);
    let mut text = make_box(BoxKind::Text, text_style, Rect::new(4.0, 16.0, 12.0, 7.0));
    text.fragments.push(fragment(4.0, 16.0, "HI", 7.0));
    root.children.push(text);

    let list = build_display_list(&root);
    assert_eq!(list.len(), 4, "root bg, root border, child bg, text");
    assert!(matches!(
        list.commands()[0],
        DisplayCommand::FillRect { .. }
    ));
    assert!(matches!(
        list.commands()[1],
        DisplayCommand::DrawBorder { .. }
    ));
    assert!(matches!(
        list.commands()[2],
        DisplayCommand::FillRect { .. }
    ));
    assert!(matches!(
        list.commands()[3],
        DisplayCommand::DrawText { .. }
    ));

    let canvas = render_to_canvas(&list, 40, 30, Some(rgb(255, 255, 255)));

    // Border (2px, painted in currentColor = black).
    assert_px(&canvas, 0, 0, rgb(0, 0, 0));
    assert_px(&canvas, 39, 29, rgb(0, 0, 0));
    // Padding gap between border and child.
    assert_px(&canvas, 2, 2, rgb(255, 255, 255));
    // Child fill: border box (4,4,12,8) → x ∈ [4,16), y ∈ [4,12).
    assert_px(&canvas, 5, 5, rgb(255, 0, 0));
    assert_px(&canvas, 15, 11, rgb(255, 0, 0));
    assert_px(&canvas, 16, 5, rgb(255, 255, 255));
    assert_px(&canvas, 5, 12, rgb(255, 255, 255));

    // Text "HI" at (4, 16): 'H' = 10001/…/11111/…, 'I' at x = 10.
    assert_px(&canvas, 4, 16, rgb(0, 0, 0)); // H row 0, col 0
    assert_px(&canvas, 5, 16, rgb(255, 255, 255)); // H row 0, col 1
    assert_px(&canvas, 4, 19, rgb(0, 0, 0)); // H crossbar row 3
    assert_px(&canvas, 6, 19, rgb(0, 0, 0));
    assert_px(&canvas, 10, 16, rgb(255, 255, 255)); // I row 0, col 0
    assert_px(&canvas, 11, 16, rgb(0, 0, 0)); // I row 0, col 1
    assert_px(&canvas, 12, 17, rgb(0, 0, 0)); // I row 1, col 2
}

/// Overflow clipping clips descendants: pixels outside the clip rect are
/// untouched even though the child's background covers them.
#[test]
fn end_to_end_overflow_clip() {
    let root_style = ComputedStyle {
        overflow_x: OverflowMode::Hidden,
        overflow_y: OverflowMode::Hidden,
        ..style_with(Color::TRANSPARENT, Color::TRANSPARENT, 0.0)
    };
    let mut root = make_box(BoxKind::Block, root_style, Rect::new(0.0, 0.0, 24.0, 24.0));
    root.clip_rect = Some(Rect::new(2.0, 2.0, 16.0, 16.0)); // padding box

    let child_style = style_with(rgb(255, 0, 0), Color::TRANSPARENT, 0.0);
    root.children.push(make_box(
        BoxKind::Block,
        child_style,
        Rect::new(0.0, 0.0, 24.0, 24.0),
    ));

    let list = build_display_list(&root);
    assert_eq!(list.len(), 3);
    assert!(matches!(
        list.commands()[0],
        DisplayCommand::PushClip {
            rect
        } if rect == Rect::new(2.0, 2.0, 16.0, 16.0)
    ));
    assert!(matches!(
        list.commands()[1],
        DisplayCommand::FillRect { .. }
    ));
    assert!(matches!(list.commands()[2], DisplayCommand::PopClip));

    let canvas = render_to_canvas(&list, 24, 24, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 2, 2, rgb(255, 0, 0));
    assert_px(&canvas, 17, 17, rgb(255, 0, 0));
    assert_px(&canvas, 1, 1, rgb(255, 255, 255));
    assert_px(&canvas, 18, 18, rgb(255, 255, 255));
    assert_px(&canvas, 2, 18, rgb(255, 255, 255));
    assert_px(&canvas, 18, 2, rgb(255, 255, 255));
    assert_px(&canvas, 0, 0, rgb(255, 255, 255));
}

/// A styled-less tree (ComputedStyle::default everywhere) paints only its
/// text — no background, no border commands.
#[test]
fn end_to_end_default_style_tree() {
    let style = ComputedStyle::default(); // transparent bg, black text, no border
    let mut root = make_box(BoxKind::Block, style, Rect::new(0.0, 0.0, 30.0, 20.0));
    let mut text = make_box(BoxKind::Text, style, Rect::new(2.0, 2.0, 12.0, 7.0));
    text.fragments.push(fragment(2.0, 2.0, "A", 7.0));
    root.children.push(text);

    let list = build_display_list(&root);
    assert_eq!(list.len(), 1);
    assert!(matches!(
        list.commands()[0],
        DisplayCommand::DrawText { .. }
    ));

    let canvas = render_to_canvas(&list, 30, 20, Some(rgb(255, 255, 255)));
    // 'A' = 01110/10001/10001/11111/10001/10001/10001 at (2, 2).
    assert_px(&canvas, 3, 2, rgb(0, 0, 0));
    assert_px(&canvas, 2, 2, rgb(255, 255, 255));
    assert_px(&canvas, 4, 5, rgb(0, 0, 0)); // crossbar row 3 → y = 5
    assert_px(&canvas, 15, 15, rgb(255, 255, 255)); // nothing else painted
}

/// Smoke: a built display list rendered to PPM and PNG files on disk
/// (temp dir — no binary artifacts committed).
#[test]
fn end_to_end_render_smoke_files() {
    let root_style = style_with(rgb(240, 240, 240), rgb(0, 0, 0), 1.0);
    let mut root = make_box(BoxKind::Block, root_style, Rect::new(0.0, 0.0, 16.0, 16.0));
    let child_style = style_with(rgba(255, 0, 0, 128), Color::TRANSPARENT, 0.0);
    root.children.push(make_box(
        BoxKind::Block,
        child_style,
        Rect::new(2.0, 2.0, 12.0, 12.0),
    ));

    let list = build_display_list(&root);
    let dir = std::env::temp_dir().join("gudea-renderer-tests");
    let ppm = dir.join("e2e_smoke.ppm");
    let png = dir.join("e2e_smoke.png");
    render_to_file(&list, 16, 16, Some(rgb(255, 255, 255)), &ppm).expect("write ppm");
    render_to_file(&list, 16, 16, Some(rgb(255, 255, 255)), &png).expect("write png");
    assert!(std::fs::metadata(&ppm).expect("ppm exists").len() > 0);
    assert!(std::fs::metadata(&png).expect("png exists").len() > 0);

    // The rendered pixels match the alpha-blend arithmetic: child
    // (255,0,0,128) over the root's (240,240,240) background —
    // r = 255·(128/255) + 240·(127/255) = 247.5 → 248;
    // g/b = 240·(127/255) = 119.5 → 120.
    let canvas = render_to_canvas(&list, 16, 16, Some(rgb(255, 255, 255)));
    assert_px(&canvas, 3, 3, rgb(248, 120, 120));
    assert_px(&canvas, 1, 1, rgb(240, 240, 240)); // root background
    assert_px(&canvas, 0, 5, rgb(0, 0, 0)); // root border
}

/// Per-side `border_color` on a directly built `ComputedStyle` renders as
/// declared: sampled border pixels carry that side's color.
#[test]
fn end_to_end_per_side_border_colors() {
    let mut style = style_with(Color::TRANSPARENT, Color::TRANSPARENT, 2.0);
    style.border_color = BorderColors {
        top: rgb(255, 0, 0),
        right: rgb(0, 255, 0),
        bottom: rgb(0, 0, 255),
        left: rgb(255, 255, 0),
    };
    let box_ = make_box(BoxKind::Block, style, Rect::new(0.0, 0.0, 20.0, 20.0));

    let list = build_display_list(&box_);
    assert_eq!(list.len(), 1, "one DrawBorder, transparent background");

    let canvas = render_to_canvas(&list, 20, 20, Some(rgb(255, 255, 255)));
    // Top edge strip (y 0..2) is red.
    assert_px(&canvas, 10, 0, rgb(255, 0, 0));
    assert_px(&canvas, 5, 1, rgb(255, 0, 0));
    // Right edge strip (x 18..20) is green.
    assert_px(&canvas, 19, 10, rgb(0, 255, 0));
    assert_px(&canvas, 18, 15, rgb(0, 255, 0));
    // Bottom edge strip (y 18..20) is blue.
    assert_px(&canvas, 10, 19, rgb(0, 0, 255));
    assert_px(&canvas, 5, 18, rgb(0, 0, 255));
    // Left edge strip (x 0..2) is yellow.
    assert_px(&canvas, 0, 10, rgb(255, 255, 0));
    assert_px(&canvas, 1, 15, rgb(255, 255, 0));
    // Interior is untouched.
    assert_px(&canvas, 10, 10, rgb(255, 255, 255));
}
