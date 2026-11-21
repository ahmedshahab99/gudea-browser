//! Block formatting context: width/height resolution and margin collapsing.
//!
//! Coordinate convention used inside this module (see the crate docs):
//! after [`layout_block`] returns, the box's subtree has final absolute `x`
//! coordinates but `y` coordinates relative to the box's own border-box top
//! (the box's `border_box.y` is `0.0`). The caller places the box with
//! [`crate::model::LayoutBox::place_at`], which shifts the whole subtree.

use gudea_engine::style::SizeValue;

use crate::geometry::{
    resolve_or_zero, shrink_to_fit, specified_content_height, specified_content_width, Rect,
};
use crate::model::LayoutBox;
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
    /// Width of the margin box (margins + border + padding + content).
    pub margin_box_width: f32,
    /// `true` when the box has no content and its top and bottom margins are
    /// adjoining: they collapse through the box entirely.
    pub collapsible: bool,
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
    let (content_width, margin_left, margin_right, border_x) = match explicit {
        Some(e) => e,
        None => {
            let specified = specified_content_width(&style, cb.width, border_pad_h);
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
                    (shrink_to_fit(min_c, max_c, avail), ml_spec, mr_spec, cb.x + ml_spec)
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
    let margin_box_width = margin_left + content_width + border_pad_h + margin_right;

    // ---- vertical geometry ----
    let content_h_spec = forced_content_height.or_else(|| {
        specified_content_height(&style, cb.height, border_pad_v)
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
    let has_block = in_flow.iter().any(|&i| b.children[i].kind.is_block_level());
    let has_inline = in_flow.iter().any(|&i| b.children[i].kind.is_inline_level());

    let collapse_top_through = allow_margin_collapse && pad.top == 0.0 && bw.top == 0.0;
    let collapse_bottom_through =
        allow_margin_collapse && pad.bottom == 0.0 && bw.bottom == 0.0 && content_h_spec.is_none();

    let (content_bottom, margin_top, margin_bottom, collapsible) = if has_block {
        let (cursor, mt_used, pending, started) = layout_block_children(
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
                (cursor, mt_used, spec_margin_bottom.max(pending), false)
            } else {
                (cursor + pending, mt_used, spec_margin_bottom, false)
            }
        } else {
            empty_content_metrics(
                content_top,
                mt_used,
                spec_margin_bottom,
                pending,
                collapse_top_through,
                collapse_bottom_through,
            )
        }
    } else if has_inline {
        let content_height = crate::inline::layout_inline(b, content_width, content_top, measurer);
        if b.lines.is_empty() {
            // Whitespace collapsed away to nothing: an empty box.
            empty_content_metrics(
                content_top,
                spec_margin_top,
                spec_margin_bottom,
                0.0,
                collapse_top_through,
                collapse_bottom_through,
            )
        } else {
            (
                content_top + content_height,
                spec_margin_top,
                spec_margin_bottom,
                false,
            )
        }
    } else {
        empty_content_metrics(
            content_top,
            spec_margin_top,
            spec_margin_bottom,
            0.0,
            collapse_top_through,
            collapse_bottom_through,
        )
    };

    let content_height = if collapsible {
        0.0
    } else {
        (content_bottom - content_top).max(0.0)
    };
    let content_height = content_h_spec.unwrap_or(content_height);
    let border_box_height = if collapsible {
        0.0
    } else {
        bw.top + pad.top + content_height + pad.bottom + bw.bottom
    };
    b.border_box.height = border_box_height;
    b.padding_box.height = (border_box_height - bw.top - bw.bottom).max(0.0);
    b.content_box.height = content_height;

    BlockMetrics {
        margin_top,
        margin_bottom,
        border_box_height,
        margin_box_width,
        collapsible,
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
) -> (f32, f32, f32, bool) {
    let mut cursor = 0.0f32;
    let mut pending = 0.0f32;
    let mut started = false;
    let mut margin_top_used = spec_margin_top;
    for &i in in_flow {
        if !b.children[i].kind.is_block_level() {
            continue;
        }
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
            let y = cursor + pending;
            let bx = b.children[i].border_box.x;
            b.children[i].place_at(bx, y);
            continue;
        }
        let gap = pending.max(m.margin_top);
        let y = if !started {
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
        let bx = b.children[i].border_box.x;
        b.children[i].place_at(bx, y);
        cursor = y + m.border_box_height;
        pending = m.margin_bottom;
    }
    (cursor, margin_top_used, pending, started)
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
        (content_top + pending, spec_margin_top, spec_margin_bottom, false)
    }
}
