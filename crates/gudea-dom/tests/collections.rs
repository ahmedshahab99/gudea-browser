//! Integration tests for the non-live element-collection queries.

use gudea_dom::{Document, NodeId};

fn fixture() -> (Document, NodeId, NodeId, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = doc.create_element("HTML");
    let div = doc.create_element("div");
    let span = doc.create_element("span");
    let input = doc.create_element("input");
    doc.append_child(root, html).unwrap();
    doc.append_child(html, div).unwrap();
    doc.append_child(div, span).unwrap();
    doc.append_child(div, input).unwrap();
    doc.set_attribute(div, "class", "alpha beta").unwrap();
    doc.set_attribute(span, "class", "beta").unwrap();
    doc.set_attribute(input, "name", "q").unwrap();
    (doc, root, html, div, input)
}

#[test]
fn get_elements_by_tag_name_returns_document_order() {
    let (doc, _root, html, div, _input) = fixture();
    assert_eq!(doc.get_elements_by_tag_name("html"), vec![html]);
    assert_eq!(doc.get_elements_by_tag_name("div"), vec![div]);
    // ASCII case-insensitive matching.
    assert_eq!(doc.get_elements_by_tag_name("SPAN").len(), 1);
}

#[test]
fn tag_name_all_selector_matches_every_element() {
    let (doc, _root, _html, _div, _input) = fixture();
    let all = doc.get_elements_by_tag_name("*");
    assert_eq!(all.len(), 4);
    // Document node (#0) is not an element.
    assert_eq!(all[0].index(), 1);
}

#[test]
fn get_elements_by_class_name_requires_all_tokens() {
    let (doc, _root, _html, div, _input) = fixture();
    assert_eq!(doc.get_elements_by_class_name("alpha"), vec![div]);
    assert_eq!(doc.get_elements_by_class_name("beta").len(), 2);
    assert_eq!(doc.get_elements_by_class_name("alpha beta"), vec![div]);
    assert!(doc.get_elements_by_class_name("alpha gamma").is_empty());
    assert!(doc.get_elements_by_class_name("").is_empty());
}

#[test]
fn get_elements_by_name_is_exact() {
    let (doc, _root, _html, _div, input) = fixture();
    assert_eq!(doc.get_elements_by_name("q"), vec![input]);
    assert!(doc.get_elements_by_name("Q").is_empty());
    assert!(doc.get_elements_by_name("missing").is_empty());
}

#[test]
fn queries_reflect_mutations_on_the_next_call() {
    let (mut doc, root, _html, div, _input) = fixture();
    assert_eq!(doc.get_elements_by_tag_name("p").len(), 0);
    let p = doc.create_element("p");
    doc.append_child(div, p).unwrap();
    assert_eq!(doc.get_elements_by_tag_name("p"), vec![p]);
    assert_eq!(doc.get_elements_by_class_name("alpha").len(), 1);

    doc.set_attribute(p, "class", "fresh").unwrap();
    assert_eq!(doc.get_elements_by_class_name("fresh"), vec![p]);
    doc.set_attribute(p, "name", "field").unwrap();
    assert_eq!(doc.get_elements_by_name("field"), vec![p]);

    doc.remove_child(div, p).unwrap();
    assert!(doc.get_elements_by_tag_name("p").is_empty());
    // The node still exists in the arena but is no longer in the document.
    assert!(doc.contains(p));
    assert_eq!(doc.parent(p), None);
    assert_eq!(root, doc.root());
}

#[test]
fn detached_and_non_element_nodes_are_excluded() {
    let mut doc = Document::new();
    let root = doc.root();
    let detached = doc.create_element("article");
    doc.set_attribute(detached, "class", "lonely").unwrap();
    doc.set_attribute(detached, "name", "ghost").unwrap();
    // Never appended: no query sees it.
    assert!(doc.get_elements_by_tag_name("article").is_empty());
    assert!(doc.get_elements_by_class_name("lonely").is_empty());
    assert!(doc.get_elements_by_name("ghost").is_empty());

    let attached = doc.create_element("article");
    doc.append_child(root, attached).unwrap();
    assert_eq!(doc.get_elements_by_tag_name("article"), vec![attached]);
}

#[test]
fn queries_ignore_text_comments_and_doctype() {
    let mut doc = Document::new();
    let root = doc.root();
    let text = doc.create_text("div");
    let comment = doc.create_comment("div");
    let doctype = doc.create_doctype("div", "", "");
    doc.append_child(root, text).unwrap();
    doc.append_child(root, comment).unwrap();
    doc.append_child(root, doctype).unwrap();
    assert!(doc.get_elements_by_tag_name("div").is_empty());
    assert!(doc.get_elements_by_class_name("div").is_empty());
    assert!(doc.get_elements_by_name("div").is_empty());
}
