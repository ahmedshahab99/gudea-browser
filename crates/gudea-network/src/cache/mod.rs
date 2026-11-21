//! RFC 9111 caching subset: an in-memory private HTTP cache.
//!
//! **Status: Implemented and tested** for the documented subset. All time
//! values are injected by callers (`SystemTime` parameters), so tests never
//! depend on the wall clock and no data is fabricated.
//!
//! # Modules
//!
//! * [`directives`] — `Cache-Control` (`max-age`, `no-store`, `no-cache`,
//!   `must-revalidate`), `Age`, `Expires`, `Date` parsing.
//! * [`freshness`] — current-age and freshness calculation, plus the
//!   [`freshness::Lookup`] decision table.
//! * [`store`] — stored responses, ETag/`Last-Modified` validators,
//!   conditional request headers, 304 revalidation and [`store::HttpCache`].
//!
//! # Documented simplifications
//!
//! * No heuristic freshness, `Vary`, range/206 merging, shared-cache
//!   directives (`s-maxage`, `private`, `public`), or persistence.
//! * No request-side `Cache-Control`; no stale-if-error with a measured
//!   network-failure signal ([`freshness::Lookup::StaleAllowed`] only says a
//!   stale copy *may* be served).
//! * `no-cache="field"` is treated as full `no-cache`.

pub mod directives;
pub mod freshness;
pub mod store;

pub use directives::{
    delta_seconds, parse_age, parse_cache_control, parse_date, parse_expires, CacheDirectives,
};
pub use freshness::{current_age, freshness_lifetime, is_fresh, lookup, Lookup};
pub use store::{
    apply_conditional_headers, apply_revalidation, conditional_headers, validators_from_headers,
    CacheKey, HttpCache, RevalidationResult, StoredResponse, Validators,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{Method, Response};
    use std::time::Duration;

    fn at(secs: u64) -> std::time::SystemTime {
        std::time::UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn fresh_then_stale_then_conditional_revalidation_flow() {
        let mut cache = HttpCache::new();
        let key = CacheKey::new(&Method::Get, "https://example.com/data.json");
        let mut original = Response::new(200, br#"{"ok":true}"#.to_vec());
        original
            .headers
            .insert("Cache-Control", "max-age=10, must-revalidate");
        original.headers.insert("ETag", "\"abc\"");
        original
            .headers
            .insert("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT");

        assert!(cache.insert(key.clone(), &original, at(1_000)));
        assert_eq!(lookup(cache.get(&key), at(1_005)), Lookup::Hit);

        assert_eq!(lookup(cache.get(&key), at(1_011)), Lookup::Revalidate);
        let validators = cache.get(&key).unwrap().validators();
        let mut req = crate::http::Request::new(Method::Get, "/data.json", Vec::new());
        apply_conditional_headers(&mut req, &validators);
        assert_eq!(req.headers.get("if-none-match"), Some("\"abc\""));
        assert_eq!(
            req.headers.get("if-modified-since"),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );

        let not_modified = Response::new(304, Vec::new());
        let result = cache.revalidate(&key, &not_modified, at(1_011)).unwrap();
        assert_eq!(result.response.body, br#"{"ok":true}"#);
        assert_eq!(lookup(cache.get(&key), at(1_012)), Lookup::Hit);
    }
}
