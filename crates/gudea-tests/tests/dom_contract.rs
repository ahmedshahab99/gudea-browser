//! Engine-facing DOM contract tests.
//!
//! Other crates (css, browser) rely on these `gudea-dom` behaviors; the tests
//! cover both hand-built trees and trees produced by `gudea_html::parse`, so
//! the contract is checked where the engine actually consumes it.

use gudea_dom::{Document, DomError, NodeData, NodeId};
use gudea_html::parse;

// ---- helpers ---------------------------------------------------------------

fn element_children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .iter()
        .copied()
        .filter(|&id| doc.data(id).is_some_and(NodeData::is_element))
        .collect()
}

fn find_tag(doc: &Document, root: NodeId, tag: &str) -> Option<NodeId> {
    doc.walk(root).find(|&id| doc.tag_name(id) == Some(tag))
}

// ---- append_text merging ---------------------------------------------------

#[test]
fn append_text_merges_adjacent_text_nodes() {
    let mut doc = Document::new();
    let el = doc.create_element("p");
    doc.append_child(doc.root(), el).unwrap();
    doc.append_text(el, "Hello ").unwrap();
    doc.append_text(el, "").unwrap(); // empty input: no node created
    doc.append_text(el, "world").unwrap();
    assert_eq!(doc.child_count(el), 1, "adjacent text must merge");
    assert_eq!(doc.text_content(el), "Hello world");
}

#[test]
fn append_text_does_not_merge_across_other_nodes() {
    let mut doc = Document::new();
    let el = doc.create_element("p");
    doc.append_child(doc.root(), el).unwrap();
    doc.append_text(el, "a").unwrap();
    let span = doc.create_element("span");
    doc.append_child(el, span).unwrap();
    doc.append_text(el, "b").unwrap();
    assert_eq!(doc.child_count(el), 3, "text, span, text");
    assert_eq!(doc.text_content(el), "ab");
}

#[test]
fn append_text_merges_into_parsed_trees() {
    let mut result = parse("<p>a");
    let doc = &mut result.document;
    let p = find_tag(doc, doc.root(), "p").expect("parsed <p>");
    doc.append_text(p, "b").unwrap();
    assert_eq!(doc.child_count(p), 1, "parsed text must merge too");
    assert_eq!(doc.text_content(p), "ab");
}

// ---- case-insensitive attributes -------------------------------------------

#[test]
fn attribute_access_is_ascii_case_insensitive() {
    let mut doc = Document::new();
    let el = doc.create_element("input");
    doc.append_child(doc.root(), el).unwrap();
    doc.set_attribute(el, "Type", "text").unwrap();
    assert_eq!(doc.attribute(el, "type"), Some("text"));
    assert_eq!(doc.attribute(el, "TYPE"), Some("text"));
    assert_eq!(doc.attribute(el, "tYpE"), Some("text"));
    // Setting under a different case replaces, never duplicates.
    doc.set_attribute(el, "TYPE", "password").unwrap();
    assert_eq!(doc.attributes(el).len(), 1);
    assert_eq!(doc.attribute(el, "type"), Some("password"));
    // Removal matches case-insensitively too.
    doc.remove_attribute(el, "TyPe").unwrap();
    assert_eq!(doc.attribute(el, "type"), None);
}

#[test]
fn parsed_attributes_and_tag_names_are_lowercase() {
    let result = parse("<DIV CLASS=\"x\" ID=\"y\">t</DIV>");
    let doc = &result.document;
    let div = find_tag(doc, doc.root(), "div").expect("parsed <div>");
    assert_eq!(doc.tag_name(div), Some("div"));
    assert_eq!(doc.attribute(div, "class"), Some("x"));
    assert_eq!(doc.attribute(div, "CLASS"), Some("x"));
    assert_eq!(doc.attribute(div, "Id"), Some("y"));
    assert_eq!(doc.text_content(div), "t");
}

// ---- text_content and comments ---------------------------------------------

#[test]
fn text_content_excludes_comments_under_elements() {
    let mut doc = Document::new();
    let el = doc.create_element("div");
    doc.append_child(doc.root(), el).unwrap();
    doc.append_text(el, "a").unwrap();
    let comment = doc.create_comment("hidden");
    doc.append_child(el, comment).unwrap();
    doc.append_text(el, "b").unwrap();
    assert_eq!(doc.text_content(el), "ab");
    // A comment queried directly yields its own data.
    assert_eq!(doc.text_content(comment), "hidden");
}

#[test]
fn text_content_of_parsed_elements_excludes_comments() {
    let result = parse("<div>a<!-- hidden -->b</div>");
    let doc = &result.document;
    let div = find_tag(doc, doc.root(), "div").expect("parsed <div>");
    assert_eq!(doc.text_content(div), "ab");
    let comments: Vec<String> = doc
        .children(div)
        .iter()
        .filter_map(|&id| match doc.data(id) {
            Some(NodeData::Comment(text)) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(comments, [" hidden "]);
}

// ---- preorder walk ---------------------------------------------------------

#[test]
fn walk_visits_the_tree_in_preorder() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    let t = doc.create_text("x");
    doc.append_child(root, a).unwrap();
    doc.append_child(a, b).unwrap();
    doc.append_child(b, t).unwrap();
    let c = doc.create_element("c");
    doc.append_child(root, c).unwrap();

    let visited: Vec<NodeId> = doc.walk(root).collect();
    assert_eq!(visited, vec![root, a, b, t, c]);
    // Walking a subtree starts at its root.
    assert_eq!(doc.walk(a).collect::<Vec<_>>(), vec![a, b, t]);
}

#[test]
fn walk_of_parsed_tree_is_preorder_and_starts_at_root() {
    let result = parse("<div><p>x</p></div>");
    let doc = &result.document;
    let root = doc.root();
    let order: Vec<String> = doc
        .walk(root)
        .map(|id| match doc.data(id) {
            Some(NodeData::Element { tag_name, .. }) => tag_name.clone(),
            Some(NodeData::Text(t)) => format!("text({t})"),
            Some(NodeData::Document) => "#document".to_string(),
            Some(NodeData::Comment(c)) => format!("comment({c})"),
            Some(NodeData::Doctype { name, .. }) => format!("doctype({name})"),
            Some(NodeData::DocumentFragment) => "#fragment".to_string(),
            None => panic!("walk yielded an unknown node"),
        })
        .collect();
    // Creating the body implies an empty <head> first (real browsers always
    // emit <head></head> before the body — verified against Edge).
    assert_eq!(
        order,
        ["#document", "html", "head", "body", "div", "p", "text(x)"]
    );
}

// ---- cycle rejection -------------------------------------------------------

#[test]
fn cycle_rejection_keeps_the_tree_unchanged() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let b = doc.create_element("b");
    doc.append_child(root, a).unwrap();
    doc.append_child(a, b).unwrap();

    assert!(matches!(
        doc.append_child(a, a),
        Err(DomError::WouldCreateCycle { .. })
    ));
    assert!(matches!(
        doc.append_child(b, a),
        Err(DomError::WouldCreateCycle { .. })
    ));
    assert!(matches!(
        doc.append_child(b, root),
        Err(DomError::WouldCreateCycle { .. })
    ));
    // The failed operations must not have moved anything.
    assert_eq!(doc.children(root), &[a]);
    assert_eq!(doc.children(a), &[b]);
    assert_eq!(doc.children(b), &[] as &[NodeId]);
}

#[test]
fn cycle_rejection_on_parsed_trees() {
    let mut result = parse("<div><p>x</p></div>");
    let doc = &mut result.document;
    let div = find_tag(doc, doc.root(), "div").expect("parsed <div>");
    let p = find_tag(doc, doc.root(), "p").expect("parsed <p>");
    assert!(matches!(
        doc.append_child(p, div),
        Err(DomError::WouldCreateCycle { .. })
    ));
    assert!(matches!(
        doc.append_child(div, div),
        Err(DomError::WouldCreateCycle { .. })
    ));
    // p keeps its text child; div keeps p.
    assert_eq!(doc.text_content(p), "x");
    assert_eq!(element_children(doc, div), vec![p]);
}
