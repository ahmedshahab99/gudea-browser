//! Deterministic end-to-end tests for the network and Web Storage bindings.
//!
//! No test opens a socket: every fetch uses an injected `FetchSession`
//! transport. Storage tests use the in-memory `MemoryKv` backend and share
//! explicit `StorageHandle`s so persistence and origin isolation are
//! reproducible without touching the filesystem.

use std::cell::RefCell;
use std::rc::Rc;

use gudea_javascript::{JsErrorKind, Value};
use gudea_network::fetch::{FetchError, USER_AGENT};
use gudea_network::http::Response;
use gudea_webapi::{Runtime, StorageHandle, DEFAULT_DOCUMENT_URL};

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn js_string(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src)
        .to_js_string()
        .unwrap_or_else(|e| panic!("to_js_string failed: {e}"))
}

fn ok(status: u16, body: &str) -> Response {
    Response::new(status, body.as_bytes().to_vec())
}

// ---------------------------------------------------------------------------
// fetchText / fetchStatus (injected transport, no sockets)
// ---------------------------------------------------------------------------

#[test]
fn fetch_text_returns_injected_body() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(200, "hello from transport")));
    assert_eq!(
        js_string(&mut rt, "fetchText('http://site.test/page')"),
        "hello from transport"
    );
}

#[test]
fn fetch_status_returns_injected_status() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(201, "created")));
    assert_eq!(
        debug(&mut rt, "fetchStatus('http://site.test/page')"),
        "201"
    );
}

#[test]
fn fetch_status_returns_404_without_throwing() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(404, "missing")));
    assert_eq!(
        debug(&mut rt, "fetchStatus('http://site.test/nope')"),
        "404"
    );
    assert_eq!(
        js_string(&mut rt, "fetchText('http://site.test/nope')"),
        "missing"
    );
}

#[test]
fn fetch_request_uses_real_http_request_target_and_user_agent() {
    let seen = Rc::new(RefCell::new(String::new()));
    let seen_for_transport = seen.clone();
    let mut rt = Runtime::with_fetch_transport(move |_, request| {
        *seen_for_transport.borrow_mut() = format!(
            "{}|{}",
            request.target,
            request.headers.get("user-agent").unwrap_or("<none>")
        );
        Ok(ok(200, "ok"))
    });
    eval(&mut rt, "fetchText('http://site.test/p?q=1#frag')");
    assert_eq!(
        seen.borrow().as_str(),
        format!("/p?q=1|{USER_AGENT}").as_str()
    );
}

#[test]
fn fetch_redirect_is_followed_by_the_session() {
    let targets = Rc::new(RefCell::new(Vec::new()));
    let targets_for_transport = targets.clone();
    let mut rt = Runtime::with_fetch_transport(move |_, request| {
        let mut seen = targets_for_transport.borrow_mut();
        seen.push(request.target.clone());
        if seen.len() == 1 {
            let mut redirect = ok(302, "");
            redirect.headers.insert("Location", "/final");
            Ok(redirect)
        } else {
            Ok(ok(200, "landed"))
        }
    });
    assert_eq!(
        js_string(&mut rt, "fetchText('http://site.test/start')"),
        "landed"
    );
    assert_eq!(targets.borrow().len(), 2);
    assert_eq!(targets.borrow()[0], "/start");
    assert_eq!(targets.borrow()[1], "/final");
}

#[test]
fn fetch_session_attaches_cookie_on_a_later_request() {
    let cookies = Rc::new(RefCell::new(Vec::new()));
    let cookies_for_transport = cookies.clone();
    let mut rt = Runtime::with_fetch_transport(move |_, request| {
        cookies_for_transport
            .borrow_mut()
            .push(request.headers.get("cookie").map(str::to_string));
        let mut response = ok(200, "ok");
        if cookies_for_transport.borrow().len() == 1 {
            response
                .headers
                .append("Set-Cookie", "sid=42; Path=/; HttpOnly");
        }
        Ok(response)
    });
    eval(
        &mut rt,
        "fetchText('http://site.test/one'); fetchText('http://site.test/two')",
    );
    assert_eq!(
        cookies.borrow().clone(),
        vec![None, Some("sid=42".to_string())]
    );
}

#[test]
fn fetch_transport_error_becomes_js_type_error() {
    let mut rt = Runtime::with_fetch_transport(|_, _| {
        Err(FetchError::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "injected failure",
        )))
    });
    let err = rt.eval("fetchText('http://site.test/fail')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("injected failure"));
}

#[test]
fn fetch_text_rejects_unsupported_scheme_as_type_error() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(200, "never")));
    let err = rt.eval("fetchText('ftp://site.test/x')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("unsupported URL scheme"));
}

#[test]
fn fetch_text_rejects_malformed_url_as_type_error() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(200, "never")));
    let err = rt.eval("fetchText('not a url')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("invalid URL"));
}

#[test]
fn fetch_text_without_url_argument_throws_type_error() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(200, "never")));
    let err = rt.eval("fetchText()").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("requires an argument"));
}

#[test]
fn fetch_status_uses_the_same_error_path() {
    let mut rt = Runtime::with_fetch_transport(|_, _| {
        Err(FetchError::Http("injected HTTP failure".to_string()))
    });
    let err = rt.eval("fetchStatus('http://site.test/fail')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("injected HTTP failure"));
}

#[test]
fn fetch_text_argument_is_coerced_to_a_string() {
    let seen = Rc::new(RefCell::new(String::new()));
    let seen_for_transport = seen.clone();
    let mut rt = Runtime::with_fetch_transport(move |_, request| {
        *seen_for_transport.borrow_mut() = request.target.clone();
        Ok(ok(200, "ok"))
    });
    eval(&mut rt, "fetchText('http://site.test/number/' + 7)");
    assert_eq!(seen.borrow().as_str(), "/number/7");
}

#[test]
fn fetch_globals_are_visible_through_window() {
    let mut rt = Runtime::with_fetch_transport(|_, _| Ok(ok(200, "via window")));
    assert_eq!(debug(&mut rt, "window.fetchText === fetchText"), "true");
    assert_eq!(debug(&mut rt, "window.fetchStatus === fetchStatus"), "true");
    assert_eq!(
        js_string(&mut rt, "window.fetchText('http://site.test/x')"),
        "via window"
    );
}

#[test]
fn preconfigured_fetch_session_can_be_installed() {
    let session = gudea_network::fetch::FetchSession::new()
        .with_transport(|_, _| Ok(ok(200, "from session")));
    let mut rt = Runtime::with_fetch_session(session);
    assert_eq!(
        js_string(&mut rt, "fetchText('http://site.test/x')"),
        "from session"
    );
}

// ---------------------------------------------------------------------------
// encodeURIComponent / decodeURIComponent (first-party)
// ---------------------------------------------------------------------------

#[test]
fn encode_uri_component_preserves_unreserved_characters() {
    let mut rt = Runtime::new();
    assert_eq!(
        js_string(&mut rt, "encodeURIComponent(\"AZaz09-_.!~*'()\")"),
        "AZaz09-_.!~*'()"
    );
}

#[test]
fn encode_uri_component_escapes_reserved_ascii() {
    let mut rt = Runtime::new();
    assert_eq!(
        js_string(&mut rt, "encodeURIComponent('a b/c?d=e&f')"),
        "a%20b%2Fc%3Fd%3De%26f"
    );
}

#[test]
fn encode_uri_component_escapes_utf8_as_percent_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(js_string(&mut rt, "encodeURIComponent('é')"), "%C3%A9");
}

#[test]
fn decode_uri_component_decodes_percent_escapes() {
    let mut rt = Runtime::new();
    assert_eq!(
        js_string(&mut rt, "decodeURIComponent('a%20b%2Fc')"),
        "a b/c"
    );
}

#[test]
fn decode_uri_component_decodes_utf8_bytes() {
    let mut rt = Runtime::new();
    assert_eq!(js_string(&mut rt, "decodeURIComponent('%C3%A9')"), "é");
}

#[test]
fn encode_decode_uri_component_round_trip() {
    let mut rt = Runtime::new();
    assert_eq!(
        js_string(
            &mut rt,
            "decodeURIComponent(encodeURIComponent('a b/é?x=1'))"
        ),
        "a b/é?x=1"
    );
}

#[test]
fn decode_uri_component_rejects_truncated_escape() {
    let mut rt = Runtime::new();
    let err = rt.eval("decodeURIComponent('%2')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("URI malformed"));
}

#[test]
fn decode_uri_component_rejects_non_hex_escape() {
    let mut rt = Runtime::new();
    let err = rt.eval("decodeURIComponent('%ZZ')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn decode_uri_component_rejects_invalid_utf8() {
    let mut rt = Runtime::new();
    let err = rt.eval("decodeURIComponent('%FF')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("URI malformed"));
}

#[test]
fn uri_helpers_are_visible_through_window() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "window.encodeURIComponent === encodeURIComponent"),
        "true"
    );
    assert_eq!(
        debug(&mut rt, "window.decodeURIComponent === decodeURIComponent"),
        "true"
    );
}

// ---------------------------------------------------------------------------
// localStorage basics
// ---------------------------------------------------------------------------

#[test]
fn default_document_url_is_localhost() {
    let rt = Runtime::new();
    assert_eq!(rt.document_url(), DEFAULT_DOCUMENT_URL);
}

#[test]
fn local_storage_set_and_get_item() {
    let mut rt = Runtime::new();
    eval(&mut rt, "localStorage.setItem('name', 'gudea')");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('name')"), "gudea");
}

#[test]
fn local_storage_get_missing_key_returns_null() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "localStorage.getItem('absent')"), "null");
}

#[test]
fn local_storage_overwrites_an_existing_key() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "localStorage.setItem('k', 'one'); localStorage.setItem('k', 'two')",
    );
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "two");
    assert_eq!(debug(&mut rt, "localStorage.length"), "1");
}

#[test]
fn local_storage_length_tracks_insertions_and_removals() {
    let mut rt = Runtime::new();
    assert_eq!(debug(&mut rt, "localStorage.length"), "0");
    eval(
        &mut rt,
        "localStorage.setItem('a', '1'); localStorage.setItem('b', '2')",
    );
    assert_eq!(debug(&mut rt, "localStorage.length"), "2");
    eval(&mut rt, "localStorage.removeItem('a')");
    assert_eq!(debug(&mut rt, "localStorage.length"), "1");
}

#[test]
fn local_storage_key_returns_deterministic_ascending_order() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "localStorage.setItem('b', '2'); localStorage.setItem('a', '1'); \
         localStorage.setItem('c', '3')",
    );
    assert_eq!(js_string(&mut rt, "localStorage.key(0)"), "a");
    assert_eq!(js_string(&mut rt, "localStorage.key(1)"), "b");
    assert_eq!(js_string(&mut rt, "localStorage.key(2)"), "c");
    assert_eq!(debug(&mut rt, "localStorage.key(3)"), "null");
}

#[test]
fn local_storage_key_rejects_out_of_range_and_negative_indexes() {
    let mut rt = Runtime::new();
    eval(&mut rt, "localStorage.setItem('a', '1')");
    assert_eq!(debug(&mut rt, "localStorage.key(-1)"), "null");
    assert_eq!(debug(&mut rt, "localStorage.key(1.5)"), "null");
    assert_eq!(debug(&mut rt, "localStorage.key('x')"), "null");
}

#[test]
fn local_storage_clear_removes_every_key() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "localStorage.setItem('a', '1'); localStorage.setItem('b', '2'); localStorage.clear()",
    );
    assert_eq!(debug(&mut rt, "localStorage.length"), "0");
    assert_eq!(debug(&mut rt, "localStorage.getItem('a')"), "null");
}

#[test]
fn storage_arguments_are_coerced_to_strings() {
    let mut rt = Runtime::new();
    eval(&mut rt, "localStorage.setItem(7, 42)");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('7')"), "42");
}

#[test]
fn storage_methods_require_their_arguments() {
    let mut rt = Runtime::new();
    let err = rt.eval("localStorage.getItem()").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    let err = rt.eval("localStorage.setItem('k')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
}

#[test]
fn storage_globals_are_visible_through_window() {
    let mut rt = Runtime::new();
    assert_eq!(
        debug(&mut rt, "window.localStorage === localStorage"),
        "true"
    );
    assert_eq!(
        debug(&mut rt, "window.sessionStorage === sessionStorage"),
        "true"
    );
}

// ---------------------------------------------------------------------------
// sessionStorage basics and isolation
// ---------------------------------------------------------------------------

#[test]
fn session_storage_set_get_remove_and_clear() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "sessionStorage.setItem('s', 'v'); sessionStorage.setItem('t', 'w')",
    );
    assert_eq!(js_string(&mut rt, "sessionStorage.getItem('s')"), "v");
    assert_eq!(debug(&mut rt, "sessionStorage.length"), "2");
    eval(&mut rt, "sessionStorage.removeItem('s')");
    assert_eq!(debug(&mut rt, "sessionStorage.getItem('s')"), "null");
    eval(&mut rt, "sessionStorage.clear()");
    assert_eq!(debug(&mut rt, "sessionStorage.length"), "0");
}

#[test]
fn session_storage_key_and_length_work_like_local_storage() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "sessionStorage.setItem('b', '2'); sessionStorage.setItem('a', '1')",
    );
    assert_eq!(debug(&mut rt, "sessionStorage.length"), "2");
    assert_eq!(js_string(&mut rt, "sessionStorage.key(0)"), "a");
    assert_eq!(js_string(&mut rt, "sessionStorage.key(1)"), "b");
}

#[test]
fn session_storage_is_isolated_from_local_storage() {
    let mut rt = Runtime::new();
    eval(
        &mut rt,
        "localStorage.setItem('k', 'local'); sessionStorage.setItem('k', 'session')",
    );
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "local");
    assert_eq!(js_string(&mut rt, "sessionStorage.getItem('k')"), "session");
    eval(&mut rt, "localStorage.clear()");
    assert_eq!(js_string(&mut rt, "sessionStorage.getItem('k')"), "session");
}

#[test]
fn session_storage_is_isolated_by_origin() {
    let mut rt = Runtime::new();
    rt.set_document_url("https://one.example/");
    eval(&mut rt, "sessionStorage.setItem('k', 'one')");
    rt.set_document_url("https://two.example/");
    assert_eq!(debug(&mut rt, "sessionStorage.getItem('k')"), "null");
    rt.set_document_url("https://one.example/other-page");
    assert_eq!(js_string(&mut rt, "sessionStorage.getItem('k')"), "one");
}

// ---------------------------------------------------------------------------
// Origin scoping, persistence and quota
// ---------------------------------------------------------------------------

#[test]
fn local_storage_is_isolated_by_origin_from_js() {
    let storage = StorageHandle::new();
    let mut first = Runtime::with_storage(storage.clone());
    first.set_document_url("https://first.example/");
    eval(&mut first, "localStorage.setItem('k', 'first')");
    assert_eq!(js_string(&mut first, "localStorage.getItem('k')"), "first");

    let mut second = Runtime::with_storage(storage.clone());
    second.set_document_url("https://second.example/");
    assert_eq!(debug(&mut second, "localStorage.getItem('k')"), "null");
    assert_eq!(debug(&mut second, "localStorage.length"), "0");

    second.set_document_url("https://first.example/other");
    assert_eq!(js_string(&mut second, "localStorage.getItem('k')"), "first");
}

#[test]
fn local_storage_origin_canonicalization_shares_a_compartment() {
    let mut rt = Runtime::new();
    rt.set_document_url("HTTPS://Example.COM.:443/a");
    eval(&mut rt, "localStorage.setItem('k', 'canonical')");
    rt.set_document_url("https://example.com/b");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "canonical");
}

#[test]
fn different_port_and_scheme_get_different_storage_compartments() {
    let mut rt = Runtime::new();
    rt.set_document_url("https://site.example/");
    eval(&mut rt, "localStorage.setItem('k', 'https-443')");
    rt.set_document_url("https://site.example:8443/");
    assert_eq!(debug(&mut rt, "localStorage.getItem('k')"), "null");
    rt.set_document_url("http://site.example/");
    assert_eq!(debug(&mut rt, "localStorage.getItem('k')"), "null");
    rt.set_document_url("https://site.example/again");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "https-443");
}

#[test]
fn malformed_document_url_falls_back_to_default_origin() {
    let mut rt = Runtime::new();
    eval(&mut rt, "localStorage.setItem('k', 'default')");
    rt.set_document_url("about:blank");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "default");
}

#[test]
fn local_storage_persists_across_runtime_instances() {
    let storage = StorageHandle::new();
    let mut writer = Runtime::with_storage(storage.clone());
    eval(
        &mut writer,
        "localStorage.setItem('persisted', 'yes'); localStorage.setItem('second', '2')",
    );
    drop(writer);

    let mut reader = Runtime::with_storage(storage);
    assert_eq!(
        js_string(&mut reader, "localStorage.getItem('persisted')"),
        "yes"
    );
    assert_eq!(debug(&mut reader, "localStorage.length"), "2");
    assert_eq!(js_string(&mut reader, "localStorage.key(0)"), "persisted");
}

#[test]
fn clear_in_one_origin_does_not_clear_another() {
    let mut rt = Runtime::new();
    rt.set_document_url("https://a.example/");
    eval(&mut rt, "localStorage.setItem('k', 'a')");
    rt.set_document_url("https://b.example/");
    eval(
        &mut rt,
        "localStorage.setItem('k', 'b'); localStorage.clear()",
    );
    rt.set_document_url("https://a.example/");
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "a");
}

#[test]
fn local_storage_quota_error_is_a_js_type_error() {
    let storage = StorageHandle::with_quota(8);
    let mut rt = Runtime::with_storage(storage);
    let err = rt
        .eval("localStorage.setItem('k', '0123456789')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("quota exceeded"));
}

#[test]
fn session_storage_quota_error_is_a_js_type_error() {
    let storage = StorageHandle::with_quota(8);
    let mut rt = Runtime::with_storage(storage);
    let err = rt
        .eval("sessionStorage.setItem('k', '0123456789')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("quota exceeded"));
}

#[test]
fn quota_error_leaves_existing_value_unchanged() {
    let storage = StorageHandle::with_quota(6);
    let mut rt = Runtime::with_storage(storage);
    eval(&mut rt, "localStorage.setItem('k', '12345')");
    let err = rt
        .eval("localStorage.setItem('k', '123456789')")
        .unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "12345");
}

#[test]
fn lowered_quota_is_enforced_without_evicting_existing_data() {
    let storage = StorageHandle::with_quota(100);
    let mut rt = Runtime::with_storage(storage.clone());
    eval(&mut rt, "localStorage.setItem('k', '12345')");
    storage.set_quota(6);
    assert_eq!(js_string(&mut rt, "localStorage.getItem('k')"), "12345");
    let err = rt.eval("localStorage.setItem('j', 'x')").unwrap_err();
    assert!(matches!(err.kind, JsErrorKind::TypeError));
    assert!(err.message.contains("quota exceeded"));
}

#[test]
fn storage_handle_quota_is_readable_from_rust() {
    let storage = StorageHandle::with_quota(32);
    assert_eq!(storage.quota(), 32);
    storage.set_quota(64);
    assert_eq!(storage.quota(), 64);
}
