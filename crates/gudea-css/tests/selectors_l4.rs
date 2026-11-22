//! Integration tests for the documented functional-selector subset:
//! `:is()`, `:where()`, `:not()`, `:has()`, `:nth-child(an+b)` and
//! `:nth-of-type()` using the existing selector AST, specificity rules and
//! serialization.

use gudea_css::{parse_selectors, parse_stylesheet, PseudoClass, Rule, SimpleSelector};

fn sel(src: &str) -> gudea_css::SelectorList {
    parse_selectors(src).unwrap_or_else(|e| panic!("parse {:?}: {:?}", src, e))
}

fn pseudo(css: &str) -> PseudoClass {
    match &sel(css).0[0].first.0[0] {
        SimpleSelector::PseudoClass(p) => p.clone(),
        other => panic!("expected a pseudo-class in {:?}, got {:?}", css, other),
    }
}

fn assert_fixed(src: &str) {
    let first = sel(src);
    let rendered = first.to_css();
    let second = sel(&rendered);
    assert_eq!(
        first, second,
        "AST changed across {:?} -> {:?}",
        src, rendered
    );
    assert_eq!(rendered, second.to_css());
}

#[test]
fn is_parses_selector_list_and_is_most_specific() {
    match pseudo(":is(.a, #b, c)") {
        PseudoClass::Is(list) => assert_eq!(list.0.len(), 3),
        other => panic!("expected :is, got {:?}", other),
    }
    assert_eq!(sel(":is(.a, #b, c)").to_css(), ":is(.a, #b, c)");
    assert_eq!(sel(":is(.a, #b, c)").0[0].specificity(), (1, 0, 0));
    assert_fixed(":is(.a, #b, c)");
}

#[test]
fn where_contributes_zero_specificity() {
    match pseudo(":where(#a .b c)") {
        PseudoClass::Where(list) => assert_eq!(list.0.len(), 1),
        other => panic!("expected :where, got {:?}", other),
    }
    assert_eq!(sel(":where(#a .b c)").0[0].specificity(), (0, 0, 0));
    assert_eq!(sel("a:where(#x)").0[0].specificity(), (0, 0, 1));
    assert_fixed(":where(#a .b c)");
}

#[test]
fn not_accepts_single_selector_and_list() {
    match pseudo(":not(.a)") {
        PseudoClass::Not(list) => assert_eq!(list.0.len(), 1),
        other => panic!("expected :not, got {:?}", other),
    }
    match pseudo(":not(.a, #b)") {
        PseudoClass::Not(list) => assert_eq!(list.0.len(), 2),
        other => panic!("expected :not, got {:?}", other),
    }
    assert_eq!(sel(":not(#a)").0[0].specificity(), (1, 0, 0));
    assert_fixed(":not(.a, #b)");
}

#[test]
fn nth_child_an_plus_b_variants() {
    assert_eq!(
        pseudo(":nth-child(2n+1)"),
        PseudoClass::NthChild {
            a: 2,
            b: 1,
            of: None
        }
    );
    assert_eq!(
        pseudo(":nth-child(-n+3)"),
        PseudoClass::NthChild {
            a: -1,
            b: 3,
            of: None
        }
    );
    assert_eq!(
        pseudo(":nth-child(2n-3)"),
        PseudoClass::NthChild {
            a: 2,
            b: -3,
            of: None
        }
    );
    assert_eq!(
        pseudo(":nth-child(3)"),
        PseudoClass::NthChild {
            a: 0,
            b: 3,
            of: None
        }
    );
    for src in [
        ":nth-child(odd)",
        ":nth-child(even)",
        ":nth-child(2n)",
        ":nth-child(-n+3)",
        ":nth-child(2n-3)",
        ":nth-child(3)",
    ] {
        let rendered = sel(src).to_css();
        assert_eq!(sel(&rendered).to_css(), rendered, "unstable for {:?}", src);
    }
}

#[test]
fn nth_child_of_selector_list_and_specificity() {
    match pseudo(":nth-child(2n of .a, #b)") {
        PseudoClass::NthChild { a, b, of } => {
            assert_eq!((a, b), (2, 0));
            assert_eq!(of.unwrap().0.len(), 2);
        }
        other => panic!("expected :nth-child, got {:?}", other),
    }
    assert_eq!(sel(":nth-child(2n of #a .b)").0[0].specificity(), (1, 2, 0));
    assert_eq!(sel(":nth-child(2n+1)").0[0].specificity(), (0, 1, 0));
    assert_fixed(":nth-child(odd of .item)");
    assert_fixed(":nth-child(2n-3 of .x, #y)");
}

#[test]
fn nth_of_type_variants() {
    assert_eq!(
        pseudo(":nth-of-type(3)"),
        PseudoClass::NthOfType { a: 0, b: 3 }
    );
    assert_eq!(
        pseudo(":nth-of-type(2n)"),
        PseudoClass::NthOfType { a: 2, b: 0 }
    );
    assert_eq!(sel(":nth-of-type(odd)").to_css(), ":nth-of-type(2n+1)");
    assert_eq!(sel(":nth-of-type(2n)").0[0].specificity(), (0, 1, 0));
    assert_fixed(":nth-of-type(3)");
    assert_fixed(":nth-of-type(2n+1)");
}

#[test]
fn functional_selectors_nest() {
    assert_fixed(":not(:is(.a, .b))");
    assert_fixed(":where(:not(#x), :is(.y, z))");
    assert_fixed(":is(:nth-child(2n of .x), :nth-of-type(3))");
}

#[test]
fn functional_selectors_in_compounds_and_combinators() {
    assert_fixed("ul:not(.x) > li:is(.a, .b) + span:where(#c)");
    assert_fixed("p:nth-child(2n+1)::before");
    let s = sel("div:where(#a) .b");
    assert_eq!(s.0[0].specificity(), (0, 1, 1));
}

#[test]
fn unsupported_functional_selectors_are_rejected() {
    for src in [
        ":nth-last-child(2)",
        ":nth-last-of-type(2)",
        ":lang(en)",
        ":dir(ltr)",
        ":is()",
        ":not()",
        ":nth-child()",
        ":nth-of-type(1.5)",
    ] {
        assert!(
            parse_selectors(src).is_err(),
            "{:?} should be rejected",
            src
        );
    }
}

#[test]
fn stylesheet_round_trip_with_functional_selectors() {
    for css in [
        ":is(.a, #b) > :where(c, .d) { color: red }",
        "li:nth-child(2n of .x) { color: blue }",
        "p:not(:is(.a, .b))::before { top: 0 }",
        "@media screen { :nth-of-type(3) { color: green } }",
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
        assert_eq!(first.stylesheet, second.stylesheet);
    }
}

#[test]
fn functional_pseudo_classes_are_not_pseudo_elements() {
    let list = sel("p:is(.a)::after");
    assert_eq!(list.0[0].first.0.len(), 3);
    assert!(matches!(
        list.0[0].first.0[2],
        SimpleSelector::PseudoElement(_)
    ));
    assert_eq!(list.to_css(), "p:is(.a)::after");
}

#[test]
fn malformed_functional_selectors_drop_the_rule() {
    let parsed = parse_stylesheet(
        "a { color: red }\nb:nth-last-child(c) { color: blue }\n:is() { color: green }",
    );
    assert_eq!(parsed.stylesheet.rules.len(), 1);
    assert!(!parsed.errors.is_empty());
    match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => assert_eq!(q.selector_list.to_css(), "a"),
        _ => panic!("expected a qualified rule"),
    }
}
