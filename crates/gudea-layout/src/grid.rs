//! CSS Grid layout for the documented subset.
//!
//! Supported: `display: grid`/`inline-grid`; explicit `grid-template-columns`
//! and `grid-template-rows` tracks in `px`, `%`, `fr` (plus
//! `repeat(n, <breadth>)`); layout-owned `minmax(min, max)` tracks supplied
//! through [`crate::constraints::LayoutExtras`] (see limitations: authored
//! CSS parsing of `minmax()` is not wired up yet);
//! `grid-column-gap`/`grid-row-gap`/`gap`; numeric
//! `grid-{column,row}-{start,end}` lines (including negative lines, which
//! count from the end of the explicit grid) and `span N`; row-major sparse
//! auto-placement; and block-axis `align-items`/`align-self`
//! (`stretch`/`flex-start`/`center`/`flex-end`).
//!
//! # Algorithm
//!
//! 1. **Track counts.** The explicit column/row track lists fix the grid.
//!    Positive line numbers in placements extend the count when needed. A
//!    missing axis synthesizes numeric implicit tracks (`auto`-sized): one
//!    column when `grid-template-columns` is absent, and as many rows as
//!    placement requires when `grid-template-rows` is absent.
//! 2. **Column sizing.** Columns are always definite (the container's content
//!    width is known): `px` and `%` tracks take their size, then `fr` tracks
//!    share the leftover space after gaps. Every item is measured once at its
//!    column-area width to provide content heights for row sizing.
//!    `minmax(min, max)` tracks (layout-owned model in
//!    [`crate::constraints`]) size as follows: a fixed (`px`/`%`) max takes
//!    the resolved max, floored at the resolved min (min wins when it is
//!    larger), and counts as fixed space; an `fr` max joins the flexible
//!    distribution with the `fr` as its weight and the resolved min as a
//!    floor (see the flexible-distribution note below); an `auto` max is
//!    sized at the resolved min on a definite axis. Bounds resolve as:
//!    `px` directly, `%` against the definite inner size, and an `fr` or
//!    `auto` *min* to a zero basis (documented simplification). If the
//!    resolved sizes exceed the container (fixed tracks, or floors whose
//!    sum exceeds the leftover), the excess is kept and the grid overflows
//!    the container — sizes are never shrunk below a resolved min/fixed max.
//! 3. **Placement.** Explicitly positioned items reserve their cells first;
//!    the remaining items are auto-placed in DOM order with a row-major cursor
//!    that never rewinds (sparse, **not** dense packing).
//! 4. **Row sizing.** With a definite container height, rows resolve like
//!    columns. With `height: auto`, `px` rows keep their size, `fr`/implicit
//!    rows take the largest measured item height in that row, and `%` rows
//!    resolve to zero (no definite percentage basis). On this indefinite
//!    axis a `minmax` fixed max resolves like a fixed row (`%` max → 0,
//!    floored at a `px` min), and an `fr`/`auto` max takes the largest
//!    measured item height floored at the resolved min (`px` min only;
//!    `%`/`fr`/`auto` mins have a zero basis here).
//! 5. **Alignment.** Each item is laid out into its area at a definite content
//!    size. `stretch` (only with `height: auto`) fills the area's block axis;
//!    `flex-start`/`center`/`flex-end` position it. The inline axis uses
//!    `stretch` for `width: auto` items and area-start for sized items.
//!
//! # Documented limitations
//!
//! * No implicit *named* lines or template areas, no `auto-fit`/`auto-fill`,
//!   no dense packing, no subgrid, no `fit-content()`, no grid
//!   fragmentation, and no `justify-items`/`justify-self` or
//!   `align-content`. `start`/`end` alignment are spelled `flex-start`/
//!   `flex-end` (the existing frozen [`AlignItems`] enum).
//! * `minmax()` **is reachable from authored CSS**: the track model
//!   (`TrackBreadth::MinMax` with `TrackBound` bounds) and its parser live
//!   in `gudea-css` (re-exported by `gudea-engine`), and
//!   `declared_tracks` converts computed-style breadths into the layout
//!   model here (bounds map to plain `TrackBreadth`s). The
//!   `LayoutExtras` track overrides remain for programmatically built
//!   lists. `repeat()` copies one breadth `n` times at parse time, and
//!   each `minmax()` copy sizes independently here. An `fr` minimum —
//!   rejected by the parser, but constructible by hand in the layout
//!   model — contributes a zero basis (see `min_basis_definite`).
//! * `minmax()` sizing simplifications (all pinned by tests): a fixed max is
//!   taken at face value (no spec "maximize tracks" shrink toward the min),
//!   so `minmax(0, 200px)` in a 100px container is a 200px track that
//!   overflows; an `fr` max uses an iterative freeze/redistribute pass
//!   (freeze the track furthest below its min at that min, redistribute the
//!   remaining space, repeat), so when the floors alone exceed the leftover
//!   every flexible track sits at its floor and the grid overflows; plain
//!   `fr` tracks keep their historical no-floor behaviour inside the same
//!   pass (floor 0).
//! * `fr` tracks have no min-content floor: non-positive leftover space makes
//!   them zero-sized. With definite space, `auto` tracks share leftover space
//!   only when no `fr` track exists; otherwise they are zero-sized. A
//!   positive-weight `minmax(…, fr)` counts as an `fr` track for this rule.
//! * Item margins resolve against the container width for both axes (as in
//!   the flex path) and sit outside the item's border box. Row percentages
//!   with an indefinite container height resolve to zero.
//! * Min/max constraints are clamped on each item's content size with exact
//!   `box-sizing` interaction (see [`crate::constraints`]). Percentage
//!   min/max-width resolves against the grid area's inline size; percentage
//!   min/max-height resolves against the container's content height (an
//!   indefinite height makes the constraint `auto`, i.e. ignored).
//! * Out-of-flow items are skipped here and positioned by
//!   [`crate::position`]; grid item margins do not collapse.

use gudea_engine::style::{AlignItems, AlignSelf, SizeValue};
use gudea_engine::{GridLine, TrackBreadth, TrackList};

use crate::block::{layout_block, ContainingBlock, WidthMode};
use crate::constraints::{clamp_axis, LayoutTrackBreadth, LayoutTrackList};
use crate::geometry::{resolve_or_zero, resolve_px, specified_content_width};
use crate::model::LayoutBox;
use crate::text::TextMeasurer;

/// The resolved cell range of one grid item (zero-based track indices).
#[derive(Debug, Clone, Copy)]
struct Placement {
    col: usize,
    col_span: usize,
    row: usize,
    row_span: usize,
}

/// A grid item before placement: fixed line indices where specified.
struct Item {
    col: Option<usize>,
    col_span: usize,
    row: Option<usize>,
    row_span: usize,
}

/// Highest line index an authored positive line can require (its track index).
fn positive_extent(line: GridLine) -> usize {
    match line {
        GridLine::Line(l) if l > 0 => (l as usize) - 1,
        _ => 0,
    }
}

/// Resolves an authored line number to a track index (0-based) in `count`
/// tracks. Line 1 is index 0; line -1 is the last line (index `count`).
fn line_index(line: GridLine, count: usize) -> Option<usize> {
    match line {
        GridLine::Line(l) if l > 0 => Some(((l as usize) - 1).min(count)),
        GridLine::Line(l) if l < 0 => {
            let back = (-(l as i32)) as usize;
            Some(count.saturating_add(1).saturating_sub(back).min(count))
        }
        _ => None,
    }
}

/// Resolves one axis' start index and span from a start/end line pair.
fn axis_range(start: GridLine, end: GridLine, count: usize) -> (Option<usize>, usize) {
    let s = line_index(start, count);
    let e = line_index(end, count);
    let span = match (start, end) {
        (GridLine::Span(n), _) => n as usize,
        (_, GridLine::Span(n)) => n as usize,
        _ => 1,
    };
    match (s, e) {
        (Some(s), Some(e)) if e > s => (Some(s), e - s),
        (Some(s), Some(_)) => (Some(s), 1), // reversed lines: degenerate to one track
        (Some(s), None) => (Some(s), span),
        (None, Some(e)) => (
            Some(e.saturating_sub(span).min(count.saturating_sub(1))),
            span,
        ),
        (None, None) => (None, span),
    }
}

/// Pads (or trims) a declared track list to `count` tracks. Implicit tracks
/// are `auto`-sized; the authored list is never longer than `count` here.
fn synthesize(list: &[LayoutTrackBreadth], count: usize) -> Vec<LayoutTrackBreadth> {
    let mut out: Vec<LayoutTrackBreadth> = list.to_vec();
    while out.len() < count {
        out.push(LayoutTrackBreadth::Auto);
    }
    out.truncate(count);
    out
}

/// The declared tracks for one axis: the layout-owned override when present,
/// otherwise the computed-style list converted into the layout model.
fn declared_tracks(
    engine_list: TrackList,
    override_list: Option<LayoutTrackList>,
) -> Vec<LayoutTrackBreadth> {
    match override_list {
        Some(list) => list.as_slice().to_vec(),
        None => engine_list
            .as_slice()
            .iter()
            .copied()
            .map(LayoutTrackBreadth::from)
            .collect(),
    }
}

/// Resolves a fixed (`px`/`%`) track bound against a definite inner size.
/// `Fr`, `Auto`, and (hand-built only) nested `MinMax` bounds are not fixed
/// and return `None`.
fn fixed_bound(bound: TrackBreadth, inner: f32) -> Option<f32> {
    match bound {
        TrackBreadth::Px(v) => Some(v.max(0.0)),
        TrackBreadth::Percent(p) => Some((p / 100.0 * inner).max(0.0)),
        TrackBreadth::Fr(_) | TrackBreadth::Auto | TrackBreadth::MinMax { .. } => None,
    }
}

/// The definite-axis basis of a `minmax()` minimum: fixed bounds resolve,
/// while an `fr` or `auto` minimum contributes a zero basis (documented
/// simplification; plain `fr` min-content floors are not modeled).
fn min_basis_definite(bound: TrackBreadth, inner: f32) -> f32 {
    fixed_bound(bound, inner).unwrap_or(0.0)
}

/// The indefinite-axis basis of a `minmax()` minimum: only a `px` minimum
/// has a size; `%` has no basis and `fr`/`auto` contribute zero.
fn min_basis_indefinite(bound: TrackBreadth) -> f32 {
    match bound {
        TrackBreadth::Px(v) => v.max(0.0),
        _ => 0.0,
    }
}

/// Distributes `remaining` space over flexible tracks, each entry being
/// `(track index, fr weight, minimum size)`, writing sizes into `sizes`.
///
/// Iterative freeze/redistribute: compute every unfrozen track's share of
/// the remaining space; if some share is below its minimum, freeze the
/// track with the largest deficit at its minimum and repeat with the rest;
/// otherwise assign the shares. When the minima alone exceed `remaining`,
/// every track ends frozen at its minimum and the total overflows (floors
/// are never shrunk). Plain `fr` tracks enter with a zero minimum, which
/// reduces this to the historical proportional split.
fn distribute_flexible(sizes: &mut [f32], flex: &[(usize, f32, f32)], remaining: f32) {
    let mut remaining = remaining.max(0.0);
    let mut unfrozen: Vec<usize> = (0..flex.len()).collect();
    loop {
        if unfrozen.is_empty() {
            return;
        }
        let fr_sum: f32 = unfrozen.iter().map(|&k| flex[k].1).sum();
        if fr_sum <= 0.0 {
            for &k in &unfrozen {
                sizes[flex[k].0] = flex[k].2;
            }
            return;
        }
        let mut worst: Option<usize> = None;
        let mut worst_deficit = 0.0f32;
        for (pos, &k) in unfrozen.iter().enumerate() {
            let share = remaining * flex[k].1 / fr_sum;
            let deficit = flex[k].2 - share;
            if deficit > worst_deficit {
                worst_deficit = deficit;
                worst = Some(pos);
            }
        }
        match worst {
            None => {
                for &k in &unfrozen {
                    sizes[flex[k].0] = remaining * flex[k].1 / fr_sum;
                }
                return;
            }
            Some(pos) => {
                let k = unfrozen.remove(pos);
                sizes[flex[k].0] = flex[k].2;
                remaining -= flex[k].2;
            }
        }
    }
}

/// Resolves tracks against a definite inner size (the container's content-box
/// size in this axis); gaps are subtracted inside.
fn resolve_definite(tracks: &[LayoutTrackBreadth], inner: f32, gap: f32) -> Vec<f32> {
    let gaps_total = gap * tracks.len().saturating_sub(1) as f32;
    let available = (inner - gaps_total).max(0.0);
    let mut sizes = vec![0.0f32; tracks.len()];
    let mut fixed_sum = 0.0f32;
    // Flexible tracks as (index, fr weight, minimum size).
    let mut flex: Vec<(usize, f32, f32)> = Vec::new();
    let mut auto = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        match *t {
            LayoutTrackBreadth::Px(v) => {
                sizes[i] = v.max(0.0);
                fixed_sum += sizes[i];
            }
            LayoutTrackBreadth::Percent(p) => {
                sizes[i] = (p / 100.0 * inner).max(0.0);
                fixed_sum += sizes[i];
            }
            LayoutTrackBreadth::Fr(f) => flex.push((i, f.max(0.0), 0.0)),
            LayoutTrackBreadth::Auto => auto.push(i),
            LayoutTrackBreadth::MinMax { min, max } => {
                let min_px = min_basis_definite(min, inner);
                match max {
                    TrackBreadth::Fr(f) => flex.push((i, f.max(0.0), min_px)),
                    TrackBreadth::Auto => {
                        // Definite axis: an `auto` max is sized at the min.
                        sizes[i] = min_px;
                        fixed_sum += sizes[i];
                    }
                    fixed => {
                        // Fixed max at face value, floored at the min (min
                        // wins when larger). Never shrunk to fit: overflow
                        // is kept (see module limitations).
                        let max_px = fixed_bound(fixed, inner).unwrap_or(0.0);
                        sizes[i] = max_px.max(min_px);
                        fixed_sum += sizes[i];
                    }
                }
            }
        }
    }
    let leftover = available - fixed_sum;
    if flex.iter().any(|&(_, w, _)| w > 0.0) {
        distribute_flexible(&mut sizes, &flex, leftover);
    } else {
        // No positive flexible weight (the historical `fr_sum == 0` case):
        // zero-weight flexible tracks sit at their minimum, and `auto`
        // tracks share what is left.
        for &(i, _, min_px) in &flex {
            sizes[i] = min_px;
        }
        if !auto.is_empty() {
            let each = leftover.max(0.0) / auto.len() as f32;
            for &i in &auto {
                sizes[i] = each;
            }
        }
    }
    sizes
}

/// Resolves tracks when the container's size in this axis is indefinite.
fn resolve_indefinite(tracks: &[LayoutTrackBreadth], content: &[f32]) -> Vec<f32> {
    tracks
        .iter()
        .enumerate()
        .map(|(i, t)| match *t {
            LayoutTrackBreadth::Px(v) => v.max(0.0),
            LayoutTrackBreadth::Percent(_) => 0.0,
            LayoutTrackBreadth::Fr(_) | LayoutTrackBreadth::Auto => content[i].max(0.0),
            LayoutTrackBreadth::MinMax { min, max } => {
                let min_px = min_basis_indefinite(min);
                match max {
                    // Fixed max: `%` resolves to zero (no basis), `px` keeps
                    // its size; either way the min floors the result.
                    TrackBreadth::Px(v) => v.max(0.0).max(min_px),
                    TrackBreadth::Percent(_) => min_px,
                    // Flexible/content max: largest measured content,
                    // floored at the min. A hand-built nested `MinMax` max
                    // is tolerated the same way.
                    TrackBreadth::Fr(_) | TrackBreadth::Auto | TrackBreadth::MinMax { .. } => {
                        content[i].max(0.0).max(min_px)
                    }
                }
            }
        })
        .collect()
}

/// Start coordinate of track `index` relative to the grid's content box.
fn track_start(sizes: &[f32], index: usize, gap: f32) -> f32 {
    let before = sizes.iter().take(index).sum::<f32>();
    before + gap * index as f32
}

/// Combined size of tracks `index..index+span` including the gaps between.
fn track_extent(sizes: &[f32], index: usize, span: usize, gap: f32) -> f32 {
    let sum: f32 = sizes.iter().skip(index).take(span).sum();
    sum + gap * span.saturating_sub(1) as f32
}

/// True when cells `(row..row+rs, col..col+cs)` are all free in `ncols`.
fn fits(
    occupied: &[(usize, usize)],
    row: usize,
    col: usize,
    rs: usize,
    cs: usize,
    ncols: usize,
) -> bool {
    if col + cs > ncols {
        return false;
    }
    !(row..row + rs).any(|r| (col..col + cs).any(|c| occupied.contains(&(r, c))))
}

/// Finds a free area for a partially/fully auto-placed item. The cursor never
/// rewinds on rows (sparse placement); a fixed row/col is honoured directly.
fn find_position(
    occupied: &[(usize, usize)],
    ncols: usize,
    fixed_row: Option<usize>,
    fixed_col: Option<usize>,
    rs: usize,
    cs: usize,
    cursor: (usize, usize),
) -> (usize, usize) {
    let start_row = fixed_row.unwrap_or(cursor.0);
    let rows_to_scan = ncols + occupied.len() + 2;
    for r in start_row..start_row + rows_to_scan {
        if let Some(fc) = fixed_col {
            // A fixed column is honoured exactly; only the row is scanned.
            if fits(occupied, r, fc, rs, cs, ncols) {
                return (r, fc);
            }
            break;
        }
        // Sparse row-major scan: on the cursor row start at the cursor column
        // (skipping cells already taken by earlier, explicitly placed items),
        // and on later rows start at column 0.
        let col_start = if r == cursor.0 { cursor.1 } else { 0 };
        for c in col_start..ncols {
            if fits(occupied, r, c, rs, cs, ncols) {
                return (r, c);
            }
        }
    }
    // Unreachable with cs <= ncols and an unbounded supply of empty rows;
    // this is only a defensive fallback.
    (start_row, fixed_col.unwrap_or(0))
}

fn resolve_align(
    s: &gudea_engine::style::ComputedStyle,
    container_align: AlignItems,
) -> AlignItems {
    match s.align_self {
        // `align-self: auto` uses the grid container's `align-items`, which
        // lives on the container style, not on the item's own style.
        AlignSelf::Auto => container_align,
        AlignSelf::Stretch => AlignItems::Stretch,
        AlignSelf::Center => AlignItems::Center,
        AlignSelf::FlexStart => AlignItems::FlexStart,
        AlignSelf::FlexEnd => AlignItems::FlexEnd,
    }
}

/// Lays out the in-flow grid items of container `b`.
///
/// `content_width` and `content_top` are the container's content-box width and
/// top y (in border-top coordinates); `content_h_spec` is its definite content
/// height, if any. Returns the content-box bottom y in the same coordinates.
pub(crate) fn layout_grid_children(
    b: &mut LayoutBox,
    in_flow: &[usize],
    content_width: f32,
    content_top: f32,
    content_h_spec: Option<f32>,
    measurer: &dyn TextMeasurer,
) -> f32 {
    if in_flow.is_empty() {
        return content_top;
    }
    let style = b.style;
    // Layout-owned track overrides win over the computed-style lists (the
    // override is the only way to supply `minmax()` tracks today).
    let declared_cols =
        declared_tracks(style.grid_template_columns, b.extras.grid_template_columns);
    let declared_rows = declared_tracks(style.grid_template_rows, b.extras.grid_template_rows);

    // Track counts: authored tracks plus any tracks a positive line requires.
    let mut ncols = declared_cols.len().max(1);
    let mut nrows = declared_rows.len().max(1);
    for &idx in in_flow {
        let s = b.children[idx].style;
        ncols = ncols
            .max(positive_extent(s.grid_column_start))
            .max(positive_extent(s.grid_column_end));
        nrows = nrows
            .max(positive_extent(s.grid_row_start))
            .max(positive_extent(s.grid_row_end));
    }

    let col_gap = resolve_px(style.column_gap, content_width)
        .unwrap_or(0.0)
        .max(0.0);
    let row_gap = resolve_px(style.row_gap, content_h_spec.unwrap_or(0.0))
        .unwrap_or(0.0)
        .max(0.0);

    let col_tracks = synthesize(&declared_cols, ncols);
    let col_sizes = resolve_definite(&col_tracks, content_width, col_gap);

    // ---- placement (explicit line numbers resolved against final counts) ----
    let mut items: Vec<Item> = Vec::with_capacity(in_flow.len());
    for &idx in in_flow {
        let s = b.children[idx].style;
        let (col, col_span) = axis_range(s.grid_column_start, s.grid_column_end, ncols);
        let (row, row_span) = axis_range(s.grid_row_start, s.grid_row_end, nrows);
        items.push(Item {
            col,
            col_span: col_span.max(1).min(ncols),
            row,
            row_span: row_span.max(1),
        });
    }
    let mut occupied: Vec<(usize, usize)> = Vec::new();
    let mut placements: Vec<Placement> = Vec::with_capacity(items.len());
    let mut cursor = (0usize, 0usize);
    for item in &items {
        let (row, col) = find_position(
            &occupied,
            ncols,
            item.row,
            item.col,
            item.row_span,
            item.col_span,
            cursor,
        );
        for r in row..row + item.row_span {
            for c in col..col + item.col_span {
                occupied.push((r, c));
            }
        }
        nrows = nrows.max(row + item.row_span);
        if item.col.is_none() {
            let next = col + item.col_span;
            cursor = if next >= ncols {
                (row + 1, 0)
            } else {
                (row, next)
            };
        }
        placements.push(Placement {
            col,
            col_span: item.col_span,
            row,
            row_span: item.row_span,
        });
    }

    // ---- measure pass (column areas are definite) ----
    let measure_cb = ContainingBlock {
        x: 0.0,
        width: content_width,
        height: content_h_spec,
    };
    let mut outer_h = vec![0.0f32; in_flow.len()];
    for (k, &idx) in in_flow.iter().enumerate() {
        let p = placements[k];
        let child = &mut b.children[idx];
        let s = child.style;
        let area_w = track_extent(&col_sizes, p.col, p.col_span, col_gap);
        let bp_h = s.border_width.left + s.padding.left + s.padding.right + s.border_width.right;
        let ml = resolve_or_zero(s.margin.left, content_width);
        let mr = resolve_or_zero(s.margin.right, content_width);
        let mt = resolve_or_zero(s.margin.top, content_width);
        let mb = resolve_or_zero(s.margin.bottom, content_width);
        let c = child.extras.constraints;
        let cw =
            specified_content_width(&s, area_w, bp_h).unwrap_or((area_w - bp_h - ml - mr).max(0.0));
        // Percentage min/max-width resolves against the grid area's inline
        // size (the item's containing block), not the whole container.
        let cw = clamp_axis(&s, c, cw, Some(area_w), bp_h, true);
        let _ = layout_block(
            child,
            &measure_cb,
            WidthMode::Explicit {
                content_width: cw,
                border_x: 0.0,
                margin_left: ml,
                margin_right: mr,
            },
            None,
            false,
            measurer,
        );
        outer_h[k] = child.border_box.height + mt + mb;
    }

    // ---- row tracks ----
    let row_tracks = synthesize(&declared_rows, nrows);
    let row_sizes = match content_h_spec {
        Some(h) => resolve_definite(&row_tracks, h, row_gap),
        None => {
            let mut content = vec![0.0f32; nrows];
            for (k, p) in placements.iter().enumerate() {
                content[p.row] = content[p.row].max(outer_h[k]);
            }
            resolve_indefinite(&row_tracks, &content)
        }
    };

    // ---- final layout of each item in its grid area ----
    let mut bottom = content_top;
    for (k, &idx) in in_flow.iter().enumerate() {
        let p = placements[k];
        let area_x = b.content_box.x + track_start(&col_sizes, p.col, col_gap);
        let area_y = content_top + track_start(&row_sizes, p.row, row_gap);
        let area_w = track_extent(&col_sizes, p.col, p.col_span, col_gap);
        let area_h = track_extent(&row_sizes, p.row, p.row_span, row_gap);

        let child = &mut b.children[idx];
        let s = child.style;
        let bp_h = s.border_width.left + s.padding.left + s.padding.right + s.border_width.right;
        let bp_v = s.border_width.top + s.padding.top + s.padding.bottom + s.border_width.bottom;
        let ml = resolve_or_zero(s.margin.left, content_width);
        let mr = resolve_or_zero(s.margin.right, content_width);
        let mt = resolve_or_zero(s.margin.top, content_width);
        let mb = resolve_or_zero(s.margin.bottom, content_width);

        let align = resolve_align(&s, b.style.align_items);
        let stretch = align == AlignItems::Stretch && matches!(s.height, SizeValue::Auto);
        let used_outer_h = if stretch { area_h } else { outer_h[k] };
        let offset_y = match align {
            AlignItems::Stretch | AlignItems::FlexStart => 0.0,
            AlignItems::Center => (area_h - used_outer_h) / 2.0,
            AlignItems::FlexEnd => area_h - used_outer_h,
        };
        let c = child.extras.constraints;
        let content_h = (used_outer_h - bp_v - mt - mb).max(0.0);
        let content_h = clamp_axis(&s, c, content_h, content_h_spec, bp_v, false);
        let content_w =
            specified_content_width(&s, area_w, bp_h).unwrap_or((area_w - bp_h - ml - mr).max(0.0));
        let content_w = clamp_axis(&s, c, content_w, Some(area_w), bp_h, true);

        let _ = layout_block(
            child,
            &measure_cb,
            WidthMode::Explicit {
                content_width: content_w,
                border_x: 0.0,
                margin_left: ml,
                margin_right: mr,
            },
            Some(content_h),
            false,
            measurer,
        );
        child.place_at(area_x + ml, area_y + mt + offset_y);
        bottom = bottom.max(area_y + area_h);
    }
    bottom.max(content_top)
}
