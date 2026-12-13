//! # gudea-platform
//!
//! GUDEA's OS integration layer: OS detection, static capability data,
//! per-OS sandbox **plans**, typed process-launch configuration, a real
//! process supervisor, typed IPC, and the OS-sandbox **enforcement seam**
//! (Phase 1a of [ADR 0006](../../../documentation/adr/0006-os-sandbox-enforcement.md):
//! plumbing only). All first-party Rust using **`std` only**, with zero
//! third-party dependencies and `#![forbid(unsafe_code)]`.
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
//! ### Enforcement seam (ADR 0006, Phase 1a)
//!
//! [`sandbox`] adds the vocabulary and the gate for real enforcement without
//! adding any enforcement: [`EnforcementMode`] (what a caller requests),
//! [`require_supported`] / [`require_enforceable`] (the fail-closed gates),
//! [`AppliedEnforcement`] (a proof value that describes what was **actually**
//! applied and cannot overclaim), and the [`EnforcementBackend`] trait seam.
//!
//! Nothing implements that trait yet, so [`UnsupportedBackend`] refuses every
//! request. Consequently requesting [`EnforcementMode::JobLimits`] on a
//! [`ProcessSupervisor`] fails **before** any child is spawned
//! ([`SupervisorError::SandboxUnsupported`]); an enforcement request can never
//! quietly produce an unenforced child. The default is
//! [`EnforcementMode::Off`], which is bit-identical to the previous behavior.
//! Children are still **not sandboxed**, and this crate contains no FFI and no
//! `unsafe`; the audited backend is Phase 1b of the ADR.
//!
//! The seam has both halves of the fail-closed rule: a pre-spawn gate
//! ([`require_supported`], [`require_enforceable`]) so an unenforceable request
//! never spawns, and a post-spawn gate ([`require_applied`]) so a child that a
//! backend failed to constrain is rejected before adoption. Only the pre-spawn
//! half is wired to the supervisor today, because no backend exists to produce
//! a post-spawn proof.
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
//! * [`sandbox`] — the enforcement seam: requested mode, platform/build
//!   fail-closed gates, an applied-enforcement proof value and the backend
//!   trait. Applies nothing (Phase 1a).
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
//!   plus consent/no-api checks).
//! * Per-OS plan construction and deterministic serialization.
//! * Process config validation and typed, default-empty environment policy,
//!   bridged into every spawn spec (env + working directory applied by the
//!   real factory; limits/plan carried as data).
//! * Strict IPC framing, JSON decoding, typed messages and timeouts.
//! * Process supervision, pool reuse/LRU eviction and attestation-gated
//!   send/dispatch (denied attempts write nothing) with a read-only decision
//!   audit log, using an in-memory fake child (no external processes in tests
//!   except one test-only self-spawn used to obtain a `std::process::Child`
//!   across the backend seam).
//! * The enforcement seam (Phase 1a): mode parsing/`Display`, platform and
//!   build gates ([`require_supported`], [`require_enforceable`]), an
//!   [`AppliedEnforcement`] proof value that refuses overclaiming, a refusing
//!   production backend, and a supervisor that fails closed — spawning
//!   nothing — when enforcement is requested. All safe code: no `unsafe`, no
//!   FFI and no new dependency.
//!
//! ## Explicit non-goals
//!
//! * **No OS sandboxing, seccomp, Job Objects or capability enforcement.**
//! * No interleaving of site-isolation decisions with actual OS process
//!   isolation; process keys are strings, not security boundaries.
//! * No FFI and no `unsafe`: the audited Windows Job Object backend is a
//!   separate, reviewed change (ADR 0006 Phase 1b).
//! * No runtime capability detection: probe entries describe what an OS
//!   facility is, not whether it works on this machine right now.
//! * No filesystem, network, registry or clipboard access by this crate.

#![forbid(unsafe_code)]

pub mod capability;
pub mod ipc;
pub mod platform;
pub mod process;
pub mod sandbox;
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
pub use sandbox::{
    is_enforcement_implemented, require_applied, require_enforceable, require_supported,
    AppliedEnforcement, AppliedEnforcementBuilder, EnforcementBackend, EnforcementMode, LimitKind,
    SandboxError, UnsupportedBackend,
};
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
