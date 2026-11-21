//! Parsing of the RFC 9111 response headers used for freshness:
//! `Cache-Control`, `Age`, `Expires` and `Date`.
//!
//! **Status: Implemented and tested** for the documented subset.
//!
//! The subset covers the `max-age`, `no-store`, `no-cache`,
//! `must-revalidate`, `s-maxage`, `private`, `no-transform` and
//! `must-understand` cache directives. Unrecognised directives are ignored,
//! as RFC 9111 requires for extensions. `no-cache="field"` and
//! `private="field"` (the qualified forms) are treated as plain `no-cache` /
//! `private`; the more conservative behaviour is acceptable for a
//! blocker-oriented cache.
//!
//! # Shared-cache directive semantics (as data)
//!
//! These fields are *parsed and exposed as data*. [`CacheDirectives`] is the
//! single source of truth; [`crate::cache::freshness`] applies the ones that
//! change freshness when a caller opts into shared-cache mode.
//!
//! * `s-maxage=<delta-seconds>` — overrides `max-age` for **shared** caches
//!   (RFC 9111 §5.2.2.10). It is ignored by private caches.
//! * `private` — the response is intended for a single user and **must not**
//!   be stored by a shared cache (§5.2.2.7). A private cache may still store
//!   it. We do not distinguish qualified `private="field"` here.
//! * `no-transform` — an intermediary must not transform the payload
//!   (§5.2.2.5). GUDEA never transforms cached bodies, so this is recorded
//!   as data and is naturally honored. We make no claim about other
//!   intermediaries.
//! * `must-understand` — a cache that does not understand the response's
//!   cache directives must not store it (§5.2.2.3). We parse the directives
//!   listed above; a response carrying this directive is only meaningful to
//!   caches that understand *all* of its `Cache-Control` directives. We
//!   expose it as data and document the requirement rather than silently
//!   claiming full compliance (see the module non-goals).
//!
//! `Expires` and `Date` are HTTP-dates. Rust's standard library has no HTTP
//! date parser, so this module reuses the first-party RFC 6265 cookie-date
//! parser ([`crate::cookies::date::parse_cookie_date`]), whose grammar is a
//! superset of the HTTP-date shapes. No wall clock is read here: all times
//! are either parsed from headers or injected by the caller.

use crate::http::Headers;
use std::time::SystemTime;

/// The parsed `Cache-Control` subset (RFC 9111 §5.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CacheDirectives {
    /// `max-age=<delta-seconds>`; an invalid delta is ignored.
    pub max_age: Option<u64>,
    /// `no-store`: the response must not be stored at all.
    pub no_store: bool,
    /// `no-cache`: the response must be revalidated before every reuse.
    pub no_cache: bool,
    /// `must-revalidate`: once stale, a stale copy may not be served.
    pub must_revalidate: bool,
    /// `s-maxage=<delta-seconds>`: shared-cache lifetime override. An
    /// invalid delta is ignored. See the module docs for semantics.
    pub s_maxage: Option<u64>,
    /// `private`: must not be stored by a shared cache (§5.2.2.7).
    pub private: bool,
    /// `no-transform`: intermediaries must not transform the payload
    /// (§5.2.2.5). GUDEA never transforms cached bodies.
    pub no_transform: bool,
    /// `must-understand`: only caches understanding all directives may store
    /// the response (§5.2.2.3). Exposed as data; see module docs.
    pub must_understand: bool,
}

impl CacheDirectives {
    /// Collect and merge every `Cache-Control` field line of a response.
    pub fn from_headers(headers: &Headers) -> Self {
        let mut out = Self::default();
        for value in headers.get_all("cache-control") {
            out.merge(value);
        }
        out
    }

    fn merge(&mut self, value: &str) {
        for directive in split_directives(value) {
            let directive = directive.trim();
            if directive.is_empty() {
                continue;
            }
            let (name, value) = match directive.split_once('=') {
                Some((name, value)) => (name.trim(), Some(unquote(value.trim()))),
                None => (directive, None),
            };
            if name.eq_ignore_ascii_case("max-age") {
                // RFC 9111 §5.2.2.1: an invalid delta-seconds is ignored.
                if let Some(secs) = value.and_then(delta_seconds) {
                    self.max_age = Some(secs);
                }
            } else if name.eq_ignore_ascii_case("no-store") {
                self.no_store = true;
            } else if name.eq_ignore_ascii_case("no-cache") {
                self.no_cache = true;
            } else if name.eq_ignore_ascii_case("must-revalidate") {
                self.must_revalidate = true;
            } else if name.eq_ignore_ascii_case("s-maxage") {
                // RFC 9111 §5.2.2.10: an invalid delta-seconds is ignored.
                if let Some(secs) = value.and_then(delta_seconds) {
                    self.s_maxage = Some(secs);
                }
            } else if name.eq_ignore_ascii_case("private") {
                self.private = true;
            } else if name.eq_ignore_ascii_case("no-transform") {
                self.no_transform = true;
            } else if name.eq_ignore_ascii_case("must-understand") {
                self.must_understand = true;
            }
            // All other directives are reserved for future support.
        }
    }
}

/// Parse one `Cache-Control` field value.
pub fn parse_cache_control(value: &str) -> CacheDirectives {
    let mut out = CacheDirectives::default();
    out.merge(value);
    out
}

/// Split on commas that are not inside a quoted-string (RFC 9110 §5.6.4).
fn split_directives(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ',' && !quoted {
            out.push(&value[start..i]);
            start = i + 1;
        }
    }
    out.push(&value[start..]);
    out
}

/// Strip one pair of surrounding double quotes, if present.
fn unquote(value: &str) -> &str {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

/// Parse an RFC 9110 `delta-seconds` value (non-negative ASCII digits).
pub fn delta_seconds(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// The `Age` header as delta-seconds; absent or malformed means `0`.
pub fn parse_age(headers: &Headers) -> u64 {
    headers.get("age").and_then(delta_seconds).unwrap_or(0)
}

/// The `Expires` header as an absolute time; `None` when absent or invalid.
///
/// RFC 9111 §5.3 treats an invalid date as "already expired"; freshness
/// calculation maps that to a zero lifetime below.
pub fn parse_expires(headers: &Headers) -> Option<SystemTime> {
    headers
        .get("expires")
        .and_then(|value| crate::cookies::date::parse_cookie_date(value.trim()))
}

/// The `Date` header as an absolute time; `None` when absent or invalid.
pub fn parse_date(headers: &Headers) -> Option<SystemTime> {
    headers
        .get("date")
        .and_then(|value| crate::cookies::date::parse_cookie_date(value.trim()))
}

/// The `Last-Modified` header as an absolute time; `None` when absent or
/// invalid. Used only by the explicit heuristic-freshness policy in
/// [`crate::cache::freshness`]; the default cache never guesses freshness.
pub fn parse_last_modified(headers: &Headers) -> Option<SystemTime> {
    headers
        .get("last-modified")
        .and_then(|value| crate::cookies::date::parse_cookie_date(value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::new();
        for (name, value) in pairs {
            h.append(*name, *value);
        }
        h
    }

    #[test]
    fn parses_all_four_supported_directives() {
        let d = parse_cache_control("max-age=60, no-store, no-cache, must-revalidate");
        assert_eq!(d.max_age, Some(60));
        assert!(d.no_store && d.no_cache && d.must_revalidate);
    }

    #[test]
    fn directive_names_are_case_insensitive() {
        let d = parse_cache_control("MAX-AGE=120, No-Store, MUST-REVALIDATE");
        assert_eq!(d.max_age, Some(120));
        assert!(d.no_store && d.must_revalidate);
        assert!(!d.no_cache);
    }

    #[test]
    fn unknown_and_invalid_directives_are_ignored() {
        let d = parse_cache_control("x-future=99, max-age=-5, max-ages=7, immutable");
        assert_eq!(d, CacheDirectives::default());
        // A later valid max-age still wins over an earlier invalid one.
        let d2 = parse_cache_control("max-age=nope, max-age=30");
        assert_eq!(d2.max_age, Some(30));
    }

    #[test]
    fn parses_shared_cache_directives_as_data() {
        let d =
            parse_cache_control("s-maxage=120, private, no-transform, must-understand, max-age=60");
        assert_eq!(d.s_maxage, Some(120));
        assert!(d.private && d.no_transform && d.must_understand);
        assert_eq!(d.max_age, Some(60));
        assert!(!d.no_store && !d.no_cache && !d.must_revalidate);
    }

    #[test]
    fn shared_directive_names_are_case_insensitive_and_invalid_deltas_ignored() {
        let d = parse_cache_control(
            "S-MAXAGE=bad, PRIVATE, No-Transform, MUST-UNDERSTAND, s-maxage=45",
        );
        assert_eq!(d.s_maxage, Some(45));
        assert!(d.private && d.no_transform && d.must_understand);
    }

    #[test]
    fn qualified_private_is_stored_as_plain_private() {
        let d = parse_cache_control("private=\"Set-Cookie, Authorization\"");
        assert!(d.private);
    }

    #[test]
    fn last_modified_is_parsed_with_the_first_party_date_parser() {
        let h = headers(&[("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT")]);
        let expected = parse_date(&headers(&[("Date", "Wed, 21 Oct 2015 07:28:00 GMT")]));
        assert_eq!(parse_last_modified(&h), expected);
        assert_eq!(
            parse_last_modified(&headers(&[("Last-Modified", "bogus")])),
            None
        );
        assert_eq!(parse_last_modified(&Headers::new()), None);
    }

    #[test]
    fn quoted_commas_do_not_split_directives() {
        let d = parse_cache_control("no-cache=\"Set-Cookie, Authorization\", max-age=\"45\"");
        // Qualified no-cache is treated as plain no-cache (documented subset).
        assert!(d.no_cache);
        assert_eq!(d.max_age, Some(45));
    }

    #[test]
    fn multiple_field_lines_are_merged() {
        let h = headers(&[
            ("Cache-Control", "max-age=10"),
            ("cache-control", "must-revalidate"),
        ]);
        assert_eq!(CacheDirectives::from_headers(&h).max_age, Some(10));
        assert!(CacheDirectives::from_headers(&h).must_revalidate);
    }

    #[test]
    fn age_and_delta_seconds_are_validated() {
        assert_eq!(delta_seconds(" 42 "), Some(42));
        assert_eq!(delta_seconds("0"), Some(0));
        assert_eq!(delta_seconds("-1"), None);
        assert_eq!(delta_seconds("1.5"), None);
        assert_eq!(delta_seconds(""), None);
        let h = headers(&[("Age", "12")]);
        assert_eq!(parse_age(&h), 12);
        assert_eq!(parse_age(&headers(&[("Age", "bogus")])), 0);
        assert_eq!(parse_age(&Headers::new()), 0);
    }

    #[test]
    fn expires_and_date_use_the_first_party_http_date_parser() {
        let h = headers(&[
            ("Date", "Wed, 21 Oct 2015 07:28:00 GMT"),
            ("Expires", "Wed, 21 Oct 2015 07:38:00 GMT"),
        ]);
        let date = parse_date(&h).unwrap();
        let expires = parse_expires(&h).unwrap();
        assert_eq!(
            expires.duration_since(date).unwrap(),
            Duration::from_secs(600)
        );
        let bad = headers(&[("Expires", "not a date")]);
        assert_eq!(parse_expires(&bad), None);
        assert_eq!(parse_expires(&Headers::new()), None);
    }
}
