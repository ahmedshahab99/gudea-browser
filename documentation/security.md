# Security Architecture

Status of this document: threat model and design commitments for the whole
project, plus the security posture of the current milestone. Everything future
carries a status label (*Planned* etc. — legend in [status.md](status.md));
no security guarantee is claimed before its verification exists.

Related documents: [architecture.md](architecture.md),
[dependencies.md](dependencies.md), [feasibility-report.md](feasibility-report.md),
[status.md](status.md).

---

## 1. Threat model

GUDEA defends the user against the following adversaries. Each row states the
planned defense and its status.

| Threat | Examples | Defense | Status |
| --- | --- | --- | --- |
| Malicious websites | Exploits targeting the parser, layout, renderer, or JS engine; drive-by downloads | Site isolation + per-OS sandboxing of content processes; safe parsers (no `unsafe`); safe download handling | **Planned** (multi-process/sandbox phases); parser safety posture **Implemented and tested** for current scope |
| XSS / injection | Script injection, DOM clobbering, HTML/CSS parser confusion | CSP enforcement; strict parsing with documented subsets; output escaping in serialization (implemented in `gudea-dom`) | Escaping **Implemented and tested**; CSP parsing/decision model **Implemented and tested** in `gudea-security` (43 tests) but **not wired to content loading** yet — live enforcement **Planned** |
| Network attackers | MITM, TLS downgrade, DNS spoofing, SSL stripping | HTTPS-first; certificate validation via audited TLS (`rustls`, [dependencies.md](dependencies.md) §3); no fallback to cleartext after HTTPS | **Planned** (Phase 6/8) |
| Malicious downloads | Weaponized files, deceptive file types | Download isolation; explicit user confirmation; type/extension mismatch warnings; scanning hooks | **Planned** (Phase 7/8) |
| Malicious extensions | Over-broad permissions, silent data exfiltration | Permissioned extension API; capability grants shown to the user; no ambient authority | **Planned** (Phase 9) |
| Supply chain | Compromised or malicious dependency; typosquatting | Std-only first-party code; approved-infrastructure dependency policy; `cargo-deny`/`cargo-audit`; deny list forbidding embedded engines | Policy **Implemented and tested** (zero third-party deps today, verified); audits recurring |
| Local attacker (limited) | Another user/process reading profile secrets | OS keychain integration; encrypted-at-rest sensitive stores | **Planned** (Phase 8) |

Out of scope for now (honest exclusions): hardware attacks, OS kernel
compromises, evil-maid attacks, traffic-analysis by the network observer
(beyond what TLS gives), and denial of service by a resource-exhausting page
(mitigations such as tab suspension come in Phase 9).

## 2. Site isolation & origin isolation (Planned)

- **One site per content process.** Scheme + eTLD+1 defines the site;
  cross-site navigation switches processes. A compromised renderer then sees
  one site's data, not the whole session.
- **Origin discipline inside a process:** documents of different origins are
  not co-hosted; cross-origin access goes through the web-platform's own
  checks (`gudea-webapi`, **Planned**).
- **Privacy Capsules** extend isolation to user-facing containers: a capsule
  is a separate storage/cookie partition so work and personal (or per-project)
  identities never share state (**Planned**).

## 3. Sandboxing per OS (Planned)

Content processes run under the strongest practical OS sandbox, via OS
primitives called from Rust in `gudea-platform` (`unsafe` confined and audited
there under §8's policy):

| OS | Planned primitives | Notes |
| --- | --- | --- |
| Windows 10/11 | Job objects, restricted tokens / AppContainer, low-integrity levels, handle filtering | Win32/NT API via audited bindings; sandbox verified with dedicated tests before any claim |
| Linux | Namespaces (user/mount/pid/net), seccomp-bpf syscall filtering, landlock where available | Distro variance documented per release |
| macOS | Sandbox profiles (`sandbox_init`-class APIs), entitlements, seatbelt-style policy | macOS APIs evolve; per-release verification |

Rules: no sandbox claims before per-OS verification exists ("not yet
verified" until then); the GPU process and network service are sandboxed too
(direct drivers and sockets are attack surfaces —
[architecture.md §4](architecture.md)).

## 4. Secure IPC design (Planned)

- **Typed channels:** every message is schema-checked on receipt; unknown
  message types are rejected (deny-by-default).
- **Capabilities, not ambient authority:** a renderer receives scoped rights
  (e.g. one network endpoint, one file chosen by the user) instead of general
  access; the browser process mediates.
- **Validation at the boundary:** all lengths, indices, and handles crossing a
  process boundary are re-validated by the receiver; renderers are treated as
  compromised-able.
- **No shared mutable memory** between processes for DOM or rendering state;
  shared-memory buffers (future GPU/upload paths) are read-only or
  single-writer with explicit handoff.

## 5. Permission boundaries (Planned)

- Sensitive capabilities (camera, microphone, location, clipboard, downloads,
  notifications, extensions) require a user-visible prompt owned by the
  browser process.
- Permissions are per-origin, revocable, and defaulted to deny.
- Page-initiated actions never grant themselves privileges; escalation always
  crosses the browser process.

## 6. Secure storage (Planned)

- **Password manager:** secrets encrypted at rest; master keys held in the OS
  keychain (Windows Credential Manager / DPAPI, macOS Keychain, Linux
  Secret Service / keyring).
- **Cookies and site data:** stored by `gudea-storage`; partitioned per
  Privacy Capsule; HttpOnly/Secure attributes enforced ([status.md](status.md)).
- **Profile data** (history, bookmarks) stays local by default; no
  browsing-data collection by default (§10).

## 7. Certificates, HTTPS-first, and content policy (Partially implemented)

- **Certificate validation** is performed by the audited TLS stack
  (`rustls`-class; [dependencies.md](dependencies.md) §3) with platform root
  stores; revocation policy documented at implementation time.
- **HTTPS-first:** HTTPS is attempted first; HTTP requires a user-visible
  downgrade indication; no silent fallback from HTTPS to HTTP.
- **CSP:** `gudea-security` implements a real parser + allow/deny decision
  model (default-src, script-src, style-src, img-src, connect-src, nonces,
  hashes, host sources, violations as data) with 43 tests. **It is not yet
  connected to the fetch/render pipeline**, so no "CSP enforced" claim is
  made. Report-only, full CSP Level 3 and header delivery remain **Planned**.
- **Origin/site model and IPC capabilities:** `gudea-security` provides
  same-origin/same-site comparisons and deny-by-default capability tokens as
  data; no OS-enforced isolation or process boundary exists yet.
- **Mixed content** blocked by default (active content), passive content
  warned.

## 8. Unsafe-Rust policy

**Policy: first-party code aims at zero `unsafe`.**

- **Current measured state:** the number of `unsafe` occurrences in `crates/`
  is **0**, measured by grep (`Select-String -Pattern "unsafe"` and ripgrep
  over `crates/`) at documentation time. First-party code in this milestone is
  100% safe Rust.
- **Every future `unsafe` block requires:** (a) a `// SAFETY:` comment
  explaining why the invariants hold, (b) a named reviewer, (c) a row in the
  unsafe ledger maintained with this file. Violations are review failures.
- **Where `unsafe` is expected later:** `gudea-platform` (OS FFI: windows,
  sandbox syscalls, keychain), `gudea-renderer` (GPU/driver FFI via `wgpu`),
  font rasterization FFI if any. These crates will isolate `unsafe` at the
  FFI boundary; all interior code stays safe.
- **Enforcement:** grep-based check in CI (`unsafe` count must match the
  ledger); `#![deny(unsafe_code)]` in crates that promise none (planned as the
  crates stabilize).

## 9. Dependency & supply-chain auditing

- Zero third-party dependencies today (verified via `Cargo.lock`; see
  [dependencies.md](dependencies.md) §2).
- Future dependencies only from the approved infrastructure list, each
  justified and audited (`cargo-deny`, `cargo-audit`) before adoption;
  the deny list forbids anything embedding an existing browser engine.
- Release builds pin `Cargo.lock`; advisories block releases until resolved.

## 10. Privacy stance

- **No advertising telemetry.** GUDEA does not collect or sell advertising
  profiles.
- **No browsing-data collection by default.** History, cookies, and page data
  stay on the device unless the user opts into sync (which will be
  end-to-end encrypted — **Planned**).
- **Diagnostics are opt-in** and documented when they exist (none today).
- **Privacy Shield** (ad/tracker blocking, fingerprinting defense) is a
  product feature with its own phase, not an afterthought (Phase 8).

## 11. Secure update verification (Planned)

- Updates are **signed**; the updater verifies signatures against a pinned
  public key before any installation.
- Release artifacts carry provenance (checksums published alongside
  releases); downgrade/replay of old updates is rejected.
- The update channel itself is HTTPS with certificate validation (§7).

## 12. Security review gate

Before any release claims security properties (Phase 11): external review of
the sandbox, IPC, and network stack; fuzzing results for the parsers (Phase
10); the unsafe ledger audited. Until those exist, security features are
reported as **Planned** and nothing more.
