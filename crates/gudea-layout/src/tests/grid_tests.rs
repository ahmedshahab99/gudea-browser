//! Grid layout tests: exact border-box geometry for tracks, gaps, placement,
//! alignment, nesting and `inline-grid`. Epsilon 1e-3 (see [`super::approx`]).

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    AlignItems, AlignSelf, BoxSizing, ComputedStyle, DisplayMode, EdgeF32, SizeValue,
};
use gudea_engine::{GridLine, TrackBound, TrackBreadth, TrackList};

use super::{approx, block_style, find, run};
use crate::constraints::{LayoutExtras, LayoutTrackBreadth, LayoutTrackList};
use crate::{BoxKind, LayoutResult, StyleMap};

fn tracks(items: &[TrackBreadth]) -> TrackList {
    TrackList::from_slice(items).expect("test track list within capacity")
}

fn grid_style() -> ComputedStyle {
    let mut s = block_style();
    s.display = DisplayMode::Grid;
    s
}

fn item(w: f32, h: f32) -> ComputedStyle {
    let mut s = block_style();
    s.width = SizeValue::Px(w);
    s.height = SizeValue::Px(h);
    s
}

/// An auto-width item of height 20: its border-box width stretches to the
/// track, so track sizes are directly observable.
fn stretch_item() -> ComputedStyle {
    let mut s = block_style();
    s.height = SizeValue::Px(20.0);
    s
}

fn mm(min: TrackBreadth, max: TrackBreadth) -> LayoutTrackBreadth {
    LayoutTrackBreadth::MinMax { min, max }
}

fn mm_px_fr(min_px: f32, fr: f32) -> LayoutTrackBreadth {
    mm(TrackBreadth::Px(min_px), TrackBreadth::Fr(fr))
}

fn layout_tracks(items: &[LayoutTrackBreadth]) -> LayoutTrackList {
    LayoutTrackList::from_slice(items).expect("test layout track list within capacity")
}

/// Single-row grid whose columns come from the layout-owned override (the
/// engine track model cannot express `minmax()` yet), items stretching to
/// their tracks. Returns the result plus container id and item ids.
fn minmax_run(
    n: usize,
    cols: &[LayoutTrackBreadth],
    viewport: f32,
) -> (LayoutResult, NodeId, Vec<NodeId>) {
    let (doc, r, g, kids, mut styles) = fixture(n);
    styles.insert(r, block_style());
    styles.insert(g, grid_style());
    for &k in &kids {
        styles.insert(k, stretch_item());
    }
    styles.insert_extras(
        g,
        LayoutExtras {
            grid_template_columns: Some(layout_tracks(cols)),
            ..LayoutExtras::default()
        },
    );
    let res = run(&doc, g, &styles, viewport);
    (res, g, kids)
}

fn fixture(n: usize) -> (Document, NodeId, NodeId, Vec<NodeId>, StyleMap) {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let g = doc.create_element("g");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, g).unwrap();
    let kids: Vec<NodeId> = (0..n)
        .map(|_| {
            let id = doc.create_element("i");
            doc.append_child(g, id).unwrap();
            id
        })
        .collect();
    (doc, r, g, kids, StyleMap::new())
}

fn basic(n: usize) -> (Document, NodeId, NodeId, Vec<NodeId>, StyleMap) {
    let (doc, r, g, kids, mut styles) = fixture(n);
    styles.insert(r, block_style());
    styles.insert(g, grid_style());
    for &k in &kids {
        styles.insert(k, item(30.0, 20.0));
    }
    (doc, r, g, kids, styles)
}

#[test]
fn equal_fr_tracks_share_space() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Fr(1.0); 3]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 300.0);
    for (i, &k) in kids.iter().enumerate() {
        approx(find(&res, k).border_box.x, (i * 100) as f32);
        approx(find(&res, k).border_box.y, 0.0);
    }
    approx(find(&res, g).border_box.height, 20.0);
}

#[test]
fn fractional_tracks_distribute_by_weight() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[
        TrackBreadth::Fr(1.0),
        TrackBreadth::Fr(2.0),
        TrackBreadth::Fr(1.0),
    ]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 400.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[2]).border_box.x, 300.0);
}

#[test]
fn percentage_tracks_resolve_against_content_box() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[
        TrackBreadth::Percent(25.0),
        TrackBreadth::Percent(50.0),
        TrackBreadth::Percent(25.0),
    ]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 50.0);
    approx(find(&res, kids[2]).border_box.x, 150.0);
}

#[test]
fn repeat_px_tracks_leave_unused_space() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(60.0); 3]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 60.0);
    approx(find(&res, kids[2]).border_box.x, 120.0);
    approx(find(&res, g).border_box.width, 200.0);
}

#[test]
fn repeat_fractional_tracks_with_fixed_tail() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[
        TrackBreadth::Fr(1.0),
        TrackBreadth::Fr(1.0),
        TrackBreadth::Px(40.0),
    ]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 240.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[2]).border_box.x, 200.0);
}

#[test]
fn column_gap_separates_tracks() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    gs.column_gap = SizeValue::Px(10.0);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 60.0);
    approx(find(&res, kids[2]).border_box.x, 120.0);
}

#[test]
fn row_gap_separates_auto_placed_rows() {
    let (doc, _, g, kids, mut styles) = basic(4);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(60.0); 2]);
    gs.grid_template_rows = tracks(&[TrackBreadth::Px(20.0); 2]);
    gs.row_gap = SizeValue::Px(5.0);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
    approx(find(&res, kids[2]).border_box.y, 25.0);
    approx(find(&res, kids[3]).border_box.y, 25.0);
    approx(find(&res, g).border_box.height, 45.0);
}

#[test]
fn percentage_gaps_resolve_against_definite_axes() {
    let (doc, _, g, kids, mut styles) = basic(4);
    let mut gs = grid_style();
    gs.width = SizeValue::Px(200.0);
    gs.height = SizeValue::Px(100.0);
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(60.0); 2]);
    gs.grid_template_rows = tracks(&[TrackBreadth::Fr(1.0); 2]);
    gs.column_gap = SizeValue::Percent(5.0); // 10px of 200
    gs.row_gap = SizeValue::Percent(10.0); // 10px of 100
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 800.0);
    approx(find(&res, kids[1]).border_box.x, 70.0);
    approx(find(&res, kids[2]).border_box.y, 55.0); // (100 - 10)/2 + 10
                                                    // The item has an explicit height: 20px, so it does not stretch to fill
                                                    // its 45px fr row; it keeps its definite content height.
    approx(find(&res, kids[2]).border_box.height, 20.0);
    approx(find(&res, g).border_box.height, 100.0);
}

#[test]
fn auto_placement_without_tracks_stacks_rows() {
    let (doc, _, g, kids, styles) = basic(3);
    let res = run(&doc, g, &styles, 200.0);
    for (i, &k) in kids.iter().enumerate() {
        approx(find(&res, k).border_box.x, 0.0);
        approx(find(&res, k).border_box.y, (i * 20) as f32);
    }
    approx(find(&res, g).border_box.height, 60.0);
}

#[test]
fn auto_placement_wraps_to_next_row() {
    let (doc, _, g, kids, mut styles) = basic(3);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(80.0); 2]);
    styles.insert(g, gs);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 80.0);
    approx(find(&res, kids[2]).border_box.x, 0.0);
    approx(find(&res, kids[2]).border_box.y, 20.0);
    approx(find(&res, g).border_box.height, 40.0);
}

#[test]
fn explicit_start_and_end_lines() {
    let (doc, _, g, kids, mut styles) = basic(1);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    styles.insert(g, gs);
    let mut a = item(30.0, 20.0);
    a.grid_column_start = GridLine::Line(2);
    a.grid_column_end = GridLine::Line(3);
    styles.insert(kids[0], a);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 50.0);
    approx(find(&res, kids[0]).border_box.width, 30.0);
}

#[test]
fn explicit_end_span_stretches_auto_width_item() {
    let (doc, _, g, kids, mut styles) = basic(1);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    styles.insert(g, gs);
    let mut a = block_style();
    a.height = SizeValue::Px(20.0);
    a.grid_column_start = GridLine::Line(2);
    a.grid_column_end = GridLine::Span(2);
    styles.insert(kids[0], a);
    let res = run(&doc, g, &styles, 200.0);
    let b = find(&res, kids[0]);
    approx(b.border_box.x, 50.0);
    approx(b.border_box.width, 100.0);
    approx(b.border_box.height, 20.0);
}

#[test]
fn explicit_start_span_anchors_to_end_line() {
    let (doc, _, g, kids, mut styles) = basic(1);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    styles.insert(g, gs);
    let mut a = block_style();
    a.height = SizeValue::Px(20.0);
    a.grid_column_start = GridLine::Span(2);
    a.grid_column_end = GridLine::Line(3);
    styles.insert(kids[0], a);
    let res = run(&doc, g, &styles, 200.0);
    let b = find(&res, kids[0]);
    approx(b.border_box.x, 0.0);
    approx(b.border_box.width, 100.0);
}

#[test]
fn negative_lines_count_from_grid_end() {
    let (doc, _, g, kids, mut styles) = basic(1);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    styles.insert(g, gs);
    let mut a = item(30.0, 20.0);
    a.grid_column_start = GridLine::Line(-2);
    a.grid_column_end = GridLine::Line(-1);
    styles.insert(kids[0], a);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 100.0);
}

#[test]
fn explicit_row_placement() {
    let (doc, _, g, kids, mut styles) = basic(1);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 2]);
    gs.grid_template_rows = tracks(&[TrackBreadth::Px(20.0); 3]);
    styles.insert(g, gs);
    let mut a = item(30.0, 20.0);
    a.grid_row_start = GridLine::Line(3);
    a.grid_row_end = GridLine::Line(4);
    styles.insert(kids[0], a);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[0]).border_box.y, 40.0);
    approx(find(&res, g).border_box.height, 60.0);
}

#[test]
fn mixed_explicit_and_auto_items() {
    let (doc, _, g, kids, mut styles) = basic(4);
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 3]);
    styles.insert(g, gs);
    let mut fixed = item(30.0, 20.0);
    fixed.grid_column_start = GridLine::Line(2);
    fixed.grid_column_end = GridLine::Line(3);
    styles.insert(kids[0], fixed);
    let res = run(&doc, g, &styles, 200.0);
    // The explicit item reserves column 1; the others fill the free cells in
    // DOM order (sparse: the cursor never rewinds).
    approx(find(&res, kids[0]).border_box.x, 50.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.x, 0.0);
    approx(find(&res, kids[2]).border_box.x, 100.0);
    approx(find(&res, kids[3]).border_box.x, 0.0);
    approx(find(&res, kids[3]).border_box.y, 20.0);
}

#[test]
fn definite_rows_distribute_fr_after_gaps() {
    let (doc, _, g, kids, mut styles) = basic(2);
    let mut gs = grid_style();
    gs.height = SizeValue::Px(100.0);
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(80.0); 2]);
    gs.grid_template_rows = tracks(&[TrackBreadth::Fr(1.0), TrackBreadth::Fr(2.0)]);
    gs.row_gap = SizeValue::Px(10.0);
    styles.insert(g, gs);
    // Put the second item in row 2, column 2 so the assertion below actually
    // observes the second fr row's start (y = 30 + 10). With row-major sparse
    // auto-placement and two columns, two unplaced items both land in row 1.
    let mut second = item(30.0, 20.0);
    second.grid_row_start = GridLine::Line(2);
    second.grid_column_start = GridLine::Line(2);
    styles.insert(kids[1], second);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.x, 80.0);
    approx(find(&res, kids[1]).border_box.y, 40.0);
    approx(find(&res, g).border_box.height, 100.0);
}

#[test]
fn auto_rows_are_sized_by_content() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    styles.insert(g, grid_style());
    styles.insert(kids[0], item(30.0, 20.0));
    styles.insert(kids[1], item(30.0, 40.0));
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 20.0);
    approx(find(&res, kids[1]).border_box.height, 40.0);
    approx(find(&res, g).border_box.height, 60.0);
}

#[test]
fn align_items_center_and_flex_end() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(100.0); 2]);
    styles.insert(g, gs);
    styles.insert(kids[0], item(30.0, 20.0));
    styles.insert(kids[1], item(30.0, 40.0));

    let mut centered = gs;
    centered.align_items = AlignItems::Center;
    styles.insert(g, centered);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 10.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
    approx(find(&res, g).border_box.height, 40.0);

    let mut ending = gs;
    ending.align_items = AlignItems::FlexEnd;
    styles.insert(g, ending);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 20.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
}

#[test]
fn align_self_overrides_align_items() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(100.0); 2]);
    gs.grid_template_rows = tracks(&[TrackBreadth::Px(40.0)]);
    gs.align_items = AlignItems::FlexStart;
    styles.insert(g, gs);
    styles.insert(kids[0], item(30.0, 20.0));
    let mut overridden = item(30.0, 20.0);
    overridden.align_self = AlignSelf::FlexEnd;
    styles.insert(kids[1], overridden);
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 20.0);
    approx(find(&res, g).border_box.height, 40.0);
}

#[test]
fn nested_grids_are_laid_out_recursively() {
    let (mut doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut outer = grid_style();
    outer.grid_template_columns = tracks(&[TrackBreadth::Px(100.0); 2]);
    styles.insert(g, outer);

    let mut inner = grid_style();
    inner.grid_template_columns = tracks(&[TrackBreadth::Px(40.0); 2]);
    styles.insert(kids[0], inner);
    styles.insert(kids[1], item(30.0, 20.0));

    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append_child(kids[0], a).unwrap();
    doc.append_child(kids[0], b).unwrap();
    styles.insert(a, item(20.0, 10.0));
    styles.insert(b, item(20.0, 10.0));

    let res = run(&doc, g, &styles, 400.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, a).border_box.x, 0.0);
    approx(find(&res, b).border_box.x, 40.0);
    approx(find(&res, a).border_box.y, 0.0);
    approx(find(&res, b).border_box.height, 10.0);
}

#[test]
fn inline_grid_is_an_atomic_inline_container() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.display = DisplayMode::InlineGrid;
    gs.width = SizeValue::Px(60.0);
    gs.height = SizeValue::Px(40.0);
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(30.0); 2]);
    styles.insert(g, gs);
    for &k in &kids {
        styles.insert(k, item(10.0, 10.0));
    }
    let res = run(&doc, g, &styles, 200.0);
    let gb = find(&res, g);
    assert_eq!(gb.kind, BoxKind::InlineGrid);
    approx(gb.border_box.width, 60.0);
    approx(gb.border_box.height, 40.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 30.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
}

#[test]
fn padding_and_border_offset_grid_items() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.width = SizeValue::Px(100.0);
    gs.box_sizing = BoxSizing::BorderBox;
    gs.padding = EdgeF32 {
        top: 3.0,
        right: 5.0,
        bottom: 3.0,
        left: 5.0,
    };
    gs.border_width = EdgeF32 {
        top: 1.0,
        right: 2.0,
        bottom: 1.0,
        left: 2.0,
    };
    gs.grid_template_columns = tracks(&[TrackBreadth::Fr(1.0); 2]);
    styles.insert(g, gs);
    for &k in &kids {
        styles.insert(k, item(20.0, 20.0));
    }
    let res = run(&doc, g, &styles, 300.0);
    let gb = find(&res, g);
    approx(gb.border_box.width, 100.0);
    approx(gb.content_box.width, 86.0);
    approx(find(&res, kids[0]).border_box.x, 7.0);
    approx(find(&res, kids[1]).border_box.x, 50.0);
    approx(find(&res, kids[0]).border_box.y, 4.0);
    approx(gb.border_box.height, 28.0);
}

#[test]
fn grid_item_margins_sit_outside_the_border_box() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(100.0); 2]);
    styles.insert(g, gs);
    let mut a = item(20.0, 20.0);
    a.margin.left = SizeValue::Px(5.0);
    a.margin.top = SizeValue::Px(3.0);
    styles.insert(kids[0], a);
    styles.insert(kids[1], item(20.0, 20.0));
    let res = run(&doc, g, &styles, 300.0);
    approx(find(&res, kids[0]).border_box.x, 5.0);
    approx(find(&res, kids[0]).border_box.y, 3.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
}

// ---- minmax() tracks (layout-owned model via LayoutExtras overrides) ----

#[test]
fn minmax_fr_track_fills_container_above_min() {
    let (res, _, kids) = minmax_run(1, &[mm_px_fr(100.0, 1.0)], 300.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[0]).border_box.width, 300.0);
}

#[test]
fn minmax_fr_min_freezes_and_redistributes() {
    // Equal fr shares would be 150/150; the 200px floor freezes the second
    // track and the first track absorbs only the remaining 100px.
    let (res, _, kids) = minmax_run(2, &[mm_px_fr(0.0, 1.0), mm_px_fr(200.0, 1.0)], 300.0);
    approx(find(&res, kids[0]).border_box.width, 100.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[1]).border_box.width, 200.0);
}

#[test]
fn minmax_fr_tracks_above_min_share_normally() {
    let (res, _, kids) = minmax_run(2, &[mm_px_fr(100.0, 1.0), mm_px_fr(0.0, 1.0)], 300.0);
    approx(find(&res, kids[0]).border_box.width, 150.0);
    approx(find(&res, kids[1]).border_box.x, 150.0);
    approx(find(&res, kids[1]).border_box.width, 150.0);
}

#[test]
fn minmax_fixed_max_sizes_at_max_in_roomy_container() {
    let (res, _, kids) = minmax_run(
        2,
        &[
            mm(TrackBreadth::Px(50.0), TrackBreadth::Px(120.0)),
            LayoutTrackBreadth::Px(80.0),
        ],
        500.0,
    );
    approx(find(&res, kids[0]).border_box.width, 120.0);
    approx(find(&res, kids[1]).border_box.x, 120.0);
    approx(find(&res, kids[1]).border_box.width, 80.0);
}

#[test]
fn minmax_min_wins_over_smaller_fixed_max() {
    let (res, _, kids) = minmax_run(
        1,
        &[mm(TrackBreadth::Px(150.0), TrackBreadth::Px(120.0))],
        500.0,
    );
    approx(find(&res, kids[0]).border_box.width, 150.0);
}

#[test]
fn minmax_fixed_max_overflows_small_container() {
    // Documented simplification: a fixed max is taken at face value, never
    // shrunk toward the min, so the track overflows a smaller container.
    let (res, g, kids) = minmax_run(
        1,
        &[mm(TrackBreadth::Px(0.0), TrackBreadth::Px(200.0))],
        100.0,
    );
    approx(find(&res, kids[0]).border_box.width, 200.0);
    approx(find(&res, g).border_box.width, 100.0);
}

#[test]
fn minmax_fr_mins_overflow_when_container_too_small() {
    // Floors alone (200 + 200) exceed the 300px container: both tracks sit
    // at their floor and the grid overflows, per the documented algorithm.
    let (res, _, kids) = minmax_run(2, &[mm_px_fr(200.0, 1.0), mm_px_fr(200.0, 1.0)], 300.0);
    approx(find(&res, kids[0]).border_box.width, 200.0);
    approx(find(&res, kids[1]).border_box.x, 200.0);
    approx(find(&res, kids[1]).border_box.width, 200.0);
}

#[test]
fn minmax_percent_min_freezes_fr_track() {
    // min = 50% of 300 = 150; equal shares would be 100 each, so the first
    // track freezes at 150 and the plain fr tracks split the remaining 150.
    let (res, _, kids) = minmax_run(
        3,
        &[
            mm(TrackBreadth::Percent(50.0), TrackBreadth::Fr(1.0)),
            LayoutTrackBreadth::Fr(1.0),
            LayoutTrackBreadth::Fr(1.0),
        ],
        300.0,
    );
    approx(find(&res, kids[0]).border_box.width, 150.0);
    approx(find(&res, kids[1]).border_box.x, 150.0);
    approx(find(&res, kids[1]).border_box.width, 75.0);
    approx(find(&res, kids[2]).border_box.x, 225.0);
    approx(find(&res, kids[2]).border_box.width, 75.0);
}

#[test]
fn minmax_fr_min_is_zero_basis() {
    // An fr minimum contributes no basis (documented simplification), so it
    // behaves exactly like minmax(0, 1fr).
    let (res, _, kids) = minmax_run(
        2,
        &[
            mm(TrackBreadth::Fr(1.0), TrackBreadth::Fr(1.0)),
            mm_px_fr(0.0, 1.0),
        ],
        200.0,
    );
    approx(find(&res, kids[0]).border_box.width, 100.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[1]).border_box.width, 100.0);
}

#[test]
fn minmax_percent_bounds_resolve() {
    // Track 1: max(10%, bound 25%) of 400 -> 100. Track 2: min 60% (240)
    // wins over max 50% (200) -> 240.
    let (res, _, kids) = minmax_run(
        2,
        &[
            mm(TrackBreadth::Percent(10.0), TrackBreadth::Percent(25.0)),
            mm(TrackBreadth::Percent(60.0), TrackBreadth::Percent(50.0)),
        ],
        400.0,
    );
    approx(find(&res, kids[0]).border_box.width, 100.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[1]).border_box.width, 240.0);
}

#[test]
fn minmax_auto_bounds_simplify() {
    // Auto min -> zero basis, so minmax(auto, 90px) is 90px; auto max on a
    // definite axis sizes at the min, so minmax(40px, auto) is 40px.
    let (res, _, kids) = minmax_run(
        2,
        &[
            mm(TrackBreadth::Auto, TrackBreadth::Px(90.0)),
            mm(TrackBreadth::Px(40.0), TrackBreadth::Auto),
        ],
        300.0,
    );
    approx(find(&res, kids[0]).border_box.width, 90.0);
    approx(find(&res, kids[1]).border_box.x, 90.0);
    approx(find(&res, kids[1]).border_box.width, 40.0);
}

#[test]
fn minmax_tracks_with_gap_redistribute_after_gap() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.column_gap = SizeValue::Px(10.0);
    styles.insert(g, gs);
    for &k in &kids {
        styles.insert(k, stretch_item());
    }
    styles.insert_extras(
        g,
        LayoutExtras {
            grid_template_columns: Some(layout_tracks(&[mm_px_fr(0.0, 1.0), mm_px_fr(200.0, 1.0)])),
            ..LayoutExtras::default()
        },
    );
    let res = run(&doc, g, &styles, 310.0);
    // Available is 310 - 10 (gap) = 300, so the split is 100 / 200 as in the
    // gapless case, offset by the gap.
    approx(find(&res, kids[0]).border_box.width, 100.0);
    approx(find(&res, kids[1]).border_box.x, 110.0);
    approx(find(&res, kids[1]).border_box.width, 200.0);
}

#[test]
fn minmax_auto_placement_wraps_rows() {
    let (res, g, kids) = minmax_run(4, &[mm_px_fr(0.0, 1.0), mm_px_fr(200.0, 1.0)], 300.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
    approx(find(&res, kids[2]).border_box.x, 0.0);
    approx(find(&res, kids[2]).border_box.y, 20.0);
    approx(find(&res, kids[3]).border_box.x, 100.0);
    approx(find(&res, kids[3]).border_box.y, 20.0);
    approx(find(&res, g).border_box.height, 40.0);
}

#[test]
fn minmax_repeat_copies_size_independently() {
    // repeat(3, minmax(0, 1fr)) once the parser expands it is exactly this
    // list of three copies; each copy sizes independently (100px here),
    // which distinguishes it from one shared minmax track.
    let (res, _, kids) = minmax_run(3, &[mm_px_fr(0.0, 1.0); 3], 300.0);
    for (i, &k) in kids.iter().enumerate() {
        approx(find(&res, k).border_box.x, (i * 100) as f32);
        approx(find(&res, k).border_box.width, 100.0);
    }
}

#[test]
fn minmax_override_replaces_computed_columns() {
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.grid_template_columns = tracks(&[TrackBreadth::Px(50.0); 2]);
    styles.insert(g, gs);
    for &k in &kids {
        styles.insert(k, stretch_item());
    }
    styles.insert_extras(
        g,
        LayoutExtras {
            grid_template_columns: Some(layout_tracks(&[mm_px_fr(0.0, 1.0), mm_px_fr(0.0, 1.0)])),
            ..LayoutExtras::default()
        },
    );
    let res = run(&doc, g, &styles, 300.0);
    approx(find(&res, kids[0]).border_box.width, 150.0);
    approx(find(&res, kids[1]).border_box.x, 150.0);
    approx(find(&res, kids[1]).border_box.width, 150.0);
}

#[test]
fn minmax_rows_definite_and_indefinite() {
    // Definite container height: row 1 is minmax(50px, 100px) = 100px, so an
    // item placed in row 2 starts at y = 100.
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    let mut gs = grid_style();
    gs.height = SizeValue::Px(300.0);
    styles.insert(g, gs);
    styles.insert(kids[0], item(30.0, 20.0));
    let mut second = item(30.0, 20.0);
    second.grid_row_start = GridLine::Line(2);
    second.grid_column_start = GridLine::Line(1);
    styles.insert(kids[1], second);
    styles.insert_extras(
        g,
        LayoutExtras {
            grid_template_columns: Some(layout_tracks(&[LayoutTrackBreadth::Px(80.0)])),
            grid_template_rows: Some(layout_tracks(&[
                mm(TrackBreadth::Px(50.0), TrackBreadth::Px(100.0)),
                mm_px_fr(0.0, 1.0),
            ])),
            ..LayoutExtras::default()
        },
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 100.0);

    // Indefinite container height: a minmax(60px, 1fr) row floors its
    // content height (20px) at 60px; a minmax(10px, 45px) row is 45px.
    let (doc, r, g, kids, mut styles) = fixture(2);
    styles.insert(r, block_style());
    styles.insert(g, grid_style());
    for &k in &kids {
        styles.insert(k, stretch_item());
    }
    styles.insert_extras(
        g,
        LayoutExtras {
            grid_template_columns: Some(layout_tracks(&[LayoutTrackBreadth::Px(80.0)])),
            grid_template_rows: Some(layout_tracks(&[
                mm(TrackBreadth::Px(60.0), TrackBreadth::Fr(1.0)),
                mm(TrackBreadth::Px(10.0), TrackBreadth::Px(45.0)),
            ])),
            ..LayoutExtras::default()
        },
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 60.0);
    approx(find(&res, g).border_box.height, 105.0);
}

// ---- minmax() tracks from authored CSS (ComputedStyle path) ----
//
// The tests above drive `minmax()` through the layout-owned
// `LayoutExtras` override. These instead place the engine's
// `TrackBreadth::MinMax` values — the exact shape `gudea-css`'s parser
// produces and `gudea-engine`'s `resolve_tracks` carries into
// `ComputedStyle::grid_template_columns` — directly on the computed
// style, with NO override, proving the authored-CSS representation
// sizes correctly end-to-end through layout. (Parsing CSS text itself
// is covered by `gudea-css`'s own grid tests; `gudea-layout` has no
// direct `gudea-css` dependency and may not add one, and the engine
// does not re-export `parse_stylesheet`, so the text->computed-style
// hop cannot be exercised from this crate.)

/// Builds one grid with `n` stretching items whose container style
/// carries `cols` as its computed `grid-template-columns` (no
/// `LayoutExtras` override), lays it out at `viewport`, and returns
/// the result, container id, item ids, and the computed style.
fn computed_minmax_run(
    n: usize,
    cols: &[TrackBreadth],
    viewport: f32,
) -> (LayoutResult, NodeId, Vec<NodeId>, ComputedStyle) {
    let (doc, r, g, kids, mut styles) = fixture(n);
    styles.insert(r, block_style());
    for &k in &kids {
        styles.insert(k, stretch_item());
    }
    let mut computed = grid_style();
    computed.grid_template_columns = tracks(cols);
    styles.insert(g, computed);
    let res = run(&doc, g, &styles, viewport);
    (res, g, kids, computed)
}

#[test]
fn authored_minmax_fixed_max_sizes_at_max() {
    // minmax(50px, 120px) in a roomy container sizes at its fixed max
    // (120px), exactly as the override-path test does — but here the
    // track arrives through the computed style, not an override.
    let (res, _, kids, computed) = computed_minmax_run(
        2,
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(50.0),
                max: TrackBound::Px(120.0),
            },
            TrackBreadth::Px(80.0),
        ],
        500.0,
    );
    assert_eq!(
        computed.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(50.0),
                max: TrackBound::Px(120.0),
            },
            TrackBreadth::Px(80.0),
        ]
    );
    approx(find(&res, kids[0]).border_box.width, 120.0);
    approx(find(&res, kids[1]).border_box.x, 120.0);
    approx(find(&res, kids[1]).border_box.width, 80.0);
}

#[test]
fn authored_minmax_flexible_max_freezes_at_min() {
    // minmax(200px, 1fr) + minmax(0, 1fr) in 300px: equal fr shares would
    // be 150/150, so the first track freezes at its 200px floor and the
    // second absorbs the remaining 100px.
    let (res, _, kids, computed) = computed_minmax_run(
        2,
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(200.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
        ],
        300.0,
    );
    assert_eq!(
        computed.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(200.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
        ]
    );
    approx(find(&res, kids[0]).border_box.width, 200.0);
    approx(find(&res, kids[1]).border_box.x, 200.0);
    approx(find(&res, kids[1]).border_box.width, 100.0);
}

#[test]
fn authored_minmax_fr_max_shares_above_min() {
    // Both floors are below their equal shares (150px), so the flexible
    // tracks simply split the container evenly.
    let (res, _, kids, computed) = computed_minmax_run(
        2,
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
        ],
        300.0,
    );
    assert_eq!(
        computed.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
        ]
    );
    approx(find(&res, kids[0]).border_box.width, 150.0);
    approx(find(&res, kids[1]).border_box.x, 150.0);
    approx(find(&res, kids[1]).border_box.width, 150.0);
}
