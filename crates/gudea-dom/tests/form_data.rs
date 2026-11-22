//! Tests for the parsed HTML form data model: control discovery, FormData
//! serialization, and constraint-validation data. No parser is used here; the
//! trees are assembled directly through the DOM API.

use gudea_dom::{
    ButtonType, Document, FormControlKind, FormData, InputType, NodeId, ValidityConstraints,
};

struct ElemSpec<'a> {
    tag: &'a str,
    attrs: &'a [(&'a str, &'a str)],
}

fn elem<'a>(tag: &'a str, attrs: &'a [(&'a str, &'a str)]) -> ElemSpec<'a> {
    ElemSpec { tag, attrs }
}

fn build(doc: &mut Document, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
    let id = doc.create_element(tag);
    for (name, value) in attrs {
        doc.set_attribute(id, name, value).unwrap();
    }
    id
}

/// Creates an element with attributes and attaches it to `parent`.
fn put(doc: &mut Document, parent: NodeId, spec: ElemSpec<'_>) -> NodeId {
    let id = build(doc, spec.tag, spec.attrs);
    doc.append_child(parent, id).unwrap();
    id
}

fn basic_form() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let form = put(&mut doc, root, elem("form", &[("id", "f")]));
    (doc, root, form)
}

#[test]
fn forms_returns_only_form_elements_in_document_order() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = put(&mut doc, root, elem("form", &[]));
    let div = put(&mut doc, root, elem("div", &[]));
    let b = put(&mut doc, div, elem("FORM", &[]));
    put(&mut doc, root, elem("input", &[]));
    assert_eq!(doc.forms(), vec![a, b]);
}

#[test]
fn form_controls_uses_nearest_ancestor_form() {
    let mut doc = Document::new();
    let root = doc.root();
    let outer = put(&mut doc, root, elem("form", &[]));
    let outer_input = put(&mut doc, outer, elem("input", &[]));
    let inner = put(&mut doc, outer, elem("form", &[]));
    let inner_input = put(&mut doc, inner, elem("input", &[]));
    assert_eq!(doc.form_controls(outer), vec![outer_input]);
    assert_eq!(doc.form_controls(inner), vec![inner_input]);
}

#[test]
fn form_controls_ignores_detached_nodes_and_non_forms() {
    let (mut doc, _root, form) = basic_form();
    let attached = put(&mut doc, form, elem("input", &[]));
    let detached = build(&mut doc, "input", &[]);
    assert_eq!(doc.form_controls(form), vec![attached]);
    assert!(doc.form_controls(detached).is_empty());
    assert!(doc.form_controls(doc.root()).is_empty());
}

#[test]
fn element_view_exposes_tag_attributes_and_parent() {
    let (mut doc, _root, form) = basic_form();
    let input = put(&mut doc, form, elem("input", &[]));
    let view = doc.element(input).unwrap();
    assert!(view.is("INPUT"));
    assert_eq!(view.id(), input);
    assert_eq!(view.tag_name(), "input");
    assert_eq!(view.attribute("id"), None);
    assert_eq!(view.parent(), Some(form));
    assert!(doc.element(doc.root()).is_none());
}

#[test]
fn as_form_control_returns_none_for_non_controls() {
    let (mut doc, _root, form) = basic_form();
    let view = doc.element(form).unwrap();
    assert_eq!(view.as_form_control(), None);
    let text = doc.create_text("hello");
    assert!(doc.element(text).is_none());
    assert_eq!(doc.form_control(text), None);
}

#[test]
fn input_type_defaults_and_unknown_values_are_text() {
    let (mut doc, _root, form) = basic_form();
    let plain = put(&mut doc, form, elem("input", &[]));
    let unknown = put(&mut doc, form, elem("input", &[("type", "nonsense")]));
    let upper = put(&mut doc, form, elem("input", &[("type", "EMAIL")]));
    assert_eq!(
        doc.form_control(plain).unwrap().kind,
        FormControlKind::Input(InputType::Text)
    );
    assert_eq!(
        doc.form_control(unknown).unwrap().kind,
        FormControlKind::Input(InputType::Text)
    );
    assert_eq!(
        doc.form_control(upper).unwrap().kind,
        FormControlKind::Input(InputType::Email)
    );
}

#[test]
fn checkbox_value_defaults_to_on_and_checked_reflects_attribute() {
    let (mut doc, _root, form) = basic_form();
    let checked = put(
        &mut doc,
        form,
        elem(
            "input",
            &[("type", "checkbox"), ("name", "ok"), ("checked", "")],
        ),
    );
    let unchecked = put(
        &mut doc,
        form,
        elem("input", &[("type", "checkbox"), ("name", "no")]),
    );
    let custom = put(
        &mut doc,
        form,
        elem(
            "input",
            &[
                ("type", "checkbox"),
                ("name", "yes"),
                ("value", "Y"),
                ("checked", ""),
            ],
        ),
    );
    let control = doc.form_control(checked).unwrap();
    assert!(control.checked);
    assert_eq!(control.value, "on");
    assert!(!doc.form_control(unchecked).unwrap().checked);
    assert_eq!(doc.form_control(custom).unwrap().value, "Y");
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.get_all("ok"), vec!["on"]);
    assert_eq!(data.get("no"), None);
    assert_eq!(data.get_all("yes"), vec!["Y"]);
}

#[test]
fn radio_rules_in_form_data() {
    let (mut doc, _root, form) = basic_form();
    put(
        &mut doc,
        form,
        elem(
            "input",
            &[
                ("type", "radio"),
                ("name", "color"),
                ("value", "r"),
                ("checked", ""),
            ],
        ),
    );
    put(
        &mut doc,
        form,
        elem(
            "input",
            &[("type", "radio"), ("name", "color"), ("value", "g")],
        ),
    );
    put(
        &mut doc,
        form,
        elem(
            "input",
            &[
                ("type", "radio"),
                ("name", "color"),
                ("value", "b"),
                ("checked", ""),
            ],
        ),
    );
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.get_all("color"), vec!["r", "b"]);
}

#[test]
fn disabled_controls_are_excluded() {
    let (mut doc, _root, form) = basic_form();
    put(
        &mut doc,
        form,
        elem("input", &[("name", "a"), ("value", "1"), ("disabled", "")]),
    );
    put(
        &mut doc,
        form,
        elem("input", &[("name", "b"), ("value", "2")]),
    );
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.len(), 1);
    assert_eq!(data.get("a"), None);
    assert_eq!(data.get("b"), Some("2"));
    assert!(doc.form_control(doc.children(form)[0]).unwrap().disabled);
}

#[test]
fn fieldset_disabled_with_legend_exception() {
    let (mut doc, _root, form) = basic_form();
    let fieldset = put(&mut doc, form, elem("fieldset", &[("disabled", "")]));
    let legend = put(&mut doc, fieldset, elem("legend", &[]));
    let in_legend = put(&mut doc, legend, elem("input", &[("name", "safe")]));
    let outside = put(&mut doc, fieldset, elem("input", &[("name", "blocked")]));
    assert!(!doc.form_control(in_legend).unwrap().disabled);
    assert!(doc.form_control(outside).unwrap().disabled);
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.get("safe"), Some(""));
    assert_eq!(data.get("blocked"), None);
}

#[test]
fn hidden_input_is_serialized() {
    let (mut doc, _root, form) = basic_form();
    put(
        &mut doc,
        form,
        elem(
            "input",
            &[("type", "hidden"), ("name", "csrf"), ("value", "abc")],
        ),
    );
    assert_eq!(FormData::from_form(&doc, form).get("csrf"), Some("abc"));
}

#[test]
fn submit_button_requires_submitter() {
    let (mut doc, _root, form) = basic_form();
    let submit = put(
        &mut doc,
        form,
        elem("button", &[("name", "action"), ("value", "save")]),
    );
    put(
        &mut doc,
        form,
        elem("input", &[("name", "q"), ("value", "x")]),
    );
    assert_eq!(FormData::from_form(&doc, form).len(), 1);
    let with = FormData::from_form_with_submitter(&doc, form, Some(submit));
    assert_eq!(with.len(), 2);
    assert_eq!(with.get("action"), Some("save"));
}

#[test]
fn reset_and_plain_buttons_are_never_submitted() {
    let (mut doc, _root, form) = basic_form();
    let reset = put(
        &mut doc,
        form,
        elem(
            "button",
            &[("type", "reset"), ("name", "r"), ("value", "1")],
        ),
    );
    let plain = put(
        &mut doc,
        form,
        elem(
            "button",
            &[("type", "button"), ("name", "b"), ("value", "2")],
        ),
    );
    assert_eq!(
        doc.form_control(reset).unwrap().kind,
        FormControlKind::Button(ButtonType::Reset)
    );
    assert_eq!(
        doc.form_control(plain).unwrap().kind,
        FormControlKind::Button(ButtonType::Button)
    );
    for id in [reset, plain] {
        assert!(FormData::from_form_with_submitter(&doc, form, Some(id)).is_empty());
    }
}

#[test]
fn image_input_as_submitter() {
    let (mut doc, _root, form) = basic_form();
    let image = put(
        &mut doc,
        form,
        elem(
            "input",
            &[("type", "image"), ("name", "go"), ("value", "send")],
        ),
    );
    assert_eq!(
        doc.form_control(image).unwrap().kind,
        FormControlKind::Input(InputType::Image)
    );
    assert!(FormData::from_form(&doc, form).is_empty());
    let with = FormData::from_form_with_submitter(&doc, form, Some(image));
    assert_eq!(with.get("go"), Some("send"));
}

#[test]
fn file_input_is_recognized_but_not_serialized() {
    let (mut doc, _root, form) = basic_form();
    let file = put(
        &mut doc,
        form,
        elem("input", &[("type", "file"), ("name", "upload")]),
    );
    assert_eq!(
        doc.form_control(file).unwrap().kind,
        FormControlKind::Input(InputType::File)
    );
    assert!(FormData::from_form(&doc, form).is_empty());
}

#[test]
fn textarea_value_normalizes_crlf() {
    let (mut doc, _root, form) = basic_form();
    let textarea = put(&mut doc, form, elem("textarea", &[("name", "t")]));
    let text = doc.create_text("a\r\nb\rc\nd");
    doc.append_child(textarea, text).unwrap();
    assert_eq!(doc.form_control(textarea).unwrap().value, "a\nb\nc\nd");
    assert_eq!(FormData::from_form(&doc, form).get("t"), Some("a\nb\nc\nd"));
}

#[test]
fn nameless_controls_are_skipped() {
    let (mut doc, _root, form) = basic_form();
    put(&mut doc, form, elem("input", &[("value", "nameless")]));
    put(
        &mut doc,
        form,
        elem("input", &[("name", ""), ("value", "empty")]),
    );
    put(
        &mut doc,
        form,
        elem("input", &[("name", "kept"), ("value", "yes")]),
    );
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.len(), 1);
    assert_eq!(data.get("kept"), Some("yes"));
}

#[test]
fn get_get_all_and_len() {
    let (mut doc, _root, form) = basic_form();
    for value in ["one", "two", "three"] {
        put(
            &mut doc,
            form,
            elem("input", &[("name", "x"), ("value", value)]),
        );
    }
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.len(), 3);
    assert!(!data.is_empty());
    assert_eq!(data.get("x"), Some("one"));
    assert_eq!(data.get_all("x"), vec!["one", "two", "three"]);
    assert_eq!(data.iter().count(), 3);
    assert!(FormData::default().is_empty());
}

#[test]
fn select_single_uses_selected_option_value_attribute() {
    let (mut doc, _root, form) = basic_form();
    let select = put(&mut doc, form, elem("select", &[("name", "s")]));
    put(
        &mut doc,
        select,
        elem("option", &[("value", "a"), ("selected", "")]),
    );
    put(&mut doc, select, elem("option", &[("value", "b")]));
    assert_eq!(doc.form_control(select).unwrap().value, "a");
    assert_eq!(FormData::from_form(&doc, form).get("s"), Some("a"));
    assert!(!doc.form_control(select).unwrap().multiple);
}

#[test]
fn select_defaults_to_first_nondisabled_option() {
    let (mut doc, _root, form) = basic_form();
    let select = put(&mut doc, form, elem("select", &[("name", "s")]));
    put(
        &mut doc,
        select,
        elem("option", &[("value", "skip"), ("disabled", "")]),
    );
    put(&mut doc, select, elem("option", &[("value", "first")]));
    put(&mut doc, select, elem("option", &[("value", "second")]));
    let options = doc.select_options(select);
    assert_eq!(options.len(), 3);
    assert!(!options[0].selected);
    assert!(options[1].selected);
    assert!(!options[2].selected);
    assert_eq!(FormData::from_form(&doc, form).get("s"), Some("first"));
}

#[test]
fn select_multiple_submits_all_selected_options() {
    let (mut doc, _root, form) = basic_form();
    let select = put(
        &mut doc,
        form,
        elem("select", &[("name", "m"), ("multiple", "")]),
    );
    put(
        &mut doc,
        select,
        elem("option", &[("value", "1"), ("selected", "")]),
    );
    put(&mut doc, select, elem("option", &[("value", "2")]));
    put(
        &mut doc,
        select,
        elem("option", &[("value", "3"), ("selected", "")]),
    );
    assert!(doc.form_control(select).unwrap().multiple);
    assert_eq!(FormData::from_form(&doc, form).get_all("m"), vec!["1", "3"]);
}

#[test]
fn select_skips_disabled_options() {
    let (mut doc, _root, form) = basic_form();
    let select = put(
        &mut doc,
        form,
        elem("select", &[("name", "m"), ("multiple", "")]),
    );
    put(
        &mut doc,
        select,
        elem(
            "option",
            &[("value", "off"), ("selected", ""), ("disabled", "")],
        ),
    );
    put(
        &mut doc,
        select,
        elem("option", &[("value", "on"), ("selected", "")]),
    );
    let data = FormData::from_form(&doc, form);
    assert_eq!(data.get_all("m"), vec!["on"]);
}

#[test]
fn option_text_is_collapsed_and_label_defaults_to_it() {
    let (mut doc, _root, form) = basic_form();
    let select = put(&mut doc, form, elem("select", &[]));
    let option = put(&mut doc, select, elem("option", &[]));
    let text = doc.create_text("  one\t two \n three  ");
    doc.append_child(option, text).unwrap();
    let state = doc.element(option).unwrap().as_option().unwrap();
    assert_eq!(state.value, "one two three");
    assert_eq!(state.label, "one two three");
    assert!(!state.selected);
}

#[test]
fn form_data_recomputes_after_mutation() {
    let (mut doc, _root, form) = basic_form();
    let input = put(
        &mut doc,
        form,
        elem("input", &[("name", "x"), ("value", "1")]),
    );
    assert_eq!(FormData::from_form(&doc, form).get("x"), Some("1"));
    doc.set_attribute(input, "value", "2").unwrap();
    assert_eq!(FormData::from_form(&doc, form).get("x"), Some("2"));
    doc.remove_child(form, input).unwrap();
    assert!(FormData::from_form(&doc, form).is_empty());
}

#[test]
fn constraints_are_parsed_from_attributes() {
    let (mut doc, _root, form) = basic_form();
    let input = put(
        &mut doc,
        form,
        elem(
            "input",
            &[
                ("required", ""),
                ("pattern", "[a-z]+"),
                ("min", "3"),
                ("max", "7"),
                ("maxlength", "12"),
            ],
        ),
    );
    let constraints = doc.element(input).unwrap().constraints();
    assert_eq!(
        constraints,
        ValidityConstraints {
            required: true,
            pattern: Some("[a-z]+".to_string()),
            min: Some("3".to_string()),
            max: Some("7".to_string()),
            maxlength: Some(12),
        }
    );
    let bad = put(&mut doc, form, elem("input", &[("maxlength", "NaN")]));
    assert_eq!(doc.element(bad).unwrap().constraints().maxlength, None);
}

#[test]
fn validate_required_missing() {
    let constraints = ValidityConstraints {
        required: true,
        ..Default::default()
    };
    assert_eq!(
        constraints.validate(""),
        vec![gudea_dom::ValidationViolation::Missing]
    );
    assert!(constraints.validate("x").is_empty());
    // An empty value never triggers pattern or range checks.
    let with_pattern = ValidityConstraints {
        required: false,
        pattern: Some("[0-9]+".to_string()),
        min: Some("2".to_string()),
        ..Default::default()
    };
    assert!(with_pattern.validate("").is_empty());
}

#[test]
fn validate_pattern_subset() {
    let constraints = ValidityConstraints {
        pattern: Some("[A-Z][a-z0-9]*".to_string()),
        ..Default::default()
    };
    assert!(constraints.validate("Abc123").is_empty());
    assert_eq!(constraints.validate("abc").len(), 1);
    assert_eq!(
        constraints.validate("abc"),
        vec![gudea_dom::ValidationViolation::PatternMismatch {
            pattern: "[A-Z][a-z0-9]*".to_string()
        }]
    );
}

#[test]
fn validate_range_numeric_and_lexicographic() {
    let numeric = ValidityConstraints {
        min: Some("3".to_string()),
        max: Some("7".to_string()),
        ..Default::default()
    };
    assert!(numeric.validate("5").is_empty());
    assert_eq!(numeric.validate("2").len(), 1);
    assert_eq!(numeric.validate("8").len(), 1);
    let lexicographic = ValidityConstraints {
        min: Some("b".to_string()),
        max: Some("d".to_string()),
        ..Default::default()
    };
    assert!(lexicographic.validate("c").is_empty());
    assert_eq!(lexicographic.validate("a").len(), 1);
    assert_eq!(lexicographic.validate("z").len(), 1);
}

#[test]
fn validate_maxlength_counts_characters() {
    let constraints = ValidityConstraints {
        maxlength: Some(3),
        ..Default::default()
    };
    assert!(constraints.validate("abc").is_empty());
    assert_eq!(
        constraints.validate("abcd"),
        vec![gudea_dom::ValidationViolation::TooLong {
            maxlength: 3,
            actual: 4
        }]
    );
    // Unicode scalar values, not bytes.
    assert!(constraints.validate("é日😀").is_empty());
}

#[test]
fn validation_violations_have_deterministic_order() {
    let constraints = ValidityConstraints {
        required: true,
        pattern: Some("[0-9]+".to_string()),
        min: Some("10".to_string()),
        max: Some("20".to_string()),
        maxlength: Some(1),
        ..Default::default()
    };
    assert_eq!(
        constraints.validate(""),
        vec![gudea_dom::ValidationViolation::Missing]
    );
    let violations = constraints.validate("99999");
    assert_eq!(
        violations,
        vec![
            gudea_dom::ValidationViolation::RangeOverflow {
                max: "20".to_string()
            },
            gudea_dom::ValidationViolation::TooLong {
                maxlength: 1,
                actual: 5
            },
        ]
    );
}

#[test]
fn element_validate_convenience() {
    let (mut doc, _root, form) = basic_form();
    let input = put(
        &mut doc,
        form,
        elem("input", &[("name", "age"), ("required", ""), ("min", "18")]),
    );
    assert_eq!(
        doc.element(input).unwrap().validate(),
        vec![gudea_dom::ValidationViolation::Missing]
    );
    doc.set_attribute(input, "value", "10").unwrap();
    assert_eq!(
        doc.element(input).unwrap().validate(),
        vec![gudea_dom::ValidationViolation::RangeUnderflow {
            min: "18".to_string()
        }]
    );
    doc.set_attribute(input, "value", "21").unwrap();
    assert!(doc.element(input).unwrap().validate().is_empty());
}

#[test]
fn pattern_matches_supported_grammar() {
    assert!(gudea_dom::pattern_matches("[a-z]+\\d?", "abc7"));
    assert!(gudea_dom::pattern_matches("^ab.*z$", "abxxz"));
    assert!(!gudea_dom::pattern_matches("^ab.*z$", "abxx"));
    assert!(gudea_dom::pattern_matches("colou?r", "color"));
    assert!(gudea_dom::pattern_matches("colou?r", "colour"));
    assert!(gudea_dom::pattern_matches("[^0-9]+", "abc"));
    assert!(!gudea_dom::pattern_matches("[^0-9]+", "a1"));
    assert!(gudea_dom::pattern_matches("\\w+@\\w+\\.\\w+", "a@b.co"));
    assert!(!gudea_dom::pattern_matches("\\d+", "12a"));
    assert!(gudea_dom::pattern_matches("", ""));
    assert!(!gudea_dom::pattern_matches("", "x"));
}
