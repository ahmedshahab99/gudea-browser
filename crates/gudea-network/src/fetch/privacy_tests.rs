//! Deterministic Privacy Shield enforcement tests for [`super::FetchSession`].
//!
//! Every request goes through an injected transport that counts (or rejects)
//! calls, so a blocked request touching the network is an immediate, visible
//! test failure. No socket is opened and no test reads the wall clock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gudea_privacy::{Action, DecisionReason, ResourceType, RuleSet};

use super::*;
use crate::cache::CacheKey;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn rules(text: &str) -> RuleSet {
    RuleSet::from_text(text).0
}

fn resp(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
    let mut response = Response::new(status, body.to_vec());
    for (name, value) in headers {
        response.headers.insert(*name, *value);
    }
    response
}

/// A scripted transport that counts calls. Running out of canned responses is
/// a typed error rather than a panic, so unexpected extra requests surface as
/// assertion failures.
fn counted(
    responses: Vec<Response>,
) -> (
    impl FnMut(&ParsedUrl, &Request) -> Result<Response, FetchError>,
    Arc<AtomicUsize>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    let sink = Arc::clone(&calls);
    let mut responses = responses.into_iter();
    let transport = move |_url: &ParsedUrl, _request: &Request| {
        sink.fetch_add(1, Ordering::SeqCst);
        responses
            .next()
            .ok_or_else(|| FetchError::Http("unexpected extra request".to_string()))
    };
    (transport, calls)
}

fn calls(counter: &Arc<AtomicUsize>) -> usize {
    counter.load(Ordering::SeqCst)
}

fn session(rule_text: &str) -> FetchSession {
    let mut session = session_in_mode(HttpsFirstMode::Disabled, rule_text);
    session.set_page_host("news.test");
    session
}

fn session_in_mode(mode: HttpsFirstMode, rule_text: &str) -> FetchSession {
    let mut session = FetchSession::with_mode(mode);
    session.set_now(at(1_000));
    session.with_privacy(rules(rule_text))
}

#[test]
fn blocked_request_never_touches_the_transport() {
    let (transport, counter) = counted(vec![resp(200, &[], b"should not happen")]);
    let mut session = session("||tracker.test^\n").with_transport(transport);

    let error = session
        .fetch("https://tracker.test/pixel.js")
        .expect_err("privacy rule must block");

    assert!(matches!(error, FetchError::Blocked { .. }));
    assert_eq!(calls(&counter), 0, "no network call may be made");
}

#[test]
fn blocked_request_reports_rule_id_text_and_url() {
    let (transport, _) = counted(vec![]);
    let mut session = session("! comment\n||ads.test^\n").with_transport(transport);

    let error = session.fetch("https://ads.test/a.js").unwrap_err();
    match error {
        FetchError::Blocked { rule, url } => {
            assert_eq!(url, "https://ads.test/a.js");
            let rule = rule.expect("matched rule must be reported");
            assert_eq!(rule.id, 0);
            assert_eq!(rule.text, "||ads.test^");
        }
        other => panic!("expected Blocked, got {other:?}"),
    }
}

#[test]
fn blocked_error_display_names_the_url_and_rule() {
    let error = FetchError::Blocked {
        rule: Some(BlockedRule {
            id: 3,
            text: "/ads/".to_string(),
        }),
        url: "https://x.test/ads/1.js".to_string(),
    };
    let text = error.to_string();
    assert!(text.contains("https://x.test/ads/1.js"));
    assert!(text.contains("/ads/"));
    assert!(text.contains('3'));
}

#[test]
fn blocked_redirect_target_never_touches_the_transport() {
    let (transport, counter) = counted(vec![resp(
        302,
        &[("Location", "https://tracker.test/pixel")],
        b"",
    )]);
    let mut session = session("||tracker.test^\n").with_transport(transport);

    let error = session
        .fetch("https://news.test/start")
        .expect_err("redirect target must be blocked");

    assert!(matches!(error, FetchError::Blocked { .. }));
    assert_eq!(
        calls(&counter),
        1,
        "only the initial hop may use the transport"
    );
    assert_eq!(session.privacy_decisions().len(), 2);
}

#[test]
fn allowed_redirect_chain_reaches_the_transport_twice() {
    let (transport, counter) = counted(vec![
        resp(302, &[("Location", "https://cdn.test/next")], b""),
        resp(200, &[], b"done"),
    ]);
    let mut session = session("||tracker.test^\n").with_transport(transport);

    let result = session
        .fetch("https://news.test/start")
        .expect("allowed chain");
    assert_eq!(result.body, b"done");
    assert_eq!(result.final_url, "https://cdn.test/next");
    assert_eq!(calls(&counter), 2);
}

#[test]
fn exception_allows_a_url_that_a_plain_rule_blocks() {
    let (transport, counter) = counted(vec![resp(200, &[], b"ok")]);
    let mut session = session("/ads/\n@@||cdn.test/ads/\n").with_transport(transport);

    session
        .fetch("https://cdn.test/ads/logo.js")
        .expect("exception must allow");
    assert_eq!(calls(&counter), 1);
    let decision = &session.privacy_decisions()[0];
    assert!(decision.is_allowed());
    assert_eq!(decision.reason, DecisionReason::AllowedByException);
    assert_eq!(
        decision.matched_rule_text.as_deref(),
        Some("@@||cdn.test/ads/")
    );
}

#[test]
fn important_block_beats_exception_without_a_socket() {
    let (transport, counter) = counted(vec![]);
    let mut session = session("@@/ads/\n/ads/$important\n").with_transport(transport);

    let error = session.fetch("https://news.test/ads/1.js").unwrap_err();
    match error {
        FetchError::Blocked { rule, .. } => {
            assert_eq!(rule.unwrap().text, "/ads/$important");
        }
        other => panic!("expected Blocked, got {other:?}"),
    }
    assert_eq!(calls(&counter), 0);
    assert_eq!(
        session.privacy_decisions()[0].reason,
        DecisionReason::BlockedImportant
    );
}

#[test]
fn resource_type_option_applies_to_fetch_with_type() {
    let (transport_script, script_calls) = counted(vec![]);
    let mut script_session = session("/tracker/$script\n").with_transport(transport_script);
    assert!(matches!(
        script_session.fetch_with_type("https://news.test/tracker/1", ResourceType::Script),
        Err(FetchError::Blocked { .. })
    ));
    assert_eq!(calls(&script_calls), 0);

    let (transport_image, image_calls) = counted(vec![resp(200, &[], b"img")]);
    let mut image_session = session("/tracker/$script\n").with_transport(transport_image);
    image_session
        .fetch_with_type("https://news.test/tracker/1", ResourceType::Image)
        .expect("script-only rule must not block an image");
    assert_eq!(calls(&image_calls), 1);
}

#[test]
fn no_policy_preserves_unfiltered_fetching() {
    let (transport, counter) = counted(vec![resp(200, &[], b"body")]);
    let mut session = FetchSession::with_mode(HttpsFirstMode::Disabled).with_transport(transport);
    session.set_now(at(1_000));
    let result = session
        .fetch("https://news.test/a")
        .expect("unfiltered fetch");
    assert_eq!(result.body, b"body");
    assert_eq!(calls(&counter), 1);
    assert!(session.privacy_rules().is_none());
    assert_eq!(
        session.privacy_decisions()[0].reason,
        DecisionReason::AllowedNoMatch
    );
}

#[test]
fn malformed_rules_are_ignored_but_valid_ones_still_enforce() {
    let (transport, counter) = counted(vec![]);
    let (set, errors) = RuleSet::from_text("||good.test^\n||^\nbroken$nope\n");
    assert_eq!(errors.len(), 2);
    let mut session = FetchSession::with_mode(HttpsFirstMode::Disabled).with_transport(transport);
    session.set_now(at(1_000));
    session.set_privacy(set);

    assert!(matches!(
        session.fetch("https://good.test/x"),
        Err(FetchError::Blocked { .. })
    ));
    assert_eq!(calls(&counter), 0);

    let (transport2, counter2) = counted(vec![resp(200, &[], b"ok")]);
    session = session_in_mode(HttpsFirstMode::Disabled, "||good.test^\n||^\nbroken$nope\n")
        .with_transport(transport2);
    session
        .fetch("https://other.test/x")
        .expect("valid rules only");
    assert_eq!(calls(&counter2), 1);
}

#[test]
fn check_privacy_is_pure_and_reports_the_decision() {
    let session = session("/ads/\n@@/ads/ok.js\n");
    let blocked = session.check_privacy("https://x.test/ads/1.js", ResourceType::Script);
    assert!(blocked.is_blocked());
    assert_eq!(blocked.url, "https://x.test/ads/1.js");
    assert_eq!(blocked.resource_type, ResourceType::Script);
    assert_eq!(blocked.matched_rule_text.as_deref(), Some("/ads/"));

    let allowed = session.check_privacy("https://x.test/ads/ok.js", ResourceType::Script);
    assert!(allowed.is_allowed());
    assert_eq!(allowed.reason, DecisionReason::AllowedByException);
    assert!(session.privacy_decisions().is_empty(), "check must not log");
}

#[test]
fn enforce_logs_allowed_and_blocked_decisions_in_order() {
    let (transport, _) = counted(vec![resp(200, &[], b"ok")]);
    let mut session = session("||tracker.test^\n").with_transport(transport);
    session
        .fetch("https://news.test/a")
        .expect("first fetch allowed");
    let _ = session.fetch("https://tracker.test/b");

    let log = session.privacy_decisions();
    assert_eq!(log.len(), 2);
    assert!(log[0].is_allowed());
    assert_eq!(log[0].url, "https://news.test/a");
    assert!(log[1].is_blocked());
    assert_eq!(log[1].url, "https://tracker.test/b");
}

#[test]
fn take_privacy_decisions_drains_the_log() {
    let (transport, _) = counted(vec![resp(200, &[], b"ok")]);
    let mut session = session("||tracker.test^\n").with_transport(transport);
    session.fetch("https://news.test/a").unwrap();
    assert_eq!(session.take_privacy_decisions().len(), 1);
    assert!(session.privacy_decisions().is_empty());
}

#[test]
fn blocked_url_is_not_served_from_a_fresh_cache_entry() {
    let now = at(1_000);
    let mut cached = Response::new(200, b"cached".to_vec());
    cached.headers.insert("Cache-Control", "max-age=3600");
    let (transport, counter) = counted(vec![]);
    let mut session = session("||cached.test^\n").with_transport(transport);
    session.cache_mut().insert(
        CacheKey::new(&Method::Get, "https://cached.test/a"),
        &cached,
        now,
    );

    assert!(matches!(
        session.fetch("https://cached.test/a"),
        Err(FetchError::Blocked { .. })
    ));
    assert_eq!(calls(&counter), 0);
}

#[test]
fn http_url_cannot_bypass_a_rule_via_https_upgrade() {
    let (transport, counter) = counted(vec![]);
    let mut session =
        session_in_mode(HttpsFirstMode::Optional, "||insecure.test^\n").with_transport(transport);

    let error = session.fetch("http://insecure.test/a").unwrap_err();
    assert!(matches!(error, FetchError::Blocked { .. }));
    assert_eq!(calls(&counter), 0);
}

#[test]
fn upgraded_https_target_is_also_checked() {
    let (transport, counter) = counted(vec![]);
    // An exact-URL rule that only matches the upgraded https form: the
    // caller-supplied http URL is allowed, so the loop must re-check the
    // upgraded target before any socket is used.
    let mut session = session_in_mode(HttpsFirstMode::Optional, "|https://secure.test/a|\n")
        .with_transport(transport);

    let error = session.fetch("http://secure.test/a").unwrap_err();
    assert!(matches!(error, FetchError::Blocked { .. }));
    assert_eq!(calls(&counter), 0);
    let urls: Vec<&str> = session
        .privacy_decisions()
        .iter()
        .map(|d| d.url.as_str())
        .collect();
    assert!(urls.contains(&"https://secure.test/a"));
}

#[test]
fn page_host_drives_third_party_matching() {
    let (transport_first, calls_first) = counted(vec![resp(200, &[], b"ok")]);
    let mut first = session_in_mode(HttpsFirstMode::Disabled, "/pixel/$third-party\n")
        .with_transport(transport_first);
    first.set_page_host("cdn.test");
    first
        .fetch("https://cdn.test/pixel/1")
        .expect("first party allowed");
    assert_eq!(calls(&calls_first), 1);

    let (transport_third, calls_third) = counted(vec![]);
    let mut third = session_in_mode(HttpsFirstMode::Disabled, "/pixel/$third-party\n")
        .with_transport(transport_third);
    third.set_page_host("news.test");
    assert!(matches!(
        third.fetch("https://cdn.test/pixel/1"),
        Err(FetchError::Blocked { .. })
    ));
    assert_eq!(calls(&calls_third), 0);
}

#[test]
fn page_host_drives_domain_option_matching() {
    let (transport, counter) = counted(vec![]);
    let mut session = session_in_mode(HttpsFirstMode::Disabled, "/widget/$domain=shop.test\n")
        .with_transport(transport);
    session.set_page_host("www.shop.test");
    assert!(matches!(
        session.fetch("https://cdn.test/widget/1"),
        Err(FetchError::Blocked { .. })
    ));
    assert_eq!(calls(&counter), 0);
    assert_eq!(session.page_host(), Some("www.shop.test"));
}

#[test]
fn clearing_privacy_restores_unfiltered_fetching() {
    let (transport, counter) = counted(vec![resp(200, &[], b"ok")]);
    let mut session = session("||tracker.test^\n").with_transport(transport);
    session.clear_privacy();
    session
        .fetch("https://tracker.test/a")
        .expect("no rules means allowed");
    assert_eq!(calls(&counter), 1);
    assert!(session.privacy_rules().is_none());
}

#[test]
fn blocked_checks_happen_before_a_panicking_transport() {
    let transport = |_url: &ParsedUrl, _request: &Request| -> Result<Response, FetchError> {
        panic!("the transport must never be called for a blocked URL")
    };
    let mut session = session("||block.test^\n").with_transport(transport);
    assert!(matches!(
        session.fetch("https://block.test/x"),
        Err(FetchError::Blocked { .. })
    ));
}

#[test]
fn empty_rule_set_allows_everything_without_a_rule() {
    let session = FetchSession::new().with_privacy(RuleSet::default());
    let decision = session.check_privacy("https://any.test/x", ResourceType::Document);
    assert_eq!(decision.action, Action::Allow);
    assert_eq!(decision.reason, DecisionReason::AllowedNoMatch);
    assert_eq!(decision.matched_rule, None);
}
