//! Stored responses, validators, conditional requests and 304 revalidation.
//!
//! **Status: Implemented and tested** for the documented subset. Every time
//! value is supplied by the caller; nothing here reads the wall clock.
//!
//! # Documented simplifications
//!
//! * `Vary` variants are supported through [`HttpCache::insert_variant`] and
//!   [`HttpCache::get_variant`] (see [`crate::cache::vary`]); `Vary: *` is
//!   stored but never reused. Partial-content (`206`) responses are **never
//!   stored** and never evict or replace a stored full response: their body
//!   is only part of a representation, the cache key carries no `Range`, and
//!   range merging is not implemented — storing one would poison later full
//!   `GET` hits. No sharing between users (this is a private cache).
//!   Persistence lives in [`crate::cache::persistence`].
//! * Cacheability is decided from a final-status allow-list plus
//!   `no-store`; explicit freshness is not required for storage (a stored
//!   entry without freshness is simply never served as a hit).

use super::directives::{parse_age, parse_date, CacheDirectives};
use super::persistence::PersistedEntry;
use super::vary::{parse_vary, VariantKey, Vary};
use crate::http::{reason_phrase, Headers, Method, Request, Response};
use std::collections::HashMap;
use std::time::SystemTime;

/// Statuses that this private cache may store (RFC 9111 §3 simplified:
/// heuristically cacheable final statuses, plus the explicitly cacheable
/// ones we support). `206` is deliberately absent: a partial body stored
/// under the method+URL key would be served later as if it were the full
/// representation, and this cache does no range merging.
const CACHEABLE_STATUSES: &[u16] = &[200, 203, 204, 300, 301, 308, 404, 405, 410, 414, 501];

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
    if response.status == 206 {
        // A partial response must never replace the stored full response
        // (no range merging): hand it to the caller, keep the entry intact.
        return RevalidationResult {
            response: response.clone(),
            stored: Some(stored.clone()),
        };
    }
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

/// One stored representation of a resource, together with the `Vary`
/// metadata needed to select it for a later request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantEntry {
    /// The stored response body, headers and timing.
    pub response: StoredResponse,
    /// The response's parsed `Vary` declaration.
    pub vary: Vary,
    /// Values of the `Vary`-listed request fields that produced this variant.
    pub key: VariantKey,
}

/// A small in-memory private cache keyed by [`CacheKey`].
///
/// A single key may hold several [`VariantEntry`] representations (one per
/// `Vary` combination). Legacy methods ([`HttpCache::get`],
/// [`HttpCache::insert`], [`HttpCache::revalidate`]) operate on the first
/// variant and keep the original single-representation behavior; use the
/// `*_variant` methods when `Vary` matters.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HttpCache {
    entries: HashMap<CacheKey, Vec<VariantEntry>>,
}

impl HttpCache {
    pub fn new() -> Self {
        HttpCache::default()
    }

    /// The first stored variant for `key` (legacy convenience accessor).
    pub fn get(&self, key: &CacheKey) -> Option<&StoredResponse> {
        self.entries
            .get(key)
            .and_then(|v| v.first())
            .map(|e| &e.response)
    }

    /// Select the variant of `key` usable for `request_headers`.
    ///
    /// `Vary: *` variants are skipped (never reused). `None` means a miss:
    /// the caller must fetch from the network.
    pub fn get_variant(
        &self,
        key: &CacheKey,
        request_headers: &Headers,
    ) -> Option<&StoredResponse> {
        let index = self.find_variant_index(key, request_headers)?;
        self.entries
            .get(key)?
            .get(index)
            .map(|entry| &entry.response)
    }

    /// All stored variants of `key`, in insertion order.
    pub fn variant_entries(&self, key: &CacheKey) -> &[VariantEntry] {
        self.entries.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Number of representations stored under `key` (0 for an unknown key).
    pub fn variant_count(&self, key: &CacheKey) -> usize {
        self.entries.get(key).map_or(0, Vec::len)
    }

    fn find_variant_index(&self, key: &CacheKey, request_headers: &Headers) -> Option<usize> {
        self.entries.get(key)?.iter().position(|entry| {
            entry.vary.is_reusable()
                && entry.vary.variant_key(request_headers).as_ref() == Some(&entry.key)
        })
    }

    /// Store `response` as the single (non-`Vary`) variant of `key`; returns
    /// `false` (and removes any existing variants) when not cacheable.
    pub fn insert(&mut self, key: CacheKey, response: &Response, received_at: SystemTime) -> bool {
        self.insert_variant(key, response, &Headers::new(), received_at)
    }

    /// Store `response` as a variant selected by the `Vary` fields in its
    /// headers and the values of those fields in `request_headers`.
    ///
    /// Re-storing an identical variant replaces it. A `Vary: *` response is
    /// stored for observability but can never be returned by
    /// [`HttpCache::get_variant`]. Returns `false` (and removes all variants
    /// of `key`) when the response is not cacheable — except `206`, which
    /// returns `false` while leaving any stored full response untouched.
    pub fn insert_variant(
        &mut self,
        key: CacheKey,
        response: &Response,
        request_headers: &Headers,
        received_at: SystemTime,
    ) -> bool {
        let stored = StoredResponse::from_response(response, received_at);
        if stored.status == 206 {
            // Never store a partial body, and never let one evict a stored
            // full response for the same key (206-poisoning guard).
            return false;
        }
        if !stored.is_cacheable() {
            self.entries.remove(&key);
            return false;
        }
        let vary = parse_vary(&stored.headers);
        let variant_key = match &vary {
            Vary::Any | Vary::Absent => VariantKey::default(),
            Vary::Fields(_) => match vary.variant_key(request_headers) {
                Some(key) => key,
                None => {
                    // Unreachable: Fields always yields a key. Kept explicit
                    // so the invariant is visible rather than assumed.
                    self.entries.remove(&key);
                    return false;
                }
            },
        };
        let variant = VariantEntry {
            response: stored,
            vary,
            key: variant_key,
        };
        let variants = self.entries.entry(key).or_default();
        if let Some(existing) = variants
            .iter_mut()
            .find(|entry| entry.vary == variant.vary && entry.key == variant.key)
        {
            *existing = variant;
        } else {
            variants.push(variant);
        }
        true
    }

    /// Remove every variant of `key`, returning the first response.
    pub fn remove(&mut self, key: &CacheKey) -> Option<StoredResponse> {
        self.entries
            .remove(key)
            .and_then(|variants| variants.into_iter().next().map(|entry| entry.response))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Number of distinct keys with at least one stored variant.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Revalidate the first variant of `key`; `None` when there is no entry.
    pub fn revalidate(
        &mut self,
        key: &CacheKey,
        response: &Response,
        received_at: SystemTime,
    ) -> Option<RevalidationResult> {
        self.revalidate_at(key, 0, response, received_at, None)
    }

    /// Revalidate the variant of `key` selected by `request_headers`.
    ///
    /// When a revalidation response changes the `Vary` declaration, the new
    /// key is recomputed from `request_headers` so the entry remains
    /// selectable. `None` when no matching variant exists.
    pub fn revalidate_variant(
        &mut self,
        key: &CacheKey,
        request_headers: &Headers,
        response: &Response,
        received_at: SystemTime,
    ) -> Option<RevalidationResult> {
        let index = self.find_variant_index(key, request_headers)?;
        self.revalidate_at(key, index, response, received_at, Some(request_headers))
    }

    fn revalidate_at(
        &mut self,
        key: &CacheKey,
        index: usize,
        response: &Response,
        received_at: SystemTime,
        request_headers: Option<&Headers>,
    ) -> Option<RevalidationResult> {
        let stored = self.entries.get(key)?.get(index)?.response.clone();
        let result = apply_revalidation(&stored, response, received_at);
        let variants = self.entries.get_mut(key)?;
        let drop_variant = match &result.stored {
            Some(entry) => {
                let vary = parse_vary(&entry.headers);
                let variant_key = match &vary {
                    // Stored, but `is_reusable()` is false => never selected.
                    Vary::Any => Some(VariantKey::default()),
                    Vary::Absent => Some(VariantKey::default()),
                    Vary::Fields(_) => {
                        request_headers.and_then(|headers| vary.variant_key(headers))
                    }
                };
                match variant_key {
                    Some(new_key) => {
                        let variant = &mut variants[index];
                        variant.response = entry.clone();
                        variant.vary = vary;
                        variant.key = new_key;
                        false
                    }
                    // A new Vary with fields we cannot key (legacy revalidate
                    // has no request headers): drop rather than serve a
                    // possibly wrong representation.
                    None => true,
                }
            }
            None => true,
        };
        if drop_variant {
            variants.remove(index);
            if variants.is_empty() {
                self.entries.remove(key);
            }
        }
        Some(result)
    }

    /// Flatten all variants into version-independent snapshots for
    /// [`super::persistence::CacheStore::save`]. Keys are sorted so the
    /// encoding is deterministic.
    pub fn to_persisted(&self) -> Vec<PersistedEntry> {
        let mut keys: Vec<&CacheKey> = self.entries.keys().collect();
        keys.sort_by(|a, b| a.method.cmp(&b.method).then_with(|| a.url.cmp(&b.url)));
        let mut out = Vec::new();
        for key in keys {
            for variant in &self.entries[key] {
                out.push(PersistedEntry {
                    key: key.clone(),
                    vary: variant.vary.clone(),
                    key_fields: variant.key.clone(),
                    response: variant.response.clone(),
                });
            }
        }
        out
    }

    /// Replace this cache's contents with persisted snapshots. Entries whose
    /// response is no longer cacheable are skipped defensively.
    pub fn replace_from_persisted(&mut self, entries: Vec<PersistedEntry>) {
        self.entries.clear();
        self.extend_persisted(entries);
    }

    /// Add persisted snapshots to this cache, replacing matching variants.
    pub fn extend_persisted(&mut self, entries: Vec<PersistedEntry>) {
        for persisted in entries {
            if !persisted.response.is_cacheable() {
                continue;
            }
            let variant = VariantEntry {
                response: persisted.response,
                vary: persisted.vary,
                key: persisted.key_fields,
            };
            let variants = self.entries.entry(persisted.key).or_default();
            if let Some(existing) = variants
                .iter_mut()
                .find(|entry| entry.vary == variant.vary && entry.key == variant.key)
            {
                *existing = variant;
            } else {
                variants.push(variant);
            }
        }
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

    fn hs(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::new();
        for (name, value) in pairs {
            h.append(*name, *value);
        }
        h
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
        for status in [201u16, 206, 302, 400, 500] {
            let e = StoredResponse::from_response(&response(status, &[], b"part"), at(0));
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
    fn partial_206_is_never_stored_and_preserves_the_full_entry() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/blob");
        // Empty cache: a 206 stores nothing.
        assert!(!cache.insert(
            key.clone(),
            &response(206, &[("Content-Range", "bytes 0-3/8")], b"part"),
            at(1),
        ));
        assert!(cache.get(&key).is_none());
        // Full entry present: a later 206 neither replaces nor evicts it.
        assert!(cache.insert(
            key.clone(),
            &response(200, &[("Cache-Control", "max-age=60")], b"fullbody"),
            at(2),
        ));
        assert!(!cache.insert(
            key.clone(),
            &response(206, &[("Content-Range", "bytes 0-3/8")], b"part"),
            at(3),
        ));
        let kept = cache.get(&key).expect("full entry survives a 206");
        assert_eq!(kept.status, 200);
        assert_eq!(kept.body, b"fullbody");
    }

    #[test]
    fn revalidation_with_206_keeps_the_stored_full_response() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/blob2");
        assert!(cache.insert(
            key.clone(),
            &response(200, &[("Cache-Control", "max-age=60")], b"fullbody"),
            at(1),
        ));
        let result = cache
            .revalidate(
                &key,
                &response(206, &[("Content-Range", "bytes 4-7/8")], b"body"),
                at(2),
            )
            .expect("variant exists");
        assert_eq!(result.response.status, 206);
        assert_eq!(result.response.body, b"body");
        let kept = cache
            .get(&key)
            .expect("full entry survives 206 revalidation");
        assert_eq!(kept.status, 200);
        assert_eq!(kept.body, b"fullbody");
    }

    #[test]
    fn vary_selects_the_matching_stored_variant() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/vary");
        let gzip = hs(&[("Accept-Encoding", "gzip")]);
        let identity = hs(&[("Accept-Encoding", "identity")]);
        let varied = response(
            200,
            &[("Vary", "Accept-Encoding"), ("Cache-Control", "max-age=9")],
            b"",
        );
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[("Cache-Control", "max-age=9"), ("Vary", "Accept-Encoding")],
                b"gz"
            ),
            &gzip,
            at(1)
        ));
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[("Cache-Control", "max-age=9"), ("Vary", "Accept-Encoding")],
                b"id"
            ),
            &identity,
            at(1)
        ));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.variant_count(&key), 2);
        assert_eq!(cache.get_variant(&key, &gzip).unwrap().body, b"gz");
        assert_eq!(cache.get_variant(&key, &identity).unwrap().body, b"id");
        let br = hs(&[("Accept-Encoding", "br")]);
        assert!(cache.get_variant(&key, &br).is_none());
        assert!(cache.get_variant(&key, &Headers::new()).is_none());
        let _ = varied;
    }

    #[test]
    fn vary_with_multiple_fields_selects_on_all_values() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let varied = response(
            200,
            &[
                ("Vary", "Accept-Encoding, Accept-Language"),
                ("Cache-Control", "max-age=9"),
            ],
            b"x",
        );
        let first = hs(&[("Accept-Encoding", "gzip"), ("Accept-Language", "en")]);
        let second = hs(&[("Accept-Language", "fr"), ("accept-encoding", "gzip")]);
        assert!(cache.insert_variant(key.clone(), &varied, &first, at(1)));
        assert!(cache.insert_variant(key.clone(), &varied, &second, at(1)));
        assert_eq!(cache.variant_count(&key), 2);
        assert_eq!(cache.get_variant(&key, &first).unwrap().body, b"x");
        assert_eq!(cache.get_variant(&key, &second).unwrap().body, b"x");
        let different = hs(&[("Accept-Encoding", "gzip"), ("Accept-Language", "de")]);
        assert!(cache.get_variant(&key, &different).is_none());
    }

    #[test]
    fn vary_star_is_never_reused_and_does_not_accumulate() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/star");
        let star = response(
            200,
            &[("Vary", "*"), ("Cache-Control", "max-age=99")],
            b"secret",
        );
        let request = hs(&[("Accept-Encoding", "gzip")]);
        assert!(cache.insert_variant(key.clone(), &star, &request, at(1)));
        assert!(cache.insert_variant(key.clone(), &star, &request, at(2)));
        assert_eq!(
            cache.variant_count(&key),
            1,
            "Vary:* variants replace each other"
        );
        assert!(cache.get_variant(&key, &request).is_none());
        assert!(cache.get_variant(&key, &Headers::new()).is_none());
        assert_eq!(
            freshness::lookup(cache.get_variant(&key, &request), at(1_001)),
            freshness::Lookup::Miss
        );
    }

    #[test]
    fn reinserting_an_identical_variant_replaces_it() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let request = hs(&[("Accept-Encoding", "gzip")]);
        let varied = response(
            200,
            &[("Vary", "Accept-Encoding"), ("Cache-Control", "max-age=9")],
            b"",
        );
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[("Vary", "Accept-Encoding"), ("Cache-Control", "max-age=9")],
                b"old"
            ),
            &request,
            at(1)
        ));
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[("Vary", "Accept-Encoding"), ("Cache-Control", "max-age=9")],
                b"new"
            ),
            &request,
            at(2)
        ));
        assert_eq!(cache.variant_count(&key), 1);
        assert_eq!(cache.get_variant(&key, &request).unwrap().body, b"new");
        let _ = varied;
    }

    #[test]
    fn no_store_response_removes_all_variants() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let a = hs(&[("Accept-Encoding", "gzip")]);
        let b = hs(&[("Accept-Encoding", "identity")]);
        let varied = response(200, &[("Vary", "Accept-Encoding")], b"");
        assert!(cache.insert_variant(key.clone(), &varied, &a, at(1)));
        assert!(cache.insert_variant(key.clone(), &varied, &b, at(1)));
        assert!(!cache.insert_variant(
            key.clone(),
            &response(200, &[("Cache-Control", "no-store")], b""),
            &a,
            at(2)
        ));
        assert!(cache.is_empty());
        assert!(cache.get_variant(&key, &a).is_none());
        assert!(cache.get_variant(&key, &b).is_none());
    }

    #[test]
    fn revalidate_variant_updates_only_the_selected_variant() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let gzip = hs(&[("Accept-Encoding", "gzip")]);
        let identity = hs(&[("Accept-Encoding", "identity")]);
        let varied = response(
            200,
            &[
                ("Vary", "Accept-Encoding"),
                ("Cache-Control", "max-age=1"),
                ("ETag", "\"e\""),
            ],
            b"",
        );
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[
                    ("Vary", "Accept-Encoding"),
                    ("Cache-Control", "max-age=1"),
                    ("ETag", "\"e\"")
                ],
                b"gz"
            ),
            &gzip,
            at(1)
        ));
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[
                    ("Vary", "Accept-Encoding"),
                    ("Cache-Control", "max-age=1"),
                    ("ETag", "\"e\"")
                ],
                b"id"
            ),
            &identity,
            at(1)
        ));
        let result = cache
            .revalidate_variant(
                &key,
                &gzip,
                &response(304, &[("Cache-Control", "max-age=100")], b""),
                at(3),
            )
            .unwrap();
        assert_eq!(result.response.body, b"gz");
        assert_eq!(cache.get_variant(&key, &gzip).unwrap().body, b"gz");
        assert_eq!(cache.get_variant(&key, &identity).unwrap().body, b"id");
        assert_eq!(
            freshness::lookup(cache.get_variant(&key, &gzip), at(4)),
            freshness::Lookup::Hit
        );
        assert_eq!(
            freshness::lookup(cache.get_variant(&key, &identity), at(4)),
            freshness::Lookup::StaleAllowed
        );
        let _ = varied;
    }

    #[test]
    fn revalidation_with_new_vary_fields_is_dropped_without_request_headers() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        assert!(cache.insert(key.clone(), &response(200, &[], b"body"), at(1)));
        let result = cache
            .revalidate(
                &key,
                &response(304, &[("Vary", "Accept-Encoding")], b""),
                at(2),
            )
            .unwrap();
        assert_eq!(result.response.body, b"body");
        assert!(
            cache.is_empty(),
            "cannot key a new Vary without request headers"
        );
    }

    #[test]
    fn variant_entries_exposes_parsed_vary_metadata() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let request = hs(&[("Accept-Encoding", "gzip")]);
        assert!(cache.insert_variant(
            key.clone(),
            &response(
                200,
                &[("Vary", "accept-encoding"), ("Cache-Control", "max-age=1")],
                b"x"
            ),
            &request,
            at(1)
        ));
        let entries = cache.variant_entries(&key);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].vary,
            parse_vary(&hs(&[("Vary", "Accept-Encoding")]))
        );
        assert_eq!(entries[0].key.fields()[0].1, vec!["gzip".to_string()]);
    }

    #[test]
    fn legacy_get_returns_the_first_variant() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.test/v");
        let a = hs(&[("Accept-Encoding", "gzip")]);
        let b = hs(&[("Accept-Encoding", "identity")]);
        let varied = response(200, &[("Vary", "Accept-Encoding")], b"");
        assert!(cache.insert_variant(
            key.clone(),
            &response(200, &[("Vary", "Accept-Encoding")], b"first"),
            &a,
            at(1)
        ));
        assert!(cache.insert_variant(
            key.clone(),
            &response(200, &[("Vary", "Accept-Encoding")], b"second"),
            &b,
            at(1)
        ));
        assert_eq!(cache.get(&key).unwrap().body, b"first");
        let _ = varied;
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
