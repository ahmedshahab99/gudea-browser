//! Integration tests for `@container` evaluation during the cascade.
//!
//! A caller-supplied container size decides whether rules nested in an
//! `@container` block participate in the cascade. Without a container size,
//! `compute()` behaves exactly as before (container rules are skipped).

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{Color, StyleEngine};
use gudea_engine::ContainerSize;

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
    let div = el(&mut doc, "div", &[("id", "x")], body);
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

const CSS: &str =
    "#x { color: rgb(9,9,9) } @container (min-width: 400px) { #x { color: rgb(1,0,0) } }";

fn engine_with(size: Option<ContainerSize>) -> StyleEngine {
    let mut engine = match size {
        Some(s) => StyleEngine::with_container_size(s),
        None => StyleEngine::new(),
    };
    add_sheet(&mut engine, CSS);
    engine
}

#[test]
fn no_container_size_keeps_compute_behavior_unchanged() {
    let (doc, div) = simple_doc();
    let engine = engine_with(None);
    assert_eq!(engine.container_size(), None);
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn matching_container_size_applies_nested_rule() {
    let (doc, div) = simple_doc();
    let engine = engine_with(Some(ContainerSize::new(400.0, 300.0)));
    assert_eq!(engine.compute(&doc, div).color, c(1, 0, 0));
}

#[test]
fn non_matching_container_size_excludes_nested_rule() {
    let (doc, div) = simple_doc();
    let engine = engine_with(Some(ContainerSize::new(399.0, 300.0)));
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn min_width_boundary_is_inclusive() {
    let (doc, div) = simple_doc();
    for w in [400.0, 400.5, 1000.0] {
        let engine = engine_with(Some(ContainerSize::new(w, 300.0)));
        assert_eq!(engine.compute(&doc, div).color, c(1, 0, 0), "width {}", w);
    }
}

#[test]
fn max_width_boundary_is_inclusive() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    add_sheet(
        &mut engine,
        "#x { color: rgb(9,9,9) } @container (max-width: 400px) { #x { color: rgb(0,0,2) } }",
    );
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
    engine.set_container_size(Some(ContainerSize::new(401.0, 300.0)));
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn height_features_use_container_height() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(1000.0, 300.0));
    add_sheet(
        &mut engine,
        "#x { color: rgb(9,9,9) } @container (min-height: 300px) { #x { color: rgb(0,1,0) } }",
    );
    assert_eq!(engine.compute(&doc, div).color, c(0, 1, 0));
    engine.set_container_size(Some(ContainerSize::new(1000.0, 299.0)));
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn not_and_and_or_compose() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    add_sheet(
        &mut engine,
        concat!(
            "#x { color: rgb(9,9,9) } ",
            "@container not (min-width: 500px) { #x { color: rgb(1,0,0) } } ",
            "@container (min-width: 400px) and (max-width: 500px) { #x { color: rgb(0,1,0) } }"
        ),
    );
    // Both conditions match; the later rule wins.
    assert_eq!(engine.compute(&doc, div).color, c(0, 1, 0));

    engine.set_container_size(Some(ContainerSize::new(501.0, 300.0)));
    // Neither condition matches now (`not` is false, `and` is false).
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn or_and_parenthesized_nesting() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    add_sheet(
        &mut engine,
        concat!(
            "#x { color: rgb(9,9,9) } ",
            "@container ((min-width: 900px) or (min-height: 300px)) { #x { color: rgb(0,0,2) } }"
        ),
    );
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
    engine.set_container_size(Some(ContainerSize::new(900.0, 100.0)));
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
}

#[test]
fn malformed_container_prelude_never_matches_all() {
    let (doc, div) = simple_doc();
    // `(min-width 400px)` is malformed (missing colon); the rule must be
    // skipped, leaving the fallback color.
    let parsed = parse_stylesheet(
        "#x { color: rgb(9,9,9) } @container (min-width 400px) { #x { color: rgb(1,0,0) } }",
    );
    assert!(
        !parsed.errors.is_empty(),
        "malformed prelude should be recorded"
    );
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn container_named_prelude_matches_single_container() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    add_sheet(
        &mut engine,
        "#x { color: rgb(9,9,9) } @container card (min-width: 400px) { #x { color: rgb(0,0,2) } }",
    );
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
}

#[test]
fn layer_inside_container_still_participates() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_container_size(ContainerSize::new(400.0, 300.0));
    add_sheet(
        &mut engine,
        "@layer base { @container (min-width: 400px) { #x { color: rgb(1,0,0) } } } #x { color: rgb(0,0,2) }",
    );
    // The container condition holds, but the unlayered rule still wins.
    assert_eq!(engine.compute(&doc, div).color, c(0, 0, 2));
}

#[test]
fn compute_with_container_size_overrides_for_one_call() {
    let (doc, div) = simple_doc();
    let engine = engine_with(None);
    assert_eq!(engine.container_size(), None);
    assert_eq!(
        engine
            .compute_with_container_size(&doc, div, ContainerSize::new(400.0, 300.0))
            .color,
        c(1, 0, 0)
    );
    // The stored engine still has no container.
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}

#[test]
fn unsetting_container_size_restores_default_behavior() {
    let (doc, div) = simple_doc();
    let mut engine = engine_with(Some(ContainerSize::new(400.0, 300.0)));
    assert_eq!(engine.compute(&doc, div).color, c(1, 0, 0));
    engine.set_container_size(None);
    assert_eq!(engine.compute(&doc, div).color, c(9, 9, 9));
}
