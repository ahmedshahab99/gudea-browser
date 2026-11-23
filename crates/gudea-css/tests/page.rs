//! End-to-end tests for structured `@page` data in the stylesheet AST.
//! Serialization stays verbatim (fixed point); the structured view is additive.

use gudea_css::{parse_stylesheet, PageRule, PageSize, Rule};

fn sheet(css: &str) -> gudea_css::Stylesheet {
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    parsed.stylesheet
}

fn first_page(css: &str) -> PageRule {
    let stylesheet = sheet(css);
    let rules = stylesheet.page_rules();
    (*rules.first().expect("a @page rule")).clone()
}

#[test]
fn at_page_rule_is_exposed_as_structured_data() {
    let rule = first_page("@page { size: A4; margin: 1cm }");
    assert_eq!(rule.selector, "");
    assert_eq!(rule.size, Some(PageSize::Named("a4".into())));
    assert_eq!(rule.margin.top.as_deref(), Some("1cm"));
}

#[test]
fn at_page_selector_is_preserved_as_data() {
    assert_eq!(first_page("@page :left { margin: 2cm }").selector, ":left");
    assert_eq!(
        first_page("@page :right { margin: 2cm }").selector,
        ":right"
    );
    assert_eq!(first_page("@page cover { size: letter }").selector, "cover");
}

#[test]
fn margin_shorthand_expands_four_edges() {
    let rule = first_page("@page { margin: 1cm 2cm 3cm 4cm }");
    assert_eq!(rule.margin.top.as_deref(), Some("1cm"));
    assert_eq!(rule.margin.right.as_deref(), Some("2cm"));
    assert_eq!(rule.margin.bottom.as_deref(), Some("3cm"));
    assert_eq!(rule.margin.left.as_deref(), Some("4cm"));
}

#[test]
fn margin_two_and_three_value_forms() {
    let two = first_page("@page { margin: 1cm 2cm }");
    assert_eq!(two.margin.top.as_deref(), Some("1cm"));
    assert_eq!(two.margin.right.as_deref(), Some("2cm"));
    assert_eq!(two.margin.bottom.as_deref(), Some("1cm"));
    assert_eq!(two.margin.left.as_deref(), Some("2cm"));
    let three = first_page("@page { margin: 1cm 2cm 3cm }");
    assert_eq!(three.margin.bottom.as_deref(), Some("3cm"));
    assert_eq!(three.margin.left.as_deref(), Some("2cm"));
}

#[test]
fn margin_longhands_are_recognized() {
    let rule = first_page("@page { margin-top: 1cm; margin-left: 4mm }");
    assert_eq!(rule.margin.top.as_deref(), Some("1cm"));
    assert_eq!(rule.margin.left.as_deref(), Some("4mm"));
    assert_eq!(rule.margin.right, None);
}

#[test]
fn explicit_size_lengths_and_orientation() {
    let rule = first_page("@page { size: 210mm 297mm portrait }");
    assert_eq!(
        rule.size,
        Some(PageSize::Portrait(Box::new(PageSize::Lengths {
            width: "210mm".into(),
            height: "297mm".into(),
        })))
    );
}

#[test]
fn size_auto_is_represented() {
    assert_eq!(
        first_page("@page { size: auto }").size,
        Some(PageSize::Auto)
    );
}

#[test]
fn at_page_with_no_recognized_descriptors_has_no_data() {
    let sheet = sheet("@page { color: red }");
    assert!(sheet.page_rules().is_empty());
}

#[test]
fn page_rules_are_in_source_order() {
    let sheet = sheet("@page :left { size: a4 } @page :right { size: letter }");
    let rules = sheet.page_rules();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].selector, ":left");
    assert_eq!(rules[1].selector, ":right");
}

#[test]
fn serialization_is_a_fixed_point_with_at_page() {
    let css = "@page :left { size: A4 landscape; margin: 1cm 2cm } a { color: red }";
    let first = sheet(css);
    let serialized = first.to_css();
    let second = sheet(&serialized);
    assert_eq!(first, second);
    assert_eq!(second.to_css(), serialized);
}

#[test]
fn at_page_remains_an_at_rule_in_the_ast() {
    let sheet = sheet("@page { size: A4 }");
    assert!(matches!(
        sheet.rules.first(),
        Some(Rule::At(at)) if at.name == "page" && at.page.is_some()
    ));
}

#[test]
fn nested_at_page_is_collected() {
    let sheet = sheet("@media print { @page { size: A4 } }");
    assert_eq!(sheet.page_rules().len(), 1);
}
