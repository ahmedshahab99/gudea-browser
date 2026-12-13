# Feature Status Matrix

This file is the authoritative feature-status list for the GUDEA Browser
project. It is reconciled by the lead agent after each integration
(milestone), so its last reconciliation matches the milestone described in
[README.md](../README.md) and [roadmap.md](roadmap.md).

Related documents: [architecture.md](architecture.md),
[roadmap.md](roadmap.md), [feasibility-report.md](feasibility-report.md),
[dependencies.md](dependencies.md), [security.md](security.md).

## Status legend

| Label | Meaning |
| --- | --- |
| **Implemented and tested** | Code exists, compiles, and is covered by passing tests |
| **Implemented but not fully tested** | Code exists and works, but test coverage is incomplete |
| **Partially implemented** | A documented subset exists; significant parts of the feature are not implemented yet (or a milestone delivering it is in progress) |
| **Planned** | Designed or roadmap-listed; no implementation yet |
| **Blocked** | Cannot progress until a named blocker is resolved |

Honesty rules: no benchmark or web-compatibility claim appears without a real
measurement behind it; where a number would go and none exists, the note says
"not yet measured".

## Milestone summary (this milestone)

| Component | Crate | Status | Notes |
| --- | --- | --- | --- |
| DOM | `gudea-dom` | **Implemented and tested** | Arena DOM, events, mutation observers, ranges (incl. selectNode/collapse), collections, forms, foreign namespaces on elements, template contents as a document fragment. 140 tests |
| HTML engine | `gudea-html` | **Implemented and tested** (documented subset) | Tokenizer/tree builder, adoption agency, table modes, forms, SVG/MathML foreign content (integration points + case tables), fragment parsing (Wave 17 subset), template contents in a separate document fragment (Wave 18), `pre`/`listing` leading-newline rule and `&#x7F;` control-ref error (Wave 23 fidelity fixes). 262 tests + fuzz/property suites. Deferred: frameset, incremental parsing |
| CSS engine | `gudea-css` | **Implemented and tested** (documented subset) | CSS L3 subset, selectors L4, nesting, `@layer`/`@container`/`@page` ASTs, `@property` rule data and `@supports` ASTs, math, grid, and Wave 23 recursion caps that turned nine stack overflows into typed errors. The caps are **measured against stack depth, not guessed** (`MAX_RULE_NESTING_DEPTH` 32, `MAX_SUPPORTS_NESTING_DEPTH` 32, `MAX_SELECTOR_NESTING_DEPTH` 64, `MAX_MATH_NESTING_DEPTH` 64, condition-term caps 256); a guard test drives every recursive parser at its cap on a 1 MiB thread so a too-deep cap fails locally instead of crashing CI. 260 tests + fuzz/property suites |
| Style engine | `gudea-engine` | **Implemented and tested** | Cascade layers, container queries, nesting, computed values, `var()`, `@supports` evaluation, `@property` registry subset, `env()` safe-area subset, math, animation interpolation, break/page properties, `:has()` matching. 551 tests across `gudea-css`+`gudea-engine` (260 + 291, measured 2026-12-13) |
| Font stack | `gudea-font` | **Implemented but not fully tested** | System font discovery, selection, rustybuzz shaping, skrifa outline masks with bounded LRU; bitmap fallback. 26 tests + 4 system-font tests ignored by default (pass with `--ignored` on this host) |
| Layout engine | `gudea-layout` | **Implemented and tested** (core) | Block/inline/flex/grid/float/table layout, `<canvas>`/`<img>` replaced boxes, constraints, animated overrides, pagination by geometric slicing, hit-testing, atomic-inline `vertical-align`, flex `wrap-reverse` cross-axis mirroring + `space-evenly` (Wave 19), grid `minmax()` sizing via layout-owned track override (Wave 17) and authored-CSS `minmax()` parsing in `gudea-css`/`gudea-engine` (`TrackBreadth::MinMax`; `gudea-css/tests/grid.rs`, `gudea-engine/tests/grid_style.rs`). 297 tests. Pagination splits boxes geometrically, not by formatting-context rules |
| Renderer | `gudea-renderer` | **Implemented and tested** | Software raster + opt-in wGPU backend with text atlas, gradients, shadows, offscreen group compositing; compressed PNG, image decode; `DrawImage` canvas blits (Wave 22). 182 tests (19 ignored) |
| JavaScript engine | `gudea-javascript` | **Partially implemented** | Interpreter, builtins (incl. Map/Set and `Object.create/getPrototypeOf/setPrototypeOf` subset, Wave 17), RegExp, JSON, ES modules, Promises, cycle collector, `async`/`await`, generators via microtask replay, module top-level `await` via `evaluate_async` (documented subset, 9 tests), dynamic `import()` (registry-based V1, 10 tests) and `import.meta.url` (per-module object bound in the module env, 6 tests). Wave 23 fixed the trace-replay loop-state defect (loop/block environments are now snapshotted across suspensions), so **no test is ignored any more**: 517 crate tests, 0 ignored. Remaining documented gaps: `catch`/`switch` scopes are not snapshotted, and suspending inside `for…of` over a generator re-derives items. JIT remains Planned |
| Web APIs | `gudea-webapi` | **Implemented and tested** (subset) | DOM/selectors, events/timers/storage, URL/Text/Blob, Workers, MessageChannel/ports with transfers, per-Runtime `window_value` ownership (Wave 17), template-aware `innerHTML` (Wave 18), `element.style` CSSStyleDeclaration subset (Wave 19, 36 tests), Canvas 2D (Wave 20–23, 63 tests: recording, raster replay, page blit, `ctx.canvas`, `getImageData`, `toDataURL`, paths/strokes, transforms, linear gradients, `putImageData`). 502 tests. No CORS/threads; no canvas curves/text/AA/patterns/images |
| Networking | `gudea-network` | **Partially implemented** | HTTP/1.1 + HTTP/2 multiplexed fetch, cookies, cache, rustls, WebSocket, DNS; protocol preference is data (no ALPN automation). HTTP/3: Wave 17 data slice (varints, frame tags, Alt-Svc discovery/selection) plus Wave 23 Phase 1 QUIC packet/frame data layer, out-of-order `StreamAssembler`, injected `QuicTransport` seam + loopback fake, and a minimal deliberately **non-interoperable** HTTP/3 client (60 tests). 642 tests. No UDP sockets, TLS/ALPN, packet encryption or congestion control — real transport remains Planned |
| Privacy Shield | `gudea-privacy` | **Partially implemented** | Rule precedence, regex filters, `$removeparam`/`$replace`, element hiding with combinators/`:has()`/has-text; enforced in fetch and rendering. 161 tests. Full uBO/scriptlets Planned |
| Storage | `gudea-storage` | **Implemented and tested** | Crash-safe KV, history, bookmarks, download records, WebStorage quotas, credential store with ChaCha20-Poly1305 at rest (no OS keychain). 131 tests |
| Downloads | `gudea-downloads` / `gudea-ui` | **Partially implemented** | Download state machine, byte-range resume, safe filenames, bounded concurrency, injected clock (47 tests). Injected `DownloadTransport`/`DownloadSink` and deterministic `DownloadDriver` with per-record sinks via `run_one` (8 tests); real `FetchSession` range adapter and `.part` file sink in `gudea-ui` (5 tests). Native-shell wiring (Wave 17): `ShellDownloads` in `gudea-ui`, `download:<url>` address-bar trigger, `--download-dir`, synchronous `AboutToWait` pump with per-record file sinks. Shell records are memory-only (not persisted), pump blocks the UI thread, `file://` is not copied locally. No OS save dialog, pause/cancel buttons or virus scan |
| Tabs / Smart Memory | `gudea-tabs` | **Implemented and tested** (model) | Tab tree, workspaces, sessions, suspension policy, downloads tab model. 61 tests |
| Security | `gudea-security` | **Implemented and tested** (data model) | Origin/site model, CSP, capabilities, site isolation, credential checks, process attestation. 91 tests. No OS enforcement |
| Platform | `gudea-platform` | **Implemented and tested** | OS detection, capability probes, sandbox plans as data, process supervisor with typed IPC and attestation-gated `send()`/`dispatch()` plus decision audit log (Wave 17); `ProcessConfig` template bridged into every spawn spec with env deny-by-default + working dir **applied** by the real factory (Wave 21 Phase 0); Wave 23 Phase 1a adds `EnforcementMode`/`AppliedEnforcement`/`EnforcementBackend` with a **fail-closed** pre-spawn gate (`SupervisorError::SandboxUnsupported`, nothing is spawned when enforcement is requested but unsupported) and ADR 0006; native window has an opt-in process-backed navigation demo. 129 tests. **No OS enforcement is applied; children are NOT sandboxed** |
| Native UI | `gudea-ui` | **Implemented but not fully tested** | winit/wgpu window, URL navigation, address bar/tabs, F3 reader, Ctrl+K palette, F12 DevTools, Ctrl+H/B/J data panels, settings JSON, left-click page-link targeting via layout hit-tests. 297 tests + hit tests. Chrome/panel mouse input, hover and JS click dispatch Planned |
| CLI front end | `gudea-browser` | **Implemented and tested** | `gudea` parse/tokens/bench/render/run/eval/script/forms/**pdf**, privacy policy, images, visible form controls, viewport-aware rendering, canvas bitmaps in the render pipeline (Wave 22), and Wave 23 `pdf` text extraction (std-only uncompressed classic-xref PDF subset; 25 tests). 166 tests |
| DevTools | `gudea-devtools` | **Implemented and tested** | DOM/style/layout/display-list inspectors, benchmark dashboards and an overlay model for the native window. 86 tests. No live protocol/mouse inspection |
| Accessibility | `gudea-a11y` | **Implemented and tested** | DOM+layout → AX tree with ARIA roles/states/names (incl. `aria-pressed`), hidden pruning and bounds; pure AX diff/action core (Wave 17); 14 hostile-input dispatch tests (Wave 19). 94 tests. No platform accessibility bindings and no real action dispatch |
| Extensions platform | `gudea-extensions` | **Implemented and tested** (data model + separate globals) | Manifest JSON, permissions, host matching, deny-by-default registry, audited content-script execution. `World::Isolated` gives each extension fresh globals over the shared DOM with per-Runtime `window_value`, hint cleanup, and minimal `chrome.runtime.id`/`getURL` (Wave 17). 128 tests. Not a security realm or sandbox |
| Sync engine | `gudea-sync` | **Implemented and tested** | Change journal, LWW/conflict reconciliation, ChaCha20-Poly1305 encrypted transport and PBKDF2 key derivation; no key exchange/server auth. 99 tests. No network I/O |
| Benchmark harness | `gudea-benchmarks` | **Implemented and tested** | 16 live-measured stages, text/JSON reports. 51 tests. See [benchmarks.md](benchmarks.md) |
| Cross-crate tests + conformance | `gudea-tests` | **Implemented and tested** | Fuzz robustness, test262-style JS, WPT-style contracts, wave 13–16 decision tables, plus Wave 23 families c112 (canvas 2D subset), c113 (canvas page blit) and c114 (process launch shaping); real run: **114 files, 427 scenarios, 426 verified, 1 allowlisted** (pre-existing c18 token line), 0 failing, 0 pending; 183 newer scenarios / 981 checks. 322 tests |
| Dependency policy | workspace | **Implemented and tested** | Engine crates std-only; winit/wgpu, rustls, `image`, font stack, `flate2`, RustCrypto adopted per §3; **audits machine-run (Wave 20): `cargo deny check` exit 0, `cargo audit` exit 0 / 0 vulnerabilities** (3 documented unmaintained exceptions; 2 yanked transitives bumped in lockfile); no `unsafe` blocks. **Workspace total (Wave 23 final run, 2026-12-13): 4991 tests passed, 0 failed (25 ignored), 168 test suites; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo fmt --all -- --check` clean; `cargo check --workspace --all-targets` exit 0 on the pinned MSRV 1.88; GitHub CI green on `3b29c66` (run 48988878661), `f36233c` (run 49016809918) and `ddfdf0b` (run 49154757388)** |

Wave 22 completes the Canvas slice end-to-end in pages: layout treats
Wave 23 (2026-12-13) is the largest wave since Wave 19 and was run as eight
parallel agents on disjoint crates:

- **Canvas depth** (`gudea-webapi`): paths (`beginPath`/`moveTo`/`lineTo`/
  `closePath`/`rect`/`fill`/`stroke` with even-odd fill), `strokeStyle` +
  `lineWidth`, 2×3 CTM (`translate`/`scale`/`setTransform`/`resetTransform`),
  linear gradients (`createLinearGradient` + `addColorStop`, live after
  assignment), and `putImageData`. `CanvasOp` and the save/restore state
  grew accordingly. Identity-transform `fillRect`/`clearRect` rasterization
  was proved **bit-identical** to Wave 22 across 100,500 randomized cases.
  34 → 63 canvas tests; crate 473 → 502. Non-goals stay explicit: no
  curves, text, antialiasing, `clip`, patterns, `drawImage`,
  `OffscreenCanvas`, radial gradients (`createRadialGradient` → `null`),
  and no `toBlob` (needs async tasks; calling it throws rather than faking).
- **Sandbox Phase 1a** (`gudea-platform` + ADR 0006): `EnforcementMode`
  (`Off` default / `JobLimits`), an `AppliedEnforcement` proof type that
  cannot overclaim what was applied, an `EnforcementBackend` trait seam, and
  a **fail-closed pre-spawn gate** — requesting enforcement on an
  unsupported platform spawns nothing and returns
  `SupervisorError::SandboxUnsupported`. ADR 0006 decides the Phase-1b
  path: one audited FFI module (`sandbox/windows.rs`, `windows-sys` Job
  Objects, `deny(unsafe_code)` + scoped allow) — **not yet adopted**, so the
  zero-`unsafe` invariant still holds and children remain **not sandboxed**.
  105 → 129 tests.
- **PDF text extraction** (`gudea-browser`): std-only defensive reader for
  uncompressed classic-xref PDFs (`extract_pdf_text`, `pdf_text`) plus a
  `gudea pdf <file.pdf>` subcommand. Supports catalog→`/Pages`→`/Kids`,
  indirect objects, indirect `/Length`, single-or-array `/Contents`, and the
  text operators `BT ET Tf Td TD Tm T* TL Tj TJ ' "`; Latin-1 decoding;
  translation-only text matrices. Every unsupported feature (any `/Filter`
  incl. Flate, xref streams, incremental updates, object streams,
  encryption, CID/ToUnicode fonts, rotation) is a **typed error**, never a
  guess. 140 → 166 tests. Visual PDF rendering remains Planned in
  `gudea-ui`.
- **QUIC Phase 1** (`gudea-network`): pure-Rust packet layer — long/short
  headers with 1–4-byte truncated packet numbers (RFC 9000 A.3
  reconstruction), `STREAM`/`MAX_DATA`/`MAX_STREAM_DATA`/blocked/`PING`/
  `CONNECTION_CLOSE`/`NEW_CONNECTION_ID`/`RETIRE_CONNECTION_ID` codecs, an
  out-of-order `StreamAssembler` with caps, a synchronous `QuicTransport`
  seam with an in-memory loopback fake, and a deliberately
  **non-interoperable** QPACK-literal HTTP/3 request client. 60 new tests
  (582 → 642). No sockets, TLS/ALPN, packet encryption, congestion control
  or loss recovery; wire interoperability is explicitly **not** claimed.
- **JS async/generator replay fix** (`gudea-javascript`): the trace-replay
  suspension mechanism now snapshots loop and block environments, so
  `await`/`yield` inside a loop resumes at the right iteration instead of
  re-deriving the counter (previously one test hung and one produced wrong
  values). Three previously `#[ignore]`d tests now pass, plus three new
  ones: 511 + 3 ignored → **517 passed, 0 ignored**. Remaining documented
  gaps: `catch`/`switch` scopes are not snapshotted, and suspending inside
  `for…of` over a generator re-derives the item list.
- **Parser hardening** (`gudea-html` / `gudea-css`): nine reproducible
  **stack overflows** turned into typed errors with depth caps that are
  measured against real stack consumption rather than guessed —
  `MAX_RULE_NESTING_DEPTH` 32 and `MAX_SUPPORTS_NESTING_DEPTH` 32 (the
  original 256/128 values overflowed a test-thread stack and crashed the
  Linux CI runner), `MAX_SELECTOR_NESTING_DEPTH` 64,
  `MAX_MATH_NESTING_DEPTH` 64, condition-term caps 256 — plus a guard test
  that runs every recursive parser at its cap on a 1 MiB thread so an
  over-deep cap fails locally instead of as a nameless CI crash. Three
  correctness fixes came with it (an entity-table
  panic on a multibyte prefix, the missing `&#x7F;` control-character
  reference error, and the `pre`/`listing` leading-newline rule that broke
  serialize/parse fixed points). New fuzz/property suites in both crates:
  html 236 → 262, css 232 → 260.
- **Conformance growth** (`gudea-tests`): new families c112 (canvas 2D
  subset), c113 (canvas page blit) and c114 (process launch shaping) with
  seven new result-table modes — **415 → 426 verified**, 0 failing, 0
  pending, 1 allowlisted (981 checks). 302 → 322 tests.
- **Documentation reconciliation**: stale "Planned" labels flipped where
  the code already shipped (HSTS, authored `minmax()`, dynamic `import()`,
  templates/fragments, canvas), test counts re-measured, six broken
  relative links repaired, and honest gaps tightened in
  `dependencies.md`/`security.md` (e.g. `Cargo.lock` package count, the
  exact meaning of the zero-`unsafe` measurement).

Wave 22 completes the Canvas slice end-to-end in pages: layout treats
`<canvas>` as a replaced element (synthetic cache key, spec intrinsic
size), the browser pipeline feeds script-painted bitmaps into the image
cache after scripts run, and the renderer blits them via `DrawImage`
(handle-less canvases paint transparent, never the broken-image
placeholder). `gudea-webapi` gains `ctx.canvas`, `getImageData`
(plain-array data), and `canvas.toDataURL()` (stored-format PNG). CI stayed
green on `f36233c` (run 49016809918).

Wave 21 also adds Canvas raster replay: recorded ops now paint into a
straight-RGBA buffer host-side (`Runtime::canvas_rgba_for_test`), exposing
+ fixing a setter bug (`#rgba` hex was rejected despite being documented
as accepted; now expands to `#rrggbbaa`).

Wave 21 Phase 0 (same day): `ProcessConfig` bridged into
`gudea-platform` spawn specs — env policy (deny-by-default: `env_clear` +
allowlist pass-through; full inheritance only via explicit `InheritAll`)
and working directory are now **applied** by `StdChildFactory`; resource
limits + sandbox plan ride along as data. 5 new tests (105 total).
OS-enforcement phases (Job Objects/AppContainer) remain planned.

Wave 20 (same day) adds: the Canvas 2D recording subset in `gudea-webapi`
(20 tests), two Linux-CI test fixes (Unix key-file permission pinning in
`gudea-storage` tests; separator-dependent href assertion in `gudea-ui`),
CI pinned to MSRV Rust 1.88, and the first completed dependency audits —
`cargo deny check` exit 0 (advisories/bans/licenses/sources ok; yanked
`pin-project-lite` and `owned_ttf_parser` bumped in the lockfile) and
`cargo audit` exit 0 (0 vulnerabilities; 7 allowed warnings: 3 documented
unmaintained + yanked-version notices allowed by the audit config).
Note: the first GitHub CI run on `b17a370` failed at the Test step on
Ubuntu. **CI is now green: run 48988878661 on `3b29c66` — Build ✅ Test ✅
Clippy ✅ Fmt ✅** (Ubuntu / Rust 1.88), after the two Linux test fixes
above, Linux windowing dev libraries in the workflow, an `ab_glyph`
0.2.32→0.2.33 lockfile bump (0.2.32 broke against the de-yanked
`owned_ttf_parser` 0.25.3), and two MSRV-clippy fixes at the source.

Wave 19 additionally lands: dynamic `import()` + `import.meta.url` in
`gudea-javascript` (16 tests), flexbox `wrap-reverse` geometry +
`space-evenly` wiring in `gudea-layout`/`gudea-engine`, and the
`element.style` CSSStyleDeclaration subset in `gudea-webapi` (36 tests
incl. 4 regression fixes from the wave's review). The entire workspace is
now clippy-clean under `-D warnings` (403 advisory warnings fixed across
20 parallel crate agents; remaining `#[allow]`s are documented design
decisions). Conformance: **416 scenarios / 415 verified / 1 allowlisted /
0 failing / 0 pending** (918 machine checks; c103–c110's async ordering,
message-port, pagination, foreign-content and accessibility oracles are
now machine-verified end-to-end).

## HTML engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer (WHATWG state machine subset) | `gudea-html` | **Implemented and tested** | 21 integration tests (60+ assertions) incl. token-stream contract tests |
| Start/end tags, attributes (all quoting styles) | `gudea-html` | **Implemented and tested** | |
| Comments, doctypes | `gudea-html` | **Implemented and tested** | |
| Character references (full named + numeric) | `gudea-html` | **Implemented and tested** | Full WHATWG table (2231 entries incl. 106 legacy no-semicolon, 93 two-code-point), longest-match per spec |
| Raw text / RCDATA elements (script, style, textarea, title) | `gudea-html` | **Implemented and tested** | Via `set_special_text_mode` |
| Tree construction (implied html/head/body, void elements, implied end tags, error recovery) | `gudea-html` | **Implemented and tested** | 25 tree-construction tests incl. serialization fixed-point over 22 inputs |
| Adoption agency algorithm | `gudea-html` | **Implemented and tested** | Shipped before Wave 16; table modes and forms are also implemented |
| SVG/MathML foreign content | `gudea-html` | **Implemented and tested** | Wave 16: namespace-aware DOM integration points, casing tables and serialization |
| Foster parenting | `gudea-html` | **Implemented and tested** | Shipped with the table modes work |
| Frameset | `gudea-html` | **Planned** | Still explicitly deferred |
| Template | `gudea-html` | **Implemented and tested** (documented subset) | Wave 18: template contents in a separate document fragment owned by the element (`gudea-dom::Document::template_contents`), template insertion-mode stack, formatting marker, foster parenting into a template below the innermost table, `</template>`/EOF recovery, nested templates, fragment context. Foreign (SVG/MathML) `template` elements are ordinary foreign elements. 17 tests in `crates/gudea-html/tests/template.rs`; conformance c111 machine-verified |
| Fragment parsing | `gudea-html` | **Implemented and tested** (subset) | Wave 17: `parse_fragment` with generic/table/table-body/row/cell/select/title/textarea/script/style/template contexts; unsupported contexts fall back to generic. Template contents use a real `DocumentFragment` node (`gudea-dom`), while fragment parsing returns a whole `Document` as the container. RAWTEXT-context top-level text serializes escaped (not a fixed point). Incremental/chunked parsing remains **Planned** |

The earlier strict-WHATWG divergences (`in select`, `</body>` unwinding, stray
`</p>`) were fixed against html5lib/parse5; the c29/c33/c43/c34/c36/c18
oracles were updated to the spec results. The conformance allowlist contains
one pre-existing token-stream oracle defect in c18 only. Remaining HTML gaps
are frameset and incremental parsing; adoption agency, table
modes, forms, SVG/MathML foreign content, templates and fragment parsing
(subset) are implemented.

## DOM

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Arena document tree (Document/Node/NodeId/NodeData) | `gudea-dom` | **Implemented and tested** | 22 unit tests |
| Tree mutation (append/insert/remove/detach) with cycle rejection | `gudea-dom` | **Implemented and tested** | `DomError::WouldCreateCycle` |
| Attributes (case-insensitive match, validation) | `gudea-dom` | **Implemented and tested** | |
| `text_content`, pre-order walk (`DomWalk`) | `gudea-dom` | **Implemented and tested** | |
| HTML serialization (void/raw-text elements, escaping) | `gudea-dom` | **Implemented and tested** | `serialize` + `serialize_pretty` |
| DOM events (capture/target/bubble dispatch, listeners, CustomEvent) | `gudea-dom` | **Implemented and tested** | 17 tests (60 assertions); passive listeners shipped, default actions and shadow retargeting: **Planned** |
| Live collections, mutation observers, ranges | `gudea-dom` | **Implemented and tested** | Wave 12; forms and foreign-namespace elements also implemented (129 crate tests total) |

## CSS engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer (CSS Syntax L3 subset) | `gudea-css` | **Implemented and tested** | 12 unit tests |
| Stylesheet/rule/declaration parsing with error recovery | `gudea-css` | **Implemented and tested** | 13 unit tests + round-trip integration |
| Selector AST + specificity + serialization round-trip | `gudea-css` | **Implemented and tested** | 11 unit tests + 8 integration round-trip tests |
| Selector matching against DOM | `gudea-css` / `gudea-engine` | **Implemented and tested** | Combinators, attributes, structural pseudo-classes |
| Cascade / computed styles / inheritance | `gudea-engine` | **Implemented and tested** | !important > specificity > source order; 147 colors; shorthands; flexbox properties |
| Media-query evaluation | `gudea-css` / `gudea-engine` | **Implemented and tested** (subset) | comma lists, `not`/`only`, types, min/max width/height, orientation, resolution; viewport supplied by caller. Container queries evaluated in `gudea-engine` (Wave 15); `@layer`/`@container`/`@supports`/`@page` ASTs implemented (Waves 14–16) and `@supports` conditions evaluated in the cascade (Wave 17: property declarations validated against the engine property registry, `not`/`and`/`or`/nesting; `selector()`/`font-tech()` not evaluated, custom-property tests unsupported, registry-bounded). Range syntax `(width >= 700px)` / `(400px <= width <= 800px)` parsed and evaluated for width/height/resolution (Wave 17). No `or` conditions or `calc()` values |
| CSS custom properties | `gudea-engine` | **Implemented and tested** (subset) | `--name` cascade/inheritance, `var()` with nested fallbacks, cycle detection (64-level cap). `@property` subset (Wave 17): structured rule data, registry with `inherits` filtering and initial-value on unset/invalid, syntax validation for `"*"`/`<length>`/`<color>`/`<number>` and alternations (other syntax strings accept anything — documented raw-storage limit). `env()` subset (Wave 17): `safe-area-inset-*` from `Viewport` (a `0` inset counts as unset, so the fallback applies), unknown names drop the declaration like unresolvable `var()` |
| Animations / transitions | `gudea-engine` | **Implemented and tested** (subset) | Interpolation/easing with injected clock and animated layout overrides (Wave 14) |

## Layout

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Block formatting (width/height, margins, padding, box-sizing, margin collapsing) | `gudea-layout` | **Implemented and tested** | 31 tests, 114 geometry assertions |
| Inline formatting / text line breaking | `gudea-layout` | **Implemented and tested** | Greedy breaking at whitespace; `TextMeasurer` backed by the rustybuzz/skrifa font stack (Wave 13), bitmap micro-font retained as explicit fallback |
| Positioning (absolute/relative/fixed) | `gudea-layout` | **Implemented and tested** | 7-value solve vs nearest positioned ancestor; fixed vs viewport |
| Floats (`float`, `clear`) | `gudea-layout` / `gudea-engine` | **Implemented and tested** (subset) | left/right floats, line-box intrusion, side stacking, `clear`; 27 geometry tests. No float row-wrapping, `shape-outside`, BFC-via-overflow, or table float rules |
| Flexbox (documented subset) | `gudea-layout` / `gudea-engine` | **Implemented and tested** | row/column, reverse, wrap/wrap-reverse, justify (incl. space-evenly)/align, grow/shrink/basis, gaps, `order`, `align-content`; geometry tests incl. wrap-reverse mirroring. Not supported: baseline, intrinsic sizing, fragmentation |
| Grid (documented subset) | `gudea-layout` / `gudea-engine` | **Implemented and tested** | explicit tracks (px/%/fr/repeat), gaps, lines/spans, sparse auto-placement, alignment; 24 geometry tests. `minmax()` sizing implemented layout-side via `LayoutTrackBreadth::MinMax` + `LayoutExtras` override (Wave 17, fixed-max tracks are not shrunk to fit — documented divergence); authored-CSS `minmax()` parsing in `gudea-css`/`gudea-engine` is implemented end-to-end (parser → computed style, incl. `repeat(minmax(...))` and calc-mixed lists, `gudea-css/tests/grid.rs`, `gudea-engine/tests/grid_style.rs`; an `fr` minimum is invalid). No auto-fit/fill, subgrid, dense packing, template areas, or fragmentation |
| Tables, vertical-align, UAX #14 line breaking, fragmentation | `gudea-layout` | **Partially implemented** | CSS table layout (Wave 13), the `break-*` / `@page` fragmentation subset (Wave 16) and `vertical-align: top/middle/bottom` for atomic inline boxes (Wave 17) are implemented; baseline metrics and UAX #14 line breaking remain unverified — not claimed |

## Rendering

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Display lists | `gudea-renderer` | **Implemented and tested** | Command model + builder: paint order, overflow clips, z-order, group-opacity layers (33 tests) |
| Text rendering/rasterization | `gudea-renderer` | **Implemented but not fully tested** | rustybuzz/skrifa font stack with bounded LRU outline masks; bitmap micro-font retained as explicit fallback (15 tests + 2 system-font tests ignored by default) |
| Image drawing | `gudea-renderer` | **Implemented and tested** | Image OUTPUT (PPM P6 + hand-written PNG, byte-verified) and image DECODING via the approved `image` crate (Wave 11) |
| Compositing | `gudea-renderer` | **Implemented and tested** | Software src-over, group opacity, affine transforms, gradients and box shadows (exact-pixel tested, Waves 12/16) |
| GPU back ends (wgpu-based) | `gudea-renderer` | **Implemented and tested** (opt-in) | Text atlas, gradients, shadows and offscreen group compositing; software rasterizer remains the deterministic default |

## JavaScript engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer / parser (AST) | `gudea-javascript` | **Implemented and tested** | Full ES tokenization (regex-vs-division, templates, ASI), expressions, arrows, destructuring, classes with private fields, modules syntax; spanned SyntaxErrors |
| Interpreter | `gudea-javascript` | **Implemented and tested** (subset) | Bytecode interpreter with closures, `this`, calls, exceptions, async/await and generators via microtask replay; 495 crate tests total |
| Builtins | `gudea-javascript` | **Implemented and tested** (subset) | Array/String/Object/Math builtins, JSON, RegExp, error prototypes and Promise/microtask queue implemented (Waves 11–14). Map/Set with iterators/forEach and SameValueZero keys, `Object.create/getPrototypeOf/setPrototypeOf` plus `__proto__` cycle guards (Wave 17 subset: data descriptors only — attribute-false/accessor descriptors throw; no `Symbol.*`, no real `Object.prototype`, Map/Set entries opaque to the cycle collector) |
| Garbage collector | `gudea-javascript` | **Implemented and tested** (host-driven) | Cycle collector with measured, idempotent stats (Wave 15); collection remains explicit, not automatic |
| Modules (runtime) | `gudea-javascript` | **Implemented and tested** | Live bindings, cycles, re-exports, namespace imports (Wave 13). Module top-level `await` via `eval_module_async` / `ModuleGraph::evaluate_async` (Wave 17, 9 tests). Dynamic `import()` (registry-based V1: same-namespace identity, single evaluation, dep-first, typed rejections; 10 tests) and `import.meta.url` (per-module object, specifier verbatim; 6 tests) shipped |
| test262 conformance | `gudea-javascript` | **Implemented and tested** (slice only) | test262-style conformance slice; no full-suite compatibility claim. Counts are in the milestone summary above |

## Web APIs

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| DOM bindings from JS | `gudea-webapi` | **Implemented and tested** (subset) | `getElementById`, `querySelector`, `textContent`, id/className/tagName, attributes, events; node creation/mutation, `classList` and an `innerHTML` subset (Wave 9), template-aware `innerHTML` (Wave 18); per-Runtime `window_value` ownership so isolated runtimes cannot overwrite the page window (Wave 17). 473 crate tests. `style` is the Wave 19 `CSSStyleDeclaration` subset (`getPropertyValue`/`setProperty`/`removeProperty`, camelCase accessors, `cssText`, custom properties, `!important`, two-way reflection; 36 tests) |
| `console` / timers | `gudea-webapi` | **Implemented and tested** | console capture; `setTimeout`/`clearTimeout`/intervals fire only when Rust pumps an injected clock |
| Fetch / XHR | `gudea-webapi` | **Implemented and tested** (subset) | Synchronous `fetchText`/`fetchStatus` (Wave 10) and HTTP/2 fetch integration (Wave 16); no CORS and no full XHR |
| WebSocket | `gudea-webapi` | **Implemented and tested** (subset) | WebSocket client data model (Wave 13) |
| Web Workers | `gudea-webapi` | **Implemented and tested** | Threadless, host-pumped workers with structured-clone messaging (Wave 14) |
| Timers / events | `gudea-webapi` | **Implemented and tested** | `Event`/`CustomEvent`, console and injected-clock timers (see row above) |
| Web Storage / IndexedDB | `gudea-webapi` / `gudea-storage` | **Partially implemented** | Origin-scoped `localStorage`/`sessionStorage` with quotas and persistence (Wave 10); `gudea-storage` has 131 tests. IndexedDB Planned |
| Canvas | `gudea-webapi` / `gudea-layout` / `gudea-browser` / `gudea-renderer` | **Partially implemented** (Wave 20–23) | Recording-model subset: `canvas.width/height` (300×150 defaults, spec reflection + WebIDL conversion), `getContext('2d')` stable per element (other modes → `null`), `ctx.canvas` back-reference, `fillStyle`/`strokeStyle` (spec serialization, invalid assignments ignored, `CanvasGradient` assignment supported), `lineWidth` (positive finite assignments only), `fillRect`/`clearRect`, `save`/`restore` of fill/stroke/lineWidth/CTM, **paths** (`beginPath`/`moveTo`/`lineTo`/`closePath`/`rect` plus `fill`/`stroke`; polylines only, even-odd fill, no curves), **transforms** (2×3 CTM via `translate`/`scale`/`setTransform`/`resetTransform`, applied at paint time so paths are user-space), **linear gradients** (`createLinearGradient` + `addColorStop`, straight-sRGB stop interpolation projected through the inverse CTM; `createRadialGradient` returns `null`), `getImageData` (plain-array `data`, documented typed-array divergence; throws on non-positive dimensions or an oversized region), `putImageData` (verbatim bytes, no compositing), `canvas.toDataURL()` (PNG via the first-party stored-format encoder; other types fall back to PNG per spec). Ops replay to straight RGBA (`Runtime::canvas_rgba_for_test`): identity-transform rects keep the Wave-22 pixel-center/src-over/negative-flip path bit-for-bit, transformed rects and path fills use an even-odd scanline filler, strokes use a documented one-sample-per-device-pixel DDA with integer-`lineWidth` perpendicular thickness (no antialiasing/joins/caps), `hsl()`/`hsla()`/`var()` styles replay transparent, backings above the pixel cap replay to `None`; the result **blits into rendered pages**: layout replaced boxes + synthetic cache keys, browser feeds bitmaps after scripts, renderer DrawImage (handle-less canvases paint transparent, never the broken-image placeholder). 63 webapi tests + layout/renderer/browser e2e. Remaining: text, curves, patterns, images, `clip`, `globalAlpha`/compositing modes, shadow/filter, `toBlob` (needs async tasks — absent, so calling it throws), radial gradients, `OffscreenCanvas` |

## Networking

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| HTTP/1.1 | `gudea-network` | **Implemented and tested** | Parse/serialize round-trips, Content-Length + chunked + trailers, persistence metadata (41 tests) |
| HTTPS fetch (`fetch_url`) | `gudea-network` | **Implemented and tested** | HTTP + HTTPS via rustls/webpki-roots, redirects with limit, Host/User-Agent headers, HTTPS-first default (loopback exempt). Synchronous; integrated with cache/304 revalidation and cookies via `FetchSession` (Wave 9); protocol preference is data, no ALPN automation |
| HTTP/2 | `gudea-network` | **Partially implemented** | Multiplexed streams with per-stream flow control and error isolation, fetch integration (Waves 15–16); protocol preference is caller-reported data |
| HTTP/3 (QUIC) | `gudea-network` | **Partially implemented** (Phase 1 data layer) | Wave 17: QUIC varint codec, HTTP/3 frame-type tags + frame-header codec, Alt-Svc discovery parsing and protocol selection. Wave 23 Phase 1 (`src/quic.rs`, 60 tests): long/short packet headers with 1–4-byte truncated packet numbers (RFC 9000 A.3 reconstruction), `STREAM`/`MAX_DATA`/`MAX_STREAM_DATA`/`DATA_BLOCKED`/`STREAM_DATA_BLOCKED`/`PING`/`CONNECTION_CLOSE`/`NEW_CONNECTION_ID`/`RETIRE_CONNECTION_ID` codecs, out-of-order `StreamAssembler` with per-stream/count caps, a synchronous `QuicTransport` seam with an in-memory loopback fake, and a **deliberately non-interoperable** QPACK-literal HTTP/3 request client. Zero new dependencies, zero `unsafe`. **Not claimed:** UDP sockets, TLS 1.3/ALPN, packet/header protection, congestion control, loss recovery, ACKs, connection-ID management — wire interoperability is explicitly out of scope, and a real transport needs a new ADR + dependency approval (Phase 2) |
| TLS | `gudea-network` | **Implemented and tested** (infrastructure) | Handled by audited rustls 0.23 + webpki-roots; never hand-rolled ([dependencies.md](dependencies.md)). HSTS subset implemented and tested (`gudea-network/src/hsts.rs`, `FetchSession`-wired; no preload/PSL/persistence); revocation/pinning Planned |
| DNS | `gudea-network` | **Partially implemented** | System resolver used by the connection layer; hosts/cache/resolver facade with injected time implemented (Wave 14), no DNS packets sent. Full custom resolver Planned |
| Cookies (RFC 6265) | `gudea-network` | **Implemented and tested** | Set-Cookie parsing, jar storage/retrieval semantics, domain/path matching, expiry, `__Host-`/`__Secure-` prefixes |
| HTTP cache | `gudea-network` | **Implemented and tested** (RFC 9111 subset) | Cache-Control/Age/Expires, validators (ETag/Last-Modified), conditional headers, 304 merge; caller-injected clock. Network `206` responses are never stored (partial bodies cannot poison the plain URL key); a single-range request may be synthesized by slicing a fresh stored `200`, while multi-range/malformed/`If-Range` requests and all ranged network responses bypass cache storage. No range merging/shared-cache sharing; Vary variants and opt-in persistence implemented |
| Connection layer | `gudea-network` | **Implemented and tested** | std::net::TcpStream with timeouts, tested against a loopback listener (no external network) |

## Privacy Shield

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Ad/tracker blocking | `gudea-privacy` | **Partially implemented** | Rule engine + request classifier + precedence ($important > @@ exception > block) + matched-rule reporting implemented; element hiding with combinators/`:has()`/has-text and regex `$removeparam`/`$replace` enforced in fetch and rendering (161 tests). Full uBO syntax and scriptlets: **Planned** |
| Fingerprinting defense | `gudea-privacy` | **Partially implemented** | Header normalization policy + navigator-masking hints as data (deterministic, tested); live application in network/DOM layers: **Planned** |
| HTTPS-first | `gudea-network` | **Implemented and tested** (policy) | Mode + upgrade/fallback decision table, localhost exemptions; HTTPS fetch via audited rustls is implemented. HSTS subset implemented and tested (outranks HTTPS-first Disabled; no preload/PSL/persistence); pinning/revocation Planned |
| No advertising telemetry / no browsing-data collection by default | policy | **Planned** (policy adopted; enforcement lands with the features) | Stance fixed in [security.md](security.md) |

## Privacy Capsules

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Privacy Capsules (isolated browsing contexts) | `gudea-privacy` | **Planned** | |

## Performance core

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tab suspension | `gudea-tabs` | **Implemented and tested** (model) | Suspension policy, sessions and workspaces; 61 tab tests. No OS memory telemetry |
| Performance dashboards | `gudea-devtools` | **Implemented and tested** (harness) | 16 live-measured stages with text/JSON reports; no speed or cross-browser claims |

## UI

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| CLI front end (`parse`/`tokens`/`bench`/`render`/`run`/`eval`/`script`/`forms`) | `gudea-browser` | **Implemented and tested** | 138 tests; full HTML → image pipeline, privacy policy, images, visible form controls, viewport-aware rendering |
| Native window | `gudea-ui` | **Implemented but not fully tested** | winit window + wgpu presentation; URL navigation, address bar/tabs, F3 reader, Ctrl+K palette, F12 DevTools, Ctrl+H/B/J data panels, settings JSON. Left-click page DOM/link targeting implemented and tested (subset via `gudea-layout::hit_test`); downloads shell wiring (Wave 17: `download:<url>` trigger, `--download-dir`, synchronous `AboutToWait` pump into per-record `.part` file sinks, memory-only shell records). Keyboard chrome/overlays unchanged; no hover, drag, pause/cancel UI or OS save dialog |
| Vertical tabs | `gudea-ui` / `gudea-tabs` | **Planned** | |
| Workspaces | `gudea-ui` / `gudea-tabs` | **Implemented and tested** (model) | Tab tree and workspaces in `gudea-tabs`; full UI integration in progress |
| Command palette / Command Center | `gudea-ui` | **Partially implemented** | Ctrl+K palette shipped; broader Command Center Planned |
| DevTools | `gudea-devtools` | **Implemented and tested** | DOM/style/layout/display-list inspectors, benchmark dashboards and overlay model (86 tests). No live protocol or mouse inspection |
| PDF viewer | `gudea-ui` | **Planned** | |
| PDF text extraction (`gudea pdf <file.pdf>`) | `gudea-browser` | **Implemented but not fully tested** (Phase 1 subset) | Std-only document model: catalog→`/Pages`→`/Kids`, classic xref table + trailer, indirect objects, uncompressed `/Contents` (single or array), indirect `/Length`, text operators `BT ET Tf Td TD Tm T* TL Tj TJ ' "`, Latin-1 byte decoding, page `/MediaBox` and `/Font` names. Plain-text layout: `-y` then `x`, blank line between pages. 25 tests + truncation/mutation fuzz. **Unsupported (typed errors, never guessed):** any stream `/Filter` including `FlateDecode` (no inflate dependency), xref streams, incremental updates, object streams, encryption, CID/Type0/`ToUnicode` fonts, rotation/skew, glyph advances. No page rendering — visual PDF viewing remains Planned in `gudea-ui` |
| Reader mode | `gudea-ui` | **Implemented and tested** | F3 reader mode |

## Extensions

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Extensions platform | `gudea-extensions` | **Implemented and tested** (data model + separate global environment) | Manifest JSON, permissions, host matching, deny-by-default registry, audited content-script execution (127 tests). `World::Isolated` gives each extension a fresh interpreter over the shared DOM via `Runtime::isolated_from`; per-Runtime `window_value` (no last-runtime-wins window overwrite), target-correct hint/chrome cleanup on success and error paths, and minimal `chrome.runtime.id`/`getURL` (Wave 17, `..` segments rejected). This is **not** a security realm or OS sandbox; broader permissioned API surface Planned |

## Security

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Site isolation (per-site processes) | `gudea-security` | **Implemented and tested** (data model) | Origin/site model and isolation decisions; opt-in process-backed navigation demo. No OS enforcement. [architecture.md §4](architecture.md), [security.md](security.md) |
| OS sandboxing (Windows 10/11, Linux, macOS) | `gudea-platform` | **Partially implemented** (Phase 1a plumbing only) | Sandbox *plans* are data only and `EnforcementStatus` stays `PlannedNotApplied`. Wave 23 Phase 1a adds the fail-closed control plane: `EnforcementMode` (`Off` default, `JobLimits`), an `AppliedEnforcement` proof type that cannot overclaim, an `EnforcementBackend` seam, and a pre-spawn gate that **spawns nothing** and returns `SupervisorError::SandboxUnsupported` when enforcement is requested but unsupported. [ADR 0006](adr/0006-os-sandbox-enforcement.md) decides the Phase-1b path (one audited `sandbox/windows.rs` FFI module, `windows-sys` Job Objects, Windows first; Linux/macOS deferred). **Not yet adopted: zero `unsafe` still holds and children are NOT sandboxed** — no isolation claim is made anywhere |
| Secure IPC (typed, capability-checked) | `gudea-security` / `gudea-platform` | **Implemented and tested** (model + demo) | Typed length-prefixed IPC and capability attestation; `ProcessSupervisor::send()` is attestation-gated like `dispatch()` (denied attempts write zero bytes) with a read-only per-attempt decision audit log (Wave 17). Children are NOT sandboxed; attestations remain forgeable policy data, frames unauthenticated, audit log in-memory only |
| Certificate validation / HTTPS-first | `gudea-network` / `gudea-security` | **Partially implemented** | HTTPS-first decision table and rustls/webpki-roots HTTPS fetch; HSTS subset implemented and tested (`src/hsts.rs` + `FetchSession` wiring; no preload/PSL/persistence); pinning/revocation Planned |
| CSP policy model + enforcement decisions | `gudea-security` | **Implemented and tested** (subset) | default-src/script-src/style-src/img-src/connect-src, nonces/hashes/'self'/hosts; report-only, hashed source generation and live blocking Planned |
| Signed updates | `gudea-security` | **Planned** | |
| Unsafe-Rust policy (zero unsafe in first-party code) | workspace | **Implemented and tested** | Measured `unsafe` occurrences in `crates/`: **0** (grep-verified) |

## Sync

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| End-to-end encrypted sync | `gudea-sync` | **Implemented and tested** | Change journal, LWW/conflict reconciliation, ChaCha20-Poly1305 encrypted transport and PBKDF2 key derivation (99 tests). No key exchange, server authentication or network I/O |

## Original technologies

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| GUDEA Intelligence (on-device assistance) | TBD (likely `gudea-ui`/`gudea-engine`) | **Planned** | Phase 9; design not yet written — no claims made |
| Command Center | `gudea-ui` | **Partially implemented** | Ctrl+K palette shipped; broader Command Center Planned |
| Smart Memory (memory intelligence/suspension) | `gudea-tabs` | **Implemented and tested** (model) | Suspension policy, idle timeouts and persistence; broader OS memory intelligence Planned |
| Resource Intelligence (resource dashboards) | `gudea-devtools` | **Implemented and tested** (harness) | 16 live-measured benchmark stages; OS resource telemetry Planned |
| Site Inspector | `gudea-devtools` | **Planned** | Phase 9 |

---

*Reconciliation note: the lead agent reconciles this file with the actual code
after each integration (task "Workspace integration and verification"). If
this file and the code disagree, the code wins and this file is corrected.
Per-crate test counts in this file were re-measured at `f36233c`
(2026-12-13) with `cargo test -p <crate> -- --list`, counting passing tests and
excluding `#[ignore]`d ones; a workspace-wide total is only cited from a real
full-suite run.*
