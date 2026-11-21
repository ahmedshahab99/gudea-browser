# b53 — Security: OS sandboxing strategy

Blueprint for OS-enforced sandboxing of untrusted processes. Companions:
[security.md](../security.md) §3, [architecture.md](../architecture.md) §§4–6.

## 1. Purpose and scope

Rust memory safety does not contain a compromised renderer: it can still reach
files, sockets, or other processes through whatever the OS grants its process.
GUDEA therefore runs web content under the strongest practical per-OS sandbox.
In scope: the OS-agnostic policy model and its compilation, per-OS back ends
(Windows job objects / restricted tokens / AppContainer; Linux namespaces /
seccomp-bpf / Landlock; macOS Seatbelt-style profiles and entitlements),
fail-closed spawn sequencing, post-spawn verification probes, and the
capability handoff to typed IPC. Out of scope: site-isolation assignment (§6),
permission UI, certificate policy, secure storage and updates (security.md
§§5–7, 11). No standard specifies OS sandboxing; boundary semantics come from
the web platform side: WHATWG **HTML Standard** agent clusters (unit of process
assignment), **RFC 6454** (origin model), W3C **Secure Contexts** and
**Permissions** (capability gating), W3C **CSP3** (in-renderer defence),
**RFC 5280** (cert path validation, as a policy input).

## 2. Current status

**Planned — nothing exists.** Verified by reading the workspace (no `cargo`):
`crates/` holds ten crates (`gudea-dom`, `gudea-html`, `gudea-css`,
`gudea-javascript`, `gudea-engine`, `gudea-layout`, `gudea-renderer`,
`gudea-network`, `gudea-storage`, `gudea-tests`); no `gudea-security` or
`gudea-platform` crate exists, and a grep for
`sandbox|AppContainer|seccomp|sandbox_init|job object` over `crates/**/*.rs`
returns no matches. `status.md` lists OS sandboxing as **Planned** with the
rule: no isolation claims before per-OS verification.

## 3. Proposed crate/module layout

| Crate / module | Responsibility |
| --- | --- |
| `gudea-security::sandbox::policy` | OS-agnostic `SandboxPolicy`, `ProcessKind`, tiers |
| `gudea-security::sandbox::compile` | Policy → `OsSandboxSpec`; default-deny resolution |
| `gudea-security::cap` | Capability tokens; deny-by-default IPC dispatch tables |
| `gudea-security::verify` | Probe runner, `VerificationReport` |
| `gudea-platform::sandbox::windows` | Job objects, restricted tokens / AppContainer, integrity level, handle filtering, mitigations — all `unsafe` FFI |
| `gudea-platform::sandbox::linux` | user/mount/pid/net namespaces, `no_new_privs`, seccomp-bpf, Landlock |
| `gudea-platform::sandbox::macos` | Seatbelt-style profiles, entitlements |

Dependency direction (architecture.md §1.3): `gudea-browser` → `gudea-security`
→ `gudea-platform` → OS; content-side crates depend on neither. All `unsafe`
is confined to `gudea-platform` (security.md §8).

## 4. Core data structures

```rust
pub enum ProcessKind { Browser, Renderer { site: SiteKey }, Gpu, Network, Utility }
pub struct SiteKey { scheme: String, registrable: String } // eTLD+1, Public Suffix List
pub enum Tier { Locked, Content, Gpu, NetworkService }
pub struct SandboxPolicy { tier: Tier, fs: FsRights, net: NetRights,
    syscalls: SyscallSet, inherited_handles: Vec<HandleId> }
pub trait SandboxBackend {
    fn spawn(&self, kind: ProcessKind, policy: &SandboxPolicy, spec: OsSandboxSpec)
        -> Result<SandboxedProcess, SandboxError>;
    fn probe(&self, p: &SandboxedProcess) -> Result<VerificationReport, SandboxError>;
}
pub struct Capability { id: CapId, kind: CapKind, target: CapTarget, uses: Option<NonZeroU32> }
```

Invariants: unspecified rights are denied; any apply failure aborts the spawn
(never "spawn unsandboxed"); `SandboxedProcess` leaks no raw handles to
content-side code.

## 5. Key algorithms

| Algorithm | Complexity and notes |
| --- | --- |
| Policy compile | O(r) over restriction entries; pure, unit-testable per target OS |
| Sandboxed spawn | Fixed fail-closed order: create suspended (Windows) / namespaces before exec (Linux), apply token, job, mitigations, seccomp+Landlock; filter inherited handles O(h); then resume; a failed step kills the child |
| Site key | O(L) labels; eTLD+1 via Public Suffix List on the already-ASCII host from the WHATWG **URL Standard** parser |
| IPC dispatch | O(\|msg\|) schema re-validation + O(1) capability lookup (hash set); unknown message types rejected |
| Probes | O(k) forbidden attempts inside a helper child (system paths, raw sockets, cross-process access); assert denial with expected error class; CI gate per back-end change, not a runtime proof |

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| Called by | `gudea-browser` (process supervisor) | Owns policy; spawns/kills sandboxed renderer, GPU, network processes |
| Called by | IPC layer | Capability grants/revocations ride with typed messages |
| Calls | `gudea-platform` | Its only OS-touching dependency |
| Data contracts | `gudea-network` (RFC 5280 cert policy inputs), `gudea-privacy`, `gudea-storage` | Supply policy inputs; never call sandbox internals |
| Forbidden | `gudea-dom`, `gudea-css`, `gudea-javascript`, `gudea-webapi` | Content-side crates see no sandbox types |

## 7. Testing strategy

- **Unit tests (cross-platform, no `unsafe`):** default-deny semantics;
  monotonicity (narrowing never grants more); capability forgery, duplication,
  expiry; compile determinism.
- **Property tests:** p′ ⊆ p ⇒ allowed(p′) ⊆ allowed(p); IPC codec round-trip;
  arbitrary bytes into policy/message parsers never panic or over-allocate.
- **Per-OS verification suites:** a helper binary attempts forbidden
  operations under each tier and asserts denial with the expected error class;
  green suites gate every sandbox claim — until then a back end reports "not
  yet verified" (security.md §3).
- **Fuzzing:** IPC deserializer and policy parser, targeting panics and OOM.
- **Security review gate** (security.md §12) before any status change.

## 8. Risks and open questions

| Risk / question | Notes |
| --- | --- |
| `unsafe` FFI vs std-only | Sandbox APIs need FFI; confined to `gudea-platform` (security.md §8). Approved binding crates (`windows-sys`/`libc`-class, dependencies.md §3) vs raw `extern` — open, needs an ADR |
| Linux variance | User namespaces disabled on some distros/CI; seccomp allowlist upkeep across kernels; Landlock ABI differences |
| Windows surface | Win32k/dynamic-code mitigations vary across Windows 10 builds; handle-inheritance leaks; AppContainer capability SIDs |
| macOS evolution | Profile APIs deprecated/undocumented; entitlement and notarization constraints; per-release verification |
| Over-tight sandbox | Fonts, locales, randomness, cache paths can break content; tiers need a "log denials" debug mode |
| GPU/network tier | Driver and socket code needs a weaker-but-real sandbox; per-tier rights undecided |
| Probes ≠ proof | Verification catches regressions, not escapes; claims stay conservative |

## 9. Milestones to a first working version

1. Policy model, `SandboxBackend` trait, fake back end; unit/property tests
   green (pure Rust).
2. Linux back end: namespaces, `no_new_privs`, seccomp-bpf allowlist, Landlock
   where available; probe suite green on a reference distribution.
3. Windows back end: job object, restricted token / AppContainer, low
   integrity, handle filtering, mitigations; probe suite green on 10/11.
4. macOS back end: Seatbelt-style profiles plus entitlements; probe suite
   green per supported release.
5. Integration: supervisor spawns only sandboxed children; typed IPC carries
   capability tokens, deny-by-default dispatch.
6. Security review gate passes; only then do `security.md`/`status.md` entries
   move off **Planned**.

Status: Design complete
