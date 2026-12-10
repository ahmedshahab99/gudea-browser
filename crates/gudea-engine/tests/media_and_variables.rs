//! Integration tests for media-query evaluation in the cascade and for CSS
//! custom properties / `var()` resolution. Every test uses the public API of
//! `gudea-engine` with real `gudea-dom` documents and `gudea-css` sheets.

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

/// `<html><body><div id="x" class="c">`, returning (doc, div).
fn simple_doc() -> (Document, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[("id", "x"), ("class", "c")], body);
    (doc, div)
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

fn vp(w: f32, h: f32, dpr: f32) -> Viewport {
    Viewport {
        width: w,
        height: h,
        device_pixel_ratio: dpr,
        ..Viewport::default()
    }
}

// ---------------------------------------------------------------------------
// Media queries in the cascade
// ---------------------------------------------------------------------------

#[test]
fn default_viewport_is_800x600_dpr1() {
    assert_eq!(Viewport::default(), vp(800.0, 600.0, 1.0));
    let engine = StyleEngine::new();
    assert_eq!(engine.viewport(), Viewport::default());
}

#[test]
fn media_types_screen_and_print() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_viewport(vp(800.0, 600.0, 1.0));
    add(
        &mut engine,
        "div { color: red } @media screen { div { color: blue } } @media print { div { color: green } }",
    );
    assert_eq!(
        engine.compute(&doc, div).color,
        blue(),
        "screen block applies"
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .color,
        blue()
    );
}

#[test]
fn not_modifier_inverts_media_type() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media not screen { div { color: red } } @media not print { div { color: blue } }",
    );
    assert_eq!(engine.compute(&doc, div).color, blue());
}

#[test]
fn only_modifier_is_transparent() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "@media only screen { div { color: blue } }");
    assert_eq!(engine.compute(&doc, div).color, blue());
}

#[test]
fn min_width_boundary_is_inclusive() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "div { width: 1px } @media (min-width: 800px) { div { width: 2px } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .width,
        SizeValue::Px(2.0)
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(799.0, 600.0, 1.0))
            .width,
        SizeValue::Px(1.0)
    );
}

#[test]
fn max_width_boundary_is_inclusive() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "div { width: 1px } @media (max-width: 800px) { div { width: 3px } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .width,
        SizeValue::Px(3.0)
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(801.0, 600.0, 1.0))
            .width,
        SizeValue::Px(1.0)
    );
}

#[test]
fn min_and_max_height_use_viewport_height() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media (min-height: 700px) { div { color: red } } @media (max-height: 600px) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(1024.0, 600.0, 1.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(1024.0, 768.0, 1.0))
            .color,
        red(),
        "min-height 700 matches 768"
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(1024.0, 650.0, 1.0))
            .color,
        Color::BLACK
    );
}

#[test]
fn orientation_uses_width_height_relation() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media (orientation: portrait) { div { color: red } } @media (orientation: landscape) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(600.0, 800.0, 1.0))
            .color,
        red()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .color,
        blue()
    );
    // Square is portrait per CSS.
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(500.0, 500.0, 1.0))
            .color,
        red()
    );
}

#[test]
fn resolution_plain_px_and_dppx() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media (min-resolution: 2px) { div { color: red } } @media (min-resolution: 3dppx) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 2.0))
            .color,
        red()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 3.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .color,
        Color::BLACK
    );
}

#[test]
fn resolution_dpi_converted_to_dpr() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media (min-resolution: 192dpi) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 2.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.5))
            .color,
        Color::BLACK
    );
}

#[test]
fn and_requires_every_feature() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media screen and (min-width: 800px) and (orientation: landscape) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(600.0, 800.0, 1.0))
            .color,
        Color::BLACK
    );
}

#[test]
fn comma_separated_query_list_is_an_or() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media print, (min-width: 800px) { div { color: blue } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(800.0, 600.0, 1.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(400.0, 300.0, 1.0))
            .color,
        Color::BLACK
    );
}

#[test]
fn nested_media_blocks_compose_with_and() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media screen { @media (min-width: 800px) { div { color: blue } } }",
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(900.0, 600.0, 1.0))
            .color,
        blue()
    );
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(700.0, 600.0, 1.0))
            .color,
        Color::BLACK
    );

    // An outer query that does not match excludes the inner block entirely.
    let mut engine2 = StyleEngine::new();
    add(
        &mut engine2,
        "@media print { @media (min-width: 800px) { div { color: blue } } }",
    );
    assert_eq!(engine2.compute(&doc, div).color, Color::BLACK);
}

#[test]
fn malformed_media_prelude_excludes_the_block() {
    let (doc, div) = simple_doc();
    let parsed = parse_stylesheet("@media screen and { div { color: red } } div { color: blue }");
    assert!(
        !parsed.errors.is_empty(),
        "malformed prelude must record an error"
    );
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(
        engine.compute(&doc, div).color,
        blue(),
        "invalid @media must not match"
    );
}

#[test]
fn container_without_size_is_skipped_but_supports_applies() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@supports (display: grid) { div { color: red } } @container (min-width: 1px) { div { color: green } }",
    );
    assert_eq!(
        engine.compute(&doc, div).color,
        red(),
        "@supports (display: grid) holds; @container without a size never matches"
    );
}

#[test]
fn set_viewport_changes_cascade_results() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::with_viewport(vp(400.0, 300.0, 1.0));
    add(
        &mut engine,
        "@media (min-width: 800px) { div { color: blue } }",
    );
    assert_eq!(engine.compute(&doc, div).color, Color::BLACK);
    engine.set_viewport(vp(900.0, 300.0, 1.0));
    assert_eq!(engine.compute(&doc, div).color, blue());
    // A one-off viewport does not mutate engine state.
    assert_eq!(
        engine
            .compute_with_viewport(&doc, div, vp(100.0, 100.0, 1.0))
            .color,
        Color::BLACK
    );
    assert_eq!(engine.compute(&doc, div).color, blue());
}

// ---------------------------------------------------------------------------
// Custom properties and var()
// ---------------------------------------------------------------------------

#[test]
fn var_substitutes_a_custom_property() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { --w: 42px; width: var(--w) }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(42.0));
}

#[test]
fn var_substitution_order_within_a_rule_does_not_matter() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { width: var(--w); --w: 17px }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(17.0));
}

#[test]
fn var_fallback_is_used_when_undefined() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { width: var(--missing, 15px) }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(15.0));
}

#[test]
fn undefined_var_without_fallback_drops_declaration_and_falls_through() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { width: 7px; width: var(--missing) }");
    assert_eq!(engine.compute(&doc, div).width, SizeValue::Px(7.0));

    // With no other candidate the property uses its initial value.
    let mut engine2 = StyleEngine::new();
    add(&mut engine2, "div { width: var(--missing) }");
    assert_eq!(engine2.compute(&doc, div).width, SizeValue::Auto);
}

#[test]
fn unresolved_var_on_inherited_property_falls_back_to_parent() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "body { color: red } div { color: var(--missing) }",
    );
    assert_eq!(
        engine.compute(&doc, div).color,
        red(),
        "inherited value used"
    );
}

#[test]
fn nested_var_and_fallback_with_nested_var() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "div { --a: 10px; --b: var(--a); width: var(--b); height: var(--none, var(--a)) }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(s.width, SizeValue::Px(10.0));
    assert_eq!(s.height, SizeValue::Px(10.0));
}

#[test]
fn var_inside_shorthand() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { --m: 5px; margin: var(--m) }");
    let s = engine.compute(&doc, div);
    assert_eq!(s.margin.top, SizeValue::Px(5.0));
    assert_eq!(s.margin.right, SizeValue::Px(5.0));
    assert_eq!(s.margin.bottom, SizeValue::Px(5.0));
    assert_eq!(s.margin.left, SizeValue::Px(5.0));
}

#[test]
fn var_with_function_value() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { --c: rgb(1, 2, 3); color: var(--c) }");
    assert_eq!(
        engine.compute(&doc, div).color,
        Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255
        }
    );
}

#[test]
fn var_is_case_sensitive() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(&mut engine, "div { --W: 8px; width: var(--w, 4px) }");
    assert_eq!(
        engine.compute(&doc, div).width,
        SizeValue::Px(4.0),
        "different name -> fallback"
    );
}

#[test]
fn cycle_is_detected_and_fallback_used() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "div { --a: var(--b); --b: var(--a); width: var(--a, 9px) }",
    );
    assert_eq!(
        engine.compute(&doc, div).width,
        SizeValue::Px(9.0),
        "cycle -> fallback"
    );

    let mut engine2 = StyleEngine::new();
    add(&mut engine2, "div { --a: var(--a); width: var(--a) }");
    assert_eq!(
        engine2.compute(&doc, div).width,
        SizeValue::Auto,
        "self-cycle -> dropped"
    );
}

#[test]
fn custom_properties_inherit() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], div);
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "body { --c: red } div { color: var(--c) } span { color: var(--c) }",
    );
    assert_eq!(engine.compute(&doc, div).color, red());
    assert_eq!(engine.compute(&doc, span).color, red());
}

#[test]
fn own_custom_property_overrides_inherited_one_only_for_that_subtree() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", &[], root);
    let body = el(&mut doc, "body", &[], html);
    let div = el(&mut doc, "div", &[], body);
    let span = el(&mut doc, "span", &[], body);
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "body { --c: red } div { --c: blue; color: var(--c) } span { color: var(--c) }",
    );
    assert_eq!(engine.compute(&doc, div).color, blue());
    assert_eq!(
        engine.compute(&doc, span).color,
        red(),
        "sibling inherits body's value"
    );
}

#[test]
fn custom_property_cascade_specificity_and_important() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "div { --c: red; color: var(--c) } #x { --c: blue }",
    );
    assert_eq!(engine.compute(&doc, div).color, blue(), "id selector wins");

    let mut engine2 = StyleEngine::new();
    add(
        &mut engine2,
        "#x { --c: red !important } div { --c: blue; color: var(--c) }",
    );
    assert_eq!(engine2.compute(&doc, div).color, red(), "!important wins");
}

#[test]
fn custom_property_declared_in_matching_media_block_applies() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "@media screen { div { --c: blue } } div { color: var(--c, red) }",
    );
    assert_eq!(engine.compute(&doc, div).color, blue());
    // When the media block is excluded its custom property is absent, so the
    // fallback applies.
    let vp_print_like = vp(800.0, 600.0, 1.0);
    let mut engine2 = StyleEngine::new();
    add(
        &mut engine2,
        "@media print { div { --c: blue } } div { color: var(--c, green) }",
    );
    assert_eq!(
        engine2
            .compute_with_viewport(&doc, div, vp_print_like)
            .color,
        green()
    );
}

#[test]
fn custom_properties_do_not_disturb_normal_cascade() {
    let (doc, div) = simple_doc();
    let mut engine = StyleEngine::new();
    add(
        &mut engine,
        "#x { --c: red; color: blue; --pad: 3px } .c { color: green; padding: var(--pad) }",
    );
    let s = engine.compute(&doc, div);
    assert_eq!(s.color, blue(), "id selector still wins for color");
    assert_eq!(s.padding.top, 3.0);
}
