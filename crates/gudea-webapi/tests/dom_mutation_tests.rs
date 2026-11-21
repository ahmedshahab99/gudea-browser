//! Tests for the DOM-mutation host bindings: `createElement`, child-node
//! mutation, `classList`, `innerHTML`, event objects, and
//! `removeEventListener`. All tests run real scripts against the arena DOM.

use gudea_dom::NodeId;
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
        let div = doc.create_element("div");
        doc.set_attribute(div, "id", "main").unwrap();
        doc.set_attribute(div, "class", "card active").unwrap();
        doc.append_child(body, div).unwrap();
        doc.append_text(div, "hello").unwrap();
        let p = doc.create_element("p");
        doc.set_attribute(p, "id", "note").unwrap();
        doc.append_child(div, p).unwrap();
        doc.append_text(p, "child").unwrap();
        let span = doc.create_element("span");
        doc.set_attribute(span, "class", "active").unwrap();
        doc.append_child(body, span).unwrap();
    }
    rt
}

fn by_id(rt: &Runtime, id: &str) -> NodeId {
    let doc = rt.document();
    doc.walk(doc.root())
        .find(|&n| doc.attribute(n, "id") == Some(id))
        .unwrap()
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

// ---------------------------------------------------------------------------
// document.createElement
// ---------------------------------------------------------------------------

#[test]
fn create_element_returns_detached_element_with_uppercase_tag() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.createElement('section').tagName"),
        "\"SECTION\""
    );
    // Detached: it is not in the serialized document yet.
    assert!(!rt.serialized_document().contains("<section"));
}

#[test]
fn create_element_lowercases_html_tag_name() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.appendChild(document.createElement('DIV'))",
    );
    assert!(rt.serialized_document().contains("<div></div>"));
}

#[test]
fn create_element_requires_non_empty_tag() {
    let mut rt = fixture();
    let err = rt.eval("document.createElement('')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("non-empty tag name"));
}

// ---------------------------------------------------------------------------
// appendChild / removeChild / insertBefore
// ---------------------------------------------------------------------------

#[test]
fn append_child_attaches_detached_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var d = document.createElement('div'); \
         d.id = 'built'; d.textContent = 'hi'; document.body.appendChild(d)",
    );
    let built = by_id(&rt, "built");
    let doc = rt.document();
    let body = doc
        .walk(doc.root())
        .find(|&n| doc.tag_name(n) == Some("body"))
        .unwrap();
    assert_eq!(doc.parent(built), Some(body));
    assert_eq!(doc.text_content(built), "hi");
}

#[test]
fn append_child_returns_the_child() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.body.appendChild(document.createElement('hr')).tagName"
        ),
        "\"HR\""
    );
}

#[test]
fn append_child_reparents_existing_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.appendChild(document.getElementById('note'))",
    );
    let note = by_id(&rt, "note");
    let doc = rt.document();
    assert_eq!(doc.parent(note), Some(find_by_tag(&doc, "body")));
}

#[test]
fn append_child_rejects_ancestor_cycle() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('note').appendChild(document.getElementById('main'))")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("cycle"));
}

#[test]
fn remove_child_detaches_and_returns_child() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var removed = document.getElementById('main').removeChild(document.getElementById('note'))",
    );
    assert_eq!(debug(&mut rt, "removed.tagName"), "\"P\"");
    assert_eq!(debug(&mut rt, "removed.textContent"), "\"child\"");
    assert_eq!(debug(&mut rt, "document.getElementById('note')"), "null");
    assert!(!rt.serialized_document().contains(">child<"));
    // The detached node keeps its identity and can be re-appended.
    eval(&mut rt, "document.body.appendChild(removed)");
    assert!(rt.serialized_document().contains(">child<"));
}

#[test]
fn remove_child_of_non_child_throws() {
    let mut rt = fixture();
    let err = rt
        .eval("document.body.removeChild(document.getElementById('note'))")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn insert_before_places_child_before_reference() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var b = document.createElement('b'); \
         document.getElementById('main').insertBefore(b, document.getElementById('note'))",
    );
    let main = by_id(&rt, "main");
    let note = by_id(&rt, "note");
    let doc = rt.document();
    let children = doc.children(main);
    let note_pos = children.iter().position(|&c| c == note).unwrap();
    let b_pos = children
        .iter()
        .position(|&c| doc.tag_name(c) == Some("b"))
        .unwrap();
    assert!(b_pos < note_pos);
}

#[test]
fn insert_before_with_null_appends() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var b = document.createElement('b'); \
         document.getElementById('main').insertBefore(b, null)",
    );
    let main = by_id(&rt, "main");
    let doc = rt.document();
    let children = doc.children(main);
    assert_eq!(doc.tag_name(*children.last().unwrap()), Some("b"));
}

#[test]
fn insert_before_with_undefined_appends() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var b = document.createElement('b'); \
         document.getElementById('main').insertBefore(b, undefined)",
    );
    let main = by_id(&rt, "main");
    let doc = rt.document();
    assert_eq!(doc.tag_name(*doc.children(main).last().unwrap()), Some("b"));
}

#[test]
fn insert_before_moves_existing_child() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var b = document.createElement('b'); document.body.appendChild(b); \
         document.getElementById('main').insertBefore(b, document.getElementById('note'))",
    );
    let b_id = rt
        .document()
        .walk(rt.document().root())
        .find(|&n| rt.document().tag_name(n) == Some("b"))
        .unwrap();
    assert_eq!(rt.document().parent(b_id), Some(by_id(&rt, "main")));
}

#[test]
fn insert_before_reference_not_a_child_throws() {
    let mut rt = fixture();
    let err = rt
        .eval(
            "document.body.insertBefore(document.createElement('b'), \
             document.getElementById('note'))",
        )
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

// ---------------------------------------------------------------------------
// classList
// ---------------------------------------------------------------------------

#[test]
fn class_list_contains_reports_existing_tokens() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.contains('active')"
        ),
        "true"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.contains('missing')"
        ),
        "false"
    );
}

#[test]
fn class_list_add_updates_class_name() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').classList.add('new')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active new\""
    );
}

#[test]
fn class_list_add_is_idempotent() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').classList.add('card', 'card')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active\""
    );
}

#[test]
fn class_list_add_multiple_tokens() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').classList.add('x', 'y')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active x y\""
    );
}

#[test]
fn class_list_remove_updates_class_name() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').classList.remove('card')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"active\""
    );
}

#[test]
fn class_list_remove_missing_token_is_noop() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').classList.remove('nope')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active\""
    );
}

#[test]
fn class_list_toggle_adds_when_absent() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.toggle('fresh')"
        ),
        "true"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active fresh\""
    );
}

#[test]
fn class_list_toggle_removes_when_present() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.toggle('card')"
        ),
        "false"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"active\""
    );
}

#[test]
fn class_list_toggle_respects_force_argument() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.toggle('card', true)"
        ),
        "true"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').classList.toggle('active', false)"
        ),
        "false"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card\""
    );
}

#[test]
fn class_list_rejects_whitespace_token() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').classList.add('bad token')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn class_list_on_element_without_class() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('note').classList.contains('x')"
        ),
        "false"
    );
    eval(
        &mut rt,
        "document.getElementById('note').classList.add('x')",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('note').className"),
        "\"x\""
    );
}

// ---------------------------------------------------------------------------
// innerHTML
// ---------------------------------------------------------------------------

#[test]
fn inner_html_getter_serializes_children() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').innerHTML"),
        "\"hello<p id=\\\"note\\\">child</p>\""
    );
}

#[test]
fn inner_html_getter_is_empty_for_empty_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.createElement('div').innerHTML"),
        "\"\""
    );
}

#[test]
fn inner_html_getter_escapes_text() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = '1 &lt; 2'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').innerHTML"),
        "\"1 &lt; 2\""
    );
}

#[test]
fn inner_html_setter_parses_nested_markup() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = '<p id=\"p1\">one</p><p id=\"p2\">two</p>'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('p1').textContent"),
        "\"one\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('p2').textContent"),
        "\"two\""
    );
    let main = by_id(&rt, "main");
    assert_eq!(rt.document().child_count(main), 2);
}

#[test]
fn inner_html_setter_replaces_existing_children() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = '<b>only</b>'",
    );
    let main = by_id(&rt, "main");
    let doc = rt.document();
    assert_eq!(doc.child_count(main), 1);
    assert_eq!(doc.tag_name(doc.children(main)[0]), Some("b"));
    assert!(!rt.serialized_document().contains("hello"));
    assert!(!rt.serialized_document().contains(">child<"));
}

#[test]
fn inner_html_setter_decodes_entities() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = 'a &amp; b'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').textContent"),
        "\"a & b\""
    );
}

#[test]
fn inner_html_setter_drops_wrapper_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = '<em>x</em>'",
    );
    assert!(!rt.serialized_document().contains("gudea-fragment"));
    assert!(rt.serialized_document().contains("<em>x</em>"));
}

#[test]
fn inner_html_setter_handles_text_only() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').innerHTML = 'just text'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').textContent"),
        "\"just text\""
    );
}

#[test]
fn inner_html_created_nodes_are_mutable_by_script() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.innerHTML = '<p id=\"added\">old</p>'; \
         document.getElementById('added').textContent = 'new'; \
         document.getElementById('added').className = 'changed'",
    );
    let serialized = rt.serialized_document();
    assert!(serialized.contains("<p id=\"added\" class=\"changed\">new</p>"));
    assert!(!serialized.contains(">old<"));
}

// ---------------------------------------------------------------------------
// Event objects / removeEventListener
// ---------------------------------------------------------------------------

#[test]
fn event_object_exposes_type_and_target_in_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('note').addEventListener('click', function(e) { \
             console.log(e.type + ':' + e.target.id + ':' + e.currentTarget.id) \
         })",
    );
    rt.dispatch_event(by_id(&rt, "note"), "click", false)
        .unwrap();
    assert_eq!(rt.console(), vec!["click:note:note".to_string()]);
}

#[test]
fn event_target_is_the_dispatch_target_during_bubbling() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.addEventListener('ping', function(e) { \
             console.log(e.target.id + '/' + e.currentTarget.id) \
         })",
    );
    rt.dispatch_event(by_id(&rt, "note"), "ping", true).unwrap();
    assert_eq!(rt.console(), vec!["note/".to_string()]);
    // `document.body` has no id attribute, so currentTarget.id is empty.
}

#[test]
fn remove_event_listener_stops_future_invocations() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         function handler() { console.log('hit') } \
         el.addEventListener('go', handler); \
         dispatchEvent(el, 'go'); \
         el.removeEventListener('go', handler); \
         dispatchEvent(el, 'go')",
    );
    assert_eq!(rt.console(), vec!["hit".to_string()]);
    assert_eq!(rt.listener_count(), 0);
}

#[test]
fn remove_event_listener_only_removes_matching_callback() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         function a() { console.log('a') } \
         function b() { console.log('b') } \
         el.addEventListener('go', a); \
         el.addEventListener('go', b); \
         el.removeEventListener('go', a); \
         dispatchEvent(el, 'go')",
    );
    assert_eq!(rt.console(), vec!["b".to_string()]);
    assert_eq!(rt.listener_count(), 1);
}

#[test]
fn remove_event_listener_with_unknown_callback_is_noop() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         function a() { console.log('a') } \
         el.addEventListener('go', a); \
         el.removeEventListener('go', function(){ console.log('different') }); \
         dispatchEvent(el, 'go')",
    );
    assert_eq!(rt.console(), vec!["a".to_string()]);
    assert_eq!(rt.listener_count(), 1);
}

// ---------------------------------------------------------------------------
// Combined script: build and mutate a whole subtree
// ---------------------------------------------------------------------------

#[test]
fn script_can_build_dom_with_create_append_and_attributes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var d = document.createElement('div'); \
         d.id = 'built'; d.className = 'x y'; d.textContent = 'hello'; \
         document.body.appendChild(d)",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('built').textContent"),
        "\"hello\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('built').className"),
        "\"x y\""
    );
    let serialized = rt.serialized_document();
    assert!(serialized.contains("<div id=\"built\" class=\"x y\">hello</div>"));
}

fn find_by_tag(doc: &gudea_dom::Document, tag: &str) -> NodeId {
    doc.walk(doc.root())
        .find(|&n| doc.tag_name(n) == Some(tag))
        .unwrap()
}
