//! Tree-construction integration tests for form elements and form data.
//!
//! These cover insertion behaviour, the form element pointer (nested forms),
//! RCDATA/RAWTEXT edge cases and serialization fixed points for form
//! documents. Serialization of the parsed trees is checked through the DOM API.

use gudea_dom::{Document, FormData, NodeData, NodeId};
use gudea_html::parse;

fn serialize(doc: &Document) -> String {
    doc.serialize(doc.root())
}

fn body_html(html: &str) -> String {
    serialize(&parse(html).document)
}

fn find_tag(doc: &Document, tag: &str) -> NodeId {
    doc.get_elements_by_tag_name(tag)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no <{tag}> element in document"))
}

#[test]
fn form_and_controls_build_expected_tree() {
    let out = body_html(
        "<!DOCTYPE html><form action=\"/x\"><label>Name <input name=n></label><button>Save</button></form>",
    );
    assert_eq!(
        out,
        "<!DOCTYPE html><html><head></head><body><form action=\"/x\"><label>Name <input name=\"n\"></label><button>Save</button></form></body></html>"
    );
}

#[test]
fn nested_form_is_ignored_with_parse_error() {
    let result = parse("<form id=a><input name=x><form id=b><input name=y></form></form>");
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><form id=\"a\"><input name=\"x\"><input name=\"y\"></form></body></html>"
    );
    assert_eq!(result.document.forms().len(), 1);
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("nested <form>")),
        "{:?}",
        result.errors
    );
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("stray </form>")),
        "{:?}",
        result.errors
    );
}

#[test]
fn form_after_closed_form_is_allowed() {
    let result = parse("<form id=a></form><form id=b><input name=x></form>");
    assert_eq!(result.document.forms().len(), 2);
    assert!(
        result
            .errors
            .iter()
            .all(|e| !e.message.contains("nested <form>")),
        "{:?}",
        result.errors
    );
}

#[test]
fn form_pointer_survives_nested_controls() {
    let result = parse("<form id=a><div><fieldset><input name=x></fieldset></div></form>");
    let form = result.document.forms()[0];
    let controls = result.document.form_controls(form);
    assert_eq!(controls.len(), 1);
    assert_eq!(result.document.tag_name(controls[0]), Some("input"));
}

#[test]
fn input_is_void_inside_form() {
    let out = body_html("<form><input name=x value=y></form>");
    assert_eq!(
        out,
        "<html><head></head><body><form><input name=\"x\" value=\"y\"></form></body></html>"
    );
}

#[test]
fn textarea_rcdata_strips_one_leading_lf_and_decodes_references() {
    let result = parse("<form><textarea name=t>\nA &amp; B</textarea></form>");
    let textarea = find_tag(&result.document, "textarea");
    assert_eq!(result.document.text_content(textarea), "A & B");
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><form><textarea name=\"t\">A &amp; B</textarea></form></body></html>"
    );
}

#[test]
fn textarea_treats_script_markup_as_text() {
    let result = parse("<form><textarea name=t><script>hi</script></textarea></form>");
    let textarea = find_tag(&result.document, "textarea");
    assert_eq!(
        result.document.text_content(textarea),
        "<script>hi</script>"
    );
    assert!(result
        .document
        .get_elements_by_tag_name("script")
        .is_empty());
}

#[test]
fn textarea_end_tag_requires_terminator() {
    let result = parse("<textarea>a</textareaX>b</textarea>");
    let textarea = find_tag(&result.document, "textarea");
    assert_eq!(result.document.text_content(textarea), "a</textareaX>b");
}

#[test]
fn script_rawtext_does_not_decode_references() {
    let result = parse("<script>var x = &amp; \"<b>\";</script>");
    let script = find_tag(&result.document, "script");
    assert_eq!(
        result.document.text_content(script),
        "var x = &amp; \"<b>\";"
    );
    assert!(result.document.get_elements_by_tag_name("b").is_empty());
}

#[test]
fn script_end_tag_requires_terminator() {
    let result = parse("<script>a</scriptX>b</script>");
    let script = find_tag(&result.document, "script");
    assert_eq!(result.document.text_content(script), "a</scriptX>b");
}

#[test]
fn select_option_optgroup_implied_closes_in_form() {
    let result = parse(
        "<form><select name=s><optgroup label=A><option>one<option>two</optgroup><option>three</select></form>",
    );
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><form><select name=\"s\"><optgroup label=\"A\"><option>one</option><option>two</option></optgroup><option>three</option></select></form></body></html>"
    );
}

#[test]
fn textarea_breaks_out_of_select() {
    let result = parse("<select name=s><option>a<textarea name=t>hi</textarea></select>");
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><select name=\"s\"><option>a</option></select><textarea name=\"t\">hi</textarea></body></html>"
    );
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("select closed")),
        "{:?}",
        result.errors
    );
}

#[test]
fn input_breaks_out_of_select() {
    let result = parse("<form><select name=s><option>a<input name=x></form>");
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><form><select name=\"s\"><option>a</option></select><input name=\"x\"></form></body></html>"
    );
}

#[test]
fn button_closes_previous_button() {
    let result = parse("<form><button name=a>one<button name=b>two</form>");
    assert_eq!(
        serialize(&result.document),
        "<html><head></head><body><form><button name=\"a\">one</button><button name=\"b\">two</button></form></body></html>"
    );
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("nested <button>")),
        "{:?}",
        result.errors
    );
}

#[test]
fn label_wraps_input() {
    let result = parse("<form><label>Label <input name=x></label></form>");
    let label = find_tag(&result.document, "label");
    let children = result.document.children(label);
    assert!(children
        .iter()
        .any(|&id| matches!(result.document.data(id), Some(NodeData::Text(_)))));
    assert!(children
        .iter()
        .any(|&id| result.document.tag_name(id) == Some("input")));
}

#[test]
fn fieldset_and_legend_structure() {
    let result =
        parse("<form><fieldset disabled><legend>Personal</legend><input name=x></fieldset></form>");
    let fieldset = find_tag(&result.document, "fieldset");
    let legend = find_tag(&result.document, "legend");
    assert_eq!(result.document.parent(legend), Some(fieldset));
    assert_eq!(result.document.attribute(fieldset, "disabled"), Some(""));
    let controls = result.document.form_controls(result.document.forms()[0]);
    assert_eq!(controls.len(), 1);
    assert!(result.document.form_control(controls[0]).unwrap().disabled);
}

#[test]
fn datalist_options_are_parsed() {
    let result =
        parse("<input list=opts><datalist id=opts><option value=a><option value=b></datalist>");
    let datalist = find_tag(&result.document, "datalist");
    let options: Vec<_> = result
        .document
        .children(datalist)
        .iter()
        .copied()
        .filter(|&id| result.document.tag_name(id) == Some("option"))
        .collect();
    assert_eq!(options.len(), 2);
    assert_eq!(result.document.attribute(options[0], "value"), Some("a"));
    assert_eq!(result.document.attribute(options[1], "value"), Some("b"));
}

#[test]
fn form_data_from_parsed_document() {
    let result = parse(
        "<form id=f><input type=hidden name=csrf value=tok><input name=q value=rust><input type=checkbox name=ok checked><textarea name=t>hello</textarea><select name=s><option value=a selected><option value=b></select><button name=go value=1>Send</button></form>",
    );
    let form = result.document.forms()[0];
    let data = FormData::from_form(&result.document, form);
    assert_eq!(
        data.iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("csrf", "tok"),
            ("q", "rust"),
            ("ok", "on"),
            ("t", "hello"),
            ("s", "a"),
        ]
    );
}

#[test]
fn form_document_serialization_is_a_fixed_point() {
    let source = "<!DOCTYPE html><form action=/x><label>Name <input name=n value=v></label><textarea name=t>\nline &amp; more</textarea><select name=s multiple><option value=a selected>A</option><optgroup label=G><option selected value=b>B</option></optgroup></select><fieldset><legend>L</legend><input type=checkbox name=c checked></fieldset><button name=go value=1>Send</button></form>";
    let once = body_html(source);
    let twice = body_html(&once);
    assert_eq!(once, twice, "form document must serialize to a fixed point");
    assert!(once.contains("<textarea name=\"t\">line &amp; more</textarea>"));
}

#[test]
fn form_data_is_stable_across_serialization_round_trip() {
    let source = "<form id=f><input name=a value=1><input type=checkbox name=b checked><textarea name=c>x\ny</textarea><select name=d multiple><option value=1 selected><option value=2 selected></select></form>";
    let first = parse(source);
    let form = first.document.forms()[0];
    let before = FormData::from_form(&first.document, form);
    let second = parse(&serialize(&first.document));
    let form = second.document.forms()[0];
    let after = FormData::from_form(&second.document, form);
    assert_eq!(before, after);
    assert_eq!(
        after.get_all("d"),
        vec!["1", "2"],
        "selected options must survive the round trip"
    );
}
