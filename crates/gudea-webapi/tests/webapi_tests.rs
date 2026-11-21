//! End-to-end tests: real JavaScript scripts mutating a real arena DOM.

use gudea_dom::NodeId;
use gudea_javascript::JsErrorKind;
use gudea_javascript::Value;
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
        doc.append_text(title, "Old title").unwrap();
        let div = doc.create_element("div");
        doc.set_attribute(div, "id", "main").unwrap();
        doc.set_attribute(div, "class", "card active").unwrap();
        doc.append_child(body, div).unwrap();
        doc.append_text(div, "hello").unwrap();
        let p = doc.create_element("p");
        doc.set_attribute(p, "id", "note").unwrap();
        doc.set_attribute(p, "class", "note").unwrap();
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
// getElementById / querySelector / body / title
// ---------------------------------------------------------------------------

#[test]
fn get_by_id_finds_element_and_returns_null_for_missing() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').tagName"),
        "\"DIV\""
    );
    assert_eq!(debug(&mut rt, "document.getElementById('nope')"), "null");
}

#[test]
fn tag_name_is_uppercase_like_html_dom() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('note').tagName"),
        "\"P\""
    );
}

#[test]
fn query_selector_by_id() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.querySelector('#note').textContent"),
        "\"child\""
    );
}

#[test]
fn query_selector_by_class() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.querySelector('.active').tagName"),
        "\"DIV\""
    );
}

#[test]
fn query_selector_by_type() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.querySelector('p').id"), "\"note\"");
}

#[test]
fn query_selector_returns_null_without_match() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.querySelector('.missing')"), "null");
}

#[test]
fn query_selector_rejects_invalid_selector() {
    let mut rt = fixture();
    let err = rt.eval("document.querySelector('>>>')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("invalid selector"));
}

#[test]
fn document_body_returns_body_element() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.body.tagName"), "\"BODY\"");
}

#[test]
fn empty_document_body_is_null() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "document.body"), "null");
}

#[test]
fn document_title_getter_reads_title_text() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.title"), "\"Old title\"");
}

#[test]
fn document_title_setter_updates_serialized_dom() {
    let mut rt = fixture();
    eval(&mut rt, "document.title = 'New title'");
    assert_eq!(debug(&mut rt, "document.title"), "\"New title\"");
    assert!(rt.serialized_document().contains("New title"));
    assert!(!rt.serialized_document().contains("Old title"));
}

#[test]
fn document_title_setter_creates_title_when_absent() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "document.title"), "\"\"");
    eval(&mut rt, "document.title = 'Created'");
    assert_eq!(debug(&mut rt, "document.title"), "\"Created\"");
    assert!(rt.serialized_document().contains("<title>Created</title>"));
}

// ---------------------------------------------------------------------------
// Element text and attributes
// ---------------------------------------------------------------------------

#[test]
fn text_content_getter_reads_descendant_text() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').textContent"),
        "\"hellochild\""
    );
}

#[test]
fn js_text_content_change_is_reflected_in_serialized_dom() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').textContent = 'replaced'",
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').textContent"),
        "\"replaced\""
    );
    let serialized = rt.serialized_document();
    assert!(serialized.contains("replaced"));
    assert!(!serialized.contains(">hello<"));
    assert!(!serialized.contains(">child<"));
}

#[test]
fn text_content_setter_accepts_non_string_values() {
    let mut rt = fixture();
    eval(&mut rt, "document.getElementById('main').textContent = 123");
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').textContent"),
        "\"123\""
    );
}

#[test]
fn text_content_setter_with_empty_string_clears_children() {
    let mut rt = fixture();
    eval(&mut rt, "document.getElementById('main').textContent = ''");
    let id = by_id(&rt, "main");
    assert_eq!(rt.document().child_count(id), 0);
}

#[test]
fn set_attribute_creates_and_overwrites_attributes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').setAttribute('data-x', 'one')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('data-x')"
        ),
        "\"one\""
    );
    eval(
        &mut rt,
        "document.getElementById('main').setAttribute('DATA-X', 'two')",
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('data-x')"
        ),
        "\"two\""
    );
    assert!(rt.serialized_document().contains("data-x=\"two\""));
}

#[test]
fn get_attribute_returns_null_for_missing_attribute() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('main').getAttribute('nope')"
        ),
        "null"
    );
}

#[test]
fn set_attribute_rejects_invalid_attribute_name() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').setAttribute('bad name', 'x')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn id_and_class_name_accessors_round_trip() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').id"),
        "\"main\""
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('main').className"),
        "\"card active\""
    );
    eval(
        &mut rt,
        "document.getElementById('main').id = 'renamed'; document.getElementById('main')",
    );
    assert_eq!(
        debug(&mut rt, "document.querySelector('#renamed').className"),
        "\"card active\""
    );
    eval(
        &mut rt,
        "document.querySelector('#renamed').className = 'single'",
    );
    assert_eq!(
        debug(&mut rt, "document.querySelector('#renamed').className"),
        "\"single\""
    );
}

#[test]
fn host_method_with_wrong_this_throws_type_error() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').getAttribute.call(null, 'id')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn reading_property_of_null_element_throws() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('missing').tagName")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn query_selector_finds_js_updated_attribute() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').setAttribute('class', 'updated')",
    );
    assert_eq!(
        debug(&mut rt, "document.querySelector('.updated').id"),
        "\"main\""
    );
    assert_eq!(debug(&mut rt, "document.querySelector('.card')"), "null");
}

// ---------------------------------------------------------------------------
// console
// ---------------------------------------------------------------------------

#[test]
fn console_log_is_captured_into_rust() {
    let mut rt = Runtime::new();
    eval(&mut rt, "console.log('hello'); console.log('world')");
    assert_eq!(rt.console(), vec!["hello".to_string(), "world".to_string()]);
}

#[test]
fn console_log_joins_multiple_arguments_with_spaces() {
    let mut rt = Runtime::new();
    eval(&mut rt, "console.log('a', 2, true, null)");
    assert_eq!(rt.console(), vec!["a 2 true null".to_string()]);
}

#[test]
fn console_log_with_no_arguments_captures_empty_line() {
    let mut rt = Runtime::new();
    eval(&mut rt, "console.log()");
    assert_eq!(rt.console(), vec![String::new()]);
}

#[test]
fn console_aliases_are_captured_too() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "console.info('i'); console.warn('w'); console.error('e')",
    );
    assert_eq!(
        rt.console(),
        vec!["i".to_string(), "w".to_string(), "e".to_string()]
    );
}

#[test]
fn take_console_drains_captured_lines() {
    let mut rt = Runtime::new();
    eval(&mut rt, "console.log('one'); console.log('two')");
    assert_eq!(
        rt.take_console(),
        vec!["one".to_string(), "two".to_string()]
    );
    assert!(rt.console().is_empty());
}

// ---------------------------------------------------------------------------
// deterministic timers
// ---------------------------------------------------------------------------

#[test]
fn timer_does_not_fire_until_pumped() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('tick') }, 100)",
    );
    assert_eq!(rt.pending_timers(), 1);
    assert_eq!(rt.pump_timers(99), 0);
    assert!(rt.console().is_empty());
    assert_eq!(rt.pending_timers(), 1);
}

#[test]
fn timer_fires_when_pumped_at_due_time() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('tick') }, 100)",
    );
    assert_eq!(rt.pump_timers(100), 1);
    assert_eq!(rt.console(), vec!["tick".to_string()]);
    assert_eq!(rt.pending_timers(), 0);
    assert_eq!(rt.pump_timers(1000), 0);
}

#[test]
fn timers_fire_in_due_then_insertion_order() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('late-a') }, 200); \
         setTimeout(function(){ console.log('early') }, 50); \
         setTimeout(function(){ console.log('late-b') }, 200)",
    );
    assert_eq!(rt.pump_timers(200), 3);
    assert_eq!(
        rt.console(),
        vec![
            "early".to_string(),
            "late-a".to_string(),
            "late-b".to_string()
        ]
    );
}

#[test]
fn clear_timeout_cancels_pending_timer() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "var id = setTimeout(function(){ console.log('no') }, 10); clearTimeout(id); \
         console.log('cancelled')",
    );
    assert_eq!(rt.pending_timers(), 0);
    assert_eq!(rt.pump_timers(1000), 0);
    assert_eq!(rt.console(), vec!["cancelled".to_string()]);
}

#[test]
fn timer_callback_can_mutate_dom() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "setTimeout(function(){ document.getElementById('main').textContent = 'fired' }, 10)",
    );
    assert_eq!(rt.pump_timers(10), 1);
    assert!(rt.serialized_document().contains("fired"));
}

#[test]
fn timer_callback_can_schedule_another_timer_relative_to_injected_time() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('a'); setTimeout(function(){ console.log('b') }, 50) }, 10)",
    );
    assert_eq!(rt.pump_timers(10), 1);
    assert_eq!(rt.now_ms(), 10.0);
    assert_eq!(rt.pending_timers(), 1);
    assert_eq!(rt.pump_timers(59), 0);
    assert_eq!(rt.pump_timers(60), 1);
    assert_eq!(rt.console(), vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn timer_arguments_are_forwarded() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(a, b){ console.log(a + b) }, 0, 'x', 'y')",
    );
    assert_eq!(rt.pump_timers(0), 1);
    assert_eq!(rt.console(), vec!["xy".to_string()]);
}

#[test]
fn set_timeout_requires_callable_callback() {
    let mut rt = Runtime::new();
    let err = rt.eval("setTimeout(42, 10)").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = rt.eval("setTimeout()").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert_eq!(rt.pending_timers(), 0);
}

#[test]
fn negative_and_nan_delays_are_clamped_to_zero() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "setTimeout(function(){ console.log('neg') }, -5); setTimeout(function(){ console.log('nan') }, NaN)",
    );
    assert_eq!(rt.pump_timers(0), 2);
    assert_eq!(rt.console(), vec!["neg".to_string(), "nan".to_string()]);
}

// ---------------------------------------------------------------------------
// events and window
// ---------------------------------------------------------------------------

#[test]
fn add_and_dispatch_event_invokes_js_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').addEventListener('click', function(e) { \
             console.log('clicked ' + e.type + ' ' + this.tagName) \
         })",
    );
    assert_eq!(rt.listener_count(), 1);
    let count = rt
        .dispatch_event(by_id(&rt, "main"), "click", false)
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(rt.console(), vec!["clicked click DIV".to_string()]);
}

#[test]
fn bubbling_event_reaches_parent_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.addEventListener('ping', function(){ console.log('body') }); \
         document.getElementById('note').addEventListener('ping', function(){ console.log('note') })",
    );
    let count = rt.dispatch_event(by_id(&rt, "note"), "ping", true).unwrap();
    assert_eq!(count, 2);
    assert_eq!(rt.console(), vec!["note".to_string(), "body".to_string()]);
}

#[test]
fn non_bubbling_event_does_not_reach_parent_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.body.addEventListener('ping', function(){ console.log('body') }); \
         document.getElementById('note').addEventListener('ping', function(){ console.log('note') })",
    );
    let count = rt
        .dispatch_event(by_id(&rt, "note"), "ping", false)
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(rt.console(), vec!["note".to_string()]);
}

#[test]
fn listener_can_mutate_dom_during_dispatch() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').addEventListener('go', function(){ \
             this.textContent = 'from listener' \
         })",
    );
    rt.dispatch_event(by_id(&rt, "main"), "go", false).unwrap();
    assert!(rt.serialized_document().contains("from listener"));
}

#[test]
fn add_event_listener_requires_callable_callback() {
    let mut rt = fixture();
    let err = rt
        .eval("document.getElementById('main').addEventListener('click', 7)")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert_eq!(rt.listener_count(), 0);
}

#[test]
fn dispatch_event_global_from_js_invokes_listener() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('main').addEventListener('go', function(){ console.log('yes') }); \
         dispatchEvent(document.getElementById('main'), 'go')",
    );
    assert_eq!(rt.console(), vec!["yes".to_string()]);
}

#[test]
fn dispatch_event_with_null_target_throws() {
    let mut rt = Runtime::new();
    let err = rt.eval("dispatchEvent(null, 'go')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn dispatch_event_to_unknown_node_is_a_host_error() {
    let rt = Runtime::new();
    // A node id belonging to a different (fresh) document is not present in
    // this runtime's arena, so gudea-dom rejects the dispatch.
    let other = Runtime::new();
    let foreign = {
        let mut doc = other.document_mut();
        let id = doc.create_element("foreign");
        doc.detach(id).unwrap();
        id
    };
    assert_eq!(foreign.index(), 1);
    let err = rt.dispatch_event(foreign, "go", false).unwrap_err();
    assert!(matches!(err, gudea_webapi::WebApiError::Dispatch(_)));
}

#[test]
fn window_aliases_host_globals() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "window.document === document && window.console === console"
        ),
        "true"
    );
    eval(
        &mut rt,
        "window.console.log('via window'); window.document.getElementById('main').tagName",
    );
    assert_eq!(rt.console(), vec!["via window".to_string()]);
}

#[test]
fn window_self_reference_works() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "window.window === window"), "true");
}

// ---------------------------------------------------------------------------
// error propagation across scripts
// ---------------------------------------------------------------------------

#[test]
fn eval_syntax_error_is_reported() {
    let mut rt = Runtime::new();
    let err = rt.eval("var = ;").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::SyntaxError));
}

#[test]
fn eval_runtime_error_is_reported_and_script_globals_persist() {
    let mut rt = Runtime::new();
    eval(&mut rt, "var stored = 7");
    assert_eq!(debug(&mut rt, "stored"), "7");
    let err = rt.eval("throw new Error('bad')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::Thrown(_)));
    assert_eq!(debug(&mut rt, "stored + 1"), "8");
}
