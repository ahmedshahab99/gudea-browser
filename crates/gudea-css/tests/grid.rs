//! CSS-grid integration tests: declarations pass through the stylesheet parser
//! verbatim and round-trip exactly, while `gudea_css::grid` rejects values
//! outside the documented subset.

use gudea_css::{
    parse_grid_line, parse_stylesheet, parse_track_list, GridLine, Rule, TrackBound, TrackBreadth,
};

fn assert_fixed_point(css: &str) {
    let first = parse_stylesheet(css);
    assert!(
        first.errors.is_empty(),
        "unexpected errors: {:?}",
        first.errors
    );
    let s1 = first.stylesheet.to_css();
    let second = parse_stylesheet(&s1);
    assert!(
        second.errors.is_empty(),
        "re-parse errors: {:?}",
        second.errors
    );
    assert_eq!(s1, second.stylesheet.to_css());
}

fn first_declaration_values(css: &str) -> Vec<String> {
    let parsed = parse_stylesheet(css);
    assert!(
        parsed.errors.is_empty(),
        "unexpected errors: {:?}",
        parsed.errors
    );
    let rule = match &parsed.stylesheet.rules[0] {
        Rule::Qualified(q) => q,
        _ => panic!("expected a qualified rule"),
    };
    rule.declarations
        .iter()
        .map(|d| d.value_raw.clone())
        .collect()
}

#[test]
fn grid_declarations_serialize_verbatim() {
    let values = first_declaration_values(
        ".g { display: grid; grid-template-columns: repeat(3, 1fr) 20px; \
         grid-column-gap: 10px; grid-row-start: span 2; }",
    );
    assert_eq!(
        values,
        vec!["grid", "repeat(3, 1fr) 20px", "10px", "span 2"]
    );
    assert_eq!(
        parse_stylesheet(".g{display:inline-grid}")
            .stylesheet
            .to_css(),
        ".g { display: inline-grid }"
    );
}

#[test]
fn grid_declarations_are_serialization_fixed_points() {
    assert_fixed_point(".g { display: grid; grid-template-columns: repeat(2, 50%) }");
    // Authored `minmax()` declarations serialize verbatim and fixed-point.
    assert_fixed_point(".g { display: grid; grid-template-columns: minmax(100px, 1fr) 200px }");
    assert_fixed_point(".g { grid-template-rows: repeat(2, minmax(0, 1fr)) }");
    assert_fixed_point(".g { display: inline-grid; grid-template-rows: 1fr 2fr 3fr }");
    assert_fixed_point(".g { grid-column-start: -1; grid-column-end: span 3 }");
    assert_fixed_point("@media (min-width: 100px) { .g { grid-row-gap: 5%; grid-column: 2 / 4 } }");
}

#[test]
fn structured_grid_values_match_declaration_text() {
    let list = parse_track_list("repeat(2, 1fr) 40px").expect("valid list");
    assert_eq!(
        list.as_slice(),
        &[
            TrackBreadth::Fr(1.0),
            TrackBreadth::Fr(1.0),
            TrackBreadth::Px(40.0)
        ]
    );
    let mm = parse_track_list("minmax(100px, 1fr) 200px").expect("valid minmax list");
    assert_eq!(
        mm.as_slice(),
        &[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::Px(200.0),
        ]
    );
    assert_eq!(parse_track_list("minmax(1fr, 2fr)"), None); // `fr` minimum invalid
    assert_eq!(parse_grid_line("span 2"), Some(GridLine::Span(2)));
    assert_eq!(parse_grid_line("-1"), Some(GridLine::Line(-1)));
}

#[test]
fn unsupported_grid_values_are_not_structured() {
    assert_eq!(parse_track_list("auto-fit"), None);
    assert_eq!(parse_grid_line("foo"), None);
    // ...but their declaration text still round-trips (never faked).
    assert_fixed_point(".g { grid-template-columns: repeat(auto-fit, 10px) }");
}
