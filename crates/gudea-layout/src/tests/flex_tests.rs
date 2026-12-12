//! Flexbox layout tests: main/cross axis geometry, reverse directions,
//! distribution, wrapping, gaps, nesting and inline-flex. Epsilon 1e-3.

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    AlignItems, AlignSelf, ComputedStyle, DisplayMode, FlexDirection, FlexWrap, JustifyContent,
    SizeValue,
};

use super::{approx, block_style, find, run};
use crate::{BoxKind, StyleMap};

fn flex_style() -> ComputedStyle {
    let mut s = block_style();
    s.display = DisplayMode::Flex;
    s
}

fn item(w: f32, h: f32) -> ComputedStyle {
    let mut s = block_style();
    s.width = SizeValue::Px(w);
    s.height = SizeValue::Px(h);
    s
}

/// `<r><f> children … </f></r>`; returns the child ids.
fn fixture(n: usize) -> (Document, NodeId, NodeId, Vec<NodeId>) {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let f = doc.create_element("f");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, f).unwrap();
    let kids: Vec<NodeId> = (0..n)
        .map(|_| {
            let id = doc.create_element("i");
            doc.append_child(f, id).unwrap();
            id
        })
        .collect();
    (doc, r, f, kids)
}

/// Default setup: flex row, three 30×20 items, viewport 200.
fn basic() -> (Document, NodeId, NodeId, Vec<NodeId>, StyleMap) {
    let (doc, r, f, kids) = fixture(3);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    for &k in &kids {
        styles.insert(k, item(30.0, 20.0));
    }
    (doc, r, f, kids, styles)
}

#[test]
fn flex_row_positions_and_container_height() {
    let (doc, _, f, kids, styles) = basic();
    let res = run(&doc, f, &styles, 200.0);
    let fb = find(&res, f);
    approx(fb.content_box.x, 0.0);
    approx(fb.border_box.width, 200.0);
    approx(fb.border_box.height, 20.0);
    for (i, &k) in kids.iter().enumerate() {
        let b = find(&res, k);
        approx(b.border_box.x, (i * 30) as f32);
        approx(b.border_box.y, 0.0);
        approx(b.border_box.width, 30.0);
        approx(b.border_box.height, 20.0);
    }
}

#[test]
fn flex_row_reverse_reverses_main_axis_only() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::RowReverse;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // 200 - 30 = 170, then leftwards.
    for (i, &k) in kids.iter().enumerate() {
        approx(find(&res, k).border_box.x, 170.0 - (i * 30) as f32);
        approx(find(&res, k).border_box.y, 0.0);
    }
}

#[test]
fn flex_column_auto_height_stacks_items() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::Column;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    for (i, &k) in kids.iter().enumerate() {
        approx(find(&res, k).border_box.y, (i * 20) as f32);
        approx(find(&res, k).border_box.x, 0.0);
    }
    approx(find(&res, f).border_box.height, 60.0);
}

#[test]
fn flex_column_reverse_definite_height() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::ColumnReverse;
    fs.height = SizeValue::Px(100.0);
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // Main axis is vertical; reverse starts at the bottom of the 100px box.
    approx(find(&res, kids[0]).border_box.y, 80.0);
    approx(find(&res, kids[1]).border_box.y, 60.0);
    approx(find(&res, kids[2]).border_box.y, 40.0);
    approx(find(&res, f).content_box.height, 100.0);
}

#[test]
fn justify_content_center_and_flex_end() {
    let (doc2, r2, f2, kids2) = fixture(2);
    let mut s2 = StyleMap::new();
    s2.insert(r2, block_style());
    s2.insert(f2, flex_style());
    for &k in &kids2 {
        s2.insert(k, item(30.0, 20.0));
    }
    // 200 - 60 = 140 free.
    let mut centered = flex_style();
    centered.justify_content = JustifyContent::Center;
    s2.insert(f2, centered);
    let res = run(&doc2, f2, &s2, 200.0);
    approx(find(&res, kids2[0]).border_box.x, 70.0);
    approx(find(&res, kids2[1]).border_box.x, 100.0);

    let mut ending = flex_style();
    ending.justify_content = JustifyContent::FlexEnd;
    s2.insert(f2, ending);
    let res = run(&doc2, f2, &s2, 200.0);
    approx(find(&res, kids2[0]).border_box.x, 140.0);
    approx(find(&res, kids2[1]).border_box.x, 170.0);
}

#[test]
fn justify_content_space_between() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.justify_content = JustifyContent::SpaceBetween;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 85.0);
    approx(find(&res, kids[2]).border_box.x, 170.0);
    approx(find(&res, kids[2]).border_box.right(), 200.0);
}

#[test]
fn justify_content_space_around() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.justify_content = JustifyContent::SpaceAround;
    styles.insert(f, fs);
    for &k in &kids {
        styles.insert(k, item(30.0, 20.0));
    }
    let res = run(&doc, f, &styles, 200.0);
    // Two 30px items: 140 free, 35 lead, 70 between, 35 trailing.
    approx(find(&res, kids[0]).border_box.x, 35.0);
    approx(find(&res, kids[1]).border_box.x, 135.0);
    approx(find(&res, kids[1]).border_box.right(), 165.0);
}

#[test]
fn justify_content_center_with_reverse() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::RowReverse;
    fs.justify_content = JustifyContent::Center;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // Three 30px items: free 110, lead 55 from the right. DOM order is
    // preserved; the container's main-start is its right edge.
    approx(find(&res, kids[0]).border_box.x, 115.0);
    approx(find(&res, kids[1]).border_box.x, 85.0);
    approx(find(&res, kids[2]).border_box.x, 55.0);
}

#[test]
fn align_items_center_flex_start_flex_end() {
    let (doc, _, f, kids, mut styles) = basic();
    // Unequal item heights make the line's cross size 40.
    let mut tall = item(30.0, 40.0);
    tall.height = SizeValue::Px(40.0);
    styles.insert(kids[1], tall);
    let mut fs = flex_style();
    fs.align_items = AlignItems::Center;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 10.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
    approx(find(&res, f).border_box.height, 40.0);

    let mut fs = flex_style();
    fs.align_items = AlignItems::FlexStart;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);

    let mut fs = flex_style();
    fs.align_items = AlignItems::FlexEnd;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 20.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
}

#[test]
fn align_items_stretch_overrides_auto_cross_size() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    // First item has an auto height (natural line box 19.2px); the second is
    // explicitly 40px tall, which sets the line's cross size.
    let mut auto = block_style();
    auto.width = SizeValue::Px(30.0);
    styles.insert(kids[0], auto);
    styles.insert(kids[1], item(30.0, 40.0));
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.height, 40.0);
    approx(find(&res, kids[1]).border_box.height, 40.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
}

#[test]
fn align_self_overrides_container_alignment() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut tall = item(30.0, 40.0);
    tall.height = SizeValue::Px(40.0);
    styles.insert(kids[2], tall);
    let mut end = item(30.0, 20.0);
    end.align_self = AlignSelf::FlexEnd;
    styles.insert(kids[1], end);
    let mut fs = flex_style();
    fs.align_items = AlignItems::FlexStart;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 20.0);
    approx(find(&res, kids[2]).border_box.y, 0.0);
}

#[test]
fn flex_grow_distributes_by_factor() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    let mut a = item(50.0, 20.0);
    a.flex_grow = 1.0;
    let mut b = item(50.0, 20.0);
    b.flex_grow = 3.0;
    styles.insert(kids[0], a);
    styles.insert(kids[1], b);
    let res = run(&doc, f, &styles, 200.0);
    // 100 free: +25 and +75.
    approx(find(&res, kids[0]).border_box.width, 75.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.width, 125.0);
    approx(find(&res, kids[1]).border_box.x, 75.0);
    approx(find(&res, kids[1]).border_box.right(), 200.0);
}

#[test]
fn flex_shrink_distributes_scaled_by_basis() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    styles.insert(f, fs);
    let mut a = item(80.0, 20.0);
    a.flex_shrink = 1.0;
    let mut b = item(80.0, 20.0);
    b.flex_shrink = 2.0;
    styles.insert(kids[0], a);
    styles.insert(kids[1], b);
    let res = run(&doc, f, &styles, 200.0);
    // Deficit 60; scaled weights 80 and 160 => -20 and -40.
    approx(find(&res, kids[0]).border_box.width, 60.0);
    approx(find(&res, kids[1]).border_box.width, 40.0);
    approx(find(&res, kids[1]).border_box.x, 60.0);
    approx(find(&res, kids[1]).border_box.right(), 100.0);
}

#[test]
fn flex_shrink_zero_keeps_item_size() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    styles.insert(f, fs);
    let mut a = item(80.0, 20.0);
    a.flex_shrink = 0.0;
    styles.insert(kids[0], a);
    styles.insert(kids[1], item(80.0, 20.0));
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.width, 80.0);
    approx(find(&res, kids[1]).border_box.width, 20.0);
    approx(find(&res, kids[1]).border_box.x, 80.0);
}

#[test]
fn flex_basis_overrides_width() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    let mut a = item(20.0, 20.0);
    a.flex_basis = SizeValue::Px(60.0);
    styles.insert(kids[0], a);
    styles.insert(kids[1], item(30.0, 20.0));
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.width, 60.0);
    approx(find(&res, kids[1]).border_box.x, 60.0);
}

#[test]
fn flex_basis_percentage_resolves_against_main_size() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    let mut a = item(20.0, 20.0);
    a.flex_basis = SizeValue::Percent(25.0);
    styles.insert(kids[0], a);
    styles.insert(kids[1], item(30.0, 20.0));
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.width, 50.0);
    approx(find(&res, kids[1]).border_box.x, 50.0);
}

#[test]
fn flex_row_gap_between_items() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.column_gap = SizeValue::Px(10.0);
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 40.0);
    approx(find(&res, kids[2]).border_box.x, 80.0);
}

#[test]
fn flex_wrap_creates_lines_with_row_and_column_gaps() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    fs.flex_wrap = FlexWrap::Wrap;
    fs.column_gap = SizeValue::Px(10.0);
    fs.row_gap = SizeValue::Px(5.0);
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // Line 0: two 30px items + 10 gap = 70; the third (40) wraps.
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 40.0);
    approx(find(&res, kids[2]).border_box.x, 0.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[2]).border_box.y, 25.0);
    approx(find(&res, f).border_box.height, 45.0);
}

#[test]
fn flex_wrap_with_space_between_per_line() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    fs.flex_wrap = FlexWrap::Wrap;
    fs.column_gap = SizeValue::Px(10.0);
    fs.justify_content = JustifyContent::SpaceBetween;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // 100 - 70 = 30 leftover on line 0 => an extra 30px gap.
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 70.0);
    approx(find(&res, kids[1]).border_box.right(), 100.0);
    // Second line has one item; space-between leaves it at the line start.
    approx(find(&res, kids[2]).border_box.x, 0.0);
    approx(find(&res, kids[2]).border_box.y, 20.0);
}

#[test]
fn nested_flex_containers() {
    let (mut doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    // First item is itself a flex container with two children.
    let mut inner = flex_style();
    inner.width = SizeValue::Px(100.0);
    inner.height = SizeValue::Px(50.0);
    styles.insert(kids[0], inner);
    styles.insert(kids[1], item(40.0, 50.0));
    let i1 = doc.create_element("g");
    let i2 = doc.create_element("g");
    doc.append_child(kids[0], i1).unwrap();
    doc.append_child(kids[0], i2).unwrap();
    styles.insert(i1, item(20.0, 10.0));
    styles.insert(i2, item(20.0, 10.0));
    let res = run(&doc, f, &styles, 200.0);
    // Outer: 100 + 40 = 140 used, 60 leftover.
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 100.0);
    // Inner flex row: its children start at the inner container's origin.
    approx(find(&res, i1).border_box.x, 0.0);
    approx(find(&res, i2).border_box.x, 20.0);
    approx(find(&res, i1).border_box.y, 0.0);
    approx(find(&res, i2).border_box.height, 10.0);
}

#[test]
fn nested_column_flex_inside_row_flex() {
    let (mut doc, r, f, kids) = fixture(1);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    let mut inner = flex_style();
    inner.width = SizeValue::Px(100.0);
    inner.height = SizeValue::Px(50.0);
    inner.flex_direction = FlexDirection::Column;
    styles.insert(kids[0], inner);
    let i1 = doc.create_element("g");
    let i2 = doc.create_element("g");
    doc.append_child(kids[0], i1).unwrap();
    doc.append_child(kids[0], i2).unwrap();
    styles.insert(i1, item(20.0, 10.0));
    styles.insert(i2, item(20.0, 10.0));
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, i1).border_box.y, 0.0);
    approx(find(&res, i2).border_box.y, 10.0);
    approx(find(&res, i2).border_box.x, 0.0);
}

#[test]
fn reverse_and_wrap_combined() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.width = SizeValue::Px(70.0);
    fs.flex_direction = FlexDirection::RowReverse;
    fs.flex_wrap = FlexWrap::Wrap;
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // Two 30px items per line (70px container), laid out from the right edge.
    approx(find(&res, kids[0]).border_box.x, 40.0);
    approx(find(&res, kids[1]).border_box.x, 10.0);
    approx(find(&res, kids[2]).border_box.x, 40.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[2]).border_box.y, 20.0);
    approx(find(&res, f).border_box.height, 40.0);
}

#[test]
fn flex_column_wrap_uses_row_gap_as_main_gap() {
    let (doc, r, f, kids) = fixture(3);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::Column;
    fs.flex_wrap = FlexWrap::Wrap;
    fs.height = SizeValue::Px(30.0);
    fs.row_gap = SizeValue::Px(4.0);
    fs.column_gap = SizeValue::Px(8.0);
    styles.insert(f, fs);
    for &k in &kids {
        styles.insert(k, item(20.0, 10.0));
    }
    let res = run(&doc, f, &styles, 200.0);
    // 10 + 4 + 10 = 24 fits in 30; the third item wraps to a new column.
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 14.0);
    approx(find(&res, kids[2]).border_box.y, 0.0);
    // New columns stack on the cross axis, separated by column-gap.
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[2]).border_box.x, 28.0);
    // A block-level flex container with `width: auto` still fills its
    // containing block (200px); the columns do not shrink it.
    approx(find(&res, f).border_box.width, 200.0);
    approx(find(&res, f).border_box.height, 30.0);
}

#[test]
fn wrap_reverse_stacks_lines_from_cross_end() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    fs.flex_wrap = FlexWrap::WrapReverse;
    fs.column_gap = SizeValue::Px(10.0);
    fs.row_gap = SizeValue::Px(5.0);
    styles.insert(f, fs);
    let res = run(&doc, f, &styles, 200.0);
    // Same line breaking as `wrap` (two items on line 0, one on line 1),
    // but the lines stack from the bottom: line 0 at the cross-end.
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 40.0);
    approx(find(&res, kids[2]).border_box.x, 0.0);
    approx(find(&res, kids[0]).border_box.y, 25.0);
    approx(find(&res, kids[2]).border_box.y, 0.0);
    approx(find(&res, f).border_box.height, 45.0);
}

#[test]
fn wrap_reverse_mirrors_align_items_within_line() {
    let (doc, _, f, kids, mut styles) = basic();
    let mut fs = flex_style();
    fs.flex_wrap = FlexWrap::WrapReverse;
    fs.align_items = AlignItems::FlexEnd;
    styles.insert(f, fs);
    // Shorten the middle item so cross alignment is observable.
    let mut short = item(30.0, 20.0);
    short.height = SizeValue::Px(10.0);
    styles.insert(kids[1], short);
    let res = run(&doc, f, &styles, 200.0);
    // One 20px line: full-height items fill it; the 10px item keeps its
    // offset from the line's start edge as measured in the mirrored axis,
    // i.e. `flex-end` under `wrap-reverse` hugs the line's top.
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
    approx(find(&res, f).border_box.height, 20.0);
}

#[test]
fn wrap_reverse_column_stacks_lines_from_right() {
    let (doc, r, f, kids) = fixture(3);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.flex_direction = FlexDirection::Column;
    fs.flex_wrap = FlexWrap::WrapReverse;
    fs.height = SizeValue::Px(30.0);
    fs.row_gap = SizeValue::Px(4.0);
    fs.column_gap = SizeValue::Px(8.0);
    styles.insert(f, fs);
    for &k in &kids {
        styles.insert(k, item(20.0, 10.0));
    }
    let res = run(&doc, f, &styles, 200.0);
    // Column 0 holds items 0-1 (main axis unchanged), column 1 holds item 2.
    // `wrap-reverse` stacks columns from the cross-end (right edge): the
    // 200px-wide container packs them against the right, first column last.
    approx(find(&res, kids[0]).border_box.x, 180.0);
    approx(find(&res, kids[1]).border_box.x, 180.0);
    approx(find(&res, kids[2]).border_box.x, 152.0);
    approx(find(&res, kids[0]).border_box.y, 0.0);
    approx(find(&res, kids[1]).border_box.y, 14.0);
    approx(find(&res, kids[2]).border_box.y, 0.0);
    approx(find(&res, f).border_box.width, 200.0);
    approx(find(&res, f).border_box.height, 30.0);
}

#[test]
fn inline_flex_is_an_atomic_inline_container() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.display = DisplayMode::InlineFlex;
    fs.width = SizeValue::Px(50.0);
    fs.height = SizeValue::Px(20.0);
    styles.insert(f, fs);
    for &k in &kids {
        styles.insert(k, item(20.0, 10.0));
    }
    let res = run(&doc, f, &styles, 200.0);
    let fb = find(&res, f);
    assert_eq!(fb.kind, BoxKind::InlineFlex);
    approx(fb.border_box.x, 0.0);
    approx(fb.border_box.width, 50.0);
    approx(find(&res, kids[0]).border_box.x, 0.0);
    approx(find(&res, kids[1]).border_box.x, 20.0);
    approx(find(&res, kids[1]).border_box.y, 0.0);
}

#[test]
fn flex_container_padding_and_border_offset_items() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.width = SizeValue::Px(100.0);
    fs.box_sizing = gudea_engine::style::BoxSizing::BorderBox;
    fs.padding = gudea_engine::style::EdgeF32 {
        top: 3.0,
        right: 5.0,
        bottom: 3.0,
        left: 5.0,
    };
    fs.border_width = gudea_engine::style::EdgeF32 {
        top: 1.0,
        right: 2.0,
        bottom: 1.0,
        left: 2.0,
    };
    styles.insert(f, fs);
    for &k in &kids {
        styles.insert(k, item(30.0, 20.0));
    }
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, f).border_box.width, 100.0);
    approx(find(&res, f).content_box.width, 86.0);
    approx(find(&res, kids[0]).border_box.x, 7.0);
    approx(find(&res, kids[1]).border_box.x, 37.0);
    approx(find(&res, kids[0]).border_box.y, 4.0);
    approx(find(&res, f).border_box.height, 28.0);
}

#[test]
fn flex_item_margins_are_outside_the_border_box() {
    let (doc, r, f, kids) = fixture(2);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(f, flex_style());
    let mut a = item(20.0, 20.0);
    a.margin.left = SizeValue::Px(5.0);
    a.margin.right = SizeValue::Px(5.0);
    let mut b = item(20.0, 20.0);
    b.margin.left = SizeValue::Px(10.0);
    styles.insert(kids[0], a);
    styles.insert(kids[1], b);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, kids[0]).border_box.x, 5.0);
    approx(find(&res, kids[1]).border_box.x, 40.0);
    approx(find(&res, kids[1]).border_box.width, 20.0);
}

#[test]
fn flex_items_do_not_collapse_margins_with_container() {
    let (doc, r, f, kids) = fixture(1);
    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut fs = flex_style();
    fs.padding.top = 10.0;
    styles.insert(f, fs);
    let mut a = item(20.0, 20.0);
    a.margin.top = SizeValue::Px(30.0);
    styles.insert(kids[0], a);
    let res = run(&doc, f, &styles, 200.0);
    approx(find(&res, f).border_box.y, 0.0);
    approx(find(&res, kids[0]).border_box.y, 40.0);
    approx(find(&res, f).border_box.height, 60.0);
}
