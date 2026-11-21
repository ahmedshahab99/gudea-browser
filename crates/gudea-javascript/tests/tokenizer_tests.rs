//! Tokenizer integration tests: token streams, goal switching (regex vs
//! division), numbers, strings/escapes, templates, punctuators, flags.

use gudea_javascript::token::{
    LexGoal, NumericValue, Punct, TemplatePos, Token, TokenFlags, TokenKind,
};
use gudea_javascript::tokenizer::Tokenizer;
use gudea_javascript::SyntaxErrorKind;

/// Lex the whole source, choosing Div/RegExp goal by the previous token
/// (operand → next is Div; operator position → RegExp), mirroring how the
/// parser drives the scanner.
fn lex_auto(src: &str) -> Vec<Token<'_>> {
    let mut tz = Tokenizer::new(src).unwrap();
    let mut out = Vec::new();
    let mut goal = LexGoal::RegExp;
    loop {
        let t = tz.next_token(goal).unwrap();
        let is_operand_end = matches!(
            &t.kind,
            TokenKind::Identifier(_)
                | TokenKind::Numeric { .. }
                | TokenKind::StringLit { .. }
                | TokenKind::Regex { .. }
        ) || matches!(
            &t.kind,
            TokenKind::Keyword(k)
                if matches!(
                    k,
                    gudea_javascript::token::Keyword::This
                        | gudea_javascript::token::Keyword::True
                        | gudea_javascript::token::Keyword::False
                        | gudea_javascript::token::Keyword::Null
                        | gudea_javascript::token::Keyword::Super
                )
        ) || matches!(
            &t.kind,
            TokenKind::Punctuator(
                Punct::RParen
                    | Punct::RBracket
                    | Punct::RBrace
                    | Punct::PlusPlus
                    | Punct::MinusMinus
            )
        );
        let done = matches!(t.kind, TokenKind::Eof);
        if !done {
            out.push(t);
        }
        if done {
            break;
        }
        goal = if is_operand_end {
            LexGoal::Div
        } else {
            LexGoal::RegExp
        };
    }
    out
}

fn kind_names(tokens: &[Token<'_>]) -> Vec<String> {
    tokens.iter().map(|t| t.to_string()).collect()
}

#[test]
fn division_chain_a_div_b_div_c() {
    // `a / b / c` — all three slashes are division (Div goal).
    let names = kind_names(&lex_auto("a / b / c"));
    assert_eq!(
        names,
        vec!["ident(a)", "punct(/)", "ident(b)", "punct(/)", "ident(c)"]
    );
}

#[test]
fn postfix_plusplus_switches_to_division() {
    // `x++ /y/` — after `x++` the goal is Div, so `/y/` is NOT a regex:
    // it lexes as `/`, `y`, `/`.
    let names = kind_names(&lex_auto("x++ /y/"));
    assert_eq!(
        names,
        vec!["ident(x)", "punct(++)", "punct(/)", "ident(y)", "punct(/)"]
    );
}

#[test]
fn regex_after_operator() {
    // `x = /y/g` — after `=` we are in operand position: regex literal.
    let names = kind_names(&lex_auto("x = /y/g"));
    assert_eq!(names, vec!["ident(x)", "punct(=)", "regex(/y/ g)"]);
}

#[test]
fn regex_after_return_keyword() {
    let names = kind_names(&lex_auto("return /re/;"));
    assert_eq!(names, vec!["keyword(return)", "regex(/re/ )", "punct(;)"]);
}

#[test]
fn regex_body_with_class_and_escapes() {
    // `[/]/` is a valid regex: the `/` inside the class does not end it.
    let names = kind_names(&lex_auto("x = /[/]/"));
    assert_eq!(names[2], "regex(/[/]/ )");
    let names = kind_names(&lex_auto("x = /a\\/b/"));
    assert_eq!(names[2], "regex(/a\\/b/ )");
}

#[test]
fn regex_flags_validated() {
    let mut tz = Tokenizer::new("/a/z").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::InvalidRegexFlags);
    let mut tz = Tokenizer::new("/a/gg").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::InvalidRegexFlags);
}

#[test]
fn template_head_substitution_tail() {
    // `a${b}c` template: Head chunk, expression tokens, Tail chunk.
    let src = "`a${b}c`";
    let mut tz = Tokenizer::new(src).unwrap();
    let t1 = tz.next_token(LexGoal::RegExp).unwrap();
    match &t1.kind {
        TokenKind::Template { raw, cooked, pos } => {
            assert_eq!(*raw, "a");
            assert_eq!(*pos, TemplatePos::Head);
            assert_eq!(cooked.as_ref().unwrap(), "a");
        }
        other => panic!("expected template head, got {}", other),
    }
    let t2 = tz.next_token(LexGoal::Div).unwrap();
    assert!(t2.is_ident_named("b"));
    // Parser sees the `}` as a punctuator, then resumes the template.
    let t3 = tz.next_token(LexGoal::Div).unwrap();
    assert!(matches!(t3.kind, TokenKind::Punctuator(Punct::RBrace)));
    let t4 = tz.next_template_chunk().unwrap();
    match &t4.kind {
        TokenKind::Template { raw, pos, .. } => {
            assert_eq!(*raw, "c");
            assert_eq!(*pos, TemplatePos::Tail);
        }
        other => panic!("expected template tail, got {}", other),
    }
    assert!(matches!(
        tz.next_token(LexGoal::RegExp).unwrap().kind,
        TokenKind::Eof
    ));
}

#[test]
fn template_nesting_via_tail_reentry() {
    // `${`${x}`}` — inner template resumes correctly.
    let src = "`${`${x}`}`";
    let mut tz = Tokenizer::new(src).unwrap();
    let t1 = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(matches!(
        t1.kind,
        TokenKind::Template {
            pos: TemplatePos::Head,
            ..
        }
    ));
    let t2 = tz.next_token(LexGoal::RegExp).unwrap(); // inner backtick chunk
    assert!(matches!(
        t2.kind,
        TokenKind::Template {
            pos: TemplatePos::Head,
            ..
        }
    ));
    assert!(tz.next_token(LexGoal::Div).unwrap().is_ident_named("x"));
    let inner_tail = tz.next_template_chunk().unwrap();
    assert!(matches!(
        inner_tail.kind,
        TokenKind::Template {
            pos: TemplatePos::Tail,
            ..
        }
    ));
    let outer_tail = tz.next_template_chunk().unwrap();
    assert!(matches!(
        outer_tail.kind,
        TokenKind::Template {
            pos: TemplatePos::Tail,
            ..
        }
    ));
}

#[test]
fn template_bad_escape_cooked_err() {
    let mut tz = Tokenizer::new("`\\u{110000}`").unwrap();
    match tz.next_token(LexGoal::RegExp).unwrap().kind {
        TokenKind::Template { raw, cooked, .. } => {
            assert_eq!(raw, "\\u{110000}");
            assert!(cooked.is_err(), "bad escape must produce Err cooked");
        }
        other => panic!("{}", other),
    }
}

#[test]
fn numeric_literals_values() {
    let cases: &[(&str, f64)] = &[
        ("0x1F", 31.0),
        ("0o17", 15.0),
        ("0b1010", 10.0),
        ("1_000", 1000.0),
        ("1e3", 1000.0),
        ("1.5", 1.5),
        (".5", 0.5),
        ("0755", 493.0), // legacy octal (sloppy): 0o755
    ];
    for (src, want) in cases {
        let mut tz = Tokenizer::new(src).unwrap();
        match tz.next_token(LexGoal::RegExp).unwrap().kind {
            TokenKind::Numeric {
                value: NumericValue::Float(v),
                ..
            } => assert_eq!(v, *want, "value of {}", src),
            other => panic!("{}: {}", src, other),
        }
    }
}

#[test]
fn bigint_literals() {
    let mut tz = Tokenizer::new("1n").unwrap();
    match tz.next_token(LexGoal::RegExp).unwrap().kind {
        TokenKind::Numeric {
            value: NumericValue::BigInt { radix, digits },
            ..
        } => {
            assert_eq!(radix, 10);
            assert_eq!(digits, "1");
        }
        other => panic!("{}", other),
    }
    let mut tz = Tokenizer::new("0x1fn").unwrap();
    match tz.next_token(LexGoal::RegExp).unwrap().kind {
        TokenKind::Numeric {
            value: NumericValue::BigInt { radix, digits },
            ..
        } => {
            assert_eq!(radix, 16);
            assert_eq!(digits, "1f");
        }
        other => panic!("{}", other),
    }
    // BigInt on decimals with `.` is an error.
    let mut tz = Tokenizer::new("1.5n").unwrap();
    assert!(tz.next_token(LexGoal::RegExp).is_err());
}

#[test]
fn legacy_octal_flag() {
    let mut tz = Tokenizer::new("0755").unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(t.flags.contains(TokenFlags::LEGACY_OCTAL));
    let mut tz = Tokenizer::new("08").unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(t.flags.contains(TokenFlags::LEGACY_OCTAL));
}

#[test]
fn numeric_separator_errors() {
    for src in ["1_", "1__0", "0x_1", "0b"] {
        let mut tz = Tokenizer::new(src).unwrap();
        let r = tz.next_token(LexGoal::RegExp);
        assert!(r.is_err(), "expected error for {:?}", src);
    }
}

#[test]
fn number_followed_by_identifier_is_error() {
    let mut tz = Tokenizer::new("3in").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::NumberFollowedByIdent);
    // `1.2.3` lexes as `1.2` + `.3`; the parser rejects the chain (covered
    // in parser_tests::error_span_number_chain).
    let mut tz = Tokenizer::new("1.2.3").unwrap();
    let t1 = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(matches!(&t1.kind, TokenKind::Numeric { raw, .. } if *raw == "1.2"));
    let t2 = tz.next_token(LexGoal::Div).unwrap();
    assert!(matches!(&t2.kind, TokenKind::Numeric { raw, .. } if *raw == ".3"));
}

#[test]
fn string_escapes_cooking() {
    let mut tz = Tokenizer::new(r#""a\n\t\x41\u{1F600}""#).unwrap();
    match tz.next_token(LexGoal::RegExp).unwrap().kind {
        TokenKind::StringLit { cooked, .. } => {
            assert_eq!(cooked, "a\n\tA\u{1F600}");
        }
        other => panic!("{}", other),
    }
    // Line continuation joins lines.
    let mut tz = Tokenizer::new("\"a\\\nb\"").unwrap();
    match tz.next_token(LexGoal::RegExp).unwrap().kind {
        TokenKind::StringLit { cooked, .. } => assert_eq!(cooked, "ab"),
        other => panic!("{}", other),
    }
}

#[test]
fn legacy_octal_escape_flagged() {
    let mut tz = Tokenizer::new(r#""a\061b""#).unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(t.flags.contains(TokenFlags::OCTAL_ESCAPE));
    match t.kind {
        TokenKind::StringLit { cooked, .. } => assert_eq!(cooked, "a1b"),
        other => panic!("{}", other),
    }
}

#[test]
fn lone_surrogate_flagged() {
    let mut tz = Tokenizer::new(r#""\uD800""#).unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    assert!(t.flags.contains(TokenFlags::LONE_SURROGATE));
    match t.kind {
        TokenKind::StringLit { cooked, .. } => assert_eq!(cooked, "\u{FFFD}"),
        other => panic!("{}", other),
    }
}

#[test]
fn unterminated_string_error() {
    let mut tz = Tokenizer::new("\"abc\ndef").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::UnterminatedString);
    assert_eq!(err.span.start, 0);
}

#[test]
fn escaped_identifier_and_reserved_word() {
    let mut tz = Tokenizer::new("\\u0061bc").unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    match &t.kind {
        TokenKind::Identifier(name) => assert_eq!(name.as_ref(), "abc"),
        other => panic!("{}", other),
    }
    assert!(t.flags.contains(TokenFlags::CONTAINS_ESCAPE));
    // Escaped reserved word is an early error.
    let mut tz = Tokenizer::new("\\u0069f").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::EscapedReservedWord);
}

#[test]
fn unicode_identifier() {
    let mut tz = Tokenizer::new("π = 1").unwrap();
    let t = tz.next_token(LexGoal::RegExp).unwrap();
    match &t.kind {
        TokenKind::Identifier(name) => assert_eq!(name.as_ref(), "π"),
        other => panic!("{}", other),
    }
}

#[test]
fn contextual_keywords_stay_identifiers() {
    let names = kind_names(&lex_auto("let async of get set static"));
    assert_eq!(
        names,
        vec![
            "ident(let)",
            "ident(async)",
            "ident(of)",
            "ident(get)",
            "ident(set)",
            "ident(static)"
        ]
    );
    let names = kind_names(&lex_auto("class"));
    assert_eq!(names, vec!["keyword(class)"]);
}

#[test]
fn punctuator_maximal_munch() {
    let names = kind_names(&lex_auto("?? ?. ??= ||= &&= **= ** => ... >>>= === !=="));
    assert_eq!(
        names,
        vec![
            "punct(??)",
            "punct(?.)",
            "punct(??=)",
            "punct(||=)",
            "punct(&&=)",
            "punct(**=)",
            "punct(**)",
            "punct(=>)",
            "punct(...)",
            "punct(>>>=)",
            "punct(===)",
            "punct(!==)"
        ]
    );
}

#[test]
fn optional_chain_not_before_digit() {
    // `a?.5:b` is the ternary `a ? .5 : b` — `?.` before a digit splits.
    let names = kind_names(&lex_auto("a?.5:b"));
    assert_eq!(
        names,
        vec!["ident(a)", "punct(?)", "number(.5)", "punct(:)", "ident(b)"]
    );
}

#[test]
fn hashbang_is_trivia() {
    let names = kind_names(&lex_auto("#!/usr/bin/env node\nx"));
    assert_eq!(names, vec!["ident(x)"]);
}

#[test]
fn comments_and_newline_flags() {
    let toks = lex_auto("a // c\n/* d\ne */ b");
    assert_eq!(kind_names(&toks), vec!["ident(a)", "ident(b)"]);
    assert!(!toks[0].newline_before());
    assert!(toks[1].newline_before());
}

#[test]
fn unterminated_comment_error() {
    let mut tz = Tokenizer::new("/* nope").unwrap();
    let err = tz.next_token(LexGoal::RegExp).unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::UnterminatedComment);
}

#[test]
fn spans_are_exact() {
    let toks = lex_auto("let x = 42;");
    assert_eq!(toks[0].span.start, 0);
    assert_eq!(toks[0].span.end, 3);
    assert_eq!(toks[1].span.start, 4);
    assert_eq!(toks[1].span.end, 5);
    assert_eq!(toks[3].span.start, 8);
    assert_eq!(toks[3].span.end, 10);
}

// ---- goal symbol at an ASI statement boundary ------------------------------

#[test]
fn slash_after_asi_newline_is_a_regexp_goal_token() {
    // `return\n/2/.test('2')`: the restricted `return` production inserts a
    // semicolon at the newline. The lookahead that proved ASI was taken in
    // Div goal (where the leading `/` is a division punctuator); re-scanning
    // from the same checkpoint in RegExp goal must yield a regex literal.
    let mut tz = Tokenizer::new("return\n/2/.test('2')").unwrap();
    assert_eq!(
        tz.next_token(LexGoal::RegExp).unwrap().to_string(),
        "keyword(return)"
    );
    let checkpoint = tz.state();
    let as_div = tz.next_token(LexGoal::Div).unwrap();
    assert!(as_div.newline_before(), "ASI needs a line terminator");
    assert_eq!(as_div.to_string(), "punct(/)");
    tz.restore(checkpoint);
    let as_regexp = tz.next_token(LexGoal::RegExp).unwrap();
    assert_eq!(as_regexp.to_string(), "regex(/2/ )");
}

#[test]
fn slash_across_newline_stays_division_when_expression_continues() {
    // ECMA-262 §12 goal-symbol note: if the syntactic context after a
    // LineTerminator permits division, NO semicolon is inserted there. Thus
    // `a\n/2` is `a / 2`, not `a; /2/`, and Div goal must be kept.
    let toks = lex_auto("a\n/2");
    assert_eq!(kind_names(&toks), vec!["ident(a)", "punct(/)", "number(2)"]);
    assert!(toks[1].newline_before());
}
