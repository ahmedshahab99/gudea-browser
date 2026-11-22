//! Typed capability tokens for secure IPC, with a deny-by-default checker.
//!
//! The intended model is that renderer-side code never gets to perform an IPC
//! operation merely by naming it: it must present a capability token whose
//! scope contains the caller's origin and whose operation set contains the
//! requested operation. Unknown tokens, out-of-scope origins and unlisted
//! operations are all denied.
//!
//! ## Honest scope
//!
//! * Tokens are plain data. Their **integrity is the caller's responsibility**:
//!   this crate does not sign them, does not keep a secret, and does not
//!   authenticate the sender of an IPC message. A caller that can fabricate
//!   an `id` this checker knows about can bypass it — real deployment needs
//!   unforgeable handles owned by the browser process.
//! * No sandboxing, process isolation, OS capability mechanism, or
//!   certificate validation is implemented here. This is a policy data model
//!   only.
//! * Attenuation ([`Capability::attenuate`]) only reduces the operation set.
//!   It cannot narrow a scope; that would need a separate, explicit policy.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use crate::origin::{registrable_domain, Origin};

/// An IPC operation that a token may permit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Operation {
    /// Read the document's DOM.
    ReadDom,
    /// Mutate the document's DOM.
    WriteDom,
    /// Perform a network fetch.
    NetworkFetch,
    /// Read from profile storage.
    StorageRead,
    /// Write to profile storage.
    StorageWrite,
    /// Read the system clipboard.
    ClipboardRead,
    /// Write to the system clipboard.
    ClipboardWrite,
    /// Read a local file.
    FileRead,
    /// Write a local file.
    FileWrite,
    /// Read stored credentials (password manager). Consumers must additionally
    /// require an `OriginScope::Exact` scope; see
    /// [`CapabilityChecker::check_exact_origin`].
    CredentialRead,
    /// Write stored credentials (password manager).
    CredentialWrite,
}

impl Operation {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Operation::ReadDom => "read-dom",
            Operation::WriteDom => "write-dom",
            Operation::NetworkFetch => "network-fetch",
            Operation::StorageRead => "storage-read",
            Operation::StorageWrite => "storage-write",
            Operation::ClipboardRead => "clipboard-read",
            Operation::ClipboardWrite => "clipboard-write",
            Operation::FileRead => "file-read",
            Operation::FileWrite => "file-write",
            Operation::CredentialRead => "credential-read",
            Operation::CredentialWrite => "credential-write",
        }
    }
}

impl Operation {
    /// Inverse of [`Operation::as_str`]: parses a stable wire name.
    ///
    /// Unknown names return `None` so that callers can deny by default.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "read-dom" => Some(Self::ReadDom),
            "write-dom" => Some(Self::WriteDom),
            "network-fetch" => Some(Self::NetworkFetch),
            "storage-read" => Some(Self::StorageRead),
            "storage-write" => Some(Self::StorageWrite),
            "clipboard-read" => Some(Self::ClipboardRead),
            "clipboard-write" => Some(Self::ClipboardWrite),
            "file-read" => Some(Self::FileRead),
            "file-write" => Some(Self::FileWrite),
            "credential-read" => Some(Self::CredentialRead),
            "credential-write" => Some(Self::CredentialWrite),
            _ => None,
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The origin scope of a capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginScope {
    /// Exactly one origin (tuple match).
    Exact(Origin),
    /// A schemeful site: a scheme plus a (heuristic) registrable domain.
    Site {
        /// Lowercase scheme.
        scheme: String,
        /// Registrable domain from [`registrable_domain`].
        registrable_domain: String,
    },
    /// Any origin. Granting this is powerful; it is offered for data-model
    /// completeness, and the checker still requires an explicit operation.
    Any,
}

impl OriginScope {
    /// Builds a site scope from an origin using the documented registrable
    /// domain heuristic.
    pub fn for_site(origin: &Origin) -> Self {
        OriginScope::Site {
            scheme: origin.scheme().to_string(),
            registrable_domain: registrable_domain(origin.host()),
        }
    }

    /// Whether `origin` falls within this scope.
    pub fn contains(&self, origin: &Origin) -> bool {
        match self {
            OriginScope::Exact(allowed) => allowed == origin,
            OriginScope::Site {
                scheme,
                registrable_domain: domain,
            } => &origin.scheme() == scheme && registrable_domain(origin.host()) == *domain,
            OriginScope::Any => true,
        }
    }
}

impl fmt::Display for OriginScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OriginScope::Exact(origin) => write!(f, "origin:{}", origin.origin_key()),
            OriginScope::Site {
                scheme,
                registrable_domain,
            } => write!(f, "site:{}://{}", scheme, registrable_domain),
            OriginScope::Any => f.write_str("any-origin"),
        }
    }
}

/// A typed capability token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    id: u64,
    scope: OriginScope,
    operations: BTreeSet<Operation>,
    label: String,
}

impl Capability {
    /// Creates a token with an empty label. An empty operation set grants
    /// nothing (the checker denies by default).
    pub fn new(id: u64, scope: OriginScope, operations: &[Operation]) -> Self {
        Self::with_label(id, scope, operations, "")
    }

    /// Creates a token with a diagnostic label (not used for authorization).
    pub fn with_label(
        id: u64,
        scope: OriginScope,
        operations: &[Operation],
        label: impl Into<String>,
    ) -> Self {
        Self {
            id,
            scope,
            operations: operations.iter().copied().collect(),
            label: label.into(),
        }
    }

    /// Token identifier used by the checker for lookup.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The origin scope of this token.
    pub fn scope(&self) -> &OriginScope {
        &self.scope
    }

    /// Granted operations, sorted by enum order.
    pub fn operations(&self) -> &BTreeSet<Operation> {
        &self.operations
    }

    /// Diagnostic label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Whether this token directly grants `operation`.
    pub fn grants(&self, operation: Operation) -> bool {
        self.operations.contains(&operation)
    }

    /// Whether `origin` is inside this token's scope.
    pub fn matches_origin(&self, origin: &Origin) -> bool {
        self.scope.contains(origin)
    }

    /// Creates a strictly attenuated token with a new id and a subset of the
    /// original operations.
    ///
    /// Returns `None` if any requested operation is not already granted, so
    /// privilege cannot be escalated through attenuation. The scope is kept
    /// unchanged.
    pub fn attenuate(&self, new_id: u64, operations: &[Operation]) -> Option<Self> {
        if operations.iter().any(|op| !self.grants(*op)) {
            return None;
        }
        Some(Self {
            id: new_id,
            scope: self.scope.clone(),
            operations: operations.iter().copied().collect(),
            label: self.label.clone(),
        })
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "capability#{} ({})", self.id, self.scope)
    }
}

/// Why an IPC request was denied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DenyReason {
    /// No capability with this id has been granted to this checker.
    UnknownToken(u64),
    /// The token exists but does not grant this operation.
    OperationNotGranted {
        /// Presented token id.
        token: u64,
        /// Operation that was requested.
        operation: Operation,
    },
    /// The caller's origin is outside the token's scope.
    OriginOutOfScope {
        /// Presented token id.
        token: u64,
        /// Canonical origin key of the caller.
        origin: String,
        /// Scope the token was granted for.
        scope: OriginScope,
    },
}

impl fmt::Display for DenyReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DenyReason::UnknownToken(id) => write!(f, "unknown capability token {}", id),
            DenyReason::OperationNotGranted { token, operation } => {
                write!(f, "token {} does not grant {}", token, operation)
            }
            DenyReason::OriginOutOfScope {
                token,
                origin,
                scope,
            } => write!(
                f,
                "token {} not valid for origin {} (scope {})",
                token, origin, scope
            ),
        }
    }
}

/// Result of a capability check. Deny is the default for every failure mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckResult {
    /// The operation is permitted.
    Allow,
    /// The operation is denied, with a reason.
    Deny(DenyReason),
}

impl CheckResult {
    /// Whether the check allows the operation.
    pub fn is_allowed(&self) -> bool {
        matches!(self, CheckResult::Allow)
    }

    /// Whether the check denies the operation.
    pub fn is_denied(&self) -> bool {
        matches!(self, CheckResult::Deny(_))
    }
}

/// A single IPC authorization request.
#[derive(Clone, Copy, Debug)]
pub struct IpcRequest<'a> {
    /// Presented token id.
    pub token_id: u64,
    /// Origin of the caller.
    pub origin: &'a Origin,
    /// Operation being requested.
    pub operation: Operation,
}

/// A deny-by-default capability checker.
///
/// An empty checker denies everything. [`CapabilityChecker::grant`] registers
/// a token by id; a later grant with the same id replaces the earlier token.
#[derive(Clone, Debug, Default)]
pub struct CapabilityChecker {
    capabilities: HashMap<u64, Capability>,
}

impl CapabilityChecker {
    /// Creates an empty checker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Grants (or replaces) a token by id. Returns the previous token, if
    /// any.
    pub fn grant(&mut self, capability: Capability) -> Option<Capability> {
        self.capabilities.insert(capability.id(), capability)
    }

    /// Revokes a token by id. Returns `true` if one was present.
    pub fn revoke(&mut self, id: u64) -> bool {
        self.capabilities.remove(&id).is_some()
    }

    /// Looks up a currently granted token by id.
    pub fn get(&self, id: u64) -> Option<&Capability> {
        self.capabilities.get(&id)
    }

    /// Number of granted tokens.
    pub fn len(&self) -> usize {
        self.capabilities.len()
    }

    /// Whether no tokens are granted.
    pub fn is_empty(&self) -> bool {
        self.capabilities.is_empty()
    }

    /// Checks a presented token, caller origin and operation.
    ///
    /// Denial order (first failure wins): unknown token → operation not
    /// granted → origin out of scope.
    pub fn check(&self, token_id: u64, origin: &Origin, operation: Operation) -> CheckResult {
        let capability = match self.capabilities.get(&token_id) {
            Some(capability) => capability,
            None => return CheckResult::Deny(DenyReason::UnknownToken(token_id)),
        };
        if !capability.grants(operation) {
            return CheckResult::Deny(DenyReason::OperationNotGranted {
                token: token_id,
                operation,
            });
        }
        if !capability.matches_origin(origin) {
            return CheckResult::Deny(DenyReason::OriginOutOfScope {
                token: token_id,
                origin: origin.origin_key(),
                scope: capability.scope().clone(),
            });
        }
        CheckResult::Allow
    }

    /// Convenience wrapper around [`CapabilityChecker::check`].
    pub fn check_request(&self, request: &IpcRequest<'_>) -> CheckResult {
        self.check(request.token_id, request.origin, request.operation)
    }

    /// Stricter check for origin-secret data such as stored credentials.
    ///
    /// Runs the normal deny-by-default [`CapabilityChecker::check`] first
    /// (unknown token, ungranted operation and out-of-scope origin all deny),
    /// then additionally requires the token's scope to be
    /// [`OriginScope::Exact`] for `origin`. A [`OriginScope::Site`] or
    /// [`OriginScope::Any`] token that the ordinary check would allow is
    /// **rejected** here: a grant for one origin cannot be replayed against a
    /// sibling or unrelated origin.
    ///
    /// This is a policy check on plain data; it does not authenticate the IPC
    /// sender (see the module's "Honest scope" notes).
    pub fn check_exact_origin(
        &self,
        token_id: u64,
        origin: &Origin,
        operation: Operation,
    ) -> CheckResult {
        let base = self.check(token_id, origin, operation);
        if !base.is_allowed() {
            return base;
        }
        // `check` allowed, so the token exists; re-read it to inspect scope.
        let capability = match self.capabilities.get(&token_id) {
            Some(capability) => capability,
            None => return CheckResult::Deny(DenyReason::UnknownToken(token_id)),
        };
        if !matches!(capability.scope(), OriginScope::Exact(exact) if exact == origin) {
            return CheckResult::Deny(DenyReason::OriginOutOfScope {
                token: token_id,
                origin: origin.origin_key(),
                scope: capability.scope().clone(),
            });
        }
        CheckResult::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(url: &str) -> Origin {
        Origin::parse(url).unwrap()
    }

    #[test]
    fn empty_checker_denies_by_default() {
        let checker = CapabilityChecker::new();
        assert!(checker.is_empty());
        let result = checker.check(1, &origin("https://example.com"), Operation::ReadDom);
        assert_eq!(result, CheckResult::Deny(DenyReason::UnknownToken(1)));
        assert!(result.is_denied());
    }

    #[test]
    fn granted_operation_for_exact_origin_is_allowed() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            7,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::ReadDom],
        ));
        assert_eq!(checker.len(), 1);
        assert_eq!(
            checker.check(7, &origin("https://example.com"), Operation::ReadDom),
            CheckResult::Allow
        );
    }

    #[test]
    fn ungranted_operation_is_denied() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            7,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::ReadDom],
        ));
        assert_eq!(
            checker.check(7, &origin("https://example.com"), Operation::WriteDom),
            CheckResult::Deny(DenyReason::OperationNotGranted {
                token: 7,
                operation: Operation::WriteDom,
            })
        );
    }

    #[test]
    fn out_of_scope_origin_is_denied() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            7,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::NetworkFetch],
        ));
        let result = checker.check(7, &origin("https://evil.test"), Operation::NetworkFetch);
        assert_eq!(
            result,
            CheckResult::Deny(DenyReason::OriginOutOfScope {
                token: 7,
                origin: "https://evil.test".to_string(),
                scope: OriginScope::Exact(origin("https://example.com")),
            })
        );
    }

    #[test]
    fn exact_scope_rejects_port_and_scheme_mismatches() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            1,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::StorageRead],
        ));
        assert!(checker
            .check(
                1,
                &origin("https://example.com:8443"),
                Operation::StorageRead
            )
            .is_denied());
        assert!(checker
            .check(1, &origin("http://example.com"), Operation::StorageRead)
            .is_denied());
    }

    #[test]
    fn site_scope_covers_sibling_subdomains_only_on_same_scheme() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            2,
            OriginScope::for_site(&origin("https://shop.example.com")),
            &[Operation::StorageWrite],
        ));
        assert!(checker
            .check(
                2,
                &origin("https://news.example.com"),
                Operation::StorageWrite
            )
            .is_allowed());
        assert!(checker
            .check(2, &origin("https://example.org"), Operation::StorageWrite)
            .is_denied());
        assert!(checker
            .check(
                2,
                &origin("http://news.example.com"),
                Operation::StorageWrite
            )
            .is_denied());
    }

    #[test]
    fn site_scope_honors_multi_label_suffix_heuristic() {
        let scope = OriginScope::for_site(&origin("https://a.example.co.uk"));
        assert!(scope.contains(&origin("https://b.example.co.uk")));
        assert!(!scope.contains(&origin("https://c.other.co.uk")));
        assert_eq!(scope.to_string(), "site:https://example.co.uk");
    }

    #[test]
    fn any_scope_still_requires_an_explicit_operation() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            3,
            OriginScope::Any,
            &[Operation::ClipboardWrite],
        ));
        assert!(checker
            .check(3, &origin("https://evil.test"), Operation::ClipboardWrite)
            .is_allowed());
        assert!(checker
            .check(3, &origin("https://evil.test"), Operation::FileRead)
            .is_denied());
    }

    #[test]
    fn revocation_immediately_denies() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(4, OriginScope::Any, &[Operation::FileRead]));
        assert!(checker
            .check(4, &origin("https://example.com"), Operation::FileRead)
            .is_allowed());
        assert!(checker.revoke(4));
        assert!(!checker.revoke(4));
        assert_eq!(
            checker.check(4, &origin("https://example.com"), Operation::FileRead),
            CheckResult::Deny(DenyReason::UnknownToken(4))
        );
    }

    #[test]
    fn regrant_replaces_previous_token() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(5, OriginScope::Any, &[Operation::FileRead]));
        let previous = checker.grant(Capability::new(
            5,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::FileWrite],
        ));
        assert_eq!(previous.unwrap().label(), "");
        assert_eq!(checker.len(), 1);
        assert!(checker
            .check(5, &origin("https://example.com"), Operation::FileRead)
            .is_denied());
        assert!(checker
            .check(5, &origin("https://example.com"), Operation::FileWrite)
            .is_allowed());
    }

    #[test]
    fn attenuation_cannot_escalate_privileges() {
        let token = Capability::new(
            9,
            OriginScope::Exact(origin("https://example.com")),
            &[Operation::ReadDom, Operation::StorageRead],
        );
        let narrowed = token
            .attenuate(10, &[Operation::ReadDom])
            .expect("subset must succeed");
        assert_eq!(narrowed.id(), 10);
        assert_eq!(narrowed.scope(), token.scope());
        assert!(narrowed.grants(Operation::ReadDom));
        assert!(!narrowed.grants(Operation::StorageRead));
        assert!(token.attenuate(11, &[Operation::FileWrite]).is_none());
        assert!(token
            .attenuate(12, &[Operation::ReadDom, Operation::FileWrite])
            .is_none());
    }

    #[test]
    fn check_request_wrapper_matches_check() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::with_label(
            6,
            OriginScope::Any,
            &[Operation::NetworkFetch],
            "renderer-fetch",
        ));
        let caller = origin("https://example.com");
        let request = IpcRequest {
            token_id: 6,
            origin: &caller,
            operation: Operation::NetworkFetch,
        };
        assert_eq!(checker.check_request(&request), CheckResult::Allow);
        assert_eq!(checker.get(6).map(|c| c.label()), Some("renderer-fetch"));
    }

    #[test]
    fn exact_origin_check_allows_matching_exact_grant() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            20,
            OriginScope::Exact(origin("https://vault.example")),
            &[Operation::CredentialRead],
        ));
        assert_eq!(
            checker.check_exact_origin(
                20,
                &origin("https://vault.example"),
                Operation::CredentialRead
            ),
            CheckResult::Allow
        );
    }

    #[test]
    fn exact_origin_check_rejects_other_origin() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            21,
            OriginScope::Exact(origin("https://vault.example")),
            &[Operation::CredentialRead],
        ));
        assert!(checker
            .check_exact_origin(21, &origin("https://evil.test"), Operation::CredentialRead)
            .is_denied());
    }

    #[test]
    fn exact_origin_check_rejects_site_and_any_scopes() {
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            22,
            OriginScope::for_site(&origin("https://a.example.com")),
            &[Operation::CredentialRead],
        ));
        checker.grant(Capability::new(
            23,
            OriginScope::Any,
            &[Operation::CredentialRead],
        ));
        // Ordinary check allows Site/Any scopes.
        assert!(checker
            .check(
                22,
                &origin("https://b.example.com"),
                Operation::CredentialRead
            )
            .is_allowed());
        assert!(checker
            .check(
                23,
                &origin("https://b.example.com"),
                Operation::CredentialRead
            )
            .is_allowed());
        // The stricter credential check does not.
        assert!(checker
            .check_exact_origin(
                22,
                &origin("https://b.example.com"),
                Operation::CredentialRead
            )
            .is_denied());
        assert!(checker
            .check_exact_origin(
                23,
                &origin("https://b.example.com"),
                Operation::CredentialRead
            )
            .is_denied());
    }

    #[test]
    fn exact_origin_check_denies_unknown_token_and_missing_operation() {
        let checker = CapabilityChecker::new();
        assert_eq!(
            checker.check_exact_origin(
                24,
                &origin("https://vault.example"),
                Operation::CredentialRead
            ),
            CheckResult::Deny(DenyReason::UnknownToken(24))
        );
        let mut checker = CapabilityChecker::new();
        checker.grant(Capability::new(
            25,
            OriginScope::Exact(origin("https://vault.example")),
            &[Operation::CredentialWrite],
        ));
        assert_eq!(
            checker.check_exact_origin(
                25,
                &origin("https://vault.example"),
                Operation::CredentialRead
            ),
            CheckResult::Deny(DenyReason::OperationNotGranted {
                token: 25,
                operation: Operation::CredentialRead,
            })
        );
    }

    #[test]
    fn credential_operations_have_stable_names() {
        assert_eq!(Operation::CredentialRead.as_str(), "credential-read");
        assert_eq!(Operation::CredentialWrite.as_str(), "credential-write");
    }

    #[test]
    fn operation_names_round_trip_and_unknown_names_are_rejected() {
        let all = [
            Operation::ReadDom,
            Operation::WriteDom,
            Operation::NetworkFetch,
            Operation::StorageRead,
            Operation::StorageWrite,
            Operation::ClipboardRead,
            Operation::ClipboardWrite,
            Operation::FileRead,
            Operation::FileWrite,
            Operation::CredentialRead,
            Operation::CredentialWrite,
        ];
        for operation in all {
            assert_eq!(Operation::from_name(operation.as_str()), Some(operation));
        }
        assert_eq!(Operation::from_name(""), None);
        assert_eq!(Operation::from_name("READ-DOM"), None);
        assert_eq!(Operation::from_name("execute-arbitrary-code"), None);
    }
}
