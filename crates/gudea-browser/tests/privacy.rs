//! Privacy Shield integration tests for the render pipeline.
//!
//! All inputs are inline strings or temporary files; no sockets, no filter
//! list downloads, no JavaScript injection. Every assertion is deterministic.

use std::path::PathBuf;

use gudea_browser::{
    hide_elements_in_source, render_html_source, render_html_source_with_privacy, PrivacyPolicy,
};
use gudea_privacy::DecisionReason;

const PAGE: &str = "https://example.test/page.html";

fn policy(rules: &str) -> PrivacyPolicy {
    PrivacyPolicy::from_text(rules, PAGE)
}

fn temp_file(name: &str, contents: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("gudea-privacy-{}-{name}.txt", std::process::id()));
    std::fs::write(&path, contents).expect("write temp blocklist");
    path
}

#[test]
fn policy_from_text_compiles_and_reports_parse_errors() {
    let p = policy("||tracker.test^\n! a comment\n##.ad\n");
    assert_eq!(p.parse_errors().len(), 0);
    assert_eq!(p.rules().len(), 2);
    assert_eq!(p.page_url(), PAGE);
    assert!(!p.rules().is_empty());
}

#[test]
fn malformed_rules_are_ignored_and_reported() {
    let p = policy("##.ad\n||^\nbroken$nope\n");
    assert_eq!(p.parse_errors().len(), 2);
    assert_eq!(p.rules().len(), 1);
    let html = "<html><body><div class=\"ad\">HIDDEN</div><p>VISIBLE</p></body></html>";
    let out = hide_elements_in_source(html, &p);
    assert!(!out.contains("HIDDEN"));
    assert!(out.contains("VISIBLE"));
}

#[test]
fn element_hiding_changes_the_serialized_dom() {
    let html = "<html><body><div class=\"ad\">BANNER</div><p>KEEP</p></body></html>";
    let plain = hide_elements_in_source(html, &policy(""));
    assert!(plain.contains("BANNER"));

    let hidden = hide_elements_in_source(html, &policy("##.ad\n"));
    assert!(
        !hidden.contains("BANNER"),
        "element must be removed: {hidden}"
    );
    assert!(hidden.contains("KEEP"));
}

#[test]
fn element_hiding_respects_a_domain_exception() {
    let html = "<html><body><div class=\"ad\">BANNER</div><p>KEEP</p></body></html>";
    let p = policy("example.test##.ad\nexample.test#@#.ad\n");
    let out = hide_elements_in_source(html, &p);
    assert!(
        out.contains("BANNER"),
        "exception must keep the element visible"
    );
}

#[test]
fn important_hide_beats_a_domain_exception() {
    let html = "<html><body><div class=\"ad\">BANNER</div><p>KEEP</p></body></html>";
    let p = policy("example.test##.ad\nexample.test#@#.ad\nexample.test##.ad$important\n");
    let out = hide_elements_in_source(html, &p);
    assert!(!out.contains("BANNER"), "important rule must win");
}

#[test]
fn element_hiding_is_scoped_to_the_page_url() {
    let html = "<html><body><div class=\"ad\">BANNER</div></body></html>";
    let rule = "example.test##.ad\n";

    let on_page = PrivacyPolicy::from_text(rule, PAGE);
    assert!(!hide_elements_in_source(html, &on_page).contains("BANNER"));

    let elsewhere = PrivacyPolicy::from_text(rule, "https://other.test/page.html");
    assert!(hide_elements_in_source(html, &elsewhere).contains("BANNER"));
}

#[test]
fn child_combinator_hiding_uses_dom_ancestors() {
    let html = "<html><body><div class=\"content\"><span class=\"ad\">NESTED</span></div>\
                <span class=\"ad\">OUTSIDE</span></body></html>";
    let p = policy("example.test##div.content > .ad\n");
    let out = hide_elements_in_source(html, &p);
    assert!(!out.contains("NESTED"), "child selector must match");
    assert!(out.contains("OUTSIDE"), "unrelated span must stay");
}

#[test]
fn descendant_combinator_hiding_uses_dom_ancestors() {
    let html = "<html><body><main><div><p class=\"promo\">DEEP</p></div></main>\
                <p class=\"promo\">SHALLOW</p></body></html>";
    let p = policy("example.test##main .promo\n");
    let out = hide_elements_in_source(html, &p);
    assert!(!out.contains("DEEP"));
    assert!(out.contains("SHALLOW"));
}

#[test]
fn render_with_privacy_reports_hidden_elements_and_serialized_dom() {
    let html = "<html><body><div class=\"ad\">BANNER</div><p>KEEP</p></body></html>";
    let result = render_html_source_with_privacy(html, 640, &policy("##.ad\n"))
        .expect("render with privacy");
    assert_eq!(result.hidden_elements, 1);
    assert!(!result.serialized_dom.contains("BANNER"));
    assert!(result.serialized_dom.contains("KEEP"));
    assert!(result.page.elements > 0);
    assert!(result.script_errors.is_empty());
}

#[test]
fn absent_policy_preserves_the_dom_and_render_output() {
    let html = "<html><body><div class=\"ad\">BANNER</div><p>KEEP</p></body></html>";

    let with_empty =
        render_html_source_with_privacy(html, 640, &policy("")).expect("render with empty policy");
    assert_eq!(with_empty.hidden_elements, 0);
    assert!(with_empty.serialized_dom.contains("BANNER"));
    assert!(with_empty.blocked_requests.is_empty());
    assert!(with_empty.request_decisions.is_empty());

    let default = render_html_source(html, 640).expect("default render");
    assert_eq!(with_empty.page.elements, default.elements);
    assert_eq!(with_empty.page.canvas.width(), default.canvas.width());
    assert_eq!(with_empty.page.canvas.height(), default.canvas.height());
    assert_eq!(with_empty.page.canvas.pixels(), default.canvas.pixels());
}

#[test]
fn blocked_subresources_are_reported_as_data() {
    let html = "<html><body>\
        <img src=\"https://tracker.test/pixel.gif\">\
        <script src=\"https://cdn.test/app.js\"></script>\
        </body></html>";
    let result =
        render_html_source_with_privacy(html, 640, &policy("||tracker.test^\n")).expect("render");

    assert_eq!(result.request_decisions.len(), 2);
    assert_eq!(result.blocked_requests.len(), 1);
    let blocked = &result.blocked_requests[0];
    assert_eq!(blocked.url, "https://tracker.test/pixel.gif");
    assert!(blocked.is_blocked());
    assert_eq!(blocked.reason, DecisionReason::Blocked);
    assert_eq!(
        blocked.matched_rule_text.as_deref(),
        Some("||tracker.test^")
    );
    assert!(result.request_decisions.iter().any(|d| d.is_allowed()));
}

#[test]
fn exception_rule_prevents_a_blocked_report() {
    let html = "<html><body><img src=\"https://cdn.test/ads/logo.png\"></body></html>";
    let result = render_html_source_with_privacy(html, 640, &policy("/ads/\n@@||cdn.test/ads/\n"))
        .expect("render");
    assert!(result.blocked_requests.is_empty());
    assert_eq!(result.request_decisions.len(), 1);
    assert_eq!(
        result.request_decisions[0].reason,
        DecisionReason::AllowedByException
    );
}

#[test]
fn relative_subresource_urls_use_the_policy_page_host() {
    let html = "<html><body><img src=\"/pixel/track.gif\"></body></html>";
    let rules = "/pixel/$domain=shop.test\n";

    let on_shop = PrivacyPolicy::from_text(rules, "https://shop.test/page.html");
    let first = render_html_source_with_privacy(html, 640, &on_shop).expect("render");
    assert_eq!(first.blocked_requests.len(), 1);
    assert_eq!(
        first.request_decisions[0].url,
        "https://shop.test/pixel/track.gif"
    );

    let elsewhere = PrivacyPolicy::from_text(rules, "https://other.test/page.html");
    let third = render_html_source_with_privacy(html, 640, &elsewhere).expect("render");
    assert!(third.blocked_requests.is_empty());
}

#[test]
fn non_network_urls_are_not_classified_as_requests() {
    let html = "<html><body>\
        <img src=\"data:image/png;base64,AAAA\">\
        <a href=\"https://link.test/\">link</a>\
        </body></html>";
    let result =
        render_html_source_with_privacy(html, 640, &policy("||link.test^\n")).expect("render");
    assert!(result.request_decisions.is_empty());
    assert!(result.blocked_requests.is_empty());
}

#[test]
fn policy_from_file_loads_rules_and_reports_missing_files() {
    let path = temp_file("rules", "##.ad\n||tracker.test^\n");
    let loaded = PrivacyPolicy::from_file(&path, PAGE).expect("load blocklist");
    assert!(loaded.parse_errors().is_empty());
    assert_eq!(loaded.rules().len(), 2);
    let html = "<html><body><div class=\"ad\">BANNER</div></body></html>";
    assert!(!hide_elements_in_source(html, &loaded).contains("BANNER"));

    let missing = PathBuf::from(format!(
        "{}/definitely-missing-gudea-blocklist-{}",
        std::env::temp_dir().display(),
        std::process::id()
    ));
    assert!(PrivacyPolicy::from_file(&missing, PAGE).is_err());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn policy_check_request_is_pure_and_reports_the_rule() {
    let p = policy("||tracker.test^\n@@||cdn.test/\n");
    let blocked = p.check_request(
        "https://tracker.test/x.js",
        gudea_privacy::ResourceType::Script,
    );
    assert!(blocked.is_blocked());
    assert_eq!(
        blocked.matched_rule_text.as_deref(),
        Some("||tracker.test^")
    );
    let allowed = p.check_request("https://cdn.test/x.js", gudea_privacy::ResourceType::Script);
    assert!(allowed.is_allowed());
    assert_eq!(allowed.reason, DecisionReason::AllowedByException);
}
