//! Table-driven conformance tests for HTML tokenizer states and tree-builder
//! rules that are implemented but were under-tested at the crate level:
//! doctype states, bogus comments, CDATA-in-HTML fallback, comment states,
//! attribute quirks, tag-edge recovery, RAWTEXT/RCDATA handling, NULL
//! recovery and the "ignore one leading LF" rule.
//!
//! Every table row states the *observable* contract this crate documents.
//! Areas the crate documents as planned (for example real CDATA sections in
//! foreign content) are asserted with their documented fallback rather than
//! skipped, so a future implementation change is caught here.

use gudea_html::{parse, parse_traced, tokenize, Token};

/// Tokenizes `source` and returns the tokens (ending with `EndOfFile`).
fn tokens(source: &str) -> Vec<Token> {
    tokenize(source).0
}

fn token_error_count(source: &str) -> usize {
    tokenize(source).1.len()
}

/// One doctype table row: `(source, name, public id, system id, force_quirks,
/// tokenize error count)`.
type DoctypeRow = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
    bool,
    usize,
);

#[test]
fn doctype_states() {
    // (source, name, public_id, system_id, force_quirks, tokenize errors)
    let table: &[DoctypeRow] = &[
        ("<!DOCTYPE html>", Some("html"), None, None, false, 0),
        // The name is ASCII-lowercased.
        ("<!doctype HTML>", Some("html"), None, None, false, 0),
        (
            "<!DOCTYPE html PUBLIC \"p\" 's'>",
            Some("html"),
            Some("p"),
            Some("s"),
            false,
            0,
        ),
        (
            "<!DOCTYPE html PUBLIC \"p\">",
            Some("html"),
            Some("p"),
            None,
            false,
            0,
        ),
        (
            "<!DOCTYPE html SYSTEM 'y'>",
            Some("html"),
            None,
            Some("y"),
            false,
            0,
        ),
        // Missing name / junk after the name: force-quirks and an error.
        ("<!DOCTYPE>", None, None, None, true, 1),
        ("<!DOCTYPE html x>", Some("html"), None, None, true, 1),
        ("<!DOCTYPE", None, None, None, true, 1),
        ("<!DOCTYPE html PUBLIC>", Some("html"), None, None, true, 1),
    ];
    for &(source, name, public_id, system_id, force_quirks, errors) in table {
        match tokens(source).first() {
            Some(Token::Doctype {
                name: actual_name,
                public_id: actual_public,
                system_id: actual_system,
                force_quirks: actual_quirks,
            }) => {
                assert_eq!(actual_name.as_deref(), name, "name of {source:?}");
                assert_eq!(
                    actual_public.as_deref(),
                    public_id,
                    "public id of {source:?}"
                );
                assert_eq!(
                    actual_system.as_deref(),
                    system_id,
                    "system id of {source:?}"
                );
                assert_eq!(*actual_quirks, force_quirks, "force_quirks of {source:?}");
            }
            other => panic!("expected a doctype token for {source:?}, got {other:?}"),
        }
        assert_eq!(
            token_error_count(source),
            errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn bogus_comment_states() {
    // (source, comment data, tokenize errors)
    let table: &[(&str, &str, usize)] = &[
        // `<?...>` and garbage after `</` become bogus comments.
        ("<?php?>", "?php?", 1),
        ("</3>", "3", 1),
        ("</ x>", " x", 1),
        // CDATA in HTML content: the spec's "incorrectly opened comment"
        // fallback. (Real CDATA sections need foreign-content context, which
        // this tokenizer documents as planned; see `tokenizer` docs.)
        ("<![CDATA[<b>]]>", "[CDATA[<b", 1),
        // A stray `<!` that is not a comment/doctype/CDATA open.
        ("<!x>", "x", 1),
    ];
    for &(source, data, errors) in table {
        match tokens(source).first() {
            Some(Token::Comment(actual)) => assert_eq!(actual, data, "comment data of {source:?}"),
            other => panic!("expected a comment for {source:?}, got {other:?}"),
        }
        assert_eq!(
            token_error_count(source),
            errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn cdata_in_foreign_content_uses_the_documented_fallback() {
    // The tokenizer has no foreign-content context (documented as planned),
    // so `<![CDATA[...]]>` is a bogus comment even inside `<svg>`: data up to
    // the first `>`, with the closing `]]>` surfacing as character data.
    let trace = parse_traced("<svg><![CDATA[<b>]]></svg>");
    let kinds: Vec<String> = trace
        .tokens
        .iter()
        .map(|token| match token {
            Token::StartTag { name, .. } => format!("start:{name}"),
            Token::EndTag { name } => format!("end:{name}"),
            Token::Comment(data) => format!("comment:{data}"),
            Token::Character(text) => format!("text:{text}"),
            Token::Doctype { name, .. } => format!("doctype:{name:?}"),
            Token::EndOfFile => "eof".to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "start:svg",
            "comment:[CDATA[<b",
            "text:]]>",
            "end:svg",
            "eof"
        ]
    );
    assert_eq!(trace.tokenize_errors.len(), 1);
    assert!(trace.errors.is_empty());
    // The tree keeps the foreign element with the comment inside it.
    let serialized = trace.document.serialize(trace.document.root());
    assert!(
        serialized.contains("<svg>") && serialized.contains("<!--[CDATA[<b-->"),
        "unexpected tree: {serialized}"
    );
}

#[test]
fn comment_states() {
    // (source, comment data, tokenize errors)
    let table: &[(&str, &str, usize)] = &[
        ("<!---->", "", 0),
        ("<!--a-->", "a", 0),
        // Abrupt closing forms.
        ("<!-->", "", 1),
        ("<!--->", "", 1),
        // `--!>` closes the comment but is an error.
        ("<!-- --!>", " ", 1),
        // `--` not followed by `>` stays in the data.
        ("<!--a--b-->", "a--b", 0),
        // EOF inside a comment emits the comment complete plus an error.
        ("<!--abc", "abc", 1),
    ];
    for &(source, data, errors) in table {
        match tokens(source).first() {
            Some(Token::Comment(actual)) => assert_eq!(actual, data, "comment data of {source:?}"),
            other => panic!("expected a comment for {source:?}, got {other:?}"),
        }
        assert_eq!(
            token_error_count(source),
            errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn attribute_states() {
    // All quoting styles plus the valueless attribute.
    let start_tag = |source: &str| match tokens(source).first() {
        Some(Token::StartTag {
            attributes,
            self_closing,
            ..
        }) => attributes
            .iter()
            .map(|a| (a.name.clone(), a.value.clone(), *self_closing))
            .collect::<Vec<_>>(),
        other => panic!("expected a start tag for {source:?}, got {other:?}"),
    };

    assert_eq!(
        start_tag("<a b='1' c=\"2\" d=3 e>"),
        vec![
            ("b".to_string(), "1".to_string(), false),
            ("c".to_string(), "2".to_string(), false),
            ("d".to_string(), "3".to_string(), false),
            ("e".to_string(), String::new(), false),
        ]
    );
    // Attribute names are ASCII-lowercased; the first duplicate wins and the
    // later ones are dropped with an error.
    assert_eq!(
        start_tag("<a b='1' B='2' b='3'>"),
        vec![("b".to_string(), "1".to_string(), false)]
    );
    assert_eq!(token_error_count("<a b='1' B='2' b='3'>"), 2);
    // `/` inside an unquoted value is part of the value, not a self-closing
    // marker (only `/` immediately before `>` self-closes).
    assert_eq!(
        start_tag("<a b=1/>"),
        vec![("b".to_string(), "1/".to_string(), false)]
    );
    // A self-closing flag is reported for `<a/>`.
    match tokens("<a/>").first() {
        Some(Token::StartTag {
            attributes,
            self_closing,
            name,
        }) => {
            assert!(attributes.is_empty());
            assert!(*self_closing);
            assert_eq!(name, "a");
        }
        other => panic!("expected a self-closing start tag, got {other:?}"),
    }
    // Character references in attribute values decode, except the historical
    // quirk: a legacy reference followed by an alphanumeric or `=` stays
    // literal.
    assert_eq!(
        start_tag("<a b='&amp;'>"),
        vec![("b".to_string(), "&".to_string(), false)]
    );
    assert_eq!(
        start_tag("<a b='&ampx'>"),
        vec![("b".to_string(), "&ampx".to_string(), false)]
    );
    // A NULL in an attribute value is replaced with U+FFFD (with an error).
    assert_eq!(
        start_tag("<a b='x\u{0}y'>"),
        vec![("b".to_string(), "x\u{fffd}y".to_string(), false)]
    );
    assert_eq!(token_error_count("<a b='x\u{0}y'>"), 1);
}

#[test]
fn tag_open_recovery_states() {
    // (source, first token, tokenize errors)
    let table: &[(&str, Token, usize)] = &[
        // `<>`, `<3` and a stray `<` are literal text.
        ("<>", Token::Character("<>".into()), 1),
        ("<3", Token::Character("<3".into()), 1),
        ("<", Token::Character("<".into()), 1),
        ("</", Token::Character("</".into()), 1),
        (
            // `</>` is dropped with an error.
            "</>",
            Token::EndOfFile,
            1,
        ),
        // An unterminated tag at EOF is dropped with an error.
        ("<a b=", Token::EndOfFile, 1),
    ];
    for (source, expected, errors) in table {
        assert_eq!(
            tokens(source).first(),
            Some(expected),
            "first token of {source:?}"
        );
        assert_eq!(
            token_error_count(source),
            *errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn rawtext_and_rcdata_states() {
    // RAWTEXT: markup and character references stay literal.
    let trace = parse_traced("<script>a<b&c</script>");
    let character = trace
        .tokens
        .iter()
        .find_map(|token| match token {
            Token::Character(text) => Some(text.clone()),
            _ => None,
        })
        .expect("script text token");
    assert_eq!(character, "a<b&c");
    // RCDATA: character references decode but markup stays literal.
    let trace = parse_traced("<title>&amp;<b></title>");
    let character = trace
        .tokens
        .iter()
        .find_map(|token| match token {
            Token::Character(text) => Some(text.clone()),
            _ => None,
        })
        .expect("title text token");
    assert_eq!(character, "&<b>");
    // The end tag is matched case-insensitively.
    let title_tokens = tokens("<TITLE>x</title>");
    assert!(matches!(title_tokens.first(), Some(Token::StartTag { name, .. }) if name == "title"));
    assert!(matches!(title_tokens.get(2), Some(Token::EndTag { name }) if name == "title"));
    // An unterminated RAWTEXT run at EOF is emitted as text plus an error.
    assert_eq!(
        tokens("<script>x"),
        vec![
            Token::StartTag {
                name: "script".into(),
                attributes: vec![],
                self_closing: false,
            },
            Token::Character("x".into()),
            Token::EndOfFile,
        ]
    );
}

#[test]
fn ambiguous_ampersand_states() {
    // (source, first character token, tokenize errors)
    let table: &[(&str, &str, usize)] = &[
        // Legacy reference without `;` before text.
        ("&ampx", "&x", 1),
        ("&notit;", "\u{ac}it;", 1),
        ("&amp", "&", 1),
        // Unknown named references stay literal.
        ("&bogus;", "&bogus;", 1),
        ("&bogus", "&bogus", 0),
        // `&` not followed by a name is literal with no error.
        ("& ", "& ", 0),
        ("&;", "&;", 0),
    ];
    for &(source, expected, errors) in table {
        assert_eq!(
            tokens(source).first(),
            Some(&Token::Character(expected.to_string())),
            "decoding {source:?}"
        );
        assert_eq!(
            token_error_count(source),
            errors,
            "error count for {source:?}"
        );
    }
}

#[test]
fn null_character_recovery_by_state() {
    // Data state: NULL is kept verbatim (documented deviation).
    assert_eq!(
        tokens("a\u{0}b"),
        vec![Token::Character("a\u{0}b".into()), Token::EndOfFile]
    );
    assert_eq!(token_error_count("a\u{0}b"), 0);
    // Tag names, attribute values and comments replace NULL with U+FFFD and
    // record an error.
    assert_eq!(token_error_count("<a\u{0}b>"), 1);
    assert_eq!(token_error_count("<!--c\u{0}d-->"), 1);
    assert_eq!(token_error_count("<a b='x\u{0}y'>"), 1);
}

#[test]
fn leading_lf_is_ignored_for_textarea_pre_and_listing() {
    // (source, expected text content of the element)
    let table: &[(&str, &str)] = &[
        ("<textarea>\ntext</textarea>", "text"),
        ("<pre>\ntext</pre>", "text"),
        ("<listing>\ntext</listing>", "text"),
        // Only ONE leading LF is ignored.
        ("<pre>\n\ntext</pre>", "\ntext"),
        // No LF: nothing is stripped.
        ("<pre>text</pre>", "text"),
        // The rule applies only to the token immediately after the start tag:
        // a comment (or any other token) cancels it.
        ("<pre><!--c-->\ntext</pre>", "\ntext"),
    ];
    for &(source, expected) in table {
        let result = parse(source);
        let doc = &result.document;
        // Find the element by tag name through the walk, then read its text.
        let element = doc
            .walk(doc.root())
            .find(|&id| doc.tag_name(id) == Some(source_element(source)))
            .unwrap_or_else(|| panic!("element not found for {source:?}"));
        assert_eq!(
            doc.text_content(element),
            expected,
            "text content of {source:?}"
        );
    }
}

fn source_element(source: &str) -> &'static str {
    if source.starts_with("<textarea") {
        "textarea"
    } else if source.starts_with("<pre") {
        "pre"
    } else if source.starts_with("<listing") {
        "listing"
    } else {
        panic!("unexpected source {source:?}")
    }
}

#[test]
fn pre_and_listing_serialization_round_trip_is_a_fixed_point() {
    // Regression: `pre`/`listing` must ignore one leading LF, otherwise the
    // DOM serializer's protective newline after those tags makes every
    // parse → serialize → parse cycle grow the text by one newline.
    for source in [
        "<pre>\ntext</pre>",
        "<pre>\n\ntext</pre>",
        "<pre>text</pre>",
        "<listing>\ntext</listing>",
        "<div><pre>\na\nb</pre></div>",
    ] {
        let first = parse(source);
        assert!(
            first.errors.is_empty(),
            "errors for {source:?}: {:?}",
            first.errors
        );
        let serialized = first.document.serialize(first.document.root());
        let second = parse(&serialized);
        assert!(second.errors.is_empty(), "errors for {serialized:?}");
        let reserialized = second.document.serialize(second.document.root());
        assert_eq!(
            reserialized, serialized,
            "serialization is not a fixed point for {source:?}"
        );
    }
}

#[test]
fn table_and_foreign_tree_rules() {
    // A bare `<tr>` in a table gets an implied `tbody`.
    let result = parse("<table><tr><td>x");
    let doc = &result.document;
    let serialized = doc.serialize(doc.root());
    assert!(
        serialized.contains("<table><tbody><tr><td>x</td></tr></tbody></table>"),
        "unexpected tree: {serialized}"
    );
    // SVG tag and attribute case adjustment (`viewBox`), and
    // `foreignObject` as an HTML integration point.
    let result = parse("<svg viewBox='0 0 1 1'><foreignObject><div>x</div></foreignObject></svg>");
    let doc = &result.document;
    let serialized = doc.serialize(doc.root());
    assert!(
        serialized
            .contains("<svg viewBox=\"0 0 1 1\"><foreignObject><div>x</div></foreignObject></svg>"),
        "unexpected tree: {serialized}"
    );
    // `plaintext` is documented as NOT special-cased: its content is parsed
    // as ordinary markup (unlike the spec's PLAINTEXT state).
    let trace = parse_traced("<plaintext>x<y>");
    assert!(trace.tokens.iter().any(|token| matches!(
        token,
        Token::StartTag { name, .. } if name == "y"
    )));
}
