//! Process supervision and a bounded child pool, driven by site-isolation
//! decisions from `gudea-security`.
//!
//! [`ProcessSupervisor`] launches children by calling
//! `std::process::Command::new(binary_path).arg("--child-mode").arg(id)` with
//! piped stdin/stdout. The binary path is supplied by the embedder; this crate
//! never guesses an executable. Children are keyed by the
//! [`ProcessKey`] of their [`SiteInstance`] and are reused when the
//! [`SiteIsolationPolicy`] says a navigation may share a process. The pool is
//! bounded and evicts the least-recently-used child when full.
//!
//! Tests inject [`FakeChildFactory`], whose in-memory [`FakeChild`] answers
//! requests without launching any external process. Production code uses
//! [`StdChildFactory`], the only implementation that actually calls
//! `std::process`.
//!
//! ## Honest scope
//!
//! * Spawning a child is **not** sandboxing. No Job Object, AppContainer,
//!   namespace, seccomp filter, privilege drop, resource limit or sandbox
//!   profile is applied. `--child-mode` is just an argv marker.
//! * Launch shaping **is** applied (Wave 21 Phase 0): each spawn carries a
//!   [`ChildSpec`] whose environment policy and working directory come from
//!   the supervisor's [`ProcessConfig`] template
//!   ([`ProcessSupervisor::set_process_template`]) and are applied by
//!   [`StdChildFactory`] (`env_clear` + allowlist pass-through, or full
//!   inheritance only under the explicit [`EnvPolicy::InheritAll`] opt-in).
//!   Resource limits and the sandbox plan ride along on the spec as data
//!   for the future enforcement layer; they are not OS-applied yet.
//! * Process keys are strings from `gudea-security`, not PIDs or handles.
//! * Enforcement requests are **fail-closed** (ADR 0006, Phase 1a): if the
//!   embedder requests [`EnforcementMode::JobLimits`] via
//!   [`ProcessSupervisor::set_enforcement_mode`], `ensure_child` runs
//!   [`crate::sandbox::require_enforceable`] **before** it builds or spawns
//!   anything. Since no backend exists in this build, the request is refused
//!   with [`SupervisorError::SandboxUnsupported`] and **no child is spawned**.
//!   The default [`EnforcementMode::Off`] keeps the previous behavior exactly.
//!   The post-spawn half of the same rule
//!   ([`crate::sandbox::require_applied`]) exists in the seam for Phase 1b,
//!   where a backend can hand back a proof after `Command::spawn`.
//! * Attestation checks are applied by [`ProcessSupervisor::send`] and
//!   [`ProcessSupervisor::dispatch`] before any bytes are written; a denied
//!   attempt writes nothing to the child. Every attempt appends one record to
//!   the read-only audit log ([`ProcessSupervisor::audit_log`]). These are
//!   data-model checks: the child itself is not isolated or constrained by
//!   them at the OS level, and children are still **not sandboxed**.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;

use gudea_security::attestation::AttestationDeny;
use gudea_security::{
    AttestationDecision, IsolationDecision, IsolationReason, ProcessCapabilityAttestation,
    ProcessKey, SiteInstance, SiteIsolationPolicy,
};

use crate::ipc::{
    decode_frame, encode_response, parse_request, ChildHandle, FrameCap, IpcChannel, IpcError,
    IpcRequest, IpcResponse, IpcTimeout,
};
use crate::platform::Platform;
use crate::process::{EnvPolicy, ProcessConfig, ProcessConfigError, ResourceLimits};
use crate::sandbox::{require_enforceable, EnforcementMode, SandboxError};
use crate::sandbox_plan::SandboxPlan;

/// Description of one child the supervisor wants to launch.
///
/// The launch-shaping fields (`env`, `working_dir`, `limits`, `plan`) come
/// from a [`ProcessConfig`] template via [`ChildSpec::with_process_config`]
/// (Wave 21 Phase 0 bridge). Of these, the environment policy and working
/// directory are *applied* by [`StdChildFactory`] at spawn time (environ
/// deny-by-default: the child no longer inherits the parent's full
/// environment unless the policy is explicitly
/// [`EnvPolicy::InheritAll`]); `limits` and `plan` are carried as data for
/// the future OS-enforcement layer and are **not** applied yet — spawning
/// is still not sandboxing (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildSpec {
    /// Embedder-supplied path of the executable to re-run in child mode.
    pub binary_path: PathBuf,
    /// Unique id, also passed as the `--child-mode` argument.
    pub child_id: u64,
    /// Process key this child is being created for.
    pub process_key: ProcessKey,
    /// Site instance the child will host.
    pub site: SiteInstance,
    /// Environment policy applied at spawn (deny-by-default).
    pub env: EnvPolicy,
    /// Working directory applied at spawn, if any.
    pub working_dir: Option<PathBuf>,
    /// Intended resource limits. Carried as data; not yet OS-enforced.
    pub limits: ResourceLimits,
    /// Intended sandbox plan. Carried as data; never applied by this crate.
    pub plan: SandboxPlan,
}

impl ChildSpec {
    /// Builds a spec with deny-by-default launch shaping: empty environment,
    /// inherited working directory, no limits, and the caller-supplied
    /// sandbox plan (this crate never guesses a platform — embedders pass
    /// `SandboxPlan::for_platform(Platform::detect_or(..))`).
    pub fn new(
        binary_path: impl Into<PathBuf>,
        child_id: u64,
        process_key: ProcessKey,
        site: SiteInstance,
        plan: SandboxPlan,
    ) -> Self {
        Self {
            binary_path: binary_path.into(),
            child_id,
            process_key,
            site,
            env: EnvPolicy::Empty,
            working_dir: None,
            limits: ResourceLimits::none(),
            plan,
        }
    }

    /// Layers a validated [`ProcessConfig`] template's launch shaping onto
    /// this spec: environment policy, working directory, resource limits
    /// and sandbox plan are copied verbatim. The config's argv is *not*
    /// used — child argv is always the `--child-mode <id>` contract (see
    /// [`ChildSpec::argv`]).
    pub fn with_process_config(
        mut self,
        config: &ProcessConfig,
    ) -> Result<Self, ProcessConfigError> {
        config.validate()?;
        self.env = config.env().clone();
        self.working_dir = config.working_dir().map(Path::to_path_buf);
        self.limits = *config.limits();
        self.plan = config.plan().clone();
        Ok(self)
    }

    /// The exact arguments appended to the binary path.
    ///
    /// Both the real factory and the fake factory use this method, so tests
    /// can assert the `--child-mode <id>` contract without spawning anything.
    pub fn argv(&self) -> Vec<String> {
        vec!["--child-mode".to_string(), self.child_id.to_string()]
    }
}

/// Injectable spawn boundary. Tests provide an in-memory implementation.
pub trait ChildFactory {
    /// Launches (or fakes) a child according to `spec`.
    fn spawn(&mut self, spec: &ChildSpec) -> Result<Box<dyn ChildHandle>, IpcError>;
}

/// Shared-factory adapter, useful for deterministic tests that need to keep
/// inspecting the factory after handing it to a supervisor.
impl<F: ChildFactory> ChildFactory for Rc<RefCell<F>> {
    fn spawn(&mut self, spec: &ChildSpec) -> Result<Box<dyn ChildHandle>, IpcError> {
        self.borrow_mut().spawn(spec)
    }
}

/// The only first-party factory that actually calls `std::process::Command`.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdChildFactory;

impl StdChildFactory {
    /// Creates a factory with no configuration.
    pub fn new() -> Self {
        Self
    }
}

/// Resolves the environment a child should start with, as data.
///
/// * [`EnvPolicy::Empty`] → no variables.
/// * [`EnvPolicy::AllowList`] → only the listed names, with values taken
///   from `lookup` (the parent environment at spawn time); listed names
///   absent from the parent are omitted, never invented.
/// * [`EnvPolicy::InheritAll`] → reported as `None` ("inherit everything"),
///   the explicit discouraged opt-in; the caller must not clear.
///
/// Split from [`StdChildFactory::spawn`] so the policy resolution is
/// unit-testable without launching a process.
fn resolve_child_env(
    policy: &EnvPolicy,
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<Vec<(std::ffi::OsString, std::ffi::OsString)>> {
    match policy {
        EnvPolicy::InheritAll => None,
        EnvPolicy::Empty => Some(Vec::new()),
        EnvPolicy::AllowList(keys) => Some(
            keys.iter()
                .filter_map(|key| lookup(key).map(|value| (key.into(), value)))
                .collect(),
        ),
    }
}

/// Applies a spec's environment policy and working directory to a command.
/// Resource limits and the sandbox plan are deliberately **not** applied
/// here (Phase 1 enforcement has not landed); see the module docs.
fn apply_launch_shaping(command: &mut Command, spec: &ChildSpec) {
    match resolve_child_env(&spec.env, &|key| std::env::var_os(key)) {
        // InheritAll: leave the command's environment untouched.
        None => {}
        Some(vars) => {
            command.env_clear();
            for (key, value) in vars {
                command.env(key, value);
            }
        }
    }
    if let Some(dir) = &spec.working_dir {
        command.current_dir(dir);
    }
}

impl ChildFactory for StdChildFactory {
    fn spawn(&mut self, spec: &ChildSpec) -> Result<Box<dyn ChildHandle>, IpcError> {
        let mut command = Command::new(&spec.binary_path);
        for argument in spec.argv() {
            command.arg(argument);
        }
        apply_launch_shaping(&mut command, spec);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| IpcError::Io(error.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| IpcError::Io("child stdin was not piped".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| IpcError::Io("child stdout was not piped".to_string()))?;
        Ok(Box::new(StdChildHandle {
            id: spec.child_id,
            child,
            stdin,
            stdout,
        }))
    }
}

/// Wrapper around a real `std::process::Child` and its pipes.
pub struct StdChildHandle {
    id: u64,
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

impl ChildHandle for StdChildHandle {
    fn id(&self) -> u64 {
        self.id
    }

    fn stdin(&mut self) -> &mut dyn Write {
        &mut self.stdin
    }

    fn stdout(&mut self) -> &mut dyn Read {
        &mut self.stdout
    }

    fn kill(&mut self) -> Result<(), IpcError> {
        self.child
            .kill()
            .map_err(|error| IpcError::Io(error.to_string()))
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Responder callback used by the in-memory fake child.
pub type FakeResponder = dyn Fn(&IpcRequest) -> IpcResponse;

/// Default echo responder: returns the request payload unchanged.
pub fn echo_responder(request: &IpcRequest) -> IpcResponse {
    IpcResponse {
        request_id: request.request_id,
        child_id: request.child_id,
        status: crate::ipc::ResponseStatus::Ok,
        reason: String::new(),
        payload: request.payload.clone(),
    }
}

struct FakeChildState {
    /// Bytes waiting to be read from the fake child's stdout.
    inbound: VecDeque<u8>,
    /// Bytes written to the fake child's stdin since the last complete frame.
    outbound: Vec<u8>,
    responder: Rc<FakeResponder>,
    cap: FrameCap,
    silent: bool,
    eof: bool,
    alive: bool,
    kill_log: Rc<RefCell<Vec<u64>>>,
}

fn to_io_error(error: IpcError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

struct FakeStdin {
    state: Rc<RefCell<FakeChildState>>,
}

impl Write for FakeStdin {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        state.outbound.extend_from_slice(buf);
        loop {
            match decode_frame(&state.outbound, state.cap) {
                Ok((frame, used)) => {
                    let request = parse_request(&frame).map_err(to_io_error)?;
                    state.outbound.drain(..used);
                    if state.silent {
                        continue;
                    }
                    let response = (state.responder)(&request);
                    let bytes = encode_response(&response, state.cap).map_err(to_io_error)?;
                    state.inbound.extend(bytes);
                }
                Err(IpcError::IncompleteFrame) => break,
                Err(error) => return Err(to_io_error(error)),
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FakeStdout {
    state: Rc<RefCell<FakeChildState>>,
}

impl Read for FakeStdout {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self.state.borrow_mut();
        if state.inbound.is_empty() {
            return if state.eof {
                Ok(0)
            } else {
                Err(io::Error::from(io::ErrorKind::WouldBlock))
            };
        }
        let count = buf.len().min(state.inbound.len());
        for slot in buf.iter_mut().take(count) {
            *slot = state
                .inbound
                .pop_front()
                .expect("inbound was checked non-empty");
        }
        Ok(count)
    }
}

/// Deterministic in-memory child. It never touches the OS.
pub struct FakeChild {
    id: u64,
    state: Rc<RefCell<FakeChildState>>,
    stdin: FakeStdin,
    stdout: FakeStdout,
}

impl FakeChild {
    /// Creates a fake child with the given responder.
    pub fn new(
        id: u64,
        responder: Rc<FakeResponder>,
        cap: FrameCap,
        kill_log: Rc<RefCell<Vec<u64>>>,
    ) -> Self {
        let state = Rc::new(RefCell::new(FakeChildState {
            inbound: VecDeque::new(),
            outbound: Vec::new(),
            responder,
            cap,
            silent: false,
            eof: false,
            alive: true,
            kill_log,
        }));
        Self {
            id,
            stdin: FakeStdin {
                state: Rc::clone(&state),
            },
            stdout: FakeStdout {
                state: Rc::clone(&state),
            },
            state,
        }
    }

    /// Suppresses all responses, for deterministic timeout tests.
    pub fn set_silent(&mut self, silent: bool) {
        self.state.borrow_mut().silent = silent;
    }

    /// Marks stdout as closed, for EOF tests.
    pub fn set_eof(&mut self, eof: bool) {
        self.state.borrow_mut().eof = eof;
    }

    /// Injects a pre-encoded response frame, for framing tests.
    pub fn preload_response(&self, response: &IpcResponse, cap: FrameCap) -> Result<(), IpcError> {
        let bytes = encode_response(response, cap)?;
        self.state.borrow_mut().inbound.extend(bytes);
        Ok(())
    }

    /// Bytes currently queued as child stdout.
    pub fn queued_output(&self) -> usize {
        self.state.borrow().inbound.len()
    }

    /// Bytes currently written by the parent and not yet consumed as a frame.
    pub fn queued_input(&self) -> usize {
        self.state.borrow().outbound.len()
    }
}

impl ChildHandle for FakeChild {
    fn id(&self) -> u64 {
        self.id
    }

    fn stdin(&mut self) -> &mut dyn Write {
        &mut self.stdin
    }

    fn stdout(&mut self) -> &mut dyn Read {
        &mut self.stdout
    }

    fn kill(&mut self) -> Result<(), IpcError> {
        let mut state = self.state.borrow_mut();
        state.alive = false;
        state.kill_log.borrow_mut().push(self.id);
        Ok(())
    }

    fn is_alive(&mut self) -> bool {
        self.state.borrow().alive
    }
}

/// In-memory [`ChildFactory`] used by all deterministic tests.
pub struct FakeChildFactory {
    next_child_id: u64,
    spawned: Vec<ChildSpec>,
    states: Vec<Rc<RefCell<FakeChildState>>>,
    kill_log: Rc<RefCell<Vec<u64>>>,
    responder: Rc<FakeResponder>,
    cap: FrameCap,
    silent: bool,
}

impl Default for FakeChildFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeChildFactory {
    /// Creates a factory whose children echo request payloads.
    pub fn new() -> Self {
        Self {
            next_child_id: 1,
            spawned: Vec::new(),
            states: Vec::new(),
            kill_log: Rc::new(RefCell::new(Vec::new())),
            responder: Rc::new(echo_responder),
            cap: FrameCap::default(),
            silent: false,
        }
    }

    /// Uses a custom responder for every spawned child.
    pub fn with_responder<F>(responder: F) -> Self
    where
        F: Fn(&IpcRequest) -> IpcResponse + 'static,
    {
        Self {
            responder: Rc::new(responder),
            ..Self::new()
        }
    }

    /// Makes every spawned child silent (no replies), for timeout tests.
    pub fn silent() -> Self {
        Self {
            silent: true,
            ..Self::new()
        }
    }

    /// Frame cap used by the fake children.
    pub fn with_cap(mut self, cap: FrameCap) -> Self {
        self.cap = cap;
        self
    }

    /// Specs of everything "spawned", in order.
    pub fn spawned_specs(&self) -> &[ChildSpec] {
        &self.spawned
    }

    /// Number of spawn calls.
    pub fn spawned_count(&self) -> usize {
        self.spawned.len()
    }

    /// Bytes written by the parent to the spawned child at `index`.
    pub fn queued_input(&self, index: usize) -> Option<usize> {
        self.states
            .get(index)
            .map(|state| state.borrow().outbound.len())
    }

    /// Bytes queued as stdout by the spawned child at `index`.
    pub fn queued_output(&self, index: usize) -> Option<usize> {
        self.states
            .get(index)
            .map(|state| state.borrow().inbound.len())
    }

    /// Whether the spawned child at `index` is still alive.
    pub fn is_alive(&self, index: usize) -> Option<bool> {
        self.states.get(index).map(|state| state.borrow().alive)
    }

    /// Ids of children killed by the supervisor, in kill order.
    pub fn killed_ids(&self) -> Vec<u64> {
        self.kill_log.borrow().clone()
    }

    /// Pre-loads a response frame into the child at `index`.
    pub fn preload_response(
        &self,
        index: usize,
        response: &IpcResponse,
        cap: FrameCap,
    ) -> Result<(), IpcError> {
        let bytes = encode_response(response, cap)?;
        let state = self
            .states
            .get(index)
            .ok_or_else(|| IpcError::Io("no fake child at index".to_string()))?;
        state.borrow_mut().inbound.extend(bytes);
        Ok(())
    }
}

impl ChildFactory for FakeChildFactory {
    fn spawn(&mut self, spec: &ChildSpec) -> Result<Box<dyn ChildHandle>, IpcError> {
        self.spawned.push(spec.clone());
        let child_id = if spec.child_id == 0 {
            let id = self.next_child_id;
            self.next_child_id = self.next_child_id.wrapping_add(1);
            id
        } else {
            spec.child_id
        };
        let mut child = FakeChild::new(
            child_id,
            Rc::clone(&self.responder),
            self.cap,
            Rc::clone(&self.kill_log),
        );
        child.set_silent(self.silent);
        self.states.push(Rc::clone(&child.state));
        Ok(Box::new(child))
    }
}

/// How a navigation can be satisfied by the current pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Reuse an existing child id.
    Reuse {
        /// Id of the reusable child.
        child_id: u64,
    },
    /// No existing child may host this site; a new one is required.
    Spawn,
}

/// Result of planning a navigation between two site instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationPlan {
    /// The current child may keep the navigation.
    ReuseCurrent,
    /// A new child is required; carries the isolation reason.
    NewChild(IsolationReason),
}

/// Configuration for a [`ProcessSupervisor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupervisorOptions {
    /// Maximum number of live children; the pool evicts LRU when full.
    pub max_children: usize,
    /// Frame cap applied to every child channel.
    pub frame_cap: FrameCap,
    /// Receive timeout applied to every child channel.
    pub timeout: IpcTimeout,
    /// Whether distinct but shareable sites may coalesce onto one child.
    ///
    /// Disabled by default: with the default strict isolation policy this has
    /// no effect; enabling it under a permissive policy allows reuse.
    pub allow_coalescing: bool,
}

impl Default for SupervisorOptions {
    fn default() -> Self {
        Self {
            max_children: 4,
            frame_cap: FrameCap::default(),
            timeout: IpcTimeout::default(),
            allow_coalescing: false,
        }
    }
}

/// Attestation-gate decision recorded for one send attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendDecision {
    /// The attestation gate allowed the attempt. This records the gate
    /// decision only: a later transport failure is returned to the caller as
    /// [`SupervisorError::Ipc`] and does not rewrite this entry.
    Allow,
    /// The attestation gate refused the attempt; no bytes were written.
    Deny,
}

impl SendDecision {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    /// Whether the gate allowed the attempt.
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }

    /// Whether the gate denied the attempt.
    pub fn is_denied(self) -> bool {
        matches!(self, Self::Deny)
    }
}

impl fmt::Display for SendDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed reason for a recorded send decision. This is an enum, not free text;
/// the only string payloads are the wire values carried by
/// [`AttestationDeny`] itself.
///
/// The attestation model in `gudea-security` has no expired/revoked states
/// and no validity timestamps, so there is no such reason to record: an
/// attestation that grants nothing denies via
/// [`AttestationDeny::NoGrant`] / [`AttestationDeny::OperationNotAttested`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendAuditReason {
    /// A registered (or explicitly supplied) attestation allowed the request.
    /// Paired with [`SendDecision::Allow`].
    Attested,
    /// No child with the requested id is in the pool.
    NoSuchChild,
    /// No attestation is registered for the target child's process key.
    AttestationMissing,
    /// The supplied attestation is bound to a different process key than the
    /// target child's.
    ProcessKeyMismatch,
    /// The request's `process_key` does not match the target child's key.
    RequestProcessKeyMismatch,
    /// `ProcessCapabilityAttestation::check_strings` denied the request
    /// (unknown operation, invalid origin, no grant, or operation not
    /// attested for this origin).
    AttestationDenied(AttestationDeny),
}

impl fmt::Display for SendAuditReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Attested => f.write_str("attested"),
            Self::NoSuchChild => f.write_str("no-such-child"),
            Self::AttestationMissing => f.write_str("attestation-missing"),
            Self::ProcessKeyMismatch => f.write_str("process-key-mismatch"),
            Self::RequestProcessKeyMismatch => f.write_str("request-process-key-mismatch"),
            Self::AttestationDenied(reason) => write!(f, "attestation-denied:{}", reason),
        }
    }
}

/// One decision-audit record for a single send attempt.
///
/// Records carry a monotonic [`sequence`](Self::sequence) starting at 1 per
/// supervisor. No wall-clock time is recorded: the supervisor has no injected
/// clock, so ordering is expressed by the sequence number alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendAuditRecord {
    /// Monotonic sequence number, starting at 1 and increasing by 1 per
    /// recorded attempt.
    pub sequence: u64,
    /// Child the attempt targeted (the requested id, even when unknown).
    pub child_id: u64,
    /// Gate decision for this attempt.
    pub decision: SendDecision,
    /// Typed reason for the decision (`Attested` iff `decision` is `Allow`).
    pub reason: SendAuditReason,
}

impl SendAuditRecord {
    /// Whether this attempt was allowed by the gate.
    pub fn is_allowed(&self) -> bool {
        self.decision.is_allowed()
    }

    /// Whether this attempt was denied by the gate.
    pub fn is_denied(&self) -> bool {
        self.decision.is_denied()
    }
}

/// Errors from supervision and dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SupervisorError {
    /// The injected child factory or channel failed.
    Ipc(IpcError),
    /// No child with this id is in the pool.
    NoSuchChild(u64),
    /// No attestation has been registered for the child's process key.
    AttestationMissing {
        /// Process key of the target child.
        process_key: String,
    },
    /// An attestation check or key binding denied the request.
    AttestationDenied {
        /// Process key of the target child.
        process_key: String,
        /// Typed denial reason rendered as text.
        reason: String,
    },
    /// A pool needs at least one child slot.
    InvalidMaxChildren,
    /// The [`ProcessConfig`] template handed to the supervisor failed
    /// validation; no template was installed and the previous one (if any)
    /// is retained.
    InvalidProcessTemplate(ProcessConfigError),
    /// Enforcement was requested but cannot be applied (unsupported platform
    /// or no backend in this build). Fail-closed: **no child was spawned**.
    SandboxUnsupported(SandboxError),
    /// The embedder supplied an empty binary path.
    EmptyBinaryPath,
    /// Child ids were exhausted.
    ChildIdExhausted,
}

impl fmt::Display for SupervisorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ipc(error) => write!(f, "IPC error: {}", error),
            Self::NoSuchChild(id) => write!(f, "no such child {}", id),
            Self::AttestationMissing { process_key } => {
                write!(f, "no attestation registered for process {}", process_key)
            }
            Self::AttestationDenied {
                process_key,
                reason,
            } => {
                write!(f, "attestation denied for {}: {}", process_key, reason)
            }
            Self::InvalidMaxChildren => f.write_str("max_children must be at least 1"),
            Self::InvalidProcessTemplate(error) => {
                write!(f, "invalid process template: {}", error)
            }
            Self::SandboxUnsupported(error) => write!(
                f,
                "sandbox enforcement unavailable, no child spawned: {}",
                error
            ),
            Self::EmptyBinaryPath => f.write_str("binary path must not be empty"),
            Self::ChildIdExhausted => f.write_str("child ids exhausted"),
        }
    }
}

impl std::error::Error for SupervisorError {}

impl From<IpcError> for SupervisorError {
    fn from(error: IpcError) -> Self {
        Self::Ipc(error)
    }
}

/// One pooled child and the metadata used for reuse and eviction.
pub struct ManagedProcess {
    child_id: u64,
    process_key: ProcessKey,
    site: SiteInstance,
    channel: IpcChannel,
    last_used: u64,
}

impl ManagedProcess {
    /// Supervisor-assigned id (matches `--child-mode`).
    pub fn child_id(&self) -> u64 {
        self.child_id
    }

    /// Process key of the hosted site.
    pub fn process_key(&self) -> &ProcessKey {
        &self.process_key
    }

    /// Site instance currently hosted.
    pub fn site(&self) -> &SiteInstance {
        &self.site
    }

    /// Last-use tick, used for LRU eviction.
    pub fn last_used(&self) -> u64 {
        self.last_used
    }

    /// IPC channel to this child.
    pub fn channel(&self) -> &IpcChannel {
        &self.channel
    }

    /// Mutable IPC channel to this child.
    pub fn channel_mut(&mut self) -> &mut IpcChannel {
        &mut self.channel
    }
}

/// A bounded pool of supervised children, keyed by process key.
pub struct ProcessSupervisor {
    binary_path: PathBuf,
    factory: Box<dyn ChildFactory>,
    policy: SiteIsolationPolicy,
    options: SupervisorOptions,
    /// Optional launch-shaping template applied to every spawned child
    /// (Wave 21 Phase 0 bridge). `None` keeps the deny-by-default shaping
    /// of [`ChildSpec::new`].
    process_template: Option<ProcessConfig>,
    /// Enforcement mode requested by the embedder (ADR 0006, Phase 1a).
    /// Defaults to [`EnforcementMode::Off`]; any other mode is refused
    /// fail-closed by [`ProcessSupervisor::ensure_child`] in this build.
    enforcement_mode: EnforcementMode,
    children: Vec<ManagedProcess>,
    attestations: BTreeMap<String, ProcessCapabilityAttestation>,
    next_child_id: u64,
    clock: u64,
    audit_records: Vec<SendAuditRecord>,
    next_audit_sequence: u64,
}

impl ProcessSupervisor {
    /// Creates a supervisor.
    ///
    /// `binary_path` is the executable the embedder wants re-run in child
    /// mode; no default is inferred. Returns an error for an empty path or a
    /// zero-sized pool.
    pub fn new(
        binary_path: impl Into<PathBuf>,
        factory: Box<dyn ChildFactory>,
        policy: SiteIsolationPolicy,
        options: SupervisorOptions,
    ) -> Result<Self, SupervisorError> {
        let binary_path = binary_path.into();
        if binary_path.as_os_str().is_empty() {
            return Err(SupervisorError::EmptyBinaryPath);
        }
        if options.max_children == 0 {
            return Err(SupervisorError::InvalidMaxChildren);
        }
        Ok(Self {
            binary_path,
            factory,
            policy,
            options,
            process_template: None,
            enforcement_mode: EnforcementMode::Off,
            children: Vec::new(),
            attestations: BTreeMap::new(),
            next_child_id: 1,
            clock: 0,
            audit_records: Vec::new(),
            next_audit_sequence: 1,
        })
    }

    /// Embedder-supplied binary path.
    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    /// Site-isolation policy used for placement decisions.
    pub fn policy(&self) -> &SiteIsolationPolicy {
        &self.policy
    }

    /// Supervisor configuration.
    pub fn options(&self) -> &SupervisorOptions {
        &self.options
    }

    /// Installs (or clears, with `None`) the launch-shaping template applied
    /// to every subsequently spawned child. The template is validated
    /// eagerly: an invalid config is rejected and the previous template (if
    /// any) is retained. Already-running children are unaffected.
    ///
    /// Only the template's environment policy and working directory are
    /// *applied* at spawn time (by [`StdChildFactory`]); its resource limits
    /// and sandbox plan are carried on each [`ChildSpec`] as data for the
    /// future OS-enforcement layer.
    pub fn set_process_template(
        &mut self,
        template: Option<ProcessConfig>,
    ) -> Result<(), SupervisorError> {
        if let Some(config) = &template {
            config
                .validate()
                .map_err(SupervisorError::InvalidProcessTemplate)?;
        }
        self.process_template = template;
        Ok(())
    }

    /// The currently installed process template, if any.
    pub fn process_template(&self) -> Option<&ProcessConfig> {
        self.process_template.as_ref()
    }

    /// Sets the OS-enforcement mode requested for subsequently spawned
    /// children (ADR 0006, Phase 1a).
    ///
    /// The default is [`EnforcementMode::Off`], which applies nothing and
    /// claims nothing. Requesting [`EnforcementMode::JobLimits`] is
    /// fail-closed: this build has no enforcement backend, so
    /// [`Self::ensure_child`] returns
    /// [`SupervisorError::SandboxUnsupported`] **before spawning** and pool
    /// contents are left untouched. Already-running children are unaffected
    /// (nothing was ever enforced on them).
    pub fn set_enforcement_mode(&mut self, mode: EnforcementMode) {
        self.enforcement_mode = mode;
    }

    /// The currently requested enforcement mode.
    pub fn enforcement_mode(&self) -> EnforcementMode {
        self.enforcement_mode
    }

    /// Current number of live children.
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Pool contents in insertion order.
    pub fn children(&self) -> impl Iterator<Item = &ManagedProcess> {
        self.children.iter()
    }

    /// Decides whether a navigation from `current` needs a new child.
    pub fn plan_navigation(&self, current: &SiteInstance, target: &SiteInstance) -> NavigationPlan {
        match self.policy.decide(current, target) {
            IsolationDecision::MayShare => NavigationPlan::ReuseCurrent,
            IsolationDecision::MustNotShare(reason) => NavigationPlan::NewChild(reason),
        }
    }

    /// Decides how `site` would be placed in the current pool without spawning.
    pub fn placement_for(&self, site: &SiteInstance) -> Placement {
        if let Some(child) = self
            .children
            .iter()
            .find(|child| &child.process_key == site.process_key())
        {
            return Placement::Reuse {
                child_id: child.child_id,
            };
        }
        if self.options.allow_coalescing {
            if let Some(child) = self
                .children
                .iter()
                .find(|child| self.policy.decide(&child.site, site).is_may_share())
            {
                return Placement::Reuse {
                    child_id: child.child_id,
                };
            }
        }
        Placement::Spawn
    }

    /// Ensures a child exists for `site`, spawning one if required.
    ///
    /// Reuse refreshes LRU recency. A spawn that would exceed the bound first
    /// kills and removes the least-recently-used child.
    ///
    /// # Fail-closed enforcement gate
    ///
    /// If an enforcement mode other than [`EnforcementMode::Off`] is set, the
    /// request is validated first with [`require_enforceable`]; when it cannot
    /// be applied (unsupported platform, or no backend in this build) the call
    /// returns [`SupervisorError::SandboxUnsupported`] and **no child is
    /// spawned** — neither a new child nor a pooled child is used, so an
    /// enforcement request can never silently serve an unenforced process.
    /// With the default [`EnforcementMode::Off`], behavior is unchanged.
    pub fn ensure_child(&mut self, site: &SiteInstance) -> Result<u64, SupervisorError> {
        // Platform detection always succeeds on the three supported OSes. The
        // fallback is a non-Windows platform on purpose: on a target this
        // crate has no mapping for, `JobLimits` therefore fails closed instead
        // of being assumed supported.
        let host_platform = Platform::detect_or(Platform::Linux);
        require_enforceable(self.enforcement_mode, host_platform)
            .map_err(SupervisorError::SandboxUnsupported)?;

        if let Placement::Reuse { child_id } = self.placement_for(site) {
            self.touch(child_id);
            return Ok(child_id);
        }

        let child_id = self.next_child_id;
        self.next_child_id = self
            .next_child_id
            .checked_add(1)
            .ok_or(SupervisorError::ChildIdExhausted)?;
        let mut spec = ChildSpec::new(
            self.binary_path.clone(),
            child_id,
            site.process_key().clone(),
            site.clone(),
            // Default plan when no template is installed. On the three
            // supported OSes detection always succeeds; the fallback only
            // labels inert data on unsupported targets.
            SandboxPlan::for_platform(host_platform),
        );
        if let Some(template) = &self.process_template {
            spec = spec
                .with_process_config(template)
                .map_err(SupervisorError::InvalidProcessTemplate)?;
        }
        let handle = self.factory.spawn(&spec)?;

        if self.children.len() >= self.options.max_children {
            let victim = self
                .children
                .iter()
                .enumerate()
                .min_by_key(|(_, child)| child.last_used)
                .map(|(index, _)| index);
            if let Some(index) = victim {
                let mut removed = self.children.remove(index);
                let _ = removed.channel.child_mut().kill();
            }
        }

        self.clock = self.clock.wrapping_add(1);
        let channel = IpcChannel::new(handle, self.options.frame_cap, self.options.timeout);
        self.children.push(ManagedProcess {
            child_id,
            process_key: spec.process_key,
            site: spec.site,
            channel,
            last_used: self.clock,
        });
        Ok(child_id)
    }

    fn touch(&mut self, child_id: u64) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(index) = self.index_of(child_id) {
            self.children[index].last_used = self.clock;
        }
    }

    fn index_of(&self, child_id: u64) -> Option<usize> {
        self.children
            .iter()
            .position(|child| child.child_id == child_id)
    }

    /// Registers (or replaces) an attestation keyed by its process key.
    pub fn register_attestation(&mut self, attestation: ProcessCapabilityAttestation) {
        self.attestations
            .insert(attestation.process_key().as_str().to_string(), attestation);
    }

    /// Looks up a registered attestation by process key.
    pub fn attestation_for(
        &self,
        process_key: &ProcessKey,
    ) -> Option<&ProcessCapabilityAttestation> {
        self.attestations.get(process_key.as_str())
    }

    /// Read-only audit log of send attempts, in sequence order.
    ///
    /// Exactly one record is appended per [`Self::send`],
    /// [`Self::dispatch`] or [`Self::dispatch_with_attestation`] attempt,
    /// whether the attestation gate allowed or denied it. `recv` is not a
    /// send attempt and is not recorded. Records carry monotonic sequence
    /// numbers only; no wall-clock time is read.
    pub fn audit_log(&self) -> &[SendAuditRecord] {
        &self.audit_records
    }

    fn record_send_decision(
        &mut self,
        child_id: u64,
        decision: SendDecision,
        reason: SendAuditReason,
    ) {
        let sequence = self.next_audit_sequence;
        self.next_audit_sequence = self.next_audit_sequence.saturating_add(1);
        self.audit_records.push(SendAuditRecord {
            sequence,
            child_id,
            decision,
            reason,
        });
    }

    /// Resolves the target child's key and its registered attestation,
    /// auditing (once) and failing before any gate check when the child is
    /// unknown or no attestation is registered for its key.
    fn resolve_registered_attestation(
        &mut self,
        child_id: u64,
    ) -> Result<(ProcessKey, ProcessCapabilityAttestation), SupervisorError> {
        let Some(index) = self.index_of(child_id) else {
            self.record_send_decision(child_id, SendDecision::Deny, SendAuditReason::NoSuchChild);
            return Err(SupervisorError::NoSuchChild(child_id));
        };
        let process_key = self.children[index].process_key.clone();
        let Some(attestation) = self.attestations.get(process_key.as_str()).cloned() else {
            self.record_send_decision(
                child_id,
                SendDecision::Deny,
                SendAuditReason::AttestationMissing,
            );
            return Err(SupervisorError::AttestationMissing {
                process_key: process_key.as_str().to_string(),
            });
        };
        Ok((process_key, attestation))
    }

    /// Runs the attestation gate shared by `send`/`dispatch`, appending
    /// exactly one audit record. On denial no bytes have been written (the
    /// caller has not touched the channel yet) and the returned error is the
    /// same typed error `dispatch` has always produced.
    fn gate_attestation(
        &mut self,
        child_id: u64,
        process_key: &ProcessKey,
        attestation: &ProcessCapabilityAttestation,
        request: &IpcRequest,
    ) -> Result<(), SupervisorError> {
        if attestation.process_key() != process_key {
            self.record_send_decision(
                child_id,
                SendDecision::Deny,
                SendAuditReason::ProcessKeyMismatch,
            );
            return Err(SupervisorError::AttestationDenied {
                process_key: process_key.as_str().to_string(),
                reason: AttestationDecision::Deny(AttestationDeny::ProcessKeyMismatch {
                    expected: attestation.process_key().clone(),
                    actual: process_key.clone(),
                })
                .to_string(),
            });
        }
        if request.process_key != process_key.as_str() {
            self.record_send_decision(
                child_id,
                SendDecision::Deny,
                SendAuditReason::RequestProcessKeyMismatch,
            );
            return Err(SupervisorError::AttestationDenied {
                process_key: process_key.as_str().to_string(),
                reason: "request process key does not match target child".to_string(),
            });
        }
        if let AttestationDecision::Deny(reason) =
            attestation.check_strings(process_key, &request.origin, &request.operation)
        {
            self.record_send_decision(
                child_id,
                SendDecision::Deny,
                SendAuditReason::AttestationDenied(reason.clone()),
            );
            return Err(SupervisorError::AttestationDenied {
                process_key: process_key.as_str().to_string(),
                reason: reason.to_string(),
            });
        }
        self.record_send_decision(child_id, SendDecision::Allow, SendAuditReason::Attested);
        Ok(())
    }

    /// Sends a request to a specific child, gated by its registered
    /// attestation.
    ///
    /// The gate runs **before** any bytes are written and refuses (with zero
    /// bytes written to the child) when the target child has no valid
    /// attestation for this request: no attestation registered for the
    /// child's process key ([`SupervisorError::AttestationMissing`]), or the
    /// registered attestation's process key, the request's process key, or
    /// `check_strings` denies the origin/operation
    /// ([`SupervisorError::AttestationDenied`]). The attestation model has
    /// no expired/revoked states, so there is nothing of that kind to check.
    /// Attested sends behave exactly as before: the framed request is
    /// written to the child's stdin and no response is read here (see
    /// [`Self::dispatch`] for the round-trip form).
    ///
    /// Every attempt, allowed or denied, appends one record to
    /// [`Self::audit_log`].
    pub fn send(&mut self, child_id: u64, request: &IpcRequest) -> Result<(), SupervisorError> {
        let (process_key, attestation) = self.resolve_registered_attestation(child_id)?;
        self.gate_attestation(child_id, &process_key, &attestation, request)?;
        let index = self
            .index_of(child_id)
            .ok_or(SupervisorError::NoSuchChild(child_id))?;
        self.children[index].channel.send(request)?;
        Ok(())
    }

    /// Receives one response from a specific child.
    pub fn recv(&mut self, child_id: u64) -> Result<IpcResponse, SupervisorError> {
        let index = self
            .index_of(child_id)
            .ok_or(SupervisorError::NoSuchChild(child_id))?;
        Ok(self.children[index].channel.recv()?)
    }

    /// Dispatches a request to a child, enforcing its registered attestation
    /// **before** any bytes are written.
    ///
    /// The attempt is recorded in [`Self::audit_log`] exactly once, as for
    /// [`Self::send`]; a denied dispatch writes nothing to the child.
    pub fn dispatch(
        &mut self,
        child_id: u64,
        request: &IpcRequest,
    ) -> Result<IpcResponse, SupervisorError> {
        let (process_key, attestation) = self.resolve_registered_attestation(child_id)?;
        self.dispatch_checked(child_id, &process_key, &attestation, request)
    }

    /// Like [`Self::dispatch`] but with an explicitly supplied attestation.
    ///
    /// The attestation's process key must still match the target child, so a
    /// caller cannot replay a grant from a different process. The attempt is
    /// recorded in [`Self::audit_log`] exactly once.
    pub fn dispatch_with_attestation(
        &mut self,
        child_id: u64,
        request: &IpcRequest,
        attestation: &ProcessCapabilityAttestation,
    ) -> Result<IpcResponse, SupervisorError> {
        let Some(index) = self.index_of(child_id) else {
            self.record_send_decision(child_id, SendDecision::Deny, SendAuditReason::NoSuchChild);
            return Err(SupervisorError::NoSuchChild(child_id));
        };
        let process_key = self.children[index].process_key.clone();
        self.dispatch_checked(child_id, &process_key, attestation, request)
    }

    fn dispatch_checked(
        &mut self,
        child_id: u64,
        process_key: &ProcessKey,
        attestation: &ProcessCapabilityAttestation,
        request: &IpcRequest,
    ) -> Result<IpcResponse, SupervisorError> {
        self.gate_attestation(child_id, process_key, attestation, request)?;
        let index = self
            .index_of(child_id)
            .ok_or(SupervisorError::NoSuchChild(child_id))?;
        Ok(self.children[index].channel.call(request)?)
    }

    /// Terminates one child and removes it from the pool.
    pub fn kill_child(&mut self, child_id: u64) -> Result<(), SupervisorError> {
        let index = self
            .index_of(child_id)
            .ok_or(SupervisorError::NoSuchChild(child_id))?;
        let mut child = self.children.remove(index);
        child.channel.child_mut().kill()?;
        Ok(())
    }

    /// Terminates and clears every child.
    pub fn shutdown(&mut self) {
        for child in &mut self.children {
            let _ = child.channel.child_mut().kill();
        }
        self.children.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{encode_request, PumpOutcome, ResponseStatus};
    use gudea_security::{Operation, Origin, SiteIsolationPolicy};

    fn site(url: &str) -> SiteInstance {
        SiteInstance::for_origin(Origin::parse(url).unwrap())
    }

    fn cap() -> FrameCap {
        FrameCap::new(4096).unwrap()
    }

    fn options(max_children: usize) -> SupervisorOptions {
        SupervisorOptions {
            max_children,
            frame_cap: cap(),
            timeout: IpcTimeout::from_millis(200),
            allow_coalescing: false,
        }
    }

    fn supervisor<F: ChildFactory + 'static>(
        factory: F,
        policy: SiteIsolationPolicy,
        opts: SupervisorOptions,
    ) -> ProcessSupervisor {
        ProcessSupervisor::new("/fake/gudea", Box::new(factory), policy, opts).unwrap()
    }

    fn request_for(
        child_id: u64,
        target: &SiteInstance,
        operation: &str,
        origin: &str,
    ) -> IpcRequest {
        IpcRequest {
            request_id: 100,
            child_id,
            process_key: target.process_key().as_str().to_string(),
            operation: operation.to_string(),
            origin: origin.to_string(),
            token_id: 5,
            payload: "ping".to_string(),
        }
    }

    fn attestation_for(
        target: &SiteInstance,
        operations: &[Operation],
    ) -> ProcessCapabilityAttestation {
        ProcessCapabilityAttestation::new(target.process_key().clone())
            .grant(target.origin_tuple().unwrap(), operations)
    }

    fn fake_child(id: u64) -> FakeChild {
        FakeChild::new(
            id,
            Rc::new(echo_responder),
            cap(),
            Rc::new(RefCell::new(Vec::new())),
        )
    }

    #[test]
    fn child_spec_generates_child_mode_arguments() {
        let target = site("https://example.com");
        let key = target.process_key().clone();
        let spec = ChildSpec {
            binary_path: PathBuf::from("/bin/gudea"),
            child_id: 9,
            process_key: key,
            site: target,
            env: EnvPolicy::Empty,
            working_dir: None,
            limits: ResourceLimits::none(),
            plan: SandboxPlan::for_platform(crate::platform::Platform::Linux),
        };
        assert_eq!(spec.argv(), vec!["--child-mode", "9"]);
        assert_eq!(spec.binary_path, PathBuf::from("/bin/gudea"));
    }

    #[test]
    fn child_spec_new_is_deny_by_default() {
        let target = site("https://example.com");
        let spec = ChildSpec::new(
            "/bin/gudea",
            3,
            target.process_key().clone(),
            target,
            SandboxPlan::for_platform(crate::platform::Platform::Windows),
        );
        assert_eq!(spec.env, EnvPolicy::Empty);
        assert_eq!(spec.working_dir, None);
        assert!(spec.limits.is_empty());
        assert_eq!(spec.plan.platform(), crate::platform::Platform::Windows);
        assert!(!spec.plan.is_enforced());
    }

    #[test]
    fn child_spec_with_process_config_copies_launch_shaping() {
        let target = site("https://example.com");
        let mut env = EnvPolicy::allow_list();
        env.allow("GUDEA_PROFILE").unwrap();
        let config = ProcessConfig::new(
            crate::platform::Platform::Windows,
            &["/bin/gudea", "--child-mode", "0"],
        )
        .unwrap()
        .with_env(env)
        .with_working_dir("/srv/gudea-child")
        .with_limits(ResourceLimits::none().with_max_memory_bytes(4096));
        let spec = ChildSpec::new(
            "/bin/gudea",
            7,
            target.process_key().clone(),
            target,
            SandboxPlan::for_platform(crate::platform::Platform::Linux),
        )
        .with_process_config(&config)
        .unwrap();
        assert_eq!(spec.env, config.env().clone());
        assert_eq!(spec.working_dir.as_deref(), config.working_dir());
        assert_eq!(spec.limits, *config.limits());
        assert_eq!(spec.plan, *config.plan());
        // argv stays the child-mode contract, never the template's argv.
        assert_eq!(spec.argv(), vec!["--child-mode", "7"]);
    }

    #[test]
    fn supervisor_applies_process_template_to_spawned_specs() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let mut env = EnvPolicy::allow_list();
        env.allow("ONLY_THIS").unwrap();
        let template = ProcessConfig::new(crate::platform::Platform::Linux, &["/fake/gudea"])
            .unwrap()
            .with_env(env)
            .with_working_dir("/tmp/child")
            .with_limits(ResourceLimits::none().with_max_cpu_seconds(30));
        supervisor
            .set_process_template(Some(template.clone()))
            .unwrap();
        assert_eq!(supervisor.process_template(), Some(&template));

        let target = site("https://example.com");
        supervisor.ensure_child(&target).unwrap();
        let specs = factory.borrow().spawned_specs().to_vec();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].env, *template.env());
        assert_eq!(specs[0].working_dir.as_deref(), template.working_dir());
        assert_eq!(specs[0].limits, *template.limits());
        assert_eq!(specs[0].plan, *template.plan());
    }

    #[test]
    fn supervisor_rejects_invalid_process_template_and_retains_previous() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let good = ProcessConfig::new(crate::platform::Platform::Linux, &["/fake/gudea"]).unwrap();
        supervisor.set_process_template(Some(good.clone())).unwrap();
        // A config with a NUL-bearing working dir fails validation.
        let bad = ProcessConfig::new(crate::platform::Platform::Linux, &["/fake/gudea"])
            .unwrap()
            .with_working_dir("bad\0path");
        let err = supervisor.set_process_template(Some(bad)).unwrap_err();
        assert!(matches!(
            err,
            SupervisorError::InvalidProcessTemplate(ProcessConfigError::InvalidArgument { .. })
        ));
        assert_eq!(supervisor.process_template(), Some(&good));
        // Clearing works.
        supervisor.set_process_template(None).unwrap();
        assert_eq!(supervisor.process_template(), None);
    }

    #[test]
    fn supervisor_defaults_to_off_enforcement_and_still_spawns() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        // Off is the default and stays bit-identical to the previous behavior.
        assert_eq!(supervisor.enforcement_mode(), EnforcementMode::Off);
        supervisor.set_enforcement_mode(EnforcementMode::Off);
        assert_eq!(supervisor.enforcement_mode(), EnforcementMode::Off);
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.com"))
                .unwrap(),
            1
        );
        assert_eq!(supervisor.child_count(), 1);
        assert_eq!(factory.borrow().spawned_count(), 1);
    }

    #[test]
    fn supervisor_with_job_limits_spawns_nothing_and_fails_closed() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        supervisor.set_enforcement_mode(EnforcementMode::JobLimits);
        assert_eq!(supervisor.enforcement_mode(), EnforcementMode::JobLimits);

        let first = supervisor.ensure_child(&site("https://example.com"));
        let Err(SupervisorError::SandboxUnsupported(error)) = first else {
            panic!("JobLimits must fail closed before spawning, got {first:?}");
        };
        // Deterministic on every OS: Windows reports "no backend", Linux and
        // macOS report "unsupported"; both refuse before any spawn.
        assert!(error.to_string().contains("job-limits"), "got {error}");
        assert!(
            error.to_string().contains("no OS enforcement applied"),
            "got {error}"
        );

        // A second site is refused the same way; nothing is ever spawned.
        assert!(matches!(
            supervisor.ensure_child(&site("https://example.org")),
            Err(SupervisorError::SandboxUnsupported(_))
        ));
        assert_eq!(factory.borrow().spawned_count(), 0);
        assert!(factory.borrow().spawned_specs().is_empty());
        assert_eq!(supervisor.child_count(), 0);
    }

    #[test]
    fn job_limits_request_refuses_reuse_of_an_existing_child() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        assert_eq!(supervisor.ensure_child(&target).unwrap(), 1);
        assert_eq!(supervisor.child_count(), 1);

        // Requesting enforcement afterwards cannot retroactively enforce the
        // pooled child, so even a reuse placement is refused: the request must
        // never be satisfied silently by an unenforced process.
        supervisor.set_enforcement_mode(EnforcementMode::JobLimits);
        assert!(matches!(
            supervisor.ensure_child(&target),
            Err(SupervisorError::SandboxUnsupported(_))
        ));
        assert_eq!(supervisor.child_count(), 1);
        assert_eq!(factory.borrow().spawned_count(), 1);
    }

    #[test]
    fn sandbox_unsupported_error_says_no_child_was_spawned() {
        let message =
            SupervisorError::SandboxUnsupported(crate::sandbox::SandboxError::NoBackend {
                mode: EnforcementMode::JobLimits,
            })
            .to_string();
        assert!(message.contains("no child spawned"), "got {message}");
    }

    #[test]
    fn resolve_child_env_obeys_policies() {
        let parent = |key: &str| match key {
            "HOME" => Some(std::ffi::OsString::from("/home/test")),
            "PATH" => Some(std::ffi::OsString::from("/usr/bin")),
            _ => None,
        };
        // Empty: nothing passes.
        assert_eq!(resolve_child_env(&EnvPolicy::Empty, &parent), Some(vec![]));
        // AllowList: only listed + present keys pass; absent listed keys are
        // omitted rather than invented.
        let mut allow = EnvPolicy::allow_list();
        allow.allow("HOME").unwrap();
        allow.allow("MISSING").unwrap();
        assert_eq!(
            resolve_child_env(&allow, &parent),
            Some(vec![(
                std::ffi::OsString::from("HOME"),
                std::ffi::OsString::from("/home/test"),
            )])
        );
        // InheritAll: None means "leave the environment untouched".
        assert_eq!(resolve_child_env(&EnvPolicy::InheritAll, &parent), None);
    }

    #[test]
    fn supervisor_spawns_child_with_child_mode_contract() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        assert_eq!(id, 1);
        assert_eq!(supervisor.child_count(), 1);
        let specs = factory.borrow().spawned_specs().to_vec();
        assert_eq!(specs[0].child_id, 1);
        assert_eq!(specs[0].argv(), vec!["--child-mode", "1"]);
        assert_eq!(specs[0].binary_path, PathBuf::from("/fake/gudea"));
        assert_eq!(specs[0].process_key, *target.process_key());
    }

    #[test]
    fn ensure_child_reuses_same_process_key() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let first = site("https://example.com/a");
        let second = site("https://example.com/b");
        assert_eq!(supervisor.ensure_child(&first).unwrap(), 1);
        assert_eq!(supervisor.ensure_child(&second).unwrap(), 1);
        assert_eq!(supervisor.child_count(), 1);
        assert_eq!(factory.borrow().spawned_count(), 1);
    }

    #[test]
    fn distinct_sites_get_distinct_children() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.com"))
                .unwrap(),
            1
        );
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.org"))
                .unwrap(),
            2
        );
        assert_eq!(supervisor.child_count(), 2);
    }

    #[test]
    fn navigation_plan_follows_isolation_policy() {
        let supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        assert_eq!(
            supervisor.plan_navigation(
                &site("https://example.com/a"),
                &site("https://example.com/b")
            ),
            NavigationPlan::ReuseCurrent
        );
        assert_eq!(
            supervisor.plan_navigation(&site("https://example.com"), &site("https://example.org")),
            NavigationPlan::NewChild(IsolationReason::CrossSite)
        );
        assert_eq!(
            supervisor.plan_navigation(
                &site("https://news.example.com"),
                &site("https://shop.example.com")
            ),
            NavigationPlan::NewChild(IsolationReason::DifferentOrigin)
        );
    }

    #[test]
    fn permissive_policy_with_coalescing_reuses_shareable_child() {
        let policy = SiteIsolationPolicy::permissive();
        let opts = SupervisorOptions {
            allow_coalescing: true,
            ..options(4)
        };
        let mut supervisor = supervisor(FakeChildFactory::new(), policy, opts);
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.com"))
                .unwrap(),
            1
        );
        assert_eq!(
            supervisor
                .ensure_child(&site("https://unrelated.test:8443"))
                .unwrap(),
            1
        );
        assert_eq!(supervisor.child_count(), 1);
    }

    #[test]
    fn strict_policy_prevents_coalescing_even_when_enabled() {
        let opts = SupervisorOptions {
            allow_coalescing: true,
            ..options(4)
        };
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            opts,
        );
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.com"))
                .unwrap(),
            1
        );
        assert_eq!(
            supervisor
                .ensure_child(&site("https://example.org"))
                .unwrap(),
            2
        );
        assert_eq!(supervisor.child_count(), 2);
    }

    #[test]
    fn pool_evicts_least_recently_used_child_when_full() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(2),
        );
        let a = site("https://a.example");
        let b = site("https://b.example");
        let c = site("https://c.example");
        assert_eq!(supervisor.ensure_child(&a).unwrap(), 1);
        assert_eq!(supervisor.ensure_child(&b).unwrap(), 2);
        // Touch A so B becomes the least-recently-used child.
        assert_eq!(supervisor.ensure_child(&a).unwrap(), 1);
        assert_eq!(supervisor.ensure_child(&c).unwrap(), 3);
        assert_eq!(supervisor.child_count(), 2);
        assert!(supervisor.children().any(|child| child.child_id() == 1));
        assert!(supervisor.children().any(|child| child.child_id() == 3));
        assert_eq!(supervisor.recv(2), Err(SupervisorError::NoSuchChild(2)));
        assert_eq!(factory.borrow().killed_ids(), vec![2]);
        // Factory indices are spawn-order: index 0 is child 1, index 1 is 2.
        assert_eq!(factory.borrow().is_alive(0), Some(true));
        assert_eq!(factory.borrow().is_alive(1), Some(false));
    }

    #[test]
    fn dispatch_requires_registered_attestation() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        let request = request_for(id, &target, "read-dom", "https://example.com");
        assert_eq!(
            supervisor.dispatch(id, &request),
            Err(SupervisorError::AttestationMissing {
                process_key: target.process_key().as_str().to_string(),
            })
        );
    }

    #[test]
    fn dispatch_checks_attestation_then_round_trips_through_fake_child() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        let request = request_for(id, &target, "read-dom", "https://example.com");
        let response = supervisor.dispatch(id, &request).unwrap();
        assert_eq!(response.request_id, 100);
        assert_eq!(response.child_id, id);
        assert_eq!(response.status, ResponseStatus::Ok);
        assert_eq!(response.payload, "ping");
    }

    #[test]
    fn dispatch_denies_unattested_operation_without_writing_bytes() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        let request = request_for(id, &target, "file-write", "https://example.com");
        assert!(matches!(
            supervisor.dispatch(id, &request),
            Err(SupervisorError::AttestationDenied { .. })
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));
    }

    #[test]
    fn dispatch_with_explicit_attestation_uses_explicit_grant() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        let attestation = attestation_for(&target, &[Operation::NetworkFetch]);
        let request = request_for(id, &target, "network-fetch", "https://example.com");
        assert!(supervisor
            .dispatch_with_attestation(id, &request, &attestation)
            .is_ok());
    }

    #[test]
    fn explicit_attestation_from_another_process_key_is_denied() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let other = site("https://example.org");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.ensure_child(&other).unwrap();
        let foreign = attestation_for(&other, &[Operation::ReadDom]);
        let request = request_for(id, &target, "read-dom", "https://example.com");
        assert!(matches!(
            supervisor.dispatch_with_attestation(id, &request, &foreign),
            Err(SupervisorError::AttestationDenied { reason, .. })
                if reason.contains("process key mismatch")
        ));
    }

    #[test]
    fn request_naming_a_different_process_key_is_denied() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let other = site("https://example.org");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        let mut request = request_for(id, &target, "read-dom", "https://example.com");
        request.process_key = other.process_key().as_str().to_string();
        assert!(matches!(
            supervisor.dispatch(id, &request),
            Err(SupervisorError::AttestationDenied { .. })
        ));
    }

    #[test]
    fn fake_child_echoes_payload_and_tracks_liveness() {
        let mut channel = IpcChannel::new(Box::new(fake_child(11)), cap(), IpcTimeout::default());
        let target = site("https://example.com");
        let request = request_for(11, &target, "read-dom", "https://example.com");
        let response = channel.call(&request).unwrap();
        assert_eq!(response.payload, "ping");
        assert_eq!(channel.child_id(), 11);
        assert!(channel.child_mut().is_alive());
        channel.child_mut().kill().unwrap();
        assert!(!channel.child_mut().is_alive());
    }

    #[test]
    fn fake_child_handles_fragmented_frame_writes() {
        let child = fake_child(12);
        let mut channel = IpcChannel::new(Box::new(child), cap(), IpcTimeout::from_millis(5));
        let target = site("https://example.com");
        let request = request_for(12, &target, "read-dom", "https://example.com");
        let wire = encode_request(&request, cap()).unwrap();
        let split = wire.len() / 2;
        channel
            .child_mut()
            .stdin()
            .write_all(&wire[..split])
            .unwrap();
        assert_eq!(
            channel.recv().err(),
            Some(IpcError::Timeout { budget_ms: 5 })
        );
        channel
            .child_mut()
            .stdin()
            .write_all(&wire[split..])
            .unwrap();
        let response = channel.recv().unwrap();
        assert_eq!(response.payload, "ping");
    }

    #[test]
    fn silent_fake_child_produces_timeout_budget_error() {
        let factory = FakeChildFactory::silent();
        let opts = SupervisorOptions {
            timeout: IpcTimeout::from_millis(5),
            ..options(4)
        };
        let mut supervisor = supervisor(factory, SiteIsolationPolicy::default(), opts);
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        let request = request_for(id, &target, "read-dom", "https://example.com");
        assert_eq!(
            supervisor.dispatch(id, &request),
            Err(SupervisorError::Ipc(IpcError::Timeout { budget_ms: 5 }))
        );
    }

    #[test]
    fn eof_from_fake_child_is_reported() {
        let mut child = fake_child(13);
        child.set_eof(true);
        let mut channel = IpcChannel::new(Box::new(child), cap(), IpcTimeout::from_millis(5));
        assert_eq!(channel.recv(), Err(IpcError::ChildEof));
    }

    #[test]
    fn explicit_pump_decodes_preloaded_response() {
        let child = fake_child(14);
        let expected = IpcResponse {
            request_id: 55,
            child_id: 14,
            status: ResponseStatus::Denied,
            reason: "policy".to_string(),
            payload: String::new(),
        };
        child.preload_response(&expected, cap()).unwrap();
        assert!(child.queued_output() > 0);
        let mut channel = IpcChannel::new(Box::new(child), cap(), IpcTimeout::default());
        assert_eq!(channel.pump_once().unwrap(), PumpOutcome::Message(expected));
        assert_eq!(channel.buffered_bytes(), 0);
    }

    #[test]
    fn supervisor_reports_unknown_child_ids() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let request = request_for(99, &target, "read-dom", "https://example.com");
        assert_eq!(
            supervisor.send(99, &request),
            Err(SupervisorError::NoSuchChild(99))
        );
        assert_eq!(supervisor.recv(99), Err(SupervisorError::NoSuchChild(99)));
        assert_eq!(
            supervisor.kill_child(99),
            Err(SupervisorError::NoSuchChild(99))
        );
    }

    #[test]
    fn supervisor_validates_its_configuration() {
        assert!(matches!(
            ProcessSupervisor::new(
                "",
                Box::new(FakeChildFactory::new()),
                SiteIsolationPolicy::default(),
                options(4)
            ),
            Err(SupervisorError::EmptyBinaryPath)
        ));
        assert!(matches!(
            ProcessSupervisor::new(
                "/fake/gudea",
                Box::new(FakeChildFactory::new()),
                SiteIsolationPolicy::default(),
                options(0)
            ),
            Err(SupervisorError::InvalidMaxChildren)
        ));
    }

    #[test]
    fn shutdown_kills_every_child() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        supervisor.ensure_child(&site("https://a.example")).unwrap();
        supervisor.ensure_child(&site("https://b.example")).unwrap();
        supervisor.shutdown();
        assert_eq!(supervisor.child_count(), 0);
        assert_eq!(factory.borrow().killed_ids(), vec![1, 2]);
    }

    #[test]
    fn send_without_attestation_is_denied_writes_nothing_and_audits() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        assert!(supervisor.audit_log().is_empty());
        let request = request_for(id, &target, "read-dom", "https://example.com");
        assert_eq!(
            supervisor.send(id, &request),
            Err(SupervisorError::AttestationMissing {
                process_key: target.process_key().as_str().to_string(),
            })
        );
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));
        assert_eq!(
            supervisor.audit_log(),
            &[SendAuditRecord {
                sequence: 1,
                child_id: id,
                decision: SendDecision::Deny,
                reason: SendAuditReason::AttestationMissing,
            }]
        );
        assert!(supervisor.audit_log()[0].is_denied());
    }

    #[test]
    fn send_with_attestation_writes_and_audits_allow() {
        let mut supervisor = supervisor(
            FakeChildFactory::new(),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        let request = request_for(id, &target, "read-dom", "https://example.com");
        supervisor.send(id, &request).unwrap();
        // The attested send really reached the fake child: it echoed back.
        let response = supervisor.recv(id).unwrap();
        assert_eq!(response.child_id, id);
        assert_eq!(response.payload, "ping");
        assert_eq!(
            supervisor.audit_log(),
            &[SendAuditRecord {
                sequence: 1,
                child_id: id,
                decision: SendDecision::Allow,
                reason: SendAuditReason::Attested,
            }]
        );
        assert!(supervisor.audit_log()[0].is_allowed());
    }

    #[test]
    fn send_denies_unattested_operation_and_wrong_request_key_without_writing() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let other = site("https://example.org");
        let id = supervisor.ensure_child(&target).unwrap();
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));

        let bad_operation = request_for(id, &target, "file-write", "https://example.com");
        assert!(matches!(
            supervisor.send(id, &bad_operation),
            Err(SupervisorError::AttestationDenied { .. })
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));

        let mut wrong_key = request_for(id, &target, "read-dom", "https://example.com");
        wrong_key.process_key = other.process_key().as_str().to_string();
        assert!(matches!(
            supervisor.send(id, &wrong_key),
            Err(SupervisorError::AttestationDenied { .. })
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));

        assert_eq!(
            supervisor.audit_log(),
            &[
                SendAuditRecord {
                    sequence: 1,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::AttestationDenied(
                        AttestationDeny::OperationNotAttested {
                            process_key: target.process_key().clone(),
                            origin: "https://example.com".to_string(),
                            operation: Operation::FileWrite,
                        },
                    ),
                },
                SendAuditRecord {
                    sequence: 2,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::RequestProcessKeyMismatch,
                },
            ]
        );
    }

    #[test]
    fn denied_then_attested_then_allowed_send_flow_audits_in_sequence_order() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let id = supervisor.ensure_child(&target).unwrap();
        let request = request_for(id, &target, "read-dom", "https://example.com");

        // 1. No attestation registered yet: denied, nothing written.
        assert!(matches!(
            supervisor.send(id, &request),
            Err(SupervisorError::AttestationMissing { .. })
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));

        // 2. An attestation that grants nothing is still a denial.
        supervisor.register_attestation(ProcessCapabilityAttestation::new(
            target.process_key().clone(),
        ));
        assert!(matches!(
            supervisor.send(id, &request),
            Err(SupervisorError::AttestationDenied { .. })
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));

        // 3. Attesting after spawn allows the same request through.
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        supervisor.send(id, &request).unwrap();
        assert_eq!(supervisor.recv(id).unwrap().payload, "ping");

        // 4. An attempt at an unknown child is also audited, as a denial.
        assert_eq!(
            supervisor.send(99, &request),
            Err(SupervisorError::NoSuchChild(99))
        );

        let log = supervisor.audit_log();
        assert_eq!(
            log,
            &[
                SendAuditRecord {
                    sequence: 1,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::AttestationMissing,
                },
                SendAuditRecord {
                    sequence: 2,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::AttestationDenied(AttestationDeny::NoGrant {
                        process_key: target.process_key().clone(),
                        origin: "https://example.com".to_string(),
                    }),
                },
                SendAuditRecord {
                    sequence: 3,
                    child_id: id,
                    decision: SendDecision::Allow,
                    reason: SendAuditReason::Attested,
                },
                SendAuditRecord {
                    sequence: 4,
                    child_id: 99,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::NoSuchChild,
                },
            ]
        );
        // Sequence numbers are strictly monotonic in log order.
        for pair in log.windows(2) {
            assert!(pair[0].sequence < pair[1].sequence, "{log:?}");
        }
        assert_eq!(SendDecision::Allow.as_str(), "allow");
        assert_eq!(
            SendAuditReason::AttestationMissing.to_string(),
            "attestation-missing"
        );
    }

    #[test]
    fn dispatch_attempts_append_exactly_one_audit_record_each() {
        let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
        let mut supervisor = supervisor(
            Rc::clone(&factory),
            SiteIsolationPolicy::default(),
            options(4),
        );
        let target = site("https://example.com");
        let other = site("https://example.org");
        let id = supervisor.ensure_child(&target).unwrap();
        let request = request_for(id, &target, "read-dom", "https://example.com");

        // dispatch with no registered attestation: denied, audited once.
        assert!(matches!(
            supervisor.dispatch(id, &request),
            Err(SupervisorError::AttestationMissing { .. })
        ));
        // Explicit attestation bound to another process key: audited once.
        let foreign = attestation_for(&other, &[Operation::ReadDom]);
        assert!(matches!(
            supervisor.dispatch_with_attestation(id, &request, &foreign),
            Err(SupervisorError::AttestationDenied { reason, .. })
                if reason.contains("process key mismatch")
        ));
        assert_eq!(factory.borrow().queued_input(0), Some(0));
        assert_eq!(factory.borrow().queued_output(0), Some(0));

        // Registered attestation: allowed round trip, audited once.
        supervisor.register_attestation(attestation_for(&target, &[Operation::ReadDom]));
        assert_eq!(supervisor.dispatch(id, &request).unwrap().payload, "ping");

        assert_eq!(
            supervisor.audit_log(),
            &[
                SendAuditRecord {
                    sequence: 1,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::AttestationMissing,
                },
                SendAuditRecord {
                    sequence: 2,
                    child_id: id,
                    decision: SendDecision::Deny,
                    reason: SendAuditReason::ProcessKeyMismatch,
                },
                SendAuditRecord {
                    sequence: 3,
                    child_id: id,
                    decision: SendDecision::Allow,
                    reason: SendAuditReason::Attested,
                },
            ]
        );
    }
}
