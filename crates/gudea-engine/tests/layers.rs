//! Integration tests for CSS cascade layers in the style engine.
//!
//! Covers layer order from `Stylesheet::layer_order()`, unlayered-vs-layered
//! priority, later-layers-win for normal declarations, the `!important`
//! reversal, and interaction with specificity/source order/`@media`.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{Color, StyleEngine};

fn el(doc: &mut Document, tag: &str, attrs: &[(&str, &str)], parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    for (k, v) in attrs {
        doc.set_attribute(e, k, v).unwrap();
    }
    doc.append_child(parent, e).unwrap();
    e
}

fn simple_doc() -> (Document, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, "body", &[], root);
    let div = el(&mut doc, "div", &[("id", "x"), ("class", "c")], body);
    (doc, div)
}

fn add_sheet(engine: &mut StyleEngine, css: &str) {
    let parsed = parse_stylesheet(css);
    assert!(
        parsed.errors.is_empty(),
        "parse errors for {:?}: {:?}",
        css,
        parsed.errors
    );
    engine.add_stylesheet(parsed.stylesheet);
}

fn c(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

fn color_of(css: &str, doc: &Document, id: NodeId) -> Color {
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, css);
    engine.compute(doc, id).color
}

// Normal direction ---------------------------------------------------------

#[test]
fn unlayered_normal_beats_layered_normal() {
    let (doc, div) = simple_doc();
    // The unlayered rule comes first in source order but must still win.
    let got = color_of(
        "#x { color: rgb(0,0,2) } @layer base { #x { color: rgb(1,0,0) } }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn later_layer_beats_earlier_layer_normal() {
    let (doc, div) = simple_doc();
    let got = color_of(
        "@layer early { #x { color: rgb(1,0,0) } } @layer late { #x { color: rgb(0,0,2) } }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn layer_statement_order_is_used_not_block_source_order() {
    let (doc, div) = simple_doc();
    // The statement establishes `b, a`; although `a`'s block appears first,
    // `a` is the later layer and therefore wins for normal declarations.
    let got = color_of(
        "@layer b, a; @layer a { #x { color: rgb(1,0,0) } } @layer b { #x { color: rgb(0,0,2) } }",
        &doc,
        div,
    );
    assert_eq!(got, c(1, 0, 0));
}

#[test]
fn layer_priority_beats_specificity() {
    let (doc, div) = simple_doc();
    // `.c` (0,1,0) in the later layer beats `#x` (1,0,0) in the earlier one.
    let got = color_of(
        "@layer early { #x { color: rgb(1,0,0) } } @layer late { .c { color: rgb(0,0,2) } }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn layer_order_is_shared_across_registered_sheets() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "@layer a, b;");
    add_sheet(&mut engine, "@layer b { #x { color: rgb(0,0,2) } }");
    add_sheet(&mut engine, "@layer a { #x { color: rgb(1,0,0) } }");
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
}

#[test]
fn unlayered_rule_in_a_later_sheet_still_wins() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "@layer base { #x { color: rgb(1,0,0) } }");
    add_sheet(&mut engine, "#x { color: rgb(0,0,2) }");
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
}

#[test]
fn layer_inside_media_block_is_tracked() {
    let (doc, div) = simple_doc();
    // Default viewport is `screen`, so the media block applies; the layer
    // still loses to the unlayered rule.
    let got = color_of(
        "@media screen { @layer base { #x { color: rgb(1,0,0) } } } #x { color: rgb(0,0,2) }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn anonymous_layer_orders_after_named_layers() {
    let (doc, div) = simple_doc();
    let got = color_of(
        "@layer named { #x { color: rgb(1,0,0) } } @layer { #x { color: rgb(0,0,2) } }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

// Important reversal -------------------------------------------------------

#[test]
fn layered_important_beats_unlayered_important() {
    let (doc, div) = simple_doc();
    let got = color_of(
        "#x { color: rgb(0,0,2) !important } @layer base { #x { color: rgb(1,0,0) !important } }",
        &doc,
        div,
    );
    assert_eq!(got, c(1, 0, 0));
}

#[test]
fn earlier_layer_beats_later_layer_for_important() {
    let (doc, div) = simple_doc();
    let got = color_of(
        "@layer early { #x { color: rgb(1,0,0) !important } } @layer late { #x { color: rgb(0,0,2) !important } }",
        &doc,
        div,
    );
    assert_eq!(got, c(1, 0, 0));
}

#[test]
fn important_still_beats_normal_across_layers() {
    let (doc, div) = simple_doc();
    // The unlayered `!important` is the *lowest* important declaration, but
    // importance as a class still beats every normal declaration.
    let got = color_of(
        "@layer base { #x { color: rgb(1,0,0) } } #x { color: rgb(0,0,2) !important }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn important_reversal_respects_layer_statement_order() {
    let (doc, div) = simple_doc();
    // Order `b, a`: for `!important`, `b` (earlier) beats `a` (later).
    let got = color_of(
        "@layer b, a; @layer a { #x { color: rgb(1,0,0) !important } } @layer b { #x { color: rgb(0,0,2) !important } }",
        &doc,
        div,
    );
    assert_eq!(got, c(0, 0, 2));
}

#[test]
fn important_reversal_prefers_named_over_anonymous_layer() {
    let (doc, div) = simple_doc();
    let got = color_of(
        "@layer named { #x { color: rgb(1,0,0) !important } } @layer { #x { color: rgb(0,0,2) !important } }",
        &doc,
        div,
    );
    assert_eq!(got, c(1, 0, 0));
}
