# ADR 0004: Std-only first-party code — no third-party dependencies in early milestones

- **Status:** Accepted **as amended** by the §2 adoptions recorded in
  [dependencies.md](../dependencies.md) (TLS, image, compression, crypto
  including `pbkdf2`, font stack, `winit`/`wgpu`). The first-party-semantics
  rule (Decision 2) is retained; the original zero-dependency milestone claim
  is superseded.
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

1. **All first-party browser functionality is Rust.** *(Original text also
   claimed std-only/zero third-party dependencies for that milestone;
   superseded by the §2 adoptions in dependencies.md.)* Browser semantics
   remain first-party; approved infrastructure crates are listed in
   dependencies.md §2.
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
   `skrifa`/`rustybuzz` — **Option A adopted**, see dependencies.md §2 font
   record; no separate font ADR exists), async runtime (std threads + own
   executor vs `tokio` — still to be decided; no direct async-runtime
   dependency adopted), serialization (`serde`-class, for infrastructure
   data only — not adopted; no direct `serde` dependency today). TLS,
   cryptography, compression, image and GPU/platform categories above are
   adopted per dependencies.md §2.
4. **Every dependency use is documented** in
   [dependencies.md](../dependencies.md); an undocumented dependency is a
   review failure.

## Consequences

- The core engine is auditable line-by-line today; the `unsafe` count in
  first-party code is **0** (grep-verified). This first-party claim is
  separate from approved third-party infrastructure, which may contain its
  own `unsafe` internally.
- A transitive supply chain exists for the approved infrastructure crates in
  `gudea-network`, `gudea-renderer`, `gudea-font`, `gudea-storage`,
  `gudea-sync` and `gudea-ui`; it does not enter the first-party semantic
  crates (parsing, DOM, layout, JS), which remain path-dependency only.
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
