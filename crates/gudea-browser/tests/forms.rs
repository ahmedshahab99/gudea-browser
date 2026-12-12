//! Form visualization and submission tests for `gudea-browser`.
//!
//! Covers: generated control markup, real rendered pixels, GET/POST encoding,
//! disabled/unnamed exclusion, submit-button handling and malformed forms.

use std::io::Cursor;

use gudea_browser::{
    append_query, collect_form_submissions, encode_fields, form_control_markup, form_urlencode,
    inject_form_overlay, json_quote, parse_args, render_html_source, run_with_io, Command,
    FormControlMarkup, FORM_OVERLAY_CSS,
};
use gudea_dom::Document;

fn parse(source: &str) -> Document {
    gudea_html::parse(source).document
}

fn first_id(doc: &Document, tag: &str) -> gudea_dom::NodeId {
    doc.walk(doc.root())
        .find(|&id| {
            doc.tag_name(id)
                .is_some_and(|t| t.eq_ignore_ascii_case(tag))
        })
        .unwrap_or_else(|| panic!("no <{tag}> in document"))
}

fn markup(source: &str, tag: &str) -> FormControlMarkup {
    let doc = parse(source);
    form_control_markup(&doc, first_id(&doc, tag)).expect("expected control markup")
}

// ---------------------------------------------------------------------------
// Control markup generation
// ---------------------------------------------------------------------------

#[test]
fn text_input_markup_shows_name_and_value() {
    let m = markup(
        r#"<form><input type="text" name="user" value="alice"></form>"#,
        "input",
    );
    assert_eq!(m.kind, "text");
    assert_eq!(m.label, "user");
    assert_eq!(m.value, "alice");
    assert_eq!(m.text, "user: alice");
    assert_eq!(m.class, "gudea-form-text");
}

#[test]
fn password_markup_masks_text_but_keeps_raw_value() {
    let m = markup(
        r#"<form><input type="password" name="pw" value="secret"></form>"#,
        "input",
    );
    assert_eq!(m.kind, "password");
    assert_eq!(m.value, "secret", "raw value stays in the data field");
    assert!(!m.text.contains("secret"), "painted text must be masked");
    assert_eq!(m.text, "pw: ******");
    assert_eq!(m.class, "gudea-form-password");
}

#[test]
fn default_input_type_is_text() {
    let m = markup(r#"<form><input name="q" value="hi"></form>"#, "input");
    assert_eq!(m.kind, "text");
    assert_eq!(m.text, "q: hi");
}

#[test]
fn search_email_and_number_inputs_are_text_like() {
    for (type_attr, expected_kind) in [
        ("search", "text"),
        ("email", "text"),
        ("number", "text"),
        ("tel", "text"),
        ("url", "text"),
        ("date", "text"),
    ] {
        let source = format!(r#"<form><input type="{type_attr}" name="n" value="v"></form>"#);
        let m = markup(&source, "input");
        assert_eq!(m.kind, expected_kind, "type={type_attr}");
        assert_eq!(m.text, "n: v");
    }
}

#[test]
fn checked_checkbox_markup_uses_x_marker() {
    let m = markup(
        r#"<form><input type="checkbox" name="agree" value="yes" checked></form>"#,
        "input",
    );
    assert_eq!(m.kind, "checkbox");
    assert_eq!(m.text, "[x] agree: yes");
    assert_eq!(m.class, "gudea-form-checkbox");
}

#[test]
fn unchecked_checkbox_markup_uses_blank_marker() {
    let m = markup(
        r#"<form><input type="checkbox" name="agree" value="yes"></form>"#,
        "input",
    );
    assert_eq!(m.text, "[ ] agree: yes");
}

#[test]
fn checked_radio_markup_uses_parens_and_o_marker() {
    let m = markup(
        r#"<form><input type="radio" name="color" value="red" checked></form>"#,
        "input",
    );
    assert_eq!(m.kind, "radio");
    assert_eq!(m.text, "(o) color: red");
    assert_eq!(m.class, "gudea-form-radio");
}

#[test]
fn unchecked_radio_markup_uses_blank_marker() {
    let m = markup(
        r#"<form><input type="radio" name="color" value="blue"></form>"#,
        "input",
    );
    assert_eq!(m.text, "( ) color: blue");
}

#[test]
fn submit_input_markup_is_a_bracketed_button() {
    let m = markup(
        r#"<form><input type="submit" name="go" value="Send"></form>"#,
        "input",
    );
    assert_eq!(m.kind, "submit");
    assert_eq!(m.text, "[ go: Send ]");
    assert_eq!(m.class, "gudea-form-submit");
}

#[test]
fn submit_button_element_markup_is_supported() {
    let m = markup(
        r#"<form><button type="submit" name="b" value="ok">Go</button></form>"#,
        "button",
    );
    assert_eq!(m.kind, "submit");
    assert_eq!(m.text, "[ b: ok ]");
}

#[test]
fn unnamed_submit_button_defaults_to_value() {
    let m = markup(
        r#"<form><input type="submit" value="Send"></form>"#,
        "input",
    );
    assert_eq!(m.text, "[ Send ]");
}

#[test]
fn textarea_markup_flattens_newlines() {
    let m = markup(
        "<form><textarea name=\"bio\">line one\nline two\r\nline three</textarea></form>",
        "textarea",
    );
    assert_eq!(m.kind, "textarea");
    assert_eq!(m.value, "line one\nline two\nline three");
    assert_eq!(m.text, "bio: line one / line two / line three");
}

#[test]
fn select_markup_shows_the_selected_option_value() {
    let source = r#"<form><select name="pick"><option>one</option><option value="two" selected>Two</option></select></form>"#;
    let m = markup(source, "select");
    assert_eq!(m.kind, "select");
    assert_eq!(m.value, "two");
    assert_eq!(m.text, "pick: two");
}

#[test]
fn unnamed_text_input_markup_uses_value_only() {
    let m = markup(r#"<form><input value="lonely"></form>"#, "input");
    assert_eq!(m.label, "");
    assert_eq!(m.text, "lonely");
}

#[test]
fn empty_text_input_markup_has_explicit_placeholder() {
    let m = markup(r#"<form><input name="q"></form>"#, "input");
    assert_eq!(m.text, "q: (empty)");
}

#[test]
fn unsupported_controls_are_skipped_without_panicking() {
    let source = r#"<form>
        <input type="hidden" name="h" value="x">
        <input type="file" name="f">
        <input type="image" name="i" alt="img">
        <input type="reset" value="Reset">
        <input type="button" value="Click">
        <button type="reset">Reset</button>
        <button type="button">Plain</button>
    </form>"#;
    let doc = parse(source);
    for id in doc.walk(doc.root()) {
        if doc
            .tag_name(id)
            .is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "input" | "button"))
        {
            assert!(
                form_control_markup(&doc, id).is_none(),
                "unsupported control must be skipped: {:?}",
                doc.attribute(id, "type")
            );
        }
    }
}

#[test]
fn non_control_elements_have_no_markup() {
    let doc = parse("<div><p>hello</p><span>world</span></div>");
    for id in doc.walk(doc.root()) {
        assert!(form_control_markup(&doc, id).is_none());
    }
}

#[test]
fn inject_form_overlay_adds_boxes_and_css_in_document_order() {
    let mut doc = parse(
        r#"<html><head></head><body><form>
            <input name="a" value="1"><input name="b" value="2">
        </form></body></html>"#,
    );
    let before = doc.walk(doc.root()).count();
    let count = inject_form_overlay(&mut doc);
    assert_eq!(count, 2);
    assert!(doc.walk(doc.root()).count() > before);

    let boxes: Vec<String> = doc
        .walk(doc.root())
        .filter(|&id| doc.has_class(id, "gudea-form-box"))
        .map(|id| doc.text_content(id))
        .collect();
    assert_eq!(boxes, vec!["a: 1", "b: 2"]);

    let styles: Vec<String> = doc
        .walk(doc.root())
        .filter(|&id| {
            doc.attribute(id, "data-gudea-form-overlay") == Some("1")
                && doc
                    .tag_name(id)
                    .is_some_and(|t| t.eq_ignore_ascii_case("style"))
        })
        .map(|id| doc.text_content(id))
        .collect();
    assert_eq!(styles, vec![FORM_OVERLAY_CSS]);
}

#[test]
fn inject_form_overlay_is_idempotent() {
    let mut doc = parse(r#"<form><input name="a" value="1"></form>"#);
    assert_eq!(inject_form_overlay(&mut doc), 1);
    let once = doc.serialize(doc.root());
    assert_eq!(
        inject_form_overlay(&mut doc),
        0,
        "already-overlaid controls are skipped"
    );
    assert_eq!(
        doc.serialize(doc.root()),
        once,
        "second injection must not add nodes"
    );
}

#[test]
fn inject_form_overlay_tolerates_empty_and_malformed_documents() {
    let mut empty = parse("");
    assert_eq!(inject_form_overlay(&mut empty), 0);
    let mut broken = parse("<form><input type><select><option>o</form>");
    let _ = inject_form_overlay(&mut broken);
}

// ---------------------------------------------------------------------------
// Pixel checks on a rendered form
// ---------------------------------------------------------------------------

fn count_color(page: &gudea_browser::RenderedPage, rgb: (u8, u8, u8)) -> usize {
    page.canvas
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] == rgb.0 && px[1] == rgb.1 && px[2] == rgb.2)
        .count()
}

#[test]
fn rendered_form_has_border_colored_pixels() {
    let source =
        r#"<html><body><form><input type="text" name="q" value="hello"></form></body></html>"#;
    let page = render_html_source(source, 400).expect("render form");
    let border = count_color(&page, (0x33, 0x58, 0x7d));
    assert!(
        border > 0,
        "generated box border must be painted (got {border} px)"
    );
}

#[test]
fn rendered_form_has_background_and_text_pixels() {
    let source = r#"<html><body><form><input name="q" value="hello"></form></body></html>"#;
    let page = render_html_source(source, 400).expect("render form");
    let background = count_color(&page, (0xee, 0xf4, 0xff));
    let text = count_color(&page, (0x12, 0x28, 0x3d));
    assert!(background > 0, "box background must be painted");
    assert!(text > 0, "box label/value text must be painted");
}

#[test]
fn rendered_form_has_more_non_white_pixels_than_plain_page() {
    let form = r#"<html><body><form><input name="q" value="hello"></form></body></html>"#;
    let plain = "<html><body><p>plain</p></body></html>";
    let a = render_html_source(form, 400).unwrap();
    let b = render_html_source(plain, 400).unwrap();
    let non_white = |page: &gudea_browser::RenderedPage| {
        page.canvas
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] != 255 || px[1] != 255 || px[2] != 255)
            .count()
    };
    assert!(
        non_white(&a) > non_white(&b),
        "form overlay must add visible pixels"
    );
}

#[test]
fn rendered_checkbox_and_submit_are_visible() {
    let source = r#"<html><body><form>
        <input type="checkbox" name="ok" checked value="1">
        <input type="submit" name="go" value="Send">
    </form></body></html>"#;
    let page = render_html_source(source, 500).expect("render controls");
    assert!(count_color(&page, (0x33, 0x58, 0x7d)) > 0);
    assert!(
        count_color(&page, (0xd7, 0xe6, 0xf6)) > 0,
        "submit tint must appear"
    );
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

#[test]
fn form_urlencode_passes_unreserved_bytes_and_encodes_space() {
    assert_eq!(form_urlencode("abcXYZ09-._*"), "abcXYZ09-._*");
    assert_eq!(form_urlencode("a b"), "a+b");
    assert_eq!(form_urlencode(""), "");
}

#[test]
fn form_urlencode_uses_uppercase_hex_and_utf8_bytes() {
    assert_eq!(form_urlencode("a/b?c=d&e"), "a%2Fb%3Fc%3Dd%26e");
    assert_eq!(form_urlencode("é"), "%C3%A9");
}

#[test]
fn encode_fields_joins_pairs_with_ampersand() {
    let fields = vec![
        ("q".to_string(), "a b".to_string()),
        ("tag[]".to_string(), "x&y".to_string()),
    ];
    assert_eq!(encode_fields(&fields), "q=a+b&tag%5B%5D=x%26y");
}

#[test]
fn append_query_handles_all_action_shapes() {
    assert_eq!(append_query("/submit", "a=1"), "/submit?a=1");
    assert_eq!(append_query("/submit?x=1", "a=1"), "/submit?x=1&a=1");
    assert_eq!(append_query("/submit?", "a=1"), "/submit?a=1");
    assert_eq!(append_query("/submit&", "a=1"), "/submit&a=1");
    assert_eq!(append_query("/submit", ""), "/submit");
}

#[test]
fn get_submission_appends_encoded_query_to_action() {
    let doc = parse(r#"<form action="/search" method="GET"><input name="q" value="a b"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].method, "get");
    assert_eq!(subs[0].url, "/search?q=a+b");
    assert_eq!(subs[0].fields, vec![("q".to_string(), "a b".to_string())]);
    assert_eq!(subs[0].query_string(), "q=a+b");
    assert!(subs[0].is_get());
    assert!(!subs[0].is_post());
}

#[test]
fn post_submission_keeps_bare_action_and_exposes_body() {
    let doc = parse(
        r#"<form action="/login" method="post"><input name="u" value="a@b"><input name="p" value="x y"></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].method, "post");
    assert_eq!(subs[0].url, "/login", "POST must not put data in the URL");
    assert_eq!(subs[0].body(), "u=a%40b&p=x+y");
    assert!(subs[0].is_post());
}

#[test]
fn json_quote_escapes_controls_and_quotes() {
    assert_eq!(json_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    assert_eq!(json_quote("l1\nl2\tl3"), "\"l1\\nl2\\tl3\"");
    assert_eq!(json_quote("\u{01}"), "\"\\u0001\"");
    assert_eq!(json_quote("é"), "\"é\"");
}

#[test]
fn submission_json_line_is_well_formed_shape() {
    let doc = parse(r#"<form action="/s"><input name="q" value="a b"></form>"#);
    let line = collect_form_submissions(&doc)[0].to_json_line();
    assert_eq!(
        line,
        r#"{"url":"/s?q=a+b","method":"get","fields":[["q","a b"]]}"#
    );
}

// ---------------------------------------------------------------------------
// Disabled / unnamed exclusion
// ---------------------------------------------------------------------------

#[test]
fn disabled_controls_are_excluded() {
    let doc =
        parse(r#"<form><input name="a" value="1" disabled><input name="b" value="2"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("b".to_string(), "2".to_string())]);
}

#[test]
fn unnamed_controls_are_excluded() {
    let doc = parse(r#"<form><input value="no-name"><input name="yes" value="ok"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("yes".to_string(), "ok".to_string())]);
}

#[test]
fn unchecked_checkbox_and_radio_are_excluded() {
    let doc = parse(
        r#"<form>
            <input type="checkbox" name="off" value="1">
            <input type="checkbox" name="on" value="2" checked>
            <input type="radio" name="r" value="3">
        </form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("on".to_string(), "2".to_string())]);
}

#[test]
fn disabled_fieldset_excludes_descendants() {
    let doc = parse(
        r#"<form><fieldset disabled><input name="in" value="x"></fieldset>
            <input name="out" value="y"></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("out".to_string(), "y".to_string())]);
}

#[test]
fn disabled_submit_button_is_not_a_submitter() {
    let doc = parse(
        r#"<form action="/s"><input name="a" value="1">
            <input type="submit" name="go" value="Send" disabled></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("a".to_string(), "1".to_string())]);
}

// ---------------------------------------------------------------------------
// Submit-button handling
// ---------------------------------------------------------------------------

#[test]
fn first_named_submit_button_is_included_as_submitter() {
    let doc = parse(
        r#"<form action="/s"><input name="a" value="1">
            <input type="submit" name="first" value="Go">
            <input type="submit" name="second" value="Later"></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(
        subs[0].fields,
        vec![
            ("a".to_string(), "1".to_string()),
            ("first".to_string(), "Go".to_string()),
        ]
    );
}

#[test]
fn unnamed_submit_button_is_not_included() {
    let doc = parse(
        r#"<form action="/s"><input name="a" value="1">
            <input type="submit" value="Go"></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("a".to_string(), "1".to_string())]);
}

#[test]
fn button_element_type_submit_can_be_the_submitter() {
    let doc =
        parse(r#"<form action="/s"><button type="submit" name="b" value="ok">Go</button></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].fields, vec![("b".to_string(), "ok".to_string())]);
}

#[test]
fn submit_button_value_is_urlencoded_in_get() {
    let doc = parse(r#"<form action="/s"><input type="submit" name="go" value="Send now"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].url, "/s?go=Send+now");
}

// ---------------------------------------------------------------------------
// Malformed / edge forms
// ---------------------------------------------------------------------------

#[test]
fn form_without_action_and_method_uses_defaults() {
    let doc = parse(r#"<form><input name="a" value="1"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].method, "get");
    assert_eq!(subs[0].url, "?a=1");
}

#[test]
fn unknown_method_defaults_to_get() {
    let doc = parse(r#"<form method="PATCH" action="/x"><input name="a" value="1"></form>"#);
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs[0].method, "get");
    assert_eq!(subs[0].url, "/x?a=1");
}

#[test]
fn multiple_forms_yield_submissions_in_document_order() {
    let doc = parse(
        r#"<form action="/one"><input name="a" value="1"></form>
           <form action="/two" method="post"><input name="b" value="2"></form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs.len(), 2);
    assert_eq!(subs[0].url, "/one?a=1");
    assert_eq!(subs[1].url, "/two");
    assert_eq!(subs[1].body(), "b=2");
}

#[test]
fn document_with_no_forms_has_no_submissions() {
    let doc = parse("<html><body><p>no forms here</p></body></html>");
    assert!(collect_form_submissions(&doc).is_empty());
}

#[test]
fn malformed_controls_do_not_panic() {
    let doc = parse(
        r#"<form action="/x">
            <input type="???" name="weird" value="ok">
            <input name>
            <select><option value="a">A</option></select>
            <textarea></textarea>
            <button>no type</button>
        </form>"#,
    );
    let subs = collect_form_submissions(&doc);
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].method, "get");
    // Unknown input type defaults to text; unnamed controls (including the
    // select, textarea and button) contribute nothing.
    assert_eq!(
        subs[0].fields,
        vec![("weird".to_string(), "ok".to_string())]
    );
}

// ---------------------------------------------------------------------------
// CLI: gudea forms <file.html>
// ---------------------------------------------------------------------------

fn forms_cli(html: &str) -> (u8, String, String) {
    let dir = std::env::temp_dir();
    let path = dir.join(format!(
        "gudea-forms-test-{}-{}.html",
        std::process::id(),
        html.len()
    ));
    std::fs::write(&path, html).unwrap();
    let mut out = Cursor::new(Vec::new());
    let mut err = Cursor::new(Vec::new());
    let cmd = Command::Forms {
        path: path.to_string_lossy().into_owned(),
    };
    let code = run_with_io(&cmd, &mut out, &mut err);
    let _ = std::fs::remove_file(&path);
    (
        code,
        String::from_utf8(out.into_inner()).unwrap(),
        String::from_utf8(err.into_inner()).unwrap(),
    )
}

#[test]
fn forms_command_prints_one_json_line_per_submission() {
    let (code, out, err) = forms_cli(
        r#"<form action="/a"><input name="q" value="a b"></form>
           <form action="/b" method="post"><input name="x" value="1"></form>"#,
    );
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "stdout: {out}");
    assert_eq!(
        lines[0],
        r#"{"url":"/a?q=a+b","method":"get","fields":[["q","a b"]]}"#
    );
    assert_eq!(
        lines[1],
        r#"{"url":"/b","method":"post","fields":[["x","1"]]}"#
    );
}

#[test]
fn forms_command_with_no_forms_prints_nothing() {
    let (code, out, err) = forms_cli("<p>nothing</p>");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "");
}

#[test]
fn forms_command_reports_missing_file() {
    let mut out = Cursor::new(Vec::new());
    let mut err = Cursor::new(Vec::new());
    let cmd = Command::Forms {
        path: "C:/definitely/not/here.html".to_string(),
    };
    let code = run_with_io(&cmd, &mut out, &mut err);
    assert_eq!(code, 1);
    assert!(String::from_utf8(err.into_inner())
        .unwrap()
        .contains("cannot read"));
}

#[test]
fn forms_command_handles_malformed_html_without_panicking() {
    let (code, out, _err) = forms_cli("<form><input name= value=<oops>");
    assert_eq!(code, 0);
    let _ = out;
}

#[test]
fn forms_command_dispatch_is_documented_in_help() {
    let cmd = parse_args(&["forms".to_string(), "page.html".to_string()]).unwrap();
    assert_eq!(
        cmd,
        Command::Forms {
            path: "page.html".to_string()
        }
    );
    assert!(gudea_browser::help_text().contains("gudea forms <file.html>"));
}
