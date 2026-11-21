//! Integration tests for the structured math-expression subset: the public
//! `MathExpr` API, stylesheet integration (additive `Declaration::math`),
//! exact serialization and documented error recovery.

use gudea_css::{
    parse_math_expr, parse_math_expr_from_tokens, parse_stylesheet, Declaration, MathExpr, Rule,
    Token, Tokenizer,
};

fn math(src: &str) -> MathExpr {
    parse_math_expr(src).unwrap_or_else(|e| panic!("parse {:?}: {}", src, e))
}

fn assert_fixed(src: &str) {
    let first = math(src);
    let rendered = first.to_css();
    assert_eq!(rendered, src, "canonical serialization changed {:?}", src);
    let second = math(&rendered);
    assert_eq!(
        first, second,
        "AST changed across {:?} -> {:?}",
        src, rendered
    );
    assert_eq!(rendered, second.to_css());
}

fn declaration(css: &str) -> Declaration {
    let parsed = parse_stylesheet(css);
    assert!(
        parsed.errors.is_empty(),
        "unexpected errors: {:?}",
        parsed.errors
    );
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => q.declarations[0].clone(),
        _ => panic!("expected a qualified rule"),
    }
}

#[test]
fn calc_produces_structured_subtraction() {
    let expr = math("calc(100% - 2em)");
    match expr {
        MathExpr::Calc(inner) => match *inner {
            MathExpr::Sub(a, b) => {
                assert_eq!(
                    *a,
                    MathExpr::Percentage {
                        value: 100.0,
                        repr: "100".into()
                    }
                );
                assert_eq!(
                    *b,
                    MathExpr::Dimension {
                        value: 2.0,
                        repr: "2".into(),
                        unit: "em".into()
                    }
                );
            }
            other => panic!("expected subtraction, got {:?}", other),
        },
        other => panic!("expected calc, got {:?}", other),
    }
}

#[test]
fn multiplication_binds_tighter_than_addition() {
    let expr = math("calc(1px + 2px * 3)");
    match expr {
        MathExpr::Calc(inner) => match *inner {
            MathExpr::Add(_, rhs) => assert!(matches!(*rhs, MathExpr::Mul(_, _))),
            other => panic!("expected addition, got {:?}", other),
        },
        other => panic!("expected calc, got {:?}", other),
    }
    assert_fixed("calc(1px + 2px * 3)");
}

#[test]
fn min_max_clamp_have_distinct_ast_nodes() {
    match math("min(1px, 2px, 3px)") {
        MathExpr::Min(args) => assert_eq!(args.len(), 3),
        other => panic!("expected min, got {:?}", other),
    }
    match math("max(1px, 2px)") {
        MathExpr::Max(args) => assert_eq!(args.len(), 2),
        other => panic!("expected max, got {:?}", other),
    }
    match math("clamp(1px, 2vw, 3px)") {
        MathExpr::Clamp(a, b, c) => {
            assert!(matches!(*a, MathExpr::Dimension { .. }));
            assert!(matches!(*b, MathExpr::Dimension { .. }));
            assert!(matches!(*c, MathExpr::Dimension { .. }));
        }
        other => panic!("expected clamp, got {:?}", other),
    }
    assert_fixed("min(1px, 2px, 3px)");
    assert_fixed("max(1px, 2px)");
    assert_fixed("clamp(1px, 2vw, 3px)");
}

#[test]
fn deeply_nested_functions_round_trip() {
    assert_fixed("calc(100% - min(10px, max(2em, 1vw)))");
    assert_fixed("clamp(0px, calc(50% - 2px), 80vw)");
    assert_fixed("max(min(1px, 2px), calc(3px / 2))");
}

#[test]
fn parenthesized_groups_round_trip() {
    assert_fixed("calc((1em + 2em) * 3)");
    assert_fixed("calc(2 * (100% - 1px) / 3)");
    assert!(matches!(math("(1 + 2)"), MathExpr::Group(_)));
}

#[test]
fn numeric_representations_are_verbatim() {
    assert_fixed("calc(1.50px + 2e1px)");
    assert_fixed("calc(0800.50% - 0.5em)");
    assert_eq!(
        math("1.50"),
        MathExpr::Number {
            value: 1.5,
            repr: "1.50".into()
        }
    );
}

#[test]
fn parser_attaches_math_ast_to_declaration() {
    let decl = declaration("a { width: calc(100% - 2em) }");
    assert_eq!(decl.name, "width");
    assert_eq!(decl.value_raw, "calc(100% - 2em)");
    assert!(matches!(decl.math, Some(MathExpr::Calc(_))));
    assert_eq!(decl.math.as_ref().unwrap().to_css(), "calc(100% - 2em)");
    assert_eq!(
        decl.value[0],
        Token::Function("calc".into()),
        "component tokens are still kept verbatim"
    );
}

#[test]
fn other_values_have_no_math_ast() {
    let parsed = parse_stylesheet("a { color: red; background: url(x); margin: calc(1px + 2px) }");
    let decls = match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => &q.declarations,
        _ => panic!("expected a qualified rule"),
    };
    assert!(decls[0].math.is_none());
    assert!(decls[1].math.is_none());
    assert!(decls[2].math.is_some());
}

#[test]
fn custom_properties_are_never_math_parsed() {
    // `var()` inside a custom property is not a math function: no error and
    // no AST must be produced (custom properties are opaque text).
    let decl = declaration("a { --x: calc(var(--y) + 1px) }");
    assert!(decl.is_custom_property);
    assert!(decl.math.is_none());
    assert_eq!(decl.value_raw, "calc(var(--y) + 1px)");
}

#[test]
fn malformed_math_records_error_but_keeps_the_rule() {
    let parsed = parse_stylesheet("a { width: calc(1px +) } b { color: red }");
    assert!(
        parsed.errors.iter().any(|e| e.message.contains("math")),
        "expected a math error, got {:?}",
        parsed.errors
    );
    assert_eq!(parsed.stylesheet.rules.len(), 2);
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => {
            assert_eq!(q.declarations.len(), 1);
            assert!(q.declarations[0].math.is_none());
            assert_eq!(q.declarations[0].value_raw, "calc(1px +)");
        }
        _ => panic!("expected a qualified rule"),
    }
}

#[test]
fn unsupported_math_functions_are_rejected() {
    for src in [
        "calc(sin(1px))",
        "calc(pow(2, 3))",
        "calc(pi)",
        "sqrt(4px)",
        "calc(1px + abs(2px))",
    ] {
        assert!(
            parse_math_expr(src).is_err(),
            "{:?} should be rejected",
            src
        );
    }
    let parsed = parse_stylesheet("a { width: calc(sin(1px)) }");
    assert!(!parsed.errors.is_empty());
    assert_eq!(
        parsed.stylesheet.to_css(),
        "a { width: calc(sin(1px)) }",
        "raw value is still preserved verbatim"
    );
}

#[test]
fn spacing_rules_are_enforced_in_stylesheet_values() {
    // `+` without whitespace yields two adjacent numeric tokens, which the
    // structured grammar rejects while the raw declaration is kept.
    let parsed = parse_stylesheet("a { width: calc(1px+2px) }");
    assert!(!parsed.errors.is_empty());
    let decl = match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => &q.declarations[0],
        _ => panic!("expected a qualified rule"),
    };
    assert!(decl.math.is_none());
    assert_eq!(decl.value_raw, "calc(1px+2px)");
}

#[test]
fn stylesheet_serialization_is_a_fixed_point_with_math() {
    for css in [
        "a { width: calc(100% - 2em) }",
        "a { width: min(10px, 2vw); height: max(1px, calc(2px * 3)) }",
        "a { margin: clamp(1rem, 2vw + 1rem, 3rem) }",
        "@media (min-width: 100px) { a { width: calc((1em + 2em) * 3) } }",
    ] {
        let first = parse_stylesheet(css);
        assert!(
            first.errors.is_empty(),
            "errors for {:?}: {:?}",
            css,
            first.errors
        );
        let s1 = first.stylesheet.to_css();
        let second = parse_stylesheet(&s1);
        assert!(
            second.errors.is_empty(),
            "reparse errors for {:?}: {:?}",
            css,
            second.errors
        );
        assert_eq!(s1, second.stylesheet.to_css());
        assert_eq!(
            first.stylesheet, second.stylesheet,
            "AST not stable for {:?}",
            css
        );
    }
}

#[test]
fn token_slice_entry_point_works_on_declaration_values() {
    let decl = declaration("a { width: calc(1px + 2px) }");
    let tokens: Vec<_> = Tokenizer::tokenize(&decl.value_raw)
        .tokens
        .into_iter()
        .collect();
    let ast = parse_math_expr_from_tokens(&tokens).expect("valid math tokens");
    assert_eq!(ast.to_css(), "calc(1px + 2px)");
    assert_eq!(ast, decl.math.unwrap());
}

#[test]
fn math_error_display_contains_position() {
    let e = parse_math_expr("calc(1px + sin(2px))").unwrap_err();
    let text = e.to_string();
    assert!(text.contains("byte"));
    assert!(e.position > 0);
}
