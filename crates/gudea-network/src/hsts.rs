//! HTTP Strict Transport Security (RFC 6797) subset: parsing,
//! an in-memory store keyed by host, and http→https upgrade decisions.
//!
//! **Status: Implemented and tested** for the data model: observing
//! `Strict-Transport-Security` headers, `max-age` expiry against a
//! caller-injected [`SystemTime`], `includeSubDomains` matching, and
//! `max-age=0` deletion. [`crate::fetch::FetchSession`] owns one store
//! (empty by default) and wires it into navigation (see `fetch`).
//!
//! # Semantics (exact)
//!
//! * A header is recorded **only** when the response arrived over HTTPS.
//!   A `Strict-Transport-Security` header over plain HTTP is ignored
//!   entirely — including `max-age=0` (an insecure response cannot delete
//!   a policy).
//! * `max-age` is **required** and must be a valid delta-seconds value
//!   (non-empty, ASCII digits only, fitting in `u64`). A missing or
//!   invalid `max-age` invalidates the whole header (any existing entry
//!   for the host is left untouched). If `max-age` appears more than
//!   once, the first occurrence wins.
//! * Expiry is `now + max-age`, computed from the caller-injected `now`;
//!   this module never reads the wall clock. An entry is live strictly
//!   before its expiry instant. `max-age=0` deletes the entry for that
//!   exact host.
//! * `includeSubDomains` is a presence-only flag (its value, if any, is
//!   ignored). When set, the entry also matches subdomains of the entry
//!   host: the queried host must end with `.` + entry host (suffix on a
//!   dot boundary), so `badexample.com` never matches an `example.com`
//!   entry, and a subdomain entry never upgrades its parent.
//! * Hosts are normalised to lower case with any trailing dot and any
//!   surrounding IPv6 brackets removed, so matching is ASCII
//!   case-insensitive.
//! * `preload` is parsed as data only (it is recorded on the directive /
//!   entry) and is **never acted on**: there is no built-in preload list
//!   in this crate, and the directive alone creates no policy beyond the
//!   `max-age` rules above. Unknown directives are ignored.
//!
//! # Explicit non-claims
//!
//! * No preload list consultation, no Public Suffix List checks (an
//!   `includeSubDomains` entry for a registrable host is the caller's
//!   responsibility), no persistence to disk, and no reporting endpoints
//!   (`report-uri` is just an unknown directive here). Port handling is
//!   not part of the policy: [`HstsStore::upgrade_url`] rewrites only the
//!   scheme, preserving the rest of the URL byte-for-byte.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

/// One stored HSTS policy for a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HstsEntry {
    /// Normalised (lower-case, no trailing dot / brackets) host.
    pub host: String,
    /// Instant at/after which the policy no longer applies.
    pub expires_at: SystemTime,
    /// Whether subdomains of `host` are covered too.
    pub include_subdomains: bool,
    /// The `preload` directive, recorded as data only; never acted on.
    pub preload: bool,
}

/// A parsed `Strict-Transport-Security` header value, before storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HstsDirective {
    /// `max-age` as a duration. Zero means "delete".
    pub max_age: Duration,
    pub include_subdomains: bool,
    /// `preload` as data only; see the module docs.
    pub preload: bool,
}

/// Parse one `Strict-Transport-Security` header value (RFC 6797 §6.1).
///
/// Returns `None` when `max-age` is missing or is not a valid
/// delta-seconds value (empty, signed, non-digit, or overflowing `u64`).
/// Directive names are matched case-insensitively; whitespace around
/// names/values is trimmed; unknown directives are ignored. If `max-age`
/// appears twice, the first occurrence wins.
pub fn parse_strict_transport_security(value: &str) -> Option<HstsDirective> {
    let mut max_age: Option<Duration> = None;
    let mut include_subdomains = false;
    let mut preload = false;
    for part in value.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, directive_value) = match part.split_once('=') {
            Some((n, v)) => (n.trim(), Some(v.trim())),
            None => (part, None),
        };
        if name.eq_ignore_ascii_case("max-age") {
            if max_age.is_some() {
                continue; // first max-age wins
            }
            let raw = directive_value?;
            max_age = Some(Duration::from_secs(parse_delta_seconds(raw)?));
        } else if name.eq_ignore_ascii_case("includesubdomains") {
            include_subdomains = true;
        } else if name.eq_ignore_ascii_case("preload") {
            preload = true;
        }
        // Unknown directives (report-uri, ...) are ignored.
    }
    Some(HstsDirective {
        max_age: max_age?,
        include_subdomains,
        preload,
    })
}

/// Delta-seconds parsing: non-empty ASCII digits fitting in `u64`.
fn parse_delta_seconds(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok()
}

/// Normalise a host for storage/lookup: trim whitespace, strip one pair
/// of IPv6 brackets, drop a trailing dot, lower-case. Empty in, empty out.
fn normalise_host(host: &str) -> String {
    let bare = host.trim();
    let bare = bare
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(bare);
    bare.trim_end_matches('.').to_ascii_lowercase()
}

/// True when `host` is a proper subdomain of `domain` (both already
/// normalised): suffix match on a dot boundary, never the domain itself.
fn is_subdomain(host: &str, domain: &str) -> bool {
    if host.len() <= domain.len() {
        return false;
    }
    let split = host.len() - domain.len();
    host.as_bytes()[split - 1] == b'.' && &host[split..] == domain
}

/// An in-memory HSTS store keyed by normalised host. Empty by default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HstsStore {
    entries: BTreeMap<String, HstsEntry>,
}

impl HstsStore {
    /// An empty store.
    pub fn new() -> Self {
        HstsStore {
            entries: BTreeMap::new(),
        }
    }

    /// Number of stored policies (including any not yet purged past
    /// expiry; see [`HstsStore::purge_expired`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no policies are stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterate all stored policies (host order).
    pub fn iter(&self) -> impl Iterator<Item = &HstsEntry> {
        self.entries.values()
    }

    /// The stored policy for exactly `host` (normalised), if any,
    /// regardless of whether it has expired at some `now`.
    pub fn get(&self, host: &str) -> Option<&HstsEntry> {
        self.entries.get(&normalise_host(host))
    }

    /// Observe one `Strict-Transport-Security` header `value` received
    /// for `host` at `now`. The header is applied only when `is_https`
    /// (STS over HTTP is ignored) and only when it parses (valid
    /// `max-age`); otherwise any existing entry is untouched.
    ///
    /// Returns `true` when a valid HTTPS header was applied — a policy
    /// stored, replaced, or (for `max-age=0`) the host's entry deleted.
    pub fn observe(
        &mut self,
        host: &str,
        header_value: &str,
        is_https: bool,
        now: SystemTime,
    ) -> bool {
        if !is_https {
            return false;
        }
        let host = normalise_host(host);
        if host.is_empty() {
            return false;
        }
        let Some(directive) = parse_strict_transport_security(header_value) else {
            return false;
        };
        if directive.max_age.is_zero() {
            self.entries.remove(&host);
            return true;
        }
        let Some(expires_at) = now.checked_add(directive.max_age) else {
            return false;
        };
        self.entries.insert(
            host.clone(),
            HstsEntry {
                host,
                expires_at,
                include_subdomains: directive.include_subdomains,
                preload: directive.preload,
            },
        );
        true
    }

    /// Whether `host` must be fetched over HTTPS at `now`: an unexpired
    /// exact-host entry exists, or an unexpired `includeSubDomains`
    /// entry for a parent domain of `host` exists.
    pub fn should_upgrade(&self, host: &str, now: SystemTime) -> bool {
        let host = normalise_host(host);
        if host.is_empty() {
            return false;
        }
        if let Some(entry) = self.entries.get(&host) {
            if entry.expires_at > now {
                return true;
            }
        }
        self.entries
            .values()
            .filter(|entry| entry.include_subdomains && entry.expires_at > now)
            .any(|entry| is_subdomain(&host, &entry.host))
    }

    /// Rewrite `url` from `http://` to `https://` when
    /// [`HstsStore::should_upgrade`] holds for its host at `now`,
    /// preserving everything after the scheme byte-for-byte. `None` for
    /// non-HTTP URLs, unlisted hosts, and expired policies.
    pub fn upgrade_url(&self, url: &str, now: SystemTime) -> Option<String> {
        let idx = url.find("://")?;
        let prefix = url.get(..idx)?;
        if !prefix.eq_ignore_ascii_case("http") {
            return None;
        }
        let host = host_of(url)?;
        if !self.should_upgrade(host, now) {
            return None;
        }
        Some(format!("https://{}", url.get(idx + 3..)?))
    }

    /// Remove every policy whose expiry is at or before `now`; returns
    /// how many were removed.
    pub fn purge_expired(&mut self, now: SystemTime) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, entry| entry.expires_at > now);
        before - self.entries.len()
    }
}

/// Extract the host from a URL authority (dropping userinfo and port);
/// bracketed IPv6 literals lose their brackets. Mirrors the small
/// extractor in [`crate::https_first`] so `upgrade_url` needs no fetch
/// machinery.
fn host_of(url: &str) -> Option<&str> {
    let idx = url.find("://")?;
    let rest = url.get(idx + 3..)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let host = if authority.starts_with('[') {
        let end = authority.find(']')?;
        authority.get(1..end)?
    } else {
        match authority.find(':') {
            Some(i) => authority.get(..i)?,
            None => authority,
        }
    };
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn parses_max_age_and_flags() {
        let d = parse_strict_transport_security("max-age=31536000").unwrap();
        assert_eq!(d.max_age, Duration::from_secs(31_536_000));
        assert!(!d.include_subdomains);
        assert!(!d.preload);

        let d = parse_strict_transport_security("max-age=60; includeSubDomains").unwrap();
        assert_eq!(d.max_age, Duration::from_secs(60));
        assert!(d.include_subdomains);

        // preload is parsed as data only.
        let d = parse_strict_transport_security("max-age=60; preload").unwrap();
        assert!(d.preload);
        assert_eq!(d.max_age, Duration::from_secs(60));
    }

    #[test]
    fn parsing_is_case_insensitive_and_trims_whitespace() {
        let d =
            parse_strict_transport_security("MAX-AGE = 42 ; INCLUDESUBDOMAINS ; Preload").unwrap();
        assert_eq!(d.max_age, Duration::from_secs(42));
        assert!(d.include_subdomains);
        assert!(d.preload);
        // Unknown directives are ignored.
        let d = parse_strict_transport_security("max-age=7; report-uri=/csp").unwrap();
        assert_eq!(d.max_age, Duration::from_secs(7));
    }

    #[test]
    fn invalid_or_missing_max_age_rejects_the_header() {
        for bad in [
            "",
            "includeSubDomains",
            "max-age=",
            "max-age",
            "max-age=-1",
            "max-age=+5",
            "max-age=abc",
            "max-age=12x",
            "max-age=1 2",
            "max-age=18446744073709551616", // u64::MAX + 1
        ] {
            assert_eq!(
                parse_strict_transport_security(bad),
                None,
                "must reject: {bad:?}"
            );
        }
        // Leading zeros are still digits.
        assert_eq!(
            parse_strict_transport_security("max-age=0007")
                .unwrap()
                .max_age,
            Duration::from_secs(7)
        );
        // First max-age wins when repeated.
        assert_eq!(
            parse_strict_transport_security("max-age=5; max-age=99")
                .unwrap()
                .max_age,
            Duration::from_secs(5)
        );
    }

    #[test]
    fn observe_over_https_stores_exact_host_policy_until_expiry() {
        let mut store = HstsStore::new();
        assert!(!store.should_upgrade("example.com", at(1_000)));
        assert!(store.observe("example.com", "max-age=100", true, at(1_000)));
        assert_eq!(store.len(), 1);
        assert!(store.should_upgrade("example.com", at(1_000)));
        assert!(store.should_upgrade("example.com", at(1_099)));
        // At the expiry instant the policy no longer applies.
        assert!(!store.should_upgrade("example.com", at(1_100)));
        assert!(!store.should_upgrade("example.com", at(1_101)));
        assert_eq!(store.get("example.com").unwrap().expires_at, at(1_100));
    }

    #[test]
    fn observe_replaces_existing_policy_for_the_same_host() {
        let mut store = HstsStore::new();
        store.observe("example.com", "max-age=100", true, at(1_000));
        store.observe(
            "example.com",
            "max-age=10; includeSubDomains",
            true,
            at(2_000),
        );
        assert_eq!(store.len(), 1);
        let entry = store.get("example.com").unwrap();
        assert_eq!(entry.expires_at, at(2_010));
        assert!(entry.include_subdomains);
    }

    #[test]
    fn sts_over_http_is_ignored_and_cannot_delete() {
        let mut store = HstsStore::new();
        assert!(!store.observe("example.com", "max-age=100", false, at(1_000)));
        assert!(store.is_empty());
        // A later HTTP max-age=0 must not remove an HTTPS-established policy.
        store.observe("example.com", "max-age=100", true, at(1_000));
        assert!(!store.observe("example.com", "max-age=0", false, at(1_010)));
        assert!(store.should_upgrade("example.com", at(1_010)));
    }

    #[test]
    fn invalid_header_leaves_existing_policy_untouched() {
        let mut store = HstsStore::new();
        store.observe("example.com", "max-age=100", true, at(1_000));
        assert!(!store.observe("example.com", "max-age=banana", true, at(1_010)));
        assert!(!store.observe("example.com", "includeSubDomains", true, at(1_010)));
        assert_eq!(store.get("example.com").unwrap().expires_at, at(1_100));
    }

    #[test]
    fn max_age_zero_deletes_the_exact_host_entry() {
        let mut store = HstsStore::new();
        store.observe(
            "example.com",
            "max-age=100; includeSubDomains",
            true,
            at(1_000),
        );
        assert!(store.should_upgrade("sub.example.com", at(1_000)));
        assert!(store.observe("example.com", "max-age=0", true, at(1_010)));
        assert!(store.is_empty());
        assert!(!store.should_upgrade("example.com", at(1_010)));
        assert!(!store.should_upgrade("sub.example.com", at(1_010)));
        // Deleting a host with no entry is still an applied header.
        assert!(store.observe("example.com", "max-age=0", true, at(1_010)));
    }

    #[test]
    fn include_subdomains_covers_subdomains_on_a_dot_boundary_only() {
        let mut store = HstsStore::new();
        store.observe(
            "example.com",
            "max-age=100; includeSubDomains",
            true,
            at(1_000),
        );
        assert!(store.should_upgrade("example.com", at(1_000)));
        assert!(store.should_upgrade("www.example.com", at(1_000)));
        assert!(store.should_upgrade("a.b.example.com", at(1_000)));
        assert!(!store.should_upgrade("badexample.com", at(1_000)));
        assert!(!store.should_upgrade("example.com.evil.test", at(1_000)));
        assert!(!store.should_upgrade("other.test", at(1_000)));
        // Expiry applies to the subdomain coverage too.
        assert!(!store.should_upgrade("www.example.com", at(1_100)));
    }

    #[test]
    fn exact_only_entry_does_not_cover_subdomains_or_parents() {
        let mut store = HstsStore::new();
        store.observe("example.com", "max-age=100", true, at(1_000));
        assert!(store.should_upgrade("example.com", at(1_000)));
        assert!(!store.should_upgrade("www.example.com", at(1_000)));

        // A subdomain entry with includeSubDomains never upgrades its parent.
        let mut store = HstsStore::new();
        store.observe(
            "sub.example.com",
            "max-age=100; includeSubDomains",
            true,
            at(1_000),
        );
        assert!(store.should_upgrade("deep.sub.example.com", at(1_000)));
        assert!(!store.should_upgrade("example.com", at(1_000)));
        assert!(!store.should_upgrade("other.example.com", at(1_000)));
    }

    #[test]
    fn host_matching_is_case_insensitive_and_ignores_trailing_dot() {
        let mut store = HstsStore::new();
        store.observe(
            "Example.COM.",
            "max-age=100; includeSubDomains",
            true,
            at(1_000),
        );
        assert!(store.should_upgrade("EXAMPLE.com", at(1_000)));
        assert!(store.should_upgrade("WWW.EXAMPLE.COM.", at(1_000)));
        assert_eq!(store.get("eXaMpLe.CoM").unwrap().host, "example.com");
    }

    #[test]
    fn preload_is_recorded_as_data_only() {
        let mut store = HstsStore::new();
        store.observe("example.com", "max-age=100; preload", true, at(1_000));
        let entry = store.get("example.com").unwrap();
        assert!(entry.preload);
        // No built-in preload list: an unobserved host is never upgraded,
        // whatever preload flags other hosts carried.
        assert!(!store.should_upgrade("other.test", at(1_000)));
    }

    #[test]
    fn upgrade_url_rewrites_scheme_and_preserves_the_rest() {
        let mut store = HstsStore::new();
        store.observe(
            "example.com",
            "max-age=100; includeSubDomains",
            true,
            at(1_000),
        );
        assert_eq!(
            store.upgrade_url("http://example.com/a/b?x=1&y=2#frag", at(1_000)),
            Some("https://example.com/a/b?x=1&y=2#frag".to_string())
        );
        assert_eq!(
            store.upgrade_url("HTTP://User:pass@www.example.com:8080/p?q=1", at(1_000)),
            Some("https://User:pass@www.example.com:8080/p?q=1".to_string())
        );
        // Already HTTPS, unlisted host, expired policy, non-HTTP scheme.
        assert_eq!(store.upgrade_url("https://example.com/a", at(1_000)), None);
        assert_eq!(store.upgrade_url("http://other.test/a", at(1_000)), None);
        assert_eq!(store.upgrade_url("http://example.com/a", at(1_100)), None);
        assert_eq!(store.upgrade_url("ftp://example.com/a", at(1_000)), None);
        assert_eq!(store.upgrade_url("example.com/a", at(1_000)), None);
    }

    #[test]
    fn purge_expired_removes_only_expired_entries() {
        let mut store = HstsStore::new();
        store.observe("a.test", "max-age=10", true, at(1_000));
        store.observe("b.test", "max-age=100", true, at(1_000));
        assert_eq!(store.purge_expired(at(1_009)), 0);
        assert_eq!(store.len(), 2);
        assert_eq!(store.purge_expired(at(1_010)), 1);
        assert_eq!(store.len(), 1);
        assert!(store.get("a.test").is_none());
        assert!(store.get("b.test").is_some());
        assert_eq!(store.purge_expired(at(9_999)), 1);
        assert!(store.is_empty());
    }
}
