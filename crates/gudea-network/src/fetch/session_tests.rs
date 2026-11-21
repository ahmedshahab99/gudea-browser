//! Deterministic tests for [`super::FetchSession`].
//!
//! All time is injected with [`FetchSession::with_now`] / `set_now`, and all
//! network I/O goes through [`super::FetchSession::with_transport`]. No test
//! reads the clock or opens a socket.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;
use crate::cookies::date::parse_cookie_date;
use crate::https_first::HttpsFirstMode;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn resp(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
    let mut response = Response::new(status, body.to_vec());
    for (name, value) in headers {
        response.headers.insert(*name, *value);
    }
    response
}

/// Like [`resp`] but appends headers, keeping repeated names (e.g. two
/// `Set-Cookie` lines).
fn resp_multi(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
    let mut response = Response::new(status, body.to_vec());
    for (name, value) in headers {
        response.headers.append(*name, *value);
    }
    response
}

#[derive(Debug, Clone)]
struct SeenRequest {
    scheme: String,
    host: String,
    target: String,
    headers: Headers,
}

impl SeenRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }
}

type Seen = Arc<Mutex<Vec<SeenRequest>>>;

fn record(url: &ParsedUrl, request: &Request, seen: &Seen) {
    seen.lock().expect("lock seen").push(SeenRequest {
        scheme: url.scheme.clone(),
        host: url.host.clone(),
        target: url.target.clone(),
        headers: request.headers.clone(),
    });
}

/// A transport that returns each canned response in order and records every
/// request. An unexpected extra request is a typed error (so tests fail
/// rather than hang).
fn scripted(
    responses: Vec<Response>,
) -> (
    impl FnMut(&ParsedUrl, &Request) -> Result<Response, FetchError>,
    Seen,
) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut responses = responses.into_iter();
    let transport = move |url: &ParsedUrl, request: &Request| {
        record(url, request, &sink);
        responses
            .next()
            .ok_or_else(|| FetchError::Http("unexpected extra request".to_string()))
    };
    (transport, seen)
}

fn requests(seen: &Seen) -> Vec<SeenRequest> {
    seen.lock().expect("lock seen").clone()
}

fn session(mode: HttpsFirstMode, now: SystemTime) -> FetchSession {
    let mut session = FetchSession::with_mode(mode);
    session.set_now(now);
    session
}

fn connect_error() -> FetchError {
    FetchError::Io(io::Error::new(
        io::ErrorKind::ConnectionRefused,
        "test connect failure",
    ))
}

// ---------------------------------------------------------------------------
// Fresh hits (no network)
// ---------------------------------------------------------------------------

#[test]
fn fresh_max_age_hit_is_served_without_network() {
    let (transport, seen) = scripted(vec![resp(
        200,
        &[("Cache-Control", "max-age=100"), ("X-Test", "one")],
        b"fresh body",
    )]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    let first = session.fetch("http://example.test/a").expect("first fetch");
    let second = session
        .fetch("http://example.test/a")
        .expect("cached fetch");

    assert_eq!(first.body, b"fresh body");
    assert_eq!(second.body, b"fresh body");
    assert_eq!(second.status, 200);
    assert_eq!(
        requests(&seen).len(),
        1,
        "second fetch must not hit the network"
    );
}

#[test]
fn fresh_hit_preserves_headers_and_final_url() {
    let (transport, seen) = scripted(vec![resp(
        200,
        &[
            ("Cache-Control", "max-age=60"),
            ("Content-Type", "text/plain"),
        ],
        b"abc",
    )]);
    let mut session = session(HttpsFirstMode::Disabled, at(5_000)).with_transport(transport);

    let result = session.fetch("http://example.test/path?q=1").unwrap();
    assert_eq!(result.status, 200);
    assert_eq!(result.final_url, "http://example.test/path?q=1");
    assert!(result
        .headers
        .iter()
        .any(|(n, v)| n == "Content-Type" && v == "text/plain"));
    assert_eq!(requests(&seen).len(), 1);
}

// ---------------------------------------------------------------------------
// Stale revalidation and 304 merging
// ---------------------------------------------------------------------------

#[test]
fn stale_entry_sends_conditional_headers_and_merges_304() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[
                ("Cache-Control", "max-age=10, must-revalidate"),
                ("ETag", "\"v1\""),
                ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
            ],
            b"original body",
        ),
        resp(304, &[("ETag", "\"v1\"")], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session
        .fetch("http://example.test/data")
        .expect("first fetch");
    session.set_now(at(1_011));
    let merged = session
        .fetch("http://example.test/data")
        .expect("revalidated");

    assert_eq!(merged.status, 200, "304 must be merged into the stored 200");
    assert_eq!(merged.body, b"original body");
    let requests = requests(&seen);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].header("if-none-match"), Some("\"v1\""));
    assert_eq!(
        requests[1].header("if-modified-since"),
        Some("Wed, 21 Oct 2015 07:28:00 GMT")
    );
}

#[test]
fn merged_304_refreshes_freshness_and_serves_next_hit() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Cache-Control", "max-age=5"), ("ETag", "\"v1\"")],
            b"body",
        ),
        resp(304, &[("Cache-Control", "max-age=100")], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").expect("first fetch");
    session.set_now(at(1_006));
    let merged = session.fetch("http://example.test/a").expect("revalidated");
    assert_eq!(merged.body, b"body");
    session.set_now(at(1_050)); // beyond the old 5s lifetime, within the new 100s
    let hit = session.fetch("http://example.test/a").expect("fresh hit");
    assert_eq!(hit.body, b"body");
    assert_eq!(
        requests(&seen).len(),
        2,
        "no third network request expected"
    );
}

#[test]
fn revalidation_with_a_new_200_replaces_the_stored_body() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Cache-Control", "max-age=1"), ("ETag", "\"old\"")],
            b"old body",
        ),
        resp(
            200,
            &[("Cache-Control", "max-age=50"), ("ETag", "\"new\"")],
            b"new body",
        ),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").expect("first fetch");
    session.set_now(at(1_005));
    let result = session.fetch("http://example.test/a").expect("refetch");

    assert_eq!(result.body, b"new body");
    assert_eq!(requests(&seen)[1].header("if-none-match"), Some("\"old\""));
    let hit = session
        .fetch("http://example.test/a")
        .expect("new entry is fresh");
    assert_eq!(hit.body, b"new body");
}

#[test]
fn stale_without_validators_refetches_without_conditional_headers() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Cache-Control", "max-age=1")], b"first"),
        resp(200, &[("Cache-Control", "max-age=100")], b"second"),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").expect("first");
    session.set_now(at(1_010));
    let result = session.fetch("http://example.test/a").expect("second");
    assert_eq!(result.body, b"second");
    let requests = requests(&seen);
    assert!(!requests[1].headers.contains("if-none-match"));
    assert!(!requests[1].headers.contains("if-modified-since"));
}

#[test]
fn age_header_makes_an_entry_stale_so_it_is_revalidated() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[
                ("Cache-Control", "max-age=10"),
                ("Age", "9"),
                ("ETag", "\"e\""),
            ],
            b"b",
        ),
        resp(304, &[], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").expect("first");
    session.set_now(at(1_005)); // age 9 + 5 resident = 14 > 10
    session.fetch("http://example.test/a").expect("revalidated");
    assert_eq!(requests(&seen)[1].header("if-none-match"), Some("\"e\""));
}

#[test]
fn expires_based_freshness_is_served_without_network() {
    let start = parse_cookie_date("Wed, 21 Oct 2015 07:28:00 GMT").expect("parse date");
    let now = parse_cookie_date("Wed, 21 Oct 2015 07:30:00 GMT").expect("parse date");
    let (transport, seen) = scripted(vec![resp(
        200,
        &[
            ("Date", "Wed, 21 Oct 2015 07:28:00 GMT"),
            ("Expires", "Wed, 21 Oct 2015 07:38:00 GMT"),
        ],
        b"expires body",
    )]);
    let mut session = FetchSession::with_now(now).with_transport(transport);
    assert_eq!(start + Duration::from_secs(120), now);

    let first = session.fetch("http://example.test/a").expect("first");
    let second = session
        .fetch("http://example.test/a")
        .expect("fresh via Expires");
    assert_eq!(first.body, b"expires body");
    assert_eq!(second.body, b"expires body");
    assert_eq!(requests(&seen).len(), 1);
}

#[test]
fn no_store_response_bypasses_the_cache_on_every_request() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Cache-Control", "no-store")], b"one"),
        resp(200, &[("Cache-Control", "no-store")], b"two"),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"one");
    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"two");
    assert_eq!(
        requests(&seen).len(),
        2,
        "no-store must never be served from cache"
    );
    assert!(session.cache().is_empty());
}

#[test]
fn no_cache_response_is_revalidated_on_every_request() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[
                ("Cache-Control", "max-age=100, no-cache"),
                ("ETag", "\"n\""),
            ],
            b"one",
        ),
        resp(304, &[], b""),
        resp(304, &[], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"one");
    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"one");
    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"one");
    assert_eq!(requests(&seen).len(), 3);
    assert_eq!(requests(&seen)[1].header("if-none-match"), Some("\"n\""));
}

#[test]
fn no_explicit_freshness_is_always_revalidated() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("ETag", "\"x\"")], b"body"),
        resp(304, &[], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.fetch("http://example.test/a").unwrap(); // no time advance needed
    assert_eq!(requests(&seen).len(), 2);
    assert_eq!(requests(&seen)[1].header("if-none-match"), Some("\"x\""));
}

#[test]
fn conflicting_etag_on_304_is_not_merged() {
    let (transport, _) = scripted(vec![
        resp(
            200,
            &[("Cache-Control", "max-age=1"), ("ETag", "\"old\"")],
            b"old body",
        ),
        resp(304, &[("ETag", "\"new\"")], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.set_now(at(1_005));
    let result = session.fetch("http://example.test/a").unwrap();
    assert_eq!(
        result.status, 304,
        "conflicting ETag must not reuse the old body"
    );
    assert!(result.body.is_empty());
}

// ---------------------------------------------------------------------------
// Cache keys and redirects
// ---------------------------------------------------------------------------

#[test]
fn distinct_urls_and_schemes_have_distinct_cache_entries() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Cache-Control", "max-age=100")], b"a"),
        resp(200, &[("Cache-Control", "max-age=100")], b"b"),
        resp(200, &[("Cache-Control", "max-age=100")], b"c"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"a");
    assert_eq!(session.fetch("http://example.test/b").unwrap().body, b"b");
    assert_eq!(session.fetch("https://example.test/a").unwrap().body, b"c");
    assert_eq!(requests(&seen).len(), 3);
    assert_eq!(session.cache().len(), 3);
}

#[test]
fn fragment_is_not_part_of_the_cache_key() {
    let (transport, seen) = scripted(vec![resp(200, &[("Cache-Control", "max-age=99")], b"x")]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    let result = session.fetch("http://example.test/a#section").unwrap();
    assert_eq!(result.body, b"x");
    assert_eq!(requests(&seen).len(), 1);
}

#[test]
fn fresh_cached_redirect_is_followed_without_refetching_the_redirect() {
    let (transport, seen) = scripted(vec![
        resp(
            301,
            &[("Cache-Control", "max-age=100"), ("Location", "/target")],
            b"",
        ),
        resp(200, &[("Cache-Control", "max-age=100")], b"target body"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    let first = session.fetch("http://example.test/start").unwrap();
    assert_eq!(first.final_url, "http://example.test/target");
    let second = session.fetch("http://example.test/start").unwrap();
    assert_eq!(second.final_url, "http://example.test/target");
    assert_eq!(second.body, b"target body");
    // Second fetch makes only the /target request; the redirect came from cache.
    assert_eq!(requests(&seen).len(), 2);
    assert_eq!(requests(&seen)[1].target, "/target");
}

#[test]
fn redirect_limit_is_configurable_per_session() {
    let (transport, seen) = scripted(vec![
        resp(302, &[("Location", "/loop")], b""),
        resp(302, &[("Location", "/loop")], b""),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);
    session.set_redirect_limit(1);
    assert_eq!(session.redirect_limit(), 1);

    let error = session.fetch("http://example.test/loop").unwrap_err();
    assert!(matches!(error, FetchError::RedirectLimit(1)));
    // The limit is checked when following the second redirect.
    assert_eq!(requests(&seen).len(), 2);
}

// ---------------------------------------------------------------------------
// Cookie storage and attachment
// ---------------------------------------------------------------------------

#[test]
fn set_cookie_is_stored_with_domain_path_and_host_only_rules() {
    let (transport, _) = scripted(vec![resp(
        200,
        &[("Set-Cookie", "sid=abc; Path=/app; HttpOnly")],
        b"ok",
    )]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://a.example.test/app/page").unwrap();

    assert_eq!(session.cookie_jar().len(), 1);
    let cookie = session.cookie_jar().iter().next().expect("stored cookie");
    assert_eq!(cookie.name, "sid");
    assert_eq!(cookie.value, "abc");
    assert_eq!(cookie.domain, "a.example.test");
    assert!(cookie.host_only);
    assert_eq!(cookie.path, "/app");
    assert!(cookie.http_only);
    assert_eq!(cookie.creation_time, at(1_000));
}

#[test]
fn cookie_is_attached_to_subsequent_requests_in_the_session() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=abc")], b"set"),
        resp(200, &[], b"read"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"set");
    assert_eq!(
        session.fetch("http://example.test/b").unwrap().body,
        b"read"
    );

    assert!(!requests(&seen)[0].headers.contains("cookie"));
    assert_eq!(requests(&seen)[1].header("cookie"), Some("sid=abc"));
}

#[test]
fn host_only_cookie_is_not_sent_to_a_subdomain() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=host")], b"set"),
        resp(200, &[], b"sub"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://a.example.test/a").unwrap();
    session.fetch("http://sub.a.example.test/a").unwrap();
    assert_eq!(requests(&seen)[1].header("cookie"), None);
}

#[test]
fn domain_cookie_is_sent_to_a_subdomain() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Set-Cookie", "sid=shared; Domain=example.test")],
            b"set",
        ),
        resp(200, &[], b"sub"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://a.example.test/a").unwrap();
    session.fetch("http://sub.a.example.test/a").unwrap();

    let requests = requests(&seen);
    assert!(!requests[0].headers.contains("cookie"));
    assert_eq!(requests[1].header("cookie"), Some("sid=shared"));
    let cookie = session.cookie_jar().iter().next().unwrap();
    assert!(!cookie.host_only);
    assert_eq!(cookie.domain, "example.test");
}

#[test]
fn domain_cookie_rejects_a_public_suffix_domain() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=x; Domain=com")], b"set"),
        resp(200, &[], b"next"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.com/a").unwrap();
    session.fetch("http://example.com/b").unwrap();
    assert!(session.cookie_jar().is_empty());
    assert_eq!(requests(&seen)[1].header("cookie"), None);
}

#[test]
fn path_cookie_is_only_sent_under_its_path() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=p; Path=/app")], b"set"),
        resp(200, &[], b"inside"),
        resp(200, &[], b"outside"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/app/page").unwrap();
    session.fetch("http://example.test/app/other").unwrap();
    session.fetch("http://example.test/elsewhere").unwrap();

    let requests = requests(&seen);
    assert_eq!(requests[1].header("cookie"), Some("sid=p"));
    assert_eq!(requests[2].header("cookie"), None);
}

#[test]
fn default_path_is_derived_from_the_setting_request() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=d")], b"set"),
        resp(200, &[], b"deep"),
        resp(200, &[], b"root"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/dir/page").unwrap();
    session.fetch("http://example.test/dir/other").unwrap();
    session.fetch("http://example.test/root").unwrap();
    let requests = requests(&seen);
    assert_eq!(requests[1].header("cookie"), Some("sid=d"));
    assert_eq!(requests[2].header("cookie"), None);
}

#[test]
fn secure_cookie_is_not_sent_over_http_but_is_sent_over_https() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=secure; Secure")], b"set"),
        resp(200, &[], b"http"),
        resp(200, &[], b"https"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("https://example.test/a").unwrap();
    session.fetch("http://example.test/a").unwrap();
    session.fetch("https://example.test/a").unwrap();

    let requests = requests(&seen);
    assert_eq!(requests[0].scheme, "https");
    assert_eq!(requests[1].scheme, "http");
    assert_eq!(requests[1].header("cookie"), None);
    assert_eq!(requests[2].header("cookie"), Some("sid=secure"));
}

#[test]
fn expired_cookie_is_not_sent_after_the_injected_time_advances() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=short; Max-Age=1")], b"set"),
        resp(200, &[], b"before"),
        resp(200, &[], b"after"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.set_now(at(1_000));
    session.fetch("http://example.test/b").unwrap();
    session.set_now(at(1_002));
    session.fetch("http://example.test/c").unwrap();

    let requests = requests(&seen);
    assert_eq!(requests[1].header("cookie"), Some("sid=short"));
    assert_eq!(requests[2].header("cookie"), None);
}

#[test]
fn set_cookie_with_past_max_age_does_not_store_a_cookie() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "sid=gone; Max-Age=0")], b"set"),
        resp(200, &[], b"next"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.fetch("http://example.test/b").unwrap();
    assert!(session.cookie_jar().is_empty());
    assert_eq!(requests(&seen)[1].header("cookie"), None);
}

#[test]
fn cookie_on_redirect_is_sent_to_the_redirect_target() {
    let (transport, seen) = scripted(vec![
        resp(
            302,
            &[
                ("Location", "/next"),
                ("Set-Cookie", "sid=redirect; Path=/"),
            ],
            b"",
        ),
        resp(200, &[], b"done"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    let result = session.fetch("http://example.test/start").unwrap();
    assert_eq!(result.final_url, "http://example.test/next");
    assert_eq!(result.body, b"done");
    let requests = requests(&seen);
    assert_eq!(requests.len(), 2);
    assert!(!requests[0].headers.contains("cookie"));
    assert_eq!(requests[1].header("cookie"), Some("sid=redirect"));
}

#[test]
fn cookie_survives_a_cross_host_redirect_only_for_its_domain() {
    let (transport, seen) = scripted(vec![
        resp(
            302,
            &[
                ("Location", "http://other.test/next"),
                ("Set-Cookie", "sid=only-first; Path=/"),
            ],
            b"",
        ),
        resp(200, &[], b"done"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://first.test/start").unwrap();
    assert_eq!(requests(&seen)[1].host, "other.test");
    assert_eq!(requests(&seen)[1].header("cookie"), None);
    assert_eq!(session.cookie_jar().len(), 1);
}

#[test]
fn cookies_persist_across_multiple_requests_in_one_session() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "a=1; Path=/")], b"one"),
        resp(200, &[("Set-Cookie", "b=2; Path=/")], b"two"),
        resp(200, &[], b"three"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/1").unwrap();
    session.fetch("http://example.test/2").unwrap();
    session.fetch("http://example.test/3").unwrap();
    assert_eq!(session.cookie_jar().len(), 2);

    let requests = requests(&seen);
    assert_eq!(requests[1].header("cookie"), Some("a=1"));
    assert_eq!(requests[2].header("cookie"), Some("a=1; b=2"));
}

#[test]
fn new_session_does_not_share_cookies_or_cache() {
    let (transport, _) = scripted(vec![resp(200, &[("Set-Cookie", "a=1")], b"one")]);
    let mut first = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);
    first.fetch("http://example.test/a").unwrap();
    assert_eq!(first.cookie_jar().len(), 1);
    assert_eq!(first.cache().len(), 1);

    let (transport2, seen2) = scripted(vec![resp(200, &[], b"two")]);
    let mut second = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport2);
    second.fetch("http://example.test/a").unwrap();
    assert!(second.cookie_jar().is_empty());
    assert_eq!(
        second.cache().len(),
        1,
        "the second session caches its own response"
    );
    assert_eq!(
        second
            .cache()
            .get(&CacheKey::new(&Method::Get, "http://example.test/a"))
            .unwrap()
            .body,
        b"two"
    );
    assert_eq!(requests(&seen2)[0].header("cookie"), None);
}

#[test]
fn multiple_set_cookie_headers_are_all_stored_and_ordered_by_path() {
    let (transport, seen) = scripted(vec![
        resp_multi(
            200,
            &[
                ("Set-Cookie", "short=s; Path=/deep"),
                ("Set-Cookie", "long=l; Path=/"),
            ],
            b"set",
        ),
        resp(200, &[], b"read"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/deep/page").unwrap();
    session.fetch("http://example.test/deep/page").unwrap();
    assert_eq!(session.cookie_jar().len(), 2);
    assert_eq!(
        requests(&seen)[1].header("cookie"),
        Some("short=s; long=l"),
        "longer path must be sent first (RFC 6265 §5.4)"
    );
}

#[test]
fn invalid_set_cookie_is_ignored_without_failing_the_fetch() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "no-equals-sign")], b"set"),
        resp(200, &[], b"next"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    assert_eq!(session.fetch("http://example.test/a").unwrap().body, b"set");
    session.fetch("http://example.test/b").unwrap();
    assert!(session.cookie_jar().is_empty());
    assert_eq!(requests(&seen)[1].header("cookie"), None);
}

#[test]
fn secure_prefix_cookie_is_rejected_over_an_insecure_context() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Set-Cookie", "__Secure-sid=1")], b"set"),
        resp(200, &[], b"next"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.fetch("http://example.test/b").unwrap();
    assert!(session.cookie_jar().is_empty());
    assert_eq!(requests(&seen)[1].header("cookie"), None);
}

#[test]
fn host_prefix_cookie_is_accepted_over_https_with_path_root() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Set-Cookie", "__Host-sid=1; Secure; Path=/")],
            b"set",
        ),
        resp(200, &[], b"next"),
    ]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    session.fetch("https://example.test/a").unwrap();
    session.fetch("https://example.test/b").unwrap();
    assert_eq!(session.cookie_jar().len(), 1);
    assert_eq!(requests(&seen)[1].header("cookie"), Some("__Host-sid=1"));
}

// ---------------------------------------------------------------------------
// HTTPS-first interaction
// ---------------------------------------------------------------------------

#[test]
fn remote_http_url_is_upgraded_before_the_request() {
    let (transport, seen) = scripted(vec![resp(200, &[], b"upgraded")]);
    let mut session = session(HttpsFirstMode::Optional, at(1_000)).with_transport(transport);

    let result = session.fetch("http://example.test/a").unwrap();
    assert_eq!(result.final_url, "https://example.test/a");
    assert_eq!(requests(&seen)[0].scheme, "https");
}

#[test]
fn connect_failure_falls_back_to_http_and_retries() {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut attempts = 0;
    let transport = move |url: &ParsedUrl, request: &Request| {
        record(url, request, &sink);
        attempts += 1;
        if attempts == 1 {
            Err(connect_error())
        } else {
            Ok(resp(200, &[], b"fallback"))
        }
    };
    let mut session = session(HttpsFirstMode::Optional, at(1_000)).with_transport(transport);

    let result = session.fetch("http://example.test/a").unwrap();
    assert_eq!(result.body, b"fallback");
    assert_eq!(result.final_url, "http://example.test/a");
    let requests = requests(&seen);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].scheme, "https");
    assert_eq!(requests[1].scheme, "http");
}

#[test]
fn always_mode_fails_closed_on_connect_failure() {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let transport = move |url: &ParsedUrl, request: &Request| {
        record(url, request, &sink);
        Err(connect_error())
    };
    let mut session = session(HttpsFirstMode::Always, at(1_000)).with_transport(transport);

    let error = session.fetch("http://example.test/a").unwrap_err();
    assert!(
        is_connect_failure(&error),
        "the https connect error is surfaced"
    );
    let requests = requests(&seen);
    assert_eq!(requests.len(), 1, "Always mode must not retry over http");
    assert_eq!(requests[0].scheme, "https");
}

#[test]
fn disabled_mode_does_not_upgrade_or_fall_back() {
    let (transport, seen) = scripted(vec![resp(200, &[], b"plain")]);
    let mut session = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);

    let result = session.fetch("http://example.test/a").unwrap();
    assert_eq!(result.final_url, "http://example.test/a");
    assert_eq!(requests(&seen)[0].scheme, "http");
}

#[test]
fn loopback_urls_are_not_upgraded_even_in_always_mode() {
    let (transport, seen) = scripted(vec![resp(200, &[], b"local")]);
    let mut session = session(HttpsFirstMode::Always, at(1_000)).with_transport(transport);

    session.fetch("http://127.0.0.1:8080/a").unwrap();
    assert_eq!(requests(&seen)[0].scheme, "http");
}

#[test]
fn fallback_uses_a_distinct_cache_key_from_the_upgraded_url() {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut attempts = 0;
    let transport = move |url: &ParsedUrl, request: &Request| {
        record(url, request, &sink);
        attempts += 1;
        if attempts == 1 {
            Err(connect_error())
        } else {
            Ok(resp(200, &[("Cache-Control", "max-age=100")], b"cached"))
        }
    };
    let mut session = session(HttpsFirstMode::Optional, at(1_000)).with_transport(transport);

    assert_eq!(
        session.fetch("http://example.test/a").unwrap().body,
        b"cached"
    );
    // Second fetch: the https attempt fails again, but the http hit is cached.
    assert_eq!(
        session.fetch("http://example.test/a").unwrap().body,
        b"cached"
    );
    let requests = requests(&seen);
    assert_eq!(
        requests.len(),
        3,
        "only one new https failure on the second fetch"
    );
    assert_eq!(requests[0].scheme, "https");
    assert_eq!(requests[1].scheme, "http");
    assert_eq!(requests[2].scheme, "https");
}

#[test]
fn secure_cookie_set_on_upgraded_https_is_not_sent_on_http_fallback() {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut attempt = 0;
    let transport = move |url: &ParsedUrl, request: &Request| {
        record(url, request, &sink);
        attempt += 1;
        match attempt {
            1 => Ok(resp(200, &[("Set-Cookie", "sid=secure; Secure")], b"set")),
            2 => Err(connect_error()), // https /b fails to connect
            _ => Ok(resp(200, &[], b"http fallback")),
        }
    };
    let mut session = session(HttpsFirstMode::Optional, at(1_000)).with_transport(transport);

    // First fetch upgrades to https and stores a Secure cookie.
    session.fetch("http://example.test/a").unwrap();
    // Different path forces a fresh https attempt that falls back to http.
    session.fetch("http://example.test/b").unwrap();

    let requests = requests(&seen);
    assert_eq!(requests[0].scheme, "https");
    assert_eq!(requests[1].scheme, "https");
    assert_eq!(requests[2].scheme, "http");
    assert_eq!(
        requests[2].header("cookie"),
        None,
        "Secure cookie must not leak to http"
    );
}

#[test]
fn conditional_headers_are_sent_after_https_upgrade_and_revalidation() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Cache-Control", "max-age=1"), ("ETag", "\"u\"")],
            b"body",
        ),
        resp(304, &[], b""),
    ]);
    let mut session = session(HttpsFirstMode::Optional, at(1_000)).with_transport(transport);

    session.fetch("http://example.test/a").unwrap();
    session.set_now(at(1_005));
    session.fetch("http://example.test/a").unwrap();

    let requests = requests(&seen);
    assert_eq!(requests[0].scheme, "https");
    assert_eq!(requests[1].scheme, "https");
    assert_eq!(requests[1].header("if-none-match"), Some("\"u\""));
}

#[test]
fn free_function_wrapper_uses_a_fresh_session() {
    let (transport, seen) = scripted(vec![resp(200, &[("Set-Cookie", "a=1")], b"one")]);
    let mut first = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport);
    fetch_url_in_session(&mut first, "http://example.test/a").unwrap();
    assert_eq!(first.cookie_jar().len(), 1);

    let (transport2, seen2) = scripted(vec![resp(200, &[], b"two")]);
    let mut session2 = session(HttpsFirstMode::Disabled, at(1_000)).with_transport(transport2);
    fetch_url_in_session(&mut session2, "http://example.test/a").unwrap();
    assert!(session2.cookie_jar().is_empty());
    assert_eq!(requests(&seen2)[0].header("cookie"), None);
    assert_eq!(requests(&seen).len(), 1);
}

#[test]
fn session_clock_is_injectable_and_reports_its_time() {
    let mut session = FetchSession::with_now(at(42));
    assert_eq!(session.now(), at(42));
    session.set_now(at(99));
    assert_eq!(session.now(), at(99));
    assert_eq!(
        session.now().duration_since(UNIX_EPOCH).unwrap(),
        Duration::from_secs(99)
    );
}
