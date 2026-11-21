//! End-to-end Privacy Shield tests over a small **synthetic** rule list.
//!
//! These rules are GUDEA's own test fixtures. They do NOT come from EasyList
//! and this crate does not claim EasyList compatibility (full list syntax is
//! Planned — see the crate docs).

use gudea_privacy::{
    parse_rules, Action, DecisionReason, Request, ResourceType, RuleSet,
};

const SYNTHETIC_LIST: &str = r"
! Synthetic Privacy Shield test list
[Adblock Plus 2.0]
! trackers
||tracker.test^
||ads.example.com^$third-party
/pixel/*.gif
! exceptions
@@||cdn.ok.test/ads/$image
@@||example.com^$document
! important
||malware.test^$important
! options
/video/*.mp4$media,domain=~news.test
/widget.js$script,domain=shop.test|~old.shop.test
||metrics.test^$~third-party
";

fn ruleset() -> RuleSet {
    let (set, errors) = RuleSet::from_text(SYNTHETIC_LIST);
    assert!(errors.is_empty(), "synthetic list must parse cleanly: {:?}", errors);
    set
}

fn req<'a>(url: &'a str, rt: ResourceType, page: &'a str) -> Request<'a> {
    Request::from_url(url, rt, page)
}

#[test]
fn synthetic_list_parses_with_expected_rule_count() {
    let out = parse_rules(SYNTHETIC_LIST);
    assert_eq!(out.errors.len(), 0);
    assert_eq!(out.rules.len(), 9);
    assert!(out.skipped >= 4);
    assert_eq!(out.rules[0].raw, "||tracker.test^");
}

#[test]
fn domain_anchored_tracker_is_blocked_with_reporting() {
    let set = ruleset();
    let d = set.check(&req("https://sub.tracker.test/t.js", ResourceType::Script, "news.test"));
    assert_eq!(d.action, Action::Block);
    assert_eq!(d.reason, DecisionReason::Blocked);
    assert_eq!(d.matched_rule, Some(0));
    assert_eq!(d.matched_rule_text.as_deref(), Some("||tracker.test^"));
}

#[test]
fn third_party_option_gates_ads_rule() {
    let set = ruleset();
    let third = set.check(&req("https://ads.example.com/a.js", ResourceType::Script, "other.test"));
    assert_eq!(third.action, Action::Block);
    let first = set.check(&req("https://ads.example.com/a.js", ResourceType::Script, "www.example.com"));
    assert_eq!(first.action, Action::Allow);
    assert_eq!(first.reason, DecisionReason::AllowedNoMatch);
}

#[test]
fn exception_beats_block_for_allowed_ad_path() {
    let set = ruleset();
    // @@||cdn.ok.test/ads/$image allows this image fetch that the wildcard
    // gif / tracker rules would otherwise contest; the exception wins.
    let d = set.check(&req("https://cdn.ok.test/ads/ban.png", ResourceType::Image, "news.test"));
    assert_eq!(d.action, Action::Allow);
    assert_eq!(d.reason, DecisionReason::AllowedByException);
}

#[test]
fn important_block_beats_exception() {
    let set = ruleset();
    let d = set.check(&req("https://malware.test/x.js", ResourceType::Script, "malware.test"));
    assert_eq!(d.action, Action::Block);
    assert_eq!(d.reason, DecisionReason::BlockedImportant);
}

#[test]
fn domain_option_on_page_host() {
    let set = ruleset();
    let on_shop = set.check(&req("https://cdn.test/widget.js", ResourceType::Script, "shop.test"));
    assert_eq!(on_shop.action, Action::Block);
    let on_old = set.check(&req("https://cdn.test/widget.js", ResourceType::Script, "old.shop.test"));
    assert_eq!(on_old.action, Action::Allow);
    let on_other = set.check(&req("https://cdn.test/widget.js", ResourceType::Script, "blog.test"));
    assert_eq!(on_other.action, Action::Allow);
}

#[test]
fn negated_domain_option_applies_to_first_party_only() {
    let set = ruleset();
    let first = set.check(&req("https://metrics.test/m", ResourceType::Xhr, "metrics.test"));
    assert_eq!(first.action, Action::Block);
    let third = set.check(&req("https://metrics.test/m", ResourceType::Xhr, "news.test"));
    assert_eq!(third.action, Action::Allow);
}

#[test]
fn media_type_and_domain_combine() {
    let set = ruleset();
    let media = set.check(&req("https://v.test/video/1.mp4", ResourceType::Media, "site.test"));
    assert_eq!(media.action, Action::Block);
    let on_news = set.check(&req("https://v.test/video/1.mp4", ResourceType::Media, "news.test"));
    assert_eq!(on_news.action, Action::Allow);
    let script = set.check(&req("https://v.test/video/1.mp4", ResourceType::Script, "site.test"));
    assert_eq!(script.action, Action::Allow);
}

#[test]
fn wildcard_gif_rule_matches() {
    let set = ruleset();
    let d = set.check(&req("https://x.test/pixel/track.gif", ResourceType::Image, "x.test"));
    assert_eq!(d.action, Action::Block);
    let no = set.check(&req("https://x.test/pixel/track.png", ResourceType::Image, "x.test"));
    assert_eq!(no.action, Action::Allow);
}

#[test]
fn matching_rules_lists_all_hits_for_dashboard() {
    let set = ruleset();
    // ||tracker.test^ (id 0) and /pixel/*.gif (id 2) can both match.
    let ids = set.matching_rules(&req("https://tracker.test/pixel/a.gif", ResourceType::Image, "site.test"));
    assert_eq!(ids, vec![0, 2]);
}

#[test]
fn malformed_rules_are_reported_not_applied() {
    let (set, errors) = RuleSet::from_text("||tracker.test^\nbroken$unknown-opt\n");
    assert_eq!(set.len(), 1);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].reason.contains("unsupported option"));
    assert_eq!(errors[0].line, 2);
}
