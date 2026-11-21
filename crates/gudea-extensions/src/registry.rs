//! Deterministic extension registry with capability-checked, deny-by-default
//! host access decisions and an in-memory audit log.
//!
//! Installing an extension derives its permission grants **only** from the
//! validated [`Manifest`], registers a `gudea_security` capability token whose
//! operations are the union of those permissions' operations, and records the
//! decision. There is deliberately **no API** for adding permissions after
//! installation: escalation is impossible through this type.
//!
//! [`ExtensionRegistry::check_access`] requires three things at once: the
//! extension exists and is enabled, the URL matches one of the manifest's host
//! patterns, and `CapabilityChecker` allows the requested operation for the
//! URL's origin. Failure of any check denies, and every outcome is audited.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use gudea_security::capability::{
    Capability, CapabilityChecker, CheckResult, DenyReason, Operation, OriginScope,
};
use gudea_security::origin::Origin;

use crate::manifest::{Manifest, Permission};

/// Stable, monotonically assigned extension id (`ext-1`, `ext-2`, …).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExtensionId(u64);

impl ExtensionId {
    /// Builds an id from its numeric part (useful for test fixtures and for
    /// referring to an id received earlier).
    pub fn from_u64(value: u64) -> Self {
        Self(value)
    }

    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ext-{}", self.0)
    }
}

/// Why an access check denied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DenyCause {
    UnknownExtension(ExtensionId),
    Disabled(ExtensionId),
    InvalidUrl(String),
    OriginNotPermitted {
        extension: ExtensionId,
        origin: String,
    },
    CapabilityDenied {
        extension: ExtensionId,
        reason: DenyReason,
    },
}

impl fmt::Display for DenyCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DenyCause::UnknownExtension(id) => write!(f, "unknown extension {}", id),
            DenyCause::Disabled(id) => write!(f, "extension {} is disabled", id),
            DenyCause::InvalidUrl(url) => write!(f, "invalid URL {:?}", url),
            DenyCause::OriginNotPermitted { extension, origin } => {
                write!(f, "{} has no host permission for {}", extension, origin)
            }
            DenyCause::CapabilityDenied { extension, reason } => {
                write!(f, "{} capability check failed: {}", extension, reason)
            }
        }
    }
}

/// Outcome of an access check. Deny is the default for every failure mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(DenyCause),
}

impl Decision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow)
    }

    pub fn is_denied(&self) -> bool {
        matches!(self, Decision::Deny(_))
    }
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Decision::Allow => f.write_str("allow"),
            Decision::Deny(cause) => write!(f, "deny ({})", cause),
        }
    }
}

/// Lifecycle errors. Access checks never fail: unknown ids simply deny.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    UnknownExtension(ExtensionId),
    AlreadyEnabled(ExtensionId),
    AlreadyDisabled(ExtensionId),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegistryError::UnknownExtension(id) => write!(f, "unknown extension {}", id),
            RegistryError::AlreadyEnabled(id) => write!(f, "extension {} is already enabled", id),
            RegistryError::AlreadyDisabled(id) => write!(f, "extension {} is already disabled", id),
        }
    }
}

impl std::error::Error for RegistryError {}

/// What an audit entry records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditAction {
    Installed {
        name: String,
        permissions: Vec<String>,
    },
    Uninstalled {
        name: String,
    },
    Enabled,
    Disabled,
    AccessCheck {
        url: String,
        operation: Operation,
        decision: Decision,
    },
}

/// One append-only audit record with a stable sequence number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    pub sequence: u64,
    pub extension: Option<ExtensionId>,
    pub action: AuditAction,
}

impl AuditEntry {
    pub fn is_access_check(&self) -> bool {
        matches!(self.action, AuditAction::AccessCheck { .. })
    }

    pub fn decision(&self) -> Option<&Decision> {
        match &self.action {
            AuditAction::AccessCheck { decision, .. } => Some(decision),
            _ => None,
        }
    }
}

/// An installed extension's derived, immutable authorization state.
#[derive(Clone, Debug)]
pub struct InstalledExtension {
    pub id: ExtensionId,
    pub manifest: Manifest,
    pub enabled: bool,
    pub granted_permissions: BTreeSet<Permission>,
    pub capability_id: u64,
    pub capability_scope: OriginScope,
}

impl InstalledExtension {
    /// The capability operations implied by the granted permissions.
    pub fn granted_operations(&self) -> BTreeSet<Operation> {
        self.granted_permissions
            .iter()
            .flat_map(|permission| permission.operations().iter().copied())
            .collect()
    }

    pub fn grants(&self, permission: Permission) -> bool {
        self.granted_permissions.contains(&permission)
    }
}

/// The extension registry. Empty registries deny every access.
#[derive(Clone, Debug, Default)]
pub struct ExtensionRegistry {
    next_number: u64,
    extensions: BTreeMap<ExtensionId, InstalledExtension>,
    capabilities: CapabilityChecker,
    audit: Vec<AuditEntry>,
}

impl ExtensionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs a validated manifest and returns its deterministic id.
    pub fn install(&mut self, manifest: Manifest) -> ExtensionId {
        self.next_number += 1;
        let id = ExtensionId(self.next_number);
        let permissions: BTreeSet<Permission> = manifest.permissions.iter().copied().collect();
        let operations: Vec<Operation> = permissions
            .iter()
            .flat_map(|permission| permission.operations().iter().copied())
            .collect();
        let scope = derive_scope(&manifest);
        let token = Capability::with_label(
            id.as_u64(),
            scope.clone(),
            &operations,
            format!("extension {} ({})", id, manifest.name),
        );
        self.capabilities.grant(token);
        self.extensions.insert(
            id,
            InstalledExtension {
                id,
                manifest,
                enabled: false,
                granted_permissions: permissions,
                capability_id: id.as_u64(),
                capability_scope: scope,
            },
        );
        let installed = &self.extensions[&id];
        self.record(
            Some(id),
            AuditAction::Installed {
                name: installed.manifest.name.clone(),
                permissions: installed
                    .granted_permissions
                    .iter()
                    .map(|permission| permission.as_str().to_string())
                    .collect(),
            },
        );
        id
    }

    /// Removes an extension, revokes its capability and returns its manifest.
    pub fn uninstall(&mut self, id: ExtensionId) -> Result<Manifest, RegistryError> {
        let extension = self
            .extensions
            .remove(&id)
            .ok_or(RegistryError::UnknownExtension(id))?;
        self.capabilities.revoke(id.as_u64());
        self.record(
            Some(id),
            AuditAction::Uninstalled {
                name: extension.manifest.name.clone(),
            },
        );
        Ok(extension.manifest)
    }

    pub fn enable(&mut self, id: ExtensionId) -> Result<(), RegistryError> {
        let extension = self
            .extensions
            .get_mut(&id)
            .ok_or(RegistryError::UnknownExtension(id))?;
        if extension.enabled {
            return Err(RegistryError::AlreadyEnabled(id));
        }
        extension.enabled = true;
        self.record(Some(id), AuditAction::Enabled);
        Ok(())
    }

    pub fn disable(&mut self, id: ExtensionId) -> Result<(), RegistryError> {
        let extension = self
            .extensions
            .get_mut(&id)
            .ok_or(RegistryError::UnknownExtension(id))?;
        if !extension.enabled {
            return Err(RegistryError::AlreadyDisabled(id));
        }
        extension.enabled = false;
        self.record(Some(id), AuditAction::Disabled);
        Ok(())
    }

    pub fn is_enabled(&self, id: ExtensionId) -> Result<bool, RegistryError> {
        self.extensions
            .get(&id)
            .map(|extension| extension.enabled)
            .ok_or(RegistryError::UnknownExtension(id))
    }

    pub fn get(&self, id: ExtensionId) -> Option<&InstalledExtension> {
        self.extensions.get(&id)
    }

    pub fn ids(&self) -> impl Iterator<Item = ExtensionId> + '_ {
        self.extensions.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.extensions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty()
    }

    pub fn capability_checker(&self) -> &CapabilityChecker {
        &self.capabilities
    }

    pub fn audit_log(&self) -> &[AuditEntry] {
        &self.audit
    }

    /// Checks host access and the granted capability for `url` and
    /// `operation`, recording the decision in the audit log.
    pub fn check_access(&mut self, id: ExtensionId, url: &str, operation: Operation) -> Decision {
        let decision = self.decide(id, url, operation);
        self.record(
            Some(id),
            AuditAction::AccessCheck {
                url: url.to_string(),
                operation,
                decision: decision.clone(),
            },
        );
        decision
    }

    fn decide(&self, id: ExtensionId, url: &str, operation: Operation) -> Decision {
        let extension = match self.extensions.get(&id) {
            Some(extension) => extension,
            None => return Decision::Deny(DenyCause::UnknownExtension(id)),
        };
        if !extension.enabled {
            return Decision::Deny(DenyCause::Disabled(id));
        }
        let origin = match Origin::parse(url) {
            Ok(origin) => origin,
            Err(_) => return Decision::Deny(DenyCause::InvalidUrl(url.to_string())),
        };
        if !extension
            .manifest
            .host_access_patterns()
            .iter()
            .any(|pattern| pattern.matches_url(url))
        {
            return Decision::Deny(DenyCause::OriginNotPermitted {
                extension: id,
                origin: origin.origin_key(),
            });
        }
        match self
            .capabilities
            .check(extension.capability_id, &origin, operation)
        {
            CheckResult::Allow => Decision::Allow,
            CheckResult::Deny(reason) => Decision::Deny(DenyCause::CapabilityDenied {
                extension: id,
                reason,
            }),
        }
    }

    fn record(&mut self, extension: Option<ExtensionId>, action: AuditAction) {
        let sequence = self.audit.len() as u64 + 1;
        self.audit.push(AuditEntry {
            sequence,
            extension,
            action,
        });
    }
}

/// Derives the most precise single `OriginScope` the host patterns allow.
///
/// When patterns span multiple origins the scope falls back to `Any`, but the
/// per-URL host-pattern check in `decide` still gates every decision, so this
/// never broadens effective access.
fn derive_scope(manifest: &Manifest) -> OriginScope {
    let patterns = manifest.host_access_patterns();
    if patterns.is_empty() {
        return OriginScope::Any;
    }
    if patterns
        .iter()
        .any(|pattern| pattern.exact_origin().is_none() && pattern.site_scope().is_none())
    {
        return OriginScope::Any;
    }
    if patterns.len() == 1 {
        if let Some(origin) = patterns[0].exact_origin() {
            return OriginScope::Exact(origin);
        }
        if let Some((scheme, registrable_domain)) = patterns[0].site_scope() {
            return OriginScope::Site {
                scheme,
                registrable_domain,
            };
        }
    }
    OriginScope::Any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::ManifestError;

    fn manifest(tail: &str) -> Manifest {
        let text = format!(
            "{{\"manifest_version\":2,\"name\":\"Demo\",\"version\":\"1.0.0\",\"description\":\"d\"{}}}",
            tail
        );
        Manifest::parse(&text).unwrap()
    }

    #[test]
    fn installs_with_deterministic_ids_and_disabled_by_default() {
        let mut registry = ExtensionRegistry::new();
        assert!(registry.is_empty());
        let first = registry.install(manifest(""));
        let second = registry.install(manifest(""));
        assert_eq!(first.as_u64(), 1);
        assert_eq!(second.as_u64(), 2);
        assert_eq!(first.to_string(), "ext-1");
        assert_eq!(registry.ids().collect::<Vec<_>>(), vec![first, second]);
        assert_eq!(registry.is_enabled(first), Ok(false));
    }

    #[test]
    fn enable_disable_lifecycle() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(""));
        assert_eq!(registry.enable(id), Ok(()));
        assert_eq!(registry.is_enabled(id), Ok(true));
        assert_eq!(registry.disable(id), Ok(()));
        assert_eq!(registry.is_enabled(id), Ok(false));
        assert_eq!(registry.enable(id), Ok(()));
    }

    #[test]
    fn duplicate_lifecycle_transitions_are_errors() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(""));
        assert_eq!(registry.enable(id), Ok(()));
        assert_eq!(registry.enable(id), Err(RegistryError::AlreadyEnabled(id)));
        assert_eq!(registry.disable(id), Ok(()));
        assert_eq!(
            registry.disable(id),
            Err(RegistryError::AlreadyDisabled(id))
        );
    }

    #[test]
    fn unknown_extension_operations_are_errors_but_access_denies() {
        let mut registry = ExtensionRegistry::new();
        let ghost = ExtensionId::from_u64(99);
        assert_eq!(
            registry.enable(ghost),
            Err(RegistryError::UnknownExtension(ghost))
        );
        assert_eq!(
            registry.disable(ghost),
            Err(RegistryError::UnknownExtension(ghost))
        );
        assert_eq!(
            registry.uninstall(ghost),
            Err(RegistryError::UnknownExtension(ghost))
        );
        assert_eq!(
            registry.is_enabled(ghost),
            Err(RegistryError::UnknownExtension(ghost))
        );
        let decision = registry.check_access(ghost, "https://a.test/", Operation::ReadDom);
        assert_eq!(decision, Decision::Deny(DenyCause::UnknownExtension(ghost)));
    }

    #[test]
    fn uninstall_revokes_capability_and_returns_manifest() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(",\"permissions\":[\"storage\"]"));
        registry.enable(id).unwrap();
        let returned = registry.uninstall(id).unwrap();
        assert_eq!(returned.name, "Demo");
        assert!(registry.get(id).is_none());
        assert!(registry.capability_checker().is_empty());
    }

    #[test]
    fn grants_are_derived_only_from_validated_permissions() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"storage\",\"clipboardRead\"],\"host_permissions\":[\"https://a.test/*\"]",
        ));
        let extension = registry.get(id).unwrap();
        assert_eq!(
            extension
                .granted_permissions
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            vec![Permission::ClipboardRead, Permission::Storage]
        );
        assert!(extension.grants(Permission::Storage));
        assert!(!extension.grants(Permission::Downloads));
        assert_eq!(
            extension.capability_scope,
            OriginScope::Exact(Origin::parse("https://a.test").unwrap())
        );
        assert_eq!(extension.granted_operations().len(), 3);
        assert_eq!(registry.capability_checker().len(), 1);
    }

    #[test]
    fn exact_host_and_granted_operation_are_allowed() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"storage\"],\"host_permissions\":[\"https://a.test/*\"]",
        ));
        registry.enable(id).unwrap();
        assert_eq!(
            registry.check_access(id, "https://a.test/page?q=1", Operation::StorageWrite),
            Decision::Allow
        );
    }

    #[test]
    fn permission_escalation_is_rejected() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"storage\"],\"host_permissions\":[\"https://a.test/*\"]",
        ));
        registry.enable(id).unwrap();
        let decision = registry.check_access(id, "https://a.test/", Operation::FileWrite);
        assert_eq!(
            decision,
            Decision::Deny(DenyCause::CapabilityDenied {
                extension: id,
                reason: DenyReason::OperationNotGranted {
                    token: id.as_u64(),
                    operation: Operation::FileWrite,
                },
            })
        );
    }

    #[test]
    fn unknown_fields_cannot_grant_extra_authority() {
        let manifest = manifest(
            ",\"permissions\":[\"storage\"],\"host_permissions\":[\"https://a.test/*\"],\
             \"extra_permissions\":[\"downloads\"],\"admin\":true",
        );
        assert!(manifest.has_unknown_field("extra_permissions"));
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest);
        registry.enable(id).unwrap();
        assert!(registry
            .check_access(id, "https://a.test/", Operation::FileWrite)
            .is_denied());
        assert!(registry
            .check_access(id, "https://a.test/", Operation::StorageRead)
            .is_allowed());
    }

    #[test]
    fn disabled_and_unknown_origins_are_denied() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"tabs\"],\"host_permissions\":[\"https://a.test/*\"]",
        ));
        assert_eq!(
            registry.check_access(id, "https://a.test/", Operation::ReadDom),
            Decision::Deny(DenyCause::Disabled(id))
        );
        registry.enable(id).unwrap();
        assert_eq!(
            registry.check_access(id, "https://evil.test/", Operation::ReadDom),
            Decision::Deny(DenyCause::OriginNotPermitted {
                extension: id,
                origin: "https://evil.test".to_string(),
            })
        );
        assert_eq!(
            registry.check_access(id, "data:text/html,hi", Operation::ReadDom),
            Decision::Deny(DenyCause::InvalidUrl("data:text/html,hi".to_string()))
        );
    }

    #[test]
    fn subdomain_patterns_use_site_scope_and_match_subdomains() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"tabs\"],\"host_permissions\":[\"https://*.example.com/*\"]",
        ));
        assert_eq!(
            registry.get(id).unwrap().capability_scope,
            OriginScope::Site {
                scheme: "https".to_string(),
                registrable_domain: "example.com".to_string(),
            }
        );
        registry.enable(id).unwrap();
        assert!(registry
            .check_access(id, "https://news.example.com/x", Operation::ReadDom)
            .is_allowed());
        assert!(registry
            .check_access(id, "https://other.test/", Operation::ReadDom)
            .is_denied());
    }

    #[test]
    fn all_urls_patterns_are_gated_by_operation_grants() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"permissions\":[\"webRequest\"],\"host_permissions\":[\"<all_urls>\"]",
        ));
        assert_eq!(registry.get(id).unwrap().capability_scope, OriginScope::Any);
        registry.enable(id).unwrap();
        assert!(registry
            .check_access(id, "https://anything.test/", Operation::NetworkFetch)
            .is_allowed());
        assert!(registry
            .check_access(id, "https://anything.test/", Operation::FileRead)
            .is_denied());
    }

    #[test]
    fn audit_log_records_install_lifecycle_and_every_decision() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(",\"permissions\":[\"storage\"]"));
        registry.enable(id).unwrap();
        assert_eq!(
            registry.check_access(id, "https://x.test/", Operation::StorageRead),
            Decision::Deny(DenyCause::OriginNotPermitted {
                extension: id,
                origin: "https://x.test".to_string(),
            })
        );
        let audit = registry.audit_log();
        assert_eq!(audit.len(), 3);
        assert_eq!(
            audit.iter().map(|e| e.sequence).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(matches!(audit[0].action, AuditAction::Installed { .. }));
        assert_eq!(audit[1].action, AuditAction::Enabled);
        assert!(audit[2].is_access_check());
        assert!(audit[2].decision().unwrap().is_denied());
    }

    #[test]
    fn manifest_parse_errors_are_not_installed() {
        let bad = Manifest::parse("{\"manifest_version\":2,\"name\":\"X\"}");
        assert!(matches!(bad, Err(ManifestError { .. })));
        let registry = ExtensionRegistry::new();
        assert!(registry.is_empty());
    }
}
