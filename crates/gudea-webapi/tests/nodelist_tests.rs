//! `document.querySelectorAll`, `getElementsByClassName`,
//! `getElementsByTagName` and the NodeList-like query results they return.

use gudea_javascript::{JsErrorKind, Value};
use gudea_webapi::Runtime;

fn fixture() -> Runtime {
    let rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let head = doc.create_element("head");
        let body = doc.create_element("body");
        doc.append_child(html, head).unwrap();
        doc.append_child(html, body).unwrap();
        let title = doc.create_element("title");
        doc.append_child(head, title).unwrap();
        doc.append_text(title, "T").unwrap();

        let main = doc.create_element("div");
        doc.set_attribute(main, "id", "main").unwrap();
        doc.set_attribute(main, "class", "card active").unwrap();
        doc.append_child(body, main).unwrap();
        doc.append_text(main, "hello").unwrap();
        let note = doc.create_element("p");
        doc.set_attribute(note, "id", "note").unwrap();
        doc.set_attribute(note, "class", "note").unwrap();
        doc.append_child(main, note).unwrap();
        doc.append_text(note, "child").unwrap();
        let span = doc.create_element("span");
        doc.set_attribute(span, "class", "active").unwrap();
        doc.append_child(main, span).unwrap();
        doc.append_text(span, "s").unwrap();

        let other = doc.create_element("p");
        doc.set_attribute(other, "id", "other").unwrap();
        doc.append_child(body, other).unwrap();
        doc.append_text(other, "o").unwrap();
        let second = doc.create_element("div");
        doc.set_attribute(second, "class", "card").unwrap();
        doc.append_child(body, second).unwrap();
        let last = doc.create_element("span");
        doc.set_attribute(last, "id", "last").unwrap();
        doc.append_child(body, last).unwrap();
    }
    rt
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

#[test]
fn query_selector_all_returns_every_match_in_tree_order() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.querySelectorAll('p').length"), "2");
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('p')[0].id"),
        "\"note\""
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('p')[1].id"),
        "\"other\""
    );
}

#[test]
fn query_selector_all_returns_an_empty_list_without_matches() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('.missing').length"),
        "0"
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('.missing')[0]"),
        "undefined"
    );
}

#[test]
fn query_selector_all_rejects_an_invalid_selector() {
    let mut rt = fixture();
    let err = rt.eval("document.querySelectorAll('>>>')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("invalid selector"));
}

#[test]
fn query_selector_all_by_class_and_compound_selector() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('.card').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('div.card').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('#main').length"),
        "1"
    );
}

#[test]
fn node_list_for_each_visits_every_item_with_index_and_list() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.querySelectorAll('p').forEach(function(node, i, list){ \
             console.log(i + ':' + node.id + ':' + list.length) \
         })",
    );
    assert_eq!(
        rt.console(),
        vec!["0:note:2".to_string(), "1:other:2".to_string()]
    );
}

#[test]
fn node_list_for_each_accepts_a_this_arg() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = { prefix: 'x' }; \
         document.querySelectorAll('p').forEach(function(node){ \
             console.log(this.prefix + node.id) \
         }, ctx)",
    );
    assert_eq!(
        rt.console(),
        vec!["xnote".to_string(), "xother".to_string()]
    );
}

#[test]
fn node_list_for_each_requires_a_callable() {
    let mut rt = fixture();
    let err = rt
        .eval("document.querySelectorAll('p').forEach(7)")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn node_list_identity_is_stable_per_query_result() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "var list = document.querySelectorAll('p'); list === list"
        ),
        "true"
    );
    assert_eq!(debug(&mut rt, "list[0] === list[0]"), "true");
    assert_eq!(
        debug(&mut rt, "list[0] === document.getElementById('note')"),
        "true"
    );
    assert_eq!(debug(&mut rt, "list.item(1) === list[1]"), "true");
}

#[test]
fn node_list_is_not_a_javascript_array() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "Array.isArray(document.querySelectorAll('p'))"),
        "false"
    );
}

#[test]
fn node_list_item_returns_null_out_of_range() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('p').item(9)"),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('p').item(-1)"),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.querySelectorAll('p').item(0.5)"),
        "null"
    );
}

#[test]
fn query_results_are_snapshots_of_the_query_time() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var list = document.querySelectorAll('p'); \
         document.getElementById('note').remove()",
    );
    assert_eq!(debug(&mut rt, "list.length"), "2");
    assert_eq!(debug(&mut rt, "list[0].id"), "\"note\"");
    assert_eq!(debug(&mut rt, "document.querySelectorAll('p').length"), "1");
}

#[test]
fn get_elements_by_class_name_finds_all_matches() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementsByClassName('card').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementsByClassName('active').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementsByClassName('active')[0].id"),
        "\"main\""
    );
}

#[test]
fn get_elements_by_class_name_requires_all_tokens() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementsByClassName('card active').length"
        ),
        "1"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementsByClassName('card missing').length"
        ),
        "0"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementsByClassName('   ').length"),
        "0"
    );
}

#[test]
fn get_elements_by_class_name_is_case_sensitive() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementsByClassName('CARD').length"),
        "0"
    );
}

#[test]
fn get_elements_by_tag_name_finds_all_matches() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('div').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('p').length"),
        "2"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('span')[1].id"),
        "\"last\""
    );
}

#[test]
fn get_elements_by_tag_name_is_case_insensitive_and_supports_wildcard() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('DIV').length"),
        "2"
    );
    // 10 elements: html, head, title, body, div#main, p#note, span, p#other,
    // div.card, span#last — the document node itself is not an element.
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('*').length"),
        "10"
    );
}

#[test]
fn get_elements_by_tag_name_returns_empty_list_for_unknown_tag() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementsByTagName('table').length"),
        "0"
    );
}
