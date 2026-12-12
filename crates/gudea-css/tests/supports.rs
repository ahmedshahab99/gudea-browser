//! Integration tests for `@supports`: the public `SupportsCondition` API,
//! `@supports` at-rule integration (additive `AtRule::supports`), canonical
//! serialization and documented error recovery.

use gudea_css::{
    parse_stylesheet, parse_supports_condition, parse_supports_condition_from_str, AtRuleBlock,
    Rule, SupportsCondition, SupportsDecl, Token,
};

fn cond(css: &str) -> SupportsCondition {
    parse_supports_condition_from_str(css).unwrap_or_else(|e| panic!("parse {:?}: {}", css, e))
}

fn assert_fixed(src: &str) {
    let first = cond(src);
    let rendered = first.to_css();
    assert_eq!(rendered, src, "canonical serialization changed {:?}", src);
    let second = cond(&rendered);
    assert_eq!(
        first, second,
        "AST changed across {:?} -> {:?}",
        src, rendered
    );
    assert_eq!(rendered, second.to_css());
}

fn supports_at_rule(css: &str) -> gudea_css::AtRule {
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

#[test]
fn single_declaration_condition() {
    let c = cond("(display: grid)");
    assert_eq!(
        c,
        SupportsCondition::Decl(SupportsDecl {
            property: "display".into(),
            value: vec![Token::Ident("grid".into())],
        })
    );
    assert_fixed("(display: grid)");
}

#[test]
fn not_condition() {
    assert!(matches!(
        cond("not (display: grid)"),
        SupportsCondition::Not(_)
    ));
    assert_fixed("not (display: grid)");
}

#[test]
fn and_condition_is_left_associative() {
    let c = cond("(a: 1) and (b: 2) and (c: 3)");
    match c {
        SupportsCondition::And(left, right) => {
            assert!(matches!(*left, SupportsCondition::And(_, _)));
            assert!(matches!(*right, SupportsCondition::Decl(_)));
        }
        other => panic!("expected and-condition, got {:?}", other),
    }
    assert_fixed("(a: 1) and (b: 2) and (c: 3)");
}

#[test]
fn or_condition_is_left_associative() {
    let c = cond("(a: 1) or (b: 2) or (c: 3)");
    match c {
        SupportsCondition::Or(left, right) => {
            assert!(matches!(*left, SupportsCondition::Or(_, _)));
            assert!(matches!(*right, SupportsCondition::Decl(_)));
        }
        other => panic!("expected or-condition, got {:?}", other),
    }
    assert_fixed("(a: 1) or (b: 2) or (c: 3)");
}

#[test]
fn and_binds_tighter_than_or() {
    let c = cond("(a: 1) or (b: 2) and (c: 3)");
    match c {
        SupportsCondition::Or(_, right) => {
            assert!(matches!(*right, SupportsCondition::And(_, _)));
        }
        other => panic!("expected or-condition, got {:?}", other),
    }
    assert_fixed("(a: 1) or (b: 2) and (c: 3)");
}

#[test]
fn not_binds_tighter_than_and() {
    let c = cond("not (a: 1) and (b: 2)");
    match c {
        SupportsCondition::And(left, _) => {
            assert!(matches!(*left, SupportsCondition::Not(_)));
        }
        other => panic!("expected and-condition, got {:?}", other),
    }
    assert_fixed("not (a: 1) and (b: 2)");
}

#[test]
fn parenthesized_nested_conditions() {
    assert_fixed("((display: grid) and (color: red))");
    assert_fixed("not ((display: grid) or (color: red))");
    assert_fixed("((a: 1))");
    assert!(matches!(cond("((a: 1))"), SupportsCondition::Nested(_)));
}

#[test]
fn numeric_values_keep_verbatim_representations() {
    assert_fixed("(width: 0800.50px)");
    assert_fixed("(min-resolution: 2dppx)");
    assert_fixed("(opacity: 0.50)");
}

#[test]
fn functional_values_are_kept_as_component_tokens() {
    assert_fixed("(margin: calc(1px + 2px))");
    assert_fixed("(grid-template-columns: repeat(2, 50%) 1fr)");
    assert_fixed("(width: min(1px, 2px))");
}

#[test]
fn string_values_round_trip() {
    assert_fixed("(content: \"a\\\"b\")");
    assert_fixed("(font-family: \"A B\")");
}

#[test]
fn keywords_are_case_insensitive_but_names_are_preserved() {
    let c = cond("NOT (DISPLAY: GRID) AND (COLOR: RED)");
    assert_eq!(c.to_css(), "not (DISPLAY: GRID) and (COLOR: RED)");
    assert_eq!(cond(&c.to_css()), c);
}

#[test]
fn at_rule_stores_structured_ast_and_raw_prelude() {
    let at = supports_at_rule("@supports (display: grid) { a { color: red } }");
    assert_eq!(at.name, "supports");
    assert_eq!(at.prelude, "(display: grid)");
    assert_eq!(at.supports, Some(cond("(display: grid)")));
    assert!(at.media.is_none());
    match at.block {
        AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 1),
        other => panic!("expected nested rules, got {:?}", other),
    }
}

#[test]
fn complex_supports_prelude_attach_and_serialization() {
    let css =
        "@supports not (display: grid) and ((color: red) or (width: 10px)) { a { color: red } }";
    let at = supports_at_rule(css);
    assert_eq!(at.supports, Some(cond(&at.prelude)));
    assert!(
        at.to_css()
            .starts_with(&format!("@supports {}", at.prelude)),
        "serialization must use the raw prelude"
    );
    let first = parse_stylesheet(css).stylesheet.to_css();
    let second = parse_stylesheet(&first);
    assert!(
        second.errors.is_empty(),
        "reparse errors: {:?}",
        second.errors
    );
    assert_eq!(first, second.stylesheet.to_css());
}

#[test]
fn malformed_prelude_records_error_and_recovery_keeps_other_rules() {
    let parsed = parse_stylesheet(
        "@supports (display) { a { color: red } } b { color: blue } @supports (width: 1px) { i { color: green } }",
    );
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.message.contains("@supports")),
        "expected a @supports error, got {:?}",
        parsed.errors
    );
    assert_eq!(parsed.stylesheet.rules.len(), 3);
    match &parsed.stylesheet.rules[0] {
        Rule::At(at) => assert!(at.supports.is_none()),
        _ => panic!("expected an at-rule"),
    }
    match &parsed.stylesheet.rules[2] {
        Rule::At(at) => assert!(at.supports.is_some()),
        _ => panic!("expected an at-rule"),
    }
    let s1 = parsed.stylesheet.to_css();
    assert_eq!(parse_stylesheet(&s1).stylesheet.to_css(), s1);
}

#[test]
fn unsupported_supports_features_are_rejected() {
    for src in [
        "selector(:has(*))",
        "font-tech(color-COLRv1)",
        "(display: grid) and selector(:focus-visible)",
        "",
        "(display)",
        "(display: )",
        "(display: grid",
        "not",
        "(display: grid);",
    ] {
        assert!(
            parse_supports_condition_from_str(src).is_err(),
            "{:?} should be rejected",
            src
        );
    }
}

#[test]
fn token_slice_entry_point_matches_text_entry_point() {
    let src = "(display: grid) and (color: red)";
    let tokens = gudea_css::Tokenizer::tokenize(src).tokens;
    assert_eq!(parse_supports_condition(&tokens).unwrap(), cond(src));
}

#[test]
fn supports_error_display_contains_position() {
    let e = parse_supports_condition_from_str("(a: 1) and").unwrap_err();
    assert!(e.to_string().contains("byte"));
    assert!(e.position > 0);
}
