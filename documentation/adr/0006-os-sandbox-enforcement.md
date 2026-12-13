# ADR 0006: OS sandbox enforcement — one audited FFI module in `gudea-platform`, Windows-first

- **Status:** Accepted. Phase 1a (plumbing, no FFI) is **Implemented and
  tested**; Phase 1b (Windows Job Object limits behind the seam) and Phase 2
  (AppContainer isolation; Linux/macOS deferred) are **Planned** — not started.
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team
- **Relates to:** [security.md](../security.md) §3 and §8,
  [dependencies.md](../dependencies.md) §3, [ADR 0004](0004-std-only-first-party.md),
  [blueprint b53](../blueprints/b53-security-sandboxing.md).

## Context

`gudea-platform` today is 100% safe Rust with `#![forbid(unsafe_code)]`. It
models per-OS sandbox **plans as data**
(`EnforcementStatus::PlannedNotApplied`, `SandboxPlan::is_enforced()` always
`false`) and runs a real process supervisor over `std::process::Command`, but
it applies **no** OS enforcement. [security.md](../security.md) says so
explicitly: children are not sandboxed, and no Job Objects, AppContainers,
namespaces, seccomp filters or sandbox profiles exist.

That is an honest description of a milestone, not a security posture. Two
pressures now meet:

1. **The threat model needs a real boundary.** [security.md](../security.md) §1
   defends against malicious sites and exploited parsers with per-OS
   sandboxing; site isolation in a process pool is a scheduling and data
   separation device, but a compromised child can still exhaust the machine,
   spawn a fork bomb, or touch anything its user can touch. Only the OS can
   constrain that.
2. **Every enforcement primitive requires FFI.** Win32 Job Objects and
   AppContainer, Linux namespaces/seccomp/landlock, and macOS sandbox profiles
   have no `std`-only API. There is no safe, dependency-free route to any of
   them.

The workspace has carried a zero-`unsafe` invariant, audited by grep and
asserted in [security.md](../security.md) §8. Introducing FFI carelessly would
break that claim silently and leave an unbounded audit surface. Introducing
enforcement and FFI in one change would make review unable to separate "the
seam is right" from "the syscalls are right".

## Decision

1. **Enforcement lives in exactly one audited FFI module inside
   `gudea-platform`**: `crates/gudea-platform/src/sandbox/windows.rs`, with its
   safe parent `crates/gudea-platform/src/sandbox.rs`. No other crate and no
   other module may contain `unsafe` or FFI. Embedders (`gudea-ui`,
   `gudea-browser`, `gudea-tests`) consume safe APIs only.
2. **The crate root changes from `#![forbid(unsafe_code)]` to
   `#![deny(unsafe_code)]`**, with a scoped `#[allow(unsafe_code)]` on the FFI
   module file only. `deny` is required instead of `forbid` because `forbid`
   cannot be overridden by an inner `allow`. Every `unsafe` block/`impl`
   carries a `// SAFETY:` comment, a named reviewer, and a row in the unsafe
   ledger maintained with [security.md](../security.md) §8.
3. **The only external dependency permitted for this is `windows-sys`, with the
   minimal feature set `Win32_System_JobObjects` + `Win32_Foundation`.** Hand-
   written `extern "system"` declarations with manual `#[link]` directives are
   rejected as more unsafe code to review for the same reach. The dependency is
   recorded in [dependencies.md](../dependencies.md) §3 as *Proposed, not
   adopted* until Phase 1b; Phase 1a adds **no** dependency.
4. **Windows first, and limits before isolation.** Phase 1b applies Job Object
   limits (memory, CPU time, process count) — the smallest useful primitive
   with the clearest semantics and the least confusing failure modes. Phase 2
   adds AppContainer isolation (filesystem and network capability restriction).
   **Linux (namespaces, seccomp, landlock) and macOS (sandbox profiles) are
   deferred** until the Windows path has tests proving enforcement is real.
   Supporting three platforms' primitives before any is verified would spread
   the audit surface without producing evidence.
5. **The public claim becomes "zero `unsafe` outside one audited FFI module"**,
   and only after Phase 1b lands together with tests that prove enforcement.
   Until then the existing claim ("zero `unsafe` in first-party code") stands,
   and all documentation must continue to say that children are **not
   sandboxed**.

## Consequences

- **Honest claim rewording.** security.md §8, lib.rs and README-class claims
  move from "zero `unsafe`" to "zero `unsafe` outside one audited FFI module
  (`gudea-platform/src/sandbox/windows.rs`)". The CI grep count must match the
  ledger exactly; an `unsafe` anywhere else fails the build via
  `#![deny(unsafe_code)]`, not just review.
- **`gudea-platform` ceases to be a `forbid(unsafe_code)` crate.** It becomes
  `deny(unsafe_code)` plus exactly one scoped allowance. This is a permanent
  ergonomic and review cost that the whole crate now carries.
- **Supply chain grows on Windows only:** `windows-sys` plus its transitive
  `windows-targets`/arch crates, behind `cfg(windows)`. It needs the standard
  §3 adoption record, `cargo-deny`/`cargo-audit` pass and MSRV check before
  adoption. If adoption is refused, the fallback is in-crate `extern "system"`
  declarations inside the same module: more `unsafe` to review, same boundary.
- **The seam types become public API.** `EnforcementMode`, `AppliedEnforcement`,
  `SandboxError` and `EnforcementBackend` (Phase 1a) are consumed by
  embedders; changing them later is a breaking change.
- **Fail-closed discipline is permanent.** An enforcement request that cannot
  be satisfied must refuse to spawn, never spawn unenforced. Phase 1a already
  implements the gate, so no embedder can depend on a silent no-op.
- **Job Objects are not a complete sandbox.** They bound memory, job CPU time
  and process count for the tree; they do not restrict filesystem or network
  access, and CPU limits are cumulative per job rather than wall-clock. Wall-
  clock handling stays with the supervisor's existing channel timeouts.
  Documentation must state this rather than implying "sandboxed" == "safe".
- **Verification burden shifts.** Tests must prove enforcement (attempt to
  exceed a limit and observe the OS refusal), not merely that a call returned
  `Ok`. Per-OS status remains "not yet verified" until such tests exist, and no
  release claim may precede them.
- **Debugging gets harder:** a constrained child can fail with opaque OS errors
  (`ERROR_COMMITMENT_LIMIT`, terminated-by-job). The `AppliedEnforcement` proof
  value exists so the supervisor can log exactly what was applied.

## Alternatives rejected

1. **Data-only forever — keep plans as data and never enforce.** Rejected: a
   plan cannot stop an exploited renderer. It would leave the §1 threat model
   permanently unanswered and cap the architecture at "isolation-shaped
   scheduling".
2. **Shell out to OS utilities** (`wmic`/PowerShell job objects, `prlimit`,
   `ulimit`, `systemd-run`, `sandbox-exec`, `bwrap`). Rejected: unstructured
   output parsing, TOCTOU races between process start and job assignment,
   identities/arguments leaking on the command line, tool availability varying
   by distribution, and silent failure modes. None can express AppContainer or
   namespace setup correctly.
3. **A separate FFI crate per platform** (e.g. `gudea-sandbox-windows`).
   Rejected for now: multiplies the audit surface and dependency edges for one
   small module. The seam is a trait inside `gudea-platform`. May be revisited
   if the module grows beyond a few hundred lines.
4. **`unsafe` at call sites — let embedders call the OS API.** Rejected: it
   scatters `unsafe` through `gudea-ui`/`gudea-browser`, makes the audit
   unbounded, and lets enforcement be bypassed by any caller.
5. **FFI and enforcement in a single change (skip Phase 1a).** Rejected: review
   cannot separate seam correctness from syscall correctness; the fail-closed
   gate and proof value are testable today with zero `unsafe`, which is exactly
   why they ship first.
6. **Sandbox the whole browser process instead of children.** Rejected: it
   contradicts per-site process isolation and constrains the browser UI itself.
   A per-child job/container is the primitive that matches the architecture.

## Phased plan

### Phase 1a — plumbing without FFI (this change: **Implemented and tested**)

- New safe module `crates/gudea-platform/src/sandbox.rs`:
  `EnforcementMode` (`Off` default, `JobLimits` requested) with stable
  parsing/`Display`; `AppliedEnforcement` proof value with private fields and a
  recording builder that cannot claim a limit it was not told about (an `Off`
  proof refuses applied limits); `SandboxError`; the fail-closed gates
  `require_supported` (platform capability), `require_enforceable` (pre-spawn:
  platform **and** an implementation exists) and `require_applied` (post-spawn:
  the backend's proof must match the request and record an applied limit); the
  `EnforcementBackend` trait and the refusing `UnsupportedBackend`.
- Supervisor wiring: `ProcessSupervisor::set_enforcement_mode`, the gate runs
  **before** any spawn, and `SupervisorError::SandboxUnsupported` reports the
  refusal. `EnforcementMode::Off` is bit-identical to the previous behavior and
  every pre-existing test is unchanged.
- **No `unsafe`, no FFI, no dependency.** Tests: mode parse/`Display`,
  proof-value honesty, per-platform gates, refusing backend, and a supervisor
  that spawns nothing when enforcement is requested.
- Honest state: **no enforcement exists yet**; the gate only refuses requests.

### Phase 1b — Windows Job Object limits behind the seam

- `sandbox/windows.rs` with `#[allow(unsafe_code)]` scoped to that file; crate
  root flips to `#![deny(unsafe_code)]`; ledger row added to security.md §8.
- `windows-sys` with `Win32_System_JobObjects` + `Win32_Foundation` only;
  dependency record in dependencies.md §2 and §3.
- Create a job, set `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` (process memory,
  job CPU time, active process count), assign the post-spawn child handle with
  `AssignProcessToJobObject`, close handles on every path, and return an
  `AppliedEnforcement` describing exactly what was set. The child handle is
  obtained safely through `std::os::windows::io::AsRawHandle`; only the Win32
  calls are `unsafe`.
- Expose the spawned process to the backend: add
  `ChildHandle::child_mut(&mut self) -> Option<&mut std::process::Child>`
  (default `None`; `StdChildHandle` returns `Some`, the in-memory
  `FakeChild` keeps returning `None` so fake children stay unenforced and
  tests stay fail-closed), and let the supervisor own a
  `Box<dyn EnforcementBackend>`; after `spawn` it calls `apply`, then verifies
  the result with the post-spawn gate `require_applied`, and on any error it
  kills the child and returns `SupervisorError::SandboxUnsupported`.
- `is_enforcement_implemented(JobLimits)` becomes `true` on Windows only;
  non-Windows keeps refusing with `SandboxError::Unsupported`.
- Tests must prove enforcement: exceed the memory/process-count limit and
  observe the OS refusal, plus handle-leak and error-path coverage. The
  Phase 1a supervisor test that expects `SandboxUnsupported` is amended for
  Windows to expect a spawned, constrained child.
- Docs: security.md §3/§8 verified claims, dependencies.md §2 rows, lib.rs
  honest-scope rewrite.

### Phase 2 — AppContainer isolation, then Linux/macOS (deferred)

- Windows: restricted token + AppContainer profile + capability SIDs, applying
  filesystem and network capability restrictions on top of the job.
- Linux: `clone` with namespace flags, seccomp-bpf allow-list, landlock.
- macOS: sandbox profile (`sandbox_init`-class APIs) and entitlements.
- Each platform requires its own ADR amendment, dependency row, and per-OS
  verification tests (with documented distro/release variance) before any
  claim is made.

## Related

[security.md](../security.md), [dependencies.md](../dependencies.md),
[ADR 0004](0004-std-only-first-party.md), [architecture.md](../architecture.md),
[status.md](../status.md), [blueprint b53](../blueprints/b53-security-sandboxing.md).
