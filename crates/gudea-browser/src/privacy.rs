//! Privacy Shield policy for the render pipeline.
//!
//! This module turns a filter-rule text (a string or a file) into a
//! [`gudea_privacy::RuleSet`], applies element-hiding (`##`) decisions to the
//! parsed DOM before style/layout, and exposes network-request verdicts as
//! plain data. It never opens a socket, never injects JavaScript and never
//! downloads a filter list.
//!
//! Supported rule syntax is exactly the documented `gudea-privacy` subset.
//! Malformed lines are reported through [`PrivacyPolicy::parse_errors`] and
//! otherwise ignored; they can never abort a render.

use std::fmt;
use std::io;
use std::path::Path;

use gudea_dom::{Document, NodeId};
use gudea_privacy::{
    parse_host, Action, Decision, DecisionReason, Element, Request, ResourceType, RuleParseError,
    RuleSet,
};

/// Maximum DOM depth walked when building ancestor chains for element hiding.
/// Descendants beyond this depth are not walked; this bounds recursion for
/// hostile, deeply nested markup (a documented limitation).
const MAX_ELEMENT_DEPTH: usize = 256;

/// Failure to load a blocklist file. The path and OS error are preserved
/// verbatim; no fallback list is silently substituted.
#[derive(Debug)]
pub enum PolicyError {
    Read { path: String, error: io::Error },
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyError::Read { path, error } => {
                write!(f, "cannot read blocklist {path}: {error}")
            }
        }
    }
}

impl std::error::Error for PolicyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PolicyError::Read { error, .. } => Some(error),
        }
    }
}

/// The verdict for one candidate network request, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestDecision {
    pub url: String,
    pub resource_type: ResourceType,
    pub action: Action,
    pub reason: DecisionReason,
    pub matched_rule: Option<u32>,
    pub matched_rule_text: Option<String>,
}

impl RequestDecision {
    pub fn is_blocked(&self) -> bool {
        matches!(self.action, Action::Block)
    }

    pub fn is_allowed(&self) -> bool {
        matches!(self.action, Action::Allow)
    }

    fn from_decision(
        url: &str,
        resource_type: ResourceType,
        decision: Decision,
    ) -> RequestDecision {
        RequestDecision {
            url: url.to_string(),
            resource_type,
            action: decision.action,
            reason: decision.reason,
            matched_rule: decision.matched_rule,
            matched_rule_text: decision.matched_rule_text,
        }
    }
}

/// Alias documenting the intended use of [`RequestDecision`] in
/// [`crate::PrivacyRenderResult::blocked_requests`].
pub type BlockedRequest = RequestDecision;

/// An optional Privacy Shield policy attached to a render/navigation.
///
/// `page_url` is the document's URL; it supplies the page host for
/// third-party/domain rule options and the URL tested by element-hiding
/// domain restrictions.
#[derive(Debug, Clone)]
pub struct PrivacyPolicy {
    rules: RuleSet,
    page_url: String,
    parse_errors: Vec<RuleParseError>,
}

impl PrivacyPolicy {
    /// Compile a filter list supplied as text. Malformed lines are kept as
    /// [`PrivacyPolicy::parse_errors`] and never applied.
    pub fn from_text(rule_text: &str, page_url: &str) -> PrivacyPolicy {
        let (rules, parse_errors) = RuleSet::from_text(rule_text);
        PrivacyPolicy {
            rules,
            page_url: page_url.to_string(),
            parse_errors,
        }
    }

    /// Load and compile a filter list from a file path.
    pub fn from_file(path: &Path, page_url: &str) -> Result<PrivacyPolicy, PolicyError> {
        let text = std::fs::read_to_string(path).map_err(|error| PolicyError::Read {
            path: path.display().to_string(),
            error,
        })?;
        Ok(PrivacyPolicy::from_text(&text, page_url))
    }

    /// A policy with no rules: behaves exactly like the no-policy path while
    /// still exposing the decision API.
    pub fn empty(page_url: &str) -> PrivacyPolicy {
        PrivacyPolicy::from_text("", page_url)
    }

    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    pub fn page_url(&self) -> &str {
        &self.page_url
    }

    pub fn parse_errors(&self) -> &[RuleParseError] {
        &self.parse_errors
    }

    /// Decide a network request without any I/O. Element-only rules never
    /// participate, exactly as in `gudea_privacy::RuleSet::check`.
    pub fn check_request(&self, url: &str, resource_type: ResourceType) -> RequestDecision {
        let page_host = parse_host(&self.page_url).unwrap_or("");
        RequestDecision::from_decision(
            url,
            resource_type,
            self.rules
                .check(&Request::from_url(url, resource_type, page_host)),
        )
    }

    /// Decide whether an element should be hidden. `Block` means hide.
    pub fn check_element(&self, element: &Element<'_>) -> Decision {
        self.rules.check_element(&self.page_url, element)
    }
}

/// Build an `Element` description for one DOM element, including its ancestor
/// chain (nearest first). Each frame copies the caller's ancestor elements
/// into a local vector and builds its own `Element` from local class data.
/// `Element` is covariant, so data borrowed from older (longer-lived) frames
/// shortens to this frame's region; the whole chain is then pushed down to
/// the next frame. No heap arena or `unsafe` is used — every slice stays on
/// the stack exactly as long as it is borrowed.
fn collect_hides<'d, 'a>(
    doc: &'d Document,
    id: NodeId,
    ancestors: &[Element<'a>],
    policy: &PrivacyPolicy,
    out: &mut Vec<NodeId>,
    depth: usize,
) where
    'd: 'a,
{
    if depth > MAX_ELEMENT_DEPTH {
        return;
    }
    if doc.tag_name(id).is_none() {
        // Text/comment nodes cannot match element selectors, but their
        // siblings and descendants still need walking.
        for &child in doc.children(id) {
            collect_hides(doc, child, ancestors, policy, out, depth + 1);
        }
        return;
    }

    let classes: Vec<&'a str> = doc
        .attribute(id, "class")
        .map(|value| value.split_whitespace().collect())
        .unwrap_or_default();
    let tag: &'a str = doc.tag_name(id).unwrap_or("");
    let element_id: Option<&'a str> = doc.attribute(id, "id");
    // Copy the caller's chain: `Element` is `Copy`, and this local vector is
    // the slice the new `Element` borrows for its `ancestors` field.
    let ancestor_slice: Vec<Element<'a>> = ancestors.iter().copied().collect();
    let element = Element::with_ancestors(tag, element_id, &classes, &ancestor_slice);

    if policy.check_element(&element).action == Action::Block {
        out.push(id);
    }

    let mut child_ancestors = Vec::with_capacity(ancestor_slice.len() + 1);
    child_ancestors.push(element);
    child_ancestors.extend_from_slice(&ancestor_slice);
    for &child in doc.children(id) {
        collect_hides(doc, child, &child_ancestors, policy, out, depth + 1);
    }
}

/// Remove every element matched by an element-hiding rule and return the
/// number of elements removed. Called on the parsed document before page
/// scripts, style collection, layout and raster.
pub(crate) fn apply_element_hiding(doc: &mut Document, policy: &PrivacyPolicy) -> usize {
    let mut to_hide = Vec::new();
    collect_hides(doc, doc.root(), &[], policy, &mut to_hide, 0);
    let mut hidden = 0usize;
    for id in to_hide {
        if doc.detach(id).is_ok() {
            hidden += 1;
        }
    }
    hidden
}

/// Parse a source string, apply element hiding and return the serialized
/// document. Useful for inspecting the privacy decision without rendering.
pub fn hide_elements_in_source(source: &str, policy: &PrivacyPolicy) -> String {
    let mut doc = gudea_html::parse(source).document;
    let _ = apply_element_hiding(&mut doc, policy);
    doc.serialize(doc.root())
}

/// Minimal absolute URL resolution for `src`/`href` values. Only schemes that
/// can name a network resource are considered; `data:`/`javascript:`/… are
/// rejected by [`is_non_network_url`] before reaching this function.
fn resolve_url(base: &str, reference: &str) -> String {
    let reference = reference.trim();
    let lower = reference.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")
    {
        return reference.to_string();
    }
    if let Some(rest) = reference.strip_prefix("//") {
        let scheme = base.split_once("://").map_or("https", |(s, _)| s);
        return format!("{scheme}://{rest}");
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return reference.to_string();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if reference.starts_with('/') {
        return format!("{scheme}://{authority}{reference}");
    }
    let after_authority = &rest[authority_end..];
    let base_path = after_authority
        .split(['?', '#'])
        .next()
        .unwrap_or(after_authority);
    let dir = match base_path.rfind('/') {
        Some(i) => &base_path[..=i],
        None => "/",
    };
    format!("{scheme}://{authority}{dir}{reference}")
}

fn is_non_network_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["data:", "javascript:", "about:", "blob:", "#"]
        .iter()
        .any(|p| lower.starts_with(*p))
}

/// Collect classification decisions for subresources referenced by the DOM
/// (`src` / `href` on the usual resource elements). This is pure data: no
/// request is issued. Relative URLs are resolved against the policy's page
/// URL so third-party and domain rules see the real host.
pub(crate) fn collect_request_decisions(
    doc: &Document,
    policy: &PrivacyPolicy,
) -> Vec<RequestDecision> {
    let mut out = Vec::new();
    for id in doc.walk(doc.root()) {
        let Some(tag) = doc.tag_name(id) else {
            continue;
        };
        let (attrs, fallback_type): (&[&str], ResourceType) =
            match tag.to_ascii_lowercase().as_str() {
                "script" => (&["src"], ResourceType::Script),
                "img" | "input" | "embed" | "track" => (&["src"], ResourceType::Image),
                "iframe" => (&["src"], ResourceType::Subdocument),
                "link" => (&["href"], ResourceType::Stylesheet),
                "video" | "audio" | "source" => (&["src"], ResourceType::Media),
                _ => continue,
            };
        for attr in attrs {
            let Some(value) = doc.attribute(id, attr) else {
                continue;
            };
            if value.trim().is_empty() || is_non_network_url(value) {
                continue;
            }
            let url = resolve_url(policy.page_url(), value);
            if is_non_network_url(&url) {
                continue;
            }
            let inferred = gudea_privacy::infer_resource_type(&url, None);
            let resource_type = if inferred == ResourceType::Other {
                fallback_type
            } else {
                inferred
            };
            out.push(policy.check_request(&url, resource_type));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_absolute_relative_and_scheme_relative_urls() {
        assert_eq!(
            resolve_url("https://site.test/a/b/page.html", "c.js"),
            "https://site.test/a/b/c.js"
        );
        assert_eq!(
            resolve_url("https://site.test/a/b/page.html", "/ads/x.js"),
            "https://site.test/ads/x.js"
        );
        assert_eq!(
            resolve_url("https://site.test/a/b/page.html", "//cdn.test/x.js"),
            "https://cdn.test/x.js"
        );
        assert_eq!(
            resolve_url("https://site.test/a/b/page.html", "http://x.test/y"),
            "http://x.test/y"
        );
    }

    #[test]
    fn non_network_urls_are_skipped() {
        for value in ["data:image/png;base64,AAA", "javascript:void(0)", "#frag"] {
            assert!(is_non_network_url(value));
        }
        assert!(!is_non_network_url("https://x.test/a.png"));
    }
}
