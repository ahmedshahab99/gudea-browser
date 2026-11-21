//! Request matching and the block/allow decision engine.
//!
//! # Decision precedence (**Implemented and tested**)
//!
//! Given the set of rules that match a request, the decision is:
//!
//! 1. If any **blocking rule with `$important`** matches → **Block**
//!    (`DecisionReason::BlockedImportant`). `$important` blocking rules beat
//!    `@@` exception rules.
//! 2. Else, if any **exception rule (`@@`)** matches → **Allow**
//!    (`DecisionReason::AllowedByException`). Exceptions beat plain blocking
//!    rules.
//! 3. Else, if any **blocking rule** matches → **Block**
//!    (`DecisionReason::Blocked`).
//! 4. Else → **Allow** (`DecisionReason::AllowedNoMatch`).
//!
//! When several rules of the winning class match, the one with the lowest
//! rule id (source order) is reported. The full matching set is available
//! via [`RuleSet::matching_rules`] for the future privacy dashboard.
//!
//! # What "matches" means
//!
//! A rule matches a request when (a) its pattern matches (see
//! [`crate::rules::Pattern`] for the URL-matching semantics) and (b) all of
//! its options agree with the request: resource-type list, `~type`
//! exclusions, `third-party`/`~third-party`, and `domain=` include/exclude
//! (checked against the **page** host).
//!
//! # Matcher structure and complexity (**Implemented and tested**)
//!
//! [`RuleSet::compile`] indexes rules instead of scanning them linearly:
//!
//! * **Domain-anchored rules** (`||host`) go into a hash map keyed by the
//!   lower-cased host. A request walks its host's label suffixes
//!   (`a.b.example.com` → `a.b.example.com`, `b.example.com`, `example.com`,
//!   `com`), one hash lookup each: **O(L)** lookups, L = label count.
//! * **All other rules** go into a hash map keyed by their *mandatory
//!   literal* (the longest literal segment, a necessary substring of any
//!   matching URL — see [`crate::rules::Pattern::mandatory_literal`]). A
//!   request runs one substring scan per bucket key as a pre-filter and only
//!   then runs the full pattern match on surviving candidates.
//!
//! Worst case per request is **O(L + B·U + C·W)** where U = URL length,
//! B = literal buckets, C = candidates passing the pre-filter, and W = the
//! memoized wildcard match (O(pattern segments × URL length) in the worst
//! case, near-linear in practice). Rule ids let the dashboard report exactly
//! which rule fired.

use crate::classify::{self, ResourceType};
use crate::rules::{Pattern, Rule, Segment};
use std::collections::{HashMap, HashSet};

/// Everything the decision engine needs to know about one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    /// Full request URL.
    pub url: &'a str,
    /// Kind of resource being fetched.
    pub resource_type: ResourceType,
    /// `true` when the request host and the page host differ in registrable
    /// domain (see [`classify::is_third_party`]).
    pub third_party: bool,
    /// Host of the request URL.
    pub request_host: &'a str,
    /// Host of the page that initiated the request.
    pub page_host: &'a str,
}

impl<'a> Request<'a> {
    /// Build a request, deriving `request_host` and `third_party` from the
    /// URLs via [`classify::parse_host`] and [`classify::is_third_party`].
    pub fn from_url(url: &'a str, resource_type: ResourceType, page_host: &'a str) -> Request<'a> {
        let request_host = classify::parse_host(url).unwrap_or("");
        Request {
            url,
            resource_type,
            third_party: classify::is_third_party(request_host, page_host),
            request_host,
            page_host,
        }
    }
}

/// The final verdict for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Block,
    Allow,
}

/// Which precedence class produced the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionReason {
    /// A plain blocking rule matched.
    Blocked,
    /// A blocking rule with `$important` matched (beats exceptions).
    BlockedImportant,
    /// An `@@` exception rule matched (beats plain blocking rules).
    AllowedByException,
    /// No rule matched.
    AllowedNoMatch,
}

/// A block/allow verdict with matched-rule reporting (for the future
/// privacy dashboard: *which* rule fired).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub action: Action,
    pub reason: DecisionReason,
    /// Id of the winning rule, if any.
    pub matched_rule: Option<u32>,
    /// Source text of the winning rule, if any.
    pub matched_rule_text: Option<String>,
}

/// Is `c` a separator for `^` patterns (i.e. *not* ASCII alphanumerics and
/// not `_`, `-`, `.`, `%`)?
fn is_separator_char(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '%')
}

/// Does `segments` match a prefix of `s`?
///
/// With `end_anchor` the match must consume all of `s`. Backtracking over
/// [`Segment::Any`] is memoized on `(segment index, byte position)`, bounding
/// the work at O(segments × s.len()) states.
fn seg_match(segments: &[Segment], s: &str, end_anchor: bool) -> bool {
    let mut visited: HashSet<(usize, usize)> = HashSet::new();
    seg_match_at(segments, s, 0, 0, end_anchor, &mut visited)
}

fn seg_match_at(
    segments: &[Segment],
    s: &str,
    mut seg: usize,
    mut pos: usize,
    end_anchor: bool,
    visited: &mut HashSet<(usize, usize)>,
) -> bool {
    loop {
        if !visited.insert((seg, pos)) {
            return false;
        }
        if seg == segments.len() {
            return !end_anchor || pos == s.len();
        }
        match &segments[seg] {
            Segment::Literal(lit) => {
                if s[pos..].starts_with(lit.as_str()) {
                    seg += 1;
                    pos += lit.len();
                } else {
                    return false;
                }
            }
            Segment::Separator => {
                if pos == s.len() {
                    // '^' also matches end-of-string.
                    seg += 1;
                } else {
                    let c = s[pos..].chars().next().unwrap();
                    if is_separator_char(c) {
                        seg += 1;
                        pos += c.len_utf8();
                    } else {
                        return false;
                    }
                }
            }
            Segment::Any => {
                let mut p = pos;
                loop {
                    if seg_match_at(segments, s, seg + 1, p, end_anchor, visited) {
                        return true;
                    }
                    if p >= s.len() {
                        return false;
                    }
                    p += s[p..].chars().next().unwrap().len_utf8();
                }
            }
        }
    }
}

/// Match `segments` somewhere inside `s` (or at the start when the pattern
/// carries a start anchor).
fn seg_match_anywhere(segments: &[Segment], s: &str, start_anchor: bool, end_anchor: bool) -> bool {
    if segments.is_empty() {
        return !end_anchor || s.is_empty();
    }
    if start_anchor {
        return seg_match(segments, s, end_anchor);
    }
    // Fast path: the pattern must start with this literal.
    if let Some(Segment::Literal(first)) = segments.first() {
        for (pos, _) in s.match_indices(first.as_str()) {
            if seg_match(segments, &s[pos..], end_anchor) {
                return true;
            }
        }
        return false;
    }
    let mut start = 0;
    loop {
        if seg_match(segments, &s[start..], end_anchor) {
            return true;
        }
        if start >= s.len() {
            return false;
        }
        start += s[start..].chars().next().unwrap().len_utf8();
    }
}

/// The part of the URL after the authority (path + query + fragment),
/// starting with `/`, `?` or `#` when present.
fn path_part(url: &str) -> &str {
    let after_scheme = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    match after_scheme.find(['/', '?', '#']) {
        Some(i) => &after_scheme[i..],
        None => "",
    }
}

/// Host suffix match at a label boundary (exact or subdomain),
/// ASCII case-insensitive. `host = "sub.example.com"` matches anchor
/// `"example.com"` but not `"ample.com"`.
pub fn host_matches(host: &str, anchor: &str) -> bool {
    if anchor.is_empty() || host.len() < anchor.len() {
        return false;
    }
    let split = host.len() - anchor.len();
    let (prefix, suffix) = host.split_at(split);
    suffix.eq_ignore_ascii_case(anchor) && (prefix.is_empty() || prefix.ends_with('.'))
}

fn pattern_matches(pattern: &Pattern, url: &str, request_host: &str) -> bool {
    match &pattern.host {
        Some(anchor) => {
            if !host_matches(request_host, anchor) {
                return false;
            }
            let path = path_part(url);
            if pattern.segments.is_empty() {
                return !pattern.end_anchor || path.is_empty();
            }
            seg_match(&pattern.segments, path, pattern.end_anchor)
        }
        None => seg_match_anywhere(
            &pattern.segments,
            url,
            pattern.start_anchor,
            pattern.end_anchor,
        ),
    }
}

fn rule_applies(rule: &Rule, req: &Request<'_>) -> bool {
    let o = &rule.options;
    if !o.types.is_empty() && !o.types.contains(&req.resource_type) {
        return false;
    }
    if o.excluded_types.contains(&req.resource_type) {
        return false;
    }
    if let Some(tp) = o.third_party {
        if req.third_party != tp {
            return false;
        }
    }
    if !o.domain_include.is_empty()
        && !o
            .domain_include
            .iter()
            .any(|d| host_matches(req.page_host, d))
    {
        return false;
    }
    if o
        .domain_exclude
        .iter()
        .any(|d| host_matches(req.page_host, d))
    {
        return false;
    }
    pattern_matches(&rule.pattern, req.url, req.request_host)
}

/// A compiled, indexed rule set — the decision engine.
#[derive(Debug, Default, Clone)]
pub struct RuleSet {
    rules: Vec<Rule>,
    /// Domain-anchored rules keyed by lower-cased anchor host.
    domain_index: HashMap<String, Vec<usize>>,
    /// Pattern rules keyed by their mandatory literal ("" = always a
    /// candidate).
    literal_index: HashMap<String, Vec<usize>>,
}

impl RuleSet {
    /// Compile rules into the indexed matcher.
    pub fn compile(rules: Vec<Rule>) -> RuleSet {
        let mut domain_index: HashMap<String, Vec<usize>> = HashMap::new();
        let mut literal_index: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, rule) in rules.iter().enumerate() {
            match &rule.pattern.host {
                Some(h) => {
                    domain_index
                        .entry(h.to_ascii_lowercase())
                        .or_default()
                        .push(i);
                }
                None => {
                    literal_index
                        .entry(rule.pattern.mandatory_literal().to_string())
                        .or_default()
                        .push(i);
                }
            }
        }
        RuleSet {
            rules,
            domain_index,
            literal_index,
        }
    }

    /// Parse a filter list and compile it in one step. Returns the compiled
    /// set plus one [`crate::rules::RuleParseError`] per malformed rule.
    pub fn from_text(text: &str) -> (RuleSet, Vec<crate::rules::RuleParseError>) {
        let out = crate::rules::parse_rules(text);
        (RuleSet::compile(out.rules), out.errors)
    }

    /// Number of compiled rules.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Look up a rule by id.
    pub fn rule(&self, id: u32) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }

    /// All rules matching this request, in ascending rule-id order
    /// (matched-rule reporting for the future privacy dashboard).
    pub fn matching_rules(&self, req: &Request<'_>) -> Vec<u32> {
        let mut hits: Vec<usize> = Vec::new();
        // Domain-anchored candidates: one hash lookup per host label suffix.
        let host = req.request_host;
        let mut start = 0;
        loop {
            let key = &host[start..];
            if let Some(idxs) = self.domain_index.get(&key.to_ascii_lowercase()) {
                hits.extend_from_slice(idxs);
            }
            match host[start..].find('.') {
                Some(dot) => start += dot + 1,
                None => break,
            }
        }
        // Pattern candidates: one substring pre-filter per literal bucket.
        for (literal, idxs) in &self.literal_index {
            if literal.is_empty() || req.url.contains(literal.as_str()) {
                hits.extend_from_slice(idxs);
            }
        }
        hits.sort_unstable();
        hits.dedup();
        hits.into_iter()
            .filter(|&i| rule_applies(&self.rules[i], req))
            .map(|i| self.rules[i].id)
            .collect()
    }

    /// Decide the fate of one request. See the module docs for the exact
    /// precedence order.
    pub fn check(&self, req: &Request<'_>) -> Decision {
        let ids = self.matching_rules(req);
        let find = |pred: fn(&Rule) -> bool| -> Option<&Rule> {
            ids.iter()
                .filter_map(|id| self.rule(*id))
                .find(|r| pred(r))
        };
        if let Some(rule) = find(|r| !r.exception && r.is_important()) {
            return Decision {
                action: Action::Block,
                reason: DecisionReason::BlockedImportant,
                matched_rule: Some(rule.id),
                matched_rule_text: Some(rule.raw.clone()),
            };
        }
        if let Some(rule) = find(|r| r.exception) {
            return Decision {
                action: Action::Allow,
                reason: DecisionReason::AllowedByException,
                matched_rule: Some(rule.id),
                matched_rule_text: Some(rule.raw.clone()),
            };
        }
        if let Some(rule) = find(|r| !r.exception) {
            return Decision {
                action: Action::Block,
                reason: DecisionReason::Blocked,
                matched_rule: Some(rule.id),
                matched_rule_text: Some(rule.raw.clone()),
            };
        }
        Decision {
            action: Action::Allow,
            reason: DecisionReason::AllowedNoMatch,
            matched_rule: None,
            matched_rule_text: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req<'a>(url: &'a str, page: &'a str) -> Request<'a> {
        Request::from_url(url, ResourceType::Script, page)
    }

    fn set(rules: &str) -> RuleSet {
        RuleSet::from_text(rules).0
    }

    #[test]
    fn plain_substring_matches_and_rejects() {
        let s = set("/banner/\n");
        assert_eq!(s.check(&req("https://x.test/a/banner/1.js", "x.test")).action, Action::Block);
        assert_eq!(s.check(&req("https://x.test/a/b/", "x.test")).action, Action::Allow);
    }

    #[test]
    fn domain_anchor_matches_subdomains_only() {
        let s = set("||example.com^\n");
        assert_eq!(s.check(&req("http://example.com/x.js", "example.com")).reason, DecisionReason::Blocked);
        assert_eq!(s.check(&req("http://sub.example.com/x.js", "example.com")).reason, DecisionReason::Blocked);
        assert_eq!(s.check(&req("http://example.company/x.js", "example.com")).action, Action::Allow);
        assert_eq!(s.check(&req("http://example.com.evil.test/x.js", "example.com")).action, Action::Allow);
        assert_eq!(s.check(&req("http://notexample.com/x.js", "example.com")).action, Action::Allow);
    }

    #[test]
    fn domain_anchor_with_path() {
        let s = set("||example.com/ads/\n");
        assert_eq!(s.check(&req("http://example.com/ads/a.js", "example.com")).action, Action::Block);
        assert_eq!(s.check(&req("http://sub.example.com/ads/a.js", "example.com")).action, Action::Block);
        assert_eq!(s.check(&req("http://example.com/content/a.js", "example.com")).action, Action::Allow);
    }

    #[test]
    fn start_and_end_anchors() {
        let s = set("|https://ok.test/\n");
        assert_eq!(s.check(&req("https://ok.test/a.js", "ok.test")).action, Action::Block);
        assert_eq!(s.check(&req("http://x.test/https://ok.test/", "x.test")).action, Action::Allow);
        let s2 = set(".png|\n");
        assert_eq!(s2.check(&req("http://x.test/i.png", "x.test")).action, Action::Block);
        assert_eq!(s2.check(&req("http://x.test/i.png?r=1", "x.test")).action, Action::Allow);
    }

    #[test]
    fn wildcard_star_semantics() {
        let s = set("ban*ner*.js\n");
        assert_eq!(s.check(&req("http://x.test/banXnerY.js", "x.test")).action, Action::Block);
        assert_eq!(s.check(&req("http://x.test/banner.js", "x.test")).action, Action::Block);
        assert_eq!(s.check(&req("http://x.test/bannerx.css", "x.test")).action, Action::Allow);
    }

    #[test]
    fn separator_caret_semantics() {
        let s = set("||tracker.net^\n");
        assert_eq!(s.check(&req("http://tracker.net/pixel", "x.test")).action, Action::Block);
        assert_eq!(s.check(&req("http://tracker.network/pixel", "x.test")).action, Action::Allow);
        let s2 = set("ad^banner\n");
        // '/' is a separator; '-' is NOT (separators exclude `_ - . %`).
        assert_eq!(s2.check(&req("http://x.test/ad/banner/1.js", "x.test")).action, Action::Block);
        assert_eq!(s2.check(&req("http://x.test/ad-banner/1.js", "x.test")).action, Action::Allow);
        assert_eq!(s2.check(&req("http://x.test/adxbanner/1.js", "x.test")).action, Action::Allow);
    }

    #[test]
    fn exceptions_beat_plain_blocks() {
        let s = set("/ads/\n@@||ok.example.com/ads/\n");
        assert_eq!(s.check(&req("http://x.test/ads/1.js", "x.test")).action, Action::Block);
        let d = s.check(&req("http://ok.example.com/ads/1.js", "ok.example.com"));
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedByException);
    }

    #[test]
    fn important_block_beats_exception() {
        let s = set("@@/ads/\n/ads/$important\n");
        let d = s.check(&req("http://x.test/ads/1.js", "x.test"));
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::BlockedImportant);
        assert_eq!(d.matched_rule, Some(1));
        assert_eq!(d.matched_rule_text.as_deref(), Some("/ads/$important"));
    }

    #[test]
    fn resource_type_options() {
        let s = set("/tracker/$script,~image\n");
        let script = Request::from_url("http://x.test/tracker/1", ResourceType::Script, "x.test");
        let image = Request::from_url("http://x.test/tracker/1", ResourceType::Image, "x.test");
        assert_eq!(s.check(&script).action, Action::Block);
        assert_eq!(s.check(&image).action, Action::Allow);
    }

    #[test]
    fn third_party_option() {
        let s = set("/pixel/$third-party\n");
        let third = Request::from_url("http://t.test/pixel/1", ResourceType::Image, "x.test");
        let first = Request::from_url("http://x.test/pixel/1", ResourceType::Image, "x.test");
        assert!(third.third_party && !first.third_party);
        assert_eq!(s.check(&third).action, Action::Block);
        assert_eq!(s.check(&first).action, Action::Allow);
    }

    #[test]
    fn domain_option_applies_to_page_host() {
        let s = set("/widget/$domain=news.test|~old.news.test\n");
        let inside = Request::from_url("http://w.test/widget/1", ResourceType::Script, "www.news.test");
        let excluded = Request::from_url("http://w.test/widget/1", ResourceType::Script, "old.news.test");
        let outside = Request::from_url("http://w.test/widget/1", ResourceType::Script, "shop.test");
        assert_eq!(s.check(&inside).action, Action::Block);
        assert_eq!(s.check(&excluded).action, Action::Allow);
        assert_eq!(s.check(&outside).action, Action::Allow);
    }

    #[test]
    fn matched_rule_reporting() {
        let s = set("a.js\nb.js\n");
        let d = s.check(&req("http://x.test/lib/b.js", "x.test"));
        assert_eq!(d.matched_rule, Some(1));
        assert_eq!(d.matched_rule_text.as_deref(), Some("b.js"));
        assert_eq!(s.matching_rules(&req("http://x.test/lib/b.js", "x.test")), vec![1]);
    }

    #[test]
    fn no_match_allows_and_reports_none() {
        let s = set("||ads.test^\n");
        let d = s.check(&req("http://x.test/app.js", "x.test"));
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedNoMatch);
        assert_eq!(d.matched_rule, None);
    }

    #[test]
    fn malformed_rules_never_panic_and_are_dropped() {
        let (s, errors) = RuleSet::from_text("ok.js\n||^\nbad$nope\n");
        assert_eq!(s.len(), 1);
        assert_eq!(errors.len(), 2);
        assert_eq!(s.check(&req("http://x.test/ok.js", "x.test")).action, Action::Block);
        assert_eq!(s.check(&req("http://x.test/other.js", "x.test")).action, Action::Allow);
    }

    #[test]
    fn host_matches_label_boundary() {
        assert!(host_matches("example.com", "example.com"));
        assert!(host_matches("sub.example.com", "example.com"));
        assert!(host_matches("SUB.EXAMPLE.COM", "example.com"));
        assert!(!host_matches("ample.com", "example.com"));
        assert!(!host_matches("example.com.evil.test", "example.com"));
        assert!(!host_matches("x.test", ""));
    }
}