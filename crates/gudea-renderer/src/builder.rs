//! Display-list construction from a laid-out [`LayoutBox`] tree.
//!
//! The builder walks the tree in CSS painting order and emits
//! [`DisplayCommand`]s:
//!
//! 1. **Background** — `background-color` filled over the box's border box
//!    (`background-clip: border-box` is the only mode in the frozen style
//!    contract); skipped when fully transparent.
//! 2. **Border** — [`DisplayCommand::DrawBorder`] on the border box with the
//!    box's resolved border widths and per-side [`ComputedStyle::border_color`]
//!    values (`border-color` flows end-to-end; the CSS initial value
//!    `currentColor` is resolved to the computed `color` in gudea-engine).
//!    Skipped when the widths are all zero or every side color is fully
//!    transparent. `border-style` is unmodeled: borders always paint as
//!    solid fills at the declared width (width-only — documented).
//! 3. **Clip** — boxes with `overflow != visible` recorded a clip rect
//!    ([`LayoutBox::clip_rect`], their padding box). A
//!    [`DisplayCommand::PushClip`] wraps the box's *content* (text runs and
//!    descendants) with the matching [`DisplayCommand::PopClip`]; the box's
//!    own background and border are painted unclipped, matching CSS (an
//!    overflow clip clips content and descendants, not the clipping box's
//!    own background/border).
//! 4. **Text** — [`DisplayCommand::DrawText`] per placed text fragment of
//!    `Text` and `Marker` boxes. gudea-layout duplicates fragments into
//!    `lines[].fragments` (the inline formatting context container) and into
//!    the `fragments` of ancestor inline boxes; painting from the leaf
//!    `Text`/`Marker` boxes only guarantees exactly-once emission with the
//!    right clip nesting.
//!    4a. **Images** — a replaced [`BoxKind::Image`] emits one
//!    [`DisplayCommand::DrawImage`] over its content box, using the decoded
//!    pixel handle attached by layout. A broken or missing handle emits the
//!    documented gray-with-red-cross placeholder instead; never a panic.
//! 5. **Children** — recursively, in document order. Sequential emission
//!    gives z order: later siblings paint above earlier ones.
//!
//! **Implemented and tested** (see `src/tests/`): everything above.
//! **Planned**: `z-index`/stacking contexts and positioned-element paint
//! order (painting is tree order), per-line inline border boxes,
//! backgrounds other than solid `background-color` (images, gradients),
//! `visibility: hidden`, list-style decorations.
//!
//! [`ComputedStyle`]: gudea_engine::style::ComputedStyle

use std::sync::Arc;

use gudea_layout::{BoxKind, LayoutBox};

use crate::display_list::{DisplayCommand, DisplayList, ImageFilter};
use crate::image::{placeholder_image, RgbaImage};

/// Builds [`DisplayList`]s from laid-out box trees.
pub struct DisplayListBuilder;

impl DisplayListBuilder {
    /// Builds the display list for the subtree rooted at `root`, in paint
    /// order.
    pub fn build(root: &LayoutBox) -> DisplayList {
        let mut list = DisplayList::new();
        paint_box(root, &mut list);
        list
    }
}

/// Convenience wrapper around [`DisplayListBuilder::build`].
pub fn build_display_list(root: &LayoutBox) -> DisplayList {
    DisplayListBuilder::build(root)
}

/// Paints one box and its subtree: background, border, clipped content
/// (text + children).
fn paint_box(b: &LayoutBox, out: &mut DisplayList) {
    // 1. Background over the border box (skipped when transparent).
    let bg = b.style.background_color;
    if bg.a > 0 {
        out.push(DisplayCommand::FillRect {
            rect: b.border_box,
            color: bg,
        });
    }

    // 2. Border on the border box, painted per side in `border-color`
    //    (see module docs).
    let widths = b.style.border_width;
    let has_border =
        widths.top > 0.0 || widths.right > 0.0 || widths.bottom > 0.0 || widths.left > 0.0;
    let colors = b.style.border_color;
    let any_visible =
        colors.top.a > 0 || colors.right.a > 0 || colors.bottom.a > 0 || colors.left.a > 0;
    if has_border && any_visible {
        out.push(DisplayCommand::DrawBorder {
            rect: b.border_box,
            widths,
            colors,
        });
    }

    // 3. Overflow clip around content and descendants.
    let clip = b.clip_rect;
    if let Some(rect) = clip {
        out.push(DisplayCommand::PushClip { rect });
    }

    // 4. Text runs of leaf text boxes (see module docs: exactly-once rule).
    if matches!(b.kind, BoxKind::Text | BoxKind::Marker) {
        for fragment in &b.fragments {
            out.push(DisplayCommand::DrawText {
                x: fragment.x,
                y: fragment.y,
                text: fragment.text.clone(),
                font_size: fragment.font_size,
                color: b.style.color,
            });
        }
    }

    // 4a. Replaced image content over the box's content box. The handle is
    //     an opaque Any attached by gudea-layout; downcast failure is treated
    //     exactly like a broken image (placeholder), never a panic.
    //     Exception: `<canvas>` boxes (synthetic cache key prefix) with no
    //     handle paint **nothing** — an unpainted canvas is transparent,
    //     not a broken image.
    if let Some(img) = &b.image {
        let rect = b.content_box;
        let w = rect.width.max(0.0) as u32;
        let h = rect.height.max(0.0) as u32;
        let is_canvas = img.src.starts_with(gudea_layout::CANVAS_CACHE_KEY_PREFIX);
        let pixels = img
            .handle
            .as_ref()
            .and_then(|handle| handle.downcast_ref::<Arc<RgbaImage>>())
            .cloned();
        match pixels {
            Some(pixels) => out.push(DisplayCommand::DrawImage {
                rect,
                image: pixels,
                opacity: 1.0,
                filter: ImageFilter::Bilinear,
            }),
            None if is_canvas => {}
            None => out.push(DisplayCommand::DrawImage {
                rect,
                image: placeholder_image(w, h),
                opacity: 1.0,
                filter: ImageFilter::Bilinear,
            }),
        }
    }

    // 5. Children in document order (later siblings paint above).
    for child in &b.children {
        paint_box(child, out);
    }

    if clip.is_some() {
        out.push(DisplayCommand::PopClip);
    }
}
