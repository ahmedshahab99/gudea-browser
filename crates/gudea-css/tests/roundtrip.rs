//! Integration tests for gudea-css: public API, end-to-end parsing,
//! specificity semantics and serialization fixed points.

use gudea_css::{
    parse_selectors, parse_stylesheet, AttrOp, Combinator, PseudoClass, PseudoElement, Rule, Token,
    Tokenizer,
};

fn assert_fixed_point(css: &str) {
    let r1 = parse_stylesheet(css);
    let s1 = r1.stylesheet.to_css();
    let r2 = parse_stylesheet(&s1);
    let s2 = r2.stylesheet.to_css();
    assert_eq!(s1, s2, "serialization is not a fixed point for {:?}", css);
    assert!(
        r2.errors.is_empty(),
        "re-parse of serialized CSS produced errors for {:?}: {:?}",
        css,
        r2.errors
    );
}

#[test]
fn end_to_end_stylesheet() {
    let css = r#"
        @charset "utf-8";
        @import url("reset.css");
        /* comment */
        @media screen and (min-width: 100px) {
            div > p.intro::before { color: red !important; --gap: 1px /*keep*/ 2px }
        }
        @font-face { src: url(f.woff2) format("woff2") }
    "#;
    let r = parse_stylesheet(css);
    assert!(r.errors.is_empty(), "unexpected errors: {:?}", r.errors);
    assert_eq!(r.stylesheet.rules.len(), 4);

    match &r.stylesheet.rules[2] {
        Rule::At(at) => {
            assert_eq!(at.name, "media");
            assert_eq!(at.prelude, "screen and (min-width: 100px)");
            match &at.block {
                gudea_css::AtRuleBlock::Rules(rules) => {
                    assert_eq!(rules.len(), 1);
                    match &rules[0] {
                        Rule::Qualified(q) => {
                            assert_eq!(q.selector_list.to_css(), "div > p.intro::before");
                            assert_eq!(q.declarations.len(), 2);
                            assert!(q.declarations[0].important);
                            assert_eq!(q.declarations[0].value_raw, "red");
                            assert!(q.declarations[1].is_custom_property);
                            assert_eq!(q.declarations[1].value_raw, "1px /*keep*/ 2px");
                        }
                        _ => panic!("expected qualified rule"),
                    }
                }
                _ => panic!("expected nested rule list"),
            }
        }
        _ => panic!("expected @media at-rule"),
    }
}

#[test]
fn fixed_points() {
    assert_fixed_point("a { color: red }");
    assert_fixed_point("*|a.b#c[d=\"e\" i] ~ :nth-child(-n+3 of .x, #y) { --v: 0 1px }");
    assert_fixed_point("@supports (display: grid) { .g { display: grid } }");
    assert_fixed_point("@media x { @media y { a { color: red } } }");
    assert_fixed_point("@namespace svg url(http://www.w3.org/2000/svg);");
    assert_fixed_point("p::before, p:before, ::after { top: 0 }");
    assert_fixed_point(".\\31 23 { color: red }");
    assert_fixed_point("a{--x:}");
}

#[test]
fn legacy_pseudo_elements_normalize_and_stabilize() {
    let r = parse_stylesheet("p:before { color: red }");
    assert!(r.errors.is_empty());
    assert_eq!(r.stylesheet.to_css(), "p::before { color: red }");
    // Second pass is a fixed point.
    assert_eq!(
        parse_stylesheet(&r.stylesheet.to_css()).stylesheet.to_css(),
        "p::before { color: red }"
    );
}

#[test]
fn specificity_comparisons() {
    let id = parse_selectors("#a").unwrap().0[0].specificity();
    let class = parse_selectors(".b").unwrap().0[0].specificity();
    let ty = parse_selectors("c").unwrap().0[0].specificity();
    assert_eq!(id, (1, 0, 0));
    assert_eq!(class, (0, 1, 0));
    assert_eq!(ty, (0, 0, 1));
    assert!(id > class && class > ty);

    // :where() contributes nothing.
    let w = parse_selectors(":where(#a .b c)").unwrap().0[0].specificity();
    assert_eq!(w, (0, 0, 0));

    // :is() / :not() take the most specific argument.
    let i = parse_selectors(":is(#a, .b, c)").unwrap().0[0].specificity();
    assert_eq!(i, (1, 0, 0));
    let n = parse_selectors(":not(.b c)").unwrap().0[0].specificity();
    assert_eq!(n, (0, 1, 1));

    // :nth-child(...) is a pseudo-class; `of S` adds the max of S.
    let nth = parse_selectors(":nth-child(2n of #a .b)").unwrap().0[0].specificity();
    assert_eq!(nth, (1, 2, 0));
    let nth_plain = parse_selectors(":nth-child(2n+1)").unwrap().0[0].specificity();
    assert_eq!(nth_plain, (0, 1, 0));

    // Pseudo-elements count as types.
    let pe = parse_selectors("a::before").unwrap().0[0].specificity();
    assert_eq!(pe, (0, 0, 2));
}

#[test]
fn selector_ast_shape() {
    let l = parse_selectors("ns|tag.cls#id[href^=\"h\" i] > :hover + :checked ~ ::marker, :root")
        .unwrap();
    assert_eq!(l.0.len(), 2);
    let s = &l.0[0];
    assert_eq!(s.rest.len(), 3);
    assert_eq!(s.rest[0].0, Combinator::Child);
    assert_eq!(s.rest[1].0, Combinator::NextSibling);
    assert_eq!(s.rest[2].0, Combinator::LaterSibling);
    // Compound 0: type, class, id, attribute.
    assert_eq!(s.first.0.len(), 4);
    match &s.first.0[3] {
        gudea_css::SimpleSelector::Attribute(a) => {
            assert_eq!(a.name, "href");
            assert_eq!(a.op, Some(AttrOp::Prefix));
            assert_eq!(a.value.as_deref(), Some("h"));
        }
        _ => panic!("expected attribute selector"),
    }
    // Compound 1 is :hover, compound 2 :checked, compound 3 ::marker.
    assert_eq!(
        s.rest[2].1 .0[0],
        gudea_css::SimpleSelector::PseudoElement(PseudoElement::Marker)
    );
    assert_eq!(
        l.0[1].first.0[0],
        gudea_css::SimpleSelector::PseudoClass(PseudoClass::Root)
    );
}

#[test]
fn unknown_selectors_drop_the_rule() {
    let r = parse_stylesheet("a { color: red }\nb:nth-last-child(c) { color: blue }\n");
    assert_eq!(r.stylesheet.rules.len(), 1);
    assert!(!r.errors.is_empty());
}

#[test]
fn number_tokens_round_trip_exactly() {
    let r = Tokenizer::tokenize("1.50 2e1px 50%");
    let kinds: Vec<&Token> = r.tokens.iter().map(|t| &t.token).collect();
    match kinds[0] {
        Token::Number { repr, integer, .. } => {
            assert_eq!(repr, "1.50");
            assert!(!integer);
        }
        other => panic!("expected number, got {:?}", other),
    }
    match kinds[2] {
        Token::Dimension {
            repr,
            unit,
            integer,
            ..
        } => {
            assert_eq!(repr, "2e1");
            assert_eq!(unit, "px");
            assert!(!integer);
        }
        other => panic!("expected dimension, got {:?}", other),
    }
    match kinds[4] {
        Token::Percentage { repr, integer, .. } => {
            assert_eq!(repr, "50");
            assert!(integer);
        }
        other => panic!("expected percentage, got {:?}", other),
    }
}

#[test]
fn tokenizer_comment_offsets_kept() {
    let r = Tokenizer::tokenize("a/*one*/b/*two*/");
    assert_eq!(r.comments, vec![(1, 8), (9, 16)]);
    assert_eq!(r.tokens.len(), 2);
}
