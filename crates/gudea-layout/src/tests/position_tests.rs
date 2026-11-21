//! Positioning tests: absolute/fixed boxes, relative offsets, clip rects.
//! Epsilon 1e-3.

use gudea_dom::Document;
use gudea_engine::style::{OverflowMode, PositionMode, SizeValue};

use super::{approx, block_style, find, run};
use crate::StyleMap;

#[test]
fn absolute_box_top_right_offsets() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();
    doc.append_child(r, b).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut as_ = block_style();
    as_.position = PositionMode::Absolute;
    as_.top = SizeValue::Px(20.0);
    as_.right = SizeValue::Px(10.0);
    as_.width = SizeValue::Px(50.0);
    as_.height = SizeValue::Px(30.0);
    styles.insert(a, as_);
    let mut bs = block_style();
    bs.position = PositionMode::Absolute;
    bs.left = SizeValue::Px(5.0);
    bs.bottom = SizeValue::Px(10.0);
    bs.width = SizeValue::Px(30.0);
    bs.height = SizeValue::Px(20.0);
    styles.insert(b, bs);

    // Viewport 200 x 1000: `a` at (140, 20), `b` at (5, 970).
    let res = run(&doc, r, &styles, 200.0);
    let ab = find(&res, a);
    approx(ab.border_box.x, 140.0);
    approx(ab.border_box.y, 20.0);
    approx(ab.border_box.width, 50.0);
    approx(ab.border_box.height, 30.0);
    let bb = find(&res, b);
    approx(bb.border_box.x, 5.0);
    approx(bb.border_box.y, 970.0);
}

#[test]
fn absolute_box_fills_both_insets() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut as_ = block_style();
    as_.position = PositionMode::Absolute;
    as_.top = SizeValue::Px(0.0);
    as_.left = SizeValue::Px(10.0);
    as_.right = SizeValue::Px(10.0);
    as_.height = SizeValue::Px(10.0);
    as_.width = SizeValue::Auto;
    styles.insert(a, as_);

    let res = run(&doc, r, &styles, 200.0);
    let ab = find(&res, a);
    // width auto + left + right => fill: 200 - 10 - 10.
    approx(ab.border_box.x, 10.0);
    approx(ab.border_box.width, 180.0);
    approx(ab.border_box.y, 0.0);
}

#[test]
fn absolute_box_against_positioned_ancestor() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let a = doc.create_element("a");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, a).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut ps = block_style();
    ps.position = PositionMode::Relative;
    ps.margin.top = SizeValue::Px(20.0);
    ps.margin.left = SizeValue::Px(6.0);
    ps.border_width.top = 3.0;
    ps.border_width.left = 4.0;
    styles.insert(p, ps);
    let mut as_ = block_style();
    as_.position = PositionMode::Absolute;
    as_.top = SizeValue::Px(5.0);
    as_.left = SizeValue::Px(5.0);
    as_.width = SizeValue::Px(20.0);
    as_.height = SizeValue::Px(20.0);
    styles.insert(a, as_);

    // `p` sits at (6, 30) with a 3/4 px top/left border: its padding box
    // starts at (10, 33) => `a` at (15, 38).
    let res = run(&doc, r, &styles, 200.0);
    let ab = find(&res, a);
    approx(ab.border_box.x, 15.0);
    approx(ab.border_box.y, 38.0);
}

#[test]
fn fixed_box_is_positioned_against_viewport() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let f = doc.create_element("f");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, f).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut ps = block_style();
    ps.position = PositionMode::Relative;
    ps.margin.top = SizeValue::Px(20.0);
    ps.margin.left = SizeValue::Px(6.0);
    styles.insert(p, ps);
    let mut fs = block_style();
    fs.position = PositionMode::Fixed;
    fs.top = SizeValue::Px(10.0);
    fs.right = SizeValue::Px(20.0);
    fs.width = SizeValue::Px(30.0);
    fs.height = SizeValue::Px(10.0);
    styles.insert(f, fs);

    let res = run(&doc, r, &styles, 200.0);
    let fb = find(&res, f);
    // Viewport-based: x = 200 - 20 - 30, y = 10 — independent of `p`.
    approx(fb.border_box.x, 150.0);
    approx(fb.border_box.y, 10.0);
}

#[test]
fn relative_offset_shifts_subtree_only() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    let s = doc.create_element("s");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();
    doc.append_child(a, b).unwrap();
    doc.append_child(r, s).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut as_ = block_style();
    as_.position = PositionMode::Relative;
    as_.left = SizeValue::Px(15.0);
    as_.top = SizeValue::Px(5.0);
    as_.width = SizeValue::Px(50.0);
    as_.height = SizeValue::Px(20.0);
    styles.insert(a, as_);
    let mut bs = block_style();
    bs.height = SizeValue::Px(10.0);
    styles.insert(b, bs);
    let mut ss = block_style();
    ss.height = SizeValue::Px(10.0);
    styles.insert(s, ss);

    let res = run(&doc, r, &styles, 200.0);
    // Static position of `a` is (0, 10); shifted to (15, 15).
    let ab = find(&res, a);
    approx(ab.border_box.x, 15.0);
    approx(ab.border_box.y, 15.0);
    // The subtree shifts along.
    approx(find(&res, b).border_box.y, 15.0);
    // The sibling is unaffected by the relative offset.
    approx(find(&res, s).border_box.y, 30.0);
}

#[test]
fn relative_percentage_offsets() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut as_ = block_style();
    as_.position = PositionMode::Relative;
    as_.left = SizeValue::Percent(10.0);
    as_.height = SizeValue::Px(20.0);
    styles.insert(a, as_);

    // 10% of the containing block width (200) = 20 px.
    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, a).border_box.x, 20.0);
}

#[test]
fn overflow_hidden_records_clip_rect() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let c = doc.create_element("c");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, c).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.width = SizeValue::Px(50.0);
    cs.height = SizeValue::Px(20.0);
    cs.padding = gudea_engine::style::EdgeF32 {
        top: 5.0,
        right: 5.0,
        bottom: 5.0,
        left: 5.0,
    };
    cs.overflow_x = OverflowMode::Hidden;
    styles.insert(c, cs);

    let res = run(&doc, r, &styles, 200.0);
    let cb = find(&res, c);
    let clip = cb
        .clip_rect
        .expect("overflow != visible records a clip rect");
    // Clip region is the padding box.
    approx(clip.x, cb.padding_box.x);
    approx(clip.y, cb.padding_box.y);
    approx(clip.width, cb.padding_box.width);
    approx(clip.height, cb.padding_box.height);
    // No clip rect on visible boxes.
    assert!(find(&res, r).clip_rect.is_none());
}

#[test]
fn absolute_children_do_not_affect_flow() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let a = doc.create_element("a");
    let s = doc.create_element("s");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, a).unwrap();
    doc.append_child(r, s).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut as_ = block_style();
    as_.position = PositionMode::Absolute;
    as_.top = SizeValue::Px(400.0);
    as_.left = SizeValue::Px(3.0);
    as_.width = SizeValue::Px(10.0);
    as_.height = SizeValue::Px(10.0);
    styles.insert(a, as_);
    let mut ss = block_style();
    ss.height = SizeValue::Px(10.0);
    styles.insert(s, ss);

    let res = run(&doc, r, &styles, 200.0);
    // The sibling starts at y=0 despite the absolute box's top offset.
    approx(find(&res, s).border_box.y, 0.0);
    approx(find(&res, a).border_box.y, 400.0);
}

#[test]
fn inline_boxes_wrap_and_span_fragments() {
    use gudea_engine::style::DisplayMode as DM;

    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let span = doc.create_element("span");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, span).unwrap();
    doc.append_text(span, "aaaa bb").unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);
    let mut sps = block_style();
    sps.display = DM::Inline;
    styles.insert(span, sps);

    // Wraps at 48 px: the span's rect spans both lines.
    let res = run(&doc, r, &styles, 48.0);
    let sb = find(&res, span);
    approx(sb.border_box.y, 0.0);
    approx(sb.border_box.height, 40.0);
    assert_eq!(sb.fragments.len(), 2);
}
