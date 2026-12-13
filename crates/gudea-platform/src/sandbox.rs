//! OS-sandbox **enforcement seam** — Phase 1a: safe plumbing only.
//!
//! This module adds the vocabulary and the fail-closed gate that the real
//! OS-enforcement layer will plug into ([ADR 0006](../../../documentation/adr/0006-os-sandbox-enforcement.md),
//! Phase 1b). **It applies nothing.** No Job Object, AppContainer, namespace,
//! seccomp filter, limit or sandbox profile is created here, this file contains
//! no `unsafe` and no FFI, and it adds no dependency.
//!
//! The pieces:
//!
//! * [`EnforcementMode`] — what a caller *asks for* (`Off` by default,
//!   `JobLimits` requested). Parsing/`Display` are stable and tested.
//! * [`require_supported`] — the platform gate: requesting a mode that the
//!   host cannot enforce is an error, never a silent no-op.
//! * [`require_enforceable`] — the full **pre-spawn** gate used by the
//!   supervisor: platform support *and* "an implementation exists in this
//!   build". Today only [`EnforcementMode::Off`] is implemented, so any
//!   enforcement request fails **before** a child is spawned (fail-closed).
//! * [`require_applied`] — the matching **post-spawn** gate: once a backend
//!   has run (Job assignment can only happen after `spawn`), the proof it
//!   returned must match the request and must record at least one applied
//!   limit, otherwise the child is unenforced and must be killed.
//! * [`AppliedEnforcement`] — a proof value describing **what was actually
//!   applied**, with private fields and a builder that records exactly what it
//!   is told. It cannot be constructed claiming a limit that was not applied:
//!   an [`EnforcementMode::Off`] proof refuses to carry applied limits.
//! * [`EnforcementBackend`] — the trait seam a future audited FFI backend
//!   implements. [`UnsupportedBackend`] is the only production implementation:
//!   it refuses every request, because nothing is implemented yet.
//!
//! ## Honest scope
//!
//! Children launched by [`crate::supervisor`] are **still not sandboxed**.
//! This module exists so that "enforcement was requested but is unavailable"
//! is a loud, typed failure instead of an unenforced child. It deliberately
//! contains no OS calls: the only thing it can prove is that nothing was
//! applied.

use std::fmt;
use std::process::Child;
use std::str::FromStr;

use crate::platform::Platform;
use crate::process::ResourceLimits;

/// What a caller asks the process layer to enforce for each child.
///
/// The default is [`EnforcementMode::Off`]: no enforcement is requested and no
/// property is claimed. Modes are ordered so they can be used in sets and
/// tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EnforcementMode {
    /// No enforcement requested (default). Nothing is applied and nothing is
    /// claimed; this is the pre-existing launch behavior.
    #[default]
    Off,
    /// Request Windows Job Object limits (memory, CPU time, process count).
    ///
    /// Requesting this on a platform that cannot enforce it — or in a build
    /// with no backend — is an error, never a silent unenforced spawn.
    /// Only Windows is planned to support it (ADR 0006, Phase 1b).
    JobLimits,
}

impl EnforcementMode {
    /// All modes, in a stable order.
    pub const ALL: [EnforcementMode; 2] = [EnforcementMode::Off, EnforcementMode::JobLimits];

    /// Stable lowercase token used in logs, errors and summaries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::JobLimits => "job-limits",
        }
    }

    /// Whether this mode asks for any OS enforcement at all.
    ///
    /// `false` only for [`EnforcementMode::Off`].
    pub fn requests_enforcement(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Parses a mode token, ASCII case-insensitively and trimming whitespace.
    ///
    /// Accepts `off`, `none`, `job-limits`, `job_limits` and `joblimits`.
    /// Returns `None` for anything else; this crate never guesses a mode.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => Some(Self::Off),
            "job-limits" | "job_limits" | "joblimits" => Some(Self::JobLimits),
            _ => None,
        }
    }

    /// Platforms where this mode can be enforced at the OS level.
    ///
    /// [`EnforcementMode::Off`] needs no OS support, so it is reported for
    /// every platform. `JobLimits` is Windows-only by decision (ADR 0006);
    /// Linux and macOS enforcement is deferred to a later phase.
    pub fn supported_platforms(self) -> &'static [Platform] {
        match self {
            Self::Off => &Platform::ALL,
            Self::JobLimits => &[Platform::Windows],
        }
    }
}

impl fmt::Display for EnforcementMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EnforcementMode {
    type Err = SandboxError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| SandboxError::UnknownMode {
            value: value.to_string(),
        })
    }
}

/// One resource limit that either was or was not applied.
///
/// Used for the `unapplied` list of [`AppliedEnforcement`]; a typed token is
/// used instead of free text so a proof cannot invent limit names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LimitKind {
    /// Maximum resident memory (`ResourceLimits::max_memory_bytes`).
    MemoryBytes,
    /// Maximum address space (`ResourceLimits::max_address_space_bytes`).
    AddressSpaceBytes,
    /// CPU time budget (`ResourceLimits::max_cpu_seconds`).
    CpuSeconds,
    /// Open-file limit (`ResourceLimits::max_open_files`).
    OpenFiles,
    /// Process count (`ResourceLimits::max_process_count`).
    ProcessCount,
}

impl LimitKind {
    /// All limit kinds, in a stable order.
    pub const ALL: [LimitKind; 5] = [
        LimitKind::MemoryBytes,
        LimitKind::AddressSpaceBytes,
        LimitKind::CpuSeconds,
        LimitKind::OpenFiles,
        LimitKind::ProcessCount,
    ];

    /// Stable lowercase token used in summaries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MemoryBytes => "memory-bytes",
            Self::AddressSpaceBytes => "address-space-bytes",
            Self::CpuSeconds => "cpu-seconds",
            Self::OpenFiles => "open-files",
            Self::ProcessCount => "process-count",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Proof of **what an enforcement backend actually applied**, as opposed to
/// what was requested.
///
/// Fields are private and there is no `Default`/struct-literal constructor, so
/// the only ways to obtain a value are:
///
/// * [`AppliedEnforcement::nothing_applied`] — the honest proof for
///   [`EnforcementMode::Off`] (and for a backend that applied nothing); and
/// * [`AppliedEnforcement::builder`] → [`AppliedEnforcementBuilder`], which
///   records exactly the limits it is told to record.
///
/// An [`EnforcementMode::Off`] proof may not carry applied limits: the builder
/// refuses with [`SandboxError::Overclaim`] instead of producing a value that
/// claims more than happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedEnforcement {
    mode: EnforcementMode,
    platform: Platform,
    max_memory_bytes: Option<u64>,
    max_cpu_seconds: Option<u64>,
    max_process_count: Option<u64>,
    unapplied: Vec<LimitKind>,
}

impl AppliedEnforcement {
    /// The proof that nothing was applied under [`EnforcementMode::Off`].
    ///
    /// This is the only proof value this crate can currently produce: no OS
    /// enforcement exists yet.
    pub fn nothing_applied(platform: Platform) -> Self {
        Self {
            mode: EnforcementMode::Off,
            platform,
            max_memory_bytes: None,
            max_cpu_seconds: None,
            max_process_count: None,
            unapplied: Vec::new(),
        }
    }

    /// Starts a proof for `mode` on `platform`.
    ///
    /// Nothing is claimed until the builder is told about it; `build` refuses
    /// an overclaiming combination.
    pub fn builder(mode: EnforcementMode, platform: Platform) -> AppliedEnforcementBuilder {
        AppliedEnforcementBuilder {
            mode,
            platform,
            max_memory_bytes: None,
            max_cpu_seconds: None,
            max_process_count: None,
            unapplied: Vec::new(),
        }
    }

    /// Mode this proof was recorded for.
    pub fn mode(&self) -> EnforcementMode {
        self.mode
    }

    /// Platform the enforcement was attempted on.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Applied memory limit, if one was applied.
    pub fn max_memory_bytes(&self) -> Option<u64> {
        self.max_memory_bytes
    }

    /// Applied CPU time budget, if one was applied.
    pub fn max_cpu_seconds(&self) -> Option<u64> {
        self.max_cpu_seconds
    }

    /// Applied process count limit, if one was applied.
    pub fn max_process_count(&self) -> Option<u64> {
        self.max_process_count
    }

    /// Requested limits that were **not** applied, sorted and deduplicated.
    pub fn unapplied(&self) -> &[LimitKind] {
        &self.unapplied
    }

    /// Number of limits that were actually applied (0, 1, 2 or 3).
    pub fn applied_count(&self) -> usize {
        usize::from(self.max_memory_bytes.is_some())
            + usize::from(self.max_cpu_seconds.is_some())
            + usize::from(self.max_process_count.is_some())
    }

    /// Whether any limit was actually applied.
    pub fn has_applied(&self) -> bool {
        self.applied_count() > 0
    }

    /// One-line, deterministic description of exactly what was applied.
    ///
    /// Example: `mode=job-limits platform=windows applied=memory-bytes:1024
    /// unapplied=open-files`.
    pub fn summary(&self) -> String {
        let mut out = format!(
            "mode={} platform={}",
            self.mode.as_str(),
            self.platform.as_str()
        );
        out.push_str(" applied=");
        if self.has_applied() {
            let mut parts: Vec<String> = Vec::new();
            if let Some(value) = self.max_memory_bytes {
                parts.push(format!("{}:{}", LimitKind::MemoryBytes.as_str(), value));
            }
            if let Some(value) = self.max_cpu_seconds {
                parts.push(format!("{}:{}", LimitKind::CpuSeconds.as_str(), value));
            }
            if let Some(value) = self.max_process_count {
                parts.push(format!("{}:{}", LimitKind::ProcessCount.as_str(), value));
            }
            out.push_str(&parts.join(","));
        } else {
            out.push_str("nothing");
        }
        if !self.unapplied.is_empty() {
            let names: Vec<&str> = self.unapplied.iter().map(|kind| kind.as_str()).collect();
            out.push_str(" unapplied=");
            out.push_str(&names.join(","));
        }
        out
    }
}

impl fmt::Display for AppliedEnforcement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

/// Records exactly the limits a backend was told it applied.
///
/// Every recording method is explicit: there is no way to say "3 limits
/// applied" without naming them, and no accessor that infers a limit.
#[derive(Clone, Debug)]
pub struct AppliedEnforcementBuilder {
    mode: EnforcementMode,
    platform: Platform,
    max_memory_bytes: Option<u64>,
    max_cpu_seconds: Option<u64>,
    max_process_count: Option<u64>,
    unapplied: Vec<LimitKind>,
}

impl AppliedEnforcementBuilder {
    /// Records that a memory limit **was** applied.
    pub fn with_max_memory_bytes(mut self, value: u64) -> Self {
        self.max_memory_bytes = Some(value);
        self
    }

    /// Records that a CPU time budget **was** applied.
    pub fn with_max_cpu_seconds(mut self, value: u64) -> Self {
        self.max_cpu_seconds = Some(value);
        self
    }

    /// Records that a process count limit **was** applied.
    pub fn with_max_process_count(mut self, value: u64) -> Self {
        self.max_process_count = Some(value);
        self
    }

    /// Records that a requested limit was **not** applied.
    pub fn with_unapplied(mut self, limit: LimitKind) -> Self {
        self.unapplied.push(limit);
        self
    }

    /// Produces the proof, or refuses an overclaiming one.
    ///
    /// # Errors
    ///
    /// [`SandboxError::Overclaim`] when an applied limit was recorded for
    /// [`EnforcementMode::Off`], whose meaning is "nothing was applied".
    pub fn build(self) -> Result<AppliedEnforcement, SandboxError> {
        if !self.mode.requests_enforcement()
            && (self.max_memory_bytes.is_some()
                || self.max_cpu_seconds.is_some()
                || self.max_process_count.is_some())
        {
            return Err(SandboxError::Overclaim { mode: self.mode });
        }
        let mut unapplied = self.unapplied;
        unapplied.sort();
        unapplied.dedup();
        Ok(AppliedEnforcement {
            mode: self.mode,
            platform: self.platform,
            max_memory_bytes: self.max_memory_bytes,
            max_cpu_seconds: self.max_cpu_seconds,
            max_process_count: self.max_process_count,
            unapplied,
        })
    }
}

/// Why an enforcement request was refused.
///
/// Every variant means **nothing was applied** and — for the supervisor's
/// pre-spawn gate — **nothing was spawned**.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxError {
    /// The requested mode cannot be enforced on this platform.
    ///
    /// Yielded for [`EnforcementMode::JobLimits`] on anything but Windows.
    Unsupported {
        /// Mode that was requested.
        mode: EnforcementMode,
        /// Platform the request was made on.
        platform: Platform,
    },
    /// The mode is supported on this platform, but this build has no backend
    /// that can apply it. Enforcement requested and unavailable is a hard
    /// error (fail-closed), never a silent unenforced spawn.
    NoBackend {
        /// Mode that was requested.
        mode: EnforcementMode,
    },
    /// A mode token did not name a known mode.
    UnknownMode {
        /// The rejected token, as supplied.
        value: String,
    },
    /// An [`AppliedEnforcement`] was asked to claim an applied limit while its
    /// mode records that nothing was applied. The proof is refused rather
    /// than overstating what happened.
    Overclaim {
        /// Mode of the rejected proof.
        mode: EnforcementMode,
    },
    /// A backend's proof does not describe the request it was produced for, so
    /// the child must not be adopted (post-spawn gate).
    Mismatch {
        /// Mode that was requested.
        expected_mode: EnforcementMode,
        /// Mode recorded in the proof.
        actual_mode: EnforcementMode,
        /// Platform the request was made on.
        expected_platform: Platform,
        /// Platform recorded in the proof.
        actual_platform: Platform,
    },
    /// Enforcement was requested but the backend's proof shows nothing was
    /// applied: the child is unenforced and must be killed (post-spawn gate).
    NothingApplied {
        /// Mode that was requested.
        mode: EnforcementMode,
    },
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { mode, platform } => write!(
                f,
                "enforcement mode {} is not supported on {} (no OS enforcement applied)",
                mode.as_str(),
                platform.as_str()
            ),
            Self::NoBackend { mode } => write!(
                f,
                "no enforcement backend for mode {} in this build (no OS enforcement applied)",
                mode.as_str()
            ),
            Self::UnknownMode { value } => write!(f, "unknown enforcement mode {value:?}"),
            Self::Overclaim { mode } => write!(
                f,
                "refusing an applied-enforcement proof that claims limits under mode {}",
                mode.as_str()
            ),
            Self::Mismatch {
                expected_mode,
                actual_mode,
                expected_platform,
                actual_platform,
            } => write!(
                f,
                "applied-enforcement proof does not match the request: \
                 requested mode {} on {}, proof recorded mode {} on {}",
                expected_mode.as_str(),
                expected_platform.as_str(),
                actual_mode.as_str(),
                actual_platform.as_str()
            ),
            Self::NothingApplied { mode } => write!(
                f,
                "enforcement mode {} requested but nothing was applied; kill the child",
                mode.as_str()
            ),
        }
    }
}

impl std::error::Error for SandboxError {}

/// Pre-spawn gate: can `platform` enforce `mode` *at the OS level*?
///
/// [`EnforcementMode::Off`] is always `Ok` (there is nothing to enforce).
/// [`EnforcementMode::JobLimits`] is `Ok` only on Windows; Linux and macOS
/// yield [`SandboxError::Unsupported`] because enforcement there is deferred
/// (ADR 0006).
///
/// This is a pure platform-capability check. Callers that are about to spawn a
/// process must also check that an implementation exists — use
/// [`require_enforceable`], which this function is the first half of.
pub fn require_supported(mode: EnforcementMode, platform: Platform) -> Result<(), SandboxError> {
    if mode.supported_platforms().contains(&platform) {
        Ok(())
    } else {
        Err(SandboxError::Unsupported { mode, platform })
    }
}

/// Whether this build has an implementation that can apply `mode`.
///
/// Phase 1a ships the seam, not an implementation: only
/// [`EnforcementMode::Off`] is "implemented", because doing nothing needs no
/// code. Phase 1b will return `true` for [`EnforcementMode::JobLimits`] on
/// Windows once the audited FFI backend exists.
pub fn is_enforcement_implemented(mode: EnforcementMode) -> bool {
    matches!(mode, EnforcementMode::Off)
}

/// Full fail-closed gate: platform support **and** an available backend.
///
/// Returns `Ok(())` only when `mode` is [`EnforcementMode::Off`] or when the
/// mode is both supported on `platform` and implemented in this build. Any
/// other result means "do not spawn": a child must never be launched silently
/// unenforced after enforcement was requested.
///
/// On a target the crate has no platform mapping for, callers pass the
/// documented fallback platform (`Platform::detect_or(Platform::Linux)`), which
/// is non-Windows, so [`EnforcementMode::JobLimits`] fails closed there too.
pub fn require_enforceable(mode: EnforcementMode, platform: Platform) -> Result<(), SandboxError> {
    require_supported(mode, platform)?;
    if !is_enforcement_implemented(mode) {
        return Err(SandboxError::NoBackend { mode });
    }
    Ok(())
}

/// Post-spawn gate: does the backend's proof actually satisfy the request?
///
/// This is the second half of the fail-closed rule. Job assignment must happen
/// **after** `Command::spawn` (there is no process handle before that), so the
/// pre-spawn gate alone cannot cover it: after [`EnforcementBackend::apply`]
/// returns, the supervisor must call this before adopting the child. When it
/// fails, the child is unenforced or enforced for something other than what was
/// requested, and must be killed.
///
/// Returns `Ok(())` when:
///
/// * `mode` is [`EnforcementMode::Off`] (an `Off` proof cannot claim applied
///   limits — the builder refuses that); or
/// * the proof was recorded for the same `mode` and `platform`, and it records
///   at least one applied limit.
///
/// # Errors
///
/// * [`SandboxError::Mismatch`] — the proof is for a different mode or platform
///   than the request.
/// * [`SandboxError::NothingApplied`] — enforcement was requested but the
///   backend applied nothing.
pub fn require_applied(
    mode: EnforcementMode,
    platform: Platform,
    applied: &AppliedEnforcement,
) -> Result<(), SandboxError> {
    if applied.mode() != mode || applied.platform() != platform {
        return Err(SandboxError::Mismatch {
            expected_mode: mode,
            actual_mode: applied.mode(),
            expected_platform: platform,
            actual_platform: applied.platform(),
        });
    }
    if !mode.requests_enforcement() {
        // `AppliedEnforcement` cannot claim limits under `Off`, so an `Off`
        // proof is consistent by construction.
        return Ok(());
    }
    if !applied.has_applied() {
        return Err(SandboxError::NothingApplied { mode });
    }
    Ok(())
}

/// The seam a future OS-enforcement backend implements.
///
/// # Contract
///
/// * Called **after** `Command::spawn`, because a Job Object must be assigned
///   to a live process handle. Pre-spawn checks belong to
///   [`require_enforceable`].
/// * On `Ok`, the returned [`AppliedEnforcement`] must describe exactly the
///   limits that were applied — no more.
/// * On `Err`, nothing may have been applied; the caller must treat the child
///   as unenforced (kill it and fail) rather than keep it running.
///
/// Phase 1a contains no implementation of this trait that touches the OS.
pub trait EnforcementBackend {
    /// Applies `requested` to the just-spawned `child` and returns a proof of
    /// what was applied.
    fn apply(
        &mut self,
        child: &mut Child,
        requested: &ResourceLimits,
        platform: Platform,
    ) -> Result<AppliedEnforcement, SandboxError>;
}

/// Production backend that refuses every request, because no OS enforcement
/// exists in this build.
///
/// It always returns [`SandboxError::Unsupported`] for
/// [`EnforcementMode::JobLimits`]-style requests and never applies anything.
/// Its purpose is to make the absence of enforcement explicit at the seam
/// instead of silently returning a "nothing applied" success.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnsupportedBackend;

impl UnsupportedBackend {
    /// Creates the refusing backend.
    pub fn new() -> Self {
        Self
    }
}

impl EnforcementBackend for UnsupportedBackend {
    fn apply(
        &mut self,
        _child: &mut Child,
        _requested: &ResourceLimits,
        platform: Platform,
    ) -> Result<AppliedEnforcement, SandboxError> {
        Err(SandboxError::Unsupported {
            mode: EnforcementMode::JobLimits,
            platform,
        })
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::{
        AppliedEnforcement, EnforcementBackend, EnforcementMode, LimitKind, Platform,
        ResourceLimits, SandboxError,
    };

    /// Test-only backend: records every request it receives and returns a proof
    /// for exactly the limits it was configured to "apply". It never touches
    /// the OS and is not part of the public API.
    #[derive(Debug, Default)]
    pub(crate) struct RecordingBackend {
        requests: Vec<(Platform, ResourceLimits)>,
        claimed: Vec<LimitKind>,
    }

    impl RecordingBackend {
        /// A backend that claims to apply nothing.
        pub(crate) fn new() -> Self {
            Self::default()
        }

        /// Configures the fake backend to claim it applied `limit`.
        pub(crate) fn claiming(mut self, limit: LimitKind) -> Self {
            self.claimed.push(limit);
            self
        }

        /// Requests received so far, in call order.
        pub(crate) fn requests(&self) -> &[(Platform, ResourceLimits)] {
            &self.requests
        }

        /// Number of requests received.
        pub(crate) fn request_count(&self) -> usize {
            self.requests.len()
        }
    }

    impl EnforcementBackend for RecordingBackend {
        fn apply(
            &mut self,
            _child: &mut std::process::Child,
            requested: &ResourceLimits,
            platform: Platform,
        ) -> Result<AppliedEnforcement, SandboxError> {
            self.requests.push((platform, *requested));
            let mut builder = AppliedEnforcement::builder(EnforcementMode::JobLimits, platform);
            let mut applied = Vec::new();
            for kind in &self.claimed {
                match kind {
                    LimitKind::MemoryBytes => {
                        if let Some(value) = requested.max_memory_bytes() {
                            builder = builder.with_max_memory_bytes(value);
                            applied.push(LimitKind::MemoryBytes);
                        }
                    }
                    LimitKind::CpuSeconds => {
                        if let Some(value) = requested.max_cpu_seconds() {
                            builder = builder.with_max_cpu_seconds(value);
                            applied.push(LimitKind::CpuSeconds);
                        }
                    }
                    LimitKind::ProcessCount => {
                        if let Some(value) = requested.max_process_count() {
                            builder = builder.with_max_process_count(u64::from(value));
                            applied.push(LimitKind::ProcessCount);
                        }
                    }
                    LimitKind::AddressSpaceBytes | LimitKind::OpenFiles => {}
                }
            }
            // Requested-but-not-applied limits are recorded honestly.
            let requested_kinds = [
                (
                    requested.max_memory_bytes().is_some(),
                    LimitKind::MemoryBytes,
                ),
                (
                    requested.max_address_space_bytes().is_some(),
                    LimitKind::AddressSpaceBytes,
                ),
                (requested.max_cpu_seconds().is_some(), LimitKind::CpuSeconds),
                (requested.max_open_files().is_some(), LimitKind::OpenFiles),
                (
                    requested.max_process_count().is_some(),
                    LimitKind::ProcessCount,
                ),
            ];
            for (was_requested, kind) in requested_kinds {
                if was_requested && !applied.contains(&kind) {
                    builder = builder.with_unapplied(kind);
                }
            }
            builder.build()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::RecordingBackend;
    use super::*;
    use std::process::{Command, Stdio};

    /// Spawns this test binary with `--list` so backend tests have a real
    /// `std::process::Child` to pass across the [`EnforcementBackend`] seam.
    ///
    /// The child is the harness itself (it lists tests and exits), so no
    /// external program, file or network is involved and stdio is discarded.
    fn scratch_child() -> Child {
        let executable = std::env::current_exe().expect("test binary path");
        Command::new(executable)
            .arg("--list")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawning this test binary is expected to work")
    }

    fn reaping(mut child: Child) {
        let _ = child.wait();
    }

    #[test]
    fn enforcement_mode_default_is_off() {
        assert_eq!(EnforcementMode::default(), EnforcementMode::Off);
        assert!(!EnforcementMode::Off.requests_enforcement());
        assert!(EnforcementMode::JobLimits.requests_enforcement());
        assert_eq!(EnforcementMode::ALL.len(), 2);
    }

    #[test]
    fn enforcement_mode_parse_display_and_from_str_round_trip() {
        for mode in EnforcementMode::ALL {
            assert_eq!(EnforcementMode::parse(mode.as_str()), Some(mode));
            assert_eq!(mode.to_string(), mode.as_str());
            assert_eq!(mode.as_str().parse::<EnforcementMode>(), Ok(mode));
        }
        assert_eq!(EnforcementMode::as_str(EnforcementMode::Off), "off");
        assert_eq!(
            EnforcementMode::as_str(EnforcementMode::JobLimits),
            "job-limits"
        );
    }

    #[test]
    fn enforcement_mode_parse_accepts_aliases_and_case() {
        assert_eq!(EnforcementMode::parse(" OFF "), Some(EnforcementMode::Off));
        assert_eq!(EnforcementMode::parse("none"), Some(EnforcementMode::Off));
        assert_eq!(
            EnforcementMode::parse("Job-Limits"),
            Some(EnforcementMode::JobLimits)
        );
        assert_eq!(
            EnforcementMode::parse("job_limits"),
            Some(EnforcementMode::JobLimits)
        );
        assert_eq!(
            EnforcementMode::parse("joblimits"),
            Some(EnforcementMode::JobLimits)
        );
        assert_eq!(EnforcementMode::parse("seccomp"), None);
        assert_eq!(EnforcementMode::parse(""), None);
    }

    #[test]
    fn enforcement_mode_from_str_reports_unknown_tokens() {
        assert_eq!(
            "appcontainer".parse::<EnforcementMode>(),
            Err(SandboxError::UnknownMode {
                value: "appcontainer".to_string(),
            })
        );
        assert!(SandboxError::UnknownMode {
            value: "appcontainer".to_string(),
        }
        .to_string()
        .contains("appcontainer"));
    }

    #[test]
    fn enforcement_mode_supported_platforms_are_explicit() {
        assert_eq!(
            EnforcementMode::Off.supported_platforms(),
            &Platform::ALL[..]
        );
        assert_eq!(
            EnforcementMode::JobLimits.supported_platforms(),
            &[Platform::Windows][..]
        );
    }

    #[test]
    fn require_supported_gates_job_limits_to_windows() {
        assert_eq!(
            require_supported(EnforcementMode::JobLimits, Platform::Windows),
            Ok(())
        );
        assert_eq!(
            require_supported(EnforcementMode::JobLimits, Platform::Linux),
            Err(SandboxError::Unsupported {
                mode: EnforcementMode::JobLimits,
                platform: Platform::Linux,
            })
        );
        assert_eq!(
            require_supported(EnforcementMode::JobLimits, Platform::MacOS),
            Err(SandboxError::Unsupported {
                mode: EnforcementMode::JobLimits,
                platform: Platform::MacOS,
            })
        );
    }

    #[test]
    fn require_supported_allows_off_everywhere() {
        for platform in Platform::ALL {
            assert_eq!(
                require_supported(EnforcementMode::Off, platform),
                Ok(()),
                "Off must be allowed on {platform}"
            );
        }
    }

    #[test]
    fn require_enforceable_fails_closed_until_a_backend_exists() {
        // Off: nothing to enforce, so it is always allowed.
        for platform in Platform::ALL {
            assert_eq!(require_enforceable(EnforcementMode::Off, platform), Ok(()));
        }
        // JobLimits on Windows: supported, but no backend exists in Phase 1a.
        assert_eq!(
            require_enforceable(EnforcementMode::JobLimits, Platform::Windows),
            Err(SandboxError::NoBackend {
                mode: EnforcementMode::JobLimits,
            })
        );
        // JobLimits elsewhere: unsupported platform wins.
        assert_eq!(
            require_enforceable(EnforcementMode::JobLimits, Platform::Linux),
            Err(SandboxError::Unsupported {
                mode: EnforcementMode::JobLimits,
                platform: Platform::Linux,
            })
        );
    }

    #[test]
    fn implementation_status_is_off_only() {
        assert!(is_enforcement_implemented(EnforcementMode::Off));
        assert!(!is_enforcement_implemented(EnforcementMode::JobLimits));
    }

    #[test]
    fn post_spawn_gate_accepts_matching_proofs() {
        // Off: nothing is claimed, so nothing can be inconsistent.
        assert_eq!(
            require_applied(
                EnforcementMode::Off,
                Platform::Windows,
                &AppliedEnforcement::nothing_applied(Platform::Windows)
            ),
            Ok(())
        );
        // JobLimits: a proof for the same mode/platform with applied limits.
        let proof = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_max_memory_bytes(1024)
            .build()
            .unwrap();
        assert_eq!(
            require_applied(EnforcementMode::JobLimits, Platform::Windows, &proof),
            Ok(())
        );
    }

    #[test]
    fn post_spawn_gate_refuses_unenforced_or_mismatched_proofs() {
        // Requested enforcement, backend's proof records nothing applied: the
        // child is unenforced and must be killed.
        let empty = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .build()
            .unwrap();
        assert!(!empty.has_applied());
        assert_eq!(
            require_applied(EnforcementMode::JobLimits, Platform::Windows, &empty),
            Err(SandboxError::NothingApplied {
                mode: EnforcementMode::JobLimits,
            })
        );
        // An `Off` proof cannot stand in for a real enforcement attempt: same
        // platform, wrong mode.
        assert_eq!(
            require_applied(
                EnforcementMode::JobLimits,
                Platform::Windows,
                &AppliedEnforcement::nothing_applied(Platform::Windows)
            ),
            Err(SandboxError::Mismatch {
                expected_mode: EnforcementMode::JobLimits,
                actual_mode: EnforcementMode::Off,
                expected_platform: Platform::Windows,
                actual_platform: Platform::Windows,
            })
        );
        // Same mode, wrong platform.
        let proof = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Linux)
            .with_max_memory_bytes(1024)
            .build()
            .unwrap();
        assert_eq!(
            require_applied(EnforcementMode::JobLimits, Platform::Windows, &proof),
            Err(SandboxError::Mismatch {
                expected_mode: EnforcementMode::JobLimits,
                actual_mode: EnforcementMode::JobLimits,
                expected_platform: Platform::Windows,
                actual_platform: Platform::Linux,
            })
        );
        // Off requested, proof recorded for a real enforcement mode.
        assert_eq!(
            require_applied(EnforcementMode::Off, Platform::Windows, &proof),
            Err(SandboxError::Mismatch {
                expected_mode: EnforcementMode::Off,
                actual_mode: EnforcementMode::JobLimits,
                expected_platform: Platform::Windows,
                actual_platform: Platform::Linux,
            })
        );
    }

    #[test]
    fn unsupported_backend_always_refuses() {
        let mut child = scratch_child();
        let mut backend = UnsupportedBackend::new();
        let requested = ResourceLimits::none().with_max_memory_bytes(1024);
        assert_eq!(
            backend.apply(&mut child, &requested, Platform::Windows),
            Err(SandboxError::Unsupported {
                mode: EnforcementMode::JobLimits,
                platform: Platform::Windows,
            })
        );
        assert_eq!(
            backend.apply(&mut child, &ResourceLimits::none(), Platform::Linux),
            Err(SandboxError::Unsupported {
                mode: EnforcementMode::JobLimits,
                platform: Platform::Linux,
            })
        );
        reaping(child);
    }

    #[test]
    fn recording_backend_records_requests_and_reports_only_configured_limits() {
        let mut child = scratch_child();
        let mut backend = RecordingBackend::new()
            .claiming(LimitKind::MemoryBytes)
            .claiming(LimitKind::CpuSeconds);
        let requested = ResourceLimits::none()
            .with_max_memory_bytes(4096)
            .with_max_cpu_seconds(30)
            .with_max_process_count(8)
            .with_max_open_files(64);
        let applied = backend
            .apply(&mut child, &requested, Platform::Windows)
            .expect("recording backend never refuses");
        assert_eq!(backend.request_count(), 1);
        assert_eq!(backend.requests()[0], (Platform::Windows, requested));
        assert_eq!(applied.mode(), EnforcementMode::JobLimits);
        assert_eq!(applied.platform(), Platform::Windows);
        assert_eq!(applied.max_memory_bytes(), Some(4096));
        assert_eq!(applied.max_cpu_seconds(), Some(30));
        // Not configured to apply, so must not be claimed; only the ones the
        // request actually carried are reported as unapplied.
        assert_eq!(applied.max_process_count(), None);
        assert_eq!(
            applied.unapplied(),
            &[LimitKind::OpenFiles, LimitKind::ProcessCount]
        );
        reaping(child);
    }

    #[test]
    fn nothing_applied_proof_claims_no_limits() {
        let proof = AppliedEnforcement::nothing_applied(Platform::Linux);
        assert_eq!(proof.mode(), EnforcementMode::Off);
        assert_eq!(proof.platform(), Platform::Linux);
        assert_eq!(proof.applied_count(), 0);
        assert!(!proof.has_applied());
        assert_eq!(proof.max_memory_bytes(), None);
        assert_eq!(proof.max_cpu_seconds(), None);
        assert_eq!(proof.max_process_count(), None);
        assert!(proof.unapplied().is_empty());
        assert_eq!(proof.to_string(), "mode=off platform=linux applied=nothing");
    }

    #[test]
    fn builder_records_exactly_what_it_was_told() {
        let proof = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_max_memory_bytes(1024)
            .with_unapplied(LimitKind::OpenFiles)
            .build()
            .expect("JobLimits proofs may claim applied limits");
        assert_eq!(proof.applied_count(), 1);
        assert!(proof.has_applied());
        assert_eq!(proof.max_memory_bytes(), Some(1024));
        assert_eq!(proof.max_cpu_seconds(), None);
        assert_eq!(proof.max_process_count(), None);
        assert_eq!(proof.unapplied(), &[LimitKind::OpenFiles]);
        assert_eq!(
            proof.summary(),
            "mode=job-limits platform=windows applied=memory-bytes:1024 unapplied=open-files"
        );
        assert_eq!(proof.to_string(), proof.summary());
    }

    #[test]
    fn builder_cannot_overclaim_limits_under_off() {
        // Each applied limit is refused individually...
        for builder in [
            AppliedEnforcement::builder(EnforcementMode::Off, Platform::Windows)
                .with_max_memory_bytes(1),
            AppliedEnforcement::builder(EnforcementMode::Off, Platform::Windows)
                .with_max_cpu_seconds(1),
            AppliedEnforcement::builder(EnforcementMode::Off, Platform::Windows)
                .with_max_process_count(1),
        ] {
            assert_eq!(
                builder.build(),
                Err(SandboxError::Overclaim {
                    mode: EnforcementMode::Off,
                })
            );
        }
        // ...and the same holds when several are recorded at once.
        assert_eq!(
            AppliedEnforcement::builder(EnforcementMode::Off, Platform::Linux)
                .with_max_memory_bytes(1)
                .with_max_cpu_seconds(2)
                .build(),
            Err(SandboxError::Overclaim {
                mode: EnforcementMode::Off,
            })
        );
        // "Unapplied" entries alone are not an overclaim.
        assert!(
            AppliedEnforcement::builder(EnforcementMode::Off, Platform::Linux)
                .with_unapplied(LimitKind::MemoryBytes)
                .build()
                .is_ok()
        );
    }

    #[test]
    fn builder_sorts_and_deduplicates_unapplied_limits() {
        let proof = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_unapplied(LimitKind::OpenFiles)
            .with_unapplied(LimitKind::MemoryBytes)
            .with_unapplied(LimitKind::OpenFiles)
            .build()
            .expect("no applied limits were claimed");
        assert_eq!(
            proof.unapplied(),
            &[LimitKind::MemoryBytes, LimitKind::OpenFiles]
        );
    }

    #[test]
    fn applied_proof_is_equal_only_to_the_same_claim() {
        let a = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_max_memory_bytes(16)
            .build()
            .unwrap();
        let b = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_max_memory_bytes(16)
            .build()
            .unwrap();
        let c = AppliedEnforcement::builder(EnforcementMode::JobLimits, Platform::Windows)
            .with_max_memory_bytes(32)
            .build()
            .unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, AppliedEnforcement::nothing_applied(Platform::Windows));
    }

    #[test]
    fn limit_kind_names_are_stable_and_distinct() {
        let names: Vec<&str> = LimitKind::ALL.iter().map(|kind| kind.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "memory-bytes",
                "address-space-bytes",
                "cpu-seconds",
                "open-files",
                "process-count"
            ]
        );
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(unique.len(), LimitKind::ALL.len());
        assert_eq!(LimitKind::MemoryBytes.to_string(), "memory-bytes");
    }

    #[test]
    fn sandbox_error_display_is_human_readable() {
        assert!(SandboxError::Unsupported {
            mode: EnforcementMode::JobLimits,
            platform: Platform::MacOS,
        }
        .to_string()
        .contains("job-limits"));
        assert!(SandboxError::NoBackend {
            mode: EnforcementMode::JobLimits,
        }
        .to_string()
        .contains("no enforcement backend"));
        assert!(SandboxError::Overclaim {
            mode: EnforcementMode::Off,
        }
        .to_string()
        .contains("refusing"));
        // Every error names "no OS enforcement" instead of implying it happened.
        assert!(SandboxError::Unsupported {
            mode: EnforcementMode::JobLimits,
            platform: Platform::Linux,
        }
        .to_string()
        .contains("no OS enforcement applied"));
    }
}
