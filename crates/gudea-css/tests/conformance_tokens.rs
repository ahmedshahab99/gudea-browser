//! Table-driven conformance tests for CSS token kinds and value edge cases
//! that are implemented but were under-tested at the crate level.
//!
//! Everything here is asserted against the CSS Syntax Level 3 rules this
//! crate documents. The tables are intentionally explicit about the exact
//! token shape (including the verbatim numeric `repr`), because serialization
//! round-trips depend on it.

use gudea_css::token::{serialize_ident, serialize_string};
use gudea_css::{
    parse_math_expr, parse_selectors, AttrOp, CaseFlag, PseudoClass, SimpleSelector, Token,
    Tokenizer,
};

/// Tokenizes `source` and returns the token kinds (comments are dropped by the
/// tokenizer, their spans are kept separately).
fn tokens(source: &str) -> Vec<Token> {
    Tokenizer::tokenize(source)
        .tokens
        .into_iter()
        .map(|t| t.token)
        .collect()
}

fn errors(source: &str) -> usize {
    Tokenizer::tokenize(source).errors.len()
}

#[test]
fn url_tokens() {
    let table: &[(&str, Vec<Token>, usize)] = &[
        // Ordinary url token; the value is unescaped.
        ("url(x)", vec![Token::Url("x".into())], 0),
        ("url(\"x\")", vec![Token::Url("x".into())], 0),
        ("url( x )", vec![Token::Url("x".into())], 0),
        ("url()", vec![Token::Url(String::new())], 0),
        ("url( \"x\" )", vec![Token::Url("x".into())], 0),
        // Escapes unescape inside a url token.
        ("url(a\\)b)", vec![Token::Url("a)b".into())], 0),
        ("url(a\\ b)", vec![Token::Url("a b".into())], 0),
        // A space followed by a non-`)` is a bad url.
        ("url(a b)", vec![Token::BadUrl], 1),
        // Non-printable/quote characters are a bad url.
        ("url(a\"b)", vec![Token::BadUrl], 1),
        // EOF recovery: a url token is still produced, with an error.
        ("url(", vec![Token::Url(String::new())], 1),
        ("url(\\)", vec![Token::Url(")".into())], 1),
    ];
    for (source, expected, expected_errors) in table {
        assert_eq!(&tokens(source), expected, "tokenizing {source:?}");
        assert_eq!(
            errors(source),
            *expected_errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn bad_string_tokens() {
    // A newline terminates a string as `<bad-string>`, then tokenization
    // resumes in the normal way.
    let tokens_after_newline = tokens("\"a\nb\"");
    assert_eq!(
        tokens_after_newline.first(),
        Some(&Token::BadString),
        "a newline must produce a bad-string token"
    );
    assert!(errors("\"a\nb\"") >= 1);

    // EOF inside a string still yields the string token plus an error.
    assert_eq!(tokens("\"a"), vec![Token::String("a".into())]);
    assert_eq!(errors("\"a"), 1);
    assert_eq!(tokens("'a"), vec![Token::String("a".into())]);
    assert_eq!(errors("'a"), 1);

    // Escaped quote does not terminate the string.
    assert_eq!(tokens("\"a\\\"b\""), vec![Token::String("a\"b".into())]);
    assert_eq!(errors("\"a\\\"b\""), 0);
}

#[test]
fn number_tokens_and_sign_handling() {
    let table: &[(&str, f64, &str, bool)] = &[
        // (source, value, repr, integer)
        ("1", 1.0, "1", true),
        ("+1", 1.0, "+1", true),
        ("-1", -1.0, "-1", true),
        (".5", 0.5, ".5", false),
        ("1e-2", 0.01, "1e-2", false),
        ("+0.5e+3", 500.0, "+0.5e+3", false),
        ("0.0", 0.0, "0.0", false),
    ];
    for &(source, value, repr, integer) in table {
        match tokens(source).first() {
            Some(Token::Number {
                value: actual,
                repr: actual_repr,
                integer: actual_integer,
            }) => {
                assert_eq!(*actual, value, "value of {source:?}");
                assert_eq!(actual_repr, repr, "repr of {source:?}");
                assert_eq!(*actual_integer, integer, "integer flag of {source:?}");
            }
            other => panic!("expected a number token for {source:?}, got {other:?}"),
        }
    }

    // `1.` is a number `1` followed by a delimiter: the spec requires a digit
    // after the decimal point before the fraction is consumed.
    assert_eq!(
        tokens("1."),
        vec![
            Token::Number {
                value: 1.0,
                repr: "1".into(),
                integer: true,
            },
            Token::Delim('.'),
        ]
    );
    // `1e` is a dimension with unit `e` (the exponent needs digits).
    assert_eq!(
        tokens("1e"),
        vec![Token::Dimension {
            value: 1.0,
            repr: "1".into(),
            unit: "e".into(),
            integer: true,
        }]
    );
    assert_eq!(
        tokens("1e+"),
        vec![
            Token::Dimension {
                value: 1.0,
                repr: "1".into(),
                unit: "e".into(),
                integer: true,
            },
            Token::Delim('+'),
        ]
    );
    // `+-1` is a delimiter plus a signed number (only one sign belongs to a
    // number).
    assert_eq!(
        tokens("+-1"),
        vec![
            Token::Delim('+'),
            Token::Number {
                value: -1.0,
                repr: "-1".into(),
                integer: true,
            },
        ]
    );
    // `--` is an identifier, not a number.
    assert_eq!(tokens("--"), vec![Token::Ident("--".into())]);
}

#[test]
fn dimension_and_percentage_tokens() {
    let table: &[(&str, f64, &str, &str)] = &[
        ("1px", 1.0, "1", "px"),
        ("-1px", -1.0, "-1", "px"),
        ("1e2px", 100.0, "1e2", "px"),
        ("1--x", 1.0, "1", "--x"),
        ("1PX", 1.0, "1", "PX"),
    ];
    for &(source, value, repr, unit) in table {
        match tokens(source).first() {
            Some(Token::Dimension {
                value: actual,
                repr: actual_repr,
                unit: actual_unit,
                ..
            }) => {
                assert_eq!(*actual, value, "value of {source:?}");
                assert_eq!(actual_repr, repr, "repr of {source:?}");
                assert_eq!(actual_unit, unit, "unit of {source:?}");
            }
            other => panic!("expected a dimension for {source:?}, got {other:?}"),
        }
    }
    // An escaped digit in the unit.
    assert_eq!(
        tokens("1\\31 px"),
        vec![Token::Dimension {
            value: 1.0,
            repr: "1".into(),
            unit: "1px".into(),
            integer: true,
        }]
    );
    // Percentages keep the numeric part as `repr`.
    assert_eq!(
        tokens("50%"),
        vec![Token::Percentage {
            value: 50.0,
            repr: "50".into(),
            integer: true,
        }]
    );
}

#[test]
fn ident_function_at_keyword_and_hash_tokens() {
    assert_eq!(tokens("foo("), vec![Token::Function("foo".into())]);
    assert_eq!(tokens("@media"), vec![Token::AtKeyword("media".into())]);
    // A hash that can start an identifier is an id hash, otherwise
    // unrestricted.
    assert_eq!(
        tokens("#id"),
        vec![Token::Hash {
            value: "id".into(),
            is_id: true
        }]
    );
    assert_eq!(
        tokens("#1a"),
        vec![Token::Hash {
            value: "1a".into(),
            is_id: false
        }]
    );
    // Escapes unescape in identifiers.
    assert_eq!(tokens("\\31 23"), vec![Token::Ident("123".into())]);
    // A lone backslash at EOF is a delimiter with an error.
    assert_eq!(tokens("\\"), vec![Token::Delim('\\')]);
    assert_eq!(errors("\\"), 1);
    // A NULL escape decodes to U+FFFD (CSS Syntax L3 replacement).
    assert_eq!(tokens("\\0"), vec![Token::Ident("\u{fffd}".into())]);
    // Comments are removed from the token stream.
    assert_eq!(
        tokens("a/**/b"),
        vec![Token::Ident("a".into()), Token::Ident("b".into())]
    );
    // CDO / CDC.
    assert_eq!(tokens("<!--"), vec![Token::Cdo]);
    assert_eq!(tokens("-->"), vec![Token::Cdc]);
}

#[test]
fn ident_and_string_serialization_round_trip() {
    // Every serialized ident must re-tokenize to the same ident value.
    let names = [
        "",
        "a",
        "A",
        "-",
        "--",
        "-a",
        "--a",
        "a-b",
        "0",
        "123",
        "1a",
        "-1a",
        "a b",
        "a\nb",
        "a\tb",
        "\u{fffd}",
        "café",
        "\u{1f600}",
        "\\",
        "\"",
        "'",
        "a\"b'c",
        "url(x)",
        "#id",
        "@media",
        "/*c*/",
        "\u{7f}",
    ];
    for name in names {
        let css = serialize_ident(name);
        if name.is_empty() {
            // Documented placeholder: an empty ident cannot be serialized as
            // valid CSS, so a replacement character is emitted instead.
            assert_eq!(css, "\u{fffd}");
            continue;
        }
        match tokens(&css).first() {
            Some(Token::Ident(value)) => {
                assert_eq!(value, name, "ident {name:?} serialized to {css:?}")
            }
            other => panic!("ident {name:?} serialized to {css:?} -> {other:?}"),
        }
    }
    // A NULL cannot round-trip by design: CSS Syntax L3 maps an escaped NULL
    // (`\0 `) to U+FFFD, so the serializer emits the hex escape and the
    // re-tokenized value is the replacement character.
    assert_eq!(serialize_ident("\u{0}"), "\\0 ");
    assert_eq!(tokens("\\0 "), vec![Token::Ident("\u{fffd}".into())]);
    // Strings round-trip through the quoted form.
    for value in ["", "a", "a\"b", "a\\b", "line\nbreak", "\u{1f600}"] {
        let css = serialize_string(value);
        match tokens(&css).first() {
            Some(Token::String(decoded)) => {
                assert_eq!(decoded, value, "string {value:?} serialized to {css:?}")
            }
            other => panic!("string {value:?} serialized to {css:?} -> {other:?}"),
        }
    }
    // Same NULL rule for string values.
    assert_eq!(
        tokens(&serialize_string("\u{0}")),
        vec![Token::String("\u{fffd}".into())]
    );
}

#[test]
fn math_function_edge_cases() {
    let table: &[&str] = &[
        "calc(1px + 2px)",
        "calc((1px))",
        "min(1px, 2px)",
        "max(1px, 2px, 3px)",
        "clamp(1px, 2px, 3px)",
        "calc(calc(1px))",
        "calc(min(1px, 2px) + 3px)",
        "calc(1px * 2)",
        "calc(1px / 2)",
        "calc(-1px)",
        "- 5px",
        // `calc()` is not required for a single operand, and a bare operand is
        // itself a valid math expression.
        "calc(1px)",
        "1px",
        "50%",
        "1 + 2",
    ];
    for source in table {
        let expr =
            parse_math_expr(source).unwrap_or_else(|e| panic!("{source:?} should parse: {e}"));
        // The AST serializes back to a re-parseable expression with the same
        // structure (fixed point), as `math` documents.
        let css = expr.to_css();
        let reparsed = parse_math_expr(&css)
            .unwrap_or_else(|e| panic!("serialized math {css:?} should parse: {e}"));
        assert_eq!(
            reparsed, expr,
            "math AST is not a fixed point for {source:?}"
        );
        // Wrapped in calc() the expression keeps its shape.
        let wrapped = format!("calc({css})");
        assert!(
            parse_math_expr(&wrapped).is_ok(),
            "calc-wrapped math {wrapped:?} should parse"
        );
    }
    // Rejected: spacing rules and malformed calls.
    let rejected = [
        "calc(1px+2px)",
        "calc(1px -2px)",
        "min(1px)",
        "clamp(1px, 2px)",
        "calc()",
        "calc(1px",
        "calc(1px, 2px)",
        "calc(1px + )",
    ];
    for source in rejected {
        assert!(
            parse_math_expr(source).is_err(),
            "{source:?} should be rejected"
        );
    }
}

#[test]
fn selector_specificity_edge_cases() {
    // (selector, expected specificity)
    let table: &[(&str, (u32, u32, u32))] = &[
        ("*", (0, 0, 0)),
        ("a", (0, 0, 1)),
        ("a.b", (0, 1, 1)),
        ("#id", (1, 0, 0)),
        ("[a=b]", (0, 1, 0)),
        (":hover", (0, 1, 0)),
        ("::before", (0, 0, 1)),
        // :where() contributes nothing at all.
        (":where(#a .b c)", (0, 0, 0)),
        // :is()/:not() take the most specific argument, not the sum.
        (":is(#a, .b, c)", (1, 0, 0)),
        (":not(.b c)", (0, 1, 1)),
        (":not(#a, .b)", (1, 0, 0)),
        (":is(.a, #b)", (1, 0, 0)),
        // :has() takes the most specific relative selector.
        (":has(> #a)", (1, 0, 0)),
        (":has(.a, #b)", (1, 0, 0)),
        // :nth-child() is a pseudo-class; `of S` adds the max of S.
        (":nth-child(2n+1)", (0, 1, 0)),
        (":nth-child(2n of #a .b)", (1, 2, 0)),
        (":nth-child(2n of .a, #b)", (1, 1, 0)),
        // Nesting of functional pseudo-classes accumulates like the spec.
        (":not(:is(.a, #b))", (1, 0, 0)),
        (":is(:not(.a)):hover", (0, 2, 0)),
        // Pseudo-elements count as types, and legacy forms normalize.
        ("a:before", (0, 0, 2)),
        ("a::before", (0, 0, 2)),
        // A bare nesting selector contributes zero without a parent.
        ("&", (0, 0, 0)),
        ("& .a", (0, 1, 0)),
    ];
    for &(selector, expected) in table {
        let list = parse_selectors(selector)
            .unwrap_or_else(|e| panic!("{selector:?} should parse: {e:?}"));
        assert_eq!(
            list.0[0].specificity(),
            expected,
            "specificity of {selector:?}"
        );
    }

    // Legacy `:before` normalizes to `::before` in the AST.
    let list = parse_selectors("a:before").expect("legacy pseudo-element");
    let css = list.to_css();
    assert_eq!(css, "a::before");
    assert_eq!(
        parse_selectors(&css).expect("normalized").to_css(),
        css,
        "pseudo-element normalization must be idempotent"
    );

    // Attribute selector operators and flags survive parsing.
    let list = parse_selectors(r#"[a^="b" i]"#).expect("attribute selector");
    match &list.0[0].first.0[0] {
        SimpleSelector::Attribute(attr) => {
            assert_eq!(attr.name, "a");
            assert_eq!(attr.op, Some(AttrOp::Prefix));
            assert_eq!(attr.value.as_deref(), Some("b"));
            assert_eq!(
                attr.case_sensitivity,
                Some(CaseFlag::Insensitive),
                "`i` flag must be recorded"
            );
        }
        other => panic!("expected an attribute selector, got {other:?}"),
    }

    // `:nth-child(odd)` / `even` keywords map onto the An+B form.
    match parse_selectors(":nth-child(odd)").expect("odd").0[0]
        .first
        .0[0]
    {
        SimpleSelector::PseudoClass(PseudoClass::NthChild { a, b, .. }) => {
            assert_eq!((a, b), (2, 1));
        }
        ref other => panic!("expected :nth-child, got {other:?}"),
    }
}
