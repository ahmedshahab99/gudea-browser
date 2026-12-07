//! Deterministic integration tests for `Vary` selection and optional cache
//! persistence in [`super::FetchSession`]. No sockets and no wall clock.

use std::sync::{Arc, Mutex};

use super::*;
use crate::cache::{encode, CacheKey, HttpCache, MemoryCacheStore, PersistedEntry};
use crate::https_first::HttpsFirstMode;
use std::time::{Duration, UNIX_EPOCH};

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

type Seen = Arc<Mutex<Vec<Headers>>>;

fn scripted(
    responses: Vec<Response>,
) -> (
    impl FnMut(&ParsedUrl, &Request) -> Result<Response, FetchError>,
    Seen,
) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut responses = responses.into_iter();
    let transport = move |_url: &ParsedUrl, request: &Request| {
        seen_push(&sink, request.headers.clone());
        responses
            .next()
            .ok_or_else(|| FetchError::Http("unexpected extra request".to_string()))
    };
    (transport, seen)
}

fn seen_push(seen: &Seen, headers: Headers) {
    seen.lock().expect("lock seen").push(headers);
}

fn count(seen: &Seen) -> usize {
    seen.lock().expect("lock seen").len()
}

fn no_network_session(store: Option<Box<dyn crate::cache::CacheStore>>) -> FetchSession {
    let (transport, _) = scripted(Vec::new());
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);
    if let Some(store) = store {
        session = session.with_store(store);
    }
    session
}

#[test]
fn vary_cookie_creates_distinct_variants_across_fetches() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[
                ("Cache-Control", "max-age=100"),
                ("Vary", "Cookie"),
                ("Set-Cookie", "sid=abc; Path=/"),
            ],
            b"anonymous",
        ),
        resp(
            200,
            &[("Cache-Control", "max-age=100"), ("Vary", "Cookie")],
            b"authenticated",
        ),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);

    assert_eq!(
        session.fetch("http://example.test/v").unwrap().body,
        b"anonymous"
    );
    // The cookie now makes the request select a different (missing) variant.
    assert_eq!(
        session.fetch("http://example.test/v").unwrap().body,
        b"authenticated"
    );
    // Same cookie as the second fetch: fresh hit, no third request.
    assert_eq!(
        session.fetch("http://example.test/v").unwrap().body,
        b"authenticated"
    );
    assert_eq!(count(&seen), 2);
    assert!(!seen.lock().unwrap()[0].contains("cookie"));
    assert_eq!(seen.lock().unwrap()[1].get("cookie"), Some("sid=abc"));
}

#[test]
fn vary_star_never_produces_a_session_cache_hit() {
    let (transport, seen) = scripted(vec![
        resp(
            200,
            &[("Cache-Control", "max-age=100"), ("Vary", "*")],
            b"one",
        ),
        resp(
            200,
            &[("Cache-Control", "max-age=100"), ("Vary", "*")],
            b"two",
        ),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);
    assert_eq!(
        session.fetch("http://example.test/star").unwrap().body,
        b"one"
    );
    assert_eq!(
        session.fetch("http://example.test/star").unwrap().body,
        b"two"
    );
    assert_eq!(count(&seen), 2);
}

#[test]
fn save_and_load_cache_persists_across_sessions() {
    let url = "http://example.test/persisted";
    let (transport, seen) = scripted(vec![resp(
        200,
        &[("Cache-Control", "max-age=100")],
        b"persisted body",
    )]);
    let mut first = FetchSession::with_now(at(1_000)).with_transport(transport);
    first.set_mode(HttpsFirstMode::Disabled);
    let store = MemoryCacheStore::new();
    first.set_store(Box::new(store));
    assert_eq!(first.fetch(url).unwrap().body, b"persisted body");
    assert_eq!(first.save_cache().unwrap(), 1);
    assert!(first.store().is_some());

    // Reuse the exact encoded bytes in a fresh session and restore the cache.
    let bytes = encode(&first.cache().to_persisted());
    let restored_store = MemoryCacheStore::from_bytes(bytes);
    let mut second = no_network_session(Some(Box::new(restored_store)));
    assert_eq!(second.load_cache().unwrap(), 1);
    assert_eq!(second.cache().len(), 1);
    assert_eq!(second.fetch(url).unwrap().body, b"persisted body");
    assert_eq!(count(&seen), 1, "restored session must not fetch");
}

#[test]
fn save_cache_without_a_store_is_a_noop() {
    let (transport, _) = scripted(vec![resp(200, &[("Cache-Control", "max-age=9")], b"x")]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);
    session.fetch("http://example.test/a").unwrap();
    assert!(session.store().is_none());
    assert_eq!(session.save_cache().unwrap(), 0);
    assert_eq!(session.load_cache().unwrap(), 0);
    assert_eq!(session.last_load_corrupted(), 0);
}

#[test]
fn load_cache_reports_corruption_and_skips_bad_records() {
    let mut cache = HttpCache::new();
    let key = CacheKey::new(&Method::Get, "http://example.test/good");
    cache.insert(
        key,
        &resp(200, &[("Cache-Control", "max-age=9")], b"good"),
        at(1_000),
    );
    let entries: Vec<PersistedEntry> = cache.to_persisted();
    let mut bytes = encode(&entries);
    // Damage the first token tag of the only record.
    let first_line_end = bytes.iter().position(|&b| b == b'\n').unwrap();
    let second_line_end = bytes[first_line_end + 1..]
        .iter()
        .position(|&b| b == b'\n')
        .unwrap()
        + first_line_end
        + 1;
    bytes[second_line_end + 1] = b'?';

    let store = MemoryCacheStore::from_bytes(bytes);
    let mut session = no_network_session(Some(Box::new(store)));
    assert_eq!(session.load_cache().unwrap(), 0);
    assert_eq!(session.last_load_corrupted(), 1);
    assert!(session.cache().is_empty());
}

#[test]
fn ranged_fetch_is_synthesized_from_fresh_cache_and_never_poisons_it() {
    let (transport, seen) = scripted(vec![
        resp(200, &[("Cache-Control", "max-age=100")], b"fullbody"),
        resp(416, &[], b""),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);
    let url = "http://example.test/blob";

    assert_eq!(session.fetch(url).unwrap().body, b"fullbody");
    // A single range against the fresh full entry is synthesized locally:
    // no transport call, correct slice and Content-Range.
    let ranged = session
        .fetch_with_headers(
            url,
            ResourceType::Document,
            &[("Range".to_string(), "bytes=0-3".to_string())],
        )
        .unwrap();
    assert_eq!(ranged.status, 206);
    assert_eq!(ranged.body, b"full");
    assert!(ranged
        .headers
        .iter()
        .any(|(n, v)| n.eq_ignore_ascii_case("content-range") && v == "bytes 0-3/8"));
    assert_eq!(count(&seen), 1, "synthesis must not hit the transport");
    // An unsatisfiable range falls through to the network (416), and that
    // ranged response is not stored.
    let out_of_range = session
        .fetch_with_headers(
            url,
            ResourceType::Document,
            &[("Range".to_string(), "bytes=100-200".to_string())],
        )
        .unwrap();
    assert_eq!(out_of_range.status, 416);
    assert_eq!(count(&seen), 2);
    // The full entry survived both ranged requests.
    let again = session.fetch(url).unwrap();
    assert_eq!(again.status, 200);
    assert_eq!(again.body, b"fullbody");
    assert_eq!(count(&seen), 2);
}

#[test]
fn ranged_206_on_a_miss_is_not_stored_for_a_later_plain_fetch() {
    let (transport, seen) = scripted(vec![
        resp(206, &[("Content-Range", "bytes 0-3/8")], b"part"),
        resp(200, &[("Cache-Control", "max-age=100")], b"fullbody"),
    ]);
    let mut session = FetchSession::with_now(at(1_000)).with_transport(transport);
    session.set_mode(HttpsFirstMode::Disabled);
    let url = "http://example.test/blob2";

    let ranged = session
        .fetch_with_headers(
            url,
            ResourceType::Document,
            &[("range".to_string(), "bytes=0-3".to_string())],
        )
        .unwrap();
    assert_eq!(ranged.status, 206);
    assert_eq!(ranged.body, b"part");
    assert!(session.cache().is_empty(), "206 must never enter the cache");
    // A later plain fetch misses (nothing partial was stored), fetches the
    // full body, and caches that.
    assert_eq!(session.fetch(url).unwrap().body, b"fullbody");
    assert_eq!(count(&seen), 2);
    assert_eq!(session.fetch(url).unwrap().body, b"fullbody");
    assert_eq!(count(&seen), 2, "full body should now be a cache hit");
}

#[test]
fn persistence_preserves_vary_variants_across_sessions() {
    let mut original = HttpCache::new();
    let key = CacheKey::new(&Method::Get, "http://example.test/v");
    let mut gzip = crate::http::Headers::new();
    gzip.append("Accept-Encoding", "gzip");
    let varied = resp(
        200,
        &[("Vary", "Accept-Encoding"), ("Cache-Control", "max-age=9")],
        b"gz",
    );
    assert!(original.insert_variant(key.clone(), &varied, &gzip, at(1_000)));
    let store = MemoryCacheStore::new();
    store.save(&original.to_persisted()).unwrap();

    let mut session = no_network_session(Some(Box::new(store)));
    assert_eq!(session.load_cache().unwrap(), 1);
    assert_eq!(session.cache_mut().variant_count(&key), 1);
    assert_eq!(
        session
            .cache()
            .get_variant(&key, &gzip)
            .expect("gzip variant restored")
            .body,
        b"gz"
    );
    let other = crate::http::Headers::new();
    assert!(session.cache().get_variant(&key, &other).is_none());
}
