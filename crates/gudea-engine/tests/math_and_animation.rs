//! Integration tests for math-function evaluation and the transition/
//! animation data model, exercised through the public `StyleEngine` API.

use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{ComputedStyle, SizeValue, StyleEngine};
use gudea_engine::{
    eval_math, AnimationList, AnimationSpec, CssName, MathAxis, MathBasis, MathError,
    TimingFunction, TrackBreadth, TransitionSpec,
};

fn el(doc: &mut Document, tag: &str, id: &str, parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    doc.set_attribute(e, "id", id).unwrap();
    doc.append_child(parent, e).unwrap();
    e
}

/// `<html><body><div id="parent"><span id="x">`
fn doc() -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, "html", "h", root);
    let body = el(&mut d, "body", "b", html);
    let parent = el(&mut d, "div", "parent", body);
    let x = el(&mut d, "span", "x", parent);
    (d, parent, x)
}

fn compute(css: &str) -> ComputedStyle {
    let (d, _, x) = doc();
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "stylesheet should parse: {}", css);
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    engine.compute(&d, x)
}

// ---------------------------------------------------------------------------
// Math functions through the cascade
// ---------------------------------------------------------------------------

#[test]
fn calc_width_and_height() {
    let s = compute("#x { width: calc(10px + 5px); height: calc(20px / 2) }");
    assert_eq!(s.width, SizeValue::Px(15.0));
    assert_eq!(s.height, SizeValue::Px(10.0));
}

#[test]
fn nested_math_in_width() {
    let s = compute("#x { width: calc(min(20px, 8px) * 2) }");
    assert_eq!(s.width, SizeValue::Px(16.0));
}

#[test]
fn em_rem_math_uses_font_context() {
    let s = compute("html { font-size: 10px } #x { font-size: 20px; width: calc(2em + 1rem) }");
    assert_eq!(s.width, SizeValue::Px(50.0));
}

#[test]
fn min_max_clamp_widths() {
    assert_eq!(
        compute("#x { width: min(10px, 4px) }").width,
        SizeValue::Px(4.0)
    );
    assert_eq!(
        compute("#x { width: max(3px, 9px) }").width,
        SizeValue::Px(9.0)
    );
    assert_eq!(
        compute("#x { width: clamp(5px, 20px, 10px) }").width,
        SizeValue::Px(10.0)
    );
}

#[test]
fn pure_percentage_math_is_preserved_for_layout() {
    let s = compute("#x { width: calc(30% + 20%); margin-left: min(10%, 25%) }");
    assert_eq!(s.width, SizeValue::Percent(50.0));
    assert_eq!(s.margin.left, SizeValue::Percent(10.0));
}

#[test]
fn mixed_percentage_math_without_basis_falls_through() {
    // No definite containing-block width is available at style time, so the
    // expression fails deterministically and the initial value applies.
    let s = compute("#x { width: calc(100% - 10px) }");
    assert_eq!(s.width, SizeValue::Auto);
    // An earlier valid declaration wins when the later one is invalid.
    let s = compute("#x { width: 42px; width: calc(100% - 10px) }");
    assert_eq!(s.width, SizeValue::Px(42.0));
}

#[test]
fn margin_math_allows_negatives() {
    let s = compute("#x { margin-top: calc(-2px - 3px) }");
    assert_eq!(s.margin.top, SizeValue::Px(-5.0));
}

#[test]
fn width_math_is_clamped_at_zero() {
    let s = compute("#x { width: calc(10px - 30px) }");
    assert_eq!(s.width, SizeValue::Px(0.0));
}

#[test]
fn padding_math_resolves_against_parent_width() {
    let s = compute("#parent { width: 200px } #x { padding: calc(10% + 5px) }");
    assert_eq!(s.padding.left, 25.0);
    assert_eq!(s.padding.top, 25.0);
}

#[test]
fn gap_and_flex_basis_math() {
    let s = compute("#x { display: flex; row-gap: calc(4px * 2); column-gap: min(6px, 9px); flex-basis: calc(10px + 2px) }");
    assert_eq!(s.row_gap, SizeValue::Px(8.0));
    assert_eq!(s.column_gap, SizeValue::Px(6.0));
    assert_eq!(s.flex_basis, SizeValue::Px(12.0));
}

#[test]
fn grid_track_math() {
    // The value starts with a non-math breadth so the CSS-layer structural
    // math check (which validates a leading function as a whole value) does
    // not reject the track list; the engine still evaluates every breadth.
    let s = compute(
        "#x { display: grid; grid-template-columns: 2fr calc(100px + 50px) min(40px, 30px) }",
    );
    let tracks = s.grid_template_columns.as_slice();
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0], TrackBreadth::Fr(2.0));
    assert_eq!(tracks[1], TrackBreadth::Px(150.0));
    assert_eq!(tracks[2], TrackBreadth::Px(30.0));
}

#[test]
fn grid_track_math_with_percentage_basis() {
    let s = compute(
        "#parent { width: 200px } #x { display: grid; grid-template-columns: calc(50% + 10px) }",
    );
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[TrackBreadth::Px(110.0)]
    );
}

#[test]
fn invalid_math_falls_through_the_cascade() {
    assert_eq!(compute("#x { width: 10vw }").width, SizeValue::Auto);
    assert_eq!(
        compute("#x { width: calc(1px + 2) }").width,
        SizeValue::Auto
    );
    assert_eq!(
        compute("#x { width: 33px; width: calc(1px / 0) }").width,
        SizeValue::Px(33.0)
    );
}

#[test]
fn public_eval_math_api() {
    let basis = MathBasis::new(16.0, 16.0, Some(200.0), Some(100.0));
    assert_eq!(
        eval_math("clamp(10px, 50%, 100px)", basis, MathAxis::Inline),
        Ok(SizeValue::Px(100.0))
    );
    assert_eq!(
        eval_math("50%", basis, MathAxis::Block),
        Ok(SizeValue::Percent(50.0))
    );
    assert_eq!(
        eval_math("calc(1px / 2px)", basis, MathAxis::Inline),
        Err(MathError::DivisionByNonNumber)
    );
}

// ---------------------------------------------------------------------------
// Transition / animation data model
// ---------------------------------------------------------------------------

#[test]
fn transition_shorthand_layers() {
    let s = compute("#x { transition: opacity 0.3s ease-in, transform 0.5s linear 0.1s }");
    let layers = s.transitions.as_slice();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].property.as_str(), "opacity");
    assert_eq!(layers[0].duration, 0.3);
    assert_eq!(layers[0].timing, TimingFunction::EaseIn);
    assert_eq!(layers[0].delay, 0.0);
    assert_eq!(layers[1].property.as_str(), "transform");
    assert_eq!(layers[1].duration, 0.5);
    assert_eq!(layers[1].timing, TimingFunction::Linear);
    assert_eq!(layers[1].delay, 0.1);
}

#[test]
fn transition_longhands_zip_and_repeat() {
    let s = compute(
        "#x { transition-property: opacity, width; transition-duration: 1s; transition-timing-function: ease-out, linear; transition-delay: 100ms, 0s }",
    );
    let layers = s.transitions.as_slice();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].property.as_str(), "opacity");
    assert_eq!(layers[0].duration, 1.0);
    assert_eq!(layers[0].timing, TimingFunction::EaseOut);
    assert_eq!(layers[0].delay, 0.1);
    assert_eq!(layers[1].property.as_str(), "width");
    assert_eq!(layers[1].duration, 1.0, "single duration is repeated");
    assert_eq!(layers[1].timing, TimingFunction::Linear);
}

#[test]
fn transition_none_disables_layers() {
    let s = compute("#x { transition: opacity 1s; transition-property: none }");
    assert_eq!(s.transitions.len(), 0);
}

#[test]
fn animation_shorthand_and_longhands() {
    let s = compute("#x { animation: fade 2s ease-in-out 0.5s, slide 1s linear }");
    let layers = s.animations.as_slice();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].name.as_str(), "fade");
    assert_eq!(layers[0].duration, 2.0);
    assert_eq!(layers[0].timing, TimingFunction::EaseInOut);
    assert_eq!(layers[0].delay, 0.5);
    assert_eq!(layers[1].name.as_str(), "slide");
    assert_eq!(layers[1].duration, 1.0);

    let s = compute(
        "#x { animation-name: a, b; animation-duration: 250ms; animation-timing-function: ease; animation-delay: -1s }",
    );
    let layers = s.animations.as_slice();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].name.as_str(), "a");
    assert_eq!(layers[0].duration, 0.25);
    assert_eq!(layers[0].delay, -1.0);
    assert_eq!(layers[1].name.as_str(), "b");
}

#[test]
fn animation_none_disables_layers() {
    let s = compute("#x { animation: fade 1s; animation-name: none }");
    assert_eq!(s.animations.len(), 0);
}

#[test]
fn unsupported_timing_functions_are_invalid() {
    let s = compute("#x { transition: opacity 1s steps(2) }");
    assert_eq!(s.transitions.len(), 0);
    let s = compute("#x { animation: fade 1s cubic-bezier(0, 0, 1, 1) }");
    assert_eq!(s.animations.len(), 0);
}

#[test]
fn transition_and_animation_are_not_inherited() {
    let (d, _, x) = doc();
    let parsed = parse_stylesheet(
        "#parent { transition: opacity 1s; animation: fade 1s } #x { color: red }",
    );
    assert!(parsed.errors.is_empty());
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    assert_eq!(engine.compute(&d, x).transitions.len(), 0);
    assert_eq!(engine.compute(&d, x).animations.len(), 0);
}

#[test]
fn timing_math_public_types() {
    let t = TransitionSpec::new(2.0, TimingFunction::Linear, 1.0);
    assert_eq!(t.progress_at(0.0), 0.0);
    assert_eq!(t.progress_at(2.0), 0.5);
    assert_eq!(t.progress_at(3.0), 1.0);
    let a = AnimationSpec::new(
        CssName::from_str("fade").unwrap(),
        1.0,
        TimingFunction::EaseIn,
        0.0,
    );
    assert!(a.progress_at(0.25) < 0.25);
    assert_eq!(AnimationList::default().len(), 0);
}

#[test]
fn defaults_have_no_transitions_or_animations() {
    let d = ComputedStyle::default();
    assert_eq!(d.transitions.len(), 0);
    assert_eq!(d.animations.len(), 0);
    let (doc, _, _) = doc();
    let engine = StyleEngine::new();
    let s = engine.compute(&doc, doc.root());
    assert_eq!(s.transitions.len(), 0);
}
