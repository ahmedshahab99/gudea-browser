//! Computed-style tests for the documented CSS Flexbox subset.
//!
//! Exercises the public `StyleEngine` API against real `gudea-dom` trees and
//! real `gudea-css` stylesheets. Values that the frozen contract cannot
//! represent are asserted to be *invalid* (they fall through the cascade),
//! never faked.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    AlignItems, AlignSelf, ComputedStyle, DisplayMode, FlexDirection, FlexWrap, JustifyContent,
    SizeValue, StyleEngine,
};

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
fn display_flex_and_inline_flex() {
    assert_eq!(compute("#x { display: flex }").display, DisplayMode::Flex);
    assert_eq!(
        compute("#x { display: inline-flex }").display,
        DisplayMode::InlineFlex
    );
    // A block child still falls back to Block from the UA table.
    assert_eq!(compute("#x { color: red }").display, DisplayMode::Block);
    // Unsupported display values remain invalid.
    assert_eq!(
        compute("#x { display: contents }").display,
        DisplayMode::Block
    );
}

#[test]
fn flex_direction_values() {
    assert_eq!(
        compute("#x { flex-direction: row }").flex_direction,
        FlexDirection::Row
    );
    assert_eq!(
        compute("#x { flex-direction: row-reverse }").flex_direction,
        FlexDirection::RowReverse
    );
    assert_eq!(
        compute("#x { flex-direction: column }").flex_direction,
        FlexDirection::Column
    );
    assert_eq!(
        compute("#x { flex-direction: column-reverse }").flex_direction,
        FlexDirection::ColumnReverse
    );
    // Initial value.
    assert_eq!(
        compute("#x { color: red }").flex_direction,
        FlexDirection::Row
    );
    // Invalid keyword falls through to the initial value.
    assert_eq!(
        compute("#x { flex-direction: row-reverse; flex-direction: bogus }").flex_direction,
        FlexDirection::RowReverse,
        "the invalid later declaration must not win"
    );
}

#[test]
fn flex_wrap_values() {
    assert_eq!(compute("#x { flex-wrap: wrap }").flex_wrap, FlexWrap::Wrap);
    assert_eq!(
        compute("#x { flex-wrap: nowrap }").flex_wrap,
        FlexWrap::NoWrap
    );
    assert_eq!(compute("#x { color: red }").flex_wrap, FlexWrap::NoWrap);
    // `wrap-reverse` is modeled end-to-end (layout mirrors the cross axis);
    // see the geometry tests in `gudea-layout`.
    assert_eq!(
        compute("#x { flex-wrap: wrap-reverse }").flex_wrap,
        FlexWrap::WrapReverse
    );
}

#[test]
fn justify_content_values() {
    assert_eq!(
        compute("#x { justify-content: flex-start }").justify_content,
        JustifyContent::FlexStart
    );
    assert_eq!(
        compute("#x { justify-content: center }").justify_content,
        JustifyContent::Center
    );
    assert_eq!(
        compute("#x { justify-content: flex-end }").justify_content,
        JustifyContent::FlexEnd
    );
    assert_eq!(
        compute("#x { justify-content: space-between }").justify_content,
        JustifyContent::SpaceBetween
    );
    assert_eq!(
        compute("#x { justify-content: space-around }").justify_content,
        JustifyContent::SpaceAround
    );
    assert_eq!(
        compute("#x { color: red }").justify_content,
        JustifyContent::FlexStart
    );
    assert_eq!(
        compute("#x { justify-content: space-evenly }").justify_content,
        JustifyContent::SpaceEvenly
    );
}

#[test]
fn align_items_values() {
    assert_eq!(
        compute("#x { align-items: stretch }").align_items,
        AlignItems::Stretch
    );
    assert_eq!(
        compute("#x { align-items: center }").align_items,
        AlignItems::Center
    );
    assert_eq!(
        compute("#x { align-items: flex-start }").align_items,
        AlignItems::FlexStart
    );
    assert_eq!(
        compute("#x { align-items: flex-end }").align_items,
        AlignItems::FlexEnd
    );
    assert_eq!(
        compute("#x { color: red }").align_items,
        AlignItems::Stretch
    );
    assert_eq!(
        compute("#x { align-items: baseline }").align_items,
        AlignItems::Stretch,
        "baseline alignment is not modeled"
    );
}

#[test]
fn align_self_values() {
    assert_eq!(
        compute("#x { align-self: auto }").align_self,
        AlignSelf::Auto
    );
    assert_eq!(
        compute("#x { align-self: stretch }").align_self,
        AlignSelf::Stretch
    );
    assert_eq!(
        compute("#x { align-self: center }").align_self,
        AlignSelf::Center
    );
    assert_eq!(
        compute("#x { align-self: flex-start }").align_self,
        AlignSelf::FlexStart
    );
    assert_eq!(
        compute("#x { align-self: flex-end }").align_self,
        AlignSelf::FlexEnd
    );
    assert_eq!(compute("#x { color: red }").align_self, AlignSelf::Auto);
    assert_eq!(
        compute("#x { align-self: baseline }").align_self,
        AlignSelf::Auto
    );
}

#[test]
fn flex_grow_and_shrink_factors() {
    let s = compute("#x { flex-grow: 2.5; flex-shrink: 0 }");
    assert_eq!(s.flex_grow, 2.5);
    assert_eq!(s.flex_shrink, 0.0);
    assert_eq!(compute("#x { color: red }").flex_grow, 0.0);
    assert_eq!(compute("#x { color: red }").flex_shrink, 1.0);
    // Negative factors are invalid; the earlier valid declaration survives.
    let s = compute("#x { flex-grow: 3; flex-grow: -1; flex-shrink: -0.5 }");
    assert_eq!(s.flex_grow, 3.0);
    assert_eq!(s.flex_shrink, 1.0);
    assert_eq!(compute("#x { flex-grow: 10px }").flex_grow, 0.0);
}

#[test]
fn flex_basis_lengths_percent_and_auto() {
    assert_eq!(
        compute("#x { flex-basis: 40px }").flex_basis,
        SizeValue::Px(40.0)
    );
    assert_eq!(
        compute("#x { flex-basis: 25% }").flex_basis,
        SizeValue::Percent(25.0)
    );
    assert_eq!(
        compute("#x { flex-basis: auto }").flex_basis,
        SizeValue::Auto
    );
    assert_eq!(
        compute("#x { flex-basis: content }").flex_basis,
        SizeValue::Auto
    );
    assert_eq!(compute("#x { color: red }").flex_basis, SizeValue::Auto);
    // Negative and unsupported units are invalid.
    assert_eq!(
        compute("#x { flex-basis: -5px }").flex_basis,
        SizeValue::Auto
    );
    assert_eq!(
        compute("#x { flex-basis: 5pt }").flex_basis,
        SizeValue::Auto
    );
}

#[test]
fn gap_shorthand_and_longhands() {
    let s = compute("#x { gap: 4px }");
    assert_eq!(s.row_gap, SizeValue::Px(4.0));
    assert_eq!(s.column_gap, SizeValue::Px(4.0));
    let s = compute("#x { gap: 2px 6px }");
    assert_eq!(s.row_gap, SizeValue::Px(2.0));
    assert_eq!(s.column_gap, SizeValue::Px(6.0));
    let s = compute("#x { row-gap: 10%; column-gap: 3px }");
    assert_eq!(s.row_gap, SizeValue::Percent(10.0));
    assert_eq!(s.column_gap, SizeValue::Px(3.0));
    assert_eq!(compute("#x { color: red }").row_gap, SizeValue::Px(0.0));
    // Longhand overrides the shorthand; invalid values fall through.
    let s = compute("#x { gap: 4px; column-gap: 9px; row-gap: -1px }");
    assert_eq!(s.row_gap, SizeValue::Px(4.0));
    assert_eq!(s.column_gap, SizeValue::Px(9.0));
    assert_eq!(
        compute("#x { gap: 1px 2px 3px }").row_gap,
        SizeValue::Px(0.0)
    );
    assert_eq!(compute("#x { row-gap: auto }").row_gap, SizeValue::Px(0.0));
}

#[test]
fn flexbox_properties_are_not_inherited() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "d", body);
    let span = el(&mut doc, "span", "s", div);

    let parsed = parse_stylesheet(
        "div { display: flex; flex-direction: column; justify-content: center; \
         align-items: flex-end; flex-grow: 3; flex-shrink: 0; flex-basis: 12px; \
         gap: 5px }",
    );
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let parent = engine.compute(&doc, div);
    let child = engine.compute(&doc, span);
    assert_eq!(parent.flex_direction, FlexDirection::Column);
    assert_eq!(child.flex_direction, FlexDirection::Row);
    assert_eq!(child.justify_content, JustifyContent::FlexStart);
    assert_eq!(child.align_items, AlignItems::Stretch);
    assert_eq!(child.flex_grow, 0.0);
    assert_eq!(child.flex_shrink, 1.0);
    assert_eq!(child.flex_basis, SizeValue::Auto);
    assert_eq!(child.column_gap, SizeValue::Px(0.0));

    // Explicit `inherit` still reaches the parent's computed value.
    let parsed = parse_stylesheet(
        "div { flex-direction: column-reverse; flex-grow: 4; gap: 7px } \
         span { flex-direction: inherit; flex-grow: inherit; column-gap: inherit }",
    );
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let child = engine.compute(&doc, span);
    assert_eq!(child.flex_direction, FlexDirection::ColumnReverse);
    assert_eq!(child.flex_grow, 4.0);
    assert_eq!(child.column_gap, SizeValue::Px(7.0));
}

#[test]
fn flexbox_css_wide_keywords_and_cascade() {
    assert_eq!(
        compute("#x { flex-direction: column; flex-direction: initial }").flex_direction,
        FlexDirection::Row
    );
    assert_eq!(
        compute("#x { justify-content: center; justify-content: unset }").justify_content,
        JustifyContent::FlexStart
    );
    assert_eq!(
        compute("#x { flex-basis: 20px; flex-basis: initial }").flex_basis,
        SizeValue::Auto
    );
    // Higher specificity with a valid value beats a lower one; invalid
    // winners fall through, like every other property.
    assert_eq!(
        compute("#x { flex-wrap: wrap } .c { flex-wrap: nowrap }").flex_wrap,
        FlexWrap::Wrap
    );
    let (doc, div) = simple_doc();
    let parsed = parse_stylesheet("#x { align-self: bogus }");
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(engine.compute(&doc, div).align_self, AlignSelf::Auto);
}
