//! CSS table layout for the documented subset.
//!
//! Supported: `display: table` / `inline-table` with `table-row` / `table-cell`
//! children and the three row-group displays (`table-header-group`,
//! `table-row-group`, `table-footer-group`); `table-layout: fixed|auto`;
//! `border-collapse: collapse|separate` with `border-spacing`; cell
//! padding/border; row heights from cell content; and cell-content
//! `vertical-align: top|middle|bottom`.
//!
//! # Algorithm
//!
//! 1. **Structure.** Rows are collected in DOM order from the table's
//!    children (a direct `table-row`, or a `table-row` inside a row group).
//!    Cell indices are the `table-cell` children of each row. The column
//!    count is the widest row. One cell occupies exactly one grid cell.
//! 2. **Columns.** `fixed` reads explicit widths from the first row, then
//!    distributes the leftover space over the columns that had no width (or
//!    over all columns when every one was specified). `auto` sizes each
//!    column to the widest cell max-content width, then distributes leftover
//!    space equally over all columns. Explicit widths and percentages are
//!    resolved against the table content width; `box-sizing` is honoured.
//! 3. **Rows.** Every cell is measured once at its column width and margin
//!    box; a row's height is the tallest measured cell (or its explicit
//!    `height`, when larger).
//! 4. **Placement.** Cells are placed at their grid position, stretched to
//!    the full row height; margins, padding and borders sit outside their
//!    content. `vertical-align` shifts the *content* (line fragments and
//!    child boxes) inside the cell without moving its border box. Row and row
//!    group boxes receive the band they occupy.
//!
//! # Documented limitations / non-goals
//!
//! * This is **not** the full CSS 2.1 table algorithm: no row/column spans
//!   (there is no `colspan`/`rowspan` data in the layout input — see the
//!   style contract), no anonymous table objects, no `table-caption`, no
//!   `border-spacing` collapsing between nested tables, and no fragmentation
//!   (pagination/columns).
//! * `border-collapse: collapse` only suppresses border spacing; adjacent
//!   cell borders are **not** merged into one shared border (a per-cell
//!   border is painted at each cell's declared width).
//! * Leftover space in `auto` mode is distributed equally rather than in
//!   proportion to each column's max-content width.
//! * Cell `vertical-align: baseline` behaves like `top` (there is no baseline
//!   model); other keywords are invalid declarations in the style engine.
//! * Floats in table formatting contexts, fixed table width from an
//!   enclosing block that is not the containing block, and separator rows
//!   created by `display: table-column` are non-goals.

use gudea_engine::style::{BorderCollapse, ComputedStyle, TableLayout, VerticalAlign};

use crate::block::{layout_block, ContainingBlock, WidthMode};
use crate::geometry::{resolve_or_zero, resolve_px, specified_content_width, Rect};
use crate::inline::preferred_widths;
use crate::model::{BoxKind, LayoutBox};
use crate::text::TextMeasurer;

/// A logical row: the path from the table box to the row box, plus the child
/// indices of its cells.
#[derive(Clone, Debug)]
struct RowRef {
    path: Vec<usize>,
    cells: Vec<usize>,
}

/// Borrow the box at `path` (a sequence of child indices) from `root`.
fn at<'a>(root: &'a LayoutBox, path: &[usize]) -> &'a LayoutBox {
    let mut cur = root;
    for &i in path {
        cur = &cur.children[i];
    }
    cur
}

/// Mutably borrow the box at `path` from `root`.
fn at_mut<'a>(root: &'a mut LayoutBox, path: &[usize]) -> &'a mut LayoutBox {
    let mut cur = root;
    for &i in path {
        cur = &mut cur.children[i];
    }
    cur
}

fn cell_path(row: &RowRef, cell_index: usize) -> Vec<usize> {
    let mut p = row.path.clone();
    p.push(cell_index);
    p
}

fn cell_indices(row: &LayoutBox) -> Vec<usize> {
    row.children
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == BoxKind::TableCell && !c.is_out_of_flow())
        .map(|(i, _)| i)
        .collect()
}

/// Collect rows in DOM order from the table's in-flow children.
fn collect_rows(b: &LayoutBox, in_flow: &[usize]) -> Vec<RowRef> {
    let mut rows = Vec::new();
    for &i in in_flow {
        if b.children[i].is_out_of_flow() {
            continue;
        }
        match b.children[i].kind {
            BoxKind::TableRow => rows.push(RowRef {
                path: vec![i],
                cells: cell_indices(&b.children[i]),
            }),
            BoxKind::TableRowGroup => {
                for (j, child) in b.children[i].children.iter().enumerate() {
                    if child.kind == BoxKind::TableRow && !child.is_out_of_flow() {
                        rows.push(RowRef {
                            path: vec![i, j],
                            cells: cell_indices(child),
                        });
                    }
                }
            }
            _ => {} // stray children are ignored, never faked as rows
        }
    }
    rows
}

fn border_padding_h(s: &ComputedStyle) -> f32 {
    s.border_width.left + s.padding.left + s.padding.right + s.border_width.right
}

fn border_padding_v(s: &ComputedStyle) -> f32 {
    s.border_width.top + s.padding.top + s.padding.bottom + s.border_width.bottom
}

fn margins(s: &ComputedStyle, basis: f32) -> (f32, f32, f32, f32) {
    (
        resolve_or_zero(s.margin.left, basis),
        resolve_or_zero(s.margin.right, basis),
        resolve_or_zero(s.margin.top, basis),
        resolve_or_zero(s.margin.bottom, basis),
    )
}

/// Horizontal/vertical border spacing actually used by this table. The
/// collapsed border model uses none.
fn spacing(b: &LayoutBox) -> (f32, f32) {
    if b.style.border_collapse == BorderCollapse::Collapse {
        (0.0, 0.0)
    } else {
        (
            b.style.border_spacing.horizontal.max(0.0),
            b.style.border_spacing.vertical.max(0.0),
        )
    }
}

/// Outer (margin-box) preferred width of one cell: explicit width when set,
/// otherwise its max-content width, plus margins, padding and border.
fn cell_outer_pref(cell: &LayoutBox, measurer: &dyn TextMeasurer, cw: f32) -> f32 {
    let s = cell.style;
    let bp = border_padding_h(&s);
    let (ml, mr, _, _) = margins(&s, cw);
    let content = match specified_content_width(&s, cw, bp) {
        Some(w) => w,
        None => preferred_widths(cell, measurer, cw).1,
    };
    content + bp + ml + mr
}

/// Intrinsic (min-content = max-content) width of a table's content box.
///
/// Used for `inline-table` shrink-to-fit and for a table nested in inline
/// content. The table's own margins/padding/border are added by the caller.
pub(crate) fn table_preferred_widths(
    b: &LayoutBox,
    measurer: &dyn TextMeasurer,
    cw: f32,
) -> (f32, f32) {
    let all: Vec<usize> = (0..b.children.len()).collect();
    let rows = collect_rows(b, &all);
    let ncols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if ncols == 0 {
        return (0.0, 0.0);
    }
    let (space_h, _) = spacing(b);
    let mut widths = vec![0.0f32; ncols];
    for r in &rows {
        let row = at(b, &r.path);
        for (c, &ci) in r.cells.iter().enumerate() {
            widths[c] = widths[c].max(cell_outer_pref(&row.children[ci], measurer, cw));
        }
    }
    let total = widths.iter().sum::<f32>() + space_h * (ncols - 1) as f32;
    (total, total)
}

/// Shift only a cell's *content* (lines, fragments and child boxes) down by
/// `dy`, leaving its border/padding/content rects at the full row height.
fn shift_content(b: &mut LayoutBox, dy: f32) {
    for line in b.lines.iter_mut() {
        line.y += dy;
        for fragment in line.fragments.iter_mut() {
            fragment.y += dy;
        }
    }
    for fragment in b.fragments.iter_mut() {
        fragment.y += dy;
    }
    for child in b.children.iter_mut() {
        child.translate(0.0, dy);
    }
}

/// Column widths for the table content box `inner`, from the documented
/// fixed/auto algorithms.
fn column_widths(
    b: &LayoutBox,
    rows: &[RowRef],
    ncols: usize,
    inner: f32,
    content_width: f32,
    measurer: &dyn TextMeasurer,
) -> Vec<f32> {
    let mut widths = vec![0.0f32; ncols];
    if b.style.table_layout == TableLayout::Fixed {
        // Explicit widths come from the first row only (CSS 2.1 §17.5.2.1),
        // simplified: no header-cell override and no "table must be wider"
        // precondition.
        let mut specified = vec![false; ncols];
        if let Some(first) = rows.first() {
            let row = at(b, &first.path);
            for (c, &ci) in first.cells.iter().enumerate() {
                let cell = &row.children[ci];
                let bp = border_padding_h(&cell.style);
                if let Some(w) = specified_content_width(&cell.style, content_width, bp) {
                    let (ml, mr, _, _) = margins(&cell.style, content_width);
                    widths[c] = w + bp + ml + mr;
                    specified[c] = true;
                }
            }
        }
        let sum: f32 = widths.iter().sum();
        let leftover = (inner - sum).max(0.0);
        let flexible = specified.iter().filter(|&&s| !s).count();
        if flexible > 0 {
            let each = leftover / flexible as f32;
            for c in 0..ncols {
                if !specified[c] {
                    widths[c] = each;
                }
            }
        } else if ncols > 0 {
            let each = leftover / ncols as f32;
            for w in widths.iter_mut() {
                *w += each;
            }
        }
    } else {
        // Auto: each column is at least the widest cell's max-content width.
        for r in rows {
            let row = at(b, &r.path);
            for (c, &ci) in r.cells.iter().enumerate() {
                widths[c] =
                    widths[c].max(cell_outer_pref(&row.children[ci], measurer, content_width));
            }
        }
        let sum: f32 = widths.iter().sum();
        let leftover = (inner - sum).max(0.0);
        if ncols > 0 && leftover > 0.0 {
            let each = leftover / ncols as f32;
            for w in widths.iter_mut() {
                *w += each;
            }
        }
    }
    widths
}

/// Lays out the in-flow rows/cells of a table container `b`.
///
/// `content_width` and `content_top` are the table's content-box width and
/// top y (the latter relative to the table's own border-box top). Returns
/// the content-box bottom y in the same coordinate system.
pub(crate) fn layout_table_children(
    b: &mut LayoutBox,
    in_flow: &[usize],
    content_width: f32,
    content_top: f32,
    measurer: &dyn TextMeasurer,
) -> f32 {
    let rows = collect_rows(b, in_flow);
    if rows.is_empty() {
        return content_top;
    }
    let ncols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(1);
    let table_x = b.content_box.x;
    let (space_h, space_v) = spacing(b);
    let inner = (content_width - space_h * ncols.saturating_sub(1) as f32).max(0.0);

    // Explicit row heights (px) are a minimum for the measured row height.
    let row_min_h: Vec<f32> = rows
        .iter()
        .map(|r| {
            resolve_px(at(b, &r.path).style.height, content_width)
                .unwrap_or(0.0)
                .max(0.0)
        })
        .collect();

    let col_w = column_widths(b, &rows, ncols, inner, content_width, measurer);

    // ---- measure pass: cell heights at their final column widths ----
    let measure_cb = ContainingBlock {
        x: 0.0,
        width: content_width,
        height: None,
    };
    let mut cell_outer_h: Vec<Vec<f32>> = Vec::with_capacity(rows.len());
    let mut cell_content_h: Vec<Vec<f32>> = Vec::with_capacity(rows.len());
    for r in &rows {
        let mut heights = Vec::with_capacity(r.cells.len());
        let mut natural = Vec::with_capacity(r.cells.len());
        for (c, &ci) in r.cells.iter().enumerate() {
            let cell = at_mut(b, &cell_path(r, ci));
            let s = cell.style;
            let (ml, mr, mt, mb) = margins(&s, content_width);
            let cw = (col_w[c] - border_padding_h(&s) - ml - mr).max(0.0);
            let _ = layout_block(
                cell,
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
            heights.push(cell.border_box.height + mt + mb);
            natural.push(cell.content_box.height);
        }
        cell_outer_h.push(heights);
        cell_content_h.push(natural);
    }
    let row_h: Vec<f32> = cell_outer_h
        .iter()
        .enumerate()
        .map(|(ri, heights)| {
            let measured = heights.iter().copied().fold(0.0f32, f32::max);
            measured.max(row_min_h[ri])
        })
        .collect();

    // ---- placement ----
    let mut y = content_top;
    for (ri, r) in rows.iter().enumerate() {
        // Row band.
        {
            let row = at_mut(b, &r.path);
            row.border_box = Rect::new(table_x, y, content_width, row_h[ri]);
            row.padding_box = row.border_box;
            row.content_box = row.border_box;
        }

        let mut x = table_x;
        for (c, &ci) in r.cells.iter().enumerate() {
            let cell = at_mut(b, &cell_path(r, ci));
            let s = cell.style;
            let (ml, mr, mt, mb) = margins(&s, content_width);
            let cw = (col_w[c] - border_padding_h(&s) - ml - mr).max(0.0);
            let ch = (row_h[ri] - border_padding_v(&s) - mt - mb).max(0.0);
            let _ = layout_block(
                cell,
                &measure_cb,
                WidthMode::Explicit {
                    content_width: cw,
                    border_x: 0.0,
                    margin_left: ml,
                    margin_right: mr,
                },
                Some(ch),
                false,
                measurer,
            );
            cell.place_at(x + ml, y + mt);

            // `vertical-align` moves content inside the stretched cell.
            let free = (ch - cell_content_h[ri][c]).max(0.0);
            let dy = match s.vertical_align {
                VerticalAlign::Baseline | VerticalAlign::Top => 0.0,
                VerticalAlign::Middle => free / 2.0,
                VerticalAlign::Bottom => free,
            };
            if dy > 0.0 {
                shift_content(cell, dy);
            }

            x += col_w[c] + space_h;
        }
        y += row_h[ri] + space_v;
    }

    // Row group boxes span the union of their rows' bands.
    for i in 0..b.children.len() {
        if b.children[i].kind != BoxKind::TableRowGroup || b.children[i].is_out_of_flow() {
            continue;
        }
        let mut top = f32::MAX;
        let mut bottom = 0.0f32;
        for rc in &b.children[i].children {
            if rc.kind == BoxKind::TableRow {
                top = top.min(rc.border_box.y);
                bottom = bottom.max(rc.border_box.y + rc.border_box.height);
            }
        }
        if top == f32::MAX {
            continue;
        }
        let group = &mut b.children[i];
        group.border_box = Rect::new(table_x, top, content_width, (bottom - top).max(0.0));
        group.padding_box = group.border_box;
        group.content_box = group.border_box;
    }

    // `y` is one spacing past the last row; drop that trailing gap.
    let bottom = if space_v > 0.0 { y - space_v } else { y };
    bottom.max(content_top)
}
