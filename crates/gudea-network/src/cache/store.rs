//! Stored responses, validators, conditional requests and 304 revalidation.
//!
//! **Status: Implemented and tested** for the documented subset. Every time
//! value is supplied by the caller; nothing here reads the wall clock.
//!
//! # Documented simplifications
//!
//! * No `Vary` handling, no partial-content (206) range merging, no disk
//!   persistence, and no sharing between users (this is a private cache).
//! * Cacheability is decided from a final-status allow-list plus
//!   `no-store`; explicit freshness is not required for storage (a stored
//!   entry without freshness is simply never served as a hit).

use super::directives::{parse_age, parse_date, CacheDirectives};
use crate::http::{reason_phrase, Headers, Method, Request, Response};
use std::collections::HashMap;
use std::time::SystemTime;

/// Statuses that this private cache may store (RFC 9111 §3 simplified:
/// heuristically cacheable final statuses, plus the explicitly cacheable
/// ones we support).
const CACHEABLE_STATUSES: &[u16] = &[200, 203, 204, 206, 300, 301, 308, 404, 405, 410, 414, 501];

/// A cache key: the request method (upper-cased for standard methods) plus
/// the request URL. Both are part of RFC 9111's primary cache key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub method: String,
    pub url: String,
}

impl CacheKey {
    /// Build a key from a parsed method and a request target.
    pub fn new(method: &Method, url: impl Into<String>) -> Self {
        CacheKey {
            method: method.as_str().to_string(),
            url: url.into(),
        }
    }
}

/// The conditional validators of a response (RFC 9110 §8.8, §8.8.2).
///
/// Values are kept verbatim (trimmed), so weak ETags (`W/"..."`), quoted
/// strings and HTTP-dates round-trip unchanged into request headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// Extract `ETag` and `Last-Modified` from a set of headers.
pub fn validators_from_headers(headers: &Headers) -> Validators {
    Validators {
        etag: non_empty(headers.get("etag")),
        last_modified: non_empty(headers.get("last-modified")),
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Build `If-None-Match` and/or `If-Modified-Since` request headers.
///
/// Both are emitted when both validators exist, which RFC 9111 permits;
/// `If-None-Match` takes precedence when a server evaluates them.
pub fn conditional_headers(validators: &Validators) -> Headers {
    let mut headers = Headers::new();
    if let Some(etag) = &validators.etag {
        headers.insert("If-None-Match", etag.clone());
    }
    if let Some(last_modified) = &validators.last_modified {
        headers.insert("If-Modified-Since", last_modified.clone());
    }
    headers
}

/// Add conditional headers to a request before revalidation.
pub fn apply_conditional_headers(request: &mut Request, validators: &Validators) {
    for (name, value) in conditional_headers(validators).iter() {
        request.headers.insert(name, value);
    }
}

/// A response stored by this private cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
    /// When the response was received (injected time).
    pub received_at: SystemTime,
    /// The `Age` header value observed at reception, in seconds.
    pub age_value: u64,
    /// `Date` header when parseable, otherwise `received_at`.
    pub date_value: SystemTime,
}

impl StoredResponse {
    /// Capture a response at an injected reception time.
    pub fn from_response(response: &Response, received_at: SystemTime) -> Self {
        StoredResponse {
            status: response.status,
            headers: response.headers.clone(),
            body: response.body.clone(),
            received_at,
            age_value: parse_age(&response.headers),
            date_value: parse_date(&response.headers).unwrap_or(received_at),
        }
    }

    /// The parsed `Cache-Control` directives of the stored response.
    pub fn directives(&self) -> CacheDirectives {
        CacheDirectives::from_headers(&self.headers)
    }

    /// The stored response's validators.
    pub fn validators(&self) -> Validators {
        validators_from_headers(&self.headers)
    }

    /// Whether this response may be stored (RFC 9111 §3 subset).
    pub fn is_cacheable(&self) -> bool {
        !self.directives().no_store && CACHEABLE_STATUSES.contains(&self.status)
    }
}

/// A strong-comparison-normalized ETag: leading `W/` (weak indicator) is
/// ignored so a 304 carrying the same opaque tag is accepted.
fn opaque_etag(etag: &str) -> &str {
    etag.strip_prefix("W/").unwrap_or(etag)
}

fn etag_conflict(stored: &StoredResponse, response: &Response) -> bool {
    match (
        stored.validators().etag.as_deref(),
        validators_from_headers(&response.headers).etag,
    ) {
        (Some(a), Some(b)) => opaque_etag(a) != opaque_etag(&b),
        _ => false,
    }
}

/// Outcome of applying a revalidation response to a stored entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevalidationResult {
    /// The response to hand to the caller. For a 304 this is a synthesized
    /// response with the stored body and merged headers.
    pub response: Response,
    /// The entry to store, or `None` to drop any existing entry.
    pub stored: Option<StoredResponse>,
}

/// Apply a revalidation response (typically to a conditional request).
///
/// * `304 Not Modified`: keep the stored body, update the stored headers with
///   the fields present in the 304 (RFC 9111 §4.3.4) and refresh timing.
/// * Any other status: it is a fresh response and replaces the entry (or
///   drops it when `no-store` / a non-cacheable status is present).
///
/// A 304 carrying a conflicting ETag is not applied: the stored body must
/// not be served for a different representation.
pub fn apply_revalidation(
    stored: &StoredResponse,
    response: &Response,
    received_at: SystemTime,
) -> RevalidationResult {
    if response.status == 304 && !etag_conflict(stored, response) {
        let mut headers = stored.headers.clone();
        for (name, value) in response.headers.iter() {
            headers.insert(name, value);
        }
        let merged = Response {
            version: response.version,
            status: stored.status,
            reason: reason_phrase(stored.status).to_string(),
            headers,
            body: stored.body.clone(),
            trailers: Headers::new(),
        };
        let entry = StoredResponse::from_response(&merged, received_at);
        return RevalidationResult {
            response: merged,
            stored: entry.is_cacheable().then_some(entry),
        };
    }

    let entry = StoredResponse::from_response(response, received_at);
    RevalidationResult {
        response: response.clone(),
        stored: entry.is_cacheable().then_some(entry),
    }
}

/// A small in-memory private cache keyed by [`CacheKey`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HttpCache {
    entries: HashMap<CacheKey, StoredResponse>,
}

impl HttpCache {
    pub fn new() -> Self {
        HttpCache::default()
    }

    pub fn get(&self, key: &CacheKey) -> Option<&StoredResponse> {
        self.entries.get(key)
    }

    /// Store `response`; returns `false` (and removes any existing entry)
    /// when the response is not cacheable.
    pub fn insert(&mut self, key: CacheKey, response: &Response, received_at: SystemTime) -> bool {
        let entry = StoredResponse::from_response(response, received_at);
        if entry.is_cacheable() {
            self.entries.insert(key, entry);
            true
        } else {
            self.entries.remove(&key);
            false
        }
    }

    pub fn remove(&mut self, key: &CacheKey) -> Option<StoredResponse> {
        self.entries.remove(key)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Revalidate an existing entry; `None` when there is no such entry.
    /// The stored entry is updated or dropped according to the result.
    pub fn revalidate(
        &mut self,
        key: &CacheKey,
        response: &Response,
        received_at: SystemTime,
    ) -> Option<RevalidationResult> {
        let stored = self.entries.get(key)?.clone();
        let result = apply_revalidation(&stored, response, received_at);
        match &result.stored {
            Some(entry) => {
                self.entries.insert(key.clone(), entry.clone());
            }
            None => {
                self.entries.remove(key);
            }
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::freshness;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        std::time::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
        let mut r = Response::new(status, body.to_vec());
        for (name, value) in headers {
            r.headers.insert(*name, *value);
        }
        r
    }

    #[test]
    fn stored_response_captures_validators_and_timing() {
        let r = response(
            200,
            &[
                ("ETag", "\"v1\""),
                ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
                ("Age", "7"),
                ("Cache-Control", "max-age=30"),
            ],
            b"payload",
        );
        let e = StoredResponse::from_response(&r, at(1_000));
        assert_eq!(e.status, 200);
        assert_eq!(e.body, b"payload");
        assert_eq!(e.received_at, at(1_000));
        assert_eq!(e.date_value, at(1_000)); // no Date header: injected time
        assert_eq!(e.age_value, 7);
        assert_eq!(e.validators().etag.as_deref(), Some("\"v1\""));
        assert_eq!(
            e.validators().last_modified.as_deref(),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );
        assert_eq!(e.directives().max_age, Some(30));
    }

    #[test]
    fn cacheability_uses_status_allow_list_and_no_store() {
        for status in [200u16, 203, 204, 301, 404] {
            let e = StoredResponse::from_response(&response(status, &[], b""), at(0));
            assert!(e.is_cacheable(), "status {status}");
        }
        for status in [201u16, 302, 400, 500] {
            let e = StoredResponse::from_response(&response(status, &[], b""), at(0));
            assert!(!e.is_cacheable(), "status {status}");
        }
        let e = StoredResponse::from_response(
            &response(200, &[("Cache-Control", "no-store")], b""),
            at(0),
        );
        assert!(!e.is_cacheable());
    }

    #[test]
    fn conditional_headers_include_the_available_validators() {
        let both = Validators {
            etag: Some("W/\"abc\"".to_string()),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".to_string()),
        };
        let h = conditional_headers(&both);
        assert_eq!(h.get("if-none-match"), Some("W/\"abc\""));
        assert_eq!(
            h.get("if-modified-since"),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );
        let etag_only = Validators {
            etag: Some("\"x\"".to_string()),
            ..Validators::default()
        };
        let h = conditional_headers(&etag_only);
        assert_eq!(h.get("if-none-match"), Some("\"x\""));
        assert!(!h.contains("if-modified-since"));
        let lm_only = Validators {
            last_modified: Some("date".to_string()),
            ..Validators::default()
        };
        let h = conditional_headers(&lm_only);
        assert!(!h.contains("if-none-match"));
        assert_eq!(h.get("if-modified-since"), Some("date"));
        assert!(conditional_headers(&Validators::default()).is_empty());
    }

    #[test]
    fn apply_conditional_headers_replaces_stale_values() {
        let mut req = Request::new(Method::Get, "/resource", Vec::new());
        req.headers.insert("If-None-Match", "old");
        apply_conditional_headers(
            &mut req,
            &Validators {
                etag: Some("\"new\"".to_string()),
                last_modified: None,
            },
        );
        assert_eq!(req.headers.get("if-none-match"), Some("\"new\""));
        assert_eq!(req.headers.get_all("if-none-match").len(), 1);
    }

    #[test]
    fn revalidation_304_keeps_body_and_merges_headers() {
        let stored = StoredResponse::from_response(
            &response(
                200,
                &[
                    ("Cache-Control", "max-age=5"),
                    ("ETag", "\"v1\""),
                    ("X-Old", "keep"),
                ],
                b"cached body",
            ),
            at(1_000),
        );
        let not_modified = response(
            304,
            &[("Cache-Control", "max-age=50"), ("ETag", "\"v1\"")],
            b"",
        );
        let result = apply_revalidation(&stored, &not_modified, at(1_010));
        assert_eq!(result.response.status, 200);
        assert_eq!(result.response.body, b"cached body");
        assert_eq!(result.response.headers.get("x-old"), Some("keep"));
        assert_eq!(
            result.response.headers.get("cache-control"),
            Some("max-age=50")
        );
        let entry = result.stored.unwrap();
        assert_eq!(entry.body, b"cached body");
        assert_eq!(entry.received_at, at(1_010));
        assert_eq!(
            freshness::freshness_lifetime(&entry),
            Some(Duration::from_secs(50))
        );
    }

    #[test]
    fn revalidation_304_with_no_store_drops_the_entry() {
        let stored = StoredResponse::from_response(&response(200, &[], b"body"), at(0));
        let result = apply_revalidation(
            &stored,
            &response(304, &[("Cache-Control", "no-store")], b""),
            at(1),
        );
        assert_eq!(result.response.body, b"body");
        assert_eq!(result.stored, None);
    }

    #[test]
    fn revalidation_304_with_conflicting_etag_is_not_reused() {
        let stored =
            StoredResponse::from_response(&response(200, &[("ETag", "\"old\"")], b"body"), at(0));
        let result =
            apply_revalidation(&stored, &response(304, &[("ETag", "\"new\"")], b""), at(1));
        assert_eq!(result.response.status, 304);
        assert!(result.response.body.is_empty());
        assert_eq!(result.stored, None);
    }

    #[test]
    fn revalidation_weak_etag_is_strong_compared_by_opaque_value() {
        let stored = StoredResponse::from_response(
            &response(200, &[("ETag", "W/\"same\"")], b"body"),
            at(0),
        );
        let result =
            apply_revalidation(&stored, &response(304, &[("ETag", "\"same\"")], b""), at(1));
        assert_eq!(result.response.status, 200);
        assert_eq!(result.response.body, b"body");
    }

    #[test]
    fn revalidation_with_a_new_body_replaces_the_entry() {
        let stored = StoredResponse::from_response(&response(200, &[], b"old"), at(0));
        let result = apply_revalidation(
            &stored,
            &response(200, &[("Cache-Control", "max-age=9")], b"new"),
            at(5),
        );
        assert_eq!(result.response.body, b"new");
        let entry = result.stored.unwrap();
        assert_eq!(entry.body, b"new");
        assert_eq!(entry.received_at, at(5));
    }

    #[test]
    fn revalidation_with_uncacheable_response_drops_the_entry() {
        let stored = StoredResponse::from_response(&response(200, &[], b"old"), at(0));
        let result = apply_revalidation(&stored, &response(500, &[], b"error"), at(1));
        assert_eq!(result.response.status, 500);
        assert_eq!(result.stored, None);
    }

    #[test]
    fn http_cache_insert_get_remove_roundtrip() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.com/a");
        assert!(cache.is_empty());
        assert!(cache.insert(key.clone(), &response(200, &[], b"v"), at(1)));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&key).unwrap().body, b"v");
        assert_eq!(cache.remove(&key).unwrap().body, b"v");
        assert!(cache.is_empty());
        // POST keys are distinct from GET keys for the same URL.
        let post = CacheKey::new(&Method::Post, "https://example.com/a");
        assert_eq!(post.method, "POST");
        assert_ne!(post, key);
    }

    #[test]
    fn inserting_no_store_removes_an_existing_entry() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "/a");
        assert!(cache.insert(key.clone(), &response(200, &[], b"v"), at(1)));
        assert!(!cache.insert(
            key.clone(),
            &response(200, &[("Cache-Control", "no-store")], b"v"),
            at(2),
        ));
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn cache_revalidate_updates_the_stored_entry() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "/a");
        cache.insert(
            key.clone(),
            &response(
                200,
                &[("ETag", "\"v1\""), ("Cache-Control", "max-age=5")],
                b"body",
            ),
            at(1),
        );
        let conditional = conditional_headers(&cache.get(&key).unwrap().validators());
        assert_eq!(conditional.get("if-none-match"), Some("\"v1\""));
        let result = cache
            .revalidate(
                &key,
                &response(304, &[("Cache-Control", "max-age=99")], b""),
                at(20),
            )
            .unwrap();
        assert_eq!(result.response.body, b"body");
        let entry = cache.get(&key).unwrap();
        assert_eq!(entry.received_at, at(20));
        assert_eq!(
            freshness::freshness_lifetime(entry),
            Some(Duration::from_secs(99))
        );
        assert_eq!(
            freshness::lookup(Some(entry), at(30)),
            freshness::Lookup::Hit
        );
    }
}
