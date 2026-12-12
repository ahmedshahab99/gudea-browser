//! # gudea-platform
//!
//! GUDEA's OS integration layer: OS detection, static capability data,
//! per-OS sandbox **plans**, typed process-launch configuration, a real
//! process supervisor and typed IPC. All first-party Rust using **`std`
//! only**, with zero third-party dependencies and `#![forbid(unsafe_code)]`.
//!
//! ## Honest scope — read this first
//!
//! **No OS sandbox enforcement is applied anywhere in this crate.** It does
//! not apply Job Objects, AppContainers, namespaces, seccomp filters, sandbox
//! profiles or privilege drops, and it does not claim to. There is no function
//! here that applies a [`SandboxPlan`]. Every plan remains marked
//! [`EnforcementStatus::PlannedNotApplied`], including its serialized form.
//!
//! [`ProcessSupervisor`] **does** launch child processes, but only through
//! `std::process::{Command, Child}`: it re-runs an embedder-supplied binary
//! with `--child-mode <id>` and piped stdin/stdout. That is process launching,
//! **not** isolation. The child inherits the ordinary OS security context;
//! nothing is sandboxed, jailed or privilege-reduced.
//!
//! Capability probes are still static table entries, and resource limits in
//! [`ProcessConfig`] are still inert data — the supervisor does not apply
//! them. A future integration layer must implement all actual OS enforcement.
//!
//! One piece of launch shaping **is** applied (Wave 21 Phase 0): the
//! supervisor's [`ProcessConfig`] template ([`ProcessSupervisor::set_process_template`])
//! sets each child's environment policy (deny-by-default; the child no
//! longer inherits the parent's full environment unless the template opts
//! into [`EnvPolicy::InheritAll`]) and working directory. Limits and the
//! sandbox plan are carried on each spawn spec as data only.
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
//!   resource limits. The env policy and working directory are applied by
//!   the supervisor's real factory; limits remain inert data.
//! * [`ipc`] — length-prefixed JSON frames with strict caps ([`FrameCap`]),
//!   typed [`ipc::IpcRequest`] / [`ipc::IpcResponse`], and a synchronous
//!   [`ipc::IpcChannel`] with timeout-as-data and an explicit pump.
//! * [`supervisor`] — [`ProcessSupervisor`], a bounded child pool keyed by
//!   `gudea_security::ProcessKey`, site-isolation-driven placement, injectable
//!   [`ChildFactory`], and an in-memory fake child for tests.
//!
//! ## Implemented and tested
//!
//! * Detection with explicit "unsupported OS → `None`" behavior.
//! * Static capability tables and deny-by-default gating (allowlist required,
//!   plus consent/no-API checks).
//! * Per-OS plan construction and deterministic serialization.
//! * Process config validation and typed, default-empty environment policy,
//!   bridged into every spawn spec (env + working directory applied by the
//!   real factory; limits/plan carried as data).
//! * Strict IPC framing, JSON decoding, typed messages and timeouts.
//! * Process supervision, pool reuse/LRU eviction and attestation-gated
//!   send/dispatch (denied attempts write nothing) with a read-only decision
//!   audit log, using an in-memory fake child (no external processes in tests).
//!
//! ## Explicit non-goals
//!
//! * **No OS sandboxing, seccomp, Job Objects or capability enforcement.**
//! * No interleaving of site-isolation decisions with actual OS process
//!   isolation; process keys are strings, not security boundaries.
//! * No runtime capability detection: probe entries describe what an OS
//!   facility is, not whether it works on this machine right now.
//! * No filesystem, network, registry or clipboard access by this crate.

#![forbid(unsafe_code)]

pub mod capability;
pub mod ipc;
pub mod platform;
pub mod process;
pub mod sandbox_plan;
pub mod supervisor;

pub use capability::{
    CapabilityAvailability, CapabilityDecision, CapabilityDeny, CapabilityGate, CapabilityProbe,
    CapabilityProbeSet, SystemCapability,
};
pub use ipc::{
    decode_frame, encode_frame, encode_request, encode_response, parse_request, parse_response,
    ChildHandle, FrameCap, IpcChannel, IpcError, IpcFrame, IpcRequest, IpcResponse, IpcTimeout,
    PumpOutcome, ResponseStatus, IPC_HEADER_LEN,
};
pub use platform::{Platform, PlatformFamily};
pub use process::{EnvPolicy, InvalidText, ProcessConfig, ProcessConfigError, ResourceLimits};
pub use sandbox_plan::{
    EnforcementStatus, MacSandboxProfile, NamespaceKind, SandboxPlan, SandboxPrimitive, SeccompMode,
};
pub use supervisor::{
    echo_responder, ChildFactory, ChildSpec, FakeChild, FakeChildFactory, FakeResponder,
    ManagedProcess, NavigationPlan, Placement, ProcessSupervisor, SendAuditReason, SendAuditRecord,
    SendDecision, StdChildFactory, StdChildHandle, SupervisorError, SupervisorOptions,
};

/// Explicit status string shared by all serialized plans.
pub const ENFORCEMENT_STATUS: &str = "planned-not-applied";
