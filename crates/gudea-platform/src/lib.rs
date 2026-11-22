//! # gudea-platform
//!
//! GUDEA's OS integration **data model**: OS detection, static capability
//! probes, per-OS sandbox plans and typed process-launch configuration. All
//! first-party Rust using **`std` only**, with zero dependencies and
//! `#![forbid(unsafe_code)]`.
//!
//! ## Honest scope — read this first
//!
//! **This crate performs no OS enforcement of any kind.** It does not spawn
//! processes, apply Job Objects, AppContainers, namespaces, seccomp filters
//! or sandbox profiles, change privileges, open files, read the clipboard,
//! access a keychain, or enumerate fonts. There is no function here that
//! applies a [`SandboxPlan`] or starts a [`ProcessConfig`]. Every "probe" is a
//! static table entry, and every plan is marked
//! [`EnforcementStatus::PlannedNotApplied`] — including in its serialized
//! form. A future integration layer must implement all actual OS interaction
//! and enforcement.
//!
//! ## Modules
//!
//! * [`platform`] — [`Platform`] detection from [`std::env::consts::OS`] and
//!   an OS-family classification.
//! * [`capability`] — static, per-OS capability probe entries (clipboard,
//!   keychain, font directories) and a deny-by-default gate.
//! * [`sandbox_plan`] — intended isolation primitives per OS, plus
//!   deterministic JSON/manifest serialization with an explicit
//!   "planned-not-applied" status.
//! * [`process`] — typed argv, environment allowlist, working directory and
//!   resource limits as inert data.
//!
//! ## Implemented and tested
//!
//! * Detection with explicit "unsupported OS → `None`" behavior.
//! * Static capability tables and deny-by-default gating (allowlist required,
//!   plus consent/no-API checks).
//! * Per-OS plan construction and deterministic serialization.
//! * Process config validation and typed, default-empty environment policy.
//!
//! ## Explicit non-goals
//!
//! * No sandboxing, process isolation or OS capability enforcement.
//! * No process spawning or injection into another process.
//! * No runtime capability detection: probe entries describe what an OS
//!   facility is, not whether it works on this machine right now.
//! * No filesystem, network, registry or IPC access.

#![forbid(unsafe_code)]

pub mod capability;
pub mod platform;
pub mod process;
pub mod sandbox_plan;

pub use capability::{
    CapabilityAvailability, CapabilityDecision, CapabilityDeny, CapabilityGate, CapabilityProbe,
    CapabilityProbeSet, SystemCapability,
};
pub use platform::{Platform, PlatformFamily};
pub use process::{EnvPolicy, InvalidText, ProcessConfig, ProcessConfigError, ResourceLimits};
pub use sandbox_plan::{
    EnforcementStatus, MacSandboxProfile, NamespaceKind, SandboxPlan, SandboxPrimitive, SeccompMode,
};

/// Explicit status string shared by all serialized plans.
pub const ENFORCEMENT_STATUS: &str = "planned-not-applied";
