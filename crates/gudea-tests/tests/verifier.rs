//! Focused tests for the conformance harness' oracle parsers and verifiers.
//!
//! The corpus runner (`conformance_runner.rs`) executes every scenario end to
//! end; these tests pin down the notation parsing the runner relies on so a
//! regression in the harness itself cannot silently weaken a check.

// `support` is shared with the corpus runner test binary, which uses all of
// it; this focused binary only calls the verifier helpers.
#![allow(dead_code)]

mod support;

use support::verify::{
    check_outline, check_parse_errors, check_serialization, check_tokens, parse_attributes,
    parse_expected_tokens, parse_outline_exact, unescape, ExpectedToken, OutlineKind,
};

#[test]
fn oracle_escape_notation_is_decoded() {
    assert_eq!(unescape(r#"a\"b"#), "a\"b");
    assert_eq!(unescape(r#"a\nb"#), "a\nb");
    assert_eq!(unescape(r#"\u00A0"#), "\u{00A0}");
    assert_eq!(unescape(r#"\\"#), "\\");
}

#[test]
fn token_attribute_notation_handles_all_corpus_forms() {
    let (attrs, sc) = parse_attributes(r#"class="a b" id=x"#, false);
    assert_eq!(
        attrs,
        vec![("class".into(), "a b".into()), ("id".into(), "x".into())]
    );
    assert!(!sc);

    let (attrs, sc) = parse_attributes(r#"[href="?a=1&b=2", title="\"'&\u00A0<>"]"#, true);
    assert_eq!(attrs.len(), 2);
    assert_eq!(attrs[0], ("href".into(), "?a=1&b=2".into()));
    assert_eq!(attrs[1], ("title".into(), "\"'&\u{00A0}<>".into()));
    assert!(!sc);

    let (attrs, sc) = parse_attributes(r#" (self-closing flag set)"#, false);
    assert!(attrs.is_empty());
    assert!(sc);
}

#[test]
fn token_summary_parser_accepts_quoted_bare_and_keyword_doctypes() {
    let parsed = parse_expected_tokens(
        "Doctype \"html\"\nDoctype name=html public=\"pub\" system=\"sys\"\n\
         Doctype \"html\" PUBLIC \"p\" \"s\"\nStartTag DIV class=x (self-closing)\n\
         EndTag p (stray, dropped)\nComment \"c\"\nCharacter \"hello\"",
    )
    .unwrap();
    assert_eq!(parsed.len(), 7);
    assert_eq!(
        parsed[0],
        ExpectedToken::Doctype {
            name: "html".into(),
            public: "".into(),
            system: "".into()
        }
    );
    assert_eq!(
        parsed[1],
        ExpectedToken::Doctype {
            name: "html".into(),
            public: "pub".into(),
            system: "sys".into()
        }
    );
    assert_eq!(
        parsed[2],
        ExpectedToken::Doctype {
            name: "html".into(),
            public: "p".into(),
            system: "s".into()
        }
    );
    assert!(matches!(
        parsed[3],
        ExpectedToken::StartTag { ref name, self_closing: Some(true), .. } if name == "div"
    ));
    assert_eq!(parsed[4], ExpectedToken::EndTag { name: "p".into() });
}

#[test]
fn outline_parser_handles_inline_and_separate_attribute_lines() {
    let nodes = parse_outline_exact(
        "#document\n  <!DOCTYPE html PUBLIC \"pub\" \"sys\">\n  html\n    head\n    body\n\
         \x20\x20\x20\x20\x20\x20p\n        class=note\n        \"x\"",
    );
    assert!(matches!(nodes[0].kind, OutlineKind::Document));
    assert!(matches!(
        nodes[1].kind,
        OutlineKind::Doctype { ref name, ref public, ref system }
            if name == "html" && public == "pub" && system == "sys"
    ));
    let p = nodes
        .iter()
        .find(|n| matches!(&n.kind, OutlineKind::Element { tag, .. } if tag == "p"))
        .unwrap();
    assert_eq!(p.depth, 3);
    assert!(matches!(
        &p.kind,
        OutlineKind::Element { attrs, .. } if attrs == &vec![("class".into(), "note".into())]
    ));
    assert!(nodes
        .iter()
        .any(|n| matches!(&n.kind, OutlineKind::Text(t) if t == "x")));
}

#[test]
fn verifiers_reject_wrong_tokens_outlines_serializations_and_errors() {
    // Real engine facts for a small input.
    let input = "<!DOCTYPE html><p>x</p>";
    let good_tokens = "Doctype html\nStartTag p\nCharacter \"x\"\nEndTag p";
    assert!(check_tokens(input, good_tokens).is_ok());

    let bad_tokens = "Doctype html\nStartTag p\nCharacter \"wrong\"\nEndTag p";
    assert!(check_tokens(input, bad_tokens)
        .unwrap_err()
        .contains("token stream differs"));

    let good_outline =
        "#document\n  <!DOCTYPE html>\n  html\n    head\n    body\n      p\n        \"x\"";
    assert!(check_outline(input, good_outline).is_ok());
    let bad_outline =
        "#document\n  <!DOCTYPE html>\n  html\n    head\n    body\n      div\n        \"x\"";
    assert!(check_outline(input, bad_outline)
        .unwrap_err()
        .contains("DOM outline differs"));

    let fixed = "<!DOCTYPE html><html><head></head><body><p>x</p></body></html>";
    assert!(check_serialization(input, fixed).is_ok());
    assert!(check_serialization(input, "<p>x</p>").is_err());

    assert!(check_parse_errors(input, "none").is_ok());
    assert!(check_parse_errors("</p>", "stray end tag p dropped").is_ok());
    assert!(check_parse_errors("</p>", "none").is_err());
}
