//! Integration tests for modern CSS organization features: CSS Nesting,
//! `@layer`, `@container` and `:has()`. Only parsing, AST shape, specificity
//! and serialization are covered here — no cascade or query evaluation.

use gudea_css::{
    parse_selectors, parse_stylesheet, AtRuleBlock, Combinator, ContainerCondition,
    ContainerFeature, ContainerQuery, ContainerValue, LayerPrelude, NestedRule, ParsedStylesheet,
    PseudoClass, RelativeSelector, Rule, SelectorList, SimpleSelector,
};

fn parse(css: &str) -> ParsedStylesheet {
    parse_stylesheet(css)
}

/// Assert parse → serialize → parse → serialize is a fixed point with no
/// errors on either pass (used for well-formed input only).
fn fixed(css: &str) {
    let first = parse(css);
    assert!(
        first.errors.is_empty(),
        "errors for {:?}: {:?}",
        css,
        first.errors
    );
    let s1 = first.stylesheet.to_css();
    let second = parse(&s1);
    assert!(
        second.errors.is_empty(),
        "reparse errors for {:?} -> {:?}: {:?}",
        css,
        s1,
        second.errors
    );
    assert_eq!(s1, second.stylesheet.to_css());
    assert_eq!(first.stylesheet, second.stylesheet);
}

// ---- CSS Nesting ---------------------------------------------------------

#[test]
fn nesting_fixed_points_all_forms() {
    fixed("a { color: red; & .child { color: blue } }");
    fixed("a { &:hover { color: red } .child { color: blue } }");
    fixed(".parent { & > a { color: red } }");
    fixed("a { & b { & c { color: red } } }");
    fixed("a { & { color: red } }");
}

#[test]
fn nested_style_rule_ast_is_structured() {
    let parsed = parse("a { color: red; & .child { color: blue } }");
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(outer) => {
            assert_eq!(outer.selector_list.to_css(), "a");
            assert_eq!(outer.declarations.len(), 1);
            assert_eq!(outer.nested_rules.len(), 1);
            match &outer.nested_rules[0] {
                NestedRule::Style(inner) => {
                    assert_eq!(inner.selector_list.to_css(), "& .child");
                    assert_eq!(inner.declarations[0].name, "color");
                    assert!(inner.nested_rules.is_empty());
                }
                other => panic!("expected nested style rule, got {:?}", other),
            }
        }
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn nested_at_rule_ast_is_structured() {
    let parsed = parse("a { color: red; @media screen { b { color: blue } } }");
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(outer) => match &outer.nested_rules[0] {
            NestedRule::At(at) => {
                assert_eq!(at.name, "media");
                assert_eq!(at.prelude, "screen");
                match &at.block {
                    AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 1),
                    other => panic!("expected nested rules, got {:?}", other),
                }
            }
            other => panic!("expected nested at-rule, got {:?}", other),
        },
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn nested_specificity_is_computed_by_existing_rules() {
    let parsed = parse(".parent { & #id .child { color: red } }");
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(outer) => match &outer.nested_rules[0] {
            NestedRule::Style(inner) => {
                // `.parent` contributes (0,1,0); the nested selector adds
                // `#id` (1,0,0) and `.child` (0,1,0) → (1,2,0).
                assert_eq!(
                    inner
                        .selector_list
                        .specificity_with_parent(&outer.selector_list),
                    (1, 2, 0)
                );
                // Without the parent, `&` contributes zero.
                assert_eq!(inner.selector_list.specificity(), (1, 1, 0));
            }
            other => panic!("expected nested style rule, got {:?}", other),
        },
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn nesting_inside_at_rule_blocks() {
    fixed("@media screen { a { &:hover { color: red } } }");
    fixed("@layer theme { a { & .child { color: blue } } }");
    fixed("@container (min-width: 40em) { a { & b { color: red } } }");
}

#[test]
fn custom_property_braces_are_not_nested_rules() {
    let parsed = parse("a { --x: {a: b}; color: red }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => {
            assert_eq!(rule.declarations.len(), 2);
            assert_eq!(rule.declarations[0].name, "--x");
            assert_eq!(rule.declarations[0].value_raw, "{a: b}");
            assert!(rule.nested_rules.is_empty());
        }
        other => panic!("expected qualified rule, got {:?}", other),
    }
    fixed("a { --x: {a: b}; color: red }");

    let parsed = parse("a { --x : {a: b}; color: red }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => {
            assert_eq!(rule.declarations.len(), 2);
            assert!(rule.nested_rules.is_empty());
        }
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn empty_nested_blocks_serialize_exactly() {
    let parsed = parse("a { &:hover { } @media x { } }");
    assert!(parsed.errors.is_empty());
    assert_eq!(parsed.stylesheet.to_css(), "a { &:hover { } @media x { } }");
    fixed("a { &:hover { } @media x { } }");
}

// ---- @layer --------------------------------------------------------------

#[test]
fn layer_statement_ast_and_serialization() {
    let parsed = parse("@layer a, b, c;");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            assert_eq!(at.name, "layer");
            assert_eq!(at.prelude, "a, b, c");
            assert_eq!(
                at.layer,
                Some(LayerPrelude::Statement(vec![
                    "a".into(),
                    "b".into(),
                    "c".into()
                ]))
            );
            assert!(matches!(at.block, AtRuleBlock::None));
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
    assert_eq!(parsed.stylesheet.to_css(), "@layer a, b, c;");
    fixed("@layer a, b, c;");
}

#[test]
fn layer_block_ast_carries_nested_rules() {
    let parsed = parse("@layer theme { a { color: red } b { color: blue } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            assert_eq!(at.layer, Some(LayerPrelude::Block(Some("theme".into()))));
            match &at.block {
                AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 2),
                other => panic!("expected nested rules, got {:?}", other),
            }
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
    fixed("@layer theme { a { color: red } b { color: blue } }");
}

#[test]
fn anonymous_layer_block_has_no_name() {
    let parsed = parse("@layer { a { color: red } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert_eq!(at.layer, Some(LayerPrelude::Block(None))),
        other => panic!("expected at-rule, got {:?}", other),
    }
    assert_eq!(parsed.stylesheet.layer_order(), Vec::<String>::new());
    fixed("@layer { a { color: red } }");
}

#[test]
fn layer_order_is_first_appearance_in_source_order() {
    let parsed = parse("@layer reset, base; @layer theme { } @layer base; @layer utilities;");
    assert!(parsed.errors.is_empty());
    assert_eq!(
        parsed.stylesheet.layer_order(),
        vec!["reset", "base", "theme", "utilities"]
    );
}

#[test]
fn layer_order_walks_nested_rules() {
    let parsed = parse(
        "@layer base; a { @layer components; @media screen { @layer utilities; } } @layer base; @layer theme { }",
    );
    assert!(parsed.errors.is_empty());
    assert_eq!(
        parsed.stylesheet.layer_order(),
        vec!["base", "components", "utilities", "theme"]
    );
}

#[test]
fn layer_order_empty_without_at_layer() {
    assert!(
        parse("a { color: red } @media screen { b { color: blue } }")
            .stylesheet
            .layer_order()
            .is_empty()
    );
}

#[test]
fn malformed_layer_prelude_records_error_and_keeps_rule() {
    let parsed = parse("@layer a,; a { color: red }");
    assert!(!parsed.errors.is_empty());
    assert_eq!(parsed.stylesheet.rules.len(), 2);
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert!(at.layer.is_none()),
        other => panic!("expected at-rule, got {:?}", other),
    }
    // Serialization is still a fixed point because the raw prelude is kept.
    let s1 = parsed.stylesheet.to_css();
    assert_eq!(s1, parse(&s1).stylesheet.to_css());
}

// ---- @container ----------------------------------------------------------

#[test]
fn container_unnamed_prelude_ast() {
    let parsed = parse("@container (min-width: 40em) { a { color: red } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            assert_eq!(at.name, "container");
            let condition = at.container.as_ref().expect("container AST");
            assert_eq!(condition.name, None);
            match condition.query.as_ref().unwrap() {
                ContainerQuery::Feature(ContainerFeature { name, value }) => {
                    assert_eq!(name, "min-width");
                    assert_eq!(
                        value,
                        &Some(ContainerValue::Dimension {
                            value: 40.0,
                            repr: "40".into(),
                            unit: "em".into(),
                        })
                    );
                }
                other => panic!("expected feature, got {:?}", other),
            }
            match &at.block {
                AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 1),
                other => panic!("expected nested rules, got {:?}", other),
            }
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
}

#[test]
fn container_named_prelude_ast() {
    let parsed = parse("@container sidebar (min-width: 40em) { a { color: red } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            let condition = at.container.as_ref().expect("container AST");
            assert_eq!(condition.name.as_deref(), Some("sidebar"));
            assert!(condition.query.is_some());
            assert_eq!(condition.to_css(), "sidebar (min-width: 40em)");
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
    fixed("@container sidebar (min-width: 40em) { a { color: red } }");
}

#[test]
fn container_compound_condition_ast() {
    let parsed =
        parse("@container (min-width: 40em) and (not (orientation: portrait) or (width)) { }");
    // `not` inside a parenthesized condition is supported by the parser.
    assert!(parsed.errors.is_empty(), "errors: {:?}", parsed.errors);
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            let query = at.container.as_ref().unwrap().query.as_ref().unwrap();
            assert!(matches!(query, ContainerQuery::And(_, _)));
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
}

#[test]
fn container_name_only_prelude_ast() {
    let parsed = parse("@container sidebar { a { color: red } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            let condition: &ContainerCondition = at.container.as_ref().unwrap();
            assert_eq!(condition.name.as_deref(), Some("sidebar"));
            assert!(condition.query.is_none());
            assert_eq!(condition.to_css(), "sidebar");
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
    fixed("@container sidebar { a { color: red } }");
}

#[test]
fn container_empty_prelude_ast() {
    let parsed = parse("@container { a { color: red } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            let condition = at.container.as_ref().unwrap();
            assert_eq!(
                condition,
                &ContainerCondition {
                    name: None,
                    query: None
                }
            );
            assert_eq!(condition.to_css(), "");
        }
        other => panic!("expected at-rule, got {:?}", other),
    }
    fixed("@container { a { color: red } }");
}

#[test]
fn container_serialization_fixed_points() {
    fixed("@container (min-width: 40em) { a { color: red } }");
    fixed("@container (min-width: 40em) and (max-width: 60em) { a { color: red } }");
    fixed("@container (min-width: 40em) or (orientation: portrait) { a { color: red } }");
}

#[test]
fn malformed_container_prelude_records_error_and_keeps_rule() {
    let parsed = parse("@container (min-width 40em) { a { color: red } }");
    assert!(!parsed.errors.is_empty());
    assert_eq!(parsed.stylesheet.rules.len(), 1);
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert!(at.container.is_none()),
        other => panic!("expected at-rule, got {:?}", other),
    }
    let s1 = parsed.stylesheet.to_css();
    assert_eq!(s1, parse(&s1).stylesheet.to_css());
}

// ---- :has() --------------------------------------------------------------

#[test]
fn has_round_trips_in_stylesheet_rules() {
    fixed("a:has(.child) { color: red }");
    fixed("a:has(> .child) { color: red }");
    fixed("a:has(> .a, + .b, ~ .c, .d) { color: red }");
    fixed("ul:has(> li.active) > p::before { content: \"x\" }");
    fixed("@media screen { a:has(> img) { color: red } }");
}

#[test]
fn has_relative_selectors_ast_in_rule() {
    let parsed = parse("a:has(> .child, .desc) { color: red }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => match &rule.selector_list.0[0].first.0[1] {
            SimpleSelector::PseudoClass(PseudoClass::Has(list)) => {
                assert_eq!(list.0.len(), 2);
                assert_eq!(
                    list.0[0],
                    RelativeSelector {
                        leading_combinator: Some(Combinator::Child),
                        selector: parse_selectors(".child").unwrap().0[0].clone(),
                    }
                );
                assert_eq!(list.0[1].leading_combinator, None);
            }
            other => panic!("expected :has(), got {:?}", other),
        },
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn has_specificity_in_stylesheet_rules() {
    let parsed = parse("a:has(> #id, .cls) { color: red }");
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => {
            // `a` contributes (0,0,1); `:has()` contributes its most specific
            // argument `#id` → (1,0,0).
            assert_eq!(rule.selector_list.0[0].specificity(), (1, 0, 1));
        }
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn has_with_nesting_selector_round_trips() {
    fixed("a { &:has(> img) { color: red } }");
    fixed(".x:has(& > .y) { color: red }");
}

#[test]
fn malformed_has_drops_only_the_bad_rule() {
    let parsed = parse("a { color: red }\nb:has() { color: blue }\nc { color: green }");
    assert_eq!(parsed.stylesheet.rules.len(), 2);
    assert!(!parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => assert_eq!(rule.selector_list.to_css(), "a"),
        other => panic!("expected qualified rule, got {:?}", other),
    }
    match &parsed.stylesheet.rules[1] {
        Rule::Qualified(rule) => assert_eq!(rule.selector_list.to_css(), "c"),
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

// ---- combined / recovery -------------------------------------------------

#[test]
fn all_features_combined_end_to_end() {
    let css = concat!(
        "@layer reset, base;\n",
        "@layer theme { a:has(> img) { color: red } }\n",
        "@container sidebar (min-width: 40em) { b { &:hover { color: blue } } }\n",
        "c { color: green; @media screen { & .child { color: black } } }",
    );
    fixed(css);
    let parsed = parse(css);
    assert_eq!(
        parsed.stylesheet.layer_order(),
        vec!["reset", "base", "theme"]
    );
}

#[test]
fn malformed_nested_selector_records_error_and_keeps_valid_rules() {
    let parsed = parse("a { color: red; > > .bad { color: blue } .good { color: green } }");
    assert!(!parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(rule) => {
            assert_eq!(rule.declarations.len(), 1);
            assert_eq!(rule.nested_rules.len(), 1);
            match &rule.nested_rules[0] {
                NestedRule::Style(inner) => assert_eq!(inner.selector_list.to_css(), ".good"),
                other => panic!("expected nested style rule, got {:?}", other),
            }
        }
        other => panic!("expected qualified rule, got {:?}", other),
    }
}

#[test]
fn selector_list_ast_is_reexported_and_usable() {
    let list: SelectorList = parse_selectors("& .child, a:has(> img)").unwrap();
    assert_eq!(list.0.len(), 2);
    assert_eq!(list.to_css(), "& .child, a:has(> img)");
}
