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
//! * Heuristic freshness (RFC 9111 §4.2.2) is **opt-in only**, via
//!   [`HeuristicFreshness::Enabled`]. The default never guesses: a response
//!   without `max-age` or a parseable `Expires` is stale, never guessed fresh
//!   from `Last-Modified`.
//! * Shared-cache directives are honored only when a caller opts into
//!   [`CacheRole::Shared`]; the default [`CacheRole::Private`] preserves the
//!   original private-cache behavior.
//! * The qualified form `no-cache="field"` is treated as plain `no-cache`.

use super::directives::{parse_expires, parse_last_modified, CacheDirectives};
use super::store::StoredResponse;
use std::time::{Duration, SystemTime};

/// Whether freshness is being computed for a single-user or a shared cache.
///
/// RFC 9111 gives `s-maxage` and `private` meaning only for shared caches.
/// The default ([`CacheRole::Private`]) intentionally ignores them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CacheRole {
    /// A single-user cache (the default for this crate).
    #[default]
    Private,
    /// A cache shared by multiple users (e.g. a proxy).
    Shared,
}

/// Explicit opt-in policy for RFC 9111 §4.2.2 heuristic freshness.
///
/// Guessing is never silent: callers must choose [`HeuristicFreshness::Enabled`]
/// with an explicit fraction and cap. The default is [`HeuristicFreshness::Disabled`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeuristicFreshness {
    /// Never guess freshness. Responses without explicit freshness are stale.
    Disabled,
    /// Estimate a lifetime as `percent / 100` of the time between
    /// `Last-Modified` and `Date`, capped at `cap`. Only applies when no
    /// explicit freshness (`max-age`/`s-maxage`/`Expires`) is present.
    ///
    /// `percent` is clamped to `0..=100`; `cap` bounds a pathological
    /// `Last-Modified` far in the past. All inputs come from headers or the
    /// injected entry time — the wall clock is never read.
    Enabled { percent: u32, cap: Duration },
}

impl Default for HeuristicFreshness {
    fn default() -> Self {
        HeuristicFreshness::Disabled
    }
}

/// Non-negative elapsed time between two injected absolute times.
fn elapsed_since(later: SystemTime, earlier: SystemTime) -> Duration {
    later.duration_since(earlier).unwrap_or(Duration::ZERO)
}

/// Lifetime assigned to a stored response for a private cache with heuristic
/// freshness disabled (the historical default — no guessing).
pub fn freshness_lifetime(entry: &StoredResponse) -> Option<Duration> {
    freshness_lifetime_with(entry, CacheRole::Private, HeuristicFreshness::Disabled)
}

/// Lifetime under an explicit cache role and heuristic-freshness policy.
///
/// `s-maxage` overrides `max-age` only for [`CacheRole::Shared`], and a
/// `private` response has no lifetime for a shared cache. A heuristic is
/// consulted only when there is no explicit lifetime and the caller enabled
/// one; see [`HeuristicFreshness`].
pub fn freshness_lifetime_with(
    entry: &StoredResponse,
    role: CacheRole,
    heuristic: HeuristicFreshness,
) -> Option<Duration> {
    let d = entry.directives();
    if d.no_cache {
        // RFC 9111 §5.2.2.4: must be revalidated before every reuse.
        return Some(Duration::ZERO);
    }
    if role == CacheRole::Shared && d.private {
        // RFC 9111 §5.2.2.7: a shared cache must not store/reuse it.
        return None;
    }
    let explicit = match role {
        CacheRole::Shared => d
            .s_maxage
            .map(Duration::from_secs)
            .or_else(|| d.max_age.map(Duration::from_secs))
            .or_else(|| parse_expires(&entry.headers).map(|e| elapsed_since(e, entry.date_value))),
        CacheRole::Private => d
            .max_age
            .map(Duration::from_secs)
            .or_else(|| parse_expires(&entry.headers).map(|e| elapsed_since(e, entry.date_value))),
    };
    explicit.or_else(|| heuristic_lifetime(entry, heuristic))
}

fn heuristic_lifetime(entry: &StoredResponse, heuristic: HeuristicFreshness) -> Option<Duration> {
    let (percent, cap) = match heuristic {
        HeuristicFreshness::Disabled => return None,
        HeuristicFreshness::Enabled { percent, cap } => (percent.min(100), cap),
    };
    let last_modified = parse_last_modified(&entry.headers)?;
    // `date_value` is the parsed `Date` header, or the injected reception time
    // when absent. No wall clock is read.
    let since = entry.date_value.duration_since(last_modified).ok()?;
    let fraction = since.checked_mul(percent)?.checked_div(100)?;
    Some(fraction.min(cap))
}

/// The RFC 9111 §4.2.3 current age of a stored response at `now`.
pub fn current_age(entry: &StoredResponse, now: SystemTime) -> Duration {
    let apparent_age = elapsed_since(entry.received_at, entry.date_value);
    let corrected_age = Duration::from_secs(entry.age_value);
    let corrected_initial_age = apparent_age.max(corrected_age);
    corrected_initial_age.saturating_add(elapsed_since(now, entry.received_at))
}

/// True iff the stored response is fresh at `now` (lifetime > current age),
/// using the default private/no-heuristic policy.
pub fn is_fresh(entry: &StoredResponse, now: SystemTime) -> bool {
    is_fresh_with(entry, now, CacheRole::Private, HeuristicFreshness::Disabled)
}

/// Freshness test under an explicit cache role and heuristic policy.
pub fn is_fresh_with(
    entry: &StoredResponse,
    now: SystemTime,
    role: CacheRole,
    heuristic: HeuristicFreshness,
) -> bool {
    match freshness_lifetime_with(entry, role, heuristic) {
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

/// Decide what to do with a request given an optional stored entry, using
/// the default private/no-heuristic policy.
pub fn lookup(entry: Option<&StoredResponse>, now: SystemTime) -> Lookup {
    lookup_with(entry, now, CacheRole::Private, HeuristicFreshness::Disabled)
}

/// Decide what to do with a request under an explicit cache role and
/// heuristic-freshness policy.
pub fn lookup_with(
    entry: Option<&StoredResponse>,
    now: SystemTime,
    role: CacheRole,
    heuristic: HeuristicFreshness,
) -> Lookup {
    let entry = match entry {
        Some(entry) if !entry.directives().no_store => entry,
        _ => return Lookup::Miss,
    };
    if role == CacheRole::Shared && entry.directives().private {
        return Lookup::Miss;
    }
    if is_fresh_with(entry, now, role, heuristic) {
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

    #[test]
    fn s_maxage_overrides_max_age_only_for_shared_caches() {
        let e = entry(&[("Cache-Control", "max-age=10, s-maxage=100")], 1_000);
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Private, HeuristicFreshness::Disabled),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Shared, HeuristicFreshness::Disabled),
            Some(Duration::from_secs(100))
        );
        assert_eq!(lookup(Some(&e), at(1_020)), Lookup::StaleAllowed);
        assert_eq!(
            lookup_with(
                Some(&e),
                at(1_020),
                CacheRole::Shared,
                HeuristicFreshness::Disabled
            ),
            Lookup::Hit
        );
    }

    #[test]
    fn private_response_is_a_miss_for_shared_but_not_private_caches() {
        let e = entry(&[("Cache-Control", "max-age=100, private")], 1_000);
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Shared, HeuristicFreshness::Disabled),
            None
        );
        assert_eq!(lookup(Some(&e), at(1_001)), Lookup::Hit);
        assert_eq!(
            lookup_with(
                Some(&e),
                at(1_001),
                CacheRole::Shared,
                HeuristicFreshness::Disabled
            ),
            Lookup::Miss
        );
    }

    #[test]
    fn heuristic_freshness_is_disabled_by_default_even_with_last_modified() {
        let e = entry(
            &[
                ("Date", "Wed, 21 Oct 2015 08:28:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:00:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(freshness_lifetime(&e), None);
        assert!(!is_fresh(&e, at(1_000)));
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Private, HeuristicFreshness::Disabled),
            None
        );
    }

    #[test]
    fn heuristic_freshness_when_enabled_uses_fraction_and_cap() {
        // Date - Last-Modified = 28 minutes = 1680s; 10% = 168s, cap 60s.
        let e = entry(
            &[
                ("Date", "Wed, 21 Oct 2015 08:28:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:00:00 GMT"),
            ],
            1_000,
        );
        let policy = HeuristicFreshness::Enabled {
            percent: 10,
            cap: Duration::from_secs(60),
        };
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Private, policy),
            Some(Duration::from_secs(60))
        );
        assert!(is_fresh_with(&e, at(1_050), CacheRole::Private, policy));
        assert!(!is_fresh_with(&e, at(1_070), CacheRole::Private, policy));
        let uncapped = HeuristicFreshness::Enabled {
            percent: 10,
            cap: Duration::from_secs(10_000),
        };
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Private, uncapped),
            Some(Duration::from_secs(168))
        );
    }

    #[test]
    fn heuristic_never_overrides_explicit_or_no_cache_directives() {
        let explicit = entry(
            &[
                ("Cache-Control", "max-age=5"),
                ("Date", "Wed, 21 Oct 2015 08:28:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:00:00 GMT"),
            ],
            1_000,
        );
        let policy = HeuristicFreshness::Enabled {
            percent: 50,
            cap: Duration::from_secs(600),
        };
        assert_eq!(
            freshness_lifetime_with(&explicit, CacheRole::Private, policy),
            Some(Duration::from_secs(5))
        );
        let no_cache = entry(
            &[
                ("Cache-Control", "no-cache"),
                ("Date", "Wed, 21 Oct 2015 08:28:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:00:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(
            freshness_lifetime_with(&no_cache, CacheRole::Private, policy),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn heuristic_with_missing_or_future_last_modified_is_not_guessed() {
        let policy = HeuristicFreshness::Enabled {
            percent: 10,
            cap: Duration::from_secs(600),
        };
        let none = entry(&[("Date", "Wed, 21 Oct 2015 08:28:00 GMT")], 1_000);
        assert_eq!(
            freshness_lifetime_with(&none, CacheRole::Private, policy),
            None
        );
        let future = entry(
            &[
                ("Date", "Wed, 21 Oct 2015 08:00:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:28:00 GMT"),
            ],
            1_000,
        );
        assert_eq!(
            freshness_lifetime_with(&future, CacheRole::Private, policy),
            None
        );
    }

    #[test]
    fn heuristic_percent_is_clamped_to_one_hundred() {
        let e = entry(
            &[
                ("Date", "Wed, 21 Oct 2015 08:28:00 GMT"),
                ("Last-Modified", "Wed, 21 Oct 2015 08:00:00 GMT"),
            ],
            1_000,
        );
        let policy = HeuristicFreshness::Enabled {
            percent: 500,
            cap: Duration::from_secs(100_000),
        };
        assert_eq!(
            freshness_lifetime_with(&e, CacheRole::Private, policy),
            Some(Duration::from_secs(1680))
        );
    }
}
