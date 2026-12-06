//! Deterministic hit-test geometry over hand-built box trees.

use gudea_dom::NodeId;
use gudea_engine::style::ComputedStyle;

use crate::{hit_test, BoxKind, LayoutBox, Rect, TextFragment};

fn boxed(kind: BoxKind, node: Option<u32>, x: f32, y: f32, w: f32, h: f32) -> LayoutBox {
    let mut b = LayoutBox::new(kind, ComputedStyle::default(), node.map(NodeId::from_index));
    let r = Rect::new(x, y, w, h);
    b.border_box = r;
    b.padding_box = r;
    b.content_box = r;
    b
}

fn fragment(x: f32, y: f32, w: f32, h: f32) -> TextFragment {
    TextFragment {
        x,
        y,
        width: w,
        height: h,
        font_size: 16.0,
        text: String::new(),
        node: None,
    }
}

fn ids(path: &crate::HitPath<'_>) -> Vec<usize> {
    path.boxes
        .iter()
        .filter_map(|b| b.node.map(|n| n.index()))
        .collect()
}

#[test]
fn nested_hit_returns_root_to_deepest_path() {
    let mut leaf = boxed(BoxKind::Text, Some(3), 10.0, 10.0, 20.0, 10.0);
    leaf.fragments = vec![fragment(10.0, 10.0, 20.0, 10.0)];
    let mut mid = boxed(BoxKind::Inline, Some(2), 5.0, 5.0, 40.0, 20.0);
    mid.children = vec![leaf];
    let mut root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 100.0, 100.0);
    root.children = vec![mid];

    let path = hit_test(&root, 15.0, 15.0).expect("hit");
    assert_eq!(ids(&path), vec![1, 2, 3]);
    assert_eq!(path.deepest().node, Some(NodeId::from_index(3)));
    assert_eq!(path.nodes_rev().next(), Some(NodeId::from_index(3)));
}

#[test]
fn later_sibling_wins_overlap() {
    let mut root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 100.0, 100.0);
    root.children = vec![
        boxed(BoxKind::Block, Some(2), 0.0, 0.0, 50.0, 50.0),
        boxed(BoxKind::Block, Some(3), 25.0, 25.0, 50.0, 50.0),
    ];
    let path = hit_test(&root, 30.0, 30.0).expect("hit");
    assert_eq!(ids(&path), vec![1, 3]);
}

#[test]
fn right_and_bottom_edges_are_exclusive() {
    let root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 50.0, 50.0);
    assert!(hit_test(&root, 50.0, 25.0).is_none());
    assert!(hit_test(&root, 25.0, 50.0).is_none());
    assert!(hit_test(&root, 49.9, 49.9).is_some());
}

#[test]
fn ancestor_clip_excludes_descendant_but_not_sibling_beneath() {
    let mut clipped_child = boxed(BoxKind::Block, Some(3), 40.0, 40.0, 40.0, 40.0);
    clipped_child.clip_rect = Some(Rect::new(0.0, 0.0, 50.0, 50.0));
    let mut root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 100.0, 100.0);
    root.children = vec![
        boxed(BoxKind::Block, Some(2), 40.0, 40.0, 40.0, 40.0),
        clipped_child,
    ];
    // (60,60) is inside clipped_child's border box but outside its clip and
    // outside sibling 2 (40..80? sibling spans 40..80 so it does contain it)
    let path = hit_test(&root, 70.0, 45.0).expect("hit sibling beneath");
    assert_eq!(ids(&path), vec![1, 2]);
}

#[test]
fn inline_fragment_gap_misses_union_border_box() {
    let mut text = boxed(BoxKind::Text, Some(2), 0.0, 0.0, 100.0, 40.0);
    text.fragments = vec![
        fragment(0.0, 0.0, 20.0, 10.0),
        fragment(0.0, 20.0, 20.0, 10.0),
    ];
    let mut root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 100.0, 100.0);
    root.children = vec![text];

    assert!(hit_test(&root, 10.0, 5.0).is_some());
    let gap = hit_test(&root, 10.0, 15.0).expect("root still hits");
    assert_eq!(ids(&gap), vec![1]);
}

#[test]
fn anonymous_deepest_box_still_yields_ancestor_node() {
    let anon = boxed(BoxKind::Inline, None, 10.0, 10.0, 20.0, 20.0);
    let mut root = boxed(BoxKind::Block, Some(7), 0.0, 0.0, 100.0, 100.0);
    root.children = vec![anon];

    let path = hit_test(&root, 15.0, 15.0).expect("hit");
    assert_eq!(path.deepest().node, None);
    assert_eq!(
        path.nodes_rev().collect::<Vec<_>>(),
        vec![NodeId::from_index(7)]
    );
}

#[test]
fn zero_size_and_invalid_points_never_hit() {
    let root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 0.0, 50.0);
    assert!(hit_test(&root, 0.0, 10.0).is_none());
    let root = boxed(BoxKind::Block, Some(1), 0.0, 0.0, 100.0, 100.0);
    assert!(hit_test(&root, f32::NAN, 10.0).is_none());
    assert!(hit_test(&root, -1.0, 10.0).is_none());
    assert!(hit_test(&root, 10.0, f32::INFINITY).is_none());
}
