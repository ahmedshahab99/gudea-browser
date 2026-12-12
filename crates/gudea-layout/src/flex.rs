//! CSS Flexbox layout for the documented subset.
//!
//! Supported: `flex-direction` (four values), `flex-wrap: nowrap|wrap|wrap-reverse`,
//! `justify-content` (`flex-start`, `center`, `flex-end`, `space-between`,
//! `space-around`, `space-evenly`), `align-items`/`align-self` (`stretch`,
//! `center`, `flex-start`, `flex-end`), `flex-grow`/`flex-shrink`/`flex-basis`,
//! `row-gap`/`column-gap`, item `order`, min/max size constraints and
//! `align-content` for the cross-axis distribution of wrapped lines.
//!
//! # Algorithm
//!
//! 1. **Measure pass.** Every in-flow item is laid out once against the
//!    container's content box to determine its hypothetical main/cross sizes.
//!    A `flex-basis` other than `auto` overrides the main size (after
//!    `box-sizing`); otherwise the used size from this pass is the basis.
//!    This is also where nested flex containers are measured (they are laid
//!    out by the same recursive routine).
//! 2. **Line breaking.** With `nowrap` all items share one line. With `wrap`
//!    (and `wrap-reverse`), items are accumulated until the main size (or
//!    gaps) would be exceeded; each line is then flexed independently.
//!    `wrap-reverse` swaps the cross axis: lines stack from the cross-end
//!    and `flex-start`/`flex-end` alignment, `align-content` packing and
//!    `stretch` are mirrored accordingly (exact mirror of the `wrap`
//!    geometry, so inline extents are preserved).
//! 3. **Flexing.** Positive free space is distributed by `flex-grow`
//!    (proportional to the factor). Negative free space is distributed by
//!    `flex-shrink`, scaled by `flex-shrink × flex-basis` per CSS, and
//!    clamped at zero (min-content floors are **Planned**).
//! 4. **Placement.** Items are visited in ascending `order` (stable for ties).
//!    `justify-content` distributes any leftover main space;
//!    `align-items`/`align-self` position each item in its line's cross axis,
//!    with `stretch` overriding an `auto` cross size. `align-content`
//!    distributes the cross-axis free space between wrapped lines. Reverse
//!    directions reverse the main-axis order/flow only (the cross axis is
//!    unchanged).
//!
//! # Documented limitations
//!
//! * No `place-*` shorthands or `baseline` alignment (not modeled).
//!   `align-content` supports the six values
//!   documented in [`crate::constraints::AlignContent`]; `space-evenly` is
//!   available only for main-axis `justify-content`.
//! * Intrinsic sizing uses the existing approximate text measurer and
//!   shrink-to-fit machinery; `flex-basis: content` is treated as `auto`.
//! * Auto margins on flex items compute to zero (they do not absorb free
//!   space). Percentage margins resolve against the container's width for
//!   both axes, matching the rest of the engine.
//! * A column flex container with `height: auto` has an indefinite main size,
//!   so grow/shrink are no-ops and `wrap` places all items on one line;
//!   `align-content` then has no free cross space to distribute.
//! * Min/max constraints act as floors/caps on the item's content size with
//!   exact `box-sizing` interaction (see [`crate::constraints`]). They are
//!   applied after grow/shrink so `min-*` overrides shrinking. Out-of-flow
//!   absolute items are skipped here and positioned by `crate::position`;
//!   fragmentation is **Planned**.

use gudea_engine::style::{AlignItems, AlignSelf, BoxSizing, FlexDirection, FlexWrap, SizeValue};

use crate::block::{layout_block, ContainingBlock, WidthMode};
use crate::constraints::{
    clamp_axis, clamp_content_size, AlignContent, LayoutConstraints, LayoutJustifyContent,
};
use crate::geometry::{resolve_or_zero, resolve_px};
use crate::model::LayoutBox;
use crate::text::TextMeasurer;

/// Per-item geometry gathered in the measure pass.
struct ItemInfo {
    /// Hypothetical outer main size (content + border/padding + margins).
    main: f32,
    /// Hypothetical outer cross size.
    cross: f32,
    /// Whether the item's cross size is `auto` (only such items stretch).
    cross_auto: bool,
    grow: f32,
    shrink: f32,
    align_self: AlignSelf,
    ml: f32,
    mr: f32,
    mt: f32,
    mb: f32,
    border_pad_main: f32,
    border_pad_cross: f32,
    /// Definite percentage basis for the item's main-axis min/max constraints.
    main_basis: Option<f32>,
    /// The item's min/max size constraints.
    constraints: LayoutConstraints,
    /// `box-sizing` used to interpret those constraints.
    box_sizing: BoxSizing,
}

/// Lays out the in-flow flex items of container `b`.
///
/// `content_width` and `content_top` are the container's content-box width
/// and top y (in border-top coordinates); `content_h_spec` is its definite
/// content height, if any. Returns the content-box bottom y, still in
/// border-top coordinates.
pub(crate) fn layout_flex_children(
    b: &mut LayoutBox,
    in_flow: &[usize],
    content_width: f32,
    content_top: f32,
    content_h_spec: Option<f32>,
    measurer: &dyn TextMeasurer,
) -> f32 {
    let style = b.style;
    // CSS `order`: ascending, with a stable sort so ties keep DOM order.
    // `ordered[pos]` maps a position in the flexing loops back to the child.
    let mut ordered: Vec<usize> = in_flow.to_vec();
    ordered.sort_by_key(|&i| b.children[i].extras.order);
    // `space-evenly` is the one layout-only `justify-content` value.
    let justify = b
        .extras
        .justify_content
        .unwrap_or_else(|| style.justify_content.into());
    let align_content = b.extras.align_content;
    let horizontal = matches!(
        style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let reverse = matches!(
        style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );
    let wrap_reverse = matches!(style.flex_wrap, FlexWrap::WrapReverse);
    let cb_height = content_h_spec.unwrap_or(0.0);
    let main_size = if horizontal { content_width } else { cb_height };
    let main_definite = horizontal || content_h_spec.is_some();
    let (main_gap_spec, cross_gap_spec) = if horizontal {
        (style.column_gap, style.row_gap)
    } else {
        (style.row_gap, style.column_gap)
    };
    let main_gap = resolve_px(main_gap_spec, main_size).unwrap_or(0.0);
    let cross_gap = resolve_px(
        cross_gap_spec,
        if horizontal { cb_height } else { content_width },
    )
    .unwrap_or(0.0);
    // A definite cross size gives `align-content` free space to distribute;
    // for a row flex container with `height: auto` the cross size is indefinite.
    let cross_size = if horizontal {
        content_h_spec
    } else {
        Some(content_width)
    };

    // ---- 1. measure pass ----
    let measure_cb = ContainingBlock {
        x: 0.0,
        width: content_width,
        height: content_h_spec,
    };
    let measure_mode = if horizontal {
        WidthMode::ShrinkToFit
    } else {
        WidthMode::Fill
    };
    let mut items: Vec<ItemInfo> = Vec::with_capacity(ordered.len());
    for &idx in &ordered {
        let child = &mut b.children[idx];
        let s = child.style;
        let c = child.extras.constraints;
        let _ = layout_block(child, &measure_cb, measure_mode, None, false, measurer);
        let border_pad_h =
            s.border_width.left + s.padding.left + s.padding.right + s.border_width.right;
        let border_pad_v =
            s.border_width.top + s.padding.top + s.padding.bottom + s.border_width.bottom;
        let border_pad_main = if horizontal {
            border_pad_h
        } else {
            border_pad_v
        };
        let border_pad_cross = if horizontal {
            border_pad_v
        } else {
            border_pad_h
        };
        let ml = resolve_or_zero(s.margin.left, content_width);
        let mr = resolve_or_zero(s.margin.right, content_width);
        let mt = resolve_or_zero(s.margin.top, content_width);
        let mb = resolve_or_zero(s.margin.bottom, content_width);
        let margins_main = if horizontal { ml + mr } else { mt + mb };
        let margins_cross = if horizontal { mt + mb } else { ml + mr };

        // Percentage min/max constraints resolve against the definite main
        // size (the container's content box in this axis).
        let main_basis = if main_definite { Some(main_size) } else { None };
        let main_content = match s.flex_basis {
            SizeValue::Auto => {
                if horizontal {
                    child.content_box.width
                } else {
                    child.content_box.height
                }
            }
            basis => {
                let raw = resolve_px(basis, main_size).unwrap_or(0.0).max(0.0);
                match s.box_sizing {
                    BoxSizing::ContentBox => raw,
                    BoxSizing::BorderBox => (raw - border_pad_main).max(0.0),
                }
            }
        };
        let main_content = clamp_axis(&s, c, main_content, main_basis, border_pad_main, horizontal);
        let cross_content = if horizontal {
            child.content_box.height
        } else {
            child.content_box.width
        };
        items.push(ItemInfo {
            main: main_content + border_pad_main + margins_main,
            cross: cross_content + border_pad_cross + margins_cross,
            cross_auto: matches!(if horizontal { s.height } else { s.width }, SizeValue::Auto),
            grow: s.flex_grow,
            shrink: s.flex_shrink,
            align_self: s.align_self,
            ml,
            mr,
            mt,
            mb,
            border_pad_main,
            border_pad_cross,
            main_basis,
            constraints: c,
            box_sizing: s.box_sizing,
        });
    }

    // ---- 2. line breaking ----
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut used = 0.0f32;
    for (i, item) in items.iter().enumerate() {
        let outer = item.main;
        let gap = if current.is_empty() { 0.0 } else { main_gap };
        if matches!(style.flex_wrap, FlexWrap::Wrap | FlexWrap::WrapReverse)
            && main_definite
            && !current.is_empty()
            && used + gap + outer > main_size + 1e-3
        {
            lines.push(std::mem::take(&mut current));
            used = 0.0;
        }
        if !current.is_empty() {
            used += main_gap;
        }
        used += outer;
        current.push(i);
    }
    if !current.is_empty() {
        lines.push(current);
    }

    // Cross size of each line, then `align-content` distributes the
    // container's free cross space between/around the wrapped lines. With an
    // indefinite cross size there is no free space, so `stretch` is a no-op
    // and lines stack exactly as before. `wrap-reverse` mirrors the result
    // afterwards: `lead_line` is measured from the *end* side and the
    // per-line deltas flip sign in the placement loop below.
    let line_crosses: Vec<f32> = lines
        .iter()
        .map(|line| line.iter().map(|&i| items[i].cross).fold(0.0f32, f32::max))
        .collect();
    let lines_count = lines.len();
    let free_cross = cross_size
        .map(|size| {
            (size
                - line_crosses.iter().sum::<f32>()
                - cross_gap * lines_count.saturating_sub(1) as f32)
                .max(0.0)
        })
        .unwrap_or(0.0);
    let (lead_line, extra_line_gap, stretch_each) = match align_content {
        AlignContent::Stretch => (
            0.0,
            0.0,
            if lines_count > 0 {
                free_cross / lines_count as f32
            } else {
                0.0
            },
        ),
        AlignContent::FlexStart => (0.0, 0.0, 0.0),
        AlignContent::Center => (free_cross / 2.0, 0.0, 0.0),
        AlignContent::FlexEnd => (free_cross, 0.0, 0.0),
        AlignContent::SpaceBetween => (
            0.0,
            if lines_count > 1 {
                free_cross / (lines_count - 1) as f32
            } else {
                0.0
            },
            0.0,
        ),
        AlignContent::SpaceAround => (
            if lines_count > 0 {
                free_cross / (2.0 * lines_count as f32)
            } else {
                0.0
            },
            if lines_count > 0 {
                free_cross / lines_count as f32
            } else {
                0.0
            },
            0.0,
        ),
    };

    // ---- 3./4. flexing + placement, one line at a time ----
    let cross_start = if horizontal {
        content_top
    } else {
        b.content_box.x
    };
    let mut cross_pos = if wrap_reverse && lines_count > 0 {
        // Start from the cross-end side; each line then steps backwards.
        // The first line sits at the end of the `align-content` block:
        // block_end - its own cross size.
        let total = line_crosses.iter().sum::<f32>()
            + cross_gap * (lines_count - 1) as f32
            + extra_line_gap * (lines_count - 1) as f32
            + stretch_each * lines_count as f32;
        let base = cross_size.unwrap_or(total + lead_line);
        cross_start + base - lead_line - line_crosses[0] - stretch_each
    } else {
        cross_start + lead_line
    };
    let mut max_line_extent = 0.0f32;
    for (line_idx, line) in lines.iter().enumerate() {
        let n = line.len();
        let gaps_total = main_gap * n.saturating_sub(1) as f32;
        let base_sum: f32 = line.iter().map(|&i| items[i].main).sum();
        let free = if main_definite {
            main_size - base_sum - gaps_total
        } else {
            0.0
        };
        let mut final_main: Vec<f32> = line.iter().map(|&i| items[i].main).collect();
        if free > 0.0 {
            let total_grow: f32 = line.iter().map(|&i| items[i].grow).sum();
            if total_grow > 0.0 {
                for (k, &i) in line.iter().enumerate() {
                    final_main[k] += free * items[i].grow / total_grow;
                }
            }
        } else if free < 0.0 {
            let scaled: Vec<f32> = line
                .iter()
                .map(|&i| items[i].shrink * items[i].main)
                .collect();
            let total_scaled: f32 = scaled.iter().sum();
            if total_scaled > 0.0 {
                for (k, v) in scaled.iter().enumerate() {
                    final_main[k] = (items[line[k]].main - (-free) * v / total_scaled).max(0.0);
                }
            }
        }
        // Min/max constraints are floors/caps on the used content size and
        // are applied *after* grow/shrink, so `min-*` overrides shrinking and
        // `max-*` caps growth. Keeping this consistent with `final_main` makes
        // the subsequent `justify-content` math agree with the final boxes.
        for (k, &pos) in line.iter().enumerate() {
            let info = &items[pos];
            let margins = if horizontal {
                info.ml + info.mr
            } else {
                info.mt + info.mb
            };
            let content = (final_main[k] - info.border_pad_main - margins).max(0.0);
            let (min, max) = if horizontal {
                (info.constraints.min_width, info.constraints.max_width)
            } else {
                (info.constraints.min_height, info.constraints.max_height)
            };
            let used = clamp_content_size(
                content,
                min,
                max,
                info.main_basis,
                info.border_pad_main,
                info.box_sizing,
            );
            final_main[k] = used + info.border_pad_main + margins;
        }
        let final_sum: f32 = final_main.iter().sum();
        let leftover = if main_definite {
            (main_size - final_sum - gaps_total).max(0.0)
        } else {
            0.0
        };
        let (lead, extra_gap) = match justify {
            LayoutJustifyContent::FlexStart => (0.0, 0.0),
            LayoutJustifyContent::Center => (leftover / 2.0, 0.0),
            LayoutJustifyContent::FlexEnd => (leftover, 0.0),
            LayoutJustifyContent::SpaceBetween => {
                if n > 1 {
                    (0.0, leftover / (n - 1) as f32)
                } else {
                    (0.0, 0.0)
                }
            }
            LayoutJustifyContent::SpaceAround => (leftover / (2.0 * n as f32), leftover / n as f32),
            // n+1 equal spaces (before, between and after the items).
            LayoutJustifyContent::SpaceEvenly => {
                let each = leftover / (n + 1) as f32;
                (each, each)
            }
        };

        // `align-content: stretch` enlarges the line's cross size; items with
        // `align-items: stretch` then fill the enlarged line.
        let line_cross = line_crosses[line_idx] + stretch_each;
        let main_start = if horizontal {
            b.content_box.x
        } else {
            content_top
        };
        let main_extent = if main_definite {
            main_size
        } else {
            final_sum + gaps_total
        };
        let mut pos = if reverse {
            main_start + main_extent - lead
        } else {
            main_start + lead
        };
        // Items are visited in `order` order; `pos` (the main-axis cursor)
        // walks backwards for reverse directions, so a second reversal here
        // would undo it.
        for k in 0..n {
            let item_pos = line[k];
            let i = ordered[item_pos];
            let info = &items[item_pos];
            let align = match info.align_self {
                AlignSelf::Auto => style.align_items,
                AlignSelf::Stretch => AlignItems::Stretch,
                AlignSelf::Center => AlignItems::Center,
                AlignSelf::FlexStart => AlignItems::FlexStart,
                AlignSelf::FlexEnd => AlignItems::FlexEnd,
            };
            let used_cross = if align == AlignItems::Stretch && info.cross_auto {
                line_cross
            } else {
                info.cross
            };
            let cross_offset = match align {
                AlignItems::Stretch | AlignItems::FlexStart => 0.0,
                AlignItems::Center => (line_cross - used_cross) / 2.0,
                AlignItems::FlexEnd => line_cross - used_cross,
            };
            let cross_offset = if wrap_reverse {
                line_cross - used_cross - cross_offset
            } else {
                cross_offset
            };

            let main_border = if reverse { pos - final_main[k] } else { pos };
            let margin_main_start = if reverse {
                if horizontal {
                    info.mr
                } else {
                    info.mb
                }
            } else if horizontal {
                info.ml
            } else {
                info.mt
            };
            let margin_cross_start = if horizontal { info.mt } else { info.ml };
            let (border_x, border_y) = if horizontal {
                (
                    main_border + margin_main_start,
                    cross_pos + cross_offset + margin_cross_start,
                )
            } else {
                (
                    cross_pos + cross_offset + margin_cross_start,
                    main_border + margin_main_start,
                )
            };

            let main_content = (final_main[k]
                - info.border_pad_main
                - if horizontal {
                    info.ml + info.mr
                } else {
                    info.mt + info.mb
                })
            .max(0.0);
            let cross_content = (used_cross
                - info.border_pad_cross
                - if horizontal {
                    info.mt + info.mb
                } else {
                    info.ml + info.mr
                })
            .max(0.0);
            let (content_width_used, forced_height) = if horizontal {
                (main_content, cross_content)
            } else {
                (cross_content, main_content)
            };
            let child = &mut b.children[i];
            let _ = layout_block(
                child,
                &measure_cb,
                WidthMode::Explicit {
                    content_width: content_width_used,
                    border_x: 0.0,
                    margin_left: info.ml,
                    margin_right: info.mr,
                },
                Some(forced_height),
                false,
                measurer,
            );
            child.place_at(border_x, border_y);

            pos = if reverse {
                pos - final_main[k] - main_gap - extra_gap
            } else {
                pos + final_main[k] + main_gap + extra_gap
            };
        }
        max_line_extent = max_line_extent.max(final_sum + gaps_total);
        cross_pos += if wrap_reverse {
            -(line_cross + cross_gap + extra_line_gap)
        } else {
            line_cross + cross_gap + extra_line_gap
        };
    }

    // The returned value is a *vertical* content bottom. For a row flex
    // container the cross axis is vertical (lines stack downward); for a
    // column container the main axis is vertical and lines are parallel
    // columns, so their largest vertical extent wins. With a definite cross
    // size this return is overridden by the container's specified height.
    if horizontal {
        if wrap_reverse {
            // `cross_pos` has stepped back below the first line; the bottom
            // edge of the wrapped block is its start plus the total extent.
            cross_start
                + line_crosses.iter().sum::<f32>()
                + if lines_count > 0 {
                    cross_gap * (lines_count - 1) as f32 + extra_line_gap * (lines_count - 1) as f32
                } else {
                    0.0
                }
                + stretch_each * lines_count as f32
        } else {
            cross_pos - cross_gap - extra_line_gap
        }
    } else {
        content_top + max_line_extent
    }
}
