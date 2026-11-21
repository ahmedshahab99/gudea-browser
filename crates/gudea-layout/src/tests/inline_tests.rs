//! Inline formatting tests: line breaking, white-space, text-align,
//! multi-line heights, inline-block shrink-to-fit. Epsilon 1e-3.

use gudea_dom::Document;
use gudea_engine::style::{TextAlign, WhiteSpaceMode};

use super::{approx, block_style, find, run};
use crate::StyleMap;

#[test]
fn line_breaking_at_viewport_width() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("aaaa bb");
    doc.append_child(p, t).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);

    // 8 px per char: "aaaa"=32, " "=8, "bb"=16. 32+8+16 = 56 > 48 => wrap.
    let res = run(&doc, r, &styles, 48.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 2);
    approx(pb.lines[0].width, 32.0);
    approx(pb.lines[1].width, 16.0);
    approx(pb.lines[0].x, 0.0);
    approx(pb.lines[1].y, 20.0);
    approx(pb.content_box.height, 40.0);
    assert_eq!(pb.lines[0].fragments[0].text, "aaaa");
    assert_eq!(pb.lines[1].fragments[0].text, "bb");
}

#[test]
fn multiline_text_height_is_n_times_line_height() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("aa bb cc");
    doc.append_child(p, t).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);

    // 24 px fits one 16 px word per line: 3 lines.
    let res = run(&doc, r, &styles, 24.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 3);
    approx(pb.content_box.height, 60.0);
    approx(pb.lines[2].y, 40.0);
}

#[test]
fn white_space_pre_breaks_only_at_newlines() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let q = doc.create_element("q");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(r, q).unwrap();
    let t1 = doc.create_text("ab\ncd");
    doc.append_child(p, t1).unwrap();
    let t2 = doc.create_text("a  b");
    doc.append_child(q, t2).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    ps.white_space = WhiteSpaceMode::Pre;
    styles.insert(p, ps);
    styles.insert(q, ps);

    let res = run(&doc, r, &styles, 200.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 2);
    assert_eq!(pb.lines[0].fragments[0].text, "ab");
    assert_eq!(pb.lines[1].fragments[0].text, "cd");
    approx(pb.lines[1].y, 20.0);
    approx(pb.content_box.height, 40.0);
    // Pre preserves interior whitespace and does not wrap.
    let qb = find(&res, q);
    assert_eq!(qb.lines.len(), 1);
    approx(qb.lines[0].width, 32.0); // "a  b" = 4 chars
}

#[test]
fn white_space_nowrap_never_wraps() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("aaaa bb");
    doc.append_child(p, t).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    ps.white_space = WhiteSpaceMode::Nowrap;
    styles.insert(p, ps);

    let res = run(&doc, r, &styles, 48.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 1);
    approx(pb.lines[0].width, 56.0);
    approx(pb.content_box.height, 20.0);
}

#[test]
fn text_align_center_and_right() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let center = doc.create_element("center");
    let right = doc.create_element("right");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, center).unwrap();
    doc.append_child(r, right).unwrap();
    doc.append_text(center, "ab").unwrap();
    doc.append_text(right, "ab").unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.line_height = 20.0;
    cs.text_align = TextAlign::Center;
    styles.insert(center, cs);
    let mut rs = block_style();
    rs.line_height = 20.0;
    rs.text_align = TextAlign::Right;
    styles.insert(right, rs);

    // Viewport 100: "ab" is 16 wide => center x = 42, right x = 84.
    let res = run(&doc, r, &styles, 100.0);
    let cb = find(&res, center);
    approx(cb.lines[0].x, 42.0);
    approx(cb.lines[0].fragments[0].x, 42.0);
    approx(find(&res, right).lines[0].x, 84.0);
}

#[test]
fn inline_block_shrink_to_fit() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("a");
    doc.append_child(p, t).unwrap();
    let ib = doc.create_element("ib");
    doc.append_child(p, ib).unwrap();
    doc.append_text(ib, "abcd").unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);
    let mut ibs = block_style();
    ibs.display = gudea_engine::style::DisplayMode::InlineBlock;
    styles.insert(ib, ibs);

    let res = run(&doc, r, &styles, 200.0);
    let ibb = find(&res, ib);
    // shrink-to-fit: max-content of "abcd" = 32 px.
    approx(ibb.border_box.width, 32.0);
    // Inline position: after the 8 px "a" run.
    approx(ibb.border_box.x, 8.0);
    assert_eq!(find(&res, p).lines.len(), 1);
}

#[test]
fn wrapped_line_drops_leading_whitespace() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("aaaa    bb");
    doc.append_child(p, t).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);

    let res = run(&doc, r, &styles, 48.0);
    let pb = find(&res, p);
    assert_eq!(pb.lines.len(), 2);
    // Collapsed whitespace: single space; dropped at the wrap point.
    approx(pb.lines[0].width, 32.0);
    approx(pb.lines[1].width, 16.0);
}

#[test]
fn text_run_split_across_lines() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    let t = doc.create_text("aaaa bb");
    doc.append_child(p, t).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ps = block_style();
    ps.line_height = 20.0;
    styles.insert(p, ps);

    let res = run(&doc, r, &styles, 48.0);
    let tb = find(&res, t);
    // The single text node produced one fragment per line.
    assert_eq!(tb.fragments.len(), 2);
    approx(tb.fragments[0].width, 32.0);
    approx(tb.fragments[1].width, 16.0);
    approx(tb.border_box.height, 40.0);
}
