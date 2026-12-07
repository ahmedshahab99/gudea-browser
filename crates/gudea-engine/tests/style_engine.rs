//! Integration tests for the GUDEA style subsystem (task-9): selector
//! matching, cascade, inheritance, computed values, UA defaults and
//! non-element handling.
//!
//! Every test exercises the public API of `gudea-engine` against real
//! `gudea-dom` documents and real `gudea-css` stylesheets.

use gudea_css::{parse_selectors, parse_stylesheet, SelectorList};
use gudea_dom::{Document, NodeId};
use gudea_engine::matching::{matches_selector, matches_selector_list};
use gudea_engine::style::{
    BoxSizing, Color, ComputedStyle, DisplayMode, OverflowMode, PositionMode, SizeValue,
    StyleEngine, TextAlign, WhiteSpaceMode,
};
use gudea_engine::values::parse_color;

/// Creates an element with attributes under `parent`.
fn el(doc: &mut Document, tag: &str, attrs: &[(&str, &str)], parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    for (k, v) in attrs {
        doc.set_attribute(e, k, v).unwrap();
    }
    doc.append_child(parent, e).unwrap();
    e
}

/// Appends a text node.
fn text(doc: &mut Document, parent: NodeId, s: &str) -> NodeId {
    let t = doc.create_text(s);
    doc.append_child(parent, t).unwrap();
    t
}

/// Parses a selector list; panics on parse failure.
fn sel_list(css: &str) -> SelectorList {
    parse_selectors(css).expect("selector should parse")
}

/// Matches `css` (single selector) against `id`.
fn m(doc: &Document, id: NodeId, css: &str) -> bool {
    matches_selector(doc, id, &sel_list(css).0[0])
}

/// Registers `css` as a stylesheet in `engine`; asserts clean parse.
fn add_sheet(engine: &mut StyleEngine, css: &str) {
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "stylesheet should parse: {}", css);
    engine.add_stylesheet(parsed.stylesheet);
}

// ---------------------------------------------------------------------------
// Selector matching
// ---------------------------------------------------------------------------

#[test]
fn combinator_matching() {
    let mut doc = Document::new();
    let root = doc.root();
    let div = el(&mut doc, "div", &[], root);
    let p = el(&mut doc, "p", &[], div);
    // A text node between element siblings must not break `+`/`~`.
    text(&mut doc, div, "between");
    let span = el(&mut doc, "span", &[], div);
    let em = el(&mut doc, "em", &[], span);

    // Descendant.
    assert!(m(&doc, em, "div em"));
    assert!(!m(&doc, em, "p em"));
    // Child.
    assert!(m(&doc, em, "span > em"));
    assert!(!m(&doc, em, "div > em"));
    assert!(m(&doc, em, "div span > em"));
    // Next sibling.
    assert!(m(&doc, span, "p + span"));
    assert!(!m(&doc, p, "p + span"));
    assert!(!m(&doc, span, "em + span"));
    // Later sibling.
    assert!(m(&doc, span, "p ~ span"));
    assert!(!m(&doc, p, "p ~ span"));
    // Selector list.
    assert!(matches_selector_list(&doc, em, &sel_list("nope, span em")));
    assert!(!matches_selector_list(
        &doc,
        em,
        &sel_list("nope, also-nope")
    ));
}

#[test]
fn type_universal_id_class_matching() {
    let mut doc = Document::new();
    let root = doc.root();
    let div = el(
        &mut doc,
        "div",
        &[("id", "Main"), ("class", "alpha beta")],
        root,
    );
    assert!(m(&doc, div, "div"));
    assert!(m(&doc, div, "*"));
    assert!(!m(&doc, div, "span"));
    // Ids are case-sensitive; tag names are not.
    assert!(m(&doc, div, "#Main"));
    assert!(!m(&doc, div, "#main"));
    assert!(m(&doc, div, "DIV.alpha"));
    assert!(m(&doc, div, ".beta.alpha"));
    assert!(!m(&doc, div, ".gamma"));
    assert!(m(&doc, div, "div#Main.alpha.beta"));
}

#[test]
fn attribute_operator_matching() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = el(
        &mut doc,
        "a",
        &[
            ("href", "https://Example.com/Path"),
            ("data-x", "one two"),
            ("lang", "en-US"),
            ("empty", ""),
        ],
        root,
    );
    assert!(m(&doc, a, "[href]"));
    assert!(!m(&doc, a, "[missing]"));
    assert!(m(&doc, a, "[href=\"https://Example.com/Path\"]"));
    // Values are case-sensitive by default, case-insensitive with `i`.
    assert!(!m(&doc, a, "[href=\"https://example.com/path\"]"));
    assert!(m(&doc, a, "[href=\"https://example.com/path\" i]"));
    assert!(!m(&doc, a, "[href=\"https://EXAMPLE.COM/PATH\" s]"));
    assert!(m(&doc, a, "[data-x~=two]"));
    assert!(!m(&doc, a, "[data-x~=on]"));
    assert!(m(&doc, a, "[lang|=en]"));
    assert!(!m(&doc, a, "[lang|=e]"));
    assert!(m(&doc, a, "[href^=\"https\"]"));
    assert!(m(&doc, a, "[href$=\"Path\"]"));
    assert!(!m(&doc, a, "[href$=\"path\"]"));
    assert!(m(&doc, a, "[href*=\"Example.com\"]"));
    assert!(m(&doc, a, "[empty=\"\"]"));
    assert!(!m(&doc, a, "[empty^=\"x\"]"));
}

#[test]
fn structural_pseudo_classes() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let s1 = el(&mut doc, "span", &[("id", "s1")], body);
    let s2 = el(&mut doc, "span", &[("id", "s2")], body);
    let d = el(&mut doc, "div", &[("id", "d")], body);
    let lone = el(&mut doc, "i", &[("id", "lone")], d);

    // :root only matches the document element.
    assert!(m(&doc, html, ":root"));
    assert!(!m(&doc, body, ":root"));
    assert!(!m(&doc, s1, ":root"));
    // First/last/only child (element siblings only).
    assert!(m(&doc, s1, "span:first-child"));
    assert!(!m(&doc, s2, ":first-child"));
    assert!(m(&doc, d, "div:last-child"));
    assert!(!m(&doc, s2, ":last-child"));
    assert!(m(&doc, lone, ":only-child"));
    assert!(!m(&doc, s2, ":only-child"));
    // Of-type.
    assert!(m(&doc, s1, "span:first-of-type"));
    assert!(m(&doc, s2, "span:last-of-type"));
    assert!(!m(&doc, s1, ":last-of-type"));
    assert!(m(&doc, d, "div:first-of-type"));
    // :empty (Selectors 4: whitespace-only text still empty).
    assert!(m(&doc, lone, ":empty"));
    assert!(!m(&doc, d, ":empty"));
    text(&mut doc, s1, "x");
    text(&mut doc, s2, "  ");
    assert!(!m(&doc, s1, ":empty"));
    assert!(m(&doc, s2, ":empty"));
}

#[test]
fn functional_pseudo_classes() {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, "body", &[], root);
    let s1 = el(&mut doc, "span", &[("id", "s1"), ("class", "a")], body);
    let s2 = el(&mut doc, "span", &[("id", "s2"), ("class", "b")], body);
    let d = el(&mut doc, "div", &[("id", "d"), ("class", "b")], body);

    assert!(m(&doc, s2, "span:not(.a)"));
    assert!(!m(&doc, s1, "span:not(.a)"));
    assert!(m(&doc, d, ":is(span, div)"));
    assert!(!m(&doc, d, ":where(span)"));
    assert!(m(&doc, s1, ":where(span, em)"));
    // :nth-child(an+b), 1-based over element siblings.
    assert!(m(&doc, s1, ":nth-child(1)"));
    assert!(m(&doc, s2, ":nth-child(2n)"));
    assert!(m(&doc, d, ":nth-child(3)"));
    assert!(!m(&doc, d, ":nth-child(2n)"));
    assert!(m(&doc, s1, ":nth-child(2n+1)"));
    assert!(m(&doc, s2, ":nth-child(even)"));
    // :nth-child(of S).
    assert!(m(&doc, s2, ":nth-child(1 of .b)"));
    assert!(m(&doc, d, ":nth-child(2 of .b)"));
    assert!(!m(&doc, s1, ":nth-child(1 of .b)"));
    // :nth-of-type.
    assert!(m(&doc, s1, "span:nth-of-type(1)"));
    assert!(m(&doc, s2, "span:nth-of-type(2)"));
    assert!(m(&doc, d, "div:nth-of-type(1)"));
    assert!(!m(&doc, s2, "span:nth-of-type(3)"));
}

#[test]
fn has_relative_selectors() {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, "body", &[], root);
    // <div id="a"><p class="x"><span class="y"></span></p></div>
    // <div id="b"></div><p id="after"></p>
    let a = el(&mut doc, "div", &[("id", "a")], body);
    let p = el(&mut doc, "p", &[("class", "x")], a);
    let _span = el(&mut doc, "span", &[("class", "y")], p);
    let b = el(&mut doc, "div", &[("id", "b")], body);
    let after = el(&mut doc, "p", &[("id", "after")], body);

    // Descendant (implicit) and child forms.
    assert!(m(&doc, a, "div:has(p)"));
    assert!(m(&doc, a, "div:has(> p)"));
    assert!(!m(&doc, a, "div:has(> span)"));
    assert!(m(&doc, a, "div:has(span)"));
    // Chains and lists.
    assert!(m(&doc, a, "div:has(p span)"));
    assert!(m(&doc, a, "div:has(> p > span.y)"));
    assert!(m(&doc, a, "div:has(> em, > p)"));
    assert!(!m(&doc, a, "div:has(> em, > section)"));
    // Sibling forms are relative to the anchor.
    assert!(m(&doc, b, "div:has(+ p)"));
    assert!(m(&doc, b, "div:has(~ p)"));
    assert!(!m(&doc, b, "div:has(+ div)"));
    assert!(!m(&doc, after, "p:has(+ p)"));
    // Negation and nesting.
    assert!(m(&doc, b, "div:not(:has(p))"));
    assert!(!m(&doc, a, "div:not(:has(p))"));
    assert!(m(&doc, a, "div:has(p:has(span))"));
    // A subject match requires the anchor itself to match too.
    assert!(!m(&doc, p, "div:has(span)"));
}

#[test]
fn dynamic_pseudo_classes_and_pseudo_elements_never_match() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = el(&mut doc, "a", &[("href", "#")], root);
    let input = el(&mut doc, "input", &[], root);

    // No interaction state exists yet: documented, never faked.
    for css in [
        "a:hover",
        "a:focus",
        "a:active",
        "a:visited",
        "a:link",
        "input:enabled",
        "input:disabled",
        "input:checked",
    ] {
        let target = if css.starts_with("a") { a } else { input };
        assert!(!m(&doc, target, css), "{} must not match", css);
    }
    // Pseudo-elements never match an element.
    assert!(!m(&doc, a, "a::before"));
    assert!(!m(&doc, a, "a::after"));
    assert!(!m(&doc, input, "input::placeholder"));
}

// ---------------------------------------------------------------------------
// Cascade
// ---------------------------------------------------------------------------

/// Builds `<html><body><div id="x" class="c">` and returns (doc, div).
fn simple_doc() -> (Document, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[("id", "x"), ("class", "c")], body);
    (doc, div)
}

#[test]
fn cascade_specificity_beats_source_order() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    // Earlier sheet: high specificity; later sheet: low specificity.
    add_sheet(&mut engine, "#x { color: rgb(1, 0, 0) }");
    add_sheet(&mut engine, ".c { color: rgb(0, 0, 2) }");
    let style = engine.compute(&doc, div);
    assert_eq!(
        style.color,
        Color {
            r: 1,
            g: 0,
            b: 0,
            a: 255
        },
        "id selector must beat class selector even in an earlier sheet"
    );
}

#[test]
fn cascade_source_order_breaks_specificity_ties() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "#x { color: rgb(1, 0, 0) }");
    add_sheet(&mut engine, "#x { color: rgb(0, 1, 0) }");
    let style = engine.compute(&doc, div);
    assert_eq!(
        style.color,
        Color {
            r: 0,
            g: 1,
            b: 0,
            a: 255
        },
        "same specificity: the later registered sheet wins"
    );
    // Within one sheet the later rule wins too.
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { color: rgb(1, 0, 0) } #x { color: rgb(0, 0, 3) }",
    );
    assert_eq!(
        engine.compute(&doc, div).color,
        Color {
            r: 0,
            g: 0,
            b: 3,
            a: 255
        }
    );
}

#[test]
fn cascade_important_beats_specificity_and_order() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    // !important on a low-specificity selector beats a higher-specificity
    // normal declaration, regardless of source order.
    add_sheet(&mut engine, "#x { color: rgb(1, 0, 0) }");
    add_sheet(&mut engine, "* { color: rgb(2, 2, 2) !important }");
    assert_eq!(
        engine.compute(&doc, div).color,
        Color {
            r: 2,
            g: 2,
            b: 2,
            a: 255
        },
        "!important beats specificity"
    );
    // Two !important declarations resolve by specificity, then order.
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "#x { color: rgb(1, 0, 0) !important }");
    add_sheet(&mut engine, ".c { color: rgb(2, 2, 2) !important }");
    assert_eq!(
        engine.compute(&doc, div).color,
        Color {
            r: 1,
            g: 0,
            b: 0,
            a: 255
        },
        "among !important declarations specificity decides"
    );
}

#[test]
fn cascade_selector_list_uses_most_specific_matching_selector() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "#x { color: rgb(3, 0, 0) }");
    add_sheet(&mut engine, ".nope, .c { color: rgb(0, 3, 0) }");
    assert_eq!(
        engine.compute(&doc, div).color,
        Color {
            r: 3,
            g: 0,
            b: 0,
            a: 255
        },
        "the matching selector `.c` has specificity (0,1,0) and loses to `#x`"
    );
}

#[test]
fn invalid_values_fall_through_the_cascade() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    // First declaration has an unsupported value (`justify` is not
    // representable): it must not win; the next candidate applies.
    add_sheet(
        &mut engine,
        "#x { text-align: justify; text-align: center }",
    );
    assert_eq!(engine.compute(&doc, div).text_align, TextAlign::Center);
    // If every candidate is invalid, the initial value applies.
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "#x { text-align: justify }");
    assert_eq!(engine.compute(&doc, div).text_align, TextAlign::Left);
}

#[test]
fn shorthand_declarations_expand_into_longhands() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { margin: 1px 2px 3px 4px; padding: 5px 6px; overflow: hidden scroll; border: 2px solid red }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(s.margin.top, SizeValue::Px(1.0));
    assert_eq!(s.margin.right, SizeValue::Px(2.0));
    assert_eq!(s.margin.bottom, SizeValue::Px(3.0));
    assert_eq!(s.margin.left, SizeValue::Px(4.0));
    assert_eq!(s.padding.top, 5.0);
    assert_eq!(s.padding.right, 6.0);
    assert_eq!(s.padding.bottom, 5.0);
    assert_eq!(s.padding.left, 6.0);
    assert_eq!(s.overflow_x, OverflowMode::Hidden);
    assert_eq!(s.overflow_y, OverflowMode::Scroll);
    assert_eq!(s.border_width.top, 2.0);
    assert_eq!(s.border_width.left, 2.0);
    // The `border` shorthand's color component reaches border_color too.
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    assert_eq!(s.border_color.top, red);
    assert_eq!(s.border_color.right, red);
    assert_eq!(s.border_color.bottom, red);
    assert_eq!(s.border_color.left, red);
}

// ---------------------------------------------------------------------------
// Border colors (additive contract extension: ComputedStyle::border_color)
// ---------------------------------------------------------------------------

#[test]
fn border_shorthand_sets_width_and_color() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "#x { border: 2px solid blue }");
    let s = engine.compute(&doc, div);
    assert_eq!(s.border_width.top, 2.0);
    assert_eq!(s.border_width.right, 2.0);
    assert_eq!(s.border_width.bottom, 2.0);
    assert_eq!(s.border_width.left, 2.0);
    let blue = Color {
        r: 0,
        g: 0,
        b: 255,
        a: 255,
    };
    assert_eq!(s.border_color.top, blue);
    assert_eq!(s.border_color.right, blue);
    assert_eq!(s.border_color.bottom, blue);
    assert_eq!(s.border_color.left, blue);
}

#[test]
fn border_color_per_side_longhands_override_shorthand() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { border-color: green; border-top-color: red; border-left-color: rgb(1, 2, 3) }",
    );
    let s = engine.compute(&doc, div);
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    let green = Color {
        r: 0,
        g: 128,
        b: 0,
        a: 255,
    };
    assert_eq!(
        s.border_color.top, red,
        "border-top-color overrides the shorthand"
    );
    assert_eq!(s.border_color.right, green);
    assert_eq!(s.border_color.bottom, green);
    assert_eq!(
        s.border_color.left,
        Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255
        }
    );

    // The 1-4 value `border-color` shorthand maps top/right/bottom/left.
    let (doc2, div2) = simple_doc();
    let mut engine2 = StyleEngine::new();
    add_sheet(&mut engine2, "#x { border-color: red green blue yellow }");
    let s2 = engine2.compute(&doc2, div2);
    assert_eq!(s2.border_color.top, red);
    assert_eq!(s2.border_color.right, green);
    assert_eq!(
        s2.border_color.bottom,
        Color {
            r: 0,
            g: 0,
            b: 255,
            a: 255
        }
    );
    assert_eq!(
        s2.border_color.left,
        Color {
            r: 255,
            g: 255,
            b: 0,
            a: 255
        }
    );
}

#[test]
fn border_color_currentcolor_resolves_to_own_color() {
    // 1. An explicit `currentcolor` resolves to the element's own color.
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { color: rgb(9, 8, 7); border-color: currentcolor }",
    );
    let s = engine.compute(&doc, div);
    let own = Color {
        r: 9,
        g: 8,
        b: 7,
        a: 255,
    };
    assert_eq!(s.border_color.top, own);
    assert_eq!(s.border_color.right, own);
    assert_eq!(s.border_color.bottom, own);
    assert_eq!(s.border_color.left, own);

    // 2. The CSS initial value is `currentcolor`: undeclared border colors
    //    resolve to the element's computed `color` (pre-extension behavior).
    let (doc2, div2) = simple_doc();
    let mut engine2 = StyleEngine::new();
    add_sheet(
        &mut engine2,
        "#x { color: rgb(3, 4, 5); border-width: 2px }",
    );
    let s2 = engine2.compute(&doc2, div2);
    let own2 = Color {
        r: 3,
        g: 4,
        b: 5,
        a: 255,
    };
    assert_eq!(s2.border_color.top, own2);
    assert_eq!(s2.border_color.bottom, own2);

    // 3. A `border` shorthand without a color component also falls back to
    //    `currentcolor`.
    let (doc3, div3) = simple_doc();
    let mut engine3 = StyleEngine::new();
    add_sheet(
        &mut engine3,
        "#x { color: rgb(7, 7, 7); border: 2px solid }",
    );
    let s3 = engine3.compute(&doc3, div3);
    let own3 = Color {
        r: 7,
        g: 7,
        b: 7,
        a: 255,
    };
    assert_eq!(s3.border_color.left, own3);
    assert_eq!(s3.border_width.left, 2.0);

    // 4. Nothing declared: BLACK (= currentColor of the default color).
    let (doc4, div4) = simple_doc();
    let engine4 = StyleEngine::new();
    let s4 = engine4.compute(&doc4, div4);
    assert_eq!(s4.border_color.top, Color::BLACK);
    assert_eq!(s4.border_color.right, Color::BLACK);
    assert_eq!(s4.border_color.bottom, Color::BLACK);
    assert_eq!(s4.border_color.left, Color::BLACK);
}

#[test]
fn border_color_is_not_inherited() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { border-color: red; color: rgb(1, 1, 1) } span { color: rgb(2, 2, 2) }",
    );
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    assert_eq!(engine.compute(&doc, body).border_color.top, red);
    // Children reset to `currentcolor` = their own color, NOT the parent's
    // red border color.
    let s_div = engine.compute(&doc, div);
    assert_eq!(
        s_div.border_color.top,
        Color {
            r: 1,
            g: 1,
            b: 1,
            a: 255
        }
    );
    let s_span = engine.compute(&doc, span);
    assert_eq!(
        s_span.border_color.left,
        Color {
            r: 2,
            g: 2,
            b: 2,
            a: 255
        }
    );

    // An explicit `inherit` still takes the parent's computed value.
    let mut engine2 = StyleEngine::new();
    add_sheet(
        &mut engine2,
        "body { border-color: red } div { border-color: inherit }",
    );
    assert_eq!(engine2.compute(&doc, div).border_color.bottom, red);
}

#[test]
fn border_color_cascade_specificity() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    // Earlier sheet, higher specificity beats later sheet, lower specificity.
    add_sheet(&mut engine, "#x { border-color: rgb(1, 0, 0) }");
    add_sheet(&mut engine, ".c { border-color: rgb(0, 1, 0) }");
    let s = engine.compute(&doc, div);
    let winner = Color {
        r: 1,
        g: 0,
        b: 0,
        a: 255,
    };
    assert_eq!(s.border_color.top, winner);
    assert_eq!(s.border_color.right, winner);
    assert_eq!(s.border_color.bottom, winner);
    assert_eq!(s.border_color.left, winner);

    // Same specificity: the later declaration wins (source order).
    let (doc2, div2) = simple_doc();
    let mut engine2 = StyleEngine::new();
    add_sheet(
        &mut engine2,
        "#x { border-top-color: rgb(1, 0, 0) } #x { border-top-color: rgb(0, 1, 0) }",
    );
    let s2 = engine2.compute(&doc2, div2);
    assert_eq!(
        s2.border_color.top,
        Color {
            r: 0,
            g: 1,
            b: 0,
            a: 255
        }
    );

    // `!important` beats specificity for border colors like any property.
    let (doc3, div3) = simple_doc();
    let mut engine3 = StyleEngine::new();
    add_sheet(
        &mut engine3,
        "#x { border-color: rgb(1, 0, 0) } .c { border-color: rgb(0, 0, 2) !important }",
    );
    let s3 = engine3.compute(&doc3, div3);
    assert_eq!(
        s3.border_color.top,
        Color {
            r: 0,
            g: 0,
            b: 2,
            a: 255
        }
    );
}

// ---------------------------------------------------------------------------
// Inheritance and CSS-wide keywords
// ---------------------------------------------------------------------------

#[test]
fn inheritance_chain() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "html { color: rgb(9, 8, 7); font-size: 20px; font-weight: 200; line-height: 3; text-align: center; white-space: pre }",
    );
    // Inherited properties flow html -> body -> div -> span unchanged.
    for id in [body, div, span] {
        let s = engine.compute(&doc, id);
        assert_eq!(
            s.color,
            Color {
                r: 9,
                g: 8,
                b: 7,
                a: 255
            }
        );
        assert_eq!(s.font_size, 20.0);
        assert_eq!(s.font_weight, 200);
        assert_eq!(s.line_height, 60.0, "line-height 3 x 20px");
        assert_eq!(s.text_align, TextAlign::Center);
        assert_eq!(s.white_space, WhiteSpaceMode::Pre);
    }
    // Non-inherited properties reset to initial below the author target.
    let s = engine.compute(&doc, span);
    assert_eq!(s.background_color, Color::TRANSPARENT);
    assert_eq!(s.width, SizeValue::Auto);
    assert_eq!(s.position, PositionMode::Static);
}

#[test]
fn inherit_initial_unset_keywords() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { color: rgb(1, 2, 3); background-color: rgb(4, 5, 6) }
         div { color: initial; width: 40px }
         span { background-color: unset; width: inherit }",
    );
    let s_div = engine.compute(&doc, div);
    // `color: initial` -> CSS initial (black), not the parent's color.
    assert_eq!(s_div.color, Color::BLACK);
    let s_span = engine.compute(&doc, span);
    // Non-inherited property with `unset` resets to initial.
    assert_eq!(s_span.background_color, Color::TRANSPARENT);
    // `width: inherit` on a non-inherited property takes the parent's value.
    assert_eq!(s_span.width, SizeValue::Px(40.0));
    // Unset on an inherited property behaves like inherit.
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { color: rgb(1, 2, 3) } span { color: unset }",
    );
    assert_eq!(
        engine.compute(&doc, span).color,
        Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255
        }
    );
    // Explicit `inherit` on an inherited property.
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { color: rgb(7, 7, 7) } span { color: inherit }",
    );
    assert_eq!(
        engine.compute(&doc, span).color,
        Color {
            r: 7,
            g: 7,
            b: 7,
            a: 255
        }
    );
}

// ---------------------------------------------------------------------------
// Computed values
// ---------------------------------------------------------------------------

#[test]
fn computed_font_size_lengths_and_em_rem() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "html { font-size: 20px }
         div { font-size: 1.5em }
         span { font-size: 50%; width: 2rem; height: 3em; line-height: 2; margin-top: 1rem }",
    );
    // em resolves against the parent's computed font-size.
    assert_eq!(engine.compute(&doc, div).font_size, 30.0);
    // % resolves against the parent's font-size too.
    let s = engine.compute(&doc, span);
    assert_eq!(s.font_size, 15.0);
    // rem resolves against the root font-size (20px); em against own (15px).
    assert_eq!(s.width, SizeValue::Px(40.0));
    assert_eq!(s.height, SizeValue::Px(45.0));
    assert_eq!(s.margin.top, SizeValue::Px(20.0));
    // line-height number x font-size.
    assert_eq!(s.line_height, 30.0);
}

#[test]
fn computed_sizes_and_percent_storage() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[("id", "x")], body);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { width: 50%; height: 10px; margin-left: auto; top: 25%; padding: 3px; box-sizing: border-box; position: absolute }",
    );
    let s = engine.compute(&doc, div);
    // Percentages stay in SizeValue for layout to resolve.
    assert_eq!(s.width, SizeValue::Percent(50.0));
    assert_eq!(s.height, SizeValue::Px(10.0));
    assert_eq!(s.margin.left, SizeValue::Auto);
    assert_eq!(s.top, SizeValue::Percent(25.0));
    assert_eq!(s.padding.top, 3.0);
    assert_eq!(s.box_sizing, BoxSizing::BorderBox);
    assert_eq!(s.position, PositionMode::Absolute);
}

#[test]
fn computed_colors_forms() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let d1 = el(&mut doc, "div", &[("id", "d1")], body);
    let d2 = el(&mut doc, "div", &[("id", "d2")], body);
    let d3 = el(&mut doc, "div", &[("id", "d3")], body);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#d1 { color: tomato; background-color: #123 }
         #d2 { color: #11223344 }
         #d3 { color: rgb(10, 20, 30); background-color: currentcolor }",
    );
    assert_eq!(
        engine.compute(&doc, d1).color,
        Color {
            r: 255,
            g: 99,
            b: 71,
            a: 255
        }
    );
    assert_eq!(
        engine.compute(&doc, d1).background_color,
        Color {
            r: 0x11,
            g: 0x22,
            b: 0x33,
            a: 255
        }
    );
    assert_eq!(
        engine.compute(&doc, d2).color,
        Color {
            r: 0x11,
            g: 0x22,
            b: 0x33,
            a: 0x44
        }
    );
    let s3 = engine.compute(&doc, d3);
    assert_eq!(
        s3.color,
        Color {
            r: 10,
            g: 20,
            b: 30,
            a: 255
        }
    );
    assert_eq!(
        s3.background_color,
        Color {
            r: 10,
            g: 20,
            b: 30,
            a: 255
        },
        "currentcolor resolves to the computed color"
    );
    assert_eq!(
        parse_color("tomato"),
        Some(Color {
            r: 255,
            g: 99,
            b: 71,
            a: 255
        })
    );
}

#[test]
fn computed_font_weight_line_height_modes() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let d1 = el(&mut doc, "div", &[("id", "d1")], body);
    let d2 = el(&mut doc, "div", &[("id", "d2")], body);
    let d3 = el(&mut doc, "div", &[("id", "d3")], body);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { font-size: 20px; font-weight: 400 }
         #d1 { font-weight: bold; line-height: normal }
         #d2 { font-weight: bolder; line-height: 10px }
         #d3 { font-weight: lighter; line-height: 150% }",
    );
    assert_eq!(engine.compute(&doc, d1).font_weight, 700);
    assert_eq!(
        engine.compute(&doc, d1).line_height,
        24.0,
        "normal = 1.2 x 20px"
    );
    assert_eq!(engine.compute(&doc, d2).font_weight, 700, "bolder from 400");
    assert_eq!(engine.compute(&doc, d2).line_height, 10.0);
    assert_eq!(
        engine.compute(&doc, d3).font_weight,
        100,
        "lighter from 400"
    );
    assert_eq!(engine.compute(&doc, d3).line_height, 30.0, "150% of 20px");
    // A numeric line-height inherits as a factor against the child's
    // own font-size.
    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "body { font-size: 20px; line-height: 2 } #d1 { font-size: 40px }",
    );
    assert_eq!(
        engine.compute(&doc, d1).line_height,
        80.0,
        "factor 2 inherited and recomputed on 40px font"
    );
}

#[test]
fn computed_text_properties_and_display_values() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let d = el(&mut doc, "div", &[("id", "x")], body);

    let mut engine = StyleEngine::new();
    add_sheet(
        &mut engine,
        "#x { display: inline-block; text-align: end; white-space: nowrap; overflow-x: scroll }",
    );
    let s = engine.compute(&doc, d);
    assert_eq!(s.display, DisplayMode::InlineBlock);
    assert_eq!(s.text_align, TextAlign::Right, "end maps to Right");
    assert_eq!(s.white_space, WhiteSpaceMode::Nowrap);
    assert_eq!(s.overflow_x, OverflowMode::Scroll);
    assert_eq!(s.overflow_y, OverflowMode::Visible);
}

// ---------------------------------------------------------------------------
// UA defaults and non-element input
// ---------------------------------------------------------------------------

#[test]
fn ua_display_default_table() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], body);
    let li = el(&mut doc, "li", &[], body);
    let script = el(&mut doc, "script", &[], body);
    let unknown = el(&mut doc, "blink", &[], body);

    // Without any stylesheets.
    let engine = StyleEngine::new();
    assert_eq!(engine.compute(&doc, html).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, body).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, div).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, span).display, DisplayMode::Inline);
    assert_eq!(engine.compute(&doc, li).display, DisplayMode::ListItem);
    assert_eq!(engine.compute(&doc, script).display, DisplayMode::None);
    assert_eq!(engine.compute(&doc, unknown).display, DisplayMode::Inline);

    // The defaults hold regardless of registered sheets ("html/body
    // default display Block regardless of sheets").
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "* { color: red } div { width: 5px }");
    assert_eq!(engine.compute(&doc, html).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, body).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, div).display, DisplayMode::Block);
    assert_eq!(engine.compute(&doc, li).display, DisplayMode::ListItem);

    // Author declarations still cascade over the UA table normally.
    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "body { display: flex }");
    assert_eq!(engine.compute(&doc, body).display, DisplayMode::Flex);
}

#[test]
fn non_element_nodes_return_default_style() {
    let mut doc = Document::new();
    let root = doc.root();
    let el_id = el(&mut doc, "div", &[], root);
    let t = text(&mut doc, el_id, "hello");
    let c = doc.create_comment("c");
    doc.append_child(el_id, c).unwrap();

    let mut engine = StyleEngine::new();
    add_sheet(&mut engine, "* { color: rgb(1, 1, 1); display: none }");
    // Text, comment, the document node, and unknown ids all return the
    // default computed style.
    let d = ComputedStyle::default();
    assert_eq!(engine.compute(&doc, t), d);
    assert_eq!(engine.compute(&doc, c), d);
    assert_eq!(engine.compute(&doc, root), d);
    // An id that does not exist in this document: build one from another
    // document's arena (NodeId is a plain index).
    let mut other = Document::new();
    let mut ghost = other.root();
    for _ in 0..10 {
        ghost = other.create_text("x");
    }
    assert_eq!(engine.compute(&doc, ghost), d);
    // The element itself is computed normally.
    assert_eq!(
        engine.compute(&doc, el_id).color,
        Color {
            r: 1,
            g: 1,
            b: 1,
            a: 255
        }
    );
}
