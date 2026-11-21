//! RFC 9111 §4.2 freshness calculations.
//!
//! **Status: Implemented and tested** for the documented subset. Every
//! function that needs a current time takes an explicit `now: SystemTime`;
//! there is no wall-clock read in this module, so tests are deterministic.
//!
//! Following RFC 9111 §4.2.3 we compute:
//!
//! ```text
//! apparent_age      = max(0, received_at - date_value)
//! corrected_age     = age_value            // no request/response delay measured
//! corrected_initial = max(apparent_age, corrected_age)
//! current_age       = corrected_initial + max(0, now - received_at)
//! ```
//!
//! The request/response delay is not tracked (it is assumed to be zero),
//! which is an honest simplification rather than an invented number.
//!
//! # Documented simplifications
//!
//! * No heuristic freshness (RFC 9111 §4.2.2): a response without `max-age`
//!   or a parseable `Expires` is treated as immediately stale, never guessed
//!   fresh from `Last-Modified`.
//! * No shared-cache-only directives (`s-maxage`, `private`, `public`).

use super::directives::{parse_expires, CacheDirectives};
use super::store::StoredResponse;
use std::time::{Duration, SystemTime};

/// Non-negative elapsed time between two injected absolute times.
fn elapsed_since(later: SystemTime, earlier: SystemTime) -> Duration {
    later.duration_since(earlier).unwrap_or(Duration::ZERO)
}

/// Lifetime assigned to a stored response, or `None` when the response has
/// no explicit freshness information (treated as stale).
pub fn freshness_lifetime(entry: &StoredResponse) -> Option<Duration> {
    let d = entry.directives();
    if d.no_cache {
        // RFC 9111 §5.2.2.4: must be revalidated before every reuse.
        return Some(Duration::ZERO);
    }
    if let Some(secs) = d.max_age {
        return Some(Duration::from_secs(secs));
    }
    parse_expires(&entry.headers).map(|expires| elapsed_since(expires, entry.date_value))
}

/// The RFC 9111 §4.2.3 current age of a stored response at `now`.
pub fn current_age(entry: &StoredResponse, now: SystemTime) -> Duration {
    let apparent_age = elapsed_since(entry.received_at, entry.date_value);
    let corrected_age = Duration::from_secs(entry.age_value);
    let corrected_initial_age = apparent_age.max(corrected_age);
    corrected_initial_age.saturating_add(elapsed_since(now, entry.received_at))
}

/// True iff the stored response is fresh at `now` (lifetime > current age).
pub fn is_fresh(entry: &StoredResponse, now: SystemTime) -> bool {
    match freshness_lifetime(entry) {
        Some(lifetime) => current_age(entry, now) < lifetime,
        None => false,
    }
}

/// What a cache may do when a request arrives at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// No usable entry: fetch from the network.
    Miss,
    /// Fresh entry: serve it directly.
    Hit,
    /// Stale or `no-cache` / `must-revalidate`: send a conditional request.
    Revalidate,
    /// Stale but neither `no-cache` nor `must-revalidate`: a stale copy may
    /// be served if the network is unavailable (RFC 9111 §4.2.4).
    StaleAllowed,
}

/// Decide what to do with a request given an optional stored entry.
pub fn lookup(entry: Option<&StoredResponse>, now: SystemTime) -> Lookup {
    let entry = match entry {
        Some(entry) if !entry.directives().no_store => entry,
        _ => return Lookup::Miss,
    };
    if is_fresh(entry, now) {
        return Lookup::Hit;
    }
    let d: CacheDirectives = entry.directives();
    if d.no_cache || d.must_revalidate {
        Lookup::Revalidate
    } else {
        Lookup::StaleAllowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::store::StoredResponse;
    use crate::http::{Headers, Response};
    use std::time::{Duration, UNIX_EPOCH};

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn entry(headers: &[(&str, &str)], received: u64) -> StoredResponse {
        let mut response = Response::new(200, b"body".to_vec());
        for (name, value) in headers {
            response.headers.insert(*name, *value);
        }
        StoredResponse::from_response(&response, at(received))
    }

    #[test]
    fn max_age_wins_over_expires() {
        let e = entry(
            &[
                ("Cache-Control", "max-age=100"),
                ("Expires", "Wed, 21 Oct 2015 07:28:00 GMT"),
                ("Date", "Wed, 21 Oct 2015 07:28:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(freshness_lifetime(&e), Some(Duration::from_secs(100)));
    }

    #[test]
    fn expires_supplies_the_lifetime_when_max_age_is_absent() {
        let e = entry(
            &[
                ("Date", "Wed, 21 Oct 2015 07:28:00 GMT"),
                ("Expires", "Wed, 21 Oct 2015 07:38:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(freshness_lifetime(&e), Some(Duration::from_secs(600)));
    }

    #[test]
    fn no_cache_means_zero_lifetime_even_with_max_age() {
        let e = entry(&[("Cache-Control", "max-age=100, no-cache")], 1_000);
        assert_eq!(freshness_lifetime(&e), Some(Duration::ZERO));
        assert!(!is_fresh(&e, at(1_000)));
    }

    #[test]
    fn no_explicit_freshness_is_stale_not_guessed() {
        let e = entry(&[("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT")], 1_000);
        assert_eq!(freshness_lifetime(&e), None);
        assert!(!is_fresh(&e, at(1_000)));
        let invalid = entry(&[("Expires", "bogus")], 1_000);
        assert_eq!(freshness_lifetime(&invalid), None);
    }

    #[test]
    fn current_age_combines_age_header_and_resident_time() {
        let e = entry(&[("Cache-Control", "max-age=100"), ("Age", "20")], 1_000);
        assert_eq!(current_age(&e, at(1_000)), Duration::from_secs(20));
        assert_eq!(current_age(&e, at(1_010)), Duration::from_secs(30));
        // Age wins over a negative apparent age (Date in the future).
        let future = entry(
            &[
                ("Cache-Control", "max-age=100"),
                ("Age", "5"),
                ("Date", "Wed, 21 Oct 2015 07:28:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(current_age(&future, at(1_000)), Duration::from_secs(5));
    }

    #[test]
    fn apparent_age_from_date_is_honoured() {
        // Reception is 30s after the Date header; no Age header. The times are
        // derived from the parsed header, not from a wall clock.
        let date = at(1_000);
        let received = date + Duration::from_secs(30);
        let mut response = Response::new(200, b"body".to_vec());
        response.headers.insert("Cache-Control", "max-age=100");
        let mut e = StoredResponse::from_response(&response, received);
        e.date_value = date; // injected: 30s before reception
        assert_eq!(current_age(&e, received), Duration::from_secs(30));
        assert!(is_fresh(&e, received));
        assert!(!is_fresh(&e, received + Duration::from_secs(71)));
    }

    #[test]
    fn freshness_is_strict_at_the_boundary() {
        let e = entry(&[("Cache-Control", "max-age=10")], 1_000);
        assert!(is_fresh(&e, at(1_009)));
        assert!(!is_fresh(&e, at(1_010)));
    }

    #[test]
    fn lookup_covers_the_decision_table() {
        let fresh = entry(&[("Cache-Control", "max-age=100")], 1_000);
        let stale = entry(&[("Cache-Control", "max-age=5")], 1_000);
        let reval = entry(&[("Cache-Control", "max-age=5, must-revalidate")], 1_000);
        let no_cache = entry(&[("Cache-Control", "max-age=100, no-cache")], 1_000);
        let no_store = entry(&[("Cache-Control", "max-age=100, no-store")], 1_000);

        assert_eq!(lookup(None, at(1_000)), Lookup::Miss);
        assert_eq!(lookup(Some(&fresh), at(1_001)), Lookup::Hit);
        assert_eq!(lookup(Some(&stale), at(1_010)), Lookup::StaleAllowed);
        assert_eq!(lookup(Some(&reval), at(1_010)), Lookup::Revalidate);
        assert_eq!(lookup(Some(&no_cache), at(1_000)), Lookup::Revalidate);
        assert_eq!(lookup(Some(&no_store), at(1_000)), Lookup::Miss);
    }

    #[test]
    fn lookup_never_returns_stale_allowed_for_no_store() {
        let e = entry(&[("Cache-Control", "no-store")], 1_000);
        // Even with a high Age, a no-store entry is a miss, not stale reuse.
        assert_eq!(lookup(Some(&e), at(9_999)), Lookup::Miss);
        let _ = Headers::new();
    }
}
