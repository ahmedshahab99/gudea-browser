//! Positioning: relative offsets, absolute/fixed boxes, clip rects.
//!
//! Documented simplifications:
//! * The *static position* of an absolutely positioned box (when `left`/`top`
//!   are `auto`) is the top-left of its containing block's padding box.
//! * `position: fixed` boxes are laid out against the viewport rectangle,
//!   exactly like absolute boxes against their containing block.
//! * Percentage offsets of relatively positioned boxes resolve against the
//!   content box of their containing block; percentage insets of absolute
//!   boxes resolve against the containing block's padding box (CSS rules).

use gudea_engine::style::{PositionMode, SizeValue};

use crate::block::{self, ContainingBlock, WidthMode};
use crate::constraints::clamp_axis;
use crate::geometry::{
    resolve_px, shrink_to_fit, specified_content_height, specified_content_width, Rect,
};
use crate::model::LayoutBox;
use crate::text::TextMeasurer;

/// Positioning context carried down the tree walk.
pub(crate) struct PosCtx {
    /// Content-box width/height of the in-flow containing block, used to
    /// resolve percentage offsets of relatively positioned boxes.
    pub relative_w: f32,
    pub relative_h: f32,
    /// Padding box of the nearest positioned ancestor (or the initial
    /// containing block): the containing block of absolute descendants.
    pub abs_cb: Rect,
}

/// Applies relative offsets and positions all out-of-flow descendants.
///
/// Must run after normal-flow layout; coordinates are final absolute values.
pub(crate) fn positioning_pass(
    b: &mut LayoutBox,
    ctx: &PosCtx,
    measurer: &dyn TextMeasurer,
    viewport: &Rect,
) {
    // 1. Relative offsets are applied after layout, shifting the subtree.
    if b.style.position == PositionMode::Relative {
        let dx = offset(b.style.left, b.style.right, ctx.relative_w);
        let dy = offset(b.style.top, b.style.bottom, ctx.relative_h);
        b.translate(dx, dy);
    }

    // 2. Positioned boxes become the containing block of their descendants.
    let positioned = matches!(
        b.style.position,
        PositionMode::Relative | PositionMode::Absolute | PositionMode::Fixed
    );
    let inner = PosCtx {
        relative_w: b.content_box.width,
        relative_h: b.content_box.height,
        abs_cb: if positioned {
            b.padding_box
        } else {
            ctx.abs_cb
        },
    };

    for child in b.children.iter_mut() {
        if child.is_out_of_flow() {
            let cb = if child.style.position == PositionMode::Fixed {
                *viewport
            } else {
                inner.abs_cb
            };
            layout_abspos(child, &cb, measurer);
            let innermost = PosCtx {
                relative_w: child.content_box.width,
                relative_h: child.content_box.height,
                abs_cb: child.padding_box,
            };
            positioning_pass(child, &innermost, measurer, viewport);
        } else {
            positioning_pass(child, &inner, measurer, viewport);
        }
    }
}

/// Records clip rects for boxes with `overflow != visible` (the clip region
/// is the padding box).
pub(crate) fn apply_clip_rects(b: &mut LayoutBox) {
    use gudea_engine::style::OverflowMode;
    if b.style.overflow_x != OverflowMode::Visible || b.style.overflow_y != OverflowMode::Visible {
        b.clip_rect = Some(b.padding_box);
    }
    for child in b.children.iter_mut() {
        apply_clip_rects(child);
    }
}

/// The relative offset of a pair of insets: the start-side value wins when
/// both are non-`auto` (LTR: `left`/`top`).
fn offset(first: SizeValue, second: SizeValue, basis: f32) -> f32 {
    if let Some(v) = resolve_px(first, basis) {
        return v;
    }
    if let Some(v) = resolve_px(second, basis) {
        return -v;
    }
    0.0
}

/// Lays out an absolutely positioned box against the padding box `cb` of its
/// containing block (the viewport for `position: fixed`), solving the
/// CSS 2.1 seven-value equation in simplified form (documented above).
fn layout_abspos(b: &mut LayoutBox, cb: &Rect, measurer: &dyn TextMeasurer) {
    let style = b.style;
    let pad = style.padding;
    let bw = style.border_width;
    let border_pad_h = bw.left + pad.left + pad.right + bw.right;
    let border_pad_v = bw.top + pad.top + pad.bottom + bw.bottom;

    let left = resolve_px(style.left, cb.width);
    let right = resolve_px(style.right, cb.width);
    let top = resolve_px(style.top, cb.height);
    let bottom = resolve_px(style.bottom, cb.height);
    let ml = resolve_px(style.margin.left, cb.width);
    let mr = resolve_px(style.margin.right, cb.width);
    // Percentage margins resolve against the containing block *width*.
    let mt = resolve_px(style.margin.top, cb.width);
    let mb = resolve_px(style.margin.bottom, cb.width);
    let ml_u = ml.unwrap_or(0.0);
    let mr_u = mr.unwrap_or(0.0);
    let mt_u = mt.unwrap_or(0.0);
    let mb_u = mb.unwrap_or(0.0);

    let content_w_spec = specified_content_width(&style, cb.width, border_pad_h);
    let content_h_spec = specified_content_height(&style, Some(cb.height), border_pad_v);

    // ---- horizontal solve ----
    let (content_width, border_x) = match (content_w_spec, left, right) {
        (Some(cw), _, _) => {
            let border_w = cw + border_pad_h;
            let bx = match (left, right) {
                (Some(l), Some(r)) => {
                    if ml.is_none() && mr.is_none() {
                        let d = cb.width - l - r - border_w;
                        let extra = if d >= 0.0 { d / 2.0 } else { 0.0 };
                        cb.x + l + extra
                    } else {
                        // Overconstrained: ignore `right` (LTR).
                        cb.x + l + ml_u
                    }
                }
                (Some(l), None) => cb.x + l + ml_u,
                (None, Some(r)) => cb.x + cb.width - r - mr_u - border_w,
                (None, None) => cb.x + ml_u,
            };
            (cw, bx)
        }
        (None, l, r) => {
            if let (Some(l), Some(r)) = (l, r) {
                // Both insets specified: width fills between them.
                let cw = (cb.width - l - r - ml_u - mr_u - border_pad_h).max(0.0);
                (cw, cb.x + l + ml_u)
            } else {
                // Shrink-to-fit.
                let avail =
                    (cb.width - l.unwrap_or(0.0) - r.unwrap_or(0.0) - ml_u - mr_u - border_pad_h)
                        .max(0.0);
                let (min_c, max_c) = crate::inline::preferred_widths(b, measurer, avail);
                let cw = shrink_to_fit(min_c, max_c, avail);
                let border_w = cw + border_pad_h;
                let bx = match (l, r) {
                    (Some(l), _) => cb.x + l + ml_u,
                    (None, Some(r)) => cb.x + cb.width - r - mr_u - border_w,
                    (None, None) => cb.x + ml_u,
                };
                (cw, bx)
            }
        }
    };

    // `WidthMode::Explicit` skips the clamp inside `layout_block` (the caller
    // is responsible for using its own percentage basis), so apply the
    // min/max width constraints here against the absolute containing block.
    let content_width = clamp_axis(
        &style,
        b.extras.constraints,
        content_width,
        Some(cb.width),
        border_pad_h,
        true,
    );

    // ---- vertical solve (height auto + both insets => fill) ----
    let forced_content_height = if content_h_spec.is_none() {
        match (top, bottom) {
            (Some(t), Some(bt)) => Some((cb.height - t - bt - mt_u - mb_u - border_pad_v).max(0.0)),
            _ => None,
        }
    } else {
        None
    };

    let cb_block = ContainingBlock {
        x: cb.x,
        width: cb.width,
        height: Some(cb.height),
    };
    let width_mode = WidthMode::Explicit {
        content_width,
        border_x,
        margin_left: ml_u,
        margin_right: mr_u,
    };
    // Out-of-flow boxes: their own margins never collapse with children.
    let m = block::layout_block(
        b,
        &cb_block,
        width_mode,
        forced_content_height,
        false,
        measurer,
    );

    let bh = m.border_box_height;
    let border_y = match (top, bottom) {
        (Some(t), Some(bt)) => {
            if mt.is_none() && mb.is_none() {
                let d = cb.height - t - bt - bh;
                let extra = if d >= 0.0 { d / 2.0 } else { 0.0 };
                cb.y + t + extra
            } else {
                cb.y + t + mt_u
            }
        }
        (Some(t), None) => cb.y + t + mt_u,
        (None, Some(bt)) => cb.y + cb.height - bt - mb_u - bh,
        (None, None) => cb.y + mt_u,
    };
    b.place_at(b.border_box.x, border_y);
}
