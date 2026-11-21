//! `Event` / `CustomEvent` constructors, `detail`, and the boolean result of
//! `dispatchEvent`. The document below (in the module docs and lib.rs) spells
//! out precisely which parts of the replay design are honored.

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
        doc.append_child(body, div).unwrap();
        let p = doc.create_element("p");
        doc.set_attribute(p, "id", "note").unwrap();
        doc.append_child(div, p).unwrap();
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

#[test]
fn event_constructor_is_a_global_and_through_window() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "typeof Event"), "\"function\"");
    assert_eq!(debug(&mut rt, "typeof CustomEvent"), "\"function\"");
    assert_eq!(debug(&mut rt, "window.Event === Event"), "true");
    assert_eq!(debug(&mut rt, "window.CustomEvent === CustomEvent"), "true");
}

#[test]
fn new_event_exposes_type_bubbles_and_cancelable() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var e = new Event('click', { bubbles: true, cancelable: true })",
    );
    assert_eq!(debug(&mut rt, "e.type"), "\"click\"");
    assert_eq!(debug(&mut rt, "e.bubbles"), "true");
    assert_eq!(debug(&mut rt, "e.cancelable"), "true");
}

#[test]
fn event_defaults_are_non_bubbling_and_non_cancelable() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "new Event('x').bubbles"), "false");
    assert_eq!(debug(&mut rt, "new Event('x').cancelable"), "false");
}

#[test]
fn event_constructor_requires_a_type_argument() {
    let mut rt = fixture();
    let err = rt.eval("new Event()").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn event_object_identity_is_stable() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "var e = new Event('x'); var f = e; e === f"),
        "true"
    );
}

#[test]
fn plain_event_detail_is_null() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "new Event('x').detail"), "null");
}

#[test]
fn custom_event_exposes_scalar_detail() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "new CustomEvent('x', { detail: 42 }).detail"),
        "42"
    );
    assert_eq!(
        debug(&mut rt, "new CustomEvent('x', { detail: 'hi' }).detail"),
        "\"hi\""
    );
}

#[test]
fn custom_event_exposes_object_and_boolean_detail() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "new CustomEvent('x', { detail: { n: 7 } }).detail.n"
        ),
        "7"
    );
    assert_eq!(
        debug(&mut rt, "new CustomEvent('x', { detail: true }).detail"),
        "true"
    );
}

#[test]
fn custom_event_detail_defaults_to_null() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "new CustomEvent('x').detail"), "null");
    assert_eq!(
        debug(&mut rt, "new CustomEvent('x', { bubbles: true }).bubbles"),
        "true"
    );
}

#[test]
fn prevent_default_sets_default_prevented_only_when_cancelable() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var e = new Event('x', { cancelable: true }); e.preventDefault()",
    );
    assert_eq!(debug(&mut rt, "e.defaultPrevented"), "true");
    eval(&mut rt, "var f = new Event('x'); f.preventDefault()");
    assert_eq!(debug(&mut rt, "f.defaultPrevented"), "false");
}

#[test]
fn default_prevented_accessor_is_live() {
    let mut rt = fixture();
    eval(&mut rt, "var e = new Event('x', { cancelable: true })");
    assert_eq!(debug(&mut rt, "e.defaultPrevented"), "false");
    eval(&mut rt, "e.preventDefault()");
    assert_eq!(debug(&mut rt, "e.defaultPrevented"), "true");
}

#[test]
fn dispatch_event_method_returns_true_for_an_unprevented_event() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').dispatchEvent(new Event('go', { cancelable: true }))"
        ),
        "true"
    );
}

#[test]
fn dispatch_event_method_returns_false_when_prevent_default_was_called_before() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var e = new Event('go', { cancelable: true }); e.preventDefault(); \
         document.getElementById('main').dispatchEvent(e)",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').dispatchEvent(e)"),
        "false"
    );
}

#[test]
fn prevent_default_from_a_listener_changes_the_dispatch_result() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(e){ \
             console.log('pd=' + e.defaultPrevented); \
             e.preventDefault(); \
             console.log('pd2=' + e.defaultPrevented) \
         }); \
         var e = new Event('go', { cancelable: true }); \
         console.log('ret=' + el.dispatchEvent(e))",
    );
    assert_eq!(
        rt.console(),
        vec![
            "pd=false".to_string(),
            "pd2=true".to_string(),
            "ret=false".to_string(),
        ]
    );
}

#[test]
fn a_non_cancelable_event_still_dispatches_successfully() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(e){ e.preventDefault() }); \
         console.log('ret=' + el.dispatchEvent(new Event('go')))",
    );
    assert_eq!(rt.console(), vec!["ret=true".to_string()]);
}

#[test]
fn listener_snapshot_exposes_event_fields() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('note').addEventListener('go', function(e){ \
             console.log(e.type + '|' + e.target.id + '|' + e.currentTarget.id \
                         + '|' + e.bubbles + '|' + e.phase) \
         }); \
         document.getElementById('note').dispatchEvent(new Event('go'))",
    );
    assert_eq!(
        rt.console(),
        vec!["go|note|note|false|at-target".to_string()]
    );
}

#[test]
fn custom_event_detail_is_visible_in_a_bubbling_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.addEventListener('go', function(e){ \
             console.log(e.detail.n + ':' + e.detail.s) \
         }); \
         document.getElementById('note').dispatchEvent( \
             new CustomEvent('go', { bubbles: true, detail: { n: 9, s: 'ok' } }))",
    );
    assert_eq!(rt.console(), vec!["9:ok".to_string()]);
}

#[test]
fn listener_snapshot_calls_prevent_default_on_the_shared_state() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(e){ e.preventDefault() }); \
         var e = new Event('go', { cancelable: true }); \
         el.dispatchEvent(e); \
         console.log('shared=' + e.defaultPrevented)",
    );
    assert_eq!(rt.console(), vec!["shared=true".to_string()]);
}

#[test]
fn legacy_global_dispatch_event_accepts_an_event_object() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(e){ e.preventDefault() }); \
         var e = new Event('go', { cancelable: true }); \
         console.log('ret=' + dispatchEvent(el, e))",
    );
    assert_eq!(rt.console(), vec!["ret=false".to_string()]);
}

#[test]
fn legacy_global_dispatch_event_with_a_string_still_invokes_listeners() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(){ console.log('hit') }); \
         console.log('ret=' + dispatchEvent(el, 'go'))",
    );
    assert_eq!(
        rt.console(),
        vec!["hit".to_string(), "ret=true".to_string()]
    );
}

#[test]
fn dispatch_event_rejects_a_non_event_object() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').dispatchEvent({ type: 'go' })")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn default_prevented_persists_across_dispatches() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         el.addEventListener('go', function(e){ e.preventDefault() }); \
         var e = new Event('go', { cancelable: true }); \
         el.dispatchEvent(e); \
         console.log('first=' + e.defaultPrevented); \
         console.log('second=' + el.dispatchEvent(e))",
    );
    assert_eq!(
        rt.console(),
        vec!["first=true".to_string(), "second=false".to_string()]
    );
}

#[test]
fn stop_propagation_is_a_documented_no_op_for_bubbling() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('note').addEventListener('go', function(e){ \
             console.log('child'); e.stopPropagation() \
         }); \
         document.body.addEventListener('go', function(){ console.log('body') }); \
         document.getElementById('note').dispatchEvent(new Event('go', { bubbles: true }))",
    );
    // The engine selected both listeners before JS callbacks were replayed.
    assert_eq!(rt.console(), vec!["child".to_string(), "body".to_string()]);
}

#[test]
fn listener_event_object_is_not_identical_to_the_dispatched_object() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var el = document.getElementById('main'); \
         var e = new Event('go'); \
         el.addEventListener('go', function(g){ console.log('same=' + (g === e)) }); \
         el.dispatchEvent(e)",
    );
    // Each listener receives a snapshot with correct target/currentTarget;
    // only the cancel/detail state is shared.
    assert_eq!(rt.console(), vec!["same=false".to_string()]);
}

#[test]
fn engine_side_dispatch_count_is_unchanged_by_the_boolean_result() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').addEventListener('a', function(){}); \
         document.getElementById('main').addEventListener('a', function(){})",
    );
    let count = rt.dispatch_event(by_id(&rt, "main"), "a", false).unwrap();
    assert_eq!(count, 2);
}
