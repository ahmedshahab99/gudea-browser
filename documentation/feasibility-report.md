# Engineering Feasibility Report

Status of this document: living engineering assessment for the current
milestone. It contains no performance numbers, no compatibility percentages,
and no schedule promises. Where a measurement would belong and none exists, it
says "not yet measured".

Related documents: [architecture.md](architecture.md),
[roadmap.md](roadmap.md), [status.md](status.md),
[dependencies.md](dependencies.md), [security.md](security.md).

---

## 1. Scope reality

A fully competitive, general-purpose web browser is one of the largest
software systems in existence. The established engines are the product of
multi-year efforts by large teams, and even they do not achieve complete web
compatibility — the platform keeps moving. Any honest plan must start from
that fact.

Consequences for GUDEA:

1. **This is a multi-year effort.** GUDEA does not claim that a small team can
   reach Chrome-class web compatibility quickly. It claims something narrower
   and checkable: that a genuinely independent Rust engine can be built in
   audited, compiling, tested milestones, and grown toward conformance.
2. **Milestones are audited, not asserted.** Each milestone must compile, pass
   its tests, and document exactly which subset of each standard it covers and
   which parts it does not. Unsupported areas are listed as unsupported — never
   silently stubbed, never faked (see
   [ADR 0003](adr/0003-html-subset-strategy.md)).
3. **Everything claimed is measured.** Benchmarks in this project are produced
   by real measurement harnesses (for example the `gudea bench` command, which
   times parsing on the user's machine). This repository deliberately cites no
   benchmark numbers. Performance work without measurement is not started.
4. **Web compatibility is earned with conformance suites, not rhetoric.**
   Later phases plan runs against the W3C Web Platform Tests and relevant
   specification test suites (WHATWG HTML tokenizer/tree-construction tests,
   CSS test suites). Until those runs exist, compatibility is described as
   "not yet measured".

## 2. Subsystem feasibility in Rust

Difficulty ratings below are engineering judgment (Low / Medium / High / Very
high), not measurements. "State today" refers to this repository.

| Subsystem | Difficulty | State today | Key risks | Mitigations |
| --- | --- | --- | --- | --- |
| HTML tokenizer | Medium | **Partially implemented** in `gudea-html` (documented subset; milestone in progress) | Spec subtlety: the WHATWG tokenizer state machine has many edge cases (character references, error recovery, RAWTEXT/RCDATA modes) | Implement a documented subset first; expand with tokenizer test data; never fake states we do not implement |
| HTML tree construction | Very high | **Partially implemented** in `gudea-html` (documented subset; 236 tests) | Adoption agency algorithm, foreign content (SVG/MathML), foster parenting, template, fragment parsing — all notoriously intricate | Adoption agency, table modes, forms, foreign content, templates and fragment parsing subsets each landed with dedicated tests; frameset and incremental parsing stay explicitly deferred |
| DOM | Medium | **Implemented and tested** in `gudea-dom` (arena model; 22 unit tests) | Full DOM surface (live NodeLists, mutation observers, ranges, events) is large | Current subset is honest and tested; grow the API surface incrementally with tests per feature |
| CSS parsing | Medium | **Implemented and tested** (documented subset) in `gudea-css` (232 tests) | CSS Syntax L3 error recovery, modern value grammars, `@`-rules | Foundation first (tokenizer/parser/selectors/specificity/serialization); each rule module added with round-trip tests |
| Selector matching & cascade | High | **Implemented and tested** (documented subset) in `gudea-engine` (291 tests) | Specificity/cascade/inheritance interplay; `:has()`, pseudo-elements, computed-value machinery | Cascade/computed values/`:has()` shipped; pseudo-elements and full CSS test-suite conformance remain open |
| Layout | Very high | **Implemented and tested** core in `gudea-layout` (297 tests) | Block/inline formatting, text line breaking, flexbox, grid, positioning, floats, fragmentation | Block → inline/text → positioned → flex → grid all shipped as documented subsets; baseline metrics, UAX #14 breaking and proper fragmentation remain unverified |
| Rendering (GPU) | Very high | **Implemented and tested** in `gudea-renderer` (software raster plus opt-in wGPU back end; 182 tests) | GPU portability (D3D12/Vulkan/Metal/GL), text rasterization quality, compositing correctness, driver variance | Use audited infrastructure crates (`wgpu` + `winit`) per [dependencies.md](dependencies.md); display-list architecture separates layout from back ends |
| JavaScript engine | Very high | **Partially implemented** in `gudea-javascript` (511 tests; interpreter, builtins, GC, modules, async/await; JIT **Planned**) | Full ES semantics, JIT-quality performance, GC correctness, spec compliance (Annex B, proxies, async/generators) | Start with a correct interpreter + GC before any JIT; conformance via test262; treat completeness as a long-term goal, not a milestone promise |
| Networking (HTTP + TLS) | High | **Partially implemented** in `gudea-network` (HTTP/1.1, HTTP/2 subset, cookies, cache, HSTS; 582 tests; HTTP/3 is a data slice only) | HTTP/2 framing and flow control, HTTP/3/QUIC complexity, TLS correctness, cookie rules (RFC 6265), caching semantics | Use audited TLS (e.g. `rustls`) rather than writing crypto; HTTP/1.1 first, then H2, then H3; strict spec-based cookie/cache implementations |
| Sandboxing per OS | Very high | **Planned** (`gudea-security` + `gudea-platform`) | Windows (job objects, restricted tokens, AppContainer), Linux (namespaces, seccomp-bpf), macOS (sandbox profiles, entitlements) differ substantially; mistakes weaken or break the sandbox | OS-specific back ends behind one interface; per-OS testing; security review before any sandbox claim; never claim isolation before it is verified |
| Fonts & text shaping | High | **Implemented but not fully tested** in `gudea-font` (`read-fonts`/`skrifa`/`rustybuzz` adopted; 26 tests + 4 system-font tests ignored by default) | Shaping (OpenType layout: GSUB/GPOS), complex scripts (Arabic, Indic), hinting, fallback chains, color fonts | Infrastructure crates adopted per [dependencies.md](dependencies.md); the bitmap micro-font remains an explicit fallback; complex-script quality is not yet measured |
| Media (audio/video) | Very high | **Planned** | Codec patents/availability (H.264/AAC vs AV1/Opus), demuxing, A/V sync, platform decoders | Prefer permissively licensed codecs first (e.g. AV1/Opus/Vorbis/FLAC via audited crates); platform decoders behind a trait; full media is explicitly a late phase |
| Accessibility | High | **Implemented and tested** as a data model in `gudea-a11y` (94 tests; no platform bindings) | Platform accessibility APIs (UIA on Windows, AT-SPI on Linux, AX on macOS) differ; ARIA semantics are broad | Accessibility treated as an engine feature (exposed semantics from the DOM/accessibility tree), not a UI afterthought; phased with the UI work |

## 3. Cross-cutting risks and mitigations

| Risk | Why it matters | Mitigation |
| --- | --- | --- |
| JavaScript engine completeness | Sites assume full, spec-accurate JS; a partial engine breaks real pages | Interpreter-first design, test262-driven growth, honest compatibility statements ("not yet measured" until suites run) |
| Web compatibility | The long tail of the web defeats partial engines | Documented subsets; WPT and spec test suites starting in Phase 10; per-feature conformance tracking in [status.md](status.md) |
| OS sandboxing differences | One weak platform undermines the security story | Per-OS implementations with per-OS verification; no security claims before review (see [security.md](security.md)) |
| Font shaping quality | Text is most of the web; bad shaping is immediately visible | Evaluate `rustybuzz`/`skrifa` against a self-written shaper on real scripts before deciding |
| Media codecs | Licensing and complexity | Permissive codecs first; platform codecs audited for licensing before inclusion |
| Security review depth | A browser is an attack surface for everything the user does | Unsafe-Rust policy (zero `unsafe` in first-party code today), dependency auditing, staged threat model, external review planned before any "secure" claim |
| Dependency supply chain | A compromised crate compromises the browser | Engine crates are std-only; approved-infrastructure policy (adopted: `winit`/`wgpu`, `rustls`/`webpki-roots`, `image`/`flate2`, font stack, RustCrypto) with `cargo-deny`/`cargo-audit` exit 0 ([dependencies.md](dependencies.md)) |
| Scope creep | Feature breadth without depth produces an unusable browser | Audited milestones with explicit "definition of done"; the roadmap phases gate each other |

## 4. Definition of done per phase

A phase is *done* only when every item below holds. This is the audit gate for
[roadmap.md](roadmap.md).

1. **Compiles clean.** The whole workspace builds with the pinned toolchain
   (`rust-version = "1.88"` and the current stable) and passes `clippy` without
   warnings introduced by the phase.
2. **Tests pass.** All unit and integration tests of the phase's crates pass on
   the supported platforms. New public behavior comes with tests.
3. **Subset documented.** Every standard touched by the phase has a written
   coverage note: what is implemented, what is not, and where the boundary is
   (module docs plus entries in [status.md](status.md)).
4. **No faked functionality.** Unimplemented paths return honest errors or are
   documented as unsupported; no placeholder is dressed up as working code.
5. **No unmeasured claims.** Any performance statement in docs traces to a
   reproducible measurement harness; otherwise "not yet measured".
6. **Dependency audit.** Every new dependency (if any) is justified in
   [dependencies.md](dependencies.md) and passes `cargo-deny`/`cargo-audit`
   policy; first-party code remains std-only unless an approved infrastructure
   category applies.
7. **Unsafe audit.** The count of `unsafe` occurrences in first-party code is
   re-measured; any new `unsafe` block carries a `SAFETY` comment and recorded
   review (see [security.md](security.md)). Current measured count: **0**.
8. **Status reconciled.** [status.md](status.md) and the README are updated to
   match reality at the end of the phase (the lead agent reconciles after
   integration).

## 5. Honest summary

- **Feasible:** an independent Rust browser engine grown in audited milestones
  — tokenizer, parser, DOM, CSS/style, layout, software rendering, a JavaScript
  interpreter, HTTP/1.1–2 networking and the CLI exist today in compiled,
  tested form; the architecture ([architecture.md](architecture.md)) has a
  clear dependency direction and room for every planned subsystem.
- **Feasible but hard, and slow by nature:** deepening layout/rendering,
  JavaScript completeness, networking beyond HTTP/2, and sandboxing. Each is a
  major engineering program on its own; the roadmap gives each its own phase
  precisely because none of them is a small step.
- **Not claimable today:** web compatibility, performance versus other
  browsers, security guarantees of the sandbox — all "not yet measured" or
  "planned" until the corresponding phases and reviews exist.
