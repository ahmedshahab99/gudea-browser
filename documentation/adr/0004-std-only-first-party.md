# ADR 0004: Std-only first-party code — no third-party dependencies in early milestones

- **Status:** Accepted (current milestone builds with zero third-party
  dependencies — verified against `Cargo.lock`)
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team

## Context

Browser engines attract dependency creep: parsing, compression, TLS, images,
fonts, and GPU layers all have third-party crates available. Early in a
from-scratch engine, each dependency (a) dilutes the "original Rust engine"
claim ([README](../../README.md)), (b) adds supply-chain risk to code that
will handle hostile input ([security.md](../security.md)), and (c) obscures
learning about which parts of the problem are genuinely hard. At the same
time, some domains — TLS, cryptography — must **not** be hand-written.

## Decision

1. **For this milestone, all first-party browser functionality is Rust and
   std-only:** the workspace has zero third-party dependencies (verified:
   `Cargo.lock` contains only the four workspace members).
2. **Browser semantics are always first-party:** HTML/DOM/CSS parsing, layout,
   rendering policy, and JS semantics are implemented in this workspace. The
   deny list in [dependencies.md](../dependencies.md) §4 forbids any
   dependency that embeds an existing browser engine (Chromium, Gecko,
   Servo, WebKit, CEF, WebView, Electron).
3. **Fundamental infrastructure may be adopted later, only from the approved
   categories**, each with written justification and a `cargo-deny`/
   `cargo-audit` pass: TLS (`rustls`-class), cryptography (RustCrypto/`ring`),
   compression (`flate2`/`brotli`), image decoding (`image`), GPU/platform
   (`wgpu`/`winit`/`raw-window-handle`), font parsing/shaping (`read-fonts`/
   `skrifa`/`rustybuzz` — to be decided in its own ADR), async runtime (std
   threads + own executor vs `tokio` — to be decided), serialization
   (`serde`-class, for infrastructure data only).
4. **Every dependency use is documented** in
   [dependencies.md](../dependencies.md); an undocumented dependency is a
   review failure.

## Consequences

- The core engine is auditable line-by-line today; the `unsafe` count in
  first-party code is **0** (grep-verified), and the std-only rule keeps it
  that way longer.
- Faster compile times and no transitive supply chain in the hot path during
  the riskiest design phase.
- Some infrastructure (TLS, images, GPU) will eventually be adopted; the
  policy makes that a deliberate, documented act rather than drift.
- Hand-writing too much is explicitly *not* required where safety argues
  otherwise (TLS/crypto are exactly the categories where third-party audited
  code is mandated by this ADR).
- Feature work that would need an unapproved dependency is blocked until the
  policy is amended in writing.

## Alternatives considered

- **"Use whatever crate solves the problem fastest":** fastest early, but
  risks engine-in-a-dependency (e.g. `html5ever` for parsing, a WebView for
  rendering) which would void the project's identity; rejected.
- **Absolutely zero dependencies ever:** would force hand-written TLS/crypto,
  a security anti-pattern; rejected in favor of the approved-infrastructure
  list.

## Related

[dependencies.md](../dependencies.md), [security.md](../security.md),
[ADR 0001](0001-workspace-layout.md), [ADR 0005](0005-mit-license.md).
