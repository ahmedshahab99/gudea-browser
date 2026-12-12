//! Computed-style tests for the documented CSS Grid subset.
//!
//! Real `gudea-css` stylesheets are parsed and cascaded by `StyleEngine`
//! against real `gudea-dom` trees. Unsupported values are asserted to be
//! *invalid* (they fall through the cascade), never faked.

use gudea_css::{parse_stylesheet, GridLine, TrackBound, TrackBreadth};
use gudea_dom::{Document, NodeId};
use gudea_engine::style::{ComputedStyle, DisplayMode, SizeValue, StyleEngine};

fn el(doc: &mut Document, tag: &str, id: &str, parent: NodeId) -> NodeId {
    let e = doc.create_element(tag);
    doc.set_attribute(e, "id", id).unwrap();
    doc.append_child(parent, e).unwrap();
    e
}

/// `<html><body><div id="x"><div id="kid">`
fn doc_with_child() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, "html", "h", root);
    let body = el(&mut doc, "body", "b", html);
    let div = el(&mut doc, "div", "x", body);
    let kid = el(&mut doc, "div", "kid", div);
    (doc, div, kid)
}

fn engine(css: &str) -> StyleEngine {
    let parsed = parse_stylesheet(css);
    assert!(parsed.errors.is_empty(), "stylesheet should parse: {}", css);
    let mut e = StyleEngine::new();
    e.add_stylesheet(parsed.stylesheet);
    e
}

fn compute(css: &str) -> ComputedStyle {
    let (doc, div, _) = doc_with_child();
    engine(css).compute(&doc, div)
}

#[test]
fn display_grid_and_inline_grid() {
    assert_eq!(compute("#x { display: grid }").display, DisplayMode::Grid);
    assert_eq!(
        compute("#x { display: inline-grid }").display,
        DisplayMode::InlineGrid
    );
    assert_eq!(compute("#x { color: red }").display, DisplayMode::Block);
    assert_eq!(
        compute("#x { display: subgrid }").display,
        DisplayMode::Block,
        "subgrid is not in the subset"
    );
}

#[test]
fn template_columns_px_percent_fr() {
    let s = compute("#x { grid-template-columns: 100px 25% 2fr }");
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[
            TrackBreadth::Px(100.0),
            TrackBreadth::Percent(25.0),
            TrackBreadth::Fr(2.0),
        ]
    );
    assert!(s.grid_template_rows.is_empty());
}

#[test]
fn template_rows_repeat_and_zero() {
    let s = compute("#x { grid-template-rows: repeat(3, 40px) }");
    assert_eq!(
        s.grid_template_rows.as_slice(),
        &[
            TrackBreadth::Px(40.0),
            TrackBreadth::Px(40.0),
            TrackBreadth::Px(40.0),
        ]
    );
    let zeros = compute("#x { grid-template-columns: 0 10px }");
    assert_eq!(
        zeros.grid_template_columns.as_slice(),
        &[TrackBreadth::Px(0.0), TrackBreadth::Px(10.0)]
    );
}

#[test]
fn column_and_row_gap_aliases() {
    let s = compute("#x { grid-column-gap: 10px; grid-row-gap: 5% }");
    assert_eq!(s.column_gap, SizeValue::Px(10.0));
    assert_eq!(s.row_gap, SizeValue::Percent(5.0));
    let g = compute("#x { grid-gap: 7px }");
    assert_eq!(g.column_gap, SizeValue::Px(7.0));
    assert_eq!(g.row_gap, SizeValue::Px(7.0));
    // Standard names still win/lose by source order, not by name.
    let mixed = compute("#x { column-gap: 3px; grid-column-gap: 4px }");
    assert_eq!(mixed.column_gap, SizeValue::Px(4.0));
}

#[test]
fn line_and_span_placements() {
    let s = compute(
        "#x { grid-column-start: 2; grid-column-end: span 3; \
         grid-row-start: -1; grid-row-end: 4 }",
    );
    assert_eq!(s.grid_column_start, GridLine::Line(2));
    assert_eq!(s.grid_column_end, GridLine::Span(3));
    assert_eq!(s.grid_row_start, GridLine::Line(-1));
    assert_eq!(s.grid_row_end, GridLine::Line(4));
    assert_eq!(
        compute("#x { color: red }").grid_column_start,
        GridLine::Auto
    );
}

#[test]
fn grid_properties_are_not_inherited_but_inherit_keyword_works() {
    let (doc, parent, kid) = doc_with_child();
    let e = engine("#x { display: grid; grid-template-columns: 30px 1fr; grid-row-start: 2 }");
    let ps = e.compute(&doc, parent);
    let ks = e.compute(&doc, kid);
    assert_eq!(ps.grid_template_columns.len(), 2);
    assert!(ks.grid_template_columns.is_empty());
    assert_eq!(ks.grid_row_start, GridLine::Auto);

    let e2 =
        engine("#x { grid-template-columns: 30px 1fr } #kid { grid-template-columns: inherit }");
    assert_eq!(
        e2.compute(&doc, kid).grid_template_columns.as_slice(),
        &[TrackBreadth::Px(30.0), TrackBreadth::Fr(1.0)]
    );
}

#[test]
fn template_columns_minmax_is_retained_in_computed_style() {
    // Authored `minmax()` flows end-to-end (parser -> computed style) as a
    // retained `MinMax` breadth, not dropped or replaced by a fallback.
    let s = compute("#x { grid-template-columns: minmax(100px, 1fr) 200px }");
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::Px(200.0),
        ]
    );
    let rows = compute("#x { grid-template-rows: repeat(2, minmax(0, 1fr)) }");
    assert_eq!(
        rows.grid_template_rows.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
        ]
    );
}

#[test]
fn template_columns_mixing_calc_and_minmax() {
    // The math path (`SpecTrack`) resolves plain `minmax()` bounds alongside
    // evaluated `calc()` breadths in the same list.
    // Leading track is `minmax()` (not `calc()`) so the stylesheet parser's
    // whole-value math check, which only triggers on a leading math
    // function, does not reject the multi-track value (see
    // `math_and_animation::grid_track_math`).
    let s = compute("#x { grid-template-columns: minmax(100px, 1fr) calc(50px + 10px) }");
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::Px(60.0),
        ]
    );
    let s2 = compute("#x { grid-template-columns: minmax(10%, 2fr) calc(20px * 2) }");
    assert_eq!(
        s2.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Percent(10.0),
                max: TrackBound::Fr(2.0),
            },
            TrackBreadth::Px(40.0),
        ]
    );
    // `repeat()` of a `minmax()` on the math path (presence of `calc()`).
    let s3 = compute("#x { grid-template-columns: repeat(2, minmax(0, 1fr)) calc(10px) }");
    assert_eq!(
        s3.grid_template_columns.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::MinMax {
                min: TrackBound::Px(0.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::Px(10.0),
        ]
    );
}

#[test]
fn unsupported_grid_values_are_invalid_declarations() {
    // `minmax()` is now supported, so the later valid declaration wins.
    let valid =
        compute("#x { grid-template-columns: 20px; grid-template-columns: minmax(1px, 2fr) }");
    assert_eq!(
        valid.grid_template_columns.as_slice(),
        &[TrackBreadth::MinMax {
            min: TrackBound::Px(1.0),
            max: TrackBound::Fr(2.0),
        }]
    );
    // An `fr` minimum is invalid, so the declaration falls through.
    let fr_min =
        compute("#x { grid-template-columns: 20px; grid-template-columns: minmax(1fr, 2fr) }");
    assert_eq!(
        fr_min.grid_template_columns.as_slice(),
        &[TrackBreadth::Px(20.0)]
    );
    let zero_fr = compute("#x { grid-template-columns: 1fr 0fr }");
    assert!(zero_fr.grid_template_columns.is_empty());
    let named = compute("#x { grid-column-start: [a] }");
    assert_eq!(named.grid_column_start, GridLine::Auto);
    let too_many = compute("#x { grid-template-columns: repeat(17, 1px) }");
    assert!(too_many.grid_template_columns.is_empty());
}

#[test]
fn grid_values_from_media_rule_are_cascaded() {
    let s = compute("@media (min-width: 100px) { #x { grid-template-columns: repeat(2, 1fr) } }");
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[TrackBreadth::Fr(1.0), TrackBreadth::Fr(1.0)]
    );
}

#[test]
fn grid_properties_survive_cascade_importance_and_specificity() {
    let s = compute(
        "#x { grid-template-columns: 10px } \
         div { grid-template-columns: 20px !important }",
    );
    assert_eq!(
        s.grid_template_columns.as_slice(),
        &[TrackBreadth::Px(20.0)]
    );
    let s2 = compute("div { grid-row-end: span 2 } #x { grid-row-end: 5 }");
    assert_eq!(s2.grid_row_end, GridLine::Line(5));
}

#[test]
fn computed_style_defaults_have_no_grid() {
    let s = ComputedStyle::default();
    assert!(s.grid_template_columns.is_empty());
    assert!(s.grid_template_rows.is_empty());
    assert_eq!(s.grid_column_start, GridLine::Auto);
    assert_eq!(s.grid_column_end, GridLine::Auto);
    assert_eq!(s.grid_row_start, GridLine::Auto);
    assert_eq!(s.grid_row_end, GridLine::Auto);
}
