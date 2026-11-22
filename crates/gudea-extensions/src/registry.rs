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
use gudea_sync::journal::{ChangeJournal, JournalEntryView};

use crate::manifest::{Manifest, Permission};

/// Namespace for the dedicated, read-only capability token granted for sync
/// journal reads. It is disjoint from extension ids used for host access.
const SYNC_CAPABILITY_ID_BASE: u64 = 1_000_000;

/// Fixed internal origin used only for the sync-journal capability check.
/// It is never a host permission and never reaches a network.
const SYNC_JOURNAL_ORIGIN: &str = "https://sync.gudea.internal";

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
    /// The extension was not granted the `sync` permission.
    SyncCapabilityNotGranted(ExtensionId),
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
            DenyCause::SyncCapabilityNotGranted(extension) => {
                write!(f, "{} was not granted the sync capability", extension)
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

/// Why a sync-journal read was refused. Deny is the default for every failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncAccessError {
    UnknownExtension(ExtensionId),
    Disabled(ExtensionId),
    /// The `sync` permission was not granted at install time.
    MissingSyncCapability(ExtensionId),
    /// The existing capability checker refused the read.
    CapabilityDenied(DenyReason),
}

impl SyncAccessError {
    fn decision(&self, id: ExtensionId) -> Decision {
        Decision::Deny(match self {
            SyncAccessError::UnknownExtension(_) => DenyCause::UnknownExtension(id),
            SyncAccessError::Disabled(_) => DenyCause::Disabled(id),
            SyncAccessError::MissingSyncCapability(_) => DenyCause::SyncCapabilityNotGranted(id),
            SyncAccessError::CapabilityDenied(reason) => DenyCause::CapabilityDenied {
                extension: id,
                reason: reason.clone(),
            },
        })
    }
}

impl fmt::Display for SyncAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncAccessError::UnknownExtension(id) => write!(f, "unknown extension {}", id),
            SyncAccessError::Disabled(id) => write!(f, "extension {} is disabled", id),
            SyncAccessError::MissingSyncCapability(id) => {
                write!(f, "{} lacks the sync capability", id)
            }
            SyncAccessError::CapabilityDenied(reason) => write!(f, "capability denied: {}", reason),
        }
    }
}

impl std::error::Error for SyncAccessError {}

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
    /// A sync-journal read attempt, allowed or denied, with the number of
    /// non-sensitive entries returned (always zero on denial).
    SyncJournalAccess {
        decision: Decision,
        records: usize,
    },
    /// A content-script execution decision made by a `ContentScriptRunner`:
    /// whether `file` may run at `url` for this extension. Every decision,
    /// allow or deny, is appended here so execution is fully auditable.
    ContentScriptExecution {
        url: String,
        file: String,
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

    pub fn is_sync_journal_access(&self) -> bool {
        matches!(self.action, AuditAction::SyncJournalAccess { .. })
    }

    pub fn is_content_script_execution(&self) -> bool {
        matches!(self.action, AuditAction::ContentScriptExecution { .. })
    }

    pub fn decision(&self) -> Option<&Decision> {
        match &self.action {
            AuditAction::AccessCheck { decision, .. }
            | AuditAction::SyncJournalAccess { decision, .. }
            | AuditAction::ContentScriptExecution { decision, .. } => Some(decision),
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
    /// Dedicated read-only capability token for the sync journal, present only
    /// when the `sync` permission was granted.
    pub sync_capability_id: Option<u64>,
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

    pub fn grants_sync(&self) -> bool {
        self.grants(Permission::SyncCapability)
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
        // The sync grant is a separate, read-only token so that a generic
        // `storage` permission can never read the sync journal, and revoking
        // one grant cannot affect the other.
        let sync_capability_id = if permissions.contains(&Permission::SyncCapability) {
            let sync_id = SYNC_CAPABILITY_ID_BASE + id.as_u64();
            self.capabilities.grant(Capability::with_label(
                sync_id,
                OriginScope::Any,
                &[Operation::StorageRead],
                format!("extension {} sync-journal read", id),
            ));
            Some(sync_id)
        } else {
            None
        };
        self.extensions.insert(
            id,
            InstalledExtension {
                id,
                manifest,
                enabled: false,
                granted_permissions: permissions,
                capability_id: id.as_u64(),
                capability_scope: scope,
                sync_capability_id,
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
        if let Some(sync_id) = extension.sync_capability_id {
            self.capabilities.revoke(sync_id);
        }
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

    /// Checks whether `id` may execute the content-script file `file` at `url`,
    /// recording the decision as [`AuditAction::ContentScriptExecution`].
    ///
    /// Deny by default. All conditions must hold: the extension exists, is
    /// enabled, `url` parses as a tuple origin, and the extension declares a
    /// `content_scripts` entry that both names `file` and has a match pattern
    /// covering `url`. Having `host_permissions` alone is **not** enough: the
    /// grant to run content scripts comes only from `content_scripts`. This is
    /// intentionally independent of the generic capability-token checks in
    /// [`ExtensionRegistry::check_access`] — a content script's authority is
    /// its declared match patterns, exactly as with the matcher that selected
    /// it. Every call, allow or deny, is appended to the audit log.
    pub fn check_content_script_access(
        &mut self,
        id: ExtensionId,
        url: &str,
        file: &str,
    ) -> Decision {
        let decision = self.decide_content_script(id, url, file);
        self.record(
            Some(id),
            AuditAction::ContentScriptExecution {
                url: url.to_string(),
                file: file.to_string(),
                decision: decision.clone(),
            },
        );
        decision
    }

    /// Whether this extension holds the dedicated read-only sync-journal grant.
    pub fn grants_sync(&self, id: ExtensionId) -> bool {
        self.extensions
            .get(&id)
            .map(|extension| extension.sync_capability_id.is_some())
            .unwrap_or(false)
    }

    /// Reads the non-sensitive sync-journal projection for an authorized
    /// extension.
    ///
    /// Deny by default. All three must hold: the extension exists and is
    /// enabled; it was installed with the `sync` permission (which mints a
    /// dedicated read-only capability token); and the existing
    /// `CapabilityChecker` allows the `StorageRead` operation at the fixed
    /// internal sync origin. A plain `storage` permission is **not** enough.
    /// Every attempt, allowed or denied, is appended to the audit log as
    /// `AuditAction::SyncJournalAccess`. Only [`JournalEntryView`]s are
    /// returned — payload bytes and device ids are never exposed.
    pub fn read_sync_journal(
        &mut self,
        id: ExtensionId,
        journal: &ChangeJournal,
    ) -> Result<Vec<JournalEntryView>, SyncAccessError> {
        let result = self.check_sync_capability(id);
        let (records, decision) = match &result {
            Ok(()) => {
                let origin = Origin::parse(SYNC_JOURNAL_ORIGIN)
                    .expect("fixed internal sync origin must be valid");
                let token = self.extensions[&id]
                    .sync_capability_id
                    .expect("presence checked above");
                match self
                    .capabilities
                    .check(token, &origin, Operation::StorageRead)
                {
                    CheckResult::Allow => (journal.public_view(), Decision::Allow),
                    CheckResult::Deny(reason) => (
                        Vec::new(),
                        SyncAccessError::CapabilityDenied(reason.clone()).decision(id),
                    ),
                }
            }
            Err(error) => (Vec::new(), error.decision(id)),
        };
        let records_count = records.len();
        self.record(
            Some(id),
            AuditAction::SyncJournalAccess {
                decision,
                records: records_count,
            },
        );
        result.map(|()| records)
    }

    fn check_sync_capability(&self, id: ExtensionId) -> Result<(), SyncAccessError> {
        let extension = self
            .extensions
            .get(&id)
            .ok_or(SyncAccessError::UnknownExtension(id))?;
        if !extension.enabled {
            return Err(SyncAccessError::Disabled(id));
        }
        if extension.sync_capability_id.is_none() {
            return Err(SyncAccessError::MissingSyncCapability(id));
        }
        Ok(())
    }

    fn decide_content_script(&self, id: ExtensionId, url: &str, file: &str) -> Decision {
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
        // Only a declared content_scripts entry whose match pattern covers this
        // URL and whose `js` list names this exact file grants execution.
        let permitted = extension.manifest.content_scripts.iter().any(|script| {
            script.js.iter().any(|js| js == file)
                && script
                    .matches
                    .iter()
                    .any(|pattern| pattern.matches_url(url))
        });
        if !permitted {
            return Decision::Deny(DenyCause::OriginNotPermitted {
                extension: id,
                origin: origin.origin_key(),
            });
        }
        Decision::Allow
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
    use gudea_sync::journal::ManualClock;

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

    fn sample_journal() -> ChangeJournal {
        let mut journal = ChangeJournal::new("device-secret", Box::new(ManualClock::new(123)));
        journal
            .record_at("secrets", "token", b"top-secret".to_vec(), 55)
            .unwrap();
        journal
    }

    fn sync_registry() -> (ExtensionRegistry, ExtensionId) {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(",\"permissions\":[\"sync\"]"));
        (registry, id)
    }

    #[test]
    fn sync_journal_read_is_denied_by_default() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(""));
        registry.enable(id).unwrap();
        assert!(!registry.grants_sync(id));
        assert_eq!(
            registry.read_sync_journal(id, &sample_journal()),
            Err(SyncAccessError::MissingSyncCapability(id))
        );
    }

    #[test]
    fn storage_permission_alone_does_not_grant_sync_read() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(",\"permissions\":[\"storage\"]"));
        registry.enable(id).unwrap();
        assert!(registry.get(id).unwrap().grants(Permission::Storage));
        assert!(!registry.grants_sync(id));
        assert_eq!(
            registry.read_sync_journal(id, &sample_journal()),
            Err(SyncAccessError::MissingSyncCapability(id))
        );
    }

    #[test]
    fn sync_journal_read_allowed_when_permission_granted() {
        let (mut registry, id) = sync_registry();
        registry.enable(id).unwrap();
        assert!(registry.grants_sync(id));
        let view = registry.read_sync_journal(id, &sample_journal()).unwrap();
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].id, 1);
        assert_eq!(view[0].collection, "secrets");
        assert_eq!(view[0].key, "token");
        assert_eq!(view[0].timestamp, 55);
        let rendered = format!("{:?}", view);
        assert!(!rendered.contains("top-secret"));
        assert!(!rendered.contains("device-secret"));
    }

    #[test]
    fn sync_journal_read_denied_while_disabled() {
        let (mut registry, id) = sync_registry();
        assert_eq!(
            registry.read_sync_journal(id, &sample_journal()),
            Err(SyncAccessError::Disabled(id))
        );
    }

    #[test]
    fn unknown_extension_sync_read_is_denied() {
        let mut registry = ExtensionRegistry::new();
        let ghost = ExtensionId::from_u64(77);
        assert_eq!(
            registry.read_sync_journal(ghost, &sample_journal()),
            Err(SyncAccessError::UnknownExtension(ghost))
        );
    }

    #[test]
    fn uninstall_revokes_the_sync_capability_token() {
        let (mut registry, id) = sync_registry();
        let sync_id = SYNC_CAPABILITY_ID_BASE + id.as_u64();
        assert!(registry.capability_checker().get(sync_id).is_some());
        registry.uninstall(id).unwrap();
        assert!(registry.capability_checker().get(sync_id).is_none());
        assert!(registry.capability_checker().is_empty());
    }

    #[test]
    fn sync_capability_is_read_only() {
        let (registry, id) = sync_registry();
        let extension = registry.get(id).unwrap();
        let operations = extension.granted_operations();
        assert_eq!(operations.len(), 1);
        assert!(operations.contains(&Operation::StorageRead));
        assert!(!operations.contains(&Operation::StorageWrite));
    }

    #[test]
    fn audit_records_every_sync_attempt() {
        let (mut registry, id) = sync_registry();
        assert!(registry.read_sync_journal(id, &sample_journal()).is_err());
        registry.enable(id).unwrap();
        assert!(registry.read_sync_journal(id, &sample_journal()).is_ok());
        let sync_entries: Vec<&AuditEntry> = registry
            .audit_log()
            .iter()
            .filter(|entry| entry.is_sync_journal_access())
            .collect();
        assert_eq!(sync_entries.len(), 2);
        assert_eq!(
            sync_entries
                .iter()
                .map(|entry| entry.sequence)
                .collect::<Vec<_>>(),
            vec![2, 4]
        );
        assert!(sync_entries[0].decision().unwrap().is_denied());
        assert!(sync_entries[1].decision().unwrap().is_allowed());
        match &sync_entries[1].action {
            AuditAction::SyncJournalAccess { decision, records } => {
                assert_eq!(*decision, Decision::Allow);
                assert_eq!(*records, 1);
            }
            _ => panic!("expected sync journal audit action"),
        }
    }

    #[test]
    fn denied_sync_read_records_zero_entries_in_audit() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(""));
        registry.enable(id).unwrap();
        assert!(registry.read_sync_journal(id, &sample_journal()).is_err());
        let last = registry.audit_log().last().unwrap();
        assert!(last.is_sync_journal_access());
        match &last.action {
            AuditAction::SyncJournalAccess { records, .. } => assert_eq!(*records, 0),
            _ => unreachable!(),
        }
    }

    #[test]
    fn unknown_fields_cannot_grant_sync_access() {
        let manifest = manifest(",\"sync\":true,\"sync_permissions\":[\"sync\"]");
        assert!(manifest.has_unknown_field("sync"));
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest);
        registry.enable(id).unwrap();
        assert_eq!(
            registry.read_sync_journal(id, &sample_journal()),
            Err(SyncAccessError::MissingSyncCapability(id))
        );
    }

    #[test]
    fn content_script_access_requires_a_declared_matching_entry() {
        let mut registry = ExtensionRegistry::new();
        // Host permission alone is not a content-script grant.
        let host_only = registry.install(manifest(",\"host_permissions\":[\"https://a.test/*\"]"));
        registry.enable(host_only).unwrap();
        assert_eq!(
            registry.check_content_script_access(host_only, "https://a.test/x", "a.js"),
            Decision::Deny(DenyCause::OriginNotPermitted {
                extension: host_only,
                origin: "https://a.test".to_string(),
            })
        );

        // A matching content_scripts entry grants exactly its own file.
        let scripted_id = registry.install(manifest(
            ",\"content_scripts\":[{\"matches\":[\"https://a.test/*\"],\"js\":[\"a.js\"]}]",
        ));
        registry.enable(scripted_id).unwrap();
        assert_eq!(
            registry.check_content_script_access(scripted_id, "https://a.test/x", "a.js"),
            Decision::Allow
        );
        assert_eq!(
            registry.check_content_script_access(scripted_id, "https://a.test/x", "other.js"),
            Decision::Deny(DenyCause::OriginNotPermitted {
                extension: scripted_id,
                origin: "https://a.test".to_string(),
            })
        );
        assert_eq!(
            registry.check_content_script_access(scripted_id, "https://b.test/x", "a.js"),
            Decision::Deny(DenyCause::OriginNotPermitted {
                extension: scripted_id,
                origin: "https://b.test".to_string(),
            })
        );
    }

    #[test]
    fn content_script_access_denies_disabled_and_unknown_extensions() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"content_scripts\":[{\"matches\":[\"https://a.test/*\"],\"js\":[\"a.js\"]}]",
        ));
        assert_eq!(
            registry.check_content_script_access(id, "https://a.test/x", "a.js"),
            Decision::Deny(DenyCause::Disabled(id))
        );
        let ghost = ExtensionId::from_u64(99);
        assert_eq!(
            registry.check_content_script_access(ghost, "https://a.test/x", "a.js"),
            Decision::Deny(DenyCause::UnknownExtension(ghost))
        );
        registry.enable(id).unwrap();
        assert_eq!(
            registry.check_content_script_access(id, "data:text/html,hi", "a.js"),
            Decision::Deny(DenyCause::InvalidUrl("data:text/html,hi".to_string()))
        );
    }

    #[test]
    fn content_script_decisions_are_appended_to_the_audit_log() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            ",\"content_scripts\":[{\"matches\":[\"https://a.test/*\"],\"js\":[\"a.js\"]}]",
        ));
        registry.enable(id).unwrap();
        registry.check_content_script_access(id, "https://a.test/x", "a.js");
        registry.check_content_script_access(id, "https://a.test/x", "missing.js");
        let entries: Vec<_> = registry
            .audit_log()
            .iter()
            .filter(|entry| entry.is_content_script_execution())
            .collect();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].decision().unwrap().is_allowed());
        assert!(entries[1].decision().unwrap().is_denied());
        match &entries[1].action {
            AuditAction::ContentScriptExecution { url, file, .. } => {
                assert_eq!(url, "https://a.test/x");
                assert_eq!(file, "missing.js");
            }
            _ => unreachable!(),
        }
    }
}
