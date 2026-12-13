//! Per-OS sandbox **plans** as data. Nothing in this module applies a
//! primitive, creates a process, or changes the current process's privileges.
//!
//! The primitives listed here are *intended* building blocks: Windows Job
//! Objects and AppContainer, Linux namespaces and seccomp, and a macOS
//! sandbox profile. [`SandboxPlan::enforcement`] is always
//! [`EnforcementStatus::PlannedNotApplied`], and
//! [`SandboxPlan::is_enforced`] is always `false`. Serialized plans carry the
//! same marker so a downstream consumer cannot mistake a plan for a applied
//! sandbox.
//!
//! ## Phase 1a note (ADR 0006)
//!
//! The enforcement seam in [`crate::sandbox`] — a requested
//! [`crate::sandbox::EnforcementMode`], fail-closed gates, an
//! [`crate::sandbox::AppliedEnforcement`] proof value and the
//! [`crate::sandbox::EnforcementBackend`] trait — does **not** change anything
//! in this module. No plan is applied, [`EnforcementStatus`] still has exactly
//! one variant ([`EnforcementStatus::PlannedNotApplied`]), and
//! [`SandboxPlan::is_enforced`] still returns `false`. The seam exists so a
//! future audited backend (ADR 0006 Phase 1b) has a place to plug in; until
//! that backend exists and is tested, a plan remains a description and nothing
//! more.

use std::fmt;

use crate::platform::Platform;

/// Honest status marker attached to every generated plan.
///
/// Phase 1a of ADR 0006 added the enforcement seam in [`crate::sandbox`] but
/// not an implementation, so this marker keeps its single value: no plan is
/// applied by this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnforcementStatus {
    /// The plan describes primitives but no OS enforcement is performed.
    PlannedNotApplied,
}

impl EnforcementStatus {
    /// Stable lowercase token used in serialized plans.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlannedNotApplied => "planned-not-applied",
        }
    }
}

/// A Linux namespace kind named in a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NamespaceKind {
    /// PID namespace.
    Pid,
    /// Mount namespace.
    Mount,
    /// Network namespace.
    Network,
    /// IPC namespace.
    Ipc,
    /// UTS namespace.
    Uts,
    /// User namespace.
    User,
    /// Cgroup namespace.
    Cgroup,
}

impl NamespaceKind {
    /// Stable lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pid => "pid",
            Self::Mount => "mount",
            Self::Network => "network",
            Self::Ipc => "ipc",
            Self::Uts => "uts",
            Self::User => "user",
            Self::Cgroup => "cgroup",
        }
    }
}

/// seccomp mode named in a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeccompMode {
    /// An allow-list of syscalls would be installed by a future layer.
    AllowList,
}

impl SeccompMode {
    /// Stable lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowList => "allow-list",
        }
    }
}

/// Kind of macOS sandbox profile named in a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacSandboxProfile {
    /// Profile that would deny network access.
    NoInternet,
    /// Profile that would deny most OS interactions.
    PureCompute,
    /// Caller-supplied profile.
    Custom,
}

impl MacSandboxProfile {
    /// Stable lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoInternet => "no-internet",
            Self::PureCompute => "pure-compute",
            Self::Custom => "custom",
        }
    }
}

/// One intended OS primitive. This is a description, not a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SandboxPrimitive {
    /// Intended Windows Job Object usage.
    WindowsJobObject {
        /// Explanation of the intended primitive.
        detail: &'static str,
    },
    /// Intended Windows AppContainer usage.
    WindowsAppContainer {
        /// Explanation of the intended primitive.
        detail: &'static str,
    },
    /// Intended Linux namespace usage.
    LinuxNamespace {
        /// Which namespace.
        kind: NamespaceKind,
        /// Explanation of the intended primitive.
        detail: &'static str,
    },
    /// Intended Linux seccomp usage.
    LinuxSeccomp {
        /// Which mode.
        mode: SeccompMode,
        /// Explanation of the intended primitive.
        detail: &'static str,
    },
    /// Intended macOS sandbox profile usage.
    MacOsSandboxProfile {
        /// Which profile.
        profile: MacSandboxProfile,
        /// Explanation of the intended primitive.
        detail: &'static str,
    },
}

impl SandboxPrimitive {
    /// Stable kind token used in serialized plans.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::WindowsJobObject { .. } => "windows-job-object",
            Self::WindowsAppContainer { .. } => "windows-app-container",
            Self::LinuxNamespace { .. } => "linux-namespace",
            Self::LinuxSeccomp { .. } => "linux-seccomp",
            Self::MacOsSandboxProfile { .. } => "macos-sandbox-profile",
        }
    }

    /// Explanation attached to this primitive.
    pub fn detail(&self) -> &'static str {
        match self {
            Self::WindowsJobObject { detail }
            | Self::WindowsAppContainer { detail }
            | Self::LinuxNamespace { detail, .. }
            | Self::LinuxSeccomp { detail, .. }
            | Self::MacOsSandboxProfile { detail, .. } => detail,
        }
    }
}

impl fmt::Display for SandboxPrimitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WindowsJobObject { .. } | Self::WindowsAppContainer { .. } => {
                write!(f, "{}: {}", self.kind(), self.detail())
            }
            Self::LinuxNamespace { kind, .. } => {
                write!(f, "{}/{}: {}", self.kind(), kind.as_str(), self.detail())
            }
            Self::LinuxSeccomp { mode, .. } => {
                write!(f, "{}/{}: {}", self.kind(), mode.as_str(), self.detail())
            }
            Self::MacOsSandboxProfile { profile, .. } => {
                write!(f, "{}/{}: {}", self.kind(), profile.as_str(), self.detail())
            }
        }
    }
}

/// An ordered, serializable description of intended OS isolation primitives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxPlan {
    platform: Platform,
    primitives: Vec<SandboxPrimitive>,
}

impl SandboxPlan {
    /// Builds the static plan for `platform`.
    ///
    /// The returned plan is descriptive data. No primitive is applied and no
    /// syscall, process creation, or privilege change occurs.
    pub fn for_platform(platform: Platform) -> Self {
        let primitives = match platform {
            Platform::Windows => vec![
                SandboxPrimitive::WindowsJobObject {
                    detail: "Intended: bind CPU/memory limits and process-tree lifetime to a Job Object.",
                },
                SandboxPrimitive::WindowsAppContainer {
                    detail: "Intended: restrict filesystem and network capabilities with an AppContainer.",
                },
            ],
            Platform::Linux => vec![
                SandboxPrimitive::LinuxNamespace {
                    kind: NamespaceKind::Pid,
                    detail: "Intended: isolate the process tree with a PID namespace.",
                },
                SandboxPrimitive::LinuxNamespace {
                    kind: NamespaceKind::Mount,
                    detail: "Intended: isolate mounts with a mount namespace.",
                },
                SandboxPrimitive::LinuxNamespace {
                    kind: NamespaceKind::Network,
                    detail: "Intended: isolate network interfaces with a network namespace.",
                },
                SandboxPrimitive::LinuxNamespace {
                    kind: NamespaceKind::Ipc,
                    detail: "Intended: isolate IPC with an IPC namespace.",
                },
                SandboxPrimitive::LinuxNamespace {
                    kind: NamespaceKind::User,
                    detail: "Intended: map unprivileged IDs with a user namespace.",
                },
                SandboxPrimitive::LinuxSeccomp {
                    mode: SeccompMode::AllowList,
                    detail: "Intended: filter syscalls with a seccomp allow-list.",
                },
            ],
            Platform::MacOS => vec![SandboxPrimitive::MacOsSandboxProfile {
                profile: MacSandboxProfile::NoInternet,
                detail: "Intended: apply a seatbelt-style sandbox profile denying network access.",
            }],
        };
        Self {
            platform,
            primitives,
        }
    }

    /// Builds a plan from explicit primitives (still data only).
    pub fn new(platform: Platform, primitives: Vec<SandboxPrimitive>) -> Self {
        Self {
            platform,
            primitives,
        }
    }

    /// Target OS of this plan.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Intended primitives, in a stable order.
    pub fn primitives(&self) -> &[SandboxPrimitive] {
        &self.primitives
    }

    /// Always [`EnforcementStatus::PlannedNotApplied`].
    pub fn enforcement(&self) -> EnforcementStatus {
        EnforcementStatus::PlannedNotApplied
    }

    /// Always `false`: this crate never enforces a plan.
    pub fn is_enforced(&self) -> bool {
        false
    }

    /// Serializes the plan to deterministic, compact JSON.
    ///
    /// A hand-written formatter is used so the crate stays dependency-free.
    /// The `enforcement` field makes the "not applied" status explicit in the
    /// serialized form.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"platform\":\"");
        push_json_escaped(&mut out, self.platform.as_str());
        out.push_str("\",\"enforcement\":\"");
        push_json_escaped(&mut out, self.enforcement().as_str());
        out.push_str("\",\"primitives\":[");
        for (i, primitive) in self.primitives.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"kind\":\"");
            push_json_escaped(&mut out, primitive.kind());
            out.push('"');
            match primitive {
                SandboxPrimitive::WindowsJobObject { .. }
                | SandboxPrimitive::WindowsAppContainer { .. } => {}
                SandboxPrimitive::LinuxNamespace { kind, .. } => {
                    out.push_str(",\"name\":\"");
                    push_json_escaped(&mut out, kind.as_str());
                    out.push('"');
                }
                SandboxPrimitive::LinuxSeccomp { mode, .. } => {
                    out.push_str(",\"mode\":\"");
                    push_json_escaped(&mut out, mode.as_str());
                    out.push('"');
                }
                SandboxPrimitive::MacOsSandboxProfile { profile, .. } => {
                    out.push_str(",\"profile\":\"");
                    push_json_escaped(&mut out, profile.as_str());
                    out.push('"');
                }
            }
            out.push_str(",\"detail\":\"");
            push_json_escaped(&mut out, primitive.detail());
            out.push_str("\"}");
        }
        out.push_str("]}");
        out
    }

    /// Human-readable, deterministic manifest form.
    pub fn to_manifest(&self) -> String {
        let mut out = format!(
            "sandbox-plan platform={} enforcement={}",
            self.platform,
            self.enforcement().as_str()
        );
        for primitive in &self.primitives {
            out.push_str("\n  - ");
            out.push_str(&primitive.to_string());
        }
        out
    }
}

impl fmt::Display for SandboxPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_manifest())
    }
}

fn push_json_escaped(out: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_plan_contains_job_object_and_app_container() {
        let plan = SandboxPlan::for_platform(Platform::Windows);
        let kinds: Vec<_> = plan.primitives().iter().map(|p| p.kind()).collect();
        assert_eq!(kinds, vec!["windows-job-object", "windows-app-container"]);
    }

    #[test]
    fn linux_plan_contains_namespaces_and_seccomp() {
        let plan = SandboxPlan::for_platform(Platform::Linux);
        let kinds: Vec<_> = plan.primitives().iter().map(|p| p.kind()).collect();
        assert_eq!(kinds.iter().filter(|k| **k == "linux-namespace").count(), 5);
        assert_eq!(kinds.iter().filter(|k| **k == "linux-seccomp").count(), 1);
        assert!(kinds.contains(&"linux-seccomp"));
    }

    #[test]
    fn linux_plan_names_expected_namespace_kinds() {
        let plan = SandboxPlan::for_platform(Platform::Linux);
        let names: Vec<_> = plan
            .primitives()
            .iter()
            .filter_map(|p| match p {
                SandboxPrimitive::LinuxNamespace { kind, .. } => Some(kind.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec!["pid", "mount", "network", "ipc", "user"]);
    }

    #[test]
    fn macos_plan_contains_sandbox_profile() {
        let plan = SandboxPlan::for_platform(Platform::MacOS);
        assert_eq!(plan.primitives().len(), 1);
        assert_eq!(plan.primitives()[0].kind(), "macos-sandbox-profile");
        assert!(plan.primitives()[0].detail().contains("profile"));
    }

    #[test]
    fn no_plan_claims_enforcement() {
        for platform in Platform::ALL {
            let plan = SandboxPlan::for_platform(platform);
            assert_eq!(plan.enforcement(), EnforcementStatus::PlannedNotApplied);
            assert!(!plan.is_enforced());
            assert!(plan.to_json().contains("planned-not-applied"));
        }
    }

    #[test]
    fn plan_json_is_deterministic() {
        let plan = SandboxPlan::for_platform(Platform::Linux);
        assert_eq!(plan.to_json(), plan.to_json());
        assert_eq!(plan.to_json(), plan.clone().to_json());
    }

    #[test]
    fn plan_json_has_expected_shape() {
        let plan = SandboxPlan::new(
            Platform::Windows,
            vec![SandboxPrimitive::WindowsJobObject { detail: "d" }],
        );
        assert_eq!(
            plan.to_json(),
            "{\"platform\":\"windows\",\"enforcement\":\"planned-not-applied\",\"primitives\":[{\"kind\":\"windows-job-object\",\"detail\":\"d\"}]}"
        );
    }

    #[test]
    fn plan_json_includes_primitive_specific_fields() {
        let plan = SandboxPlan::for_platform(Platform::MacOS);
        let json = plan.to_json();
        assert!(json.contains("\"profile\":\"no-internet\""));
        let linux = SandboxPlan::for_platform(Platform::Linux).to_json();
        assert!(linux.contains("\"name\":\"pid\""));
        assert!(linux.contains("\"mode\":\"allow-list\""));
    }

    #[test]
    fn plan_json_escapes_special_characters() {
        let plan = SandboxPlan::new(
            Platform::Linux,
            vec![SandboxPrimitive::WindowsAppContainer {
                detail: "quote \" slash \\ newline \n tab \t",
            }],
        );
        let json = plan.to_json();
        assert!(json.contains("quote \\\" slash \\\\ newline \\n tab \\t"));
        assert!(!json.contains('\n'));
    }

    #[test]
    fn plans_differ_across_platforms() {
        let mut json = std::collections::BTreeSet::new();
        for platform in Platform::ALL {
            json.insert(SandboxPlan::for_platform(platform).to_json());
        }
        assert_eq!(json.len(), 3);
    }

    #[test]
    fn manifest_and_display_are_stable_and_mark_status() {
        let plan = SandboxPlan::for_platform(Platform::Windows);
        assert_eq!(plan.to_manifest(), plan.to_string());
        assert!(plan
            .to_manifest()
            .starts_with("sandbox-plan platform=windows enforcement=planned-not-applied"));
        assert_eq!(plan.to_manifest().lines().count(), 3);
    }

    #[test]
    fn primitive_display_includes_kind_and_detail() {
        let primitive = SandboxPrimitive::LinuxNamespace {
            kind: NamespaceKind::Network,
            detail: "detail",
        };
        assert_eq!(primitive.to_string(), "linux-namespace/network: detail");
        assert_eq!(primitive.kind(), "linux-namespace");
        assert_eq!(primitive.detail(), "detail");
    }

    #[test]
    fn primitive_kinds_are_distinct() {
        let kinds = [
            SandboxPrimitive::WindowsJobObject { detail: "" }.kind(),
            SandboxPrimitive::WindowsAppContainer { detail: "" }.kind(),
            SandboxPrimitive::LinuxNamespace {
                kind: NamespaceKind::Pid,
                detail: "",
            }
            .kind(),
            SandboxPrimitive::LinuxSeccomp {
                mode: SeccompMode::AllowList,
                detail: "",
            }
            .kind(),
            SandboxPrimitive::MacOsSandboxProfile {
                profile: MacSandboxProfile::Custom,
                detail: "",
            }
            .kind(),
        ];
        let set: std::collections::BTreeSet<_> = kinds.iter().collect();
        assert_eq!(set.len(), 5);
    }

    #[test]
    fn enum_name_helpers_are_stable() {
        assert_eq!(
            EnforcementStatus::PlannedNotApplied.as_str(),
            "planned-not-applied"
        );
        assert_eq!(NamespaceKind::Cgroup.as_str(), "cgroup");
        assert_eq!(SeccompMode::AllowList.as_str(), "allow-list");
        assert_eq!(MacSandboxProfile::PureCompute.as_str(), "pure-compute");
        assert_eq!(MacSandboxProfile::Custom.as_str(), "custom");
    }
}
