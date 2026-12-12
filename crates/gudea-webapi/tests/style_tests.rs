//! `element.style` (CSSStyleDeclaration subset) driven through real
//! JavaScript: `getPropertyValue` / `setProperty` / `removeProperty`,
//! camelCase accessors, `cssText`, invalid-input recovery, and reflection
//! between the style object and the inline `style` attribute in both
//! directions.

use gudea_javascript::Value;
use gudea_webapi::Runtime;

fn fixture() -> Runtime {
    let rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let body = doc.create_element("body");
        doc.append_child(html, body).unwrap();
        let main = doc.create_element("div");
        doc.set_attribute(main, "id", "main").unwrap();
        doc.set_attribute(main, "style", "color: red; width: 10px")
            .unwrap();
        doc.append_child(body, main).unwrap();
    }
    rt
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

// ---------------------------------------------------------------------------
// getPropertyValue / setProperty / removeProperty
// ---------------------------------------------------------------------------

#[test]
fn style_get_property_value_reads_the_inline_attribute() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('color')"
        ),
        "\"red\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('width')"
        ),
        "\"10px\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('height')"
        ),
        "\"\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('fontSize')"
        ),
        "\"\""
    );
}

#[test]
fn style_set_property_writes_through_to_the_style_attribute() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.setProperty('color', 'blue'); \
         el.style.setProperty('margin-top', '4px')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('color')"
        ),
        "\"blue\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: blue; width: 10px; margin-top: 4px;\""
    );
    assert!(rt
        .serialized_document()
        .contains("style=\"color: blue; width: 10px; margin-top: 4px;\""));
}

#[test]
fn style_remove_property_removes_and_returns_the_old_value() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.removeProperty('width')"
        ),
        "\"10px\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red;\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.removeProperty('width')"
        ),
        "\"\""
    );
}

#[test]
fn style_remove_property_accepts_camel_case_names() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.setProperty('background-color', 'yellow'); \
         el.style.removeProperty('backgroundColor')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('background-color')"
        ),
        "\"\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px;\""
    );
}

#[test]
fn style_set_property_with_empty_value_removes_the_declaration() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.setProperty('color', ''); \
         el.style.setProperty('width', '')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.cssText"),
        "\"\""
    );
    assert!(!rt.serialized_document().contains("style="));
}

#[test]
fn style_replacing_a_property_keeps_its_original_position() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').style.setProperty('color', 'green')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: green; width: 10px;\""
    );
}

#[test]
fn style_property_names_are_case_insensitive() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.setProperty('COLOR', 'purple'); \
         console.log(el.style.getPropertyValue('CoLoR'))",
    );
    assert_eq!(rt.console(), vec!["purple".to_string()]);
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: purple; width: 10px;\""
    );
}

#[test]
fn style_get_property_value_with_non_string_name_is_coerced() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('COLOR')"
        ),
        "\"red\""
    );
    // An invalid name reads as empty instead of throwing.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('!!!')"
        ),
        "\"\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue()"
        ),
        "\"\""
    );
}

// ---------------------------------------------------------------------------
// camelCase accessors
// ---------------------------------------------------------------------------

#[test]
fn style_camel_case_accessors_cover_the_documented_properties() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.color = 'blue'; \
         s.backgroundColor = '#00ff00'; \
         s.display = 'block'; \
         s.width = '20px'; \
         s.height = '5em'; \
         s.marginTop = '1px'; \
         s.paddingLeft = '2%'; \
         s.fontSize = '12pt'; \
         s.visibility = 'hidden'; \
         s.opacity = '0.5'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.backgroundColor"
        ),
        "\"#00ff00\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('background-color')"
        ),
        "\"#00ff00\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('margin-top')"
        ),
        "\"1px\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.fontSize"),
        "\"12pt\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('font-size')"
        ),
        "\"12pt\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.opacity"),
        "\"0.5\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: blue; width: 20px; background-color: #00ff00; display: block; \
         height: 5em; margin-top: 1px; padding-left: 2%; font-size: 12pt; \
         visibility: hidden; opacity: 0.5;\""
    );
}

#[test]
fn style_camel_case_reads_an_attribute_written_in_kebab_case() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').setAttribute('style', \
           'font-size: 14px; background-color: rgb(1, 2, 3)')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.fontSize"),
        "\"14px\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.backgroundColor"
        ),
        "\"rgb(1, 2, 3)\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.color"),
        "\"\""
    );
}

#[test]
fn style_camel_case_setter_with_empty_value_removes_the_declaration() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); el.style.color = ''",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"width: 10px;\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.color"),
        "\"\""
    );
}

#[test]
fn style_object_identity_is_stable_per_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style === document.getElementById('main').style"
        ),
        "true"
    );
}

#[test]
fn style_object_works_on_created_detached_elements() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var d = document.createElement('div'); d.id = 'dyn'; \
         d.style.color = 'orange'; document.body.appendChild(d)",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('dyn').style.color"),
        "\"orange\""
    );
    assert!(rt
        .serialized_document()
        .contains("style=\"color: orange;\""));
}

#[test]
fn style_on_an_element_without_a_style_attribute_reads_empty() {
    let mut rt = fixture();
    eval(&mut rt, "var d = document.createElement('span')");
    assert_eq!(debug(&mut rt, "d.style.cssText"), "\"\"");
    assert_eq!(debug(&mut rt, "d.style.color"), "\"\"");
    assert_eq!(debug(&mut rt, "d.getAttribute('style')"), "null");
    eval(&mut rt, "d.style.width = '3px'");
    assert_eq!(debug(&mut rt, "d.getAttribute('style')"), "\"width: 3px;\"");
}

// ---------------------------------------------------------------------------
// cssText
// ---------------------------------------------------------------------------

#[test]
fn style_css_text_setter_replaces_all_declarations() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.cssText = 'display: none; opacity: 0.25'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"display: none; opacity: 0.25;\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.cssText"),
        "\"display: none; opacity: 0.25;\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.color"),
        "\"\""
    );
}

#[test]
fn style_css_text_getter_serializes_current_declarations() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.cssText"),
        "\"color: red; width: 10px;\""
    );
    eval(
        &mut rt,
        "document.getElementById('main').style.cssText = ''",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "null"
    );
}

#[test]
fn style_css_text_setter_drops_invalid_declarations_and_keeps_valid_ones() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.cssText = 'color: blue; width: nope; bogus; : 1px; \
           height: 7px; 123bad: x; display: banana'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: blue; height: 7px;\""
    );
}

#[test]
fn style_css_text_accepts_declarations_without_trailing_semicolons() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').style.cssText = 'color: teal'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: teal;\""
    );
}

#[test]
fn style_css_text_deduplicates_repeated_properties_in_one_list() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').style.cssText = \
           'color: red; width: 1px; color: blue'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: blue; width: 1px;\""
    );
}

// ---------------------------------------------------------------------------
// invalid input handling (CSS error recovery: drop, never corrupt)
// ---------------------------------------------------------------------------

#[test]
fn style_invalid_values_do_not_corrupt_the_attribute() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('width', '-5px'); \
         s.setProperty('color', 'notacolor'); \
         s.setProperty('display', 'banana'); \
         s.setProperty('opacity', 'abc'); \
         s.width = '10zz'; \
         s.color = '#12'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px;\""
    );
    // A valid write afterwards still lands.
    eval(
        &mut rt,
        "document.getElementById('main').style.setProperty('height', '9px')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px; height: 9px;\""
    );
}

#[test]
fn style_invalid_property_names_are_ignored() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('bad name', 'red'); \
         s.setProperty('123color', 'red'); \
         s.setProperty('', 'red'); \
         s.setProperty('color: blue', 'red'); \
         console.log(s.removeProperty('bad name')); \
         console.log(s.getPropertyValue('bad name'))",
    );
    assert_eq!(rt.console(), vec!["".to_string(), "".to_string()]);
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px;\""
    );
}

#[test]
fn style_values_with_braces_or_unbalanced_parens_are_dropped() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('color', 'rgb(1, 2'); \
         s.setProperty('width', '10px } .evil { color: red'); \
         s.setProperty('--x', 'calc(1px + 2px)')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('--x')"
        ),
        "\"calc(1px + 2px)\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px; --x: calc(1px + 2px);\""
    );
}

#[test]
fn style_negative_lengths_are_rejected_where_css_forbids_them() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.marginTop = '-4px'; \
         s.paddingLeft = '-4px'; \
         s.width = '-1px'; \
         s.top = '-2px'",
    );
    // Negative margins/offsets are valid; negative width/padding are not.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px; margin-top: -4px; top: -2px;\""
    );
}

#[test]
fn style_unknown_properties_are_stored_without_shorthand_expansion() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('z-index', '3'); \
         s.setProperty('margin', '1px 2px 3px 4px'); \
         s.setProperty('font-family', 'Helvetica, sans-serif')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('z-index')"
        ),
        "\"3\""
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px; z-index: 3; margin: 1px 2px 3px 4px; \
         font-family: Helvetica, sans-serif;\""
    );
}

// ---------------------------------------------------------------------------
// attribute reflection in both directions
// ---------------------------------------------------------------------------

#[test]
fn style_reflects_set_attribute_writes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.setAttribute('style', 'color: green; height: 3px'); \
         console.log(el.style.color); \
         console.log(el.style.height); \
         console.log(el.style.cssText)",
    );
    assert_eq!(
        rt.console(),
        vec![
            "green".to_string(),
            "3px".to_string(),
            "color: green; height: 3px;".to_string()
        ]
    );
}

#[test]
fn style_writes_are_visible_via_get_attribute_and_serialization() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.style.height = '8px'; \
         console.log(el.getAttribute('style'))",
    );
    assert_eq!(
        rt.console(),
        vec!["color: red; width: 10px; height: 8px;".to_string()]
    );
    assert!(rt
        .serialized_document()
        .contains("style=\"color: red; width: 10px; height: 8px;\""));
}

#[test]
fn style_reflects_css_text_written_through_set_attribute() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.setAttribute('style', 'opacity: 0.75; display: flex'); \
         console.log(el.style.opacity); \
         console.log(el.style.display); \
         console.log(el.style.getPropertyValue('display'))",
    );
    assert_eq!(
        rt.console(),
        vec!["0.75".to_string(), "flex".to_string(), "flex".to_string()]
    );
}

#[test]
fn style_attribute_in_source_html_is_parsed_on_read() {
    let mut rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let body = doc.create_element("body");
        doc.append_child(html, body).unwrap();
        let p = doc.create_element("p");
        doc.set_attribute(p, "id", "x").unwrap();
        doc.set_attribute(
            p,
            "style",
            "font-size:22px;color:#0f0 ; boguschunk; margin-top :  6px ",
        )
        .unwrap();
        doc.append_child(body, p).unwrap();
    }
    assert_eq!(
        debug(&mut rt, "document.getElementById('x').style.fontSize"),
        "\"22px\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('x').style.color"),
        "\"#0f0\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('x').style.marginTop"),
        "\"6px\""
    );
    // The raw attribute is normalized only on the next style-object write.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('x').getAttribute('style')"
        ),
        "\"font-size:22px;color:#0f0 ; boguschunk; margin-top :  6px \""
    );
    eval(
        &mut rt,
        "document.getElementById('x').style.visibility = 'visible'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('x').getAttribute('style')"
        ),
        "\"font-size: 22px; color: #0f0; margin-top: 6px; visibility: visible;\""
    );
}

#[test]
fn style_custom_properties_round_trip_with_case_preserved() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('--BrandHue', '210deg'); \
         console.log(s.getPropertyValue('--BrandHue')); \
         console.log(s.getPropertyValue('--brandhue'))",
    );
    assert_eq!(rt.console(), vec!["210deg".to_string(), "".to_string()]);
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('style')"
        ),
        "\"color: red; width: 10px; --BrandHue: 210deg;\""
    );
}

#[test]
fn style_important_declarations_survive_and_resist_normal_overwrites() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('color', 'blue', 'important'); \
         console.log(el.getAttribute('style')); \
         s.color = 'green'; \
         console.log(s.color); \
         s.setProperty('color', 'gold', 'important'); \
         console.log(s.color)",
    );
    assert_eq!(
        rt.console(),
        vec![
            "color: blue !important; width: 10px;".to_string(),
            "blue".to_string(),
            "gold".to_string()
        ]
    );
}

#[test]
fn style_methods_called_with_wrong_this_throw_type_error() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').style.getPropertyValue.call(null, 'color')")
        .unwrap_err();
    assert!(matches!(err.kind, gudea_javascript::JsErrorKind::TypeError));
    let err = rt
        .eval("document.getElementById('main').style.setProperty.call({}, 'color', 'red')")
        .unwrap_err();
    assert!(matches!(err.kind, gudea_javascript::JsErrorKind::TypeError));
}

#[test]
fn style_camel_case_setter_cannot_set_important_priority() {
    // CSSOM "set a CSS property": property setters parse the value with
    // null priority, so `s.color = 'blue !important'` must not create an
    // important declaration (a later normal write must displace it).
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.color = 'blue !important'; \
         s.color = 'green'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.cssText"),
        "\"color: green; width: 10px;\""
    );
}

#[test]
fn style_set_property_with_undefined_value_is_stringified() {
    // WebIDL DOMString conversion: `undefined` becomes "undefined", which
    // is an invalid value for `color` and must NOT remove the declaration
    // (only an empty string removes).
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').style.setProperty('color', undefined)",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('color')"
        ),
        "\"red\""
    );
}

#[test]
fn style_bare_important_word_is_not_a_priority_marker() {
    // `color: important` is a value that merely ends in the word
    // "important"; without a `!` there is no importance marker, so the
    // (invalid) value is dropped and the declaration stays.
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').style.cssText = 'color: important'",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').style.getPropertyValue('color')"
        ),
        "\"\""
    );
    eval(
        &mut rt,
        "document.getElementById('main').style.setProperty('color', 'red !important'); \
         console.log(document.getElementById('main').style.cssText)",
    );
    assert_eq!(rt.console(), vec!["color: red !important;".to_string()]);
}

#[test]
fn style_opacity_rejects_non_css_number_spellings() {
    // Rust's f64 parser accepts `inf`/`1e3`/`1_000`, which are not CSS
    // `<number>` tokens (CSS reads `1e3` as `1` + unit `e3`).
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); var s = el.style; \
         s.setProperty('opacity', 'inf'); \
         s.setProperty('opacity', '1e3'); \
         s.setProperty('opacity', '1_000'); \
         s.opacity = '0.5'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').style.opacity"),
        "\"0.5\""
    );
}

#[test]
fn style_is_independent_between_elements() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         var other = document.createElement('div'); \
         other.style.color = 'pink'; \
         console.log(el.style.color); \
         el.style.color = 'black'; \
         console.log(other.style.color)",
    );
    assert_eq!(rt.console(), vec!["red".to_string(), "pink".to_string()]);
}
