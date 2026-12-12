//! Integration tests for WHATWG `<template>` tree construction.
//!
//! Template contents live in a separate document fragment owned by the
//! template element (`gudea_dom::Document::template_contents`), never in the
//! element's own child list. These tests assert that representation through
//! the public DOM API and check the insertion-mode rules: the "in template"
//! mode, table modes inside template contents, formatting markers,
//! foster parenting, nested templates, EOF recovery and the fragment
//! context.

use gudea_dom::{Document, Namespace, NodeData, NodeId};
use gudea_html::{parse, parse_fragment, FragmentContext};

fn find_tag(doc: &Document, tag: &str) -> NodeId {
    doc.walk(doc.root())
        .find(|&id| doc.tag_name(id) == Some(tag))
        .unwrap_or_else(|| panic!("a <{tag}> element"))
}

/// The serialized contents of the first template in `source`.
fn template_html(source: &str) -> String {
    let result = parse(source);
    let doc = &result.document;
    let template = find_tag(doc, "template");
    let contents = doc
        .template_contents_of(template)
        .expect("template contents fragment");
    doc.serialize(contents)
}

/// The serialized `body` of `source`.
fn body_html(source: &str) -> String {
    let result = parse(source);
    result
        .document
        .serialize(find_tag(&result.document, "body"))
}

#[test]
fn template_contents_are_a_separate_fragment() {
    let result = parse("<template><p>hi</p></template>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    // The element itself has no children; its contents live in the fragment.
    assert_eq!(doc.child_count(template), 0);
    let contents = doc.template_contents_of(template).expect("contents");
    assert!(matches!(
        doc.data(contents),
        Some(NodeData::DocumentFragment)
    ));
    // The fragment has no parent: it is detached from the tree.
    assert_eq!(doc.parent(contents), None);
    let kids = doc.children(contents);
    assert_eq!(kids.len(), 1);
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "hi");
}

#[test]
fn template_serializes_its_contents() {
    assert_eq!(
        template_html("<template><p>a</p><b>c</b></template>"),
        "<p>a</p><b>c</b>"
    );
    assert_eq!(
        body_html("<body><template><i>x</i></template></body>"),
        "<body><template><i>x</i></template></body>"
    );
}

#[test]
fn empty_template_has_an_empty_contents_fragment() {
    let result = parse("<template></template>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    // Opening a template materializes its contents fragment, which stays
    // empty when nothing is inside the template.
    let contents = doc.template_contents_of(template).expect("contents");
    assert_eq!(doc.child_count(contents), 0);
    assert_eq!(doc.serialize(contents), "");
}

#[test]
fn template_inside_template_is_nested() {
    // The inner template is a child of the outer template's contents.
    let result = parse("<template><template><b>x</b></template></template>");
    let doc = &result.document;
    let outer = find_tag(doc, "template");
    let outer_contents = doc.template_contents_of(outer).expect("outer contents");
    let inner = doc
        .children(outer_contents)
        .iter()
        .copied()
        .find(|&id| doc.tag_name(id) == Some("template"))
        .expect("inner template");
    let inner_contents = doc.template_contents_of(inner).expect("inner contents");
    assert_eq!(doc.serialize(inner_contents), "<b>x</b>");
    // The outer contents hold only the inner template element.
    assert_eq!(doc.children(outer_contents).len(), 1);
}

#[test]
fn template_in_table_is_foster_parented_but_contents_keep_table_modes() {
    // A <template> inside a table is foster-parented before the table, but
    // <tr> inside it still builds table structure inside the contents: the
    // "in template" rule switches to "in table body" and reprocesses, so the
    // row is inserted directly (no implied tbody).
    let result = parse("<table><template><tr><td>x</td></tr></template></table>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    let table = find_tag(doc, "table");
    // Foster parenting put the template before the table.
    let table_parent = doc.parent(table).expect("table parent");
    let siblings = doc.children(table_parent);
    let t_pos = siblings.iter().position(|&id| id == template).unwrap();
    let table_pos = siblings.iter().position(|&id| id == table).unwrap();
    assert!(t_pos < table_pos);
    // The contents hold a real tr/td structure.
    let contents = doc.template_contents_of(template).expect("contents");
    assert_eq!(doc.serialize(contents), "<tr><td>x</td></tr>");
}

#[test]
fn template_in_head_stays_in_head() {
    let result = parse("<head><template><meta charset=utf-8></template></head>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    let head = find_tag(doc, "head");
    assert_eq!(doc.parent(template), Some(head));
}

#[test]
fn template_marker_stops_formatting_leakage() {
    // <b> opened before the template must not be reconstructed inside it.
    let result = parse("<b><template><i>x</i></template></b>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    let contents = doc.template_contents_of(template).expect("contents");
    assert_eq!(doc.serialize(contents), "<i>x</i>");
}

#[test]
fn unterminated_template_closes_at_eof() {
    let result = parse("<template><p>x");
    assert!(
        result.errors.iter().any(|e| e.message.contains("EOF")),
        "expected an EOF parse error, got {:?}",
        result.errors
    );
    let template = find_tag(&result.document, "template");
    let contents = result
        .document
        .template_contents_of(template)
        .expect("contents");
    assert_eq!(result.document.serialize(contents), "<p>x</p>");
}

#[test]
fn stray_template_end_tag_is_ignored_with_an_error() {
    let result = parse("</template>x");
    assert!(result
        .errors
        .iter()
        .any(|e| e.message.contains("stray </template>")));
    assert!(result
        .document
        .text_content(result.document.root())
        .contains('x'));
}

#[test]
fn template_attributes_are_kept() {
    let result = parse(r#"<template id="t" class="c"><p>x</p></template>"#);
    let template = find_tag(&result.document, "template");
    assert_eq!(result.document.attribute(template, "id"), Some("t"));
    assert_eq!(result.document.attribute(template, "class"), Some("c"));
}

#[test]
fn template_fragment_context_parses_like_template_contents() {
    let result = parse_fragment("<tr><td>x</td></tr>", FragmentContext::Template);
    // No implied html/head/body; the row structure is built in the fragment.
    assert_eq!(
        result.document.serialize(result.root),
        "<tr><td>x</td></tr>"
    );
}

#[test]
fn template_fragment_context_is_flow_content_for_ordinary_markup() {
    let result = parse_fragment("<p>a<b>b</b></p>", FragmentContext::Template);
    assert_eq!(result.document.serialize(result.root), "<p>a<b>b</b></p>");
}

#[test]
fn foreign_template_has_no_template_contents() {
    // An SVG <template> is an ordinary foreign element.
    let result = parse("<svg><template><rect/></template></svg>");
    let doc = &result.document;
    let template = find_tag(doc, "template");
    assert_eq!(doc.namespace(template), Namespace::Svg);
    assert_eq!(doc.template_contents_of(template), None);
    assert!(doc.child_count(template) > 0);
}

#[test]
fn template_text_and_whitespace_are_preserved() {
    assert_eq!(
        template_html("<template> a <b> b </b> c </template>"),
        " a <b> b </b> c "
    );
}

#[test]
fn template_round_trips_through_serialization() {
    let first = template_html("<template><ul><li>a<li>b</ul></template>");
    // Re-parsing the serialized contents inside a template reaches a fixed
    // point (the serialization is stable).
    let again = template_html(&format!("<template>{first}</template>"));
    assert_eq!(again, first);
}
