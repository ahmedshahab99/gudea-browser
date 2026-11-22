//! Capability probes as **static data**, plus a deny-by-default gate.
//!
//! A [`CapabilityProbe`] records which OS facility *would* back a feature and
//! whether that facility is known to exist or normally needs consent. These
//! are table entries: this module never opens the clipboard, reads a keychain,
//! lists font directories, or asks the OS for permission.
//!
//! [`CapabilityGate`] is the deny-by-default policy layer. An empty gate
//! denies every capability, and a capability with no known API or with
//! consent required stays denied even after being explicitly allowed in the
//! policy set.

use std::collections::BTreeSet;
use std::fmt;

use crate::platform::Platform;

/// OS-backed facilities GUDEA may ask for in a future integration layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SystemCapability {
    /// Read/write the system clipboard.
    Clipboard,
    /// Store/retrieve secrets in an OS credential store.
    Keychain,
    /// Discover installed font directories.
    FontDirectories,
}

impl SystemCapability {
    /// All capabilities in a stable order.
    pub const ALL: [SystemCapability; 3] = [
        SystemCapability::Clipboard,
        SystemCapability::Keychain,
        SystemCapability::FontDirectories,
    ];

    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Keychain => "keychain",
            Self::FontDirectories => "font-directories",
        }
    }
}

impl fmt::Display for SystemCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Static knowledge about an OS facility — not a runtime check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CapabilityAvailability {
    /// The OS has a known API for this facility.
    KnownApi,
    /// The OS has a known API, but access normally needs user consent or an
    /// entitlement. The gate denies this by default even when allowlisted.
    ConsentRequired,
    /// This crate has no static entry for the facility on this OS.
    NoKnownApi,
}

impl CapabilityAvailability {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KnownApi => "known-api",
            Self::ConsentRequired => "consent-required",
            Self::NoKnownApi => "no-known-api",
        }
    }
}

/// One static probe entry: a fact about an OS facility, never an OS call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CapabilityProbe {
    capability: SystemCapability,
    platform: Platform,
    availability: CapabilityAvailability,
    api_hint: &'static str,
    detail: &'static str,
}

impl CapabilityProbe {
    /// Builds a probe entry from explicit data. Used for tests and for
    /// extending the static table; it still performs no I/O.
    pub fn new(
        capability: SystemCapability,
        platform: Platform,
        availability: CapabilityAvailability,
        api_hint: &'static str,
        detail: &'static str,
    ) -> Self {
        Self {
            capability,
            platform,
            availability,
            api_hint,
            detail,
        }
    }

    /// The facility this entry describes.
    pub fn capability(&self) -> SystemCapability {
        self.capability
    }

    /// The OS this entry applies to.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Known-API / consent / no-API classification.
    pub fn availability(&self) -> CapabilityAvailability {
        self.availability
    }

    /// Name of the OS facility that a future integration layer would use.
    pub fn api_hint(&self) -> &'static str {
        self.api_hint
    }

    /// Human-readable explanation of the static entry.
    pub fn detail(&self) -> &'static str {
        self.detail
    }
}

/// Static probe table for one platform, indexed by capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityProbeSet {
    platform: Platform,
    probes: [CapabilityProbe; 3],
}

impl CapabilityProbeSet {
    /// Returns the static probe entries for `platform`.
    pub fn for_platform(platform: Platform) -> Self {
        Self::with_probes(
            platform,
            [
                clipboard_probe(platform),
                keychain_probe(platform),
                font_probe(platform),
            ],
        )
    }

    /// Builds a table from explicit entries. Useful for tests and for
    /// callers extending the static data; it still performs no OS calls.
    /// Entries should be ordered like [`SystemCapability::ALL`].
    pub fn with_probes(platform: Platform, probes: [CapabilityProbe; 3]) -> Self {
        Self { platform, probes }
    }

    /// The platform this table was built for.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Probe entry for a capability (always present, possibly `NoKnownApi`).
    pub fn get(&self, capability: SystemCapability) -> &CapabilityProbe {
        &self.probes[capability as usize]
    }

    /// Iterates entries in [`SystemCapability::ALL`] order.
    pub fn iter(&self) -> impl Iterator<Item = &CapabilityProbe> {
        self.probes.iter()
    }

    /// Capabilities whose static entry is exactly [`CapabilityAvailability::KnownApi`].
    pub fn known_api_capabilities(&self) -> Vec<SystemCapability> {
        self.probes
            .iter()
            .filter(|p| p.availability() == CapabilityAvailability::KnownApi)
            .map(|p| p.capability())
            .collect()
    }
}

fn clipboard_probe(platform: Platform) -> CapabilityProbe {
    match platform {
        Platform::Windows => CapabilityProbe::new(
            SystemCapability::Clipboard,
            platform,
            CapabilityAvailability::KnownApi,
            "Win32 clipboard API (user32/ole32)",
            "Static entry only: no clipboard handle is opened by this crate.",
        ),
        Platform::Linux => CapabilityProbe::new(
            SystemCapability::Clipboard,
            platform,
            CapabilityAvailability::ConsentRequired,
            "X11 selection / Wayland data device",
            "Compositor-mediated; availability and consent are runtime facts.",
        ),
        Platform::MacOS => CapabilityProbe::new(
            SystemCapability::Clipboard,
            platform,
            CapabilityAvailability::KnownApi,
            "AppKit NSPasteboard",
            "Static entry only: no pasteboard is read or written here.",
        ),
    }
}

fn keychain_probe(platform: Platform) -> CapabilityProbe {
    match platform {
        Platform::Windows => CapabilityProbe::new(
            SystemCapability::Keychain,
            platform,
            CapabilityAvailability::ConsentRequired,
            "Windows Credential Manager / DPAPI",
            "Static entry only: no credential store is accessed here.",
        ),
        Platform::Linux => CapabilityProbe::new(
            SystemCapability::Keychain,
            platform,
            CapabilityAvailability::ConsentRequired,
            "freedesktop Secret Service (libsecret)",
            "Requires a running service and user consent at runtime.",
        ),
        Platform::MacOS => CapabilityProbe::new(
            SystemCapability::Keychain,
            platform,
            CapabilityAvailability::ConsentRequired,
            "Security.framework Keychain",
            "Access normally requires entitlements/user consent in a real app.",
        ),
    }
}

fn font_probe(platform: Platform) -> CapabilityProbe {
    match platform {
        Platform::Windows => CapabilityProbe::new(
            SystemCapability::FontDirectories,
            platform,
            CapabilityAvailability::KnownApi,
            "%WINDIR%\\Fonts (path hint)",
            "Path hint is data; this crate never enumerates the directory.",
        ),
        Platform::Linux => CapabilityProbe::new(
            SystemCapability::FontDirectories,
            platform,
            CapabilityAvailability::KnownApi,
            "/usr/share/fonts, ~/.local/share/fonts (path hints)",
            "Path hints are data; this crate never enumerates directories.",
        ),
        Platform::MacOS => CapabilityProbe::new(
            SystemCapability::FontDirectories,
            platform,
            CapabilityAvailability::KnownApi,
            "/System/Library/Fonts, ~/Library/Fonts (path hints)",
            "Path hints are data; this crate never enumerates directories.",
        ),
    }
}

/// Why a capability check denied access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapabilityDeny {
    /// Not in the explicit allowlist. This is the default for every
    /// capability, including ones with a known OS API.
    NotAllowlisted(SystemCapability),
    /// Allowlisted, but the static table has no known API on this OS.
    NoKnownApi {
        /// Requested facility.
        capability: SystemCapability,
        /// Platform whose table was consulted.
        platform: Platform,
    },
    /// Allowlisted, but the OS facility normally needs consent/entitlement.
    ConsentRequired {
        /// Requested facility.
        capability: SystemCapability,
        /// Platform whose table was consulted.
        platform: Platform,
    },
}

impl fmt::Display for CapabilityDeny {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowlisted(cap) => write!(f, "{} is not allowlisted", cap),
            Self::NoKnownApi {
                capability,
                platform,
            } => {
                write!(f, "{} has no known API on {}", capability, platform)
            }
            Self::ConsentRequired {
                capability,
                platform,
            } => {
                write!(f, "{} requires consent on {}", capability, platform)
            }
        }
    }
}

/// Outcome of a capability gate check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapabilityDecision {
    /// The policy allows this capability. This is *not* a claim that an OS
    /// operation would succeed, and no operation is performed.
    Allow,
    /// Denied, with a typed reason.
    Deny(CapabilityDeny),
}

impl CapabilityDecision {
    /// Whether the decision allows the capability.
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }

    /// Whether the decision denies the capability.
    pub fn is_denied(self) -> bool {
        matches!(self, Self::Deny(_))
    }
}

/// A deny-by-default capability gate over the static probe table.
///
/// An empty gate denies every capability, even ones with a known OS API.
/// Adding a capability to the allowlist is necessary but not sufficient: a
/// static `ConsentRequired` or `NoKnownApi` entry still denies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityGate {
    platform: Platform,
    allowed: BTreeSet<SystemCapability>,
    probes: CapabilityProbeSet,
}

impl CapabilityGate {
    /// Creates a gate that allows nothing on `platform`.
    pub fn deny_all(platform: Platform) -> Self {
        Self::with_probe_set(platform, CapabilityProbeSet::for_platform(platform))
    }

    /// Creates an empty gate over a caller-supplied probe table.
    pub fn with_probe_set(platform: Platform, probes: CapabilityProbeSet) -> Self {
        Self {
            platform,
            allowed: BTreeSet::new(),
            probes,
        }
    }

    /// The platform whose static probe table is consulted.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Adds one capability to the allowlist.
    pub fn allow(&mut self, capability: SystemCapability) -> &mut Self {
        self.allowed.insert(capability);
        self
    }

    /// Adds several capabilities to the allowlist.
    pub fn allow_many(&mut self, capabilities: &[SystemCapability]) -> &mut Self {
        for capability in capabilities {
            self.allowed.insert(*capability);
        }
        self
    }

    /// Removes a capability from the allowlist.
    pub fn deny(&mut self, capability: SystemCapability) -> &mut Self {
        self.allowed.remove(&capability);
        self
    }

    /// Whether the capability is in the allowlist (ignoring probe status).
    pub fn is_allowlisted(&self, capability: SystemCapability) -> bool {
        self.allowed.contains(&capability)
    }

    /// Allowlisted capabilities in stable order.
    pub fn allowlist(&self) -> impl Iterator<Item = SystemCapability> + '_ {
        self.allowed.iter().copied()
    }

    /// Static entries used by this gate.
    pub fn probes(&self) -> &CapabilityProbeSet {
        &self.probes
    }

    /// Deny-by-default check: allowlist first, then static availability.
    pub fn check(&self, capability: SystemCapability) -> CapabilityDecision {
        if !self.is_allowlisted(capability) {
            return CapabilityDecision::Deny(CapabilityDeny::NotAllowlisted(capability));
        }
        match self.probes.get(capability).availability() {
            CapabilityAvailability::KnownApi => CapabilityDecision::Allow,
            CapabilityAvailability::ConsentRequired => {
                CapabilityDecision::Deny(CapabilityDeny::ConsentRequired {
                    capability,
                    platform: self.platform,
                })
            }
            CapabilityAvailability::NoKnownApi => {
                CapabilityDecision::Deny(CapabilityDeny::NoKnownApi {
                    capability,
                    platform: self.platform,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_names_are_stable() {
        assert_eq!(SystemCapability::Clipboard.as_str(), "clipboard");
        assert_eq!(SystemCapability::Keychain.as_str(), "keychain");
        assert_eq!(
            SystemCapability::FontDirectories.as_str(),
            "font-directories"
        );
        assert_eq!(SystemCapability::ALL.len(), 3);
    }

    #[test]
    fn probe_table_has_one_entry_per_capability() {
        for platform in Platform::ALL {
            let table = CapabilityProbeSet::for_platform(platform);
            assert_eq!(table.platform(), platform);
            assert_eq!(table.iter().count(), 3);
            for cap in SystemCapability::ALL {
                assert_eq!(table.get(cap).capability(), cap);
                assert_eq!(table.get(cap).platform(), platform);
            }
        }
    }

    #[test]
    fn probe_table_order_matches_capability_order() {
        let table = CapabilityProbeSet::for_platform(Platform::Linux);
        let order: Vec<_> = table.iter().map(|p| p.capability()).collect();
        assert_eq!(order, SystemCapability::ALL.to_vec());
    }

    #[test]
    fn clipboard_probe_differs_by_platform() {
        assert_eq!(
            CapabilityProbeSet::for_platform(Platform::Windows)
                .get(SystemCapability::Clipboard)
                .availability(),
            CapabilityAvailability::KnownApi
        );
        assert_eq!(
            CapabilityProbeSet::for_platform(Platform::Linux)
                .get(SystemCapability::Clipboard)
                .availability(),
            CapabilityAvailability::ConsentRequired
        );
        assert_eq!(
            CapabilityProbeSet::for_platform(Platform::MacOS)
                .get(SystemCapability::Clipboard)
                .availability(),
            CapabilityAvailability::KnownApi
        );
    }

    #[test]
    fn keychain_always_needs_consent_in_static_table() {
        for platform in Platform::ALL {
            assert_eq!(
                CapabilityProbeSet::for_platform(platform)
                    .get(SystemCapability::Keychain)
                    .availability(),
                CapabilityAvailability::ConsentRequired
            );
        }
    }

    #[test]
    fn font_directories_are_known_api_everywhere() {
        for platform in Platform::ALL {
            let table = CapabilityProbeSet::for_platform(platform);
            let probe = table.get(SystemCapability::FontDirectories);
            assert_eq!(probe.availability(), CapabilityAvailability::KnownApi);
            assert!(probe.api_hint().contains("fonts") || probe.api_hint().contains("Fonts"));
        }
    }

    #[test]
    fn known_api_capabilities_are_filtered() {
        let table = CapabilityProbeSet::for_platform(Platform::Windows);
        assert_eq!(
            table.known_api_capabilities(),
            vec![
                SystemCapability::Clipboard,
                SystemCapability::FontDirectories
            ]
        );
    }

    #[test]
    fn availability_names_are_stable() {
        assert_eq!(CapabilityAvailability::KnownApi.as_str(), "known-api");
        assert_eq!(
            CapabilityAvailability::ConsentRequired.as_str(),
            "consent-required"
        );
        assert_eq!(CapabilityAvailability::NoKnownApi.as_str(), "no-known-api");
    }

    #[test]
    fn empty_gate_denies_every_capability() {
        for platform in Platform::ALL {
            let gate = CapabilityGate::deny_all(platform);
            for cap in SystemCapability::ALL {
                assert_eq!(
                    gate.check(cap),
                    CapabilityDecision::Deny(CapabilityDeny::NotAllowlisted(cap))
                );
            }
        }
    }

    #[test]
    fn allowlisted_known_api_is_allowed() {
        let mut gate = CapabilityGate::deny_all(Platform::Windows);
        gate.allow(SystemCapability::Clipboard);
        assert!(gate.is_allowlisted(SystemCapability::Clipboard));
        assert_eq!(
            gate.check(SystemCapability::Clipboard),
            CapabilityDecision::Allow
        );
        assert!(gate.check(SystemCapability::Clipboard).is_allowed());
    }

    #[test]
    fn allowlisted_keychain_still_denied_for_consent() {
        let mut gate = CapabilityGate::deny_all(Platform::MacOS);
        gate.allow(SystemCapability::Keychain);
        assert_eq!(
            gate.check(SystemCapability::Keychain),
            CapabilityDecision::Deny(CapabilityDeny::ConsentRequired {
                capability: SystemCapability::Keychain,
                platform: Platform::MacOS,
            })
        );
    }

    #[test]
    fn allowlisted_no_known_api_is_denied() {
        let platform = Platform::Linux;
        let base = CapabilityProbeSet::for_platform(platform);
        let custom = CapabilityProbeSet::with_probes(
            platform,
            [
                *base.get(SystemCapability::Clipboard),
                CapabilityProbe::new(
                    SystemCapability::Keychain,
                    platform,
                    CapabilityAvailability::NoKnownApi,
                    "none",
                    "test-only entry",
                ),
                *base.get(SystemCapability::FontDirectories),
            ],
        );
        let mut gate = CapabilityGate::with_probe_set(platform, custom);
        gate.allow(SystemCapability::Keychain);
        assert_eq!(
            gate.check(SystemCapability::Keychain),
            CapabilityDecision::Deny(CapabilityDeny::NoKnownApi {
                capability: SystemCapability::Keychain,
                platform,
            })
        );
    }

    #[test]
    fn allow_many_and_deny_mutate_the_allowlist() {
        let mut gate = CapabilityGate::deny_all(Platform::Linux);
        gate.allow_many(&[
            SystemCapability::FontDirectories,
            SystemCapability::Clipboard,
        ]);
        let listed: Vec<_> = gate.allowlist().collect();
        assert_eq!(
            listed,
            vec![
                SystemCapability::Clipboard,
                SystemCapability::FontDirectories
            ]
        );
        gate.deny(SystemCapability::Clipboard);
        assert!(!gate.is_allowlisted(SystemCapability::Clipboard));
        assert_eq!(
            gate.check(SystemCapability::Clipboard),
            CapabilityDecision::Deny(CapabilityDeny::NotAllowlisted(SystemCapability::Clipboard))
        );
    }

    #[test]
    fn gate_uses_its_platforms_probe_table() {
        let mut gate = CapabilityGate::deny_all(Platform::Linux);
        gate.allow(SystemCapability::Clipboard);
        assert!(gate.check(SystemCapability::Clipboard).is_denied());
        assert_eq!(gate.probes().platform(), Platform::Linux);
        assert_eq!(gate.platform(), Platform::Linux);
    }

    #[test]
    fn deny_reasons_have_readable_display() {
        assert_eq!(
            CapabilityDeny::NotAllowlisted(SystemCapability::Keychain).to_string(),
            "keychain is not allowlisted"
        );
        assert!(CapabilityDeny::ConsentRequired {
            capability: SystemCapability::Keychain,
            platform: Platform::Linux,
        }
        .to_string()
        .contains("consent"));
        assert!(CapabilityDeny::NoKnownApi {
            capability: SystemCapability::Clipboard,
            platform: Platform::Linux,
        }
        .to_string()
        .contains("no known API"));
    }
}
