//! CSS Flexbox layout for the documented subset.
//!
//! Supported: `flex-direction` (four values), `flex-wrap: nowrap|wrap`,
//! `justify-content` (`flex-start`, `center`, `flex-end`, `space-between`,
//! `space-around`), `align-items`/`align-self` (`stretch`, `center`,
//! `flex-start`, `flex-end`), `flex-grow`/`flex-shrink`/`flex-basis` and
//! `row-gap`/`column-gap`.
//!
//! # Algorithm
//!
//! 1. **Measure pass.** Every in-flow item is laid out once against the
//!    container's content box to determine its hypothetical main/cross sizes.
//!    A `flex-basis` other than `auto` overrides the main size (after
//!    `box-sizing`); otherwise the used size from this pass is the basis.
//!    This is also where nested flex containers are measured (they are laid
//!    out by the same recursive routine).
//! 2. **Line breaking.** With `nowrap` all items share one line. With `wrap`,
//!    items are accumulated until the main size (or gaps) would be exceeded;
//!    each line is then flexed independently.
//! 3. **Flexing.** Positive free space is distributed by `flex-grow`
//!    (proportional to the factor). Negative free space is distributed by
//!    `flex-shrink`, scaled by `flex-shrink × flex-basis` per CSS, and
//!    clamped at zero (min-content floors are **Planned**).
//! 4. **Placement.** `justify-content` distributes any leftover main space;
//!    `align-items`/`align-self` position each item in its line's cross axis,
//!    with `stretch` overriding an `auto` cross size. Reverse directions
//!    reverse the main-axis order/flow only (the cross axis is unchanged).
//!
//! # Documented limitations
//!
//! * No `align-content`, `place-*` shorthands, `baseline` alignment,
//!   `space-evenly`, or `wrap-reverse` (not modeled by the frozen enums).
//! * Intrinsic sizing uses the existing approximate text measurer and
//!   shrink-to-fit machinery; `flex-basis: content` is treated as `auto`.
//! * Auto margins on flex items compute to zero (they do not absorb free
//!   space). Percentage margins resolve against the container's width for
//!   both axes, matching the rest of the engine.
//! * A column flex container with `height: auto` has an indefinite main size,
//!   so grow/shrink are no-ops and `wrap` places all items on one line.
//! * `order`, out-of-flow absolute positioning as flex items (they are
//!   skipped by normal flow and positioned later by `crate::position`),
//!   min/max size constraints and fragmentation are **Planned**.

use gudea_engine::style::{
    AlignItems, AlignSelf, BoxSizing, FlexDirection, FlexWrap, JustifyContent, SizeValue,
};

use crate::block::{layout_block, ContainingBlock, WidthMode};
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
    let horizontal = matches!(
        style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let reverse = matches!(
        style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    );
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
    let mut items: Vec<ItemInfo> = Vec::with_capacity(in_flow.len());
    for &idx in in_flow {
        let child = &mut b.children[idx];
        let s = child.style;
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
        });
    }

    // ---- 2. line breaking ----
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut used = 0.0f32;
    for i in 0..items.len() {
        let outer = items[i].main;
        let gap = if current.is_empty() { 0.0 } else { main_gap };
        if style.flex_wrap == FlexWrap::Wrap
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

    // ---- 3./4. flexing + placement, one line at a time ----
    let cross_start = if horizontal {
        content_top
    } else {
        b.content_box.x
    };
    let mut cross_cursor = cross_start;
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
        let final_sum: f32 = final_main.iter().sum();
        let leftover = if main_definite {
            (main_size - final_sum - gaps_total).max(0.0)
        } else {
            0.0
        };
        let (lead, extra_gap) = match style.justify_content {
            JustifyContent::FlexStart => (0.0, 0.0),
            JustifyContent::Center => (leftover / 2.0, 0.0),
            JustifyContent::FlexEnd => (leftover, 0.0),
            JustifyContent::SpaceBetween => {
                if n > 1 {
                    (0.0, leftover / (n - 1) as f32)
                } else {
                    (0.0, 0.0)
                }
            }
            JustifyContent::SpaceAround => (leftover / (2.0 * n as f32), leftover / n as f32),
        };

        let line_cross = line.iter().map(|&i| items[i].cross).fold(0.0f32, f32::max);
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
        // Items are always visited in DOM order; `pos` walks backwards for
        // reverse directions, so a second reversal here would undo it.
        for k in 0..n {
            let i = line[k];
            let info = &items[i];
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
                    cross_cursor + cross_offset + margin_cross_start,
                )
            } else {
                (
                    cross_cursor + cross_offset + margin_cross_start,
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
        cross_cursor += line_cross;
        if line_idx + 1 < lines.len() {
            cross_cursor += cross_gap;
        }
    }

    // The returned value is a *vertical* content bottom. For a row flex
    // container the cross axis is vertical (lines stack downward); for a
    // column container the main axis is vertical and lines are parallel
    // columns, so their largest vertical extent wins.
    if horizontal {
        cross_cursor
    } else {
        content_top + max_line_extent
    }
}
