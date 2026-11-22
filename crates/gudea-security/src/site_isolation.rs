//! Site isolation **decisions as data**, integrated with capability tokens.
//!
//! A [`SiteInstance`] pairs an origin (tuple or opaque) with a deterministic
//! [`ProcessKey`]. A [`SiteIsolationPolicy`] answers whether two navigations
//! must not share a process, and a [`BrowsingContextGroup`] tracks which site
//! instances a group already contains. [`CapabilityChecker`] tokens can then
//! be tested for carry-over across a navigation with
//! [`SiteIsolationPolicy::check_capability_transfer`].
//!
//! ## Honest scope
//!
//! * **No OS processes are spawned, isolated, or enforced.** Process keys are
//!   strings, not handles. A `MustNotShare` decision is a requirement for a
//!   future integration layer, not something this crate performs.
//! * Opaque origins are only *labeled* here. This crate does not parse
//!   `data:`, `blob:`, `file:` or `about:` URLs; callers supply an opaque id
//!   and reason.
//! * The same-origin / same-site comparisons reuse the documented heuristic
//!   in [`crate::origin`] (including its simplified registrable domain).
//! * Capability tokens remain plain data with caller-owned integrity; see
//!   [`crate::capability`]. This module does not authenticate senders.

use std::fmt;

use crate::capability::{CapabilityChecker, CheckResult, DenyReason, Operation, OriginScope};
use crate::origin::{same_origin, same_site, Origin};

/// Why an origin is treated as opaque (caller-supplied label, not a URL parse).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OpaqueReason {
    /// A URL without a tuple origin (`data:`, `blob:`, `about:`, `file:`).
    NonHierarchical,
    /// A document placed in an opaque origin by sandboxing.
    SandboxedDocument,
    /// A uniquely identified frame or worker.
    UniqueContext,
}

impl OpaqueReason {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NonHierarchical => "non-hierarchical",
            Self::SandboxedDocument => "sandboxed-document",
            Self::UniqueContext => "unique-context",
        }
    }
}

impl fmt::Display for OpaqueReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The origin identity of a [`SiteInstance`]: tuple or opaque.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OriginKey {
    /// A canonical tuple origin.
    Tuple(Origin),
    /// An opaque origin labeled by a caller-supplied numeric id and reason.
    Opaque {
        /// Caller-supplied unique id.
        id: u64,
        /// Why the origin is opaque.
        reason: OpaqueReason,
    },
}

impl OriginKey {
    /// Builds a tuple origin key.
    pub fn tuple(origin: Origin) -> Self {
        Self::Tuple(origin)
    }

    /// Builds an opaque origin key.
    pub fn opaque(id: u64, reason: OpaqueReason) -> Self {
        Self::Opaque { id, reason }
    }

    /// The tuple origin, if this key is not opaque.
    pub fn origin(&self) -> Option<&Origin> {
        match self {
            Self::Tuple(origin) => Some(origin),
            Self::Opaque { .. } => None,
        }
    }

    /// Stable string form used to derive process keys.
    pub fn as_key(&self) -> String {
        match self {
            Self::Tuple(origin) => format!("origin:{}", origin.origin_key()),
            Self::Opaque { id, reason } => format!("opaque:{}:{}", id, reason),
        }
    }
}

impl fmt::Display for OriginKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_key())
    }
}

/// An opaque string identifying the process a site instance *would* use.
///
/// This is data only: it is never a PID, a process handle, or an IPC channel.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey(String);

impl ProcessKey {
    /// Builds a key from a non-empty, control-character-free string.
    pub fn new(key: impl Into<String>) -> Result<Self, ProcessKeyError> {
        let key = key.into();
        if key.is_empty() {
            return Err(ProcessKeyError::Empty);
        }
        if key.chars().any(char::is_control) {
            return Err(ProcessKeyError::ControlCharacter);
        }
        Ok(Self(key))
    }

    /// The key as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProcessKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Errors from constructing a [`ProcessKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessKeyError {
    /// Empty keys cannot identify anything.
    Empty,
    /// Control characters are rejected to keep keys log-safe.
    ControlCharacter,
}

impl fmt::Display for ProcessKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty process key"),
            Self::ControlCharacter => f.write_str("control character in process key"),
        }
    }
}

impl std::error::Error for ProcessKeyError {}

/// One site's identity plus its deterministic process key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SiteInstance {
    origin: OriginKey,
    process_key: ProcessKey,
}

impl SiteInstance {
    /// Builds an instance for a tuple origin.
    ///
    /// The key is derived from the full origin tuple, so different ports and
    /// schemes get different keys.
    pub fn for_origin(origin: Origin) -> Self {
        let key = OriginKey::tuple(origin);
        let process_key = ProcessKey(key.as_key());
        Self {
            origin: key,
            process_key,
        }
    }

    /// Builds an opaque instance from a caller-supplied id and reason.
    pub fn opaque(id: u64, reason: OpaqueReason) -> Self {
        let key = OriginKey::opaque(id, reason);
        let process_key = ProcessKey(key.as_key());
        Self {
            origin: key,
            process_key,
        }
    }

    /// Builds an instance from an explicit origin key and process key.
    pub fn with_process_key(origin: OriginKey, process_key: ProcessKey) -> Self {
        Self {
            origin,
            process_key,
        }
    }

    /// The origin identity.
    pub fn origin_key(&self) -> &OriginKey {
        &self.origin
    }

    /// The process key (data, not a handle).
    pub fn process_key(&self) -> &ProcessKey {
        &self.process_key
    }

    /// Tuple origin, if any.
    pub fn origin_tuple(&self) -> Option<&Origin> {
        self.origin.origin()
    }

    /// Schemeful site key, if this instance has a tuple origin.
    pub fn site_key(&self) -> Option<String> {
        self.origin_tuple().map(|origin| origin.site_key())
    }

    /// Capability scope matching exactly this tuple origin; `None` for
    /// opaque instances (no origin can be in scope).
    pub fn capability_scope(&self) -> Option<OriginScope> {
        self.origin_tuple()
            .map(|origin| OriginScope::Exact(origin.clone()))
    }
}

impl fmt::Display for SiteInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.origin, self.process_key)
    }
}

/// Why two navigations must not share a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IsolationReason {
    /// At least one origin is opaque.
    OpaqueOrigin,
    /// A sensitive scheme (e.g. `file:`, `data:`-backed, internal) is involved.
    SensitiveScheme,
    /// The schemeful sites differ.
    CrossSite,
    /// Same site but different tuple origins (e.g. a different port).
    DifferentOrigin,
}

impl IsolationReason {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpaqueOrigin => "opaque-origin",
            Self::SensitiveScheme => "sensitive-scheme",
            Self::CrossSite => "cross-site",
            Self::DifferentOrigin => "different-origin",
        }
    }
}

impl fmt::Display for IsolationReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Result of comparing two navigations under a [`SiteIsolationPolicy`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsolationDecision {
    /// The two instances may share a process. This is *not* a claim that any
    /// process will actually be created.
    MayShare,
    /// The two instances must not share a process, for the given reason.
    MustNotShare(IsolationReason),
}

impl IsolationDecision {
    /// Whether this decision forbids sharing.
    pub fn is_must_not_share(self) -> bool {
        matches!(self, Self::MustNotShare(_))
    }

    /// Whether this decision permits sharing.
    pub fn is_may_share(self) -> bool {
        matches!(self, Self::MayShare)
    }

    /// The reason, if sharing is forbidden.
    pub fn reason(self) -> Option<IsolationReason> {
        match self {
            Self::MayShare => None,
            Self::MustNotShare(reason) => Some(reason),
        }
    }
}

impl fmt::Display for IsolationDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MayShare => f.write_str("may-share"),
            Self::MustNotShare(reason) => write!(f, "must-not-share:{}", reason),
        }
    }
}

/// Policy controlling when two navigations must not share a process.
///
/// The default is strict: all four isolation toggles are enabled. Every
/// toggle is independent, so disabling cross-site isolation does not
/// implicitly change same-site-origin isolation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteIsolationPolicy {
    /// Isolate navigations whose schemeful sites differ.
    pub isolate_cross_site: bool,
    /// Isolate tuple origins that are same-site but not same-origin.
    pub isolate_same_site_origins: bool,
    /// Isolate origins using a sensitive scheme.
    pub isolate_sensitive_schemes: bool,
    /// Isolate opaque origins (each opaque instance is unique).
    pub isolate_opaque_origins: bool,
}

impl Default for SiteIsolationPolicy {
    fn default() -> Self {
        Self {
            isolate_cross_site: true,
            isolate_same_site_origins: true,
            isolate_sensitive_schemes: true,
            isolate_opaque_origins: true,
        }
    }
}

impl SiteIsolationPolicy {
    /// Strictest policy: all isolation rules enabled.
    pub fn strict() -> Self {
        Self::default()
    }

    /// Permissive policy: all isolation rules disabled (data-model only).
    pub fn permissive() -> Self {
        Self {
            isolate_cross_site: false,
            isolate_same_site_origins: false,
            isolate_sensitive_schemes: false,
            isolate_opaque_origins: false,
        }
    }

    /// Sets cross-site isolation.
    pub fn with_isolate_cross_site(mut self, value: bool) -> Self {
        self.isolate_cross_site = value;
        self
    }

    /// Sets same-site-origin isolation.
    pub fn with_isolate_same_site_origins(mut self, value: bool) -> Self {
        self.isolate_same_site_origins = value;
        self
    }

    /// Sets sensitive-scheme isolation.
    pub fn with_isolate_sensitive_schemes(mut self, value: bool) -> Self {
        self.isolate_sensitive_schemes = value;
        self
    }

    /// Sets opaque-origin isolation.
    pub fn with_isolate_opaque_origins(mut self, value: bool) -> Self {
        self.isolate_opaque_origins = value;
        self
    }

    /// Decides whether `a` and `b` must not share a process.
    ///
    /// Precedence: same instance → opaque → sensitive scheme → cross-site →
    /// same-site-different-origin → may share.
    pub fn decide(&self, a: &SiteInstance, b: &SiteInstance) -> IsolationDecision {
        if a == b {
            return IsolationDecision::MayShare;
        }
        let (Some(a_origin), Some(b_origin)) = (a.origin_tuple(), b.origin_tuple()) else {
            return if self.isolate_opaque_origins {
                IsolationDecision::MustNotShare(IsolationReason::OpaqueOrigin)
            } else {
                IsolationDecision::MayShare
            };
        };
        if self.isolate_sensitive_schemes
            && (is_sensitive_scheme(a_origin.scheme()) || is_sensitive_scheme(b_origin.scheme()))
        {
            return IsolationDecision::MustNotShare(IsolationReason::SensitiveScheme);
        }
        if !same_site(a_origin, b_origin) {
            return if self.isolate_cross_site {
                IsolationDecision::MustNotShare(IsolationReason::CrossSite)
            } else {
                IsolationDecision::MayShare
            };
        }
        if !same_origin(a_origin, b_origin) {
            return if self.isolate_same_site_origins {
                IsolationDecision::MustNotShare(IsolationReason::DifferentOrigin)
            } else {
                IsolationDecision::MayShare
            };
        }
        IsolationDecision::MayShare
    }

    /// Convenience wrapper around [`SiteIsolationPolicy::decide`].
    pub fn must_not_share(&self, a: &SiteInstance, b: &SiteInstance) -> bool {
        self.decide(a, b).is_must_not_share()
    }
}

/// Schemes treated as sensitive by the isolation decision table.
///
/// The list is explicit and deliberately small. Unknown schemes are *not*
/// sensitive: they are handled by the origin/site rules instead.
pub fn is_sensitive_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "file"
            | "about"
            | "data"
            | "blob"
            | "javascript"
            | "filesystem"
            | "chrome"
            | "chrome-extension"
            | "moz-extension"
    )
}

/// Why carrying a capability token across a navigation was denied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferDeny {
    /// A process boundary blocks carry-over, even with a valid token.
    ProcessBoundary(IsolationReason),
    /// The token check itself denied the operation.
    Capability(DenyReason),
    /// The target is opaque, so no origin can be checked against a token.
    OpaqueTarget,
}

/// Outcome of a capability-transfer check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferDecision {
    /// The token may be carried to the target (as far as this data model is
    /// concerned). No operation is executed.
    Allow,
    /// Carry-over is denied with a typed reason.
    Deny(TransferDeny),
}

impl TransferDecision {
    /// Whether carry-over is allowed.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    /// Whether carry-over is denied.
    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Deny(_))
    }
}

impl SiteIsolationPolicy {
    /// Checks whether an existing capability token can be carried from
    /// `source` to `target`.
    ///
    /// A required process boundary blocks carry-over first; only when the
    /// instances may share a process is the token checked against the
    /// target's origin and the requested operation. No IPC is sent and no
    /// navigation is performed.
    pub fn check_capability_transfer(
        &self,
        checker: &CapabilityChecker,
        token_id: u64,
        source: &SiteInstance,
        target: &SiteInstance,
        operation: Operation,
    ) -> TransferDecision {
        if let IsolationDecision::MustNotShare(reason) = self.decide(source, target) {
            return TransferDecision::Deny(TransferDeny::ProcessBoundary(reason));
        }
        let Some(origin) = target.origin_tuple() else {
            return TransferDecision::Deny(TransferDeny::OpaqueTarget);
        };
        match checker.check(token_id, origin, operation) {
            CheckResult::Allow => TransferDecision::Allow,
            CheckResult::Deny(reason) => TransferDecision::Deny(TransferDeny::Capability(reason)),
        }
    }
}

/// A browsing context group: the set of site instances a group already holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowsingContextGroup {
    id: u64,
    sites: Vec<SiteInstance>,
}

impl BrowsingContextGroup {
    /// Creates an empty group with a caller-supplied id.
    pub fn new(id: u64) -> Self {
        Self {
            id,
            sites: Vec::new(),
        }
    }

    /// Group identifier.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Site instances already in the group, in insertion order.
    pub fn sites(&self) -> &[SiteInstance] {
        &self.sites
    }

    /// Adds an instance if an equal one is not already present.
    /// Returns `true` when it was inserted.
    pub fn add(&mut self, site: SiteInstance) -> bool {
        if self.sites.contains(&site) {
            return false;
        }
        self.sites.push(site);
        true
    }

    /// Whether this group already contains `site`.
    pub fn contains(&self, site: &SiteInstance) -> bool {
        self.sites.contains(site)
    }

    /// Evaluates adding `site` against every current member.
    /// The first conflicting decision (in insertion order) wins.
    pub fn evaluate_join(
        &self,
        site: &SiteInstance,
        policy: &SiteIsolationPolicy,
    ) -> IsolationDecision {
        for existing in &self.sites {
            let decision = policy.decide(existing, site);
            if decision.is_must_not_share() {
                return decision;
            }
        }
        IsolationDecision::MayShare
    }

    /// Whether `site` may join this group without violating the policy.
    pub fn can_join(&self, site: &SiteInstance, policy: &SiteIsolationPolicy) -> bool {
        self.evaluate_join(site, policy).is_may_share()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::{Capability, OriginScope};
    use crate::origin::Origin;

    fn origin(url: &str) -> Origin {
        Origin::parse(url).unwrap()
    }

    fn instance(url: &str) -> SiteInstance {
        SiteInstance::for_origin(origin(url))
    }

    fn granted_checker(origin: &Origin, token_id: u64) -> CapabilityChecker {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            token_id,
            OriginScope::Exact(origin.clone()),
            &[Operation::ReadDom, Operation::NetworkFetch],
        ));
        checker
    }

    #[test]
    fn process_key_is_deterministic() {
        let a = instance("https://example.com");
        let b = instance("https://example.com/index");
        assert_eq!(a.process_key(), b.process_key());
        assert_eq!(a.process_key().as_str(), "origin:https://example.com");
    }

    #[test]
    fn process_key_differs_for_port_and_scheme() {
        let a = instance("https://example.com");
        assert_ne!(a, instance("https://example.com:8443"));
        assert_ne!(a, instance("http://example.com"));
        assert_ne!(
            a.process_key(),
            instance("https://example.org").process_key()
        );
    }

    #[test]
    fn opaque_process_keys_include_id_and_reason() {
        let a = SiteInstance::opaque(1, OpaqueReason::NonHierarchical);
        let b = SiteInstance::opaque(2, OpaqueReason::NonHierarchical);
        assert_ne!(a.process_key(), b.process_key());
        assert_eq!(a.process_key().as_str(), "opaque:1:non-hierarchical");
    }

    #[test]
    fn process_key_rejects_empty_and_control_characters() {
        assert_eq!(ProcessKey::new(""), Err(ProcessKeyError::Empty));
        assert_eq!(
            ProcessKey::new("bad\nkey"),
            Err(ProcessKeyError::ControlCharacter)
        );
        assert!(ProcessKey::new("valid-key").is_ok());
    }

    #[test]
    fn site_instance_accessors_agree_with_origin() {
        let site = instance("https://news.example.com:8443");
        assert_eq!(
            site.origin_tuple(),
            Some(&origin("https://news.example.com:8443"))
        );
        assert_eq!(site.site_key().as_deref(), Some("https://example.com"));
        assert_eq!(
            site.origin_key().as_key(),
            "origin:https://news.example.com:8443"
        );
        assert!(site
            .to_string()
            .contains("origin:https://news.example.com:8443@"));
    }

    #[test]
    fn tuple_site_exposes_exact_capability_scope() {
        let site = instance("https://example.com");
        assert_eq!(
            site.capability_scope(),
            Some(OriginScope::Exact(origin("https://example.com")))
        );
    }

    #[test]
    fn opaque_site_has_no_origin_or_scope() {
        let site = SiteInstance::opaque(7, OpaqueReason::SandboxedDocument);
        assert_eq!(site.origin_tuple(), None);
        assert_eq!(site.site_key(), None);
        assert_eq!(site.capability_scope(), None);
        assert_eq!(site.origin_key().origin(), None);
    }

    #[test]
    fn identical_instances_may_share() {
        let site = instance("https://example.com");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&site, &site),
            IsolationDecision::MayShare
        );
    }

    #[test]
    fn different_port_is_different_origin() {
        let a = instance("https://example.com");
        let b = instance("https://example.com:8443");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&a, &b),
            IsolationDecision::MustNotShare(IsolationReason::DifferentOrigin)
        );
    }

    #[test]
    fn same_site_subdomains_are_isolated_by_default() {
        let a = instance("https://news.example.com");
        let b = instance("https://shop.example.com");
        assert!(SiteIsolationPolicy::default().must_not_share(&a, &b));
        assert_eq!(
            SiteIsolationPolicy::default().decide(&a, &b).reason(),
            Some(IsolationReason::DifferentOrigin)
        );
    }

    #[test]
    fn same_site_subdomains_can_coalesce() {
        let a = instance("https://news.example.com");
        let b = instance("https://shop.example.com");
        let policy = SiteIsolationPolicy::default().with_isolate_same_site_origins(false);
        assert_eq!(policy.decide(&a, &b), IsolationDecision::MayShare);
    }

    #[test]
    fn cross_site_is_isolated_by_default() {
        let a = instance("https://example.com");
        let b = instance("https://example.org");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&a, &b),
            IsolationDecision::MustNotShare(IsolationReason::CrossSite)
        );
    }

    #[test]
    fn cross_site_isolation_can_be_disabled_independently() {
        let a = instance("https://example.com");
        let b = instance("https://example.org");
        let policy = SiteIsolationPolicy::default().with_isolate_cross_site(false);
        assert_eq!(policy.decide(&a, &b), IsolationDecision::MayShare);
        // Same-site but different origin is still isolated.
        let c = instance("https://shop.example.com");
        assert!(policy.must_not_share(&a, &c));
    }

    #[test]
    fn cross_scheme_is_cross_site() {
        let a = instance("https://example.com");
        let b = instance("http://example.com");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&a, &b),
            IsolationDecision::MustNotShare(IsolationReason::CrossSite)
        );
    }

    #[test]
    fn sensitive_scheme_is_isolated() {
        let file = SiteInstance::for_origin(Origin::new("file", "etc", None).unwrap());
        let https = instance("https://example.com");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&file, &https),
            IsolationDecision::MustNotShare(IsolationReason::SensitiveScheme)
        );
        assert!(is_sensitive_scheme("FILE"));
        assert!(is_sensitive_scheme("data"));
        assert!(!is_sensitive_scheme("https"));
    }

    #[test]
    fn sensitive_scheme_isolation_can_be_disabled() {
        let file = SiteInstance::for_origin(Origin::new("file", "etc", None).unwrap());
        let https = instance("https://example.com");
        let policy = SiteIsolationPolicy::default().with_isolate_sensitive_schemes(false);
        assert_eq!(
            policy.decide(&file, &https),
            IsolationDecision::MustNotShare(IsolationReason::CrossSite)
        );
    }

    #[test]
    fn opaque_vs_tuple_is_opaque_reason() {
        let opaque = SiteInstance::opaque(1, OpaqueReason::NonHierarchical);
        let https = instance("https://example.com");
        assert_eq!(
            SiteIsolationPolicy::default().decide(&opaque, &https),
            IsolationDecision::MustNotShare(IsolationReason::OpaqueOrigin)
        );
    }

    #[test]
    fn distinct_opaque_instances_are_isolated() {
        let a = SiteInstance::opaque(1, OpaqueReason::UniqueContext);
        let b = SiteInstance::opaque(2, OpaqueReason::UniqueContext);
        assert_eq!(
            SiteIsolationPolicy::default().decide(&a, &b),
            IsolationDecision::MustNotShare(IsolationReason::OpaqueOrigin)
        );
    }

    #[test]
    fn opaque_isolation_can_be_disabled() {
        let a = SiteInstance::opaque(1, OpaqueReason::UniqueContext);
        let b = instance("https://example.com");
        let policy = SiteIsolationPolicy::default().with_isolate_opaque_origins(false);
        assert_eq!(policy.decide(&a, &b), IsolationDecision::MayShare);
    }

    #[test]
    fn permissive_policy_allows_cross_origin_sharing() {
        let a = instance("https://example.com");
        let b = instance("http://other.org:8443");
        assert_eq!(
            SiteIsolationPolicy::permissive().decide(&a, &b),
            IsolationDecision::MayShare
        );
        assert_ne!(
            SiteIsolationPolicy::permissive(),
            SiteIsolationPolicy::strict()
        );
    }

    #[test]
    fn policy_builder_sets_every_toggle() {
        let policy = SiteIsolationPolicy::strict()
            .with_isolate_cross_site(false)
            .with_isolate_same_site_origins(false)
            .with_isolate_sensitive_schemes(false)
            .with_isolate_opaque_origins(false);
        assert_eq!(policy, SiteIsolationPolicy::permissive());
    }

    #[test]
    fn decision_helpers_and_display() {
        let must = IsolationDecision::MustNotShare(IsolationReason::CrossSite);
        assert!(must.is_must_not_share());
        assert!(!must.is_may_share());
        assert_eq!(must.reason(), Some(IsolationReason::CrossSite));
        assert_eq!(must.to_string(), "must-not-share:cross-site");
        assert_eq!(IsolationDecision::MayShare.to_string(), "may-share");
        assert!(IsolationDecision::MayShare.reason().is_none());
    }

    #[test]
    fn opaque_reasons_have_stable_names() {
        assert_eq!(OpaqueReason::NonHierarchical.as_str(), "non-hierarchical");
        assert_eq!(
            OpaqueReason::SandboxedDocument.to_string(),
            "sandboxed-document"
        );
        assert_eq!(OpaqueReason::UniqueContext.as_str(), "unique-context");
    }

    #[test]
    fn browsing_context_group_tracks_sites() {
        let mut group = BrowsingContextGroup::new(42);
        assert_eq!(group.id(), 42);
        assert!(group.sites().is_empty());
        let site = instance("https://example.com");
        assert!(group.add(site.clone()));
        assert!(group.contains(&site));
        assert!(!group.add(site));
        assert_eq!(group.sites().len(), 1);
    }

    #[test]
    fn group_join_is_denied_on_conflict() {
        let mut group = BrowsingContextGroup::new(1);
        group.add(instance("https://example.com"));
        let conflict = instance("https://example.org");
        let policy = SiteIsolationPolicy::default();
        assert_eq!(
            group.evaluate_join(&conflict, &policy),
            IsolationDecision::MustNotShare(IsolationReason::CrossSite)
        );
        assert!(!group.can_join(&conflict, &policy));
    }

    #[test]
    fn group_accepts_same_origin_and_coalesced_sites() {
        let mut group = BrowsingContextGroup::new(1);
        group.add(instance("https://example.com"));
        assert!(group.can_join(
            &instance("https://example.com/index"),
            &SiteIsolationPolicy::default()
        ));
        let policy = SiteIsolationPolicy::default().with_isolate_same_site_origins(false);
        assert!(group.can_join(&instance("https://shop.example.com"), &policy));
    }

    #[test]
    fn capability_transfer_blocked_by_process_boundary() {
        let source = instance("https://example.com");
        let target = instance("https://example.org");
        let checker = granted_checker(&origin("https://example.com"), 9);
        let decision = SiteIsolationPolicy::default().check_capability_transfer(
            &checker,
            9,
            &source,
            &target,
            Operation::ReadDom,
        );
        assert_eq!(
            decision,
            TransferDecision::Deny(TransferDeny::ProcessBoundary(IsolationReason::CrossSite))
        );
        assert!(decision.is_denied());
    }

    #[test]
    fn capability_transfer_allowed_when_sharing_and_token_valid() {
        let source = instance("https://example.com/a");
        let target = instance("https://example.com/b");
        let checker = granted_checker(&origin("https://example.com"), 9);
        let decision = SiteIsolationPolicy::default().check_capability_transfer(
            &checker,
            9,
            &source,
            &target,
            Operation::NetworkFetch,
        );
        assert_eq!(decision, TransferDecision::Allow);
        assert!(decision.is_allowed());
    }

    #[test]
    fn capability_transfer_denies_unknown_token() {
        let site = instance("https://example.com");
        let checker = CapabilityChecker::new();
        assert_eq!(
            SiteIsolationPolicy::default().check_capability_transfer(
                &checker,
                99,
                &site,
                &site,
                Operation::ReadDom,
            ),
            TransferDecision::Deny(TransferDeny::Capability(DenyReason::UnknownToken(99)))
        );
    }

    #[test]
    fn capability_transfer_denies_ungranted_operation() {
        let site = instance("https://example.com");
        let checker = granted_checker(&origin("https://example.com"), 9);
        assert_eq!(
            SiteIsolationPolicy::default().check_capability_transfer(
                &checker,
                9,
                &site,
                &site,
                Operation::FileWrite,
            ),
            TransferDecision::Deny(TransferDeny::Capability(DenyReason::OperationNotGranted {
                token: 9,
                operation: Operation::FileWrite,
            }))
        );
    }

    #[test]
    fn capability_transfer_denies_opaque_target() {
        let site = instance("https://example.com");
        let opaque = SiteInstance::opaque(1, OpaqueReason::NonHierarchical);
        let checker = granted_checker(&origin("https://example.com"), 9);
        let policy = SiteIsolationPolicy::default().with_isolate_opaque_origins(false);
        assert_eq!(
            policy.check_capability_transfer(&checker, 9, &site, &opaque, Operation::ReadDom),
            TransferDecision::Deny(TransferDeny::OpaqueTarget)
        );
    }

    #[test]
    fn with_process_key_keeps_explicit_mapping() {
        let origin_key = OriginKey::tuple(origin("https://example.com"));
        let key = ProcessKey::new("custom-key").unwrap();
        let site = SiteInstance::with_process_key(origin_key.clone(), key.clone());
        assert_eq!(site.process_key(), &key);
        assert_eq!(site.origin_key(), &origin_key);
        assert_eq!(site.to_string(), "origin:https://example.com@custom-key");
    }
}
