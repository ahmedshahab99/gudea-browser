//! Computed-style tests for the documented CSS table subset.
//!
//! Exercises the public `StyleEngine` API against real `gudea-dom` trees and
//! `gudea-css` stylesheets. Unsupported values are asserted to be *invalid*
//! declarations (they fall through the cascade), never faked.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{
    BorderCollapse, BorderSpacing, ComputedStyle, DisplayMode, StyleEngine, TableLayout,
    VerticalAlign,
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
fn table_display_values_parse() {
    assert_eq!(compute("#x { display: table }").display, DisplayMode::Table);
    assert_eq!(
        compute("#x { display: inline-table }").display,
        DisplayMode::InlineTable
    );
    assert_eq!(
        compute("#x { display: table-row }").display,
        DisplayMode::TableRow
    );
    assert_eq!(
        compute("#x { display: table-cell }").display,
        DisplayMode::TableCell
    );
    assert_eq!(
        compute("#x { display: table-header-group }").display,
        DisplayMode::TableHeaderGroup
    );
    assert_eq!(
        compute("#x { display: table-row-group }").display,
        DisplayMode::TableRowGroup
    );
    assert_eq!(
        compute("#x { display: table-footer-group }").display,
        DisplayMode::TableFooterGroup
    );
}

#[test]
fn unsupported_table_related_display_values_are_invalid() {
    // A div falls back to Block from the UA table; these values never win.
    for value in ["table-caption", "contents", "flow-root", "table-column"] {
        let s = compute(&format!("#x {{ display: {} }}", value));
        assert_eq!(s.display, DisplayMode::Block, "value: {}", value);
    }
}

#[test]
fn ua_default_table_elements_map_to_table_displays() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let table = el(&mut doc, "table", "t", body);
    let thead = el(&mut doc, "thead", "th", table);
    let tbody = el(&mut doc, "tbody", "tb", table);
    let tfoot = el(&mut doc, "tfoot", "tf", table);
    let tr = el(&mut doc, "tr", "tr", tbody);
    let td = el(&mut doc, "td", "td", tr);
    let th = el(&mut doc, "th", "th", thead);

    let engine = StyleEngine::new();
    assert_eq!(engine.compute(&doc, table).display, DisplayMode::Table);
    assert_eq!(
        engine.compute(&doc, thead).display,
        DisplayMode::TableHeaderGroup
    );
    assert_eq!(
        engine.compute(&doc, tbody).display,
        DisplayMode::TableRowGroup
    );
    assert_eq!(
        engine.compute(&doc, tfoot).display,
        DisplayMode::TableFooterGroup
    );
    assert_eq!(engine.compute(&doc, tr).display, DisplayMode::TableRow);
    assert_eq!(engine.compute(&doc, td).display, DisplayMode::TableCell);
    assert_eq!(engine.compute(&doc, th).display, DisplayMode::TableCell);

    // Author declarations still cascade over the UA defaults.
    let parsed = parse_stylesheet("table { display: inline-table } td { display: block }");
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(
        engine.compute(&doc, table).display,
        DisplayMode::InlineTable
    );
    assert_eq!(engine.compute(&doc, td).display, DisplayMode::Block);
}

#[test]
fn border_collapse_values_and_initial() {
    assert_eq!(
        compute("#x { border-collapse: collapse }").border_collapse,
        BorderCollapse::Collapse
    );
    assert_eq!(
        compute("#x { border-collapse: separate }").border_collapse,
        BorderCollapse::Separate
    );
    assert_eq!(
        compute("#x { color: red }").border_collapse,
        BorderCollapse::Separate
    );
    assert_eq!(
        compute("#x { border-collapse: bogus }").border_collapse,
        BorderCollapse::Separate
    );
}

#[test]
fn border_spacing_one_or_two_lengths_and_initial() {
    assert_eq!(
        compute("#x { border-spacing: 4px }").border_spacing,
        BorderSpacing {
            horizontal: 4.0,
            vertical: 4.0,
        }
    );
    assert_eq!(
        compute("#x { border-spacing: 3px 7px }").border_spacing,
        BorderSpacing {
            horizontal: 3.0,
            vertical: 7.0,
        }
    );
    assert_eq!(
        compute("#x { border-spacing: 0 }").border_spacing,
        BorderSpacing::default()
    );
    assert_eq!(
        compute("#x { border-spacing: 2em 1rem }").border_spacing,
        BorderSpacing {
            horizontal: 32.0,
            vertical: 16.0,
        }
    );
    assert_eq!(
        compute("#x { color: red }").border_spacing,
        BorderSpacing::default()
    );
}

#[test]
fn border_spacing_invalid_values_fall_through() {
    for value in ["10%", "-2px", "1px 2px 3px", "auto", "calc(1px + 2px)"] {
        assert_eq!(
            compute(&format!("#x {{ border-spacing: {} }}", value)).border_spacing,
            BorderSpacing::default(),
            "value: {}",
            value
        );
    }
}

#[test]
fn table_layout_values_and_initial() {
    assert_eq!(
        compute("#x { table-layout: fixed }").table_layout,
        TableLayout::Fixed
    );
    assert_eq!(
        compute("#x { table-layout: auto }").table_layout,
        TableLayout::Auto
    );
    assert_eq!(compute("#x { color: red }").table_layout, TableLayout::Auto);
    assert_eq!(
        compute("#x { table-layout: fixed; table-layout: bogus }").table_layout,
        TableLayout::Fixed
    );
}

#[test]
fn vertical_align_values_and_initial() {
    assert_eq!(
        compute("#x { vertical-align: top }").vertical_align,
        VerticalAlign::Top
    );
    assert_eq!(
        compute("#x { vertical-align: middle }").vertical_align,
        VerticalAlign::Middle
    );
    assert_eq!(
        compute("#x { vertical-align: bottom }").vertical_align,
        VerticalAlign::Bottom
    );
    assert_eq!(
        compute("#x { vertical-align: baseline }").vertical_align,
        VerticalAlign::Baseline
    );
    assert_eq!(
        compute("#x { color: red }").vertical_align,
        VerticalAlign::Baseline
    );
    // Sub/super/lengths are Planned: invalid declarations, never faked.
    for value in ["sub", "super", "3px", "50%"] {
        assert_eq!(
            compute(&format!("#x {{ vertical-align: {} }}", value)).vertical_align,
            VerticalAlign::Baseline,
            "value: {}",
            value
        );
    }
}

#[test]
fn table_properties_are_non_inherited_but_explicit_inherit_works() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let parent = el(&mut doc, "table", "p", body);
    let child = el(&mut doc, "td", "c", parent);
    let parsed = parse_stylesheet(
        "#p { border-collapse: collapse; border-spacing: 5px 9px; table-layout: fixed; vertical-align: bottom }",
    );
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet.clone());

    // td inherits neither display nor the four new non-inherited properties.
    let inherited = engine.compute(&doc, child);
    assert_eq!(inherited.border_collapse, BorderCollapse::Separate);
    assert_eq!(inherited.border_spacing, BorderSpacing::default());
    assert_eq!(inherited.table_layout, TableLayout::Auto);
    assert_eq!(inherited.vertical_align, VerticalAlign::Baseline);

    let parsed2 = parse_stylesheet(
        "#c { border-collapse: inherit; border-spacing: inherit; table-layout: inherit; vertical-align: inherit }",
    );
    assert!(parsed2.errors.is_empty());
    let mut engine2 = StyleEngine::new();
    engine2.add_stylesheet(parsed.stylesheet.clone());
    engine2.add_stylesheet(parsed2.stylesheet);
    let child = engine2.compute(&doc, child);
    assert_eq!(child.border_collapse, BorderCollapse::Collapse);
    assert_eq!(
        child.border_spacing,
        BorderSpacing {
            horizontal: 5.0,
            vertical: 9.0,
        }
    );
    assert_eq!(child.table_layout, TableLayout::Fixed);
    assert_eq!(child.vertical_align, VerticalAlign::Bottom);
}

#[test]
fn cascade_specificity_and_order_apply_to_table_properties() {
    assert_eq!(
        compute("#x { table-layout: fixed } div { table-layout: auto }").table_layout,
        TableLayout::Fixed
    );
    assert_eq!(
        compute("div { border-collapse: collapse } #x { border-collapse: separate }")
            .border_collapse,
        BorderCollapse::Separate
    );
    assert_eq!(
        compute("#x { border-spacing: 2px 4px; border-spacing: 6px }").border_spacing,
        BorderSpacing {
            horizontal: 6.0,
            vertical: 6.0,
        }
    );
    assert_eq!(
        compute("#x { vertical-align: top !important; vertical-align: bottom }").vertical_align,
        VerticalAlign::Top
    );
}

#[test]
fn custom_properties_substitute_into_table_properties() {
    assert_eq!(
        compute("#x { --m: 6px 2px; border-spacing: var(--m) }").border_spacing,
        BorderSpacing {
            horizontal: 6.0,
            vertical: 2.0,
        }
    );
    assert_eq!(
        compute("#x { --t: fixed; table-layout: var(--t) }").table_layout,
        TableLayout::Fixed
    );
}
