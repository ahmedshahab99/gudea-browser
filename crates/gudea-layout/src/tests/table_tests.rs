//! CSS table layout tests: exact border-box/content-box/fragment geometry.
//!
//! Uses the documented placeholder text metrics (8 px per character at the
//! default 16 px font size) and a one-line cell height of 19.2 px. Epsilon
//! 1e-3 (see [`super::approx`]).

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    BorderCollapse, BorderSpacing, ComputedStyle, DisplayMode, EdgeF32, SizeValue, TableLayout,
    VerticalAlign, WhiteSpaceMode,
};

use super::{approx, find, run};
use crate::{BoxKind, StyleMap};

struct Fixture {
    doc: Document,
    table: NodeId,
    rows: Vec<NodeId>,
    cells: Vec<Vec<NodeId>>,
    styles: StyleMap,
}

fn table_style() -> ComputedStyle {
    let mut s = super::block_style();
    s.display = DisplayMode::Table;
    s
}

fn row_style() -> ComputedStyle {
    let mut s = super::block_style();
    s.display = DisplayMode::TableRow;
    s
}

fn cell_style() -> ComputedStyle {
    let mut s = super::block_style();
    s.display = DisplayMode::TableCell;
    s
}

fn group_style(display: DisplayMode) -> ComputedStyle {
    let mut s = super::block_style();
    s.display = display;
    s
}

fn fixture(rows: usize, cols: usize) -> Fixture {
    let mut doc = Document::new();
    let root = doc.root();
    let table = doc.create_element("table");
    doc.append_child(root, table).unwrap();
    let mut row_ids = Vec::new();
    let mut cell_ids = Vec::new();
    for _ in 0..rows {
        let row = doc.create_element("tr");
        doc.append_child(table, row).unwrap();
        row_ids.push(row);
        let mut in_row = Vec::new();
        for _ in 0..cols {
            let cell = doc.create_element("td");
            doc.append_child(row, cell).unwrap();
            let text = doc.create_text("AB"); // two chars = 16 px
            doc.append_child(cell, text).unwrap();
            in_row.push(cell);
        }
        cell_ids.push(in_row);
    }
    let mut styles = StyleMap::new();
    styles.insert(table, table_style());
    for &r in &row_ids {
        styles.insert(r, row_style());
    }
    for row in &cell_ids {
        for &c in row {
            styles.insert(c, cell_style());
        }
    }
    Fixture {
        doc,
        table,
        rows: row_ids,
        cells: cell_ids,
        styles,
    }
}

fn set_cell_text(f: &mut Fixture, r: usize, c: usize, text: &str) {
    let id = f.cells[r][c];
    let existing: Vec<NodeId> = f.doc.children(id).to_vec();
    for child in existing {
        f.doc.remove_child(id, child).unwrap();
    }
    let t = f.doc.create_text(text);
    f.doc.append_child(id, t).unwrap();
}

fn edit_cell(f: &mut Fixture, r: usize, c: usize, edit: impl FnOnce(&mut ComputedStyle)) {
    let id = f.cells[r][c];
    let mut s = *f.styles.get(id).unwrap();
    edit(&mut s);
    f.styles.insert(id, s);
}

fn edit_table(f: &mut Fixture, edit: impl FnOnce(&mut ComputedStyle)) {
    let mut s = *f.styles.get(f.table).unwrap();
    edit(&mut s);
    f.styles.insert(f.table, s);
}

fn edit_row(f: &mut Fixture, r: usize, edit: impl FnOnce(&mut ComputedStyle)) {
    let id = f.rows[r];
    let mut s = *f.styles.get(id).unwrap();
    edit(&mut s);
    f.styles.insert(id, s);
}

fn edges(v: f32) -> EdgeF32 {
    EdgeF32 {
        top: v,
        right: v,
        bottom: v,
        left: v,
    }
}

fn spacing(style: &mut ComputedStyle, h: f32, v: f32) {
    style.border_spacing = BorderSpacing {
        horizontal: h,
        vertical: v,
    };
}

// ---------------------------------------------------------------------------
// Auto column sizing
// ---------------------------------------------------------------------------

#[test]
fn auto_two_columns_share_leftover_evenly() {
    let f = fixture(1, 2);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.x, 0.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 100.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 100.0);
    approx(find(&res, f.table).border_box.height, 19.2);
}

#[test]
fn auto_three_columns_share_leftover_evenly() {
    let f = fixture(1, 3);
    let res = run(&f.doc, f.table, &f.styles, 300.0);
    for (i, &c) in f.cells[0].iter().enumerate() {
        approx(find(&res, c).border_box.x, (i * 100) as f32);
        approx(find(&res, c).border_box.width, 100.0);
    }
}

#[test]
fn auto_column_width_uses_widest_cell_in_that_column() {
    let mut f = fixture(2, 2);
    set_cell_text(&mut f, 0, 0, "ABCDEF"); // 48 px
    set_cell_text(&mut f, 0, 1, "A"); // 8 px
    set_cell_text(&mut f, 1, 0, "A");
    set_cell_text(&mut f, 1, 1, "A");
    let res = run(&f.doc, f.table, &f.styles, 100.0);
    // 48 + 8 = 56; leftover 44 → +22 per column → 70 / 30.
    approx(find(&res, f.cells[0][1]).border_box.x, 70.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 30.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 19.2);
}

#[test]
fn auto_single_column_fills_table_width() {
    let f = fixture(1, 1);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.x, 0.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 200.0);
}

#[test]
fn auto_never_shrinks_below_max_content_width() {
    let f = fixture(1, 2);
    let res = run(&f.doc, f.table, &f.styles, 20.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 16.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 16.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 16.0);
}

#[test]
fn auto_explicit_cell_width_is_a_column_minimum() {
    let mut f = fixture(1, 2);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Px(50.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    // 50 + 16 = 66; leftover 134 → +67 per column → 117 / 83.
    approx(find(&res, f.cells[0][0]).border_box.width, 117.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 117.0);
}

#[test]
fn auto_empty_cell_has_no_intrinsic_width() {
    let mut f = fixture(1, 2);
    set_cell_text(&mut f, 0, 0, "");
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    // 0 + 16 = 16; leftover 184 → +92 per column → 92 / 108.
    approx(find(&res, f.cells[0][0]).border_box.width, 92.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 92.0);
}

// ---------------------------------------------------------------------------
// Fixed column sizing
// ---------------------------------------------------------------------------

#[test]
fn fixed_explicit_widths_without_leftover() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Px(60.0));
    edit_cell(&mut f, 0, 1, |s| s.width = SizeValue::Px(80.0));
    let res = run(&f.doc, f.table, &f.styles, 140.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 60.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 60.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 80.0);
}

#[test]
fn fixed_distributes_leftover_over_all_specified_columns() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Px(60.0));
    edit_cell(&mut f, 0, 1, |s| s.width = SizeValue::Px(80.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    // 60 leftover → +30 each → 90 / 110.
    approx(find(&res, f.cells[0][0]).border_box.width, 90.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 90.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 110.0);
}

#[test]
fn fixed_gives_leftover_to_columns_without_explicit_width() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Px(50.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 50.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 50.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 150.0);
}

#[test]
fn fixed_with_no_widths_makes_equal_columns() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 100.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 100.0);
}

#[test]
fn fixed_reads_widths_from_first_row_only() {
    let mut f = fixture(2, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Px(40.0));
    edit_cell(&mut f, 0, 1, |s| s.width = SizeValue::Px(60.0));
    edit_cell(&mut f, 1, 0, |s| s.width = SizeValue::Px(100.0));
    edit_cell(&mut f, 1, 1, |s| s.width = SizeValue::Px(100.0));
    let res = run(&f.doc, f.table, &f.styles, 100.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 40.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 40.0);
    approx(find(&res, f.cells[1][0]).border_box.width, 40.0);
    approx(find(&res, f.cells[1][1]).border_box.x, 40.0);
}

#[test]
fn fixed_percentage_widths_resolve_against_table_content_width() {
    let mut f = fixture(1, 3);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| s.width = SizeValue::Percent(25.0));
    edit_cell(&mut f, 0, 1, |s| s.width = SizeValue::Percent(25.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 50.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 50.0);
    approx(find(&res, f.cells[0][2]).border_box.x, 100.0);
    approx(find(&res, f.cells[0][2]).border_box.width, 100.0);
}

#[test]
fn fixed_border_box_width_subtracts_cell_border_and_padding() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    edit_cell(&mut f, 0, 0, |s| {
        s.width = SizeValue::Px(60.0);
        s.box_sizing = gudea_engine::style::BoxSizing::BorderBox;
        s.padding = edges(5.0);
        s.border_width = edges(1.0);
    });
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    // 60 px border-box stays 60 px outer; the other column gets the rest.
    approx(find(&res, f.cells[0][0]).border_box.width, 60.0);
    approx(find(&res, f.cells[0][0]).content_box.width, 48.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 60.0);
    approx(find(&res, f.cells[0][1]).border_box.width, 140.0);
}

// ---------------------------------------------------------------------------
// Rows, heights and cell content
// ---------------------------------------------------------------------------

#[test]
fn multi_row_cells_are_placed_in_a_grid() {
    let f = fixture(2, 2);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.y, 0.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 100.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 19.2);
    approx(find(&res, f.cells[1][1]).border_box.x, 100.0);
    approx(find(&res, f.cells[1][1]).border_box.y, 19.2);
    approx(find(&res, f.table).border_box.height, 38.4);
}

#[test]
fn three_row_heights_accumulate() {
    let f = fixture(3, 2);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    for (i, row) in f.cells.iter().enumerate() {
        approx(find(&res, row[0]).border_box.y, i as f32 * 19.2);
    }
    approx(find(&res, f.table).border_box.height, 57.6);
}

#[test]
fn row_height_comes_from_the_tallest_cell() {
    let mut f = fixture(2, 2);
    edit_table(&mut f, |s| s.table_layout = TableLayout::Fixed);
    set_cell_text(&mut f, 0, 0, "A\nB\nC");
    edit_cell(&mut f, 0, 0, |s| {
        s.white_space = WhiteSpaceMode::Pre;
        s.width = SizeValue::Px(60.0);
    });
    let res = run(&f.doc, f.table, &f.styles, 100.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 57.6);
    approx(find(&res, f.cells[0][1]).border_box.height, 57.6);
    approx(find(&res, f.cells[1][0]).border_box.y, 57.6);
    approx(find(&res, f.table).border_box.height, 76.8);
}

#[test]
fn explicit_row_height_stretches_cells() {
    let mut f = fixture(2, 2);
    edit_row(&mut f, 0, |s| s.height = SizeValue::Px(50.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 50.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 50.0);
}

#[test]
fn explicit_cell_height_contributes_to_row_height() {
    let mut f = fixture(2, 1);
    edit_cell(&mut f, 0, 0, |s| s.height = SizeValue::Px(40.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 40.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 40.0);
}

#[test]
fn table_padding_and_border_shift_cell_origin() {
    let mut f = fixture(1, 2);
    edit_table(&mut f, |s| {
        s.padding = edges(4.0);
        s.border_width = edges(2.0);
    });
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.table).border_box.width, 200.0);
    approx(find(&res, f.table).content_box.width, 188.0);
    approx(find(&res, f.cells[0][0]).border_box.x, 6.0);
    approx(find(&res, f.cells[0][0]).border_box.y, 6.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 100.0);
}

// ---------------------------------------------------------------------------
// Border spacing / collapsing
// ---------------------------------------------------------------------------

#[test]
fn separate_border_spacing_horizontal_and_vertical() {
    let mut f = fixture(2, 2);
    edit_table(&mut f, |s| spacing(s, 10.0, 5.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 105.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 24.2);
    approx(find(&res, f.cells[1][1]).border_box.x, 105.0);
    approx(find(&res, f.table).border_box.height, 43.4);
}

#[test]
fn one_border_spacing_value_applies_to_both_axes() {
    let mut f = fixture(2, 2);
    edit_table(&mut f, |s| spacing(s, 4.0, 4.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 102.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 23.2);
    approx(find(&res, f.table).border_box.height, 42.4);
}

#[test]
fn collapsed_border_ignores_border_spacing() {
    let mut f = fixture(2, 2);
    edit_table(&mut f, |s| {
        spacing(s, 10.0, 5.0);
        s.border_collapse = BorderCollapse::Collapse;
    });
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][1]).border_box.x, 100.0);
    approx(find(&res, f.cells[1][0]).border_box.y, 19.2);
    approx(find(&res, f.table).border_box.height, 38.4);
}

#[test]
fn collapsed_border_still_uses_each_cells_border_width() {
    let mut f = fixture(1, 1);
    edit_table(&mut f, |s| s.border_collapse = BorderCollapse::Collapse);
    edit_cell(&mut f, 0, 0, |s| s.border_width = edges(2.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).content_box.x, 2.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 23.2);
}

// ---------------------------------------------------------------------------
// Cell padding, border and vertical alignment
// ---------------------------------------------------------------------------

#[test]
fn cell_padding_enlarges_row_and_insets_content() {
    let mut f = fixture(1, 1);
    edit_cell(&mut f, 0, 0, |s| s.padding = edges(3.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).border_box.width, 200.0);
    approx(find(&res, f.cells[0][0]).content_box.x, 3.0);
    approx(find(&res, f.cells[0][0]).content_box.y, 3.0);
    approx(find(&res, f.cells[0][0]).content_box.width, 194.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 25.2);
}

#[test]
fn cell_border_enlarges_row_and_insets_content() {
    let mut f = fixture(1, 1);
    edit_cell(&mut f, 0, 0, |s| s.border_width = edges(2.0));
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).content_box.x, 2.0);
    approx(find(&res, f.cells[0][0]).content_box.width, 196.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 23.2);
}

#[test]
fn cell_padding_and_border_combine() {
    let mut f = fixture(1, 1);
    edit_cell(&mut f, 0, 0, |s| {
        s.padding = edges(3.0);
        s.border_width = edges(1.0);
    });
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][0]).content_box.x, 4.0);
    approx(find(&res, f.cells[0][0]).content_box.y, 4.0);
    approx(find(&res, f.cells[0][0]).content_box.width, 192.0);
    approx(find(&res, f.cells[0][0]).border_box.height, 27.2);
}

#[test]
fn vertical_align_default_baseline_top_aligns_short_cell() {
    let mut f = fixture(1, 2);
    set_cell_text(&mut f, 0, 0, "A\nB\nC");
    edit_cell(&mut f, 0, 0, |s| s.white_space = WhiteSpaceMode::Pre);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    let short = find(&res, f.cells[0][1]);
    approx(short.lines[0].y, 0.0);
    approx(short.lines[0].fragments[0].y, 0.0);
}

#[test]
fn vertical_align_top_keeps_content_at_cell_top() {
    let mut f = fixture(1, 2);
    set_cell_text(&mut f, 0, 0, "A\nB\nC");
    edit_cell(&mut f, 0, 0, |s| s.white_space = WhiteSpaceMode::Pre);
    edit_cell(&mut f, 0, 1, |s| s.vertical_align = VerticalAlign::Top);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][1]).lines[0].y, 0.0);
}

#[test]
fn vertical_align_middle_centers_short_cell_content() {
    let mut f = fixture(1, 2);
    set_cell_text(&mut f, 0, 0, "A\nB\nC");
    edit_cell(&mut f, 0, 0, |s| s.white_space = WhiteSpaceMode::Pre);
    edit_cell(&mut f, 0, 1, |s| s.vertical_align = VerticalAlign::Middle);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    let short = find(&res, f.cells[0][1]);
    approx(short.border_box.height, 57.6);
    approx(short.lines[0].y, 19.2);
    approx(short.lines[0].fragments[0].y, 19.2);
}

#[test]
fn vertical_align_bottom_aligns_short_cell_content() {
    let mut f = fixture(1, 2);
    set_cell_text(&mut f, 0, 0, "A\nB\nC");
    edit_cell(&mut f, 0, 0, |s| s.white_space = WhiteSpaceMode::Pre);
    edit_cell(&mut f, 0, 1, |s| s.vertical_align = VerticalAlign::Bottom);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    approx(find(&res, f.cells[0][1]).lines[0].y, 38.4);
}

// ---------------------------------------------------------------------------
// Row groups, nesting and inline-table
// ---------------------------------------------------------------------------

#[test]
fn row_groups_are_flattened_into_the_grid() {
    let mut doc = Document::new();
    let root = doc.root();
    let table = doc.create_element("table");
    doc.append_child(root, table).unwrap();
    let mut groups = Vec::new();
    let mut cells = Vec::new();
    for _ in 0..2 {
        let g = doc.create_element("thead");
        doc.append_child(table, g).unwrap();
        groups.push(g);
        let row = doc.create_element("tr");
        doc.append_child(g, row).unwrap();
        let mut in_row = Vec::new();
        for _ in 0..2 {
            let cell = doc.create_element("td");
            doc.append_child(row, cell).unwrap();
            let t = doc.create_text("AB");
            doc.append_child(cell, t).unwrap();
            in_row.push(cell);
        }
        cells.push(in_row);
    }
    let mut styles = StyleMap::new();
    styles.insert(table, table_style());
    for (i, &g) in groups.iter().enumerate() {
        styles.insert(
            g,
            group_style(if i == 0 {
                DisplayMode::TableHeaderGroup
            } else {
                DisplayMode::TableRowGroup
            }),
        );
        let row = doc.children(g)[0];
        styles.insert(row, row_style());
        for &c in &cells[i] {
            styles.insert(c, cell_style());
        }
    }
    let res = run(&doc, table, &styles, 200.0);
    approx(find(&res, cells[0][0]).border_box.x, 0.0);
    approx(find(&res, cells[0][1]).border_box.x, 100.0);
    approx(find(&res, cells[1][0]).border_box.y, 19.2);
    approx(find(&res, cells[1][1]).border_box.y, 19.2);
    approx(find(&res, groups[0]).border_box.height, 19.2);
    approx(find(&res, groups[1]).border_box.y, 19.2);
    approx(find(&res, groups[1]).border_box.height, 19.2);
}

#[test]
fn row_group_with_two_rows_spans_both_bands() {
    let mut doc = Document::new();
    let root = doc.root();
    let table = doc.create_element("table");
    doc.append_child(root, table).unwrap();
    let group = doc.create_element("tbody");
    doc.append_child(table, group).unwrap();
    let mut cells = Vec::new();
    for _ in 0..2 {
        let row = doc.create_element("tr");
        doc.append_child(group, row).unwrap();
        let cell = doc.create_element("td");
        doc.append_child(row, cell).unwrap();
        let t = doc.create_text("AB");
        doc.append_child(cell, t).unwrap();
        cells.push(cell);
    }
    let mut styles = StyleMap::new();
    styles.insert(table, table_style());
    styles.insert(group, group_style(DisplayMode::TableRowGroup));
    for &r in doc.children(group) {
        styles.insert(r, row_style());
    }
    for &c in &cells {
        styles.insert(c, cell_style());
    }
    let res = run(&doc, table, &styles, 200.0);
    approx(find(&res, cells[1]).border_box.y, 19.2);
    approx(find(&res, group).border_box.y, 0.0);
    approx(find(&res, group).border_box.height, 38.4);
}

#[test]
fn nested_table_cells_use_the_inner_table_width() {
    let mut doc = Document::new();
    let root = doc.root();
    let outer = doc.create_element("table");
    doc.append_child(root, outer).unwrap();
    let row = doc.create_element("tr");
    doc.append_child(outer, row).unwrap();
    let cell = doc.create_element("td");
    doc.append_child(row, cell).unwrap();
    let inner = doc.create_element("table");
    doc.append_child(cell, inner).unwrap();
    let inner_row = doc.create_element("tr");
    doc.append_child(inner, inner_row).unwrap();
    let mut inner_cells = Vec::new();
    for _ in 0..2 {
        let c = doc.create_element("td");
        doc.append_child(inner_row, c).unwrap();
        let t = doc.create_text("AB");
        doc.append_child(c, t).unwrap();
        inner_cells.push(c);
    }
    let mut styles = StyleMap::new();
    styles.insert(outer, table_style());
    styles.insert(row, row_style());
    styles.insert(cell, cell_style());
    styles.insert(inner, table_style());
    styles.insert(inner_row, row_style());
    for &c in &inner_cells {
        styles.insert(c, cell_style());
    }
    let res = run(&doc, outer, &styles, 200.0);
    approx(find(&res, inner).border_box.width, 200.0);
    approx(find(&res, inner).border_box.y, 0.0);
    approx(find(&res, inner_cells[0]).border_box.x, 0.0);
    approx(find(&res, inner_cells[1]).border_box.x, 100.0);
    approx(find(&res, inner_cells[1]).border_box.y, 0.0);
    approx(find(&res, outer).border_box.height, 19.2);
}

fn inline_table_fixture(
    cols: usize,
    prefix_text: &str,
    spacing_h: f32,
) -> (Document, NodeId, Vec<NodeId>, StyleMap) {
    let mut doc = Document::new();
    let root = doc.root();
    let block = doc.create_element("div");
    doc.append_child(root, block).unwrap();
    if !prefix_text.is_empty() {
        let t = doc.create_text(prefix_text);
        doc.append_child(block, t).unwrap();
    }
    let table = doc.create_element("table");
    doc.append_child(block, table).unwrap();
    let row = doc.create_element("tr");
    doc.append_child(table, row).unwrap();
    let mut cells = Vec::new();
    for _ in 0..cols {
        let cell = doc.create_element("td");
        doc.append_child(row, cell).unwrap();
        let t = doc.create_text("AB");
        doc.append_child(cell, t).unwrap();
        cells.push(cell);
    }
    let mut styles = StyleMap::new();
    styles.insert(block, super::block_style());
    let mut ts = table_style();
    ts.display = DisplayMode::InlineTable;
    spacing(&mut ts, spacing_h, 0.0);
    styles.insert(table, ts);
    styles.insert(row, row_style());
    for &c in &cells {
        styles.insert(c, cell_style());
    }
    (doc, block, cells, styles)
}

#[test]
fn inline_table_is_atomic_and_shrink_to_fit() {
    let (doc, block, cells, styles) = inline_table_fixture(2, "", 0.0);
    let res = run(&doc, block, &styles, 200.0);
    let table = res.root.children[0].clone();
    assert_eq!(table.kind, BoxKind::InlineTable);
    approx(table.border_box.x, 0.0);
    approx(table.border_box.width, 32.0);
    approx(find(&res, cells[0]).border_box.x, 0.0);
    approx(find(&res, cells[1]).border_box.x, 16.0);
    approx(table.border_box.height, 19.2);
}

#[test]
fn inline_table_flows_after_inline_text() {
    let (doc, block, cells, styles) = inline_table_fixture(2, "A", 0.0);
    let res = run(&doc, block, &styles, 200.0);
    let table = res.root.children[1].clone();
    approx(table.border_box.x, 8.0); // one 8 px character before it
    approx(find(&res, cells[0]).border_box.x, 8.0);
    approx(find(&res, cells[1]).border_box.x, 24.0);
}

#[test]
fn inline_table_preferred_width_includes_border_spacing() {
    let (doc, block, cells, styles) = inline_table_fixture(2, "", 10.0);
    let res = run(&doc, block, &styles, 200.0);
    let table = res.root.children[0].clone();
    approx(table.border_box.width, 42.0);
    approx(find(&res, cells[0]).border_box.x, 0.0);
    approx(find(&res, cells[1]).border_box.x, 26.0);
}

#[test]
fn table_and_internal_boxes_have_expected_kinds_and_levels() {
    let f = fixture(1, 1);
    let res = run(&f.doc, f.table, &f.styles, 200.0);
    assert_eq!(res.root.kind, BoxKind::Table);
    assert!(res.root.is_block_level());
    assert_eq!(find(&res, f.rows[0]).kind, BoxKind::TableRow);
    assert_eq!(find(&res, f.cells[0][0]).kind, BoxKind::TableCell);
}
