//! Tests for template contents: a `<template>` element's children live in a
//! detached document-fragment container owned by the element, not in the
//! element's own child list.

use gudea_dom::{Document, Namespace, NodeData};

#[test]
fn template_contents_is_created_lazily_and_stable() {
    let mut doc = Document::new();
    let template = doc.create_element("template");
    assert_eq!(doc.template_contents_of(template), None);
    let contents = doc.template_contents(template).expect("contents");
    assert!(matches!(
        doc.data(contents),
        Some(NodeData::DocumentFragment)
    ));
    // Second call returns the same fragment.
    assert_eq!(doc.template_contents(template), Some(contents));
    assert_eq!(doc.template_contents_of(template), Some(contents));
    // The fragment is detached: no parent.
    assert_eq!(doc.parent(contents), None);
}

#[test]
fn template_contents_holds_children_not_the_element() {
    let mut doc = Document::new();
    let template = doc.create_element("template");
    let contents = doc.template_contents(template).expect("contents");
    let p = doc.create_element("p");
    doc.append_child(contents, p).expect("append");
    assert_eq!(doc.child_count(template), 0);
    assert_eq!(doc.children(contents), &[p]);
}

#[test]
fn template_contents_is_none_for_non_templates() {
    let mut doc = Document::new();
    let div = doc.create_element("div");
    assert_eq!(doc.template_contents(div), None);
    let text = doc.create_text("x");
    assert_eq!(doc.template_contents(text), None);
}

#[test]
fn foreign_template_has_no_template_contents() {
    // Only HTML-namespace template elements have template contents.
    let mut doc = Document::new();
    let svg_template = doc.create_element_ns("template", Namespace::Svg);
    assert_eq!(doc.template_contents(svg_template), None);
}

#[test]
fn template_serializes_its_contents_not_its_children() {
    let mut doc = Document::new();
    let root = doc.root();
    let template = doc.create_element("template");
    doc.append_child(root, template).expect("append");
    let contents = doc.template_contents(template).expect("contents");
    let b = doc.create_element("b");
    doc.append_child(contents, b).expect("append");
    doc.append_text(b, "x").expect("text");
    assert_eq!(doc.serialize(root), "<template><b>x</b></template>");
}

#[test]
fn empty_template_serializes_as_empty_element() {
    let mut doc = Document::new();
    let root = doc.root();
    let template = doc.create_element("template");
    doc.append_child(root, template).expect("append");
    assert_eq!(doc.serialize(root), "<template></template>");
}

#[test]
fn fragment_container_serializes_its_children() {
    let mut doc = Document::new();
    let fragment = doc.create_document_fragment();
    let p = doc.create_element("p");
    doc.append_child(fragment, p).expect("append");
    doc.append_text(p, "hi").expect("text");
    assert_eq!(doc.serialize(fragment), "<p>hi</p>");
}
