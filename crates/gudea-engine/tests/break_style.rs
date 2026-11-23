//! Computed-style tests for the documented CSS Fragmentation subset:
//! `break-before` / `break-after` / `break-inside` with the six shared
//! `auto|always|avoid|page|left|right` keywords.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{BreakValue, ComputedStyle, StyleEngine};

fn el(doc: &mut Document, tag: &str, id: &str, parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    doc.set_attribute(e, "id", id).unwrap();
    doc.append_child(parent, e).unwrap();
    e
}

/// `<html><body><div id="x"><span id="y"></span></div>`
fn doc() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "x", body);
    let span = el(&mut doc, "span", "y", div);
    (doc, div, span)
}

fn compute(css: &str, id: &str) -> ComputedStyle {
    let (doc, _, _) = doc();
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "stylesheet should parse: {}", css);
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let node = doc
        .walk(doc.root())
        .into_iter()
        .find(|&n| doc.attribute(n, "id") == Some(id))
        .expect("node with id");
    engine.compute(&doc, node)
}

#[test]
fn initial_values_are_auto() {
    let s = ComputedStyle::default();
    assert_eq!(s.break_before, BreakValue::Auto);
    assert_eq!(s.break_after, BreakValue::Auto);
    assert_eq!(s.break_inside, BreakValue::Auto);
}

#[test]
fn break_before_accepts_all_six_keywords() {
    for (text, expected) in [
        ("auto", BreakValue::Auto),
        ("always", BreakValue::Always),
        ("avoid", BreakValue::Avoid),
        ("page", BreakValue::Page),
        ("left", BreakValue::Left),
        ("right", BreakValue::Right),
    ] {
        assert_eq!(
            compute(&format!("#x {{ break-before: {} }}", text), "x").break_before,
            expected
        );
    }
}

#[test]
fn break_after_accepts_all_six_keywords() {
    for (text, expected) in [
        ("auto", BreakValue::Auto),
        ("always", BreakValue::Always),
        ("avoid", BreakValue::Avoid),
        ("page", BreakValue::Page),
        ("left", BreakValue::Left),
        ("right", BreakValue::Right),
    ] {
        assert_eq!(
            compute(&format!("#x {{ break-after: {} }}", text), "x").break_after,
            expected
        );
    }
}

#[test]
fn break_inside_accepts_all_six_keywords() {
    for (text, expected) in [
        ("auto", BreakValue::Auto),
        ("always", BreakValue::Always),
        ("avoid", BreakValue::Avoid),
        ("page", BreakValue::Page),
        ("left", BreakValue::Left),
        ("right", BreakValue::Right),
    ] {
        assert_eq!(
            compute(&format!("#x {{ break-inside: {} }}", text), "x").break_inside,
            expected
        );
    }
}

#[test]
fn keywords_are_case_insensitive() {
    assert_eq!(
        compute("#x { break-before: ALWAYS }", "x").break_before,
        BreakValue::Always
    );
    assert_eq!(
        compute("#x { break-after: Right }", "x").break_after,
        BreakValue::Right
    );
}

#[test]
fn break_properties_are_not_inherited() {
    let s = compute("#x { break-before: always; break-inside: avoid }", "y");
    assert_eq!(s.break_before, BreakValue::Auto);
    assert_eq!(s.break_inside, BreakValue::Auto);
}

#[test]
fn explicit_inherit_works() {
    let s = compute(
        "#y { break-before: inherit } #x { break-before: right }",
        "y",
    );
    assert_eq!(s.break_before, BreakValue::Right);
}

#[test]
fn initial_and_unset_reset_to_auto() {
    assert_eq!(
        compute("#x { break-after: initial }", "x").break_after,
        BreakValue::Auto
    );
    assert_eq!(
        compute("#x { break-after: unset }", "x").break_after,
        BreakValue::Auto
    );
}

#[test]
fn important_and_specificity_apply() {
    let s = compute(
        "#x { break-before: left } div#x { break-before: right !important }",
        "x",
    );
    assert_eq!(s.break_before, BreakValue::Right);
}

#[test]
fn unsupported_keywords_are_invalid_declarations() {
    // `column-*` and `break-inside: avoid-page` are outside the documented
    // subset; they fall through to the initial value (never faked).
    assert_eq!(
        compute("#x { break-before: column }", "x").break_before,
        BreakValue::Auto
    );
    assert_eq!(
        compute("#x { break-after: avoid-page }", "x").break_after,
        BreakValue::Auto
    );
    assert_eq!(
        compute("#x { break-inside: 1 }", "x").break_inside,
        BreakValue::Auto
    );
}

#[test]
fn three_properties_are_independent() {
    let s = compute(
        "#x { break-before: always; break-after: left; break-inside: avoid }",
        "x",
    );
    assert_eq!(s.break_before, BreakValue::Always);
    assert_eq!(s.break_after, BreakValue::Left);
    assert_eq!(s.break_inside, BreakValue::Avoid);
}

#[test]
fn computed_style_remains_copy_and_default_constructible() {
    let a = compute("#x { break-before: always }", "x");
    let b = a;
    assert_eq!(b.break_before, BreakValue::Always);
    assert_eq!(ComputedStyle::default().break_before, BreakValue::Auto);
}

#[test]
fn at_page_rule_does_not_disturb_element_styles() {
    let (doc, _, _) = doc();
    let parsed = parse_stylesheet("@page { size: A4; margin: 1cm } #x { break-before: always }");
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let style = engine.compute(&doc, doc.root());
    // A non-element node always returns the default computed style.
    assert_eq!(style.break_before, BreakValue::Auto);
}

#[test]
fn media_rule_can_cascade_break_values() {
    let (doc, _, _) = doc();
    let parsed =
        parse_stylesheet("@media print { #x { break-inside: avoid } } #x { break-inside: always }");
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let node = doc
        .walk(doc.root())
        .into_iter()
        .find(|&n| doc.attribute(n, "id") == Some("x"))
        .unwrap();
    // Default viewport is `screen`, so the print rule does not apply.
    assert_eq!(engine.compute(&doc, node).break_inside, BreakValue::Always);
}
