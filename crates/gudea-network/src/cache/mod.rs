//! RFC 9111 caching subset: an in-memory private HTTP cache.
//!
//! **Status: Implemented and tested** for the documented subset. All time
//! values are injected by callers (`SystemTime` parameters), so tests never
//! depend on the wall clock and no data is fabricated.
//!
//! # Modules
//!
//! * [`directives`] — `Cache-Control` parsing, including the shared-cache
//!   directives (`s-maxage`, `private`, `no-transform`, `must-understand`) as
//!   data, plus `Age`, `Expires`, `Date` and `Last-Modified` parsing.
//! * [`freshness`] — current-age and freshness calculation with an explicit
//!   [`freshness::CacheRole`] and opt-in [`freshness::HeuristicFreshness`],
//!   plus the [`freshness::Lookup`] decision table.
//! * [`vary`] — `Vary` field-list parsing and variant-key selection (`*`
//!   responses are never reused).
//! * [`range`] — single-range parsing and `206` synthesis by slicing a
//!   fresh, complete stored `200` (network `206`s are never stored).
//! * [`store`] — stored responses, ETag/`Last-Modified` validators,
//!   conditional request headers, 304 revalidation and [`store::HttpCache`],
//!   including `Vary` variants.
//! * [`persistence`] — the [`persistence::CacheStore`] trait with in-memory
//!   and file-backed, versioned, corruption-tolerant first-party encodings.
//!
//! # Documented simplifications
//!
//! * No range *merging* into a stored `200`: network `206` responses are
//!   never stored (and never evict a stored full response). A single-range
//!   request may instead be answered by slicing a fresh stored `200` (see
//!   [`range`]); multi-range, malformed and `If-Range` requests bypass the
//!   cache entirely. No shared-cache *sharing* (this remains a private
//!   cache by default; shared directives are opt-in data/policy).
//! * No request-side `Cache-Control`; no stale-if-error with a measured
//!   network-failure signal ([`freshness::Lookup::StaleAllowed`] only says a
//!   stale copy *may* be served).
//! * `no-cache="field"` and `private="field"` are treated as their plain
//!   forms. `must-understand` is recorded as data with documented semantics;
//!   we do not claim full compliance for arbitrary future directives.
//! * Persistence is explicit (never automatic on drop) and does not persist
//!   the cookie jar.

pub mod directives;
pub mod freshness;
pub mod persistence;
pub mod range;
pub mod store;
pub mod vary;

pub use directives::{
    delta_seconds, parse_age, parse_cache_control, parse_date, parse_expires, parse_last_modified,
    CacheDirectives,
};
pub use freshness::{
    current_age, freshness_lifetime, freshness_lifetime_with, is_fresh, is_fresh_with, lookup,
    lookup_with, CacheRole, HeuristicFreshness, Lookup,
};
pub use persistence::{
    decode, encode, CacheStore, CacheStoreError, FileCacheStore, LoadedCache, MemoryCacheStore,
    PersistedEntry, CACHE_FORMAT_MAGIC, CACHE_FORMAT_VERSION,
};
pub use range::{
    parse_content_range, parse_range, slice_stored_response, ContentRange, RangeParse, RangeSpec,
};
pub use store::{
    apply_conditional_headers, apply_revalidation, conditional_headers, validators_from_headers,
    CacheKey, HttpCache, RevalidationResult, StoredResponse, Validators, VariantEntry,
};
pub use vary::{parse_vary, VariantKey, Vary};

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
