//! Integration tests for `@supports` evaluation, `@property` registration
//! and the `env()` subset. Every test uses the public API of `gudea-engine`
//! with real `gudea-dom` documents and `gudea-css` sheets.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{Color, SizeValue, StyleEngine};
use gudea_engine::Viewport;

fn el(doc: &mut Document, tag: &str, attrs: &[(&str, &str)], parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    for (k, v) in attrs {
        doc.set_attribute(e, k, v).unwrap();
    }
    doc.append_child(parent, e).unwrap();
    e
}

/// `<html><body><div id="x">`, returning (doc, div).
fn simple_doc() -> (Document, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[("id", "x")], body);
    (doc, div)
}

/// `<html><body><div><span>`, returning (doc, div, span).
fn nested_doc() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);
    (doc, div, span)
}

fn add(engine: &mut StyleEngine, css: &str) {
    let parsed = parse_stylesheet(css);
    assert!(
        parsed.errors.is_empty(),
        "unexpected parse errors for {:?}: {:?}",
        css,
        parsed.errors
    );
    engine.add_stylesheet(parsed.stylesheet);
}

fn engine_with(css: &str) -> StyleEngine {
    let mut engine = StyleEngine::new();
    add(&mut engine, css);
    engine
}

/// Like [`engine_with`] but tolerates recorded parse errors. Used for the
/// `calc(env(...))` case: `gudea-css` records a math-expression error for
/// a calc it cannot structure (the declaration is kept verbatim and the
/// engine re-parses it after env() substitution), so the strict helper
/// would reject the sheet before the engine ever sees it.
fn engine_with_lenient(css: &str) -> StyleEngine {
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parse_stylesheet(css).stylesheet);
    engine
}

fn red() -> Color {
    Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    }
}
fn blue() -> Color {
    Color {
        r: 0,
        g: 0,
        b: 255,
        a: 255,
    }
}
fn green() -> Color {
    Color {
        r: 0,
        g: 128,
        b: 0,
        a: 255,
    }
}

// ---------------------------------------------------------------------------
// @supports evaluation in the cascade
// ---------------------------------------------------------------------------

#[test]
fn supports_true_declaration_applies_known_invalid_value_does_not() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "div { width: 1px } \
         @supports (display: grid) { div { width: 2px } } \
         @supports (display: banana) { div { width: 3px } } \
         @supports (frobnicate: 1) { div { width: 4px } } \
         @supports (opacity: 0.5) { div { width: 5px } }",
    );
    assert_eq!(
        engine.compute(&doc, div).width,
        SizeValue::Px(2.0),
        "only the supported declaration applies (opacity is not in the frozen registry)"
    );
}

#[test]
fn supports_not_and_or_combinations_gate_rules() {
    let (doc, div) = simple_doc();
    // not (supported) -> excluded; not (unsupported) -> included.
    let e1 = engine_with(
        "div { width: 1px } \
         @supports not (display: grid) { div { width: 2px } } \
         @supports not (display: banana) { div { height: 7px } }",
    );
    let s = e1.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(1.0));
    assert_eq!(s.height, SizeValue::Px(7.0));

    // and: every conjunct must hold.
    let e2 = engine_with(
        "@supports (display: grid) and (color: red) { div { width: 3px } } \
         @supports (display: grid) and (color: notacolor) { div { height: 4px } }",
    );
    let s = e2.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(3.0));
    assert_eq!(s.height, SizeValue::Auto);

    // or: any disjunct holding is enough.
    let e3 = engine_with(
        "@supports (display: banana) or (color: red) { div { width: 5px } } \
         @supports (frobnicate: 1) or (display: banana) { div { height: 6px } }",
    );
    let s = e3.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(5.0));
    assert_eq!(s.height, SizeValue::Auto);

    // Parenthesized nesting composes.
    let e4 = engine_with(
        "@supports ((display: banana) or (color: red)) and not (frobnicate: 1) \
         { div { width: 8px } }",
    );
    assert_eq!(e4.compute(&doc, div).width, SizeValue::Px(8.0));
}

#[test]
fn supports_composes_with_media_in_both_orders() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@media screen { @supports (display: grid) { div { width: 2px } } } \
         @media print { @supports (display: grid) { div { width: 3px } } } \
         @supports (display: grid) { @media (min-width: 1px) { div { height: 4px } } } \
         @supports (display: banana) { @media screen { div { height: 5px } } }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(
        s.width,
        SizeValue::Px(2.0),
        "screen+supports applies, print does not"
    );
    assert_eq!(s.height, SizeValue::Px(4.0));
}

#[test]
fn malformed_supports_prelude_never_applies() {
    let (doc, div) = simple_doc();
    let parsed = parse_stylesheet("@supports (display) { div { width: 2px } } div { width: 1px }");
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.message.contains("@supports")),
        "malformed prelude must record an error"
    );
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(1.0));
}

// ---------------------------------------------------------------------------
// @property registration
// ---------------------------------------------------------------------------

#[test]
fn property_initial_value_used_when_custom_property_unset() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: false; initial-value: blue } \
         @property --len { syntax: \"<length>\"; inherits: false; initial-value: 12px } \
         div { color: var(--c); width: var(--len) }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(s.color, blue());
    assert_eq!(s.width, SizeValue::Px(12.0));
}

#[test]
fn property_inherits_true_inherits_parent_value() {
    let (doc, _div, span) = nested_doc();
    let engine = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: true; initial-value: blue } \
         div { --c: red } span { color: var(--c) }",
    );
    assert_eq!(
        engine.compute(&doc, span).color,
        red(),
        "child inherits --c"
    );
    // Without the parent declaration the initial value inherits instead.
    let engine2 = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: true; initial-value: blue } \
         span { color: var(--c) }",
    );
    assert_eq!(engine2.compute(&doc, span).color, blue());
}

#[test]
fn property_inherits_false_resets_to_initial_on_child() {
    let (doc, div, span) = nested_doc();
    let engine = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: false; initial-value: blue } \
         div { --c: red; color: var(--c) } span { color: var(--c) }",
    );
    assert_eq!(engine.compute(&doc, div).color, red());
    assert_eq!(
        engine.compute(&doc, span).color,
        blue(),
        "inherits:false resets to the initial value instead of the parent's red"
    );
}

#[test]
fn property_invalid_value_is_replaced_by_initial_and_valid_value_kept() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --len { syntax: \"<length>\"; inherits: false; initial-value: 12px } \
         div { --len: banana; width: var(--len) }",
    );
    assert_eq!(
        engine.compute(&doc, div).width,
        SizeValue::Px(12.0),
        "banana fails <length> validation -> initial value"
    );
    let engine2 = engine_with(
        "@property --len { syntax: \"<length>\"; inherits: false; initial-value: 12px } \
         div { --len: 5px; width: var(--len) }",
    );
    assert_eq!(engine2.compute(&doc, div).width, SizeValue::Px(5.0));
}

#[test]
fn property_number_syntax_and_universal_syntax() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --n { syntax: \"<number>\"; inherits: false; initial-value: 3 } \
         div { --n: junk; flex-grow: var(--n) }",
    );
    assert_eq!(
        engine.compute(&doc, div).flex_grow,
        3.0,
        "invalid -> initial 3"
    );

    let engine2 = engine_with(
        "@property --c { syntax: \"*\"; inherits: true; initial-value: green } \
         div { --c: red; color: var(--c) }",
    );
    assert_eq!(
        engine2.compute(&doc, div).color,
        red(),
        "\"*\" accepts any value"
    );
}

#[test]
fn property_without_initial_and_invalid_value_uses_var_fallback() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --len { syntax: \"<length>\"; inherits: false } \
         div { --len: banana; width: var(--len, 9px) }",
    );
    assert_eq!(
        engine.compute(&doc, div).width,
        SizeValue::Px(9.0),
        "invalid with no initial -> absent -> var() fallback"
    );
}

#[test]
fn property_last_registration_wins() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: false; initial-value: blue } \
         @property --c { syntax: \"<color>\"; inherits: false; initial-value: green } \
         div { color: var(--c) }",
    );
    assert_eq!(engine.compute(&doc, div).color, green());
}

#[test]
fn unregistered_custom_properties_are_unaffected_by_registration() {
    let (doc, _div, span) = nested_doc();
    let engine = engine_with(
        "@property --other { syntax: \"<color>\"; inherits: false; initial-value: blue } \
         div { --c: red } span { color: var(--c) }",
    );
    assert_eq!(
        engine.compute(&doc, span).color,
        red(),
        "unregistered --c keeps normal inheritance"
    );
}

// ---------------------------------------------------------------------------
// env() subset
// ---------------------------------------------------------------------------

fn viewport_with_insets(top: f32, right: f32, bottom: f32, left: f32) -> Viewport {
    Viewport {
        safe_area_inset_top: top,
        safe_area_inset_right: right,
        safe_area_inset_bottom: bottom,
        safe_area_inset_left: left,
        ..Viewport::default()
    }
}

#[test]
fn env_defaults_to_zero_without_insets_or_fallback() {
    let (doc, div) = simple_doc();
    let engine = engine_with("div { width: env(safe-area-inset-top) }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(0.0));
}

#[test]
fn env_uses_viewport_insets_for_all_four_names() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "div { margin-top: env(safe-area-inset-top); \
                margin-right: env(safe-area-inset-right); \
                margin-bottom: env(safe-area-inset-bottom); \
                margin-left: env(safe-area-inset-left) }",
    );
    let vp = viewport_with_insets(1.0, 2.0, 3.0, 4.0);
    let s = engine.compute_with_viewport(&doc, div, vp);
    assert_eq!(s.margin.top, SizeValue::Px(1.0));
    assert_eq!(s.margin.right, SizeValue::Px(2.0));
    assert_eq!(s.margin.bottom, SizeValue::Px(3.0));
    assert_eq!(s.margin.left, SizeValue::Px(4.0));
}

#[test]
fn env_fallback_used_only_when_inset_not_provided() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "div { width: env(safe-area-inset-top, 8px); height: env(safe-area-inset-left, 6px) }",
    );
    // Default viewport: insets are 0 ("not provided") -> fallbacks win.
    let s = engine.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(8.0));
    assert_eq!(s.height, SizeValue::Px(6.0));
    // Provided insets win over fallbacks.
    let s = engine.compute_with_viewport(&doc, div, viewport_with_insets(47.0, 0.0, 0.0, 12.5));
    assert_eq!(s.width, SizeValue::Px(47.0));
    assert_eq!(s.height, SizeValue::Px(12.5));
}

#[test]
fn env_unknown_name_falls_back_or_drops_the_declaration() {
    let (doc, div) = simple_doc();
    let engine = engine_with("div { width: env(no-such-thing, 11px) }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(11.0));

    // No fallback: invalid at computed-value time drops this candidate,
    // exactly like an unresolvable var() — the earlier declaration wins.
    let engine2 = engine_with("div { width: 7px; width: env(no-such-thing) }");
    assert_eq!(engine2.compute(&doc, div).width, SizeValue::Px(7.0));
}

#[test]
fn env_composes_inside_var_fallbacks_custom_properties_and_calc() {
    let (doc, div) = simple_doc();
    let engine = engine_with_lenient(
        "div { --w: env(safe-area-inset-top, 4px); \
                width: var(--missing, env(safe-area-inset-left, 3px)); \
                height: var(--w); \
                margin-top: calc(env(safe-area-inset-top) + 1px) }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(3.0), "env() inside var() fallback");
    assert_eq!(
        s.height,
        SizeValue::Px(4.0),
        "env() inside a custom property"
    );
    assert_eq!(s.margin.top, SizeValue::Px(1.0), "calc(0px + 1px)");

    let s = engine.compute_with_viewport(&doc, div, viewport_with_insets(10.0, 0.0, 0.0, 9.0));
    assert_eq!(s.width, SizeValue::Px(9.0));
    assert_eq!(s.height, SizeValue::Px(10.0));
    assert_eq!(s.margin.top, SizeValue::Px(11.0));
}

#[test]
fn viewport_default_has_zero_insets() {
    let vp = Viewport::default();
    assert_eq!(vp.safe_area_inset_top, 0.0);
    assert_eq!(vp.safe_area_inset_right, 0.0);
    assert_eq!(vp.safe_area_inset_bottom, 0.0);
    assert_eq!(vp.safe_area_inset_left, 0.0);
}

#[test]
fn supports_and_property_together() {
    let (doc, div) = simple_doc();
    let engine = engine_with(
        "@property --c { syntax: \"<color>\"; inherits: false; initial-value: blue } \
         @supports (display: grid) { div { color: var(--c) } } \
         @supports (display: banana) { div { color: red } }",
    );
    assert_eq!(
        engine.compute(&doc, div).color,
        blue(),
        "supported block applies and sees the registered initial value"
    );
}
