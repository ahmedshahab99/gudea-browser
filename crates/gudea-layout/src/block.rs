//! Block formatting context: width/height resolution and margin collapsing.
//!
//! Coordinate convention used inside this module (see the crate docs):
//! after [`layout_block`] returns, the box's subtree has final absolute `x`
//! coordinates but `y` coordinates relative to the box's own border-box top
//! (the box's `border_box.y` is `0.0`). The caller places the box with
//! [`crate::model::LayoutBox::place_at`], which shifts the whole subtree.

use gudea_engine::style::{BoxSizing, SizeValue};

use crate::constraints::clamp_axis;
use crate::geometry::{
    resolve_or_zero, shrink_to_fit, specified_content_height, specified_content_width, Rect,
};
use crate::model::{BoxKind, LayoutBox};
use crate::text::TextMeasurer;

/// The containing block a box is laid out against (content-box coordinates).
pub(crate) struct ContainingBlock {
    /// Absolute x of the containing block's content-box left edge.
    pub x: f32,
    /// Content width of the containing block.
    pub width: f32,
    /// Content height of the containing block, or `None` when it is `auto`
    /// (percentage heights then compute to `auto`).
    pub height: Option<f32>,
}

/// How the horizontal size of a box is determined.
#[derive(Debug, Clone, Copy)]
pub(crate) enum WidthMode {
    /// Normal flow: `width: auto` fills the containing block; auto margins
    /// absorb leftover space and center when both are auto.
    Fill,
    /// Like [`WidthMode::Fill`], but `width: auto` resolves to shrink-to-fit
    /// and auto margins compute to zero (atomic inline boxes).
    ShrinkToFit,
    /// Horizontal geometry fully pre-solved by the caller (the absolute
    /// positioning seven-value equation).
    Explicit {
        content_width: f32,
        border_x: f32,
        margin_left: f32,
        margin_right: f32,
    },
}

/// Layout output of one block box, before its parent places it.
pub(crate) struct BlockMetrics {
    /// Used top margin, including margins collapsed through children.
    pub margin_top: f32,
    /// Used bottom margin, including margins collapsed through children.
    pub margin_bottom: f32,
    /// Height of the border box.
    pub border_box_height: f32,
    /// `true` when the box has no content and its top and bottom margins are
    /// adjoining: they collapse through the box entirely.
    pub collapsible: bool,
    /// Lowest bottom edge of left floats in this formatting context,
    /// relative to this box's border-box top (`0.0` when none). Used by
    /// siblings' `clear: left|both`.
    pub float_bottom_left: f32,
    /// Lowest bottom edge of right floats in this formatting context.
    pub float_bottom_right: f32,
}

/// Lays out a block-level box with its border-box top-left at `(border_x, 0)`.
///
/// `forced_content_height` overrides the computed content height (used by
/// absolutely positioned boxes solved against both `top` and `bottom`).
/// `allow_margin_collapse` is `false` for out-of-flow boxes: their own
/// margins never collapse with their children.
pub(crate) fn layout_block(
    b: &mut LayoutBox,
    cb: &ContainingBlock,
    width_mode: WidthMode,
    forced_content_height: Option<f32>,
    allow_margin_collapse: bool,
    measurer: &dyn TextMeasurer,
) -> BlockMetrics {
    let style = b.style;
    let pad = style.padding;
    let bw = style.border_width;
    let border_pad_h = bw.left + pad.left + pad.right + bw.right;
    let border_pad_v = bw.top + pad.top + pad.bottom + bw.bottom;

    // Replaced images substitute intrinsic/HTML-attribute sizes for CSS
    // `auto` dimensions, preserving the aspect ratio when only one axis is
    // given (see `image::image_content_size`). Author CSS wins.
    let image_size = b.image.as_ref().map(|img| {
        crate::image::image_content_size(
            img,
            specified_content_width(&style, cb.width, border_pad_h),
            specified_content_height(&style, cb.height, border_pad_v),
            border_pad_h,
            border_pad_v,
            style.box_sizing == BoxSizing::BorderBox,
        )
    });

    // ---- horizontal geometry (CSS 2.1 §10.3.3) ----
    let explicit = match width_mode {
        WidthMode::Explicit {
            content_width,
            border_x,
            margin_left,
            margin_right,
        } => Some((content_width, margin_left, margin_right, border_x)),
        _ => None,
    };
    let shrink = matches!(width_mode, WidthMode::ShrinkToFit);
    let (content_width, _margin_left, _margin_right, border_x) = match explicit {
        Some(e) => e,
        None => {
            let mut specified = specified_content_width(&style, cb.width, border_pad_h);
            if let Some((Some(w), _)) = image_size {
                specified = Some(w);
            }
            // Clamp the specified content width *before* auto margins are
            // solved, so `min/max-width` participates with its used value in
            // the over-constraint equation (CSS 2.1 §10.3.3). Margins are not
            // part of the constraint.
            if let Some(cw) = specified {
                specified = Some(clamp_axis(
                    &style,
                    b.extras.constraints,
                    cw,
                    Some(cb.width),
                    border_pad_h,
                    true,
                ));
            }
            let ml_spec = resolve_or_zero(style.margin.left, cb.width);
            let mr_spec = resolve_or_zero(style.margin.right, cb.width);
            let ml_auto = matches!(style.margin.left, SizeValue::Auto);
            let mr_auto = matches!(style.margin.right, SizeValue::Auto);
            match specified {
                Some(cw) => {
                    let d = cb.width - (ml_spec + border_pad_h + cw + mr_spec);
                    let (ml, mr) = if ml_auto && mr_auto {
                        if d >= 0.0 {
                            (d / 2.0, d / 2.0)
                        } else {
                            (0.0, d)
                        }
                    } else if ml_auto {
                        (d, mr_spec)
                    } else if mr_auto {
                        (ml_spec, d)
                    } else {
                        // Over/under-constrained: adjust the right margin (LTR).
                        (ml_spec, mr_spec + d)
                    };
                    (cw, ml, mr, cb.x + ml)
                }
                None if shrink => {
                    let avail = (cb.width - ml_spec - mr_spec - border_pad_h).max(0.0);
                    let (min_c, max_c) = crate::inline::preferred_widths(b, measurer, cb.width);
                    (
                        shrink_to_fit(min_c, max_c, avail),
                        ml_spec,
                        mr_spec,
                        cb.x + ml_spec,
                    )
                }
                None => {
                    // `width: auto` fills the containing block; auto margins
                    // compute to zero here (they only center sized boxes).
                    let cw = (cb.width - ml_spec - mr_spec - border_pad_h).max(0.0);
                    (cw, ml_spec, mr_spec, cb.x + ml_spec)
                }
            }
        }
    };
    // Min/max width clamps the computed *content* size after `box-sizing`.
    // For `border-box`, `clamp_axis` subtracts `border_pad_h` from the limit.
    // Callers of `WidthMode::Explicit` (flex, grid, absolute positioning)
    // clamp against their own containing block; re-clamping here would apply
    // the wrong percentage basis (e.g. the container width instead of a grid
    // item's area width), so they are trusted to have done it already.
    let content_width = if explicit.is_some() {
        content_width
    } else {
        clamp_axis(
            &style,
            b.extras.constraints,
            content_width,
            Some(cb.width),
            border_pad_h,
            true,
        )
    };

    // ---- vertical geometry ----
    let content_h_spec = forced_content_height.or_else(|| {
        image_size
            .and_then(|(_, h)| h)
            .or_else(|| specified_content_height(&style, cb.height, border_pad_v))
    });

    let content_top = bw.top + pad.top;
    b.border_box = Rect::new(border_x, 0.0, content_width + border_pad_h, 0.0);
    b.padding_box = Rect::new(
        border_x + bw.left,
        bw.top,
        content_width + pad.left + pad.right,
        0.0,
    );
    b.content_box = Rect::new(
        border_x + bw.left + pad.left,
        content_top,
        content_width,
        0.0,
    );

    let spec_margin_top = resolve_or_zero(style.margin.top, cb.width);
    let spec_margin_bottom = resolve_or_zero(style.margin.bottom, cb.width);

    // Classify in-flow children (out-of-flow boxes are positioned later).
    let in_flow: Vec<usize> = (0..b.children.len())
        .filter(|&i| !b.children[i].is_out_of_flow())
        .collect();
    let has_block = in_flow.iter().any(|&i| b.children[i].is_block_level());
    let has_inline = in_flow.iter().any(|&i| b.children[i].is_inline_level());

    let collapse_top_through = allow_margin_collapse && pad.top == 0.0 && bw.top == 0.0;
    let collapse_bottom_through =
        allow_margin_collapse && pad.bottom == 0.0 && bw.bottom == 0.0 && content_h_spec.is_none();

    // Flex and grid containers establish an independent formatting context:
    // item margins never collapse with the container's own margins.
    let is_flex_container = matches!(b.kind, BoxKind::Flex | BoxKind::InlineFlex);
    let is_grid_container = matches!(b.kind, BoxKind::Grid | BoxKind::InlineGrid);
    // Tables establish an independent formatting context: cell content never
    // collapses margins with the table's own margins (see `crate::table`).
    let is_table_container = matches!(b.kind, BoxKind::Table | BoxKind::InlineTable);
    let (
        content_bottom,
        margin_top,
        margin_bottom,
        collapsible,
        float_bottom_left,
        float_bottom_right,
    ) = if is_table_container {
        let bottom =
            crate::table::layout_table_children(b, &in_flow, content_width, content_top, measurer);
        (bottom, spec_margin_top, spec_margin_bottom, false, 0.0, 0.0)
    } else if is_flex_container {
        let bottom = crate::flex::layout_flex_children(
            b,
            &in_flow,
            content_width,
            content_top,
            content_h_spec,
            measurer,
        );
        // Floats do not apply to flex items (documented non-goal).
        (bottom, spec_margin_top, spec_margin_bottom, false, 0.0, 0.0)
    } else if is_grid_container {
        let bottom = crate::grid::layout_grid_children(
            b,
            &in_flow,
            content_width,
            content_top,
            content_h_spec,
            measurer,
        );
        // Floats do not apply to grid items (documented non-goal).
        (bottom, spec_margin_top, spec_margin_bottom, false, 0.0, 0.0)
    } else if has_block {
        let (cursor, mt_used, pending, started, fbl, fbr) = layout_block_children(
            b,
            &in_flow,
            content_width,
            content_top,
            content_h_spec,
            spec_margin_top,
            collapse_top_through,
            measurer,
        );
        if started {
            if collapse_bottom_through {
                (
                    cursor,
                    mt_used,
                    spec_margin_bottom.max(pending),
                    false,
                    fbl,
                    fbr,
                )
            } else {
                (
                    cursor + pending,
                    mt_used,
                    spec_margin_bottom,
                    false,
                    fbl,
                    fbr,
                )
            }
        } else {
            let (cb, mt, mb, col) = empty_content_metrics(
                content_top,
                mt_used,
                spec_margin_bottom,
                pending,
                collapse_top_through,
                collapse_bottom_through,
            );
            (cb, mt, mb, col, fbl, fbr)
        }
    } else if has_inline {
        let il = crate::inline::layout_inline(b, content_width, content_top, measurer);
        // Inline float bottoms are relative to the content-box top; convert
        // to border-top coordinates (0.0 means "no float on that side").
        let fbl = if il.float_bottom_left > 0.0 {
            content_top + il.float_bottom_left
        } else {
            0.0
        };
        let fbr = if il.float_bottom_right > 0.0 {
            content_top + il.float_bottom_right
        } else {
            0.0
        };
        if b.lines.is_empty() && fbl == 0.0 && fbr == 0.0 {
            // Whitespace collapsed away to nothing: an empty box.
            let (cb, mt, mb, col) = empty_content_metrics(
                content_top,
                spec_margin_top,
                spec_margin_bottom,
                0.0,
                collapse_top_through,
                collapse_bottom_through,
            );
            (cb, mt, mb, col, 0.0, 0.0)
        } else {
            (
                content_top + il.height,
                spec_margin_top,
                spec_margin_bottom,
                false,
                fbl,
                fbr,
            )
        }
    } else {
        let (cb, mt, mb, col) = empty_content_metrics(
            content_top,
            spec_margin_top,
            spec_margin_bottom,
            0.0,
            collapse_top_through,
            collapse_bottom_through,
        );
        (cb, mt, mb, col, 0.0, 0.0)
    };

    let content_height = if collapsible {
        0.0
    } else {
        (content_bottom - content_top).max(0.0)
    };
    let content_height = content_h_spec.unwrap_or(content_height);
    // Applies min/max height to both a definite (specified/forced) height and
    // an auto height. A percentage basis is `None` for an auto-height
    // containing block, so such a percentage constraint computes to `auto`
    // and is ignored (documented rule). `cb.height` is the containing block's
    // content height, matching percentage-height resolution elsewhere.
    let content_height = clamp_axis(
        &style,
        b.extras.constraints,
        content_height,
        cb.height,
        border_pad_v,
        false,
    );
    // A `min-height` that forces a positive height makes an otherwise
    // collapsible (empty, margin-only) box a real box: its margins no longer
    // collapse through it, so restore the specified margins.
    let forced_visible = collapsible && content_height > 0.0;
    let collapsible = collapsible && content_height <= 0.0;
    let (used_margin_top, used_margin_bottom) = if forced_visible {
        (spec_margin_top, spec_margin_bottom)
    } else {
        (margin_top, margin_bottom)
    };
    let border_box_height = if collapsible {
        0.0
    } else {
        bw.top + pad.top + content_height + pad.bottom + bw.bottom
    };
    b.border_box.height = border_box_height;
    b.padding_box.height = (border_box_height - bw.top - bw.bottom).max(0.0);
    b.content_box.height = content_height;

    BlockMetrics {
        margin_top: used_margin_top,
        margin_bottom: used_margin_bottom,
        border_box_height,
        collapsible,
        float_bottom_left,
        float_bottom_right,
    }
}

/// Lays out the in-flow block-level children of `b` and collapses their
/// margins (adjacent siblings, parent/first-child and parent/last-child).
///
/// Returns `(cursor, margin_top_used, pending_bottom, started)` where `cursor`
/// is the y coordinate just below the last child's border box (in border-top
/// coordinates of `b`), `margin_top_used` is `b`'s used top margin (including
/// any margin collapsed up through the first child), `pending_bottom` is the
/// collapsed margin below `cursor`, and `started` is false when no real
/// content was placed (only collapsible children or none at all).
#[allow(clippy::too_many_arguments)]
fn layout_block_children(
    b: &mut LayoutBox,
    in_flow: &[usize],
    content_width: f32,
    content_top: f32,
    content_h_spec: Option<f32>,
    spec_margin_top: f32,
    collapse_top_through: bool,
    measurer: &dyn TextMeasurer,
) -> (f32, f32, f32, bool, f32, f32) {
    use gudea_engine::style::Clear;

    let mut cursor = 0.0f32;
    let mut pending = 0.0f32;
    let mut started = false;
    let mut margin_top_used = spec_margin_top;
    // Lowest float edges seen so far, relative to `b`'s border-box top.
    let mut float_bottom_left = 0.0f32;
    let mut float_bottom_right = 0.0f32;

    for &i in in_flow {
        if !b.children[i].is_block_level() {
            continue;
        }
        // `clear` pushes this block's border edge below the relevant floats.
        let clear_limit = match b.children[i].style.clear {
            Clear::Left => float_bottom_left,
            Clear::Right => float_bottom_right,
            Clear::Both => float_bottom_left.max(float_bottom_right),
            Clear::None => 0.0,
        };
        let child_cb = ContainingBlock {
            x: b.content_box.x,
            width: content_width,
            height: content_h_spec,
        };
        let m = layout_block(
            &mut b.children[i],
            &child_cb,
            WidthMode::Fill,
            None,
            true,
            measurer,
        );
        if m.collapsible {
            // Zero-height box whose margins are adjoining: they join the
            // surrounding collapsed margin run.
            pending = pending.max(m.margin_top).max(m.margin_bottom);
            let y = (cursor + pending).max(clear_limit);
            let bx = b.children[i].border_box.x;
            b.children[i].place_at(bx, y);
            float_bottom_left = float_bottom_left.max(y + m.float_bottom_left);
            float_bottom_right = float_bottom_right.max(y + m.float_bottom_right);
            continue;
        }
        let gap = pending.max(m.margin_top);
        let mut y = if !started {
            started = true;
            if collapse_top_through {
                // The margin escapes above `b`'s border box.
                margin_top_used = spec_margin_top.max(gap);
                0.0
            } else {
                content_top + gap
            }
        } else {
            cursor + gap
        };
        if clear_limit > 0.0 {
            y = y.max(clear_limit);
        }
        let bx = b.children[i].border_box.x;
        b.children[i].place_at(bx, y);
        cursor = y + m.border_box_height;
        pending = m.margin_bottom;
        // Floats in this child share our formatting context (anonymous
        // blocks and non-BFC-establishing blocks do not create a new one).
        float_bottom_left = float_bottom_left.max(y + m.float_bottom_left);
        float_bottom_right = float_bottom_right.max(y + m.float_bottom_right);
    }
    (
        cursor,
        margin_top_used,
        pending,
        started,
        float_bottom_left,
        float_bottom_right,
    )
}

/// Content state of a box with no real in-flow content: at most collapsible
/// children (margins only). Returns
/// `(content_bottom, margin_top_used, margin_bottom_used, collapsible)`.
fn empty_content_metrics(
    content_top: f32,
    spec_margin_top: f32,
    spec_margin_bottom: f32,
    pending: f32,
    collapse_top_through: bool,
    collapse_bottom_through: bool,
) -> (f32, f32, f32, bool) {
    if collapse_top_through && collapse_bottom_through {
        // All margins are adjoining: they collapse through this box.
        let m = spec_margin_top.max(spec_margin_bottom).max(pending);
        (content_top, m, m, true)
    } else if collapse_top_through {
        (
            content_top,
            spec_margin_top.max(pending),
            spec_margin_bottom,
            false,
        )
    } else if collapse_bottom_through {
        (
            content_top,
            spec_margin_top,
            spec_margin_bottom.max(pending),
            false,
        )
    } else {
        (
            content_top + pending,
            spec_margin_top,
            spec_margin_bottom,
            false,
        )
    }
}
