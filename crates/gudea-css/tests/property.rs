//! Integration tests for `@property`: structured descriptor data on
//! `AtRule::property_rule`, `Stylesheet::property_rules`, canonical
//! serialization round-trip and documented error recovery.

use gudea_css::{parse_stylesheet, AtRuleBlock, PropertyRule, Rule};

fn property_at(css: &str) -> gudea_css::AtRule {
    let parsed = parse_stylesheet(css);
    assert!(
        parsed.errors.is_empty(),
        "unexpected errors: {:?}",
        parsed.errors
    );
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => (**at).clone(),
        _ => panic!("expected an at-rule"),
    }
}

fn assert_fixed(src: &str) {
    let first = parse_stylesheet(src);
    assert!(
        first.errors.is_empty(),
        "unexpected errors for {:?}: {:?}",
        src,
        first.errors
    );
    let s1 = first.stylesheet.to_css();
    let second = parse_stylesheet(&s1);
    assert!(
        second.errors.is_empty(),
        "reparse of {:?} produced errors: {:?}",
        s1,
        second.errors
    );
    assert_eq!(first.stylesheet, second.stylesheet);
    assert_eq!(s1, second.stylesheet.to_css());
}

#[test]
fn full_property_rule_is_structured_data() {
    let at = property_at(
        "@property --gap { syntax: \"<length>\"; inherits: false; initial-value: 0px }",
    );
    assert_eq!(at.name, "property");
    assert_eq!(at.prelude, "--gap");
    assert_eq!(
        at.property_rule,
        Some(PropertyRule {
            name: "--gap".into(),
            syntax: "<length>".into(),
            inherits: false,
            initial_value: Some("0px".into()),
        })
    );
    assert!(matches!(at.block, AtRuleBlock::Raw(_)));
}

#[test]
fn universal_syntax_without_initial_value() {
    let at = property_at("@property --x { syntax: \"*\"; inherits: true }");
    let rule = at.property_rule.expect("structured @property data");
    assert_eq!(rule.syntax, "*");
    assert!(rule.inherits);
    assert_eq!(rule.initial_value, None);
}

#[test]
fn descriptor_names_and_keywords_are_case_insensitive() {
    let at =
        property_at("@property --X { SYNTAX: \"<color>\"; INHERITS: TRUE; INITIAL-VALUE: Blue }");
    let rule = at.property_rule.expect("structured @property data");
    assert_eq!(rule.name, "--X", "custom name case is preserved");
    assert_eq!(rule.syntax, "<color>");
    assert!(rule.inherits);
    assert_eq!(rule.initial_value.as_deref(), Some("Blue"));
}

#[test]
fn stylesheet_round_trip_is_a_fixed_point() {
    assert_fixed("@property --gap { syntax: \"<length>\"; inherits: false; initial-value: 0px }");
    assert_fixed(
        "@property --c { syntax: \"<color>\"; inherits: true; initial-value: rgb(1, 2, 3) } \
         div { color: var(--c) }",
    );
    assert_fixed("@supports (display: grid) { div { width: 1px } }");
}

#[test]
fn property_rules_collects_top_level_and_nested_in_source_order() {
    let parsed = parse_stylesheet(
        "@property --a { syntax: \"*\"; inherits: true } \
         @media screen { @property --b { syntax: \"<number>\"; inherits: false; initial-value: 1 } } \
         @property --c { syntax: \"<length>\"; inherits: false; initial-value: 2px }",
    );
    assert!(parsed.errors.is_empty(), "errors: {:?}", parsed.errors);
    let names: Vec<&str> = parsed
        .stylesheet
        .property_rules()
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, vec!["--a", "--b", "--c"]);
}

#[test]
fn malformed_property_rule_records_error_and_is_not_registered() {
    for css in [
        "@property x { syntax: \"*\"; inherits: true }",
        "@property --x { inherits: true }",
        "@property --x { syntax: \"*\" }",
        "@property --x { syntax: *; inherits: true }",
        "@property --x { syntax: \"*\"; inherits: yes }",
        "@property --x;",
    ] {
        let parsed = parse_stylesheet(css);
        assert!(
            parsed
                .errors
                .iter()
                .any(|e| e.message.contains("@property")),
            "expected an @property error for {:?}, got {:?}",
            css,
            parsed.errors
        );
        match &parsed.stylesheet.rules[0] {
            Rule::At(at) => assert!(at.property_rule.is_none(), "{:?}", css),
            _ => panic!("expected an at-rule"),
        }
        assert!(parsed.stylesheet.property_rules().is_empty());
        // Serialization still round-trips (raw text is kept verbatim).
        let s1 = parsed.stylesheet.to_css();
        assert_eq!(parse_stylesheet(&s1).stylesheet.to_css(), s1);
    }
}

#[test]
fn unknown_descriptors_are_ignored_not_fatal() {
    let at = property_at("@property --x { syntax: \"*\"; inherits: false; made-up: 1px }");
    assert!(at.property_rule.is_some());
}
