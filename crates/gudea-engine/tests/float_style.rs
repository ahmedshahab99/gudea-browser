//! Computed-style tests for the documented CSS `float` / `clear` subset.
//!
//! Exercises the public `StyleEngine` API against real `gudea-dom` trees and
//! real `gudea-css` stylesheets. Values the frozen contract cannot represent
//! are asserted to be *invalid* (they fall through the cascade), never faked.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{Clear, ComputedStyle, Float, StyleEngine};

fn el(doc: &mut Document, tag: &str, id: &str, parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    doc.set_attribute(e, "id", id).unwrap();
    doc.append_child(parent, e).unwrap();
    e
}

/// `<html><body><div id="x">`
fn simple_doc() -> (Document, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "x", body);
    (doc, div)
}

fn compute(css: &str) -> ComputedStyle {
    let (doc, div) = simple_doc();
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "stylesheet should parse: {}", css);
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    engine.compute(&doc, div)
}

#[test]
fn float_values() {
    assert_eq!(compute("#x { float: left }").float, Float::Left);
    assert_eq!(compute("#x { float: right }").float, Float::Right);
    assert_eq!(compute("#x { float: none }").float, Float::None);
    // Case-insensitive keywords.
    assert_eq!(compute("#x { float: LEFT }").float, Float::Left);
}

#[test]
fn clear_values() {
    assert_eq!(compute("#x { clear: none }").clear, Clear::None);
    assert_eq!(compute("#x { clear: left }").clear, Clear::Left);
    assert_eq!(compute("#x { clear: right }").clear, Clear::Right);
    assert_eq!(compute("#x { clear: both }").clear, Clear::Both);
    assert_eq!(compute("#x { clear: BOTH }").clear, Clear::Both);
}

#[test]
fn float_and_clear_initial_values() {
    let s = compute("#x { color: red }");
    assert_eq!(s.float, Float::None);
    assert_eq!(s.clear, Clear::None);
    // ComputedStyle::default is the plain initial value too.
    let d = ComputedStyle::default();
    assert_eq!(d.float, Float::None);
    assert_eq!(d.clear, Clear::None);
}

#[test]
fn unsupported_float_and_clear_keywords_are_invalid() {
    // Logical sides are Planned; they fall through to the initial value.
    assert_eq!(compute("#x { float: inline-start }").float, Float::None);
    assert_eq!(compute("#x { float: inline-end }").float, Float::None);
    assert_eq!(compute("#x { clear: inline-start }").clear, Clear::None);
    assert_eq!(compute("#x { clear: bogus }").clear, Clear::None);
    assert_eq!(compute("#x { float: both }").float, Float::None);
    // An invalid later declaration must not win over a valid earlier one.
    assert_eq!(
        compute("#x { float: right; float: inline-end }").float,
        Float::Right
    );
    assert_eq!(
        compute("#x { clear: left; clear: bogus }").clear,
        Clear::Left
    );
}

#[test]
fn float_and_clear_are_not_inherited() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "d", body);
    let span = el(&mut doc, "span", "s", div);

    let parsed = parse_stylesheet("div { float: left; clear: both }");
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let parent = engine.compute(&doc, div);
    let child = engine.compute(&doc, span);
    assert_eq!(parent.float, Float::Left);
    assert_eq!(parent.clear, Clear::Both);
    assert_eq!(child.float, Float::None);
    assert_eq!(child.clear, Clear::None);
}

#[test]
fn float_and_clear_explicit_inherit() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "d", body);
    let span = el(&mut doc, "span", "s", div);

    let parsed = parse_stylesheet(
        "div { float: right; clear: left } \
         span { float: inherit; clear: inherit }",
    );
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let child = engine.compute(&doc, span);
    assert_eq!(child.float, Float::Right);
    assert_eq!(child.clear, Clear::Left);
}

#[test]
fn float_and_clear_css_wide_keywords() {
    assert_eq!(
        compute("#x { float: left; float: initial }").float,
        Float::None
    );
    assert_eq!(
        compute("#x { clear: both; clear: unset }").clear,
        Clear::None
    );
    assert_eq!(
        compute("#x { float: left; float: none }").float,
        Float::None
    );
    assert_eq!(
        compute("#x { clear: right; clear: initial }").clear,
        Clear::None
    );
}

#[test]
fn float_and_clear_cascade_specificity_and_order() {
    // Higher specificity with a valid value wins over a lower one.
    assert_eq!(
        compute("#x { float: left } div { float: right }").float,
        Float::Left
    );
    // Later source order wins at equal specificity.
    assert_eq!(
        compute("#x { clear: left } #x { clear: both }").clear,
        Clear::Both
    );
    // A valid lower-priority value wins when the higher-priority value is
    // invalid — cascade fallthrough, like every other property.
    assert_eq!(
        compute("#x { float: bogus } div { float: left }").float,
        Float::Left
    );
}

#[test]
fn float_and_clear_important_wins() {
    assert_eq!(
        compute("#x { float: left !important } #x { float: right }").float,
        Float::Left
    );
    assert_eq!(
        compute("#x { clear: right !important } #x { clear: left }").clear,
        Clear::Right
    );
}
