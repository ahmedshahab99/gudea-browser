//! Integration tests for CSS Nesting selector expansion in the cascade.
//!
//! Nested rules are expanded against their parent selector before matching,
//! so `& .child`, `.parent &`, `& > child`, bare `&`, implicit-descendant and
//! multi-level nesting all work with the ordinary selector matcher.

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

/// `root > div#x.parent > span.child`
fn tree() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let parent = el(&mut doc, "div", &[("id", "x"), ("class", "parent")], root);
    let child = el(&mut doc, "span", &[("class", "child")], parent);
    (doc, parent, child)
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

fn engine_with(css: &str) -> StyleEngine {
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, css);
    engine
}

#[test]
fn amp_descendant_child_matches() {
    let (doc, parent, child) = tree();
    let engine = engine_with("#x { color: rgb(1,0,0); & .child { color: rgb(0,0,2) } }");
    assert_eq!(engine.compute(&doc, parent).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, child).color, c(0, 0, 2));
}

#[test]
fn amp_child_combinator_matches() {
    let (doc, parent, child) = tree();
    let engine = engine_with("#x { color: rgb(1,0,0); & > span { color: rgb(0,1,0) } }");
    assert_eq!(engine.compute(&doc, parent).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, child).color, c(0, 1, 0));
}

#[test]
fn parent_on_the_right_does_not_match_unrelated_structure() {
    // root > .anchor > .parent. `.parent &` expands to `.parent .anchor`,
    // whose subject is `.anchor`; here the anchor has no `.parent` ancestor,
    // so nothing matches.
    let mut doc = Document::new();
    let root = doc.root();
    let outer = el(&mut doc, "div", &[("class", "anchor")], root);
    let inner = el(&mut doc, "div", &[("class", "parent")], outer);
    let engine = engine_with(".anchor { .parent & { color: rgb(0,0,2) } }");
    assert_ne!(engine.compute(&doc, outer).color, c(0, 0, 2));
    assert_ne!(engine.compute(&doc, inner).color, c(0, 0, 2));
}

#[test]
fn parent_on_the_right_subject_matches_ancestor() {
    // root > div.parent > div.parent; `.parent { .parent & { … } }` expands
    // to `.parent .parent`, whose subject is the inner div.
    let mut doc = Document::new();
    let root = doc.root();
    let outer = el(&mut doc, "div", &[("class", "parent")], root);
    let inner = el(&mut doc, "div", &[("class", "parent")], outer);
    let engine = engine_with(".parent { color: rgb(1,0,0); .parent & { color: rgb(0,0,2) } }");
    assert_eq!(engine.compute(&doc, outer).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, inner).color, c(0, 0, 2));
}

#[test]
fn bare_ampersand_matches_parent() {
    let (doc, parent, _child) = tree();
    let engine = engine_with("#x { color: rgb(1,0,0); & { color: rgb(0,0,2) } }");
    assert_eq!(engine.compute(&doc, parent).color, c(0, 0, 2));
}

#[test]
fn implicit_descendant_when_no_ampersand() {
    let (doc, parent, child) = tree();
    let engine = engine_with("#x { color: rgb(1,0,0); .child { color: rgb(0,0,2) } }");
    assert_eq!(engine.compute(&doc, parent).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, child).color, c(0, 0, 2));
}

#[test]
fn multilevel_nesting_expands_each_level() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = el(&mut doc, "div", &[("class", "a")], root);
    let b = el(&mut doc, "span", &[("class", "b")], a);
    let cc = el(&mut doc, "em", &[("class", "cc")], b);
    let engine = engine_with(
        ".a { color: rgb(1,0,0); & .b { color: rgb(0,1,0); & .cc { color: rgb(0,0,2) } } }",
    );
    assert_eq!(engine.compute(&doc, a).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, b).color, c(0, 1, 0));
    assert_eq!(engine.compute(&doc, cc).color, c(0, 0, 2));
}

#[test]
fn nested_rule_inside_media_block() {
    let (doc, parent, child) = tree();
    let engine =
        engine_with("#x { color: rgb(1,0,0); @media screen { & .child { color: rgb(0,0,2) } } }");
    assert_eq!(engine.compute(&doc, parent).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, child).color, c(0, 0, 2));
}

#[test]
fn nested_rule_inside_layer_and_container() {
    let (doc, parent, child) = tree();
    let mut engine = gudea_engine::StyleEngine::with_container_size(
        gudea_engine::ContainerSize::new(500.0, 400.0),
    );
    add_sheet(
        &mut engine,
        "@layer base { #x { color: rgb(1,0,0); @container (min-width: 400px) { & .child { color: rgb(0,0,2) } } } }",
    );
    assert_eq!(engine.compute(&doc, parent).color, c(1, 0, 0));
    assert_eq!(engine.compute(&doc, child).color, c(0, 0, 2));
}

#[test]
fn expanded_selector_specificity_beats_other_rules() {
    let (doc, _parent, child) = tree();
    let engine = engine_with(".child { color: rgb(0,0,2) } #x { & .child { color: rgb(1,0,0) } }");
    // `#x .child` has specificity (1,1,0) and beats `.child` (0,1,0), even
    // though the latter comes later in source order.
    assert_eq!(engine.compute(&doc, child).color, c(1, 0, 0));
}

#[test]
fn nested_rule_does_not_leak_to_unrelated_elements() {
    let (mut doc, parent, child) = tree();
    let root = doc.root();
    let other = el(&mut doc, "span", &[("class", "child")], root);
    let engine = engine_with("#x { & .child { color: rgb(0,0,2) } }");
    assert_eq!(engine.compute(&doc, child).color, c(0, 0, 2));
    // A `.child` outside `#x` must not be affected.
    assert_ne!(engine.compute(&doc, other).color, c(0, 0, 2));
    assert_eq!(
        engine.compute(&doc, parent).color,
        engine.compute(&doc, other).color
    );
}
