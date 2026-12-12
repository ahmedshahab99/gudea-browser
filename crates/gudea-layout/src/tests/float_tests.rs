//! Float layout tests with exact geometry assertions (epsilon 1e-3).
//!
//! Cover: left/right floats beside text, stacking, opposing sides, margins,
//! `clear` (left/right/both/none), nested containing blocks, containment,
//! inline-block interaction, text alignment, shrink-to-fit, positioned and
//! absolutely positioned siblings, and non-float regressions. The text
//! measurer advances 8 px per character at the default 16 px font size.

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    BoxSizing, Clear, ComputedStyle, DisplayMode, EdgeF32, EdgeSizes, Float, PositionMode,
    SizeValue, TextAlign,
};

use super::{approx, block_style, find, run};
use crate::StyleMap;

fn add(doc: &mut Document, tag: &str, parent: NodeId) -> NodeId {
    let n = doc.create_element(tag);
    doc.append_child(parent, n).unwrap();
    n
}

fn add_to_root(doc: &mut Document, tag: &str) -> NodeId {
    let root = doc.root();
    add(doc, tag, root)
}

fn text(doc: &mut Document, parent: NodeId, t: &str) -> NodeId {
    let n = doc.create_text(t);
    doc.append_child(parent, n).unwrap();
    n
}

fn float_block(side: Float, w: f32, h: f32) -> ComputedStyle {
    let mut s = block_style();
    s.float = side;
    s.width = SizeValue::Px(w);
    s.height = SizeValue::Px(h);
    s
}

fn para() -> ComputedStyle {
    let mut s = block_style();
    s.line_height = 20.0;
    s
}

#[test]
fn left_float_beside_text() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa bbbb cccc dddd");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    let fb = find(&res, f);
    approx(fb.border_box.x, 0.0);
    approx(fb.border_box.y, 0.0);
    approx(fb.border_box.width, 40.0);
    approx(fb.border_box.height, 50.0);

    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 4);
    // Float spans y=[0,50): the first three lines (y=0,20,40) start at x=40;
    // the fourth (y=60) is clear of it and starts at x=0.
    approx(pb.lines[0].x, 40.0);
    approx(pb.lines[1].x, 40.0);
    approx(pb.lines[2].x, 40.0);
    approx(pb.lines[3].x, 0.0);
    approx(pb.lines[3].y, 60.0);
    let words: Vec<&str> = pb
        .lines
        .iter()
        .map(|l| l.fragments[0].text.as_str())
        .collect();
    assert_eq!(words, vec!["aaaa", "bbbb", "cccc", "dddd"]);
    // A float does not stretch its containing block: 4 lines × 20px.
    approx(pb.content_box.height, 80.0);
}

#[test]
fn right_float_beside_text() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa bbbb cccc dddd");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Right, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    let fb = find(&res, f);
    approx(fb.border_box.x, 60.0); // 100 - 40
    approx(fb.border_box.y, 0.0);
    // No left float: every line starts at the content-box left edge.
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 4);
    for l in &pb.lines {
        approx(l.x, 0.0);
    }
}

#[test]
fn multiple_left_floats_stack() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f1 = add(&mut doc, "f1", p);
    let f2 = add(&mut doc, "f2", p);
    text(&mut doc, p, "aaaa bbbb");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f1, float_block(Float::Left, 40.0, 50.0));
    st.insert(f2, float_block(Float::Left, 40.0, 50.0));

    let res = run(&doc, r, &st, 200.0);
    approx(find(&res, f1).border_box.x, 0.0);
    approx(find(&res, f2).border_box.x, 40.0);
    approx(find(&res, f2).border_box.y, 0.0);
    // Two 40px floats leave 120px; "aaaa bbbb" (72px) fits on one line.
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 1);
    approx(pb.lines[0].x, 80.0);
    approx(pb.lines[0].width, 72.0);
}

#[test]
fn multiple_right_floats_stack() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f1 = add(&mut doc, "f1", p);
    let f2 = add(&mut doc, "f2", p);
    text(&mut doc, p, "aaaa bbbb");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f1, float_block(Float::Right, 40.0, 50.0));
    st.insert(f2, float_block(Float::Right, 40.0, 50.0));

    let res = run(&doc, r, &st, 200.0);
    approx(find(&res, f1).border_box.x, 160.0);
    approx(find(&res, f2).border_box.x, 120.0);
    let pb = find(&res, p);
    approx(pb.lines[0].x, 0.0);
    approx(pb.lines[0].width, 72.0);
}

#[test]
fn opposing_floats_shorten_line_from_both_sides() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let l = add(&mut doc, "l", p);
    let rr = add(&mut doc, "rr", p);
    text(&mut doc, p, "aaaa bbbb");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(l, float_block(Float::Left, 40.0, 50.0));
    st.insert(rr, float_block(Float::Right, 50.0, 50.0));

    let res = run(&doc, r, &st, 200.0);
    approx(find(&res, l).border_box.x, 0.0);
    approx(find(&res, rr).border_box.x, 150.0);
    // 200 - 40 (left) - 50 (right) = 110px usable; text starts at x=40.
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 1);
    approx(pb.lines[0].x, 40.0);
    approx(pb.lines[0].width, 72.0);
}

#[test]
fn float_margins_offset_box_and_shorten_line() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    let mut fs = float_block(Float::Left, 40.0, 50.0);
    fs.margin = EdgeSizes {
        top: SizeValue::Px(5.0),
        right: SizeValue::Px(20.0),
        bottom: SizeValue::Px(0.0),
        left: SizeValue::Px(10.0),
    };
    st.insert(f, fs);

    let res = run(&doc, r, &st, 200.0);
    let fb = find(&res, f);
    approx(fb.border_box.x, 10.0);
    approx(fb.border_box.y, 5.0); // margin box top sits at the line top
    approx(fb.border_box.width, 40.0);
    // Margin box outer width = 10 + 40 + 20 = 70 -> line starts at x=70.
    approx(find(&res, p).lines[0].x, 70.0);
}

#[test]
fn clear_left_pushes_block_below_left_float() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "a");
    let c = add(&mut doc, "c", r);
    text(&mut doc, c, "cc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 100.0));
    let mut cs = para();
    cs.clear = Clear::Left;
    st.insert(c, cs);

    let res = run(&doc, r, &st, 100.0);
    // `p` is one 20px line; the 100px float does not stretch it.
    approx(find(&res, p).content_box.height, 20.0);
    // clear:left moves `c` from its natural y=20 down to the float bottom=100.
    approx(find(&res, c).border_box.y, 100.0);
    approx(find(&res, c).lines[0].y, 100.0);
}

#[test]
fn clear_right_pushes_block_below_right_float() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "a");
    let c = add(&mut doc, "c", r);
    text(&mut doc, c, "cc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Right, 40.0, 90.0));
    let mut cs = para();
    cs.clear = Clear::Right;
    st.insert(c, cs);

    let res = run(&doc, r, &st, 100.0);
    approx(find(&res, c).border_box.y, 90.0);
}

#[test]
fn clear_both_uses_lowest_of_both_floats() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let l = add(&mut doc, "l", p);
    let rr = add(&mut doc, "rr", p);
    text(&mut doc, p, "a");
    let c = add(&mut doc, "c", r);
    text(&mut doc, c, "cc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(l, float_block(Float::Left, 40.0, 120.0));
    st.insert(rr, float_block(Float::Right, 40.0, 80.0));
    let mut cs = para();
    cs.clear = Clear::Both;
    st.insert(c, cs);

    let res = run(&doc, r, &st, 200.0);
    approx(find(&res, c).border_box.y, 120.0);
}

#[test]
fn clear_none_does_not_push_block() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "a");
    let c = add(&mut doc, "c", r);
    text(&mut doc, c, "cc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 100.0));
    st.insert(c, para()); // clear: none (initial)

    let res = run(&doc, r, &st, 100.0);
    // Without clear the block follows `p` at its natural y=20, overlapping
    // the float.
    approx(find(&res, c).border_box.y, 20.0);
}

#[test]
fn clear_affects_only_the_requested_side() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let l = add(&mut doc, "l", p);
    let rr = add(&mut doc, "rr", p);
    text(&mut doc, p, "a");
    let c1 = add(&mut doc, "c1", r);
    text(&mut doc, c1, "x");
    let c2 = add(&mut doc, "c2", r);
    text(&mut doc, c2, "y");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(l, float_block(Float::Left, 40.0, 120.0));
    st.insert(rr, float_block(Float::Right, 40.0, 40.0));
    let mut c1s = para();
    c1s.clear = Clear::Right;
    st.insert(c1, c1s);
    let mut c2s = para();
    c2s.clear = Clear::Left;
    st.insert(c2, c2s);

    let res = run(&doc, r, &st, 200.0);
    // c1 only cares about the 40px right float (natural y=20 -> 40).
    approx(find(&res, c1).border_box.y, 40.0);
    // c2 only cares about the 120px left float, not c1's 20px height.
    approx(find(&res, c2).border_box.y, 120.0);
}

#[test]
fn left_float_stacking_is_clamped_inside_containing_block() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f1 = add(&mut doc, "f1", p);
    let f2 = add(&mut doc, "f2", p);

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f1, float_block(Float::Left, 60.0, 50.0));
    st.insert(f2, float_block(Float::Left, 60.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    approx(find(&res, f1).border_box.x, 0.0);
    // 60 + 60 > 100: the second float is clamped so its right edge is at 100.
    approx(find(&res, f2).border_box.x, 40.0);
    approx(find(&res, f2).border_box.right(), 100.0);
}

#[test]
fn right_float_stacking_is_clamped_inside_containing_block() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f1 = add(&mut doc, "f1", p);
    let f2 = add(&mut doc, "f2", p);

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f1, float_block(Float::Right, 60.0, 50.0));
    st.insert(f2, float_block(Float::Right, 60.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    approx(find(&res, f1).border_box.x, 40.0);
    approx(find(&res, f2).border_box.x, 0.0);
    approx(find(&res, f2).border_box.right(), 60.0);
}

#[test]
fn float_percentage_width_and_margin() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    let mut fs = float_block(Float::Left, 0.0, 50.0);
    fs.width = SizeValue::Percent(25.0); // 25% of 200 = 50
    fs.margin.left = SizeValue::Percent(10.0); // 20px
    st.insert(f, fs);

    let res = run(&doc, r, &st, 200.0);
    let fb = find(&res, f);
    approx(fb.border_box.width, 50.0);
    approx(fb.border_box.x, 20.0);
    // Outer width = 20 + 50 = 70.
    approx(find(&res, p).lines[0].x, 70.0);
}

#[test]
fn float_border_box_sizing() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    let mut fs = float_block(Float::Left, 60.0, 50.0);
    fs.box_sizing = BoxSizing::BorderBox;
    fs.padding = EdgeF32 {
        top: 0.0,
        right: 10.0,
        bottom: 0.0,
        left: 10.0,
    };
    fs.border_width = EdgeF32 {
        top: 0.0,
        right: 5.0,
        bottom: 0.0,
        left: 5.0,
    };
    st.insert(f, fs);

    let res = run(&doc, r, &st, 200.0);
    let fb = find(&res, f);
    approx(fb.border_box.width, 60.0);
    approx(fb.content_box.width, 30.0); // 60 - (5+10)*2
    approx(fb.border_box.x, 0.0);
}

#[test]
fn float_auto_width_uses_shrink_to_fit() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, f, "abc"); // 3 chars × 8px = 24px

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    let mut fs = block_style();
    fs.float = Float::Left;
    fs.height = SizeValue::Px(50.0);
    st.insert(f, fs);

    let res = run(&doc, r, &st, 200.0);
    approx(find(&res, f).border_box.width, 24.0);
    approx(find(&res, f).border_box.height, 50.0);
}

#[test]
fn inline_block_wraps_beside_float() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    let ib = add(&mut doc, "ib", p);
    text(&mut doc, p, "aa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 50.0));
    let ibs = ComputedStyle {
        display: DisplayMode::InlineBlock,
        width: SizeValue::Px(30.0),
        height: SizeValue::Px(20.0),
        ..ComputedStyle::default()
    };
    st.insert(ib, ibs);

    let res = run(&doc, r, &st, 100.0);
    // Inline-block starts right after the 40px float.
    approx(find(&res, ib).border_box.x, 40.0);
    approx(find(&res, ib).border_box.y, 0.0);
    // Text follows the inline-block: 40 + 30 = 70.
    let pb = find(&res, p);
    approx(pb.lines[0].fragments[0].x, 70.0);
    approx(pb.lines[0].fragments[0].width, 16.0);
}

#[test]
fn text_align_right_with_right_float() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    let mut ps = para();
    ps.text_align = TextAlign::Right;
    st.insert(p, ps);
    st.insert(f, float_block(Float::Right, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    // Usable band is [0,60); a 32px word right-aligned starts at 60-32=28.
    let pb = find(&res, p);
    approx(pb.lines[0].x, 28.0);
    approx(pb.lines[0].fragments[0].x, 28.0);
}

#[test]
fn text_align_center_with_left_float() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    let mut ps = para();
    ps.text_align = TextAlign::Center;
    st.insert(p, ps);
    st.insert(f, float_block(Float::Left, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    // Band is [40,100), usable width 60; 32px word centered -> 40+14=54.
    approx(find(&res, p).lines[0].x, 54.0);
}

#[test]
fn float_in_nested_containing_block() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let outer = add(&mut doc, "outer", r);
    let p = add(&mut doc, "p", outer);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    let mut os = block_style();
    os.padding = EdgeF32 {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 10.0,
    };
    os.border_width = EdgeF32 {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 2.0,
    };
    st.insert(outer, os);
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    // Outer content box starts at x=12 (2px border + 10px padding).
    approx(find(&res, outer).content_box.x, 12.0);
    approx(find(&res, p).content_box.x, 12.0);
    approx(find(&res, f).border_box.x, 12.0);
    approx(find(&res, p).lines[0].x, 52.0); // 12 + 40
}

#[test]
fn float_after_wrapped_text_uses_second_line() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    text(&mut doc, p, "aaaa bbbb cccc");
    let f = add(&mut doc, "f", p);

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    // "aaaa bbbb" fills line 1; "cccc" wraps to line 2; the float is placed
    // at the line where it appears (line 2, y=20).
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 2);
    approx(pb.lines[1].y, 20.0);
    approx(find(&res, f).border_box.y, 20.0);
}

#[test]
fn float_with_relative_position_offset() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    let mut fs = float_block(Float::Left, 40.0, 50.0);
    fs.position = PositionMode::Relative;
    fs.left = SizeValue::Px(10.0);
    st.insert(f, fs);

    let res = run(&doc, r, &st, 200.0);
    // Float is laid out at x=0; the relative offset shifts it after layout.
    approx(find(&res, f).border_box.x, 10.0);
    approx(find(&res, p).lines[0].x, 40.0);
}

#[test]
fn float_with_absolutely_positioned_sibling() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    let a = add(&mut doc, "a", p);
    text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 50.0));
    let mut as_ = block_style();
    as_.position = PositionMode::Absolute;
    as_.top = SizeValue::Px(5.0);
    as_.left = SizeValue::Px(7.0);
    as_.width = SizeValue::Px(20.0);
    as_.height = SizeValue::Px(10.0);
    st.insert(a, as_);

    let res = run(&doc, r, &st, 200.0);
    let fb = find(&res, f);
    approx(fb.border_box.x, 0.0);
    approx(fb.border_box.y, 0.0);
    approx(fb.border_box.width, 40.0);
    // The absolute box is skipped by normal flow and positioned against the
    // viewport padding box (the ancestors are unpositioned).
    let ab = find(&res, a);
    approx(ab.border_box.x, 7.0);
    approx(ab.border_box.y, 5.0);
    approx(find(&res, p).lines[0].x, 40.0);
}

#[test]
fn no_float_content_is_unchanged() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    text(&mut doc, p, "aaaa bbbb");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());

    // 72px of text does not fit in 60px: two ordinary lines, no floats.
    let res = run(&doc, r, &st, 60.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 2);
    approx(pb.lines[0].x, 0.0);
    approx(pb.lines[0].width, 32.0);
    approx(pb.lines[1].y, 20.0);
    approx(pb.content_box.height, 40.0);
}

#[test]
fn float_none_and_clear_none_are_initial_values() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f = add(&mut doc, "f", p);
    let t = text(&mut doc, p, "aaaa");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    // Explicit float:none / clear:none behave exactly like the initial value.
    let mut fs = block_style();
    fs.float = Float::None;
    fs.clear = Clear::None;
    fs.width = SizeValue::Px(40.0);
    fs.height = SizeValue::Px(50.0);
    st.insert(f, fs);

    let res = run(&doc, r, &st, 100.0);
    // A non-floating block child is laid out in normal flow with its
    // specified 40px width and pushes the following text below it (the text
    // lives in an anonymous block sibling, hence the text-node fragment).
    approx(find(&res, f).border_box.x, 0.0);
    approx(find(&res, f).border_box.width, 40.0);
    approx(find(&res, f).border_box.height, 50.0);
    let frag = &find(&res, t).fragments[0];
    approx(frag.y, 50.0);
    approx(frag.x, 0.0);
}

#[test]
fn nested_clear_inside_containing_block() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let outer = add(&mut doc, "outer", r);
    let p = add(&mut doc, "p", outer);
    let f = add(&mut doc, "f", p);
    text(&mut doc, p, "a");
    let c = add(&mut doc, "c", outer);
    text(&mut doc, c, "cc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    let mut os = block_style();
    os.padding = EdgeF32 {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 10.0,
    };
    st.insert(outer, os);
    st.insert(p, para());
    st.insert(f, float_block(Float::Left, 40.0, 100.0));
    let mut cs = para();
    cs.clear = Clear::Left;
    st.insert(c, cs);

    let res = run(&doc, r, &st, 200.0);
    let cb = find(&res, c);
    // The float bottom is 100px below the content top (which is at y=0).
    approx(cb.border_box.y, 100.0);
    approx(cb.border_box.x, 10.0); // inside the 10px padding
}

#[test]
fn multiple_floats_clear_then_following_text_wraps() {
    let mut doc = Document::new();
    let r = add_to_root(&mut doc, "r");
    let p = add(&mut doc, "p", r);
    let f1 = add(&mut doc, "f1", p);
    let f2 = add(&mut doc, "f2", p);
    text(&mut doc, p, "aaaa bbbb cccc");

    let mut st = StyleMap::new();
    st.insert(r, block_style());
    st.insert(p, para());
    st.insert(f1, float_block(Float::Left, 30.0, 50.0));
    st.insert(f2, float_block(Float::Left, 30.0, 50.0));

    let res = run(&doc, r, &st, 100.0);
    // Two 30px floats occupy x=[0,60); usable width = 40px -> one 32px word
    // per line, starting at x=60 while the floats are present.
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 3);
    approx(pb.lines[0].x, 60.0);
    approx(pb.lines[1].x, 60.0);
    // Float bottom is 50px: line 3 (y=40) still overlaps, line at y=60 would
    // not. With three lines the last is y=40, so all three start at x=60.
    approx(pb.lines[2].x, 60.0);
    approx(find(&res, f1).border_box.x, 0.0);
    approx(find(&res, f2).border_box.x, 30.0);
}
