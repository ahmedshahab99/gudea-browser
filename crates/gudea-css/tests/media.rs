//! Integration tests for the `@media` prelude AST and its canonical
//! serialization. All tests exercise the public `gudea-css` API.

use gudea_css::{
    parse_media_query_list_from_str, parse_stylesheet, AtRuleBlock, MediaCondition, MediaFeature,
    MediaModifier, MediaQueryList, MediaType, MediaValue, Rule,
};

fn list(css: &str) -> MediaQueryList {
    parse_media_query_list_from_str(css).unwrap_or_else(|e| panic!("parse {:?}: {}", css, e))
}

fn assert_ast_fixed_point(css: &str) {
    let first = list(css);
    let rendered = first.to_css();
    let second = list(&rendered);
    assert_eq!(
        first, second,
        "AST changed across {:?} -> {:?}",
        css, rendered
    );
    assert_eq!(rendered, second.to_css(), "serialization is not stable");
}

#[test]
fn media_type_variants_and_unknown() {
    assert_eq!(list("all").queries[0].media_type, Some(MediaType::All));
    assert_eq!(
        list("screen").queries[0].media_type,
        Some(MediaType::Screen)
    );
    assert_eq!(list("print").queries[0].media_type, Some(MediaType::Print));
    assert_eq!(
        list("braille").queries[0].media_type,
        Some(MediaType::Unknown("braille".into()))
    );
    assert_eq!(list("all").to_css(), "all");
    assert_eq!(list("SCREEN").to_css(), "screen");
}

#[test]
fn empty_prelude_is_empty_query_list() {
    let l = list("");
    assert!(l.queries.is_empty());
    assert_eq!(l.to_css(), "");
}

#[test]
fn not_and_only_modifiers() {
    let not = list("not screen").queries[0].clone();
    assert_eq!(not.modifier, Some(MediaModifier::Not));
    assert_eq!(not.media_type, Some(MediaType::Screen));
    assert_eq!(not.to_css(), "not screen");
    let only = list("only print").queries[0].clone();
    assert_eq!(only.modifier, Some(MediaModifier::Only));
    assert_eq!(only.to_css(), "only print");
}

#[test]
fn comma_separated_query_list() {
    let l = list("screen, print, (min-width: 800px)");
    assert_eq!(l.queries.len(), 3);
    assert_eq!(l.to_css(), "screen, print, (min-width: 800px)");
}

#[test]
fn min_and_max_width_features() {
    let min = list("(min-width: 800px)").queries[0].clone();
    assert_eq!(min.media_type, None);
    assert_eq!(
        min.condition,
        Some(MediaCondition::Feature(MediaFeature {
            name: "min-width".into(),
            value: Some(MediaValue::Dimension {
                value: 800.0,
                repr: "800".into(),
                unit: "px".into(),
            }),
        }))
    );
    let max = list("(max-width: 60rem)");
    assert_eq!(max.to_css(), "(max-width: 60rem)");
}

#[test]
fn orientation_feature() {
    let portrait = list("(orientation: portrait)");
    assert_eq!(
        portrait.queries[0].condition,
        Some(MediaCondition::Feature(MediaFeature {
            name: "orientation".into(),
            value: Some(MediaValue::Ident("portrait".into())),
        }))
    );
    assert_eq!(portrait.to_css(), "(orientation: portrait)");
    assert_eq!(
        list("(orientation: landscape)").to_css(),
        "(orientation: landscape)"
    );
}

#[test]
fn resolution_plain_number_and_dppx() {
    let plain = list("(min-resolution: 2)");
    assert_eq!(
        plain.queries[0].condition,
        Some(MediaCondition::Feature(MediaFeature {
            name: "min-resolution".into(),
            value: Some(MediaValue::Number {
                value: 2.0,
                repr: "2".into(),
            }),
        }))
    );
    let px = list("(min-resolution: 2px)");
    assert_eq!(px.to_css(), "(min-resolution: 2px)");
    let dppx = list("(min-resolution: 1.5dppx)");
    assert_eq!(dppx.to_css(), "(min-resolution: 1.5dppx)");
    assert_eq!(
        list("(max-resolution: 192dpi)").to_css(),
        "(max-resolution: 192dpi)"
    );
}

#[test]
fn and_condition_is_left_associative() {
    let l = list("screen and (min-width: 800px) and (orientation: portrait)");
    match &l.queries[0].condition {
        Some(MediaCondition::And(left, right)) => {
            assert!(matches!(left.as_ref(), MediaCondition::Feature(_)));
            assert!(
                matches!(right.as_ref(), MediaCondition::Feature(f) if f.name == "orientation")
            );
        }
        other => panic!("expected and-condition, got {:?}", other),
    }
    assert_eq!(
        l.to_css(),
        "screen and (min-width: 800px) and (orientation: portrait)"
    );
}

#[test]
fn boolean_context_feature_has_no_value() {
    let l = list("(color)");
    assert_eq!(
        l.queries[0].condition,
        Some(MediaCondition::Feature(MediaFeature {
            name: "color".into(),
            value: None,
        }))
    );
    assert_eq!(l.to_css(), "(color)");
}

#[test]
fn numeric_repr_is_preserved_for_exact_serialization() {
    let l = list("(min-width: 0800.50px)");
    assert_eq!(l.to_css(), "(min-width: 0800.50px)");
    assert_ast_fixed_point("(min-width: 0800.50px)");
}

#[test]
fn at_rule_stores_structured_ast_and_raw_prelude() {
    let parsed = parse_stylesheet("@media screen and (min-width: 100px) { a { color: red } }");
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => {
            assert_eq!(at.prelude, "screen and (min-width: 100px)");
            assert_eq!(at.media, Some(list("screen and (min-width: 100px)")));
            match &at.block {
                AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 1),
                other => panic!("expected nested rules, got {:?}", other),
            }
        }
        _ => panic!("expected at-rule"),
    }
}

#[test]
fn nested_media_rules_both_get_asts() {
    let parsed = parse_stylesheet("@media screen { @media print { a { color: red } } }");
    assert!(parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::At(outer) => {
            assert_eq!(outer.media, Some(list("screen")));
            match &outer.block {
                AtRuleBlock::Rules(inner) => match &inner[0] {
                    Rule::At(nested) => {
                        assert_eq!(nested.media, Some(list("print")));
                    }
                    _ => panic!("expected nested @media"),
                },
                _ => panic!("expected rules"),
            }
        }
        _ => panic!("expected at-rule"),
    }
    assert_ast_fixed_point("screen");
    assert_fixed_point_stylesheet("@media screen { @media print { a { color: red } } }");
}

fn assert_fixed_point_stylesheet(css: &str) {
    let one = parse_stylesheet(css);
    assert!(one.errors.is_empty());
    let s1 = one.stylesheet.to_css();
    let two = parse_stylesheet(&s1);
    assert!(two.errors.is_empty(), "reparse errors: {:?}", two.errors);
    assert_eq!(s1, two.stylesheet.to_css());
    assert_eq!(
        one.stylesheet, two.stylesheet,
        "AST not stable across round trip"
    );
}

#[test]
fn canonical_serializations_are_ast_fixed_points() {
    for css in [
        "all",
        "not screen",
        "only print",
        "screen, print",
        "(min-width: 800px)",
        "(max-width: 50rem)",
        "(min-resolution: 2dppx)",
        "screen and (min-width: 800px) and (orientation: landscape)",
        "not all and (max-width: 100px)",
        "(color)",
        "(min-resolution: 2)",
    ] {
        assert_ast_fixed_point(css);
    }
}

#[test]
fn stylesheet_fixed_point_with_media_preludes() {
    for css in [
        "@media screen { a { color: red } }",
        "@media screen and (min-width: 100px), print { a { color: red } b { margin: 0 } }",
        "@media (min-resolution: 2dppx) { a { width: 10px } }",
        "@media not all and (orientation: portrait) { a { display: none } }",
        "@media (color) { a { color: blue } }",
    ] {
        assert_fixed_point_stylesheet(css);
    }
}

#[test]
fn malformed_prelude_records_error_and_recovery_keeps_other_rules() {
    let parsed = parse_stylesheet(
        "@media screen and { a { color: red } } b { color: blue } @media screen { i { color: green } }",
    );
    assert!(
        parsed.errors.iter().any(|e| e.message.contains("@media")),
        "expected a media error, got {:?}",
        parsed.errors
    );
    assert_eq!(parsed.stylesheet.rules.len(), 3);
    // The malformed @media still keeps its nested rules in the AST (they are
    // excluded by the engine because `media` is None), and the other rules
    // survive unchanged.
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert!(at.media.is_none()),
        _ => panic!("expected at-rule"),
    }
    match &parsed.stylesheet.rules[1] {
        Rule::Qualified(q) => assert_eq!(q.selector_list.to_css(), "b"),
        _ => panic!("expected qualified rule"),
    }
    match &parsed.stylesheet.rules[2] {
        Rule::At(at) => assert!(at.media.is_some()),
        _ => panic!("expected at-rule"),
    }
    // Serialization still uses raw preludes and stays a fixed point.
    let s1 = parsed.stylesheet.to_css();
    assert_eq!(parse_stylesheet(&s1).stylesheet.to_css(), s1);
}

#[test]
fn functional_values_are_rejected_with_error() {
    let bad = [
        "(min-width: calc(1px))",
        "screen and (min-width: min(1px, 2px))",
    ];
    for css in bad {
        assert!(
            parse_media_query_list_from_str(css).is_err(),
            "{:?} should be rejected (calc is a non-goal)",
            css
        );
    }
    // A stylesheet with such a prelude records an error but keeps parsing.
    let parsed =
        parse_stylesheet("@media (min-width: calc(1px)) { a { color: red } } b { color: blue }");
    assert!(!parsed.errors.is_empty());
    assert_eq!(parsed.stylesheet.rules.len(), 2);
}

#[test]
fn media_ast_is_independent_of_at_rule_kind() {
    // `@supports`/`@container` keep nested rules but have no media AST.
    let parsed = parse_stylesheet("@supports (display: grid) { a { color: red } }");
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert!(at.media.is_none()),
        _ => panic!("expected at-rule"),
    }
    assert!(parsed.errors.is_empty());
}
