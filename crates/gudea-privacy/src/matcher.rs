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
use crate::element::{element_rule_matches, Element};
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
    /// Data-only URL rewrite produced by a matching `$removeparam` / `$replace`
    /// rule that was not vetoed by an exception. `None` means "no rewrite".
    /// No network I/O is performed — the caller decides what to do with it.
    pub transformed_url: Option<String>,
    /// Source text of the rule that supplied the rewrite, if any.
    pub transform_rule_text: Option<String>,
}

impl Decision {
    /// `true` when this decision blocks a request (or hides an element).
    pub fn is_blocked(&self) -> bool {
        matches!(self.action, Action::Block)
    }

    /// `true` when this decision allows a request (or leaves an element visible).
    pub fn is_allowed(&self) -> bool {
        matches!(self.action, Action::Allow)
    }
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
            // Regex rules are standalone segments handled by `pattern_matches`
            // before this generic segment matcher runs.
            Segment::Regex(_) => return false,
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
    // A regex rule is a standalone segment compiled from `/re/flags`. Search
    // the whole URL so the rule's own `^`/`$` anchors refer to URL boundaries.
    if let Some(Segment::Regex(re)) = pattern.segments.first() {
        return re.is_match(url);
    }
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
    if o.domain_exclude
        .iter()
        .any(|d| host_matches(req.page_host, d))
    {
        return false;
    }
    pattern_matches(&rule.pattern, req.url, req.request_host)
}

/// One rule competing in the precedence decision.
struct Candidate<'a> {
    id: u32,
    exception: bool,
    important: bool,
    raw: &'a str,
}

/// Shared precedence engine for network and element-hiding decisions.
///
/// Candidates must arrive in ascending rule-id (source) order; for each
/// precedence class the first candidate wins, exactly as documented above.
fn decide<'a>(candidates: impl Iterator<Item = Candidate<'a>>) -> Decision {
    let mut important: Option<Candidate<'a>> = None;
    let mut exception: Option<Candidate<'a>> = None;
    let mut plain: Option<Candidate<'a>> = None;
    for candidate in candidates {
        if !candidate.exception && candidate.important {
            if important.is_none() {
                important = Some(candidate);
            }
        } else if candidate.exception {
            if exception.is_none() {
                exception = Some(candidate);
            }
        } else if plain.is_none() {
            plain = Some(candidate);
        }
    }
    let winner = |c: Candidate<'a>, action, reason| Decision {
        action,
        reason,
        matched_rule: Some(c.id),
        matched_rule_text: Some(c.raw.to_string()),
        transformed_url: None,
        transform_rule_text: None,
    };
    if let Some(c) = important {
        return winner(c, Action::Block, DecisionReason::BlockedImportant);
    }
    if let Some(c) = exception {
        return winner(c, Action::Allow, DecisionReason::AllowedByException);
    }
    if let Some(c) = plain {
        return winner(c, Action::Block, DecisionReason::Blocked);
    }
    Decision {
        action: Action::Allow,
        reason: DecisionReason::AllowedNoMatch,
        matched_rule: None,
        matched_rule_text: None,
        transformed_url: None,
        transform_rule_text: None,
    }
}

/// Apply a rule's `$removeparam` / `$replace` modifiers to `url`. Pure string
/// manipulation: nothing here touches the network or any URL-loading API.
fn apply_url_transforms(rule: &Rule, url: &str) -> String {
    let mut out = url.to_string();
    for name in &rule.options.removeparam {
        out = remove_query_param(&out, name);
    }
    if let Some(replace) = &rule.options.replace {
        if let Ok(re) = crate::regex::Regex::parse_with_flags(&replace.source, &replace.flags) {
            out = re.replace_all(&out, &replace.replacement);
        }
    }
    out
}

/// Remove every query parameter whose name equals `name` (exact, case-sensitive)
/// while preserving the fragment and the rest of the URL.
fn remove_query_param(url: &str, name: &str) -> String {
    let Some(question) = url.find('?') else {
        return url.to_string();
    };
    let after = &url[question + 1..];
    let query_end = after
        .find('#')
        .map(|i| question + 1 + i)
        .unwrap_or(url.len());
    let query = &url[question + 1..query_end];
    let fragment = &url[query_end..];
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let key = pair.split_once('=').map_or(*pair, |(key, _)| key);
            key != name
        })
        .filter(|pair| !pair.is_empty())
        .collect();
    if kept.is_empty() {
        format!("{}{}", &url[..question], fragment)
    } else {
        format!("{}?{}{}", &url[..question], kept.join("&"), fragment)
    }
}

/// Pick the winning transform rule (if any). Precedence mirrors the block
/// engine: an `$important` transform wins; otherwise a matching exception
/// vetoes plain transforms; otherwise the lowest-id plain transform wins.
fn decide_transform<'a>(matches: &[&'a Rule]) -> Option<&'a Rule> {
    let mut important: Option<&'a Rule> = None;
    let mut plain: Option<&'a Rule> = None;
    let mut veto = false;
    for &rule in matches {
        if rule.exception {
            veto = true;
        } else if rule.options.has_transform() {
            if rule.is_important() {
                if important.is_none() {
                    important = Some(rule);
                }
            } else if plain.is_none() {
                plain = Some(rule);
            }
        }
    }
    if important.is_some() {
        important
    } else if veto {
        None
    } else {
        plain
    }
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
            // Element-hiding rules have an empty URL pattern; indexing them
            // would match every request. They are evaluated separately.
            if rule.element.is_some() {
                continue;
            }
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

    /// Decide the fate of one network request. See the module docs for the
    /// exact precedence order. Element-hiding rules never participate.
    pub fn check(&self, req: &Request<'_>) -> Decision {
        let matched: Vec<&Rule> = self
            .matching_rules(req)
            .into_iter()
            .filter_map(|id| self.rule(id))
            .collect();
        let mut decision = decide(
            matched
                .iter()
                .copied()
                .filter(|r| !r.options.has_transform())
                .map(|rule| Candidate {
                    id: rule.id,
                    exception: rule.exception,
                    important: rule.is_important(),
                    raw: &rule.raw,
                }),
        );
        if let Some(winner) = decide_transform(&matched) {
            decision.transformed_url = Some(apply_url_transforms(winner, req.url));
            decision.transform_rule_text = Some(winner.raw.clone());
        }
        decision
    }

    /// The data-only rewritten URL for `req`, if a transform rule wins.
    pub fn transformed_url(&self, req: &Request<'_>) -> Option<String> {
        self.check(req).transformed_url
    }

    /// Ids of the element-hiding rules matching `url` and `element`, in
    /// ascending rule-id order. Element rules are few, so a linear scan is
    /// used instead of the network URL index.
    pub fn matching_element_rules(&self, url: &str, element: &Element<'_>) -> Vec<u32> {
        self.rules
            .iter()
            .filter(|rule| {
                rule.element
                    .as_ref()
                    .is_some_and(|selector| element_rule_matches(selector, url, element))
            })
            .map(|rule| rule.id)
            .collect()
    }

    /// Decide whether an element should be hidden, using the very same
    /// precedence engine as [`RuleSet::check`]: `Block` means "hide".
    pub fn check_element(&self, url: &str, element: &Element<'_>) -> Decision {
        let candidates = self
            .matching_element_rules(url, element)
            .into_iter()
            .filter_map(|id| self.rule(id))
            .map(|rule| Candidate {
                id: rule.id,
                exception: rule.exception,
                important: rule.is_important(),
                raw: &rule.raw,
            });
        decide(candidates)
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
        assert_eq!(
            s.check(&req("https://x.test/a/banner/1.js", "x.test"))
                .action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("https://x.test/a/b/", "x.test")).action,
            Action::Allow
        );
    }

    #[test]
    fn domain_anchor_matches_subdomains_only() {
        let s = set("||example.com^\n");
        assert_eq!(
            s.check(&req("http://example.com/x.js", "example.com"))
                .reason,
            DecisionReason::Blocked
        );
        assert_eq!(
            s.check(&req("http://sub.example.com/x.js", "example.com"))
                .reason,
            DecisionReason::Blocked
        );
        assert_eq!(
            s.check(&req("http://example.company/x.js", "example.com"))
                .action,
            Action::Allow
        );
        assert_eq!(
            s.check(&req("http://example.com.evil.test/x.js", "example.com"))
                .action,
            Action::Allow
        );
        assert_eq!(
            s.check(&req("http://notexample.com/x.js", "example.com"))
                .action,
            Action::Allow
        );
    }

    #[test]
    fn domain_anchor_with_path() {
        let s = set("||example.com/ads/\n");
        assert_eq!(
            s.check(&req("http://example.com/ads/a.js", "example.com"))
                .action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://sub.example.com/ads/a.js", "example.com"))
                .action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://example.com/content/a.js", "example.com"))
                .action,
            Action::Allow
        );
    }

    #[test]
    fn start_and_end_anchors() {
        let s = set("|https://ok.test/\n");
        assert_eq!(
            s.check(&req("https://ok.test/a.js", "ok.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://x.test/https://ok.test/", "x.test"))
                .action,
            Action::Allow
        );
        let s2 = set(".png|\n");
        assert_eq!(
            s2.check(&req("http://x.test/i.png", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s2.check(&req("http://x.test/i.png?r=1", "x.test")).action,
            Action::Allow
        );
    }

    #[test]
    fn wildcard_star_semantics() {
        let s = set("ban*ner*.js\n");
        assert_eq!(
            s.check(&req("http://x.test/banXnerY.js", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://x.test/banner.js", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://x.test/bannerx.css", "x.test")).action,
            Action::Allow
        );
    }

    #[test]
    fn separator_caret_semantics() {
        let s = set("||tracker.net^\n");
        assert_eq!(
            s.check(&req("http://tracker.net/pixel", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://tracker.network/pixel", "x.test"))
                .action,
            Action::Allow
        );
        let s2 = set("ad^banner\n");
        // '/' is a separator; '-' is NOT (separators exclude `_ - . %`).
        assert_eq!(
            s2.check(&req("http://x.test/ad/banner/1.js", "x.test"))
                .action,
            Action::Block
        );
        assert_eq!(
            s2.check(&req("http://x.test/ad-banner/1.js", "x.test"))
                .action,
            Action::Allow
        );
        assert_eq!(
            s2.check(&req("http://x.test/adxbanner/1.js", "x.test"))
                .action,
            Action::Allow
        );
    }

    #[test]
    fn exceptions_beat_plain_blocks() {
        let s = set("/ads/\n@@||ok.example.com/ads/\n");
        assert_eq!(
            s.check(&req("http://x.test/ads/1.js", "x.test")).action,
            Action::Block
        );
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
        let inside = Request::from_url(
            "http://w.test/widget/1",
            ResourceType::Script,
            "www.news.test",
        );
        let excluded = Request::from_url(
            "http://w.test/widget/1",
            ResourceType::Script,
            "old.news.test",
        );
        let outside =
            Request::from_url("http://w.test/widget/1", ResourceType::Script, "shop.test");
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
        assert_eq!(
            s.matching_rules(&req("http://x.test/lib/b.js", "x.test")),
            vec![1]
        );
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
        assert_eq!(
            s.check(&req("http://x.test/ok.js", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://x.test/other.js", "x.test")).action,
            Action::Allow
        );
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

    #[test]
    fn element_rules_never_affect_network_blocking() {
        let s = set("/banner/\nexample.com##.ad\n#ads\n");
        let request = req("https://x.test/banner/1.js", "x.test");
        let d = s.check(&request);
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::Blocked);
        assert_eq!(d.matched_rule, Some(0));
        // The same URL without a network pattern match is allowed, even
        // though an element rule with an empty pattern is compiled.
        assert_eq!(
            s.check(&req("https://x.test/clean.js", "x.test")).action,
            Action::Allow
        );
    }

    #[test]
    fn element_hiding_reuses_the_precedence_engine() {
        let banner = Element::new("div", None, &["ad"]);

        let plain = set("example.com##.ad\n");
        let hidden = plain.check_element("https://example.com/a", &banner);
        assert_eq!(hidden.action, Action::Block);
        assert_eq!(hidden.reason, DecisionReason::Blocked);
        assert_eq!(hidden.matched_rule, Some(0));
        let shown = plain.check_element("https://other.test/a", &banner);
        assert_eq!(shown.reason, DecisionReason::AllowedNoMatch);

        // An exception beats a plain hide rule, just as for network rules.
        let exception = set("example.com##.ad\nexample.com#@#.ad\n");
        let d = exception.check_element("https://example.com/a", &banner);
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedByException);
        assert_eq!(d.matched_rule, Some(1));

        // An important hide rule beats the exception.
        let important = set("example.com##.ad\nexample.com#@#.ad\nexample.com##.ad$important\n");
        let d = important.check_element("https://example.com/a", &banner);
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::BlockedImportant);
        assert_eq!(d.matched_rule, Some(2));
        assert_eq!(
            d.matched_rule_text.as_deref(),
            Some("example.com##.ad$important")
        );

        // A global exception also beats a domain-specific plain hide rule.
        let global = set("example.com##.ad\n#@#.ad\n");
        let d = global.check_element("https://example.com/a", &banner);
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedByException);
        assert_eq!(d.matched_rule, Some(1));
    }

    #[test]
    fn element_matching_checks_domain_tag_id_and_classes() {
        let s = set("example.com##div#ads.banner\n");
        let hit = Element::new("DIV", Some("ADS"), &["other", "BANNER"]);
        assert_eq!(
            s.matching_element_rules("https://www.example.com/p", &hit),
            vec![0]
        );
        assert_eq!(
            s.check_element("https://www.example.com/p", &hit).action,
            Action::Block
        );
        let wrong_tag = Element::new("span", Some("ads"), &["banner"]);
        let wrong_id = Element::new("div", None, &["banner"]);
        let wrong_class = Element::new("div", Some("ads"), &["other"]);
        for element in [wrong_tag, wrong_id, wrong_class] {
            assert_eq!(
                s.check_element("https://www.example.com/p", &element)
                    .action,
                Action::Allow
            );
        }
    }

    #[test]
    fn mixed_rule_set_keeps_ids_and_reports_both_kinds() {
        let (set, errors) = RuleSet::from_text("||ads.test^\nexample.com##.ad\n@@safe.js\n");
        assert!(errors.is_empty());
        assert_eq!(set.len(), 3);
        let banner = Element::new("div", None, &["ad"]);
        assert_eq!(
            set.matching_element_rules("https://example.com/", &banner),
            vec![1]
        );
        assert_eq!(
            set.check(&req("https://ads.test/x.js", "x.test"))
                .matched_rule,
            Some(0)
        );
        assert_eq!(
            set.check(&req("https://x.test/safe.js", "x.test")).reason,
            DecisionReason::AllowedByException
        );
        assert_eq!(
            set.check_element("https://example.com/", &banner)
                .matched_rule_text
                .as_deref(),
            Some("example.com##.ad")
        );
    }

    // ----- New coverage: precedence, options, wildcards, boundaries, combinators -----

    fn r<'a>(url: &'a str, rt: ResourceType, page: &'a str) -> Request<'a> {
        Request::from_url(url, rt, page)
    }

    #[test]
    fn important_beats_exception_and_plain_with_lowest_id_in_class() {
        let s = set("@@/ads/\n/ads/\n/ads/$important\n/ads/$important\n");
        let d = s.check(&req("http://x.test/ads/1.js", "x.test"));
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::BlockedImportant);
        assert_eq!(d.matched_rule, Some(2));
        assert_eq!(d.matched_rule_text.as_deref(), Some("/ads/$important"));
        assert_eq!(
            s.matching_rules(&req("http://x.test/ads/1.js", "x.test")),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn exception_beats_plain_blocks_from_multiple_rules() {
        let s = set("/ads/\nbanner\n@@/ads/\n");
        let d = s.check(&req("http://x.test/ads/banner.js", "x.test"));
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedByException);
        assert_eq!(d.matched_rule, Some(2));
    }

    #[test]
    fn domain_scoped_exception_only_allows_its_page() {
        let s = set("/ads/\n@@/ads/$domain=ok.test\n");
        let allowed = s.check(&r(
            "http://cdn.test/ads/1.js",
            ResourceType::Script,
            "ok.test",
        ));
        assert_eq!(allowed.action, Action::Allow);
        assert_eq!(allowed.reason, DecisionReason::AllowedByException);
        let blocked = s.check(&r(
            "http://cdn.test/ads/1.js",
            ResourceType::Script,
            "news.test",
        ));
        assert_eq!(blocked.action, Action::Block);
        assert_eq!(blocked.reason, DecisionReason::Blocked);
    }

    #[test]
    fn important_block_overrides_domain_scoped_exception() {
        let s = set("@@/ads/$domain=ok.test\n/ads/$important\n");
        let d = s.check(&r(
            "http://cdn.test/ads/1.js",
            ResourceType::Script,
            "ok.test",
        ));
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::BlockedImportant);
    }

    #[test]
    fn type_scoped_exception_does_not_unblock_other_types() {
        let s = set("/ads/\n@@/ads/$image\n");
        let image = r("http://cdn.test/ads/1.png", ResourceType::Image, "x.test");
        let script = r("http://cdn.test/ads/1.js", ResourceType::Script, "x.test");
        assert_eq!(s.check(&image).reason, DecisionReason::AllowedByException);
        assert_eq!(s.check(&script).reason, DecisionReason::Blocked);
    }

    #[test]
    fn tilde_domain_option_gates_blocking_to_excluded_pages() {
        let s = set("/widget/$~domain=allowed.test\n");
        let on_allowed = s.check(&r(
            "http://cdn.test/widget/",
            ResourceType::Script,
            "allowed.test",
        ));
        let on_other = s.check(&r(
            "http://cdn.test/widget/",
            ResourceType::Script,
            "other.test",
        ));
        assert_eq!(on_allowed.action, Action::Allow);
        assert_eq!(on_other.action, Action::Block);
    }

    #[test]
    fn domain_include_and_exclude_exclusions_win_on_subdomains() {
        let s = set("/x/$domain=example.test|~sub.example.test\n");
        let on_base = s.check(&r(
            "http://cdn.test/x/1",
            ResourceType::Script,
            "example.test",
        ));
        let on_www = s.check(&r(
            "http://cdn.test/x/1",
            ResourceType::Script,
            "www.example.test",
        ));
        let on_sub = s.check(&r(
            "http://cdn.test/x/1",
            ResourceType::Script,
            "sub.example.test",
        ));
        let outside = s.check(&r(
            "http://cdn.test/x/1",
            ResourceType::Script,
            "other.test",
        ));
        assert_eq!(on_base.action, Action::Block);
        assert_eq!(on_www.action, Action::Block);
        assert_eq!(on_sub.action, Action::Allow);
        assert_eq!(outside.action, Action::Allow);
    }

    #[test]
    fn wildcard_matches_empty_and_spans_separators() {
        let s = set("ads*tracker\n");
        let adjacent = s.check(&req("http://x.test/ads/tracker.js", "x.test"));
        let spanned = s.check(&req("http://x.test/ads/very/long/tracker.js", "x.test"));
        let split = s.check(&req("http://x.test/adstracker.js", "x.test"));
        assert_eq!(adjacent.action, Action::Block);
        assert_eq!(spanned.action, Action::Block);
        assert_eq!(split.action, Action::Block);
        let miss = s.check(&req("http://x.test/ads/trace.js", "x.test"));
        assert_eq!(miss.action, Action::Allow);
    }

    #[test]
    fn leading_and_trailing_wildcards_do_not_anchor() {
        let leading = set("*banner.js\n");
        assert_eq!(
            leading
                .check(&req("http://x.test/a/banner.js", "x.test"))
                .action,
            Action::Block
        );
        let trailing = set("/ads/*\n");
        assert_eq!(
            trailing
                .check(&req("http://x.test/ads/a/b.js", "x.test"))
                .action,
            Action::Block
        );
        assert_eq!(
            trailing
                .check(&req("http://x.test/x/ads/", "x.test"))
                .action,
            Action::Block
        );
    }

    #[test]
    fn separator_caret_matches_end_of_url() {
        let s = set("/pixel^\n");
        assert_eq!(
            s.check(&req("http://x.test/pixel", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("http://x.test/pixelX", "x.test")).action,
            Action::Allow
        );
        assert_eq!(
            s.check(&req("http://x.test/pixel?r=1", "x.test")).action,
            Action::Block
        );
    }

    #[test]
    fn separator_caret_boundary_character_set() {
        let s = set("ad^banner\n");
        for separator in ['/', '?', '#', '=', '&', ':', '+'] {
            let url = format!("http://x.test/ad{separator}banner/1.js");
            assert_eq!(s.check(&req(&url, "x.test")).action, Action::Block, "{url}");
        }
        for ordinary in ['-', '_', '.', '%', 'x', '9'] {
            let url = format!("http://x.test/ad{ordinary}banner/1.js");
            assert_eq!(s.check(&req(&url, "x.test")).action, Action::Allow, "{url}");
        }
    }

    #[test]
    fn exact_url_anchor_requires_whole_url() {
        let s = set("|https://x.test/ads.js|\n");
        assert_eq!(
            s.check(&req("https://x.test/ads.js", "x.test")).action,
            Action::Block
        );
        assert_eq!(
            s.check(&req("https://x.test/ads.js?v=1", "x.test")).action,
            Action::Allow
        );
        assert_eq!(
            s.check(&req("http://x.test/ads.js", "x.test")).action,
            Action::Allow
        );
    }

    #[test]
    fn host_anchor_regression_after_precedence_changes() {
        let s = set("||example.com^\n@@||safe.example.com^\n");
        assert_eq!(
            s.check(&req("http://example.com/x.js", "x.test")).action,
            Action::Block
        );
        let safe = s.check(&req("http://safe.example.com/x.js", "x.test"));
        assert_eq!(safe.action, Action::Allow);
        assert_eq!(safe.reason, DecisionReason::AllowedByException);
        assert_eq!(
            s.check(&req("http://example.company/x.js", "x.test"))
                .action,
            Action::Allow
        );
    }

    #[test]
    fn element_child_combinator_via_check_element() {
        let s = set("example.com##div.content > .ad\n");
        let parent = Element::new("div", None, &["content"]);
        let ancestors = [parent];
        let target = Element::with_ancestors("span", None, &["ad"], &ancestors);
        let d = s.check_element("https://example.com/p", &target);
        assert_eq!(d.action, Action::Block);
        assert_eq!(d.reason, DecisionReason::Blocked);
        assert_eq!(d.matched_rule, Some(0));
        assert_eq!(
            d.matched_rule_text.as_deref(),
            Some("example.com##div.content > .ad")
        );

        let no_parent = Element::new("span", None, &["ad"]);
        assert_eq!(
            s.check_element("https://example.com/p", &no_parent).action,
            Action::Allow
        );
    }

    #[test]
    fn element_descendant_combinator_via_check_element() {
        let s = set("##main .promo\n");
        let main = Element::new("main", None, &[]);
        let wrapper = Element::new("div", None, &[]);
        let ancestors = [wrapper, main];
        let target = Element::with_ancestors("p", None, &["promo"], &ancestors);
        assert_eq!(
            s.check_element("https://any.test/p", &target).reason,
            DecisionReason::Blocked
        );
        let no_ancestor = Element::new("p", None, &["promo"]);
        assert_eq!(
            s.check_element("https://any.test/p", &no_ancestor).action,
            Action::Allow
        );
    }

    #[test]
    fn element_combinator_exception_and_important_precedence() {
        let parent = Element::new("div", None, &["content"]);
        let ancestors = [parent];
        let target = Element::with_ancestors("span", None, &["ad"], &ancestors);

        let s = set("example.com##div.content > .ad\nexample.com#@#div.content > .ad\n");
        let d = s.check_element("https://example.com/p", &target);
        assert_eq!(d.action, Action::Allow);
        assert_eq!(d.reason, DecisionReason::AllowedByException);
        assert_eq!(d.matched_rule, Some(1));

        let s2 = set(
            "example.com##div.content > .ad\nexample.com#@#div.content > .ad\nexample.com##div.content > .ad$important\n",
        );
        let d2 = s2.check_element("https://example.com/p", &target);
        assert_eq!(d2.action, Action::Block);
        assert_eq!(d2.reason, DecisionReason::BlockedImportant);
        assert_eq!(d2.matched_rule, Some(2));
    }

    #[test]
    fn element_comma_list_of_complex_selectors_via_check_element() {
        let s = set("example.com##div.ad, main > .promo\n");
        let simple = Element::new("div", None, &["ad"]);
        assert_eq!(
            s.check_element("https://example.com/p", &simple).action,
            Action::Block
        );
        let main = Element::new("main", None, &[]);
        let ancestors = [main];
        let nested = Element::with_ancestors("span", None, &["promo"], &ancestors);
        assert_eq!(
            s.check_element("https://example.com/p", &nested).action,
            Action::Block
        );
        let unrelated = Element::new("p", None, &[]);
        assert_eq!(
            s.check_element("https://example.com/p", &unrelated).action,
            Action::Allow
        );
    }

    #[test]
    fn malformed_network_and_element_rules_do_not_disturb_valid_ones() {
        let (s, errors) = RuleSet::from_text(
            "||good.test^\nexample.com##div >\nbroken$nope\nexample.com##main > .ad\n@@allow.js\n",
        );
        assert_eq!(errors.len(), 2);
        assert_eq!(s.len(), 3);
        let blocked = s.check(&req("http://good.test/x.js", "x.test"));
        assert_eq!(blocked.reason, DecisionReason::Blocked);
        assert_eq!(blocked.matched_rule, Some(0));
        assert_eq!(
            s.check(&req("http://x.test/allow.js", "x.test")).reason,
            DecisionReason::AllowedByException
        );
        let parent = Element::new("main", None, &[]);
        let ancestors = [parent];
        let target = Element::with_ancestors("span", None, &["ad"], &ancestors);
        assert_eq!(
            s.check_element("https://example.com/p", &target)
                .matched_rule,
            Some(1)
        );
    }
}
