//! Block formatting tests: width/height resolution, box-sizing, margins and
//! margin collapsing. All geometry asserted with epsilon 1e-3.

use gudea_dom::Document;
use gudea_engine::style::{BoxSizing, EdgeF32, EdgeSizes, SizeValue};

use super::{approx, block_style, find, run, run_sized};
use crate::StyleMap;

fn edges(top: f32, right: f32, bottom: f32, left: f32) -> EdgeF32 {
    EdgeF32 {
        top,
        right,
        bottom,
        left,
    }
}

#[test]
fn nested_block_widths() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let c = doc.create_element("c");
    let g = doc.create_element("g");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, c).unwrap();
    doc.append_child(c, g).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.padding = edges(5.0, 6.0, 7.0, 8.0);
    cs.border_width = edges(2.0, 2.0, 2.0, 2.0);
    styles.insert(c, cs);
    let mut gs = block_style();
    gs.width = SizeValue::Px(30.0);
    styles.insert(g, gs);

    let res = run(&doc, r, &styles, 200.0);
    // Root fills the viewport.
    approx(find(&res, r).content_box.width, 200.0);
    // Child: auto width fills minus padding (8+6) and borders (2+2).
    let cb = find(&res, c);
    approx(cb.border_box.width, 200.0);
    approx(cb.content_box.width, 182.0);
    approx(cb.content_box.x, 10.0);
    // Grandchild: explicit width inside the parent's content box.
    let gb = find(&res, g);
    approx(gb.content_box.x, 10.0);
    approx(gb.border_box.width, 30.0);
}

#[test]
fn auto_margins_center_and_absorb() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let centered = doc.create_element("centered");
    let absorbed = doc.create_element("absorbed");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, centered).unwrap();
    doc.append_child(r, absorbed).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.width = SizeValue::Px(100.0);
    cs.margin = edge_sizes_auto();
    styles.insert(centered, cs);
    let mut as_ = block_style();
    as_.width = SizeValue::Px(50.0);
    as_.margin.left = SizeValue::Px(10.0);
    as_.margin.right = SizeValue::Auto;
    styles.insert(absorbed, as_);

    let res = run(&doc, r, &styles, 200.0);
    // Both margins auto: centered.
    let cb = find(&res, centered);
    approx(cb.border_box.x, 50.0);
    approx(cb.border_box.width, 100.0);
    // One auto margin: it absorbs the remainder.
    let ab = find(&res, absorbed);
    approx(ab.border_box.x, 10.0);
    approx(ab.border_box.width, 50.0);
}

fn edge_sizes_auto() -> EdgeSizes {
    EdgeSizes {
        top: SizeValue::Px(0.0),
        right: SizeValue::Auto,
        bottom: SizeValue::Px(0.0),
        left: SizeValue::Auto,
    }
}

#[test]
fn padding_border_arithmetic_content_box() {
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
    cs.box_sizing = BoxSizing::ContentBox;
    cs.padding = edges(4.0, 10.0, 4.0, 10.0);
    cs.border_width = edges(3.0, 2.0, 3.0, 2.0);
    styles.insert(c, cs);

    let res = run(&doc, r, &styles, 200.0);
    let cb = find(&res, c);
    // content-box: width is the content width.
    approx(cb.content_box.width, 50.0);
    approx(cb.border_box.width, 74.0);
    approx(cb.padding_box.x, 2.0);
    approx(cb.content_box.x, 12.0);
    // Empty box height = padding + borders.
    approx(cb.border_box.height, 14.0);
}

#[test]
fn padding_border_arithmetic_border_box() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let c = doc.create_element("c");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, c).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.width = SizeValue::Px(74.0);
    cs.box_sizing = BoxSizing::BorderBox;
    cs.padding = edges(4.0, 10.0, 4.0, 10.0);
    cs.border_width = edges(3.0, 2.0, 3.0, 2.0);
    styles.insert(c, cs);

    let res = run(&doc, r, &styles, 200.0);
    let cb = find(&res, c);
    // border-box: 74 total, 24 of border+padding => 50 content.
    approx(cb.border_box.width, 74.0);
    approx(cb.content_box.width, 50.0);
    approx(cb.content_box.x, 12.0);
}

#[test]
fn margin_collapse_between_siblings() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    doc.append_child(root, r).unwrap();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    let c = doc.create_element("c");
    let d = doc.create_element("d");
    for id in [a, b, c, d] {
        doc.append_child(r, id).unwrap();
    }

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut as_ = block_style();
    as_.height = SizeValue::Px(20.0);
    as_.margin.bottom = SizeValue::Px(20.0);
    styles.insert(a, as_);
    let mut bs = block_style();
    bs.height = SizeValue::Px(10.0);
    bs.margin.top = SizeValue::Px(30.0);
    styles.insert(b, bs);
    let mut cs = block_style();
    cs.height = SizeValue::Px(20.0);
    cs.margin.bottom = SizeValue::Px(40.0);
    styles.insert(c, cs);
    let mut ds = block_style();
    ds.height = SizeValue::Px(10.0);
    ds.margin.top = SizeValue::Px(30.0);
    styles.insert(d, ds);

    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, a).border_box.y, 10.0);
    // gap = max(20, 30) = 30
    approx(find(&res, b).border_box.y, 60.0);
    approx(find(&res, c).border_box.y, 70.0);
    // gap = max(40, 30) = 40
    approx(find(&res, d).border_box.y, 130.0);
}

#[test]
fn margin_collapse_parent_first_child() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let g = doc.create_element("g");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, g).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut ps = block_style();
    ps.margin.top = SizeValue::Px(10.0);
    styles.insert(p, ps);
    let mut gs = block_style();
    gs.height = SizeValue::Px(20.0);
    gs.margin.top = SizeValue::Px(25.0);
    styles.insert(g, gs);

    let res = run(&doc, r, &styles, 200.0);
    // max(10, 25) = 25 collapses above the parent's border box.
    let pb = find(&res, p);
    approx(pb.border_box.y, 35.0);
    approx(pb.border_box.height, 20.0);
    // The child's border top coincides with the parent's.
    approx(find(&res, g).border_box.y, 35.0);
}

#[test]
fn no_margin_collapse_when_padding_between() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let g = doc.create_element("g");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, g).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut ps = block_style();
    ps.margin.top = SizeValue::Px(10.0);
    ps.padding.top = 5.0;
    styles.insert(p, ps);
    let mut gs = block_style();
    gs.height = SizeValue::Px(20.0);
    gs.margin.top = SizeValue::Px(25.0);
    styles.insert(g, gs);

    let res = run(&doc, r, &styles, 200.0);
    // Parent margin stays 10 (padding blocks the collapse).
    approx(find(&res, p).border_box.y, 20.0);
    // Child margin stays inside: 5 (padding) + 25 below the parent's top.
    approx(find(&res, g).border_box.y, 50.0);
}

#[test]
fn margin_collapse_parent_last_child() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let p = doc.create_element("p");
    let g = doc.create_element("g");
    let s = doc.create_element("s");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, p).unwrap();
    doc.append_child(p, g).unwrap();
    doc.append_child(r, s).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.padding.top = 10.0;
    styles.insert(r, rs);
    let mut ps = block_style();
    ps.margin.bottom = SizeValue::Px(10.0);
    styles.insert(p, ps);
    let mut gs = block_style();
    gs.height = SizeValue::Px(20.0);
    gs.margin.bottom = SizeValue::Px(30.0);
    styles.insert(g, gs);
    let mut ss = block_style();
    ss.height = SizeValue::Px(10.0);
    ss.margin.top = SizeValue::Px(5.0);
    styles.insert(s, ss);

    let res = run(&doc, r, &styles, 200.0);
    // The parent's height ends at the child's border box (margins escape).
    approx(find(&res, p).border_box.height, 20.0);
    // max(30, 5) = 30 between the parent's bottom and the sibling.
    approx(find(&res, s).border_box.y, 60.0);
}

#[test]
fn percentage_widths_and_margins() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let c = doc.create_element("c");
    let g = doc.create_element("g");
    let g2 = doc.create_element("g2");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, c).unwrap();
    doc.append_child(c, g).unwrap();
    doc.append_child(c, g2).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut cs = block_style();
    cs.width = SizeValue::Percent(50.0);
    styles.insert(c, cs);
    let mut gs = block_style();
    gs.width = SizeValue::Percent(50.0);
    styles.insert(g, gs);
    let mut g2s = block_style();
    g2s.width = SizeValue::Px(20.0);
    g2s.margin.left = SizeValue::Percent(10.0);
    styles.insert(g2, g2s);

    let res = run(&doc, r, &styles, 200.0);
    approx(find(&res, c).border_box.width, 100.0);
    approx(find(&res, g).border_box.width, 50.0);
    // Percentage margin against the containing block width (100 * 10%).
    approx(find(&res, g2).border_box.x, 10.0);
}

#[test]
fn height_resolution() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let c = doc.create_element("c");
    let d = doc.create_element("d");
    let e = doc.create_element("e");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, c).unwrap();
    doc.append_child(r, d).unwrap();
    doc.append_child(r, e).unwrap();

    let mut styles = StyleMap::new();
    let mut rs = block_style();
    rs.height = SizeValue::Px(200.0);
    styles.insert(r, rs);
    let mut cs = block_style();
    cs.width = SizeValue::Px(50.0);
    cs.height = SizeValue::Px(30.0);
    styles.insert(c, cs);
    let mut ds = block_style();
    ds.width = SizeValue::Px(50.0);
    ds.height = SizeValue::Px(30.0);
    ds.box_sizing = BoxSizing::BorderBox;
    ds.padding = edges(5.0, 0.0, 5.0, 0.0);
    styles.insert(d, ds);
    let mut es = block_style();
    es.width = SizeValue::Px(50.0);
    es.height = SizeValue::Percent(50.0);
    styles.insert(e, es);

    let res = run(&doc, r, &styles, 200.0);
    // Content-box height.
    approx(find(&res, c).border_box.height, 30.0);
    // Border-box height 30 with 10 of padding => content 20.
    let db = find(&res, d);
    approx(db.border_box.height, 30.0);
    approx(db.content_box.height, 20.0);
    // Percentage height against the parent's definite content height.
    approx(find(&res, e).border_box.height, 100.0);
}

#[test]
fn display_none_drops_subtree() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let hidden = doc.create_element("hidden");
    let shown = doc.create_element("shown");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, hidden).unwrap();
    doc.append_child(hidden, shown).unwrap();
    let text = doc.create_text("secret");
    doc.append_child(hidden, text).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut hs = block_style();
    hs.display = gudea_engine::style::DisplayMode::None;
    styles.insert(hidden, hs);
    styles.insert(shown, block_style());

    let res = run(&doc, r, &styles, 200.0);
    // The display:none subtree produces no boxes at all.
    assert!(res.root.find_by_node(hidden).is_none());
    assert!(res.root.find_by_node(shown).is_none());
    assert!(res.root.find_by_node(text).is_none());
}

#[test]
fn anonymous_block_boxes_wrap_stray_inline_content() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    doc.append_child(root, r).unwrap();
    let t1 = doc.create_text("x");
    doc.append_child(r, t1).unwrap();
    let c = doc.create_element("c");
    doc.append_child(r, c).unwrap();
    let t2 = doc.create_text("y");
    doc.append_child(r, t2).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    styles.insert(c, block_style());

    let res = run(&doc, r, &styles, 200.0);
    let rb = find(&res, r);
    assert_eq!(rb.children.len(), 3);
    assert_eq!(rb.children[0].kind, crate::BoxKind::AnonymousBlock);
    assert_eq!(rb.children[1].kind, crate::BoxKind::Block);
    assert_eq!(rb.children[2].kind, crate::BoxKind::AnonymousBlock);
}

#[test]
fn list_item_gets_marker_box() {
    use crate::{BoxKind, MARKER_TEXT};
    use gudea_engine::style::DisplayMode;

    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let li = doc.create_element("li");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, li).unwrap();
    let text = doc.create_text("item");
    doc.append_child(li, text).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut ls = block_style();
    ls.display = DisplayMode::ListItem;
    styles.insert(li, ls);

    let res = run(&doc, r, &styles, 200.0);
    let lb = find(&res, li);
    assert_eq!(lb.kind, BoxKind::ListItem);
    assert_eq!(lb.children[0].kind, BoxKind::Marker);
    assert_eq!(lb.children[0].text.as_deref(), Some(MARKER_TEXT));
}

#[test]
fn root_viewport_and_content_height() {
    let mut doc = Document::new();
    let root = doc.root();
    let r = doc.create_element("r");
    let g = doc.create_element("g");
    doc.append_child(root, r).unwrap();
    doc.append_child(r, g).unwrap();

    let mut styles = StyleMap::new();
    styles.insert(r, block_style());
    let mut gs = block_style();
    gs.height = SizeValue::Px(40.0);
    styles.insert(g, gs);

    let res = run_sized(&doc, r, &styles, 200.0, 300.0);
    approx(res.viewport.width, 200.0);
    approx(res.viewport.height, 300.0);
    approx(res.content_height, 40.0);
}
