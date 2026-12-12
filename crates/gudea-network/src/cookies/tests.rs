//! RFC 6265 cookie engine tests: parsing, storage, matching, expiry,
//! ordering. (Well over 25 assertions.)

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::date::{format_cookie_date, parse_cookie_date};
use super::*;

fn t(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

#[test]
fn parses_all_set_cookie_attributes() {
    let sc = parse_set_cookie(
        "sid=abc123; Domain=.Example.com; Path=/sub; \
         Expires=Wed, 09 Jun 2021 10:18:14 GMT; Max-Age=60; Secure; HttpOnly; SameSite=Lax",
    )
    .unwrap();
    assert_eq!(sc.name, "sid");
    assert_eq!(sc.value, "abc123");
    assert_eq!(sc.domain.as_deref(), Some("Example.com")); // one leading dot stripped
    assert_eq!(sc.path.as_deref(), Some("/sub"));
    assert_eq!(sc.max_age, Some(60));
    assert!(sc.secure);
    assert!(sc.http_only);
    assert_eq!(sc.same_site, Some(SameSite::Lax));
    // 2021-06-09T10:18:14Z == 1623233894 seconds after the epoch
    assert_eq!(sc.expires, Some(t(1_623_233_894)));
}

#[test]
fn attribute_error_handling_per_rfc_6265() {
    // no '=' at all -> ignored per §5.2
    assert_eq!(
        parse_set_cookie("just-a-name").unwrap_err(),
        CookieError::NoNameValue
    );
    // value may contain '='
    let sc = parse_set_cookie("a=b=c").unwrap();
    assert_eq!((sc.name.as_str(), sc.value.as_str()), ("a", "b=c"));
    // unparseable Expires is ignored, not fatal
    let sc = parse_set_cookie("a=b; Expires=not-a-date").unwrap();
    assert_eq!(sc.expires, None);
    // invalid Max-Age values are ignored (§5.2.2)
    for bad in ["abc", "5x", "", "+7", "1 2"] {
        let sc = parse_set_cookie(&format!("a=b; Max-Age={bad}")).unwrap();
        assert_eq!(sc.max_age, None, "Max-Age {bad:?} must be ignored");
    }
    assert_eq!(
        parse_set_cookie("a=b; Max-Age=-5").unwrap().max_age,
        Some(-5)
    );
    // empty Domain is ignored
    assert_eq!(parse_set_cookie("a=b; Domain=").unwrap().domain, None);
    // Path not rooted at '/' is ignored
    assert_eq!(parse_set_cookie("a=b; Path=sub").unwrap().path, None);
    // unknown attributes are ignored; an unknown SameSite value is treated
    // as Lax (documented), which enforces identically to an absent one
    let sc = parse_set_cookie("a=b; Foo=bar; SameSite=weird").unwrap();
    assert_eq!(sc.same_site, Some(SameSite::Lax));
    assert_eq!(sc.effective_same_site(), SameSite::Lax);
    assert_eq!(
        parse_set_cookie("a=b").unwrap().same_site,
        None,
        "absent SameSite is stored as None"
    );
    assert_eq!(
        parse_set_cookie("a=b").unwrap().effective_same_site(),
        SameSite::Lax,
        "absent SameSite enforces as Lax"
    );
    assert_eq!(
        parse_set_cookie("a=b; SameSite=Strict").unwrap().same_site,
        Some(SameSite::Strict)
    );
    assert_eq!(
        parse_set_cookie("a=b; SameSite=None").unwrap().same_site,
        Some(SameSite::None)
    );
}

#[test]
fn cookie_date_parsing() {
    // exact known instant
    assert_eq!(
        parse_cookie_date("Wed, 09 Jun 2021 10:18:14 GMT"),
        Some(t(1_623_233_894))
    );
    // variants: no weekday, dashes, no seconds, 2-digit year
    assert_eq!(
        parse_cookie_date("09-Jun-2021 10:18:14 GMT"),
        Some(t(1_623_233_894))
    );
    assert_eq!(
        parse_cookie_date("9 Jun 21 10:18 GMT"),
        Some(t(1_623_233_880))
    );
    // invalid dates
    assert_eq!(parse_cookie_date("29 Feb 2021 00:00:00 GMT"), None); // not a leap year
    assert_eq!(
        parse_cookie_date("29 Feb 2020 00:00:00 GMT"),
        Some(t(1_582_934_400))
    );
    assert_eq!(parse_cookie_date("Jun 2021 10:18:14 GMT"), None); // no day
    assert_eq!(parse_cookie_date("32 Jan 2021 10:18:14 GMT"), None); // day out of range
                                                                     // formatting round-trips for post-epoch times
    let original = t(1_623_233_894);
    let formatted = format_cookie_date(original).unwrap();
    assert_eq!(parse_cookie_date(&formatted), Some(original));
}

#[test]
fn domain_matching_table() {
    // §5.1.3: identical (case-insensitive)
    assert!(domain_matches("example.com", "example.com"));
    assert!(domain_matches("EXAMPLE.com", "example.COM"));
    // dot-separated suffix match
    assert!(domain_matches("www.example.com", "example.com"));
    assert!(domain_matches("a.b.example.com", "example.com"));
    // label boundary is required
    assert!(!domain_matches("notexample.com", "example.com"));
    assert!(!domain_matches("example.com", "www.example.com"));
    assert!(!domain_matches("", "example.com"));
    // IP literals never suffix-match
    assert!(!domain_matches("127.0.0.1", "0.0.1"));
    assert!(domain_matches("127.0.0.1", "127.0.0.1"));
}

#[test]
fn path_matching_table() {
    // §5.1.4
    assert!(path_matches("/a/b", "/a/b")); // identical
    assert!(path_matches("/a/b/c", "/a/b")); // prefix + '/' boundary
    assert!(!path_matches("/a/bc", "/a/b")); // no boundary
    assert!(path_matches("/anything", "/")); // cookie-path "/"
    assert!(path_matches("/a/b/c", "/a/b/")); // cookie-path ends with '/'
    assert!(!path_matches("/a", "/a/b/")); // request-path not deep enough
    assert!(!path_matches("/b", "/a"));
}

#[test]
fn default_path_table() {
    assert_eq!(default_path("/a/b/c"), "/a/b");
    assert_eq!(default_path("/a/b/"), "/a/b");
    assert_eq!(default_path("/a"), "/");
    assert_eq!(default_path("/"), "/");
    assert_eq!(default_path("relative"), "/");
}

#[test]
fn storage_host_only_vs_domain_cookie() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    // no Domain attribute -> host-only
    jar.store_set_cookie("www.example.com", "/x", false, "h=1", now)
        .unwrap();
    // Domain attribute -> domain cookie for subdomains
    jar.store_set_cookie(
        "www.example.com",
        "/x",
        false,
        "d=2; Domain=example.com",
        now,
    )
    .unwrap();
    assert_eq!(jar.len(), 2);
    let sent = jar.cookies_for_request(false, "www.example.com", "/x", now);
    assert_eq!(sent.len(), 2);
    // host-only cookie is NOT sent to the parent host
    let sent = jar.cookies_for_request(false, "example.com", "/x", now);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "d");
    // domain cookie IS sent to other subdomains
    let sent = jar.cookies_for_request(false, "api.example.com", "/x", now);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "d");
    // unrelated host gets nothing
    assert!(jar
        .cookies_for_request(false, "evil.test", "/x", now)
        .is_empty());
}

#[test]
fn store_rejects_bad_domains() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    assert_eq!(
        jar.store_set_cookie("example.com", "/", false, "a=1; Domain=evil.com", now)
            .unwrap_err(),
        CookieError::DomainMismatch
    );
    // public suffix (simplified check) unless identical to the request host
    assert_eq!(
        jar.store_set_cookie("example.com", "/", false, "a=1; Domain=com", now)
            .unwrap_err(),
        CookieError::PublicSuffixDomain
    );
    assert_eq!(
        jar.store_set_cookie("example.com", "/", false, "a=1; Domain=co.uk", now)
            .unwrap_err(),
        CookieError::PublicSuffixDomain
    );
    assert!(jar.is_empty());
    // identical public suffix request-host is allowed (§5.3 step 5)
    assert_eq!(
        jar.store_set_cookie("com", "/", false, "a=1; Domain=com", now)
            .unwrap(),
        StoreOutcome::Stored
    );
}

#[test]
fn max_age_beats_expires_and_creation_time_expiry() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    // Expires far in the past, Max-Age positive: Max-Age wins
    jar.store_set_cookie(
        "example.com",
        "/",
        false,
        "m=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=60",
        now,
    )
    .unwrap();
    let stored = jar.cookies_for_request(false, "example.com", "/", now);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].expires_at, Some(t(1060)));
    assert!(stored[0].persistent);
    // Expires positive, no Max-Age: persistent with absolute expiry
    jar.store_set_cookie(
        "example.com",
        "/",
        false,
        "e=2; Expires=Wed, 09 Jun 2021 10:18:14 GMT",
        now,
    )
    .unwrap();
    // neither: session cookie
    jar.store_set_cookie("example.com", "/", false, "s=3", now)
        .unwrap();
    let names: Vec<&str> = jar.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["m", "e", "s"]);
    assert!(!jar.iter().any(|c| c.name == "s" && c.persistent));
}

#[test]
fn max_age_zero_deletes_and_expiry_evicts() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    jar.store_set_cookie("example.com", "/", false, "gone=1", now)
        .unwrap();
    assert_eq!(
        jar.store_set_cookie("example.com", "/", false, "gone=1; Max-Age=0", now)
            .unwrap(),
        StoreOutcome::Removed
    );
    assert!(jar.is_empty());
    // a past Expires removes too
    jar.store_set_cookie("example.com", "/", false, "x=1", now)
        .unwrap();
    assert_eq!(
        jar.store_set_cookie(
            "example.com",
            "/",
            false,
            "x=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            now
        )
        .unwrap(),
        StoreOutcome::Removed
    );
    assert!(jar.is_empty());
    // expiry eviction of live cookies
    jar.store_set_cookie("example.com", "/", false, "a=1; Max-Age=60", now)
        .unwrap();
    jar.store_set_cookie("example.com", "/", false, "b=2; Max-Age=600", now)
        .unwrap();
    // at t(1061) the 60s cookie is expired but the 600s one is alive
    let alive: Vec<String> = jar
        .cookies_for_request(false, "example.com", "/", t(1061))
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(alive, vec!["b"]);
    assert_eq!(jar.evict_expired(t(1061)), 1);
    assert_eq!(jar.len(), 1);
}

#[test]
fn session_vs_persistent_eviction() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    jar.store_set_cookie("example.com", "/", false, "sess=1", now)
        .unwrap();
    jar.store_set_cookie("example.com", "/", false, "perm=2; Max-Age=60", now)
        .unwrap();
    assert_eq!(jar.evict_session_cookies(), 1);
    assert_eq!(jar.len(), 1);
    assert_eq!(jar.iter().next().unwrap().name, "perm");
    assert_eq!(jar.evict_session_cookies(), 0);
}

#[test]
fn ordering_longer_path_first_then_creation_time() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    jar.store_set_cookie("example.com", "/a/b/c", false, "root=0; Path=/", now)
        .unwrap();
    jar.store_set_cookie("example.com", "/a/b/c", false, "deep=1; Path=/a/b", now)
        .unwrap();
    jar.store_set_cookie(
        "example.com",
        "/a/b/c",
        false,
        "mid=2; Path=/a",
        now + Duration::from_secs(2),
    )
    .unwrap();
    jar.store_set_cookie(
        "example.com",
        "/a/b/c",
        false,
        "deep2=3; Path=/a/b",
        now + Duration::from_secs(1),
    )
    .unwrap();
    let header = jar
        .cookie_header(false, "example.com", "/a/b/c", now + Duration::from_secs(5))
        .unwrap();
    // longer paths first; equal paths ordered by earlier creation time
    assert_eq!(header, "deep=1; deep2=3; mid=2; root=0");
    // replacement preserves creation time (§5.3 step 11)
    jar.store_set_cookie(
        "example.com",
        "/a/b/c",
        false,
        "root=9; Path=/",
        now + Duration::from_secs(9),
    )
    .unwrap();
    assert_eq!(jar.len(), 4);
    let header = jar
        .cookie_header(
            false,
            "example.com",
            "/a/b/c",
            now + Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(header, "deep=1; deep2=3; mid=2; root=9");
}

#[test]
fn secure_cookies_only_sent_over_secure_requests() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    jar.store_set_cookie("example.com", "/", false, "sec=1; Secure", now)
        .unwrap();
    jar.store_set_cookie("example.com", "/", false, "plain=2", now)
        .unwrap();
    let names: Vec<String> = jar
        .cookies_for_request(false, "example.com", "/", now)
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, vec!["plain"]);
    let names: Vec<String> = jar
        .cookies_for_request(true, "example.com", "/", now)
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, vec!["sec", "plain"]);
}

#[test]
fn host_and_secure_name_prefix_rules() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    // __Host- without Secure
    assert!(matches!(
        jar.store_set_cookie("example.com", "/", true, "__Host-a=1; Path=/", now)
            .unwrap_err(),
        CookieError::InvalidPrefix { .. }
    ));
    // __Host- with Domain attribute
    assert!(matches!(
        jar.store_set_cookie(
            "example.com",
            "/",
            true,
            "__Host-a=1; Secure; Path=/; Domain=example.com",
            now
        )
        .unwrap_err(),
        CookieError::InvalidPrefix { .. }
    ));
    // __Host- with Path != "/"
    assert!(matches!(
        jar.store_set_cookie("example.com", "/", true, "__Host-a=1; Secure; Path=/x", now)
            .unwrap_err(),
        CookieError::InvalidPrefix { .. }
    ));
    // valid __Host- cookie: secure, host-only, Path=/
    assert_eq!(
        jar.store_set_cookie("example.com", "/", true, "__Host-a=1; Secure; Path=/", now)
            .unwrap(),
        StoreOutcome::Stored
    );
    let stored = jar.iter().next().unwrap();
    assert!(stored.host_only && stored.secure && stored.path == "/");
    // __Secure- requires the Secure attribute
    assert!(matches!(
        jar.store_set_cookie("example.com", "/", true, "__Secure-b=2", now)
            .unwrap_err(),
        CookieError::InvalidPrefix { .. }
    ));
    assert_eq!(
        jar.store_set_cookie("example.com", "/", true, "__Secure-b=2; Secure", now)
            .unwrap(),
        StoreOutcome::Stored
    );
}

#[test]
fn replacement_updates_value_and_replaces_in_place() {
    let mut jar = CookieJar::new();
    let now = t(1000);
    assert_eq!(
        jar.store_set_cookie("example.com", "/", false, "k=one", now)
            .unwrap(),
        StoreOutcome::Stored
    );
    assert_eq!(
        jar.store_set_cookie(
            "example.com",
            "/",
            false,
            "k=two; Path=/",
            now + Duration::from_secs(3)
        )
        .unwrap(),
        StoreOutcome::Replaced
    );
    assert_eq!(jar.len(), 1);
    assert_eq!(jar.iter().next().unwrap().value, "two");
}

// ---------------------------------------------------------------------------
// SameSite parsing and enforcement (RFC 6265bis subset)
// ---------------------------------------------------------------------------

fn ctx(cross_site: bool, top_level: bool, method_is_get: bool) -> SameSiteContext {
    SameSiteContext {
        cross_site,
        top_level,
        method_is_get,
    }
}

/// A jar holding one cookie of each SameSite flavour on `example.com`.
/// Insertion order is strict, lax, none, plain (absent), weird (invalid).
fn same_site_jar() -> CookieJar {
    let mut jar = CookieJar::new();
    let now = t(1_000);
    for set_cookie in [
        "strict=1; Path=/; SameSite=Strict",
        "lax=2; Path=/; SameSite=Lax",
        "none=3; Path=/; Secure; SameSite=None",
        "plain=4; Path=/",
        "weird=5; Path=/; SameSite=weird",
    ] {
        jar.store_set_cookie("example.com", "/", true, set_cookie, now)
            .unwrap();
    }
    jar
}

/// Names sent to `example.com/` (over HTTPS, so the `Secure` `none`
/// cookie is sendable) under `context`, as a set.
fn sent_names(jar: &CookieJar, context: SameSiteContext) -> Vec<&'static str> {
    jar.cookie_header_in_context(true, "example.com", "/", t(1_000), context)
        .unwrap_or_default()
        .split(';')
        .filter_map(|pair| match pair.trim().split_once('=') {
            Some(("strict", _)) => Some("strict"),
            Some(("lax", _)) => Some("lax"),
            Some(("none", _)) => Some("none"),
            Some(("plain", _)) => Some("plain"),
            Some(("weird", _)) => Some("weird"),
            _ => None,
        })
        .collect()
}

#[test]
fn same_site_attribute_parses_case_insensitively() {
    for (raw, expected) in [
        ("Strict", SameSite::Strict),
        ("strict", SameSite::Strict),
        ("STRICT", SameSite::Strict),
        ("Lax", SameSite::Lax),
        ("lax", SameSite::Lax),
        ("LAX", SameSite::Lax),
        ("None", SameSite::None),
        ("none", SameSite::None),
        ("NONE", SameSite::None),
    ] {
        let sc = parse_set_cookie(&format!("a=b; SameSite={raw}")).unwrap();
        assert_eq!(sc.same_site, Some(expected), "SameSite={raw}");
        assert_eq!(sc.effective_same_site(), expected, "SameSite={raw}");
    }
    // Invalid values (including empty and bare) are treated as Lax.
    for raw in ["weird", "", "Strictly", "0", "no"] {
        let sc = parse_set_cookie(&format!("a=b; SameSite={raw}")).unwrap();
        assert_eq!(sc.same_site, Some(SameSite::Lax), "SameSite={raw:?}");
    }
    assert_eq!(
        parse_set_cookie("a=b; SameSite").unwrap().same_site,
        Some(SameSite::Lax)
    );
    // Stored cookies report the same effective value.
    let jar = same_site_jar();
    let effective = |name: &str| {
        jar.iter()
            .find(|c| c.name == name)
            .unwrap()
            .effective_same_site()
    };
    assert_eq!(effective("strict"), SameSite::Strict);
    assert_eq!(effective("lax"), SameSite::Lax);
    assert_eq!(effective("none"), SameSite::None);
    assert_eq!(effective("plain"), SameSite::Lax);
    assert_eq!(effective("weird"), SameSite::Lax);
}

#[test]
fn same_site_none_without_secure_is_rejected() {
    let mut jar = CookieJar::new();
    let now = t(1_000);
    // Without Secure, over a secure context and over http alike.
    for secure_context in [true, false] {
        assert_eq!(
            jar.store_set_cookie(
                "example.com",
                "/",
                secure_context,
                "a=1; SameSite=None",
                now
            )
            .unwrap_err(),
            CookieError::SameSiteNoneWithoutSecure
        );
        assert_eq!(
            jar.store_set_cookie(
                "example.com",
                "/",
                secure_context,
                "a=1; samesite=none",
                now
            )
            .unwrap_err(),
            CookieError::SameSiteNoneWithoutSecure
        );
    }
    assert!(jar.is_empty());
    // With Secure it is stored (and only sent over secure requests).
    assert_eq!(
        jar.store_set_cookie("example.com", "/", true, "a=1; Secure; SameSite=None", now)
            .unwrap(),
        StoreOutcome::Stored
    );
    // A rejected replacement leaves the existing cookie untouched.
    assert_eq!(
        jar.store_set_cookie("example.com", "/", true, "a=2; SameSite=None", now)
            .unwrap_err(),
        CookieError::SameSiteNoneWithoutSecure
    );
    assert_eq!(jar.len(), 1);
    assert_eq!(jar.iter().next().unwrap().value, "1");
}

#[test]
fn same_site_context_allows_same_site_requests_for_every_flavour() {
    let jar = same_site_jar();
    // Same-site requests always send, even subresource POSTs.
    for context in [
        ctx(false, true, true),
        ctx(false, true, false),
        ctx(false, false, true),
        ctx(false, false, false),
        SameSiteContext::same_site(),
        SameSiteContext::default(),
    ] {
        assert_eq!(
            sent_names(&jar, context),
            vec!["strict", "lax", "none", "plain", "weird"],
            "context {context:?}"
        );
    }
}

#[test]
fn same_site_strict_is_never_sent_cross_site() {
    let jar = same_site_jar();
    for context in [
        ctx(true, true, true),
        ctx(true, true, false),
        ctx(true, false, true),
        ctx(true, false, false),
    ] {
        assert!(
            !sent_names(&jar, context).contains(&"strict"),
            "context {context:?}"
        );
    }
}

#[test]
fn same_site_lax_and_default_are_sent_only_for_cross_site_top_level_get() {
    let jar = same_site_jar();
    // Cross-site top-level GET navigation: Lax, absent (default Lax) and
    // invalid (treated as Lax) all send; Strict does not.
    assert_eq!(
        sent_names(&jar, ctx(true, true, true)),
        vec!["lax", "none", "plain", "weird"]
    );
    // Cross-site top-level POST: Lax flavours do not send.
    assert_eq!(sent_names(&jar, ctx(true, true, false)), vec!["none"]);
    // Cross-site subresource GET / POST: Lax flavours do not send.
    assert_eq!(sent_names(&jar, ctx(true, false, true)), vec!["none"]);
    assert_eq!(sent_names(&jar, ctx(true, false, false)), vec!["none"]);
}

#[test]
fn same_site_none_is_sent_in_every_context_subject_to_secure() {
    let jar = same_site_jar();
    for context in [
        ctx(true, true, true),
        ctx(true, true, false),
        ctx(true, false, true),
        ctx(true, false, false),
        ctx(false, false, false),
    ] {
        assert!(
            sent_names(&jar, context).contains(&"none"),
            "context {context:?}"
        );
    }
    // The Secure rule still applies to SameSite=None over http.
    let over_http = jar
        .cookie_header_in_context(false, "example.com", "/", t(1_000), ctx(true, true, true))
        .unwrap_or_default();
    assert!(!over_http.contains("none=3"));
    assert!(over_http.contains("lax=2"));
}

#[test]
fn legacy_cookie_header_delegates_with_a_same_site_context() {
    let jar = same_site_jar();
    // No initiator context: everything that matches domain/path/Secure/
    // expiry is sent, exactly as before SameSite enforcement.
    assert_eq!(
        jar.cookie_header(true, "example.com", "/", t(1_000))
            .unwrap(),
        "strict=1; lax=2; none=3; plain=4; weird=5"
    );
    assert_eq!(
        jar.cookies_for_request(true, "example.com", "/", t(1_000))
            .len(),
        5
    );
    // ... and over http the only exclusion is the Secure cookie.
    assert_eq!(
        jar.cookie_header(false, "example.com", "/", t(1_000))
            .unwrap(),
        "strict=1; lax=2; plain=4; weird=5"
    );
}
