//! Geometry tests for min/max size constraints (block, flex, grid), flex
//! `order`, `align-content` and `justify-content: space-evenly`.
//!
//! Every assertion is on exact border-box coordinates/sizes (epsilon 1e-3).
//! Constraints are supplied through `StyleMap::insert_extras`, the
//! layout-owned extension described in `crate::constraints`.

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    AlignItems, BoxSizing, ComputedStyle, DisplayMode, EdgeF32, FlexDirection, FlexWrap, SizeValue,
};
use gudea_engine::{TrackBreadth, TrackList};

use super::{approx, block_style, find, run};
use crate::{LayoutConstraints, LayoutExtras, LayoutJustifyContent, StyleMap};

// ---- helpers ------------------------------------------------------------

fn sv(v: Option<f32>) -> SizeValue {
    v.map_or(SizeValue::Auto, SizeValue::Px)
}

fn cons(
    min_w: Option<f32>,
    max_w: Option<f32>,
    min_h: Option<f32>,
    max_h: Option<f32>,
) -> LayoutConstraints {
    LayoutConstraints {
        min_width: sv(min_w),
        max_width: sv(max_w),
        min_height: sv(min_h),
        max_height: sv(max_h),
    }
}

fn extras(c: LayoutConstraints) -> LayoutExtras {
    LayoutExtras {
        constraints: c,
        ..LayoutExtras::default()
    }
}

fn none() -> LayoutExtras {
    LayoutExtras::default()
}

fn edges(l: f32, r: f32, t: f32, b: f32) -> EdgeF32 {
    EdgeF32 {
        left: l,
        right: r,
        top: t,
        bottom: b,
    }
}

fn item(w: f32, h: f32) -> ComputedStyle {
    let mut s = block_style();
    s.width = SizeValue::Px(w);
    s.height = SizeValue::Px(h);
    s
}

fn flex_style() -> ComputedStyle {
    let mut s = block_style();
    s.display = DisplayMode::Flex;
    s
}

/// `<r><c/></r>`; `r` is the layout root (auto width fills the viewport).
fn block_fixture(
    child: ComputedStyle,
    c: LayoutConstraints,
) -> (Document, NodeId, NodeId, StyleMap) {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let ch = doc.create_element("c");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, ch).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(ch, child);
    styles.insert_extras(ch, extras(c));
    (doc, r, ch, styles)
}

/// Layout root is a container with the given items and extras. The container
/// extras carry `align-content` / `justify-content`; item extras carry
/// constraints / `order`.
fn container_fixture(
    items: Vec<(ComputedStyle, LayoutExtras)>,
    container: ComputedStyle,
    container_extras: LayoutExtras,
) -> (Document, NodeId, Vec<NodeId>, StyleMap) {
    let mut doc = Document::new();
    let root = doc.root();
    let f = doc.create_element("f");
    doc.append_child(root, f).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(f, container);
    styles.insert_extras(f, container_extras);
    let ids: Vec<NodeId> = items
        .into_iter()
        .map(|(s, e)| {
            let id = doc.create_element("i");
            doc.append_child(f, id).unwrap();
            styles.insert(id, s);
            styles.insert_extras(id, e);
            id
        })
        .collect();
    (doc, f, ids, styles)
}

fn flex_fixture(
    items: Vec<(ComputedStyle, LayoutExtras)>,
    container: ComputedStyle,
) -> (Document, NodeId, Vec<NodeId>, StyleMap) {
    container_fixture(items, container, none())
}

fn grid_style(tracks: &[f32]) -> ComputedStyle {
    let mut s = block_style();
    s.display = DisplayMode::Grid;
    let list: Vec<TrackBreadth> = tracks.iter().map(|&v| TrackBreadth::Px(v)).collect();
    s.grid_template_columns = TrackList::from_slice(&list).expect("within capacity");
    s
}

fn wrapped_style() -> ComputedStyle {
    let mut s = flex_style();
    s.width = SizeValue::Px(100.0);
    s.height = SizeValue::Px(100.0);
    s.flex_wrap = FlexWrap::Wrap;
    s.row_gap = SizeValue::Px(10.0);
    s
}

fn wrapped_items() -> Vec<(ComputedStyle, LayoutExtras)> {
    (0..4).map(|_| (item(30.0, 20.0), none())).collect()
}

// ---- block constraints --------------------------------------------------

#[test]
fn block_min_width_raises_narrow_explicit_width() {
    let (doc, r, ch, styles) = block_fixture(item(20.0, 10.0), cons(Some(50.0), None, None, None));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.width, 50.0);
    approx(find(&res, ch).border_box.x, 0.0);
}

#[test]
fn block_max_width_caps_wide_explicit_width() {
    let (doc, r, ch, styles) = block_fixture(item(180.0, 10.0), cons(None, Some(60.0), None, None));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.width, 60.0);
}

#[test]
fn block_min_height_raises_auto_height() {
    let (doc, r, ch, styles) = block_fixture(block_style(), cons(None, None, Some(40.0), None));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.height, 40.0);
    approx(find(&res, ch).content_box.height, 40.0);
}

#[test]
fn block_max_height_caps_tall_content() {
    let (doc, r, ch, styles) = block_fixture(item(30.0, 100.0), cons(None, None, None, Some(30.0)));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.height, 30.0);
}

#[test]
fn block_percentage_min_width_resolves_against_container() {
    let c = LayoutConstraints {
        min_width: SizeValue::Percent(25.0),
        ..LayoutConstraints::default()
    };
    let (doc, r, ch, styles) = block_fixture(item(10.0, 10.0), c);
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.width, 50.0);
}

#[test]
fn block_percentage_max_width_resolves_against_container() {
    let c = LayoutConstraints {
        max_width: SizeValue::Percent(50.0),
        ..LayoutConstraints::default()
    };
    let (doc, r, ch, styles) = block_fixture(block_style(), c);
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.width, 100.0);
}

#[test]
fn block_percentage_min_height_needs_definite_container() {
    let mut root = block_style();
    root.height = SizeValue::Px(100.0);
    let child_c = LayoutConstraints {
        min_height: SizeValue::Percent(50.0),
        ..LayoutConstraints::default()
    };
    let mut doc = Document::new();
    let droot = doc.root();
    let r = doc.create_element("r");
    let ch = doc.create_element("c");
    doc.append_child(droot, r).unwrap();
    doc.append_child(r, ch).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(r, root);
    styles.insert(ch, item(30.0, 10.0));
    styles.insert_extras(ch, extras(child_c));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.height, 50.0);
}

#[test]
fn block_percentage_min_height_ignored_with_auto_container() {
    let c = LayoutConstraints {
        min_height: SizeValue::Percent(50.0),
        ..LayoutConstraints::default()
    };
    let (doc, r, ch, styles) = block_fixture(item(30.0, 10.0), c);
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.height, 10.0);
}

#[test]
fn block_min_wins_when_max_is_smaller() {
    let (doc, r, ch, styles) =
        block_fixture(item(30.0, 10.0), cons(Some(80.0), Some(40.0), None, None));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, ch).border_box.width, 80.0);
}

#[test]
fn block_content_box_min_width_excludes_padding() {
    let mut c = item(20.0, 10.0);
    c.padding = edges(10.0, 10.0, 0.0, 0.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(Some(50.0), None, None, None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.content_box.width, 50.0);
    approx(b.border_box.width, 70.0);
}

#[test]
fn block_border_box_min_width_includes_padding_and_border() {
    let mut c = item(20.0, 10.0);
    c.box_sizing = BoxSizing::BorderBox;
    c.padding = edges(10.0, 10.0, 0.0, 0.0);
    c.border_width = edges(5.0, 5.0, 0.0, 0.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(Some(100.0), None, None, None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.border_box.width, 100.0);
    approx(b.content_box.width, 70.0);
}

#[test]
fn block_border_box_max_width_includes_padding() {
    let mut c = item(200.0, 10.0);
    c.box_sizing = BoxSizing::BorderBox;
    c.padding = edges(10.0, 10.0, 0.0, 0.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(None, Some(100.0), None, None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.border_box.width, 100.0);
    approx(b.content_box.width, 80.0);
}

#[test]
fn block_content_box_max_width_excludes_padding() {
    let mut c = item(200.0, 10.0);
    c.padding = edges(10.0, 10.0, 0.0, 0.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(None, Some(100.0), None, None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.content_box.width, 100.0);
    approx(b.border_box.width, 120.0);
}

#[test]
fn block_border_box_min_height_includes_padding() {
    let mut c = item(10.0, 10.0);
    c.box_sizing = BoxSizing::BorderBox;
    c.padding = edges(0.0, 0.0, 10.0, 10.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(None, None, Some(80.0), None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.border_box.height, 80.0);
    approx(b.content_box.height, 60.0);
}

#[test]
fn block_content_box_min_height_excludes_padding() {
    let mut c = item(10.0, 10.0);
    c.padding = edges(0.0, 0.0, 10.0, 10.0);
    let (doc, r, ch, styles) = block_fixture(c, cons(None, None, Some(80.0), None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.content_box.height, 80.0);
    approx(b.border_box.height, 100.0);
}

#[test]
fn block_min_width_interacts_with_auto_margins() {
    let mut c = item(20.0, 10.0);
    c.margin.left = SizeValue::Auto;
    c.margin.right = SizeValue::Auto;
    let (doc, r, ch, styles) = block_fixture(c, cons(Some(50.0), None, None, None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.border_box.x, 75.0);
    approx(b.border_box.width, 50.0);
}

#[test]
fn block_constraints_apply_to_viewport_root() {
    let mut doc = Document::new();
    let droot = doc.root();
    let r = doc.create_element("r");
    doc.append_child(droot, r).unwrap();
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert_extras(r, extras(cons(Some(250.0), None, Some(60.0), None)));
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, r).border_box.width, 250.0);
    approx(find(&res, r).border_box.height, 60.0);
}

#[test]
fn block_min_height_on_inline_block_atomic() {
    let mut s = block_style();
    s.display = DisplayMode::InlineBlock;
    s.width = SizeValue::Px(20.0);
    s.height = SizeValue::Px(10.0);
    let (doc, r, ch, styles) = block_fixture(s, cons(Some(90.0), None, Some(35.0), None));
    let res = run(&doc, r, &styles, 200.0);
    let b = find(&res, ch);
    approx(b.border_box.width, 90.0);
    approx(b.border_box.height, 35.0);
}

// ---- flex constraints + order ------------------------------------------

#[test]
fn flex_min_width_overrides_grow() {
    // Without the floor, item 0 would stay 30px and item 1 would absorb all
    // 170px of free space. With min-width 150px, item 0 consumes 150px and
    // item 1 grows only to 50px.
    let a = item(30.0, 20.0);
    let mut b = item(30.0, 20.0);
    b.flex_grow = 1.0;
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (a, extras(cons(Some(150.0), None, None, None))),
            (b, none()),
        ],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.width, 150.0);
    approx(find(&res, ids[0]).border_box.x, 0.0);
    approx(find(&res, ids[1]).border_box.width, 50.0);
    approx(find(&res, ids[1]).border_box.x, 150.0);
}

#[test]
fn flex_max_width_caps_grow() {
    let mut a = item(30.0, 20.0);
    a.flex_grow = 1.0;
    let mut b = item(30.0, 20.0);
    b.flex_grow = 1.0;
    let (doc, f, ids, styles) = flex_fixture(
        vec![(a, extras(cons(None, Some(60.0), None, None))), (b, none())],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.width, 60.0);
    approx(find(&res, ids[1]).border_box.width, 100.0);
    approx(find(&res, ids[1]).border_box.x, 60.0);
}

#[test]
fn flex_min_width_floor_prevents_shrink() {
    let mut a = item(80.0, 20.0);
    a.flex_shrink = 1.0;
    let mut b = item(80.0, 20.0);
    b.flex_shrink = 1.0;
    let (doc, f, ids, styles) = flex_fixture(
        vec![(a, extras(cons(Some(60.0), None, None, None))), (b, none())],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 100.0);
    approx(find(&res, ids[0]).border_box.width, 60.0);
    approx(find(&res, ids[1]).border_box.width, 50.0);
    approx(find(&res, ids[1]).border_box.x, 60.0);
}

#[test]
fn flex_min_width_changes_line_breaking() {
    let e = extras(cons(Some(70.0), None, None, None));
    let mut fs = flex_style();
    fs.flex_wrap = FlexWrap::Wrap;
    let (doc, f, ids, styles) =
        flex_fixture(vec![(item(40.0, 20.0), e), (item(40.0, 20.0), e)], fs);
    let res = run(&doc, f, &styles, 100.0);
    approx(find(&res, ids[0]).border_box.y, 0.0);
    approx(find(&res, ids[1]).border_box.y, 20.0);
}

#[test]
fn flex_item_min_height_on_cross_axis() {
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (item(30.0, 10.0), extras(cons(None, None, Some(40.0), None))),
            (item(30.0, 10.0), none()),
        ],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.height, 40.0);
    approx(find(&res, ids[1]).border_box.height, 10.0);
}

#[test]
fn flex_item_max_height_on_cross_axis() {
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (
                item(30.0, 100.0),
                extras(cons(None, None, None, Some(25.0))),
            ),
            (item(30.0, 100.0), none()),
        ],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.height, 25.0);
    approx(find(&res, ids[1]).border_box.height, 100.0);
}

#[test]
fn flex_item_border_box_min_width() {
    let mut a = item(20.0, 20.0);
    a.box_sizing = BoxSizing::BorderBox;
    a.padding = edges(10.0, 10.0, 0.0, 0.0);
    let (doc, f, ids, styles) = flex_fixture(
        vec![(a, extras(cons(Some(100.0), None, None, None)))],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    let b = find(&res, ids[0]);
    approx(b.border_box.width, 100.0);
    approx(b.content_box.width, 80.0);
}

#[test]
fn flex_order_reorders_items() {
    let mut ea = none();
    ea.order = 2;
    let mut eb = none();
    eb.order = 0;
    let mut ec = none();
    ec.order = 1;
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (item(10.0, 20.0), ea),
            (item(20.0, 20.0), eb),
            (item(30.0, 20.0), ec),
        ],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[1]).border_box.x, 0.0);
    approx(find(&res, ids[2]).border_box.x, 20.0);
    approx(find(&res, ids[0]).border_box.x, 50.0);
}

#[test]
fn flex_order_is_stable_for_ties() {
    let mut ea = none();
    ea.order = 1;
    let mut eb = none();
    eb.order = 1;
    let mut ec = none();
    ec.order = 0;
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (item(10.0, 20.0), ea),
            (item(20.0, 20.0), eb),
            (item(30.0, 20.0), ec),
        ],
        flex_style(),
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[2]).border_box.x, 0.0);
    approx(find(&res, ids[0]).border_box.x, 30.0);
    approx(find(&res, ids[1]).border_box.x, 40.0);
}

#[test]
fn flex_order_with_row_reverse() {
    let mut ea = none();
    ea.order = 2;
    let mut eb = none();
    eb.order = 0;
    let mut ec = none();
    ec.order = 1;
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::RowReverse;
    let (doc, f, ids, styles) = flex_fixture(
        vec![
            (item(10.0, 20.0), ea),
            (item(20.0, 20.0), eb),
            (item(30.0, 20.0), ec),
        ],
        fs,
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[1]).border_box.x, 180.0);
    approx(find(&res, ids[2]).border_box.x, 150.0);
    approx(find(&res, ids[0]).border_box.x, 140.0);
}

// ---- justify-content: space-evenly -------------------------------------

#[test]
fn justify_space_evenly_two_items() {
    let mut ce = none();
    ce.justify_content = Some(LayoutJustifyContent::SpaceEvenly);
    let (doc, f, ids, styles) = container_fixture(
        vec![(item(30.0, 20.0), none()), (item(30.0, 20.0), none())],
        flex_style(),
        ce,
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.x, 140.0 / 3.0);
    approx(find(&res, ids[1]).border_box.x, 2.0 * 140.0 / 3.0 + 30.0);
}

#[test]
fn justify_space_evenly_single_item() {
    let mut ce = none();
    ce.justify_content = Some(LayoutJustifyContent::SpaceEvenly);
    let (doc, f, ids, styles) =
        container_fixture(vec![(item(30.0, 20.0), none())], flex_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.x, 85.0);
}

#[test]
fn justify_space_evenly_accounts_for_gaps() {
    let mut fs = flex_style();
    fs.column_gap = SizeValue::Px(10.0);
    let mut ce = none();
    ce.justify_content = Some(LayoutJustifyContent::SpaceEvenly);
    let (doc, f, ids, styles) = container_fixture(
        vec![
            (item(30.0, 20.0), none()),
            (item(30.0, 20.0), none()),
            (item(30.0, 20.0), none()),
        ],
        fs,
        ce,
    );
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.x, 22.5);
    approx(find(&res, ids[1]).border_box.x, 85.0);
    approx(find(&res, ids[2]).border_box.x, 147.5);
    approx(find(&res, ids[2]).border_box.right(), 177.5);
}

// ---- align-content for wrapped lines -----------------------------------

#[test]
fn align_content_flex_start_stacks_lines_at_start() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::FlexStart;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), wrapped_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    // Lines are 20px tall with a 10px author row-gap: y = 0, then 0+20+10.
    approx(find(&res, ids[0]).border_box.y, 0.0);
    approx(find(&res, ids[3]).border_box.y, 30.0);
}

#[test]
fn align_content_center_offsets_lines() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::Center;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), wrapped_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.y, 25.0);
    approx(find(&res, ids[3]).border_box.y, 55.0);
}

#[test]
fn align_content_flex_end_pushes_lines_down() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::FlexEnd;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), wrapped_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.y, 50.0);
    approx(find(&res, ids[3]).border_box.y, 80.0);
}

#[test]
fn align_content_space_between_between_lines() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::SpaceBetween;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), wrapped_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.y, 0.0);
    approx(find(&res, ids[3]).border_box.y, 80.0);
}

#[test]
fn align_content_space_around_around_lines() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::SpaceAround;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), wrapped_style(), ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.y, 12.5);
    approx(find(&res, ids[3]).border_box.y, 67.5);
}

#[test]
fn align_content_stretch_enlarges_lines() {
    let mut ce = none();
    ce.align_content = crate::AlignContent::Stretch;
    let mut s = block_style();
    s.width = SizeValue::Px(30.0);
    let items = vec![(s, none()), (s, none()), (s, none()), (s, none())];
    let mut fs = wrapped_style();
    fs.align_items = AlignItems::Stretch;
    let (doc, f, ids, styles) = container_fixture(items, fs, ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.height, 45.0);
    approx(find(&res, ids[3]).border_box.y, 55.0);
    approx(find(&res, ids[3]).border_box.height, 45.0);
}

#[test]
fn align_content_has_no_effect_with_auto_height() {
    let mut fs = wrapped_style();
    fs.height = SizeValue::Auto;
    let mut ce = none();
    ce.align_content = crate::AlignContent::FlexEnd;
    let (doc, f, ids, styles) = container_fixture(wrapped_items(), fs, ce);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, ids[3]).border_box.y, 30.0);
}

// ---- grid constraints ---------------------------------------------------

#[test]
fn grid_item_min_width_expands_beyond_area() {
    let (doc, g, ids, styles) = flex_fixture(
        vec![(item(10.0, 10.0), extras(cons(Some(40.0), None, None, None)))],
        grid_style(&[50.0]),
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.width, 40.0);
    approx(find(&res, ids[0]).border_box.x, 0.0);
}

#[test]
fn grid_item_max_width_caps_auto_width() {
    let (doc, g, ids, styles) = flex_fixture(
        vec![(block_style(), extras(cons(None, Some(30.0), None, None)))],
        grid_style(&[100.0]),
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.width, 30.0);
}

#[test]
fn grid_item_min_height_expands_beyond_row() {
    let mut gs = grid_style(&[50.0]);
    let rows: Vec<TrackBreadth> = vec![TrackBreadth::Px(20.0)];
    gs.grid_template_rows = TrackList::from_slice(&rows).expect("within capacity");
    let (doc, g, ids, styles) = flex_fixture(
        vec![(item(10.0, 10.0), extras(cons(None, None, Some(35.0), None)))],
        gs,
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.height, 35.0);
}

#[test]
fn grid_item_max_height_caps_tall_item() {
    let mut gs = grid_style(&[50.0]);
    let rows: Vec<TrackBreadth> = vec![TrackBreadth::Px(100.0)];
    gs.grid_template_rows = TrackList::from_slice(&rows).expect("within capacity");
    let (doc, g, ids, styles) = flex_fixture(
        vec![(
            item(10.0, 100.0),
            extras(cons(None, None, None, Some(25.0))),
        )],
        gs,
    );
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.height, 25.0);
}

#[test]
fn grid_item_border_box_min_width() {
    let mut s = item(10.0, 10.0);
    s.box_sizing = BoxSizing::BorderBox;
    s.padding = edges(10.0, 10.0, 0.0, 0.0);
    let (doc, g, ids, styles) = flex_fixture(
        vec![(s, extras(cons(Some(80.0), None, None, None)))],
        grid_style(&[100.0]),
    );
    let res = run(&doc, g, &styles, 200.0);
    let b = find(&res, ids[0]);
    approx(b.border_box.width, 80.0);
    approx(b.content_box.width, 60.0);
}

#[test]
fn grid_item_percentage_min_width_against_area() {
    let c = LayoutConstraints {
        min_width: SizeValue::Percent(50.0),
        ..LayoutConstraints::default()
    };
    let s = item(10.0, 10.0);
    let (doc, g, ids, styles) = flex_fixture(vec![(s, extras(c))], grid_style(&[100.0, 100.0]));
    let res = run(&doc, g, &styles, 200.0);
    approx(find(&res, ids[0]).border_box.width, 50.0);
    approx(find(&res, ids[0]).border_box.x, 0.0);
}
