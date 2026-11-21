//! End-to-end Privacy Shield tests over a small **synthetic** rule list.
//!
//! These rules are GUDEA's own test fixtures. They do NOT come from EasyList
//! and this crate does not claim EasyList compatibility (full list syntax is
//! Planned — see the crate docs).

use gudea_privacy::{
    parse_rules, Action, Combinator, DecisionReason, Element, Request, ResourceType, RuleSet,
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
    assert!(
        errors.is_empty(),
        "synthetic list must parse cleanly: {:?}",
        errors
    );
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
    let d = set.check(&req(
        "https://sub.tracker.test/t.js",
        ResourceType::Script,
        "news.test",
    ));
    assert_eq!(d.action, Action::Block);
    assert_eq!(d.reason, DecisionReason::Blocked);
    assert_eq!(d.matched_rule, Some(0));
    assert_eq!(d.matched_rule_text.as_deref(), Some("||tracker.test^"));
}

#[test]
fn third_party_option_gates_ads_rule() {
    let set = ruleset();
    let third = set.check(&req(
        "https://ads.example.com/a.js",
        ResourceType::Script,
        "other.test",
    ));
    assert_eq!(third.action, Action::Block);
    let first = set.check(&req(
        "https://ads.example.com/a.js",
        ResourceType::Script,
        "www.example.com",
    ));
    assert_eq!(first.action, Action::Allow);
    assert_eq!(first.reason, DecisionReason::AllowedNoMatch);
}

#[test]
fn exception_beats_block_for_allowed_ad_path() {
    let set = ruleset();
    // @@||cdn.ok.test/ads/$image allows this image fetch that the wildcard
    // gif / tracker rules would otherwise contest; the exception wins.
    let d = set.check(&req(
        "https://cdn.ok.test/ads/ban.png",
        ResourceType::Image,
        "news.test",
    ));
    assert_eq!(d.action, Action::Allow);
    assert_eq!(d.reason, DecisionReason::AllowedByException);
}

#[test]
fn important_block_beats_exception() {
    let set = ruleset();
    let d = set.check(&req(
        "https://malware.test/x.js",
        ResourceType::Script,
        "malware.test",
    ));
    assert_eq!(d.action, Action::Block);
    assert_eq!(d.reason, DecisionReason::BlockedImportant);
}

#[test]
fn domain_option_on_page_host() {
    let set = ruleset();
    let on_shop = set.check(&req(
        "https://cdn.test/widget.js",
        ResourceType::Script,
        "shop.test",
    ));
    assert_eq!(on_shop.action, Action::Block);
    let on_old = set.check(&req(
        "https://cdn.test/widget.js",
        ResourceType::Script,
        "old.shop.test",
    ));
    assert_eq!(on_old.action, Action::Allow);
    let on_other = set.check(&req(
        "https://cdn.test/widget.js",
        ResourceType::Script,
        "blog.test",
    ));
    assert_eq!(on_other.action, Action::Allow);
}

#[test]
fn negated_domain_option_applies_to_first_party_only() {
    let set = ruleset();
    let first = set.check(&req(
        "https://metrics.test/m",
        ResourceType::Xhr,
        "metrics.test",
    ));
    assert_eq!(first.action, Action::Block);
    let third = set.check(&req(
        "https://metrics.test/m",
        ResourceType::Xhr,
        "news.test",
    ));
    assert_eq!(third.action, Action::Allow);
}

#[test]
fn media_type_and_domain_combine() {
    let set = ruleset();
    let media = set.check(&req(
        "https://v.test/video/1.mp4",
        ResourceType::Media,
        "site.test",
    ));
    assert_eq!(media.action, Action::Block);
    let on_news = set.check(&req(
        "https://v.test/video/1.mp4",
        ResourceType::Media,
        "news.test",
    ));
    assert_eq!(on_news.action, Action::Allow);
    let script = set.check(&req(
        "https://v.test/video/1.mp4",
        ResourceType::Script,
        "site.test",
    ));
    assert_eq!(script.action, Action::Allow);
}

#[test]
fn wildcard_gif_rule_matches() {
    let set = ruleset();
    let d = set.check(&req(
        "https://x.test/pixel/track.gif",
        ResourceType::Image,
        "x.test",
    ));
    assert_eq!(d.action, Action::Block);
    let no = set.check(&req(
        "https://x.test/pixel/track.png",
        ResourceType::Image,
        "x.test",
    ));
    assert_eq!(no.action, Action::Allow);
}

#[test]
fn matching_rules_lists_all_hits_for_dashboard() {
    let set = ruleset();
    // ||tracker.test^ (id 0) and /pixel/*.gif (id 2) can both match.
    let ids = set.matching_rules(&req(
        "https://tracker.test/pixel/a.gif",
        ResourceType::Image,
        "site.test",
    ));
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

// ----- New end-to-end coverage -----

#[test]
fn synthetic_list_regression_all_existing_decisions() {
    let set = ruleset();
    let cases = [
        (
            "https://sub.tracker.test/t.js",
            ResourceType::Script,
            "news.test",
            Action::Block,
        ),
        (
            "https://ads.example.com/a.js",
            ResourceType::Script,
            "other.test",
            Action::Block,
        ),
        (
            "https://ads.example.com/a.js",
            ResourceType::Script,
            "www.example.com",
            Action::Allow,
        ),
        (
            "https://cdn.ok.test/ads/ban.png",
            ResourceType::Image,
            "news.test",
            Action::Allow,
        ),
        (
            "https://malware.test/x.js",
            ResourceType::Script,
            "malware.test",
            Action::Block,
        ),
        (
            "https://x.test/pixel/track.gif",
            ResourceType::Image,
            "x.test",
            Action::Block,
        ),
    ];
    for (url, rt, page, expected) in cases {
        assert_eq!(set.check(&req(url, rt, page)).action, expected, "{url}");
    }
}

#[test]
fn tilde_domain_option_end_to_end() {
    let (set, errors) = RuleSet::from_text("/widget.js$~domain=allowed.test\n");
    assert!(errors.is_empty());
    assert_eq!(
        set.check(&req(
            "https://cdn.test/widget.js",
            ResourceType::Script,
            "allowed.test"
        ))
        .action,
        Action::Allow
    );
    assert_eq!(
        set.check(&req(
            "https://cdn.test/widget.js",
            ResourceType::Script,
            "www.allowed.test"
        ))
        .action,
        Action::Allow
    );
    assert_eq!(
        set.check(&req(
            "https://cdn.test/widget.js",
            ResourceType::Script,
            "other.test"
        ))
        .action,
        Action::Block
    );
}

#[test]
fn wildcard_and_boundary_regression_end_to_end() {
    let (set, errors) = RuleSet::from_text("/pixel/*.gif\nad^banner\n|https://exact.test/x.js|\n");
    assert!(errors.is_empty());
    assert_eq!(
        set.check(&req(
            "https://x.test/pixel/a/b/track.gif",
            ResourceType::Image,
            "x.test"
        ))
        .action,
        Action::Block
    );
    assert_eq!(
        set.check(&req(
            "https://x.test/ad/banner/1.js",
            ResourceType::Script,
            "x.test"
        ))
        .action,
        Action::Block
    );
    assert_eq!(
        set.check(&req(
            "https://x.test/ad-banner/1.js",
            ResourceType::Script,
            "x.test"
        ))
        .action,
        Action::Allow
    );
    assert_eq!(
        set.check(&req(
            "https://exact.test/x.js",
            ResourceType::Script,
            "x.test"
        ))
        .action,
        Action::Block
    );
    assert_eq!(
        set.check(&req(
            "https://exact.test/x.js?v=2",
            ResourceType::Script,
            "x.test"
        ))
        .action,
        Action::Allow
    );
}

#[test]
fn exception_override_regression_end_to_end() {
    let (set, errors) = RuleSet::from_text("/ads/\n@@/ads/$domain=ok.test\n/ads/$important\n");
    assert!(errors.is_empty());
    let d = set.check(&req(
        "https://cdn.test/ads/1.js",
        ResourceType::Script,
        "ok.test",
    ));
    assert_eq!(d.action, Action::Block);
    assert_eq!(d.reason, DecisionReason::BlockedImportant);
    assert_eq!(d.matched_rule_text.as_deref(), Some("/ads/$important"));

    let (without_important, errors) = RuleSet::from_text("/ads/\n@@/ads/$domain=ok.test\n");
    assert!(errors.is_empty());
    let d = without_important.check(&req(
        "https://cdn.test/ads/1.js",
        ResourceType::Script,
        "ok.test",
    ));
    assert_eq!(d.reason, DecisionReason::AllowedByException);
}

#[test]
fn element_combinators_end_to_end() {
    let (set, errors) = RuleSet::from_text(
        "example.com##div.content > .ad\nexample.com##main .promo\nexample.com#@#main .promo\n",
    );
    assert!(errors.is_empty());

    let parent = Element::new("div", None, &["content"]);
    let ancestors = [parent];
    let child = Element::with_ancestors("span", None, &["ad"], &ancestors);
    let d = set.check_element("https://example.com/p", &child);
    assert_eq!(d.action, Action::Block);
    assert_eq!(
        d.matched_rule_text.as_deref(),
        Some("example.com##div.content > .ad")
    );

    // The descendant hide is overridden by its # @ # exception.
    let main = Element::new("main", None, &[]);
    let ancestors = [main];
    let nested = Element::with_ancestors("p", None, &["promo"], &ancestors);
    let d = set.check_element("https://example.com/p", &nested);
    assert_eq!(d.action, Action::Allow);
    assert_eq!(d.reason, DecisionReason::AllowedByException);
}

#[test]
fn selector_combinator_tokens_are_exposed() {
    let (set, errors) = RuleSet::from_text("##div.content > .ad\n");
    assert!(errors.is_empty());
    let rule = set.rule(0).unwrap();
    let element = rule.element.as_ref().unwrap();
    assert_eq!(element.selectors.len(), 2);
    assert_eq!(element.selectors[0].combinator, Combinator::Root);
    assert_eq!(element.selectors[1].combinator, Combinator::Child);
    assert_eq!(element.groups, vec![(0, 2)]);
}

// ----- Decision API used by the network/browser integration layer -----

#[test]
fn decision_predicates_match_the_action() {
    let (set, errors) = RuleSet::from_text("||block.test^\n@@||allow.test^\n");
    assert!(errors.is_empty());
    let blocked = set.check(&req(
        "https://block.test/x.js",
        ResourceType::Script,
        "site.test",
    ));
    assert!(blocked.is_blocked());
    assert!(!blocked.is_allowed());
    assert_eq!(blocked.matched_rule_text.as_deref(), Some("||block.test^"));

    let allowed = set.check(&req(
        "https://allow.test/x.js",
        ResourceType::Script,
        "site.test",
    ));
    assert!(allowed.is_allowed());
    assert!(!allowed.is_blocked());
    assert_eq!(allowed.reason, DecisionReason::AllowedByException);

    let no_match = set.check(&req(
        "https://other.test/x.js",
        ResourceType::Script,
        "site.test",
    ));
    assert!(no_match.is_allowed());
    assert_eq!(no_match.matched_rule, None);
}

#[test]
fn element_decision_reports_the_hiding_rule_text() {
    let (set, errors) = RuleSet::from_text("example.test##.ad\n");
    assert!(errors.is_empty());
    let d = set.check_element(
        "https://www.example.test/page",
        &Element::new("div", None, &["ad"]),
    );
    assert!(d.is_blocked());
    assert_eq!(d.matched_rule, Some(0));
    assert_eq!(d.matched_rule_text.as_deref(), Some("example.test##.ad"));
}

#[test]
fn malformed_rules_do_not_take_down_valid_ones() {
    let (set, errors) = RuleSet::from_text("||good.test^\n||^\n@@\n");
    assert!(!errors.is_empty(), "malformed lines must be reported");
    assert_eq!(set.len(), 1);
    assert!(set
        .check(&req(
            "https://good.test/x.js",
            ResourceType::Script,
            "site.test"
        ))
        .is_blocked());
    assert!(set
        .check(&req(
            "https://evil.test/x.js",
            ResourceType::Script,
            "site.test"
        ))
        .is_allowed());
}
