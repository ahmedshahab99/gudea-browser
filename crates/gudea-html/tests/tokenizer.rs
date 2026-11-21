//! Integration tests for the `gudea-html` tokenizer.
//!
//! These tests drive `gudea_html::tokenize()` and the `Tokenizer` API
//! directly (never `gudea_html::parse`, which is being implemented in
//! parallel). Every expectation was checked against the tokenizer's
//! documented recovery rules in `crates/gudea-html/src/tokenizer.rs`.

use gudea_html::{tokenize, Attribute, Token, Tokenizer};

fn attr(name: &str, value: &str) -> Attribute {
    Attribute {
        name: name.to_string(),
        value: value.to_string(),
    }
}

#[test]
fn data_text_is_coalesced() {
    let (tokens, errs) = tokenize("Hello <b>world</b>!");
    assert_eq!(
        tokens,
        vec![
            Token::Character("Hello ".into()),
            Token::StartTag {
                name: "b".into(),
                attributes: vec![],
                self_closing: false
            },
            Token::Character("world".into()),
            Token::EndTag { name: "b".into() },
            Token::Character("!".into()),
            Token::EndOfFile,
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // Consecutive text (incl. decoded references) forms ONE character token.
    let (tokens, errs) = tokenize("a &amp; b");
    assert_eq!(
        tokens,
        vec![Token::Character("a & b".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty());
}

#[test]
fn tags_and_attributes_all_quoting_styles() {
    let (tokens, errs) = tokenize(r#"<A HREF="x" DATA-Y='z' id=w CLASS=u>"#);
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(), // tag name lowercased
            attributes: vec![
                attr("href", "x"),   // double-quoted
                attr("data-y", "z"), // single-quoted
                attr("id", "w"),     // unquoted
                attr("class", "u"),  // name lowercased, value untouched
            ],
            self_closing: false,
        }
    );
    assert_eq!(tokens[1], Token::EndOfFile);
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn self_closing_tags() {
    let (tokens, _) = tokenize(r#"<br/> <br /> <img src="x"/>"#);
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "br".into(),
            attributes: vec![],
            self_closing: true
        }
    );
    assert_eq!(
        tokens[2],
        Token::StartTag {
            name: "br".into(),
            attributes: vec![],
            self_closing: true
        }
    );
    assert_eq!(
        tokens[4],
        Token::StartTag {
            name: "img".into(),
            attributes: vec![attr("src", "x")],
            self_closing: true
        }
    );
    assert_eq!(tokens[5], Token::EndOfFile);

    // Per spec an UNQUOTED value swallows the trailing `/`, so this is an
    // ordinary start tag whose value is "x/" (documented spec behaviour).
    let (tokens, _) = tokenize("<img src=x/>");
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "img".into(),
            attributes: vec![attr("src", "x/")],
            self_closing: false
        }
    );
}

#[test]
fn stray_angle_brackets() {
    // `<>` is not a tag: both characters come back as text, with an error.
    let (tokens, errs) = tokenize("<>");
    assert_eq!(
        tokens,
        vec![Token::Character("<>".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);

    // `</>` is dropped with an error and produces no token.
    let (tokens, errs) = tokenize("</>");
    assert_eq!(tokens, vec![Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // A stray `<` inside text stays text (coalesced!) with an error.
    let (tokens, errs) = tokenize("a < b");
    assert_eq!(
        tokens,
        vec![Token::Character("a < b".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);

    // A stray `<` at end of input is part of the text.
    let (tokens, _) = tokenize("abc<");
    assert_eq!(
        tokens,
        vec![Token::Character("abc<".into()), Token::EndOfFile]
    );
}

#[test]
fn comments_basic_and_terminators() {
    let (tokens, errs) = tokenize("<!--hello-->");
    assert_eq!(
        tokens,
        vec![Token::Comment("hello".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // `--!>` terminates a comment too, with an incorrectly-closed-comment
    // parse error (the spec's "incorrectly-closed-comment").
    let (tokens, errs) = tokenize("<!--x--!>");
    assert_eq!(tokens, vec![Token::Comment("x".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);
    assert!(errs[0].message.contains("incorrectly closed"), "{errs:?}");

    // `<!--a--->`: only the final `-->` closes; data is `a-`.
    let (tokens, errs) = tokenize("<!--a--->");
    assert_eq!(tokens, vec![Token::Comment("a-".into()), Token::EndOfFile]);
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn comments_edge_cases() {
    // `<!-->` closes an empty comment abruptly.
    let (tokens, errs) = tokenize("<!-->");
    assert_eq!(tokens, vec![Token::Comment("".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // Unterminated comment is emitted complete at EOF with an error.
    let (tokens, errs) = tokenize("<!--a-");
    assert_eq!(tokens, vec![Token::Comment("a-".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    let (tokens, errs) = tokenize("<!--a--");
    assert_eq!(tokens, vec![Token::Comment("a--".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // `<? ... >` becomes a bogus comment.
    let (tokens, errs) = tokenize("<?php ?>");
    assert_eq!(
        tokens,
        vec![Token::Comment("?php ?".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
}

#[test]
fn doctype_variants() {
    let (tokens, errs) = tokenize("<!DOCTYPE html>");
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: Some("html".into()),
            public_id: None,
            system_id: None,
            force_quirks: false
        }
    );
    assert_eq!(tokens[1], Token::EndOfFile);
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // Lowercased name, both identifiers, both quote styles.
    let (tokens, errs) = tokenize(r#"<!doctype HTML PUBLIC "pub" "sys">"#);
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: Some("html".into()),
            public_id: Some("pub".into()),
            system_id: Some("sys".into()),
            force_quirks: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    let (tokens, errs) = tokenize("<!DOCTYPE html SYSTEM 's'>");
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: Some("html".into()),
            public_id: None,
            system_id: Some("s".into()),
            force_quirks: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // Public identifier without a system identifier is fine.
    let (tokens, errs) = tokenize(r#"<!DOCTYPE html PUBLIC "p">"#);
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: Some("html".into()),
            public_id: Some("p".into()),
            system_id: None,
            force_quirks: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn doctype_errors_and_force_quirks() {
    // Missing name: emitted with force_quirks and an error.
    let (tokens, errs) = tokenize("<!DOCTYPE>");
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: None,
            public_id: None,
            system_id: None,
            force_quirks: true
        }
    );
    assert!(!errs.is_empty());

    // Garbage after the name: force_quirks + error.
    let (tokens, errs) = tokenize("<!DOCTYPE html garbage>");
    assert_eq!(
        tokens[0],
        Token::Doctype {
            name: Some("html".into()),
            public_id: None,
            system_id: None,
            force_quirks: true
        }
    );
    assert!(!errs.is_empty());

    // Unterminated public identifier at `>`: force_quirks + error.
    let (tokens, errs) = tokenize(r#"<!DOCTYPE html PUBLIC "p>"#);
    match &tokens[0] {
        Token::Doctype {
            public_id,
            force_quirks,
            ..
        } => {
            assert_eq!(public_id.as_deref(), Some("p"));
            assert!(*force_quirks);
        }
        other => panic!("expected doctype, got {:?}", other),
    }
    assert!(!errs.is_empty());
}

#[test]
fn named_character_references() {
    let (tokens, errs) = tokenize("&amp;&lt;&gt;&quot;&apos;");
    assert_eq!(
        tokens,
        vec![Token::Character("&<>\"'".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    let (tokens, errs) =
        tokenize("&nbsp;&copy;&reg;&trade;&hellip;&mdash;&ndash;&laquo;&raquo;&times;&divide;");
    assert_eq!(
        tokens,
        vec![
            Token::Character("\u{A0}©®™…—–«»×÷".into()),
            Token::EndOfFile
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn named_reference_edge_cases() {
    // Legacy reference without `;`: decoded, with a missing-semicolon error.
    let (tokens, errs) = tokenize("&amp");
    assert_eq!(tokens, vec![Token::Character("&".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // Unknown named reference stays literal. The `;` immediately after an
    // unknown name is the spec's `unknown-named-character-reference` parse
    // error (ambiguous ampersand state), so exactly one error is recorded.
    let (tokens, errs) = tokenize("&bogus;");
    assert_eq!(
        tokens,
        vec![Token::Character("&bogus;".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
    assert!(errs[0]
        .message
        .contains("unknown named character reference"));

    // Longest legacy prefix: `&notit;` -> `¬it;` (with missing-semicolon).
    let (tokens, errs) = tokenize("&notit;");
    assert_eq!(
        tokens,
        vec![Token::Character("¬it;".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
}

#[test]
fn numeric_character_references() {
    let (tokens, errs) = tokenize("&#65;&#x42;&#X43;");
    assert_eq!(
        tokens,
        vec![Token::Character("ABC".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // NULL and out-of-range become U+FFFD, each with an error.
    let (tokens, errs) = tokenize("&#0;&#x110000;");
    assert_eq!(
        tokens,
        vec![
            Token::Character("\u{FFFD}\u{FFFD}".into()),
            Token::EndOfFile
        ]
    );
    assert_eq!(errs.len(), 2);

    // C1 remapping: 0x80 -> €, 0x99 -> ™, each with an error.
    let (tokens, errs) = tokenize("&#128;&#153;");
    assert_eq!(
        tokens,
        vec![Token::Character("€™".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 2);

    // Missing semicolon after digits.
    let (tokens, errs) = tokenize("&#x41");
    assert_eq!(tokens, vec![Token::Character("A".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // No digits at all: literal text + error.
    let (tokens, errs) = tokenize("&#xZ");
    assert_eq!(
        tokens,
        vec![Token::Character("&#xZ".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
}

#[test]
fn character_references_in_attributes() {
    let (tokens, errs) = tokenize(r#"<a t="&amp;&lt;">"#);
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("t", "&<")],
            self_closing: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    let (tokens, errs) = tokenize("<a t='&#65;'>");
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("t", "A")],
            self_closing: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // Unquoted value decodes too.
    let (tokens, _) = tokenize("<a t=&amp;>");
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("t", "&")],
            self_closing: false
        }
    );

    // Historical attribute quirk: `&ampx=1` stays literal inside a value.
    let (tokens, errs) = tokenize(r#"<a t="&ampx=1">"#);
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("t", "&ampx=1")],
            self_closing: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn duplicate_attributes() {
    let mut t = Tokenizer::new("<a x=1 x=2 X=3>");
    assert_eq!(
        t.next_token(),
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("x", "1")], // first wins
            self_closing: false
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);
    // Two duplicates dropped -> two errors, reported via errors().
    assert_eq!(t.errors().len(), 2);
    assert!(t.errors()[0].message.contains("duplicate"));
}

#[test]
fn whitespace_handling() {
    // Whitespace between attributes is free-form; missing values are empty.
    let (tokens, errs) = tokenize("<a  b = 'c'  d  >");
    assert_eq!(
        tokens[0],
        Token::StartTag {
            name: "a".into(),
            attributes: vec![attr("b", "c"), attr("d", "")],
            self_closing: false
        }
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // Text whitespace is preserved verbatim.
    let (tokens, errs) = tokenize(" \t\n");
    assert_eq!(
        tokens,
        vec![Token::Character(" \t\n".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty());
}

#[test]
fn rawtext_script_mode() {
    let mut t = Tokenizer::new("<script>if (a < b) {}</script>");
    assert_eq!(
        t.next_token(),
        Token::StartTag {
            name: "script".into(),
            attributes: vec![],
            self_closing: false
        }
    );
    t.set_special_text_mode("script", false); // RAWTEXT: no decoding
    assert_eq!(t.next_token(), Token::Character("if (a < b) {}".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "script".into()
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert!(t.errors().is_empty(), "unexpected errors: {:?}", t.errors());
}

#[test]
fn rcdata_textarea_mode() {
    let mut t = Tokenizer::new("<textarea>&amp;&lt;</textarea>");
    assert_eq!(
        t.next_token(),
        Token::StartTag {
            name: "textarea".into(),
            attributes: vec![],
            self_closing: false
        }
    );
    t.set_special_text_mode("textarea", true); // RCDATA: decode references
    assert_eq!(t.next_token(), Token::Character("&<".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "textarea".into()
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert!(t.errors().is_empty(), "unexpected errors: {:?}", t.errors());
}

#[test]
fn special_mode_end_tag_recognition() {
    // Case-insensitive end tag; the EndTag name is the one passed in.
    let mut t = Tokenizer::new("x</SCRIPT>");
    t.set_special_text_mode("script", false);
    assert_eq!(t.next_token(), Token::Character("x".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "script".into()
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);

    // `</script/>` also terminates (trailing junk `/` is fine).
    let mut t = Tokenizer::new("x</script/>");
    t.set_special_text_mode("script", false);
    assert_eq!(t.next_token(), Token::Character("x".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "script".into()
        }
    );

    // `</script` followed by EOF terminates too (documented rule).
    let mut t = Tokenizer::new("x</script");
    t.set_special_text_mode("script", false);
    assert_eq!(t.next_token(), Token::Character("x".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "script".into()
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);

    // `</scripty>` is NOT the end tag; everything is one text token.
    let mut t = Tokenizer::new("x</scripty>y</script>");
    t.set_special_text_mode("script", false);
    assert_eq!(t.next_token(), Token::Character("x</scripty>y".into()));
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "script".into()
        }
    );

    // Empty text before the end tag: no empty character token.
    let mut t = Tokenizer::new("</style>");
    t.set_special_text_mode("style", false);
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "style".into()
        }
    );
}

#[test]
fn special_mode_unterminated() {
    // RCDATA text with references, no end tag: one decoded text token + EOF,
    // with an error recorded.
    let mut t = Tokenizer::new("&amp; no end");
    t.set_special_text_mode("textarea", true);
    assert_eq!(t.next_token(), Token::Character("& no end".into()));
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert_eq!(t.errors().len(), 1);
}

#[test]
fn unterminated_constructs_at_eof() {
    // Comment is emitted complete with an error.
    let (tokens, errs) = tokenize("<!--abc");
    assert_eq!(tokens, vec![Token::Comment("abc".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);

    // Doctype is emitted complete with force_quirks + error.
    let (tokens, errs) = tokenize(r#"<!DOCTYPE html PUBLIC "x"#);
    match &tokens[0] {
        Token::Doctype {
            public_id,
            force_quirks,
            ..
        } => {
            assert_eq!(public_id.as_deref(), Some("x"));
            assert!(*force_quirks);
        }
        other => panic!("expected doctype, got {:?}", other),
    }
    assert_eq!(errs.len(), 1);

    // Unterminated tag is DROPPED with an error.
    let (tokens, errs) = tokenize(r#"<div class="x"#);
    assert_eq!(tokens, vec![Token::EndOfFile]);
    assert!(!errs.is_empty());

    // Text before the dropped tag is preserved.
    let (tokens, errs) = tokenize("a<b");
    assert_eq!(tokens, vec![Token::Character("a".into()), Token::EndOfFile]);
    assert_eq!(errs.len(), 1);
}

#[test]
fn crossing_tags_token_stream() {
    // Exact stream for the input used by the tree builder's
    // `end_tag_closes_nearest_matching_element` test: the tokenizer's
    // contract for crossing end tags (it does no tree construction).
    let (tokens, errs) = tokenize("<b><i>x</b>y</i>");
    assert_eq!(
        tokens,
        vec![
            Token::StartTag {
                name: "b".into(),
                attributes: vec![],
                self_closing: false
            },
            Token::StartTag {
                name: "i".into(),
                attributes: vec![],
                self_closing: false
            },
            Token::Character("x".into()),
            Token::EndTag { name: "b".into() },
            Token::Character("y".into()),
            Token::EndTag { name: "i".into() },
            Token::EndOfFile,
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn end_of_file_is_idempotent() {
    let mut t = Tokenizer::new("x");
    assert_eq!(t.next_token(), Token::Character("x".into()));
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert_eq!(t.next_token(), Token::EndOfFile);

    // Even immediately at end of input.
    let mut t = Tokenizer::new("");
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert_eq!(t.next_token(), Token::EndOfFile);
}

#[test]
fn named_references_multi_codepoint() {
    // Real two-code-point entities from the WHATWG table:
    // NotEqualTilde; = U+2242 U+0338, NotGreaterFullEqual; = U+2267 U+0338,
    // nGt; = U+226B U+20D2.
    let (tokens, errs) = tokenize("&NotEqualTilde;&NotGreaterFullEqual;&nGt;");
    assert_eq!(
        tokens,
        vec![
            Token::Character("\u{2242}\u{338}\u{2267}\u{338}\u{226B}\u{20D2}".into()),
            Token::EndOfFile
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn named_references_legacy_no_semicolon() {
    // `&notit;` -> the legacy `not` (U+00AC) + literal `it;`, with the
    // spec's missing-semicolon-after-character-reference parse error.
    let (tokens, errs) = tokenize("&notit;");
    assert_eq!(
        tokens,
        vec![Token::Character("\u{AC}it;".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
    assert!(errs[0].message.contains("missing semicolon"));
}

#[test]
fn named_references_longest_match() {
    // `&notin;` is the single entity U+2209, no error...
    let (tokens, errs) = tokenize("&notin;");
    assert_eq!(
        tokens,
        vec![Token::Character("\u{2209}".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // ...while `&not in;` is the legacy `not` + literal " in;".
    let (tokens, errs) = tokenize("&not in;");
    assert_eq!(
        tokens,
        vec![Token::Character("\u{AC} in;".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);
}

#[test]
fn named_references_semicolon_required_stay_literal() {
    // With the `;` the entity decodes...
    let (tokens, errs) = tokenize("&CounterClockwiseContourIntegral;");
    assert_eq!(
        tokens,
        vec![Token::Character("\u{2233}".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // ...without it the name is not a legacy entity and stays literal.
    // (No error either: no `;` follows, so the ambiguous ampersand state
    // stays silent.)
    let (tokens, errs) = tokenize("&CounterClockwiseContourIntegral x");
    assert_eq!(
        tokens,
        vec![
            Token::Character("&CounterClockwiseContourIntegral x".into()),
            Token::EndOfFile
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn named_references_unknown_stay_literal() {
    // Without `;`: literal, no error.
    let (tokens, errs) = tokenize("&bogus");
    assert_eq!(
        tokens,
        vec![Token::Character("&bogus".into()), Token::EndOfFile]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);

    // With `;`: still literal, one unknown-named-character-reference error.
    let (tokens, errs) = tokenize("&bogus;");
    assert_eq!(
        tokens,
        vec![Token::Character("&bogus;".into()), Token::EndOfFile]
    );
    assert_eq!(errs.len(), 1);

    // Unknown names in attribute values behave the same way.
    let (tokens, errs) = tokenize(r#"<a t="&bogus;">"#);
    match &tokens[0] {
        Token::StartTag { attributes, .. } => {
            assert_eq!(attributes, &vec![attr("t", "&bogus;")]);
        }
        other => panic!("expected start tag, got {:?}", other),
    }
    assert_eq!(errs.len(), 1);
}

#[test]
fn named_references_common_and_numeric() {
    // The everyday references, named and numeric.
    let (tokens, errs) = tokenize("&amp; &nbsp; &#65; &#x1F600;");
    assert_eq!(
        tokens,
        vec![
            Token::Character("& \u{A0} A \u{1F600}".into()),
            Token::EndOfFile
        ]
    );
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}

#[test]
fn named_references_rcdata_decodes_full_table() {
    // RCDATA (special text mode with decode) follows the same rules:
    // semicolon entities decode, legacy matches record the error.
    let mut t = Tokenizer::new("&NotEqualTilde;&notit;</textarea>");
    t.set_special_text_mode("textarea", true);
    assert_eq!(
        t.next_token(),
        Token::Character("\u{2242}\u{338}\u{AC}it;".into())
    );
    assert_eq!(
        t.next_token(),
        Token::EndTag {
            name: "textarea".into()
        }
    );
    assert_eq!(t.next_token(), Token::EndOfFile);
    assert_eq!(t.errors().len(), 1); // missing semicolon after `not`
}

#[test]
fn named_references_attribute_value_quirk() {
    // Historical quirk: in an attribute value `&notit;` is not a reference
    // (legacy match followed by an alphanumeric), and no error is recorded.
    let (tokens, errs) = tokenize(r#"<a t="&notit;">"#);
    match &tokens[0] {
        Token::StartTag { attributes, .. } => {
            assert_eq!(attributes, &vec![attr("t", "&notit;")]);
        }
        other => panic!("expected start tag, got {:?}", other),
    }
    assert!(errs.is_empty(), "unexpected errors: {:?}", errs);
}
