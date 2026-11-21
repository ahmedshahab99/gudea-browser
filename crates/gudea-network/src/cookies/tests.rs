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
    // unknown attributes and unknown SameSite values are ignored
    let sc = parse_set_cookie("a=b; Foo=bar; SameSite=weird").unwrap();
    assert_eq!(sc.same_site, None);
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
