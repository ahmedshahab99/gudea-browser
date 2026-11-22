//! Process capability attestation: bind a child process key to the operations
//! it may exercise.
//!
//! [`ProcessCapabilityAttestation`] is a deny-by-default policy record. It ties
//! one [`ProcessKey`] (the string key produced by site isolation) to a set of
//! [`Operation`]s that a child bearing that key is allowed to perform, scoped
//! by origin. A checker with no matching grant denies every request; a wrong
//! process key denies before any operation is considered.
//!
//! ## Honest scope
//!
//! * This is **policy data**, not OS enforcement. It does not spawn or inspect
//!   processes, does not authenticate an IPC sender, and does not make a token
//!   unforgeable. The caller must present the process key and origin from a
//!   trusted source and must actually honour the returned decision.
//! * Attestations are ordinary values; any code that can construct one can
//!   grant itself permissions. Real isolation needs unforgeable handles owned
//!   by a trusted broker.
//! * No sandboxing, seccomp, Job Objects, capability dropping or privilege
//!   reduction is performed here or anywhere in this crate.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::capability::Operation;
use crate::origin::Origin;
use crate::site_isolation::ProcessKey;

/// Why an attestation check denied a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttestationDeny {
    /// The presented process key does not match the attestation's key.
    ProcessKeyMismatch {
        /// Key recorded in the attestation.
        expected: ProcessKey,
        /// Key presented by the caller.
        actual: ProcessKey,
    },
    /// The wire-level operation name is not a known [`Operation`].
    UnknownOperation(String),
    /// The wire-level origin string could not be parsed.
    InvalidOrigin(String),
    /// The process key is known but no grant covers this origin at all.
    NoGrant {
        /// Key recorded in the attestation.
        process_key: ProcessKey,
        /// Canonical origin key of the caller.
        origin: String,
    },
    /// A grant covers the origin (or all origins) but not this operation.
    OperationNotAttested {
        /// Key recorded in the attestation.
        process_key: ProcessKey,
        /// Canonical origin key of the caller.
        origin: String,
        /// Operation that was requested.
        operation: Operation,
    },
}

impl fmt::Display for AttestationDeny {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProcessKeyMismatch { expected, actual } => write!(
                f,
                "process key mismatch: attested {} but caller presented {}",
                expected, actual
            ),
            Self::UnknownOperation(name) => write!(f, "unknown operation {:?}", name),
            Self::InvalidOrigin(origin) => write!(f, "invalid origin {:?}", origin),
            Self::NoGrant {
                process_key,
                origin,
            } => {
                write!(
                    f,
                    "no attested grant for {} at origin {}",
                    process_key, origin
                )
            }
            Self::OperationNotAttested {
                process_key,
                origin,
                operation,
            } => write!(
                f,
                "process {} is not attested for {} at origin {}",
                process_key, operation, origin
            ),
        }
    }
}

impl std::error::Error for AttestationDeny {}

/// Outcome of an attestation check. Deny is the default for every failure mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttestationDecision {
    /// The request may be dispatched (as far as this data model is concerned).
    Allow,
    /// The request must not be dispatched, with a typed reason.
    Deny(AttestationDeny),
}

impl AttestationDecision {
    /// Whether the decision allows dispatch.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    /// Whether the decision denies dispatch.
    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Deny(_))
    }
}

impl fmt::Display for AttestationDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allow => f.write_str("attestation-allow"),
            Self::Deny(reason) => write!(f, "attestation-deny:{}", reason),
        }
    }
}

/// A deny-by-default attestation record for one child process key.
///
/// Constructed with [`ProcessCapabilityAttestation::new`], it grants nothing.
/// Use [`ProcessCapabilityAttestation::grant`] and
/// [`ProcessCapabilityAttestation::grant_any`] to add explicit permissions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessCapabilityAttestation {
    process_key: ProcessKey,
    grants: BTreeMap<String, BTreeSet<Operation>>,
    wildcard: BTreeSet<Operation>,
}

impl ProcessCapabilityAttestation {
    /// Creates an attestation for `process_key` that grants **nothing**.
    pub fn new(process_key: ProcessKey) -> Self {
        Self {
            process_key,
            grants: BTreeMap::new(),
            wildcard: BTreeSet::new(),
        }
    }

    /// The process key this attestation is bound to.
    pub fn process_key(&self) -> &ProcessKey {
        &self.process_key
    }

    /// Adds an origin-scoped grant, replacing any previous grant for the same
    /// canonical origin key. Returns `self` for chaining.
    pub fn grant(mut self, origin: &Origin, operations: &[Operation]) -> Self {
        self.grants
            .insert(origin.origin_key(), operations.iter().copied().collect());
        self
    }

    /// Adds operations allowed at any origin. Returns `self` for chaining.
    pub fn grant_any(mut self, operations: &[Operation]) -> Self {
        self.wildcard.extend(operations.iter().copied());
        self
    }

    /// Whether this attestation contains no grants at all.
    pub fn is_empty(&self) -> bool {
        self.grants.is_empty() && self.wildcard.is_empty()
    }

    /// Checks a presented process key, caller origin and operation.
    ///
    /// Denial order (first failure wins): wrong process key → no grant for
    /// origin → operation not attested. An unknown operation name or an
    /// unparseable origin (from the string-based helper) also denies.
    pub fn check(
        &self,
        process_key: &ProcessKey,
        origin: &Origin,
        operation: Operation,
    ) -> AttestationDecision {
        if process_key != &self.process_key {
            return AttestationDecision::Deny(AttestationDeny::ProcessKeyMismatch {
                expected: self.process_key.clone(),
                actual: process_key.clone(),
            });
        }
        let origin_key = origin.origin_key();
        let direct = self.grants.get(&origin_key);
        let direct_allows = direct.is_some_and(|ops| ops.contains(&operation));
        let wildcard_allows = self.wildcard.contains(&operation);
        if direct_allows || wildcard_allows {
            return AttestationDecision::Allow;
        }
        if direct.is_some() || !self.wildcard.is_empty() {
            AttestationDecision::Deny(AttestationDeny::OperationNotAttested {
                process_key: self.process_key.clone(),
                origin: origin_key,
                operation,
            })
        } else {
            AttestationDecision::Deny(AttestationDeny::NoGrant {
                process_key: self.process_key.clone(),
                origin: origin_key,
            })
        }
    }

    /// String-based helper for checking a decoded IPC request without parsing
    /// the origin and operation in the caller. Both strings come from the wire
    /// and are therefore validated here rather than trusted.
    pub fn check_strings(
        &self,
        process_key: &ProcessKey,
        origin_key: &str,
        operation_name: &str,
    ) -> AttestationDecision {
        let Some(operation) = Operation::from_name(operation_name) else {
            return AttestationDecision::Deny(AttestationDeny::UnknownOperation(
                operation_name.to_string(),
            ));
        };
        let Ok(origin) = Origin::parse(origin_key) else {
            return AttestationDecision::Deny(AttestationDeny::InvalidOrigin(
                origin_key.to_string(),
            ));
        };
        self.check(process_key, &origin, operation)
    }

    /// All operations attested at `origin`, including any wildcard grants.
    /// Useful for diagnostics; it does not authorize anything by itself.
    pub fn allowed_operations(&self, origin: &Origin) -> BTreeSet<Operation> {
        let mut ops = self.wildcard.clone();
        if let Some(direct) = self.grants.get(&origin.origin_key()) {
            ops.extend(direct.iter().copied());
        }
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site_isolation::{OpaqueReason, SiteInstance};

    fn key(url: &str) -> ProcessKey {
        SiteInstance::for_origin(Origin::parse(url).unwrap())
            .process_key()
            .clone()
    }

    fn origin(url: &str) -> Origin {
        Origin::parse(url).unwrap()
    }

    #[test]
    fn fresh_attestation_denies_everything() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"));
        assert!(att.is_empty());
        let decision = att.check(
            &key("https://example.com"),
            &origin("https://example.com"),
            Operation::ReadDom,
        );
        assert!(decision.is_denied());
        assert_eq!(
            decision,
            AttestationDecision::Deny(AttestationDeny::NoGrant {
                process_key: key("https://example.com"),
                origin: "https://example.com".to_string(),
            })
        );
    }

    #[test]
    fn grants_allow_only_the_attested_operation() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(&origin("https://example.com"), &[Operation::ReadDom]);
        assert!(!att.is_empty());
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://example.com"),
                Operation::ReadDom
            )
            .is_allowed());
        assert_eq!(
            att.check(
                &key("https://example.com"),
                &origin("https://example.com"),
                Operation::FileWrite
            ),
            AttestationDecision::Deny(AttestationDeny::OperationNotAttested {
                process_key: key("https://example.com"),
                origin: "https://example.com".to_string(),
                operation: Operation::FileWrite,
            })
        );
    }

    #[test]
    fn wrong_process_key_denies_before_operation() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(&origin("https://example.com"), &[Operation::ReadDom]);
        let decision = att.check(
            &key("https://example.org"),
            &origin("https://example.com"),
            Operation::ReadDom,
        );
        assert_eq!(
            decision,
            AttestationDecision::Deny(AttestationDeny::ProcessKeyMismatch {
                expected: key("https://example.com"),
                actual: key("https://example.org"),
            })
        );
    }

    #[test]
    fn opaque_process_key_can_be_attested() {
        let opaque_key = SiteInstance::opaque(9, OpaqueReason::UniqueContext)
            .process_key()
            .clone();
        let att = ProcessCapabilityAttestation::new(opaque_key.clone())
            .grant(&origin("https://example.com"), &[Operation::NetworkFetch]);
        assert!(att
            .check(
                &opaque_key,
                &origin("https://example.com"),
                Operation::NetworkFetch
            )
            .is_allowed());
    }

    #[test]
    fn grant_is_scoped_to_exact_origin() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(&origin("https://example.com"), &[Operation::StorageRead]);
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://example.com:8443"),
                Operation::StorageRead
            )
            .is_denied());
        assert_eq!(
            att.check(
                &key("https://example.com"),
                &origin("https://evil.test"),
                Operation::StorageRead
            ),
            AttestationDecision::Deny(AttestationDeny::NoGrant {
                process_key: key("https://example.com"),
                origin: "https://evil.test".to_string(),
            })
        );
    }

    #[test]
    fn wildcard_grant_covers_every_origin_but_not_every_operation() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant_any(&[Operation::NetworkFetch]);
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://unrelated.test"),
                Operation::NetworkFetch
            )
            .is_allowed());
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://unrelated.test"),
                Operation::FileRead
            )
            .is_denied());
    }

    #[test]
    fn regranting_an_origin_replaces_previous_operations() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(
                &origin("https://example.com"),
                &[Operation::ReadDom, Operation::WriteDom],
            )
            .grant(&origin("https://example.com"), &[Operation::ReadDom]);
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://example.com"),
                Operation::ReadDom
            )
            .is_allowed());
        assert!(att
            .check(
                &key("https://example.com"),
                &origin("https://example.com"),
                Operation::WriteDom
            )
            .is_denied());
    }

    #[test]
    fn allowed_operations_unions_direct_and_wildcard_grants() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(
                &origin("https://example.com"),
                &[Operation::ReadDom, Operation::StorageRead],
            )
            .grant_any(&[Operation::NetworkFetch]);
        let ops = att.allowed_operations(&origin("https://example.com"));
        assert_eq!(
            ops,
            [
                Operation::NetworkFetch,
                Operation::ReadDom,
                Operation::StorageRead
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(
            att.allowed_operations(&origin("https://other.test")),
            [Operation::NetworkFetch].into_iter().collect()
        );
    }

    #[test]
    fn check_strings_parses_wire_values_and_rejects_bad_ones() {
        let att = ProcessCapabilityAttestation::new(key("https://example.com"))
            .grant(&origin("https://example.com"), &[Operation::ReadDom]);
        assert!(att
            .check_strings(
                &key("https://example.com"),
                "https://example.com",
                "read-dom"
            )
            .is_allowed());
        assert_eq!(
            att.check_strings(
                &key("https://example.com"),
                "https://example.com",
                "not-an-operation"
            ),
            AttestationDecision::Deny(AttestationDeny::UnknownOperation(
                "not-an-operation".to_string()
            ))
        );
        assert_eq!(
            att.check_strings(&key("https://example.com"), "::not a url::", "read-dom"),
            AttestationDecision::Deny(AttestationDeny::InvalidOrigin("::not a url::".to_string()))
        );
    }

    #[test]
    fn decision_helpers_and_display_are_stable() {
        let allow = AttestationDecision::Allow;
        assert!(allow.is_allowed());
        assert!(!allow.is_denied());
        assert_eq!(allow.to_string(), "attestation-allow");
        let deny =
            AttestationDecision::Deny(AttestationDeny::UnknownOperation("bogus".to_string()));
        assert!(deny.is_denied());
        assert!(deny.to_string().starts_with("attestation-deny:"));
        assert!(deny.to_string().contains("bogus"));
    }
}
