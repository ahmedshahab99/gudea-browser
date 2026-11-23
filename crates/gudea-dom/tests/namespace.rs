//! DOM-side tests for the additive namespace field on element nodes and its
//! effect on HTML serialization.

use gudea_dom::{Document, Namespace, NodeData, NodeId};

#[test]
fn create_element_defaults_to_html_namespace() {
    let mut doc = Document::new();
    let el = doc.create_element("div");
    assert_eq!(doc.namespace(el), Namespace::Html);
    match doc.data(el) {
        Some(NodeData::Element { namespace, .. }) => assert_eq!(*namespace, Namespace::Html),
        other => panic!("not an element: {other:?}"),
    }
}

#[test]
fn create_element_ns_records_namespace() {
    let mut doc = Document::new();
    let svg = doc.create_element_ns("svg", Namespace::Svg);
    let math = doc.create_element_ns("math", Namespace::MathMl);
    assert_eq!(doc.namespace(svg), Namespace::Svg);
    assert_eq!(doc.namespace(math), Namespace::MathMl);
}

#[test]
fn node_data_namespace_accessor() {
    let mut doc = Document::new();
    let el = doc.create_element_ns("circle", Namespace::Svg);
    assert_eq!(
        doc.data(el).and_then(NodeData::namespace),
        Some(Namespace::Svg)
    );
    assert_eq!(doc.data(doc.root()).and_then(NodeData::namespace), None);
}

#[test]
fn non_elements_report_html_namespace() {
    let mut doc = Document::new();
    let text = doc.create_text("x");
    let comment = doc.create_comment("c");
    let doctype = doc.create_doctype("html", "", "");
    let ghost = NodeId::from_index(999);
    for id in [text, comment, doctype, ghost] {
        assert_eq!(doc.namespace(id), Namespace::Html);
    }
}

#[test]
fn set_namespace_updates_an_element() {
    let mut doc = Document::new();
    let el = doc.create_element("foreignObject");
    doc.set_namespace(el, Namespace::Svg).unwrap();
    assert_eq!(doc.namespace(el), Namespace::Svg);
    doc.set_namespace(el, Namespace::Html).unwrap();
    assert_eq!(doc.namespace(el), Namespace::Html);
}

#[test]
fn set_namespace_rejects_non_elements() {
    let mut doc = Document::new();
    let text = doc.create_text("x");
    assert!(doc.set_namespace(text, Namespace::Svg).is_err());
    assert!(doc
        .set_namespace(NodeId::from_index(999), Namespace::Svg)
        .is_err());
}

#[test]
fn namespace_uris_are_canonical() {
    assert_eq!(Namespace::Html.uri(), "http://www.w3.org/1999/xhtml");
    assert_eq!(Namespace::Svg.uri(), "http://www.w3.org/2000/svg");
    assert_eq!(
        Namespace::MathMl.uri(),
        "http://www.w3.org/1998/Math/MathML"
    );
    assert!(!Namespace::Html.is_foreign());
    assert!(Namespace::Svg.is_foreign());
    assert!(Namespace::MathMl.is_foreign());
}

#[test]
fn element_view_exposes_namespace() {
    let mut doc = Document::new();
    let el = doc.create_element_ns("mi", Namespace::MathMl);
    assert_eq!(doc.element(el).unwrap().namespace(), Namespace::MathMl);
}

#[test]
fn serialize_foreign_empty_element_self_closes() {
    let mut doc = Document::new();
    let root = doc.root();
    let svg = doc.create_element_ns("svg", Namespace::Svg);
    let circle = doc.create_element_ns("circle", Namespace::Svg);
    doc.set_attribute(circle, "r", "1").unwrap();
    doc.append_child(root, svg).unwrap();
    doc.append_child(svg, circle).unwrap();
    assert_eq!(doc.serialize(root), "<svg><circle r=\"1\"/></svg>");
}

#[test]
fn serialize_foreign_attribute_case_is_verbatim() {
    let mut doc = Document::new();
    let root = doc.root();
    let svg = doc.create_element_ns("svg", Namespace::Svg);
    doc.set_attribute(svg, "viewBox", "0 0 1 1").unwrap();
    doc.set_attribute(svg, "preserveAspectRatio", "none")
        .unwrap();
    doc.append_child(root, svg).unwrap();
    assert_eq!(
        doc.serialize(root),
        "<svg viewBox=\"0 0 1 1\" preserveAspectRatio=\"none\"/>"
    );
}

#[test]
fn serialize_html_element_ignores_foreign_self_closing_rule() {
    let mut doc = Document::new();
    let root = doc.root();
    let div = doc.create_element("div");
    doc.append_child(root, div).unwrap();
    assert_eq!(doc.serialize(root), "<div></div>");
}

#[test]
fn serialize_foreign_element_with_children_uses_closing_tag() {
    let mut doc = Document::new();
    let root = doc.root();
    let foreign = doc.create_element_ns("foreignObject", Namespace::Svg);
    let div = doc.create_element("div");
    doc.append_child(root, foreign).unwrap();
    doc.append_child(foreign, div).unwrap();
    doc.append_text(div, "x").unwrap();
    assert_eq!(
        doc.serialize(root),
        "<foreignObject><div>x</div></foreignObject>"
    );
}
