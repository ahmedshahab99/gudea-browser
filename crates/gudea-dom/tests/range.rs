//! Integration tests for DOM ranges: boundary points, normalization, common
//! ancestors, cloneContents-style id lists, and safe arena deletion.

use core::cmp::Ordering;

use gudea_dom::{
    compare_boundary_points, BoundaryPoint, Document, DomError, MutationObserverOptions,
    MutationRecordType, NodeId, Range,
};

struct Tree {
    doc: Document,
    root: NodeId,
    h1: NodeId,
    p: NodeId,
    t1: NodeId,
    b: NodeId,
    t2: NodeId,
    t3: NodeId,
    div: NodeId,
}

/// root -> [h1, p -> [t1 "Hello ", b -> [t2 "world"], t3 "!"], div]
fn tree() -> Tree {
    let mut doc = Document::new();
    let root = doc.root();
    let h1 = doc.create_element("h1");
    let p = doc.create_element("p");
    let t1 = doc.create_text("Hello ");
    let b = doc.create_element("b");
    let t2 = doc.create_text("world");
    let t3 = doc.create_text("!");
    let div = doc.create_element("div");
    doc.append_child(root, h1).unwrap();
    doc.append_child(root, p).unwrap();
    doc.append_child(p, t1).unwrap();
    doc.append_child(p, b).unwrap();
    doc.append_child(b, t2).unwrap();
    doc.append_child(p, t3).unwrap();
    doc.append_child(root, div).unwrap();
    Tree {
        doc,
        root,
        h1,
        p,
        t1,
        b,
        t2,
        t3,
        div,
    }
}

#[test]
fn collapsed_range_and_set_end() {
    let t = tree();
    let r = Range::collapsed(&t.doc, t.root, 1).unwrap();
    assert!(r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.root,
            offset: 1
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.root,
            offset: 1
        }
    );

    let mut r = r;
    r.set_end(&t.doc, t.root, 3).unwrap();
    assert!(!r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.root,
            offset: 1
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.root,
            offset: 3
        }
    );
}

#[test]
fn set_start_after_end_collapses_to_start() {
    let t = tree();
    let mut r = Range::new(&t.doc, t.p, 1, t.p, 2).unwrap();
    assert!(!r.is_collapsed());
    r.set_start(&t.doc, t.p, 3).unwrap();
    assert!(r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 3
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 3
        }
    );
}

#[test]
fn set_end_before_start_collapses_to_end() {
    let t = tree();
    let mut r = Range::new(&t.doc, t.p, 1, t.p, 2).unwrap();
    r.set_end(&t.doc, t.p, 0).unwrap();
    assert!(r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 0
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 0
        }
    );
}

#[test]
fn new_normalizes_reversed_boundaries() {
    let t = tree();
    let r = Range::new(&t.doc, t.p, 2, t.p, 1).unwrap();
    assert!(r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 2
        }
    );
}

#[test]
fn offsets_and_nodes_are_validated() {
    let t = tree();
    // root has 3 children, so offset 4 is invalid.
    assert_eq!(
        Range::new(&t.doc, t.root, 4, t.root, 1),
        Err(DomError::InvalidOffset {
            node: t.root,
            offset: 4,
            max: 3,
        })
    );
    // Text offsets count characters: "Hello " has 6.
    assert_eq!(
        Range::new(&t.doc, t.t1, 7, t.t1, 8),
        Err(DomError::InvalidOffset {
            node: t.t1,
            offset: 7,
            max: 6,
        })
    );
    let ghost = NodeId::from_index(999);
    assert_eq!(
        Range::new(&t.doc, ghost, 0, t.root, 1),
        Err(DomError::UnknownNode(ghost))
    );
    // Boundary offset equal to child count is valid.
    assert!(Range::new(&t.doc, t.root, 3, t.root, 3).is_ok());
}

#[test]
fn common_ancestor_of_siblings_and_descendants() {
    let t = tree();
    let a = Range::new(&t.doc, t.t1, 0, t.t2, 0).unwrap();
    assert_eq!(a.common_ancestor(&t.doc), Some(t.p));
    let b = Range::new(&t.doc, t.t1, 0, t.t3, 0).unwrap();
    assert_eq!(b.common_ancestor(&t.doc), Some(t.p));
    let c = Range::new(&t.doc, t.t1, 0, t.div, 0).unwrap();
    assert_eq!(c.common_ancestor(&t.doc), Some(t.root));
    let d = Range::new(&t.doc, t.h1, 0, t.h1, 0).unwrap();
    assert_eq!(d.common_ancestor(&t.doc), Some(t.h1));
}

#[test]
fn common_ancestor_is_none_for_detached_trees() {
    let mut doc = Document::new();
    let d1 = doc.create_element("d1");
    let c1 = doc.create_element("c1");
    let d2 = doc.create_element("d2");
    let c2 = doc.create_element("c2");
    doc.append_child(d1, c1).unwrap();
    doc.append_child(d2, c2).unwrap();
    let r = Range::new(&doc, c1, 0, c2, 0).unwrap();
    assert_eq!(r.common_ancestor(&doc), None);
    assert!(r.clone_contents(&doc).is_empty());
}

#[test]
fn compare_boundary_points_orders_containers_and_text() {
    let t = tree();
    let p = |node, offset| BoundaryPoint { node, offset };
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.root, 0), p(t.root, 1)),
        Ordering::Less
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.h1, 0), p(t.p, 0)),
        Ordering::Less
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.p, 0), p(t.t1, 0)),
        Ordering::Equal
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.p, 1), p(t.t2, 0)),
        Ordering::Equal
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.p, 2), p(t.t2, 0)),
        Ordering::Greater
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.t1, 6), p(t.b, 0)),
        Ordering::Less
    );
    assert_eq!(
        compare_boundary_points(&t.doc, p(t.t1, 6), p(t.p, 1)),
        Ordering::Less
    );
}

#[test]
fn clone_contents_returns_fully_contained_nodes_in_document_order() {
    let t = tree();
    let r = Range::new(&t.doc, t.p, 1, t.p, 3).unwrap();
    assert_eq!(r.clone_contents(&t.doc), vec![t.b, t.t2, t.t3]);
}

#[test]
fn clone_contents_includes_partially_covered_text_ids() {
    let t = tree();
    let r = Range::new(&t.doc, t.t1, 3, t.t2, 2).unwrap();
    assert_eq!(r.clone_contents(&t.doc), vec![t.t1, t.t2]);
}

#[test]
fn clone_contents_is_empty_when_collapsed() {
    let t = tree();
    let r = Range::collapsed(&t.doc, t.t1, 2).unwrap();
    assert!(r.clone_contents(&t.doc).is_empty());
}

#[test]
fn delete_contents_removes_maximal_contained_nodes() {
    let mut t = tree();
    let r = Range::new(&t.doc, t.p, 1, t.p, 3).unwrap();
    r.delete_contents(&mut t.doc).unwrap();
    assert_eq!(t.doc.children(t.p), &[t.t1]);
    assert_eq!(t.doc.text_content(t.p), "Hello ");
    assert_eq!(t.doc.serialize(t.p), "<p>Hello </p>");
    // Detached nodes remain in the arena but are out of the tree.
    assert!(t.doc.contains(t.b));
    assert_eq!(t.doc.parent(t.b), None);
}

#[test]
fn delete_contents_trims_partially_covered_text() {
    let mut t = tree();
    let r = Range::new(&t.doc, t.t1, 3, t.t1, 6).unwrap();
    r.delete_contents(&mut t.doc).unwrap();
    assert_eq!(t.doc.text_data(t.t1), Some("Hel"));
    assert_eq!(t.doc.serialize(t.p), "<p>Hel<b>world</b>!</p>");

    // Removing an entire text node detaches it.
    let whole = Range::new(&t.doc, t.t3, 0, t.t3, 1).unwrap();
    whole.delete_contents(&mut t.doc).unwrap();
    assert_eq!(t.doc.parent(t.t3), None);
    assert_eq!(t.doc.serialize(t.p), "<p>Hel<b>world</b></p>");
}

#[test]
fn delete_contents_across_boundaries_trims_both_text_nodes() {
    let mut t = tree();
    // From inside "Hello " to inside "world": first text trimmed at the
    // front and last text trimmed at the back; `<b>` stays (partially covered).
    let r = Range::new(&t.doc, t.t1, 3, t.t2, 2).unwrap();
    r.delete_contents(&mut t.doc).unwrap();
    assert_eq!(t.doc.text_data(t.t1), Some("Hel"));
    assert_eq!(t.doc.text_data(t.t2), Some("rld"));
    // `<b>` is only partially covered, so the element itself stays; `t3`
    // lies outside the range entirely.
    assert_eq!(t.doc.parent(t.b), Some(t.p));
    assert_eq!(t.doc.parent(t.t3), Some(t.p));
    assert_eq!(t.doc.serialize(t.p), "<p>Hel<b>rld</b>!</p>");
}

#[test]
fn delete_contents_is_a_no_op_when_collapsed() {
    let mut t = tree();
    let before = t.doc.serialize(t.root);
    let r = Range::collapsed(&t.doc, t.p, 1).unwrap();
    r.delete_contents(&mut t.doc).unwrap();
    assert_eq!(t.doc.serialize(t.root), before);
}

#[test]
fn delete_contents_notifies_mutation_observers() {
    let mut t = tree();
    t.doc
        .observe(
            t.root,
            MutationObserverOptions::new().child_list().subtree(),
        )
        .unwrap();
    t.doc
        .observe(
            t.root,
            MutationObserverOptions::new()
                .character_data_old_value()
                .subtree(),
        )
        .unwrap();
    // Partially covers `t1` (characterData) and fully contains `<b>` and
    // `t3` (childList removals) in one deletion.
    let r = Range::new(&t.doc, t.t1, 3, t.p, 3).unwrap();
    r.delete_contents(&mut t.doc).unwrap();

    let records = t.doc.take_records();
    assert!(records
        .iter()
        .any(|rec| rec.record_type == MutationRecordType::CharacterData
            && rec.target == t.t1
            && rec.old_value.as_deref() == Some("Hello ")));
    assert!(records
        .iter()
        .any(|rec| rec.record_type == MutationRecordType::ChildList
            && rec.removed_nodes.contains(&t.b)));
}

#[test]
fn range_survives_document_mutation_as_a_value() {
    let mut t = tree();
    let r = Range::new(&t.doc, t.p, 1, t.p, 2).unwrap();
    // Mutating the document does not change the stored range value.
    let c = t.doc.create_element("c");
    t.doc.append_child(t.p, c).unwrap();
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 1
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 2
        }
    );
    // And a fresh range sees the new child.
    assert_eq!(t.doc.children(t.p).len(), 4);
}

#[test]
fn select_node_spans_the_parent_slot() {
    let t = tree();
    let mut r = Range::collapsed(&t.doc, t.root, 0).unwrap();
    r.select_node(&t.doc, t.b).unwrap();
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 1
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 2
        }
    );
    // The root has no parent: rejected, range unchanged.
    assert!(r.select_node(&t.doc, t.root).is_err());
}

#[test]
fn select_node_contents_covers_the_whole_node() {
    let t = tree();
    let mut r = Range::collapsed(&t.doc, t.root, 0).unwrap();
    r.select_node_contents(&t.doc, t.p).unwrap();
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.p,
            offset: 0
        }
    );
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 3
        }
    );
    // Text offsets are char counts, not byte counts.
    r.select_node_contents(&t.doc, t.t1).unwrap();
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.t1,
            offset: 6
        }
    );
}

#[test]
fn collapse_keeps_the_requested_edge() {
    let t = tree();
    let mut r = Range::new(&t.doc, t.root, 0, t.p, 3).unwrap();
    r.collapse(true);
    assert!(r.is_collapsed());
    assert_eq!(
        r.start(),
        BoundaryPoint {
            node: t.root,
            offset: 0
        }
    );

    let mut r = Range::new(&t.doc, t.root, 0, t.p, 3).unwrap();
    r.collapse(false);
    assert!(r.is_collapsed());
    assert_eq!(
        r.end(),
        BoundaryPoint {
            node: t.p,
            offset: 3
        }
    );
}

#[test]
fn select_node_then_clone_contents_matches_delete_result() {
    let t = tree();
    let mut r = Range::collapsed(&t.doc, t.root, 0).unwrap();
    r.select_node(&t.doc, t.b).unwrap();
    assert_eq!(r.clone_contents(&t.doc), vec![t.b, t.t2]);
}
