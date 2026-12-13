# Changelog

All entries are verified milestones: every wave was built, tested, audited and
passed only after a green workspace run. No performance or compatibility
number appears here without a live measurement behind it; see
[documentation/status.md](documentation/status.md) for the authoritative
feature matrix and [documentation/benchmarks.md](documentation/benchmarks.md)
for how measurements are produced.

## Wave 23

Run as eight parallel agents on disjoint crates, integrated by the lead.

- **Canvas depth** (`gudea-webapi`): paths (`beginPath`/`moveTo`/`lineTo`/
  `closePath`/`rect`/`fill`/`stroke`, polylines, even-odd fill),
  `strokeStyle` + `lineWidth`, 2×3 CTM (`translate`/`scale`/`setTransform`/
  `resetTransform`, applied at paint time), linear gradients
  (`createLinearGradient` + `addColorStop`, live after assignment) and
  `putImageData`. `CanvasOp` gained `Fill`/`Stroke`/`PutImageData` and a
  `transform`; the save/restore state grew stroke + CTM. Identity-transform
  `fillRect`/`clearRect` rasterization was proved **bit-identical** to
  Wave 22 over 100,500 randomized cases. Canvas tests 34 → 63; crate
  473 → 502. Still non-goals: curves, text, antialiasing, `clip`, patterns,
  `drawImage`, `OffscreenCanvas`, radial gradients (`null`) and `toBlob`
  (absent — throws).
- **Sandbox Phase 1a + ADR 0006** (`gudea-platform`): `EnforcementMode`
  (`Off` default / `JobLimits`), `AppliedEnforcement` proof type that cannot
  overclaim, `EnforcementBackend` seam, and a **fail-closed pre-spawn gate**
  returning `SupervisorError::SandboxUnsupported` without spawning when
  enforcement is requested but unsupported. ADR 0006 accepts a narrow
  audited `sandbox/windows.rs` FFI module (`windows-sys` Job Objects,
  `deny(unsafe_code)` + scoped allow) as Phase 1b — **not adopted yet**:
  zero `unsafe` still holds and children are **not sandboxed**.
  105 → 129 tests.
- **PDF text extraction** (`gudea-browser`): std-only defensive reader for
  uncompressed classic-xref PDFs (`extract_pdf_text`/`pdf_text`) plus a
  `gudea pdf <file.pdf>` subcommand; catalog→`/Pages`→`/Kids`, indirect
  objects and `/Length`, single-or-array `/Contents`, text operators
  `BT ET Tf Td TD Tm T* TL Tj TJ ' "`, Latin-1 decoding, documented
  plain-text layout. Every unsupported feature (any `/Filter` incl. Flate,
  xref streams, incremental updates, object streams, encryption,
  CID/ToUnicode, rotation) is a **typed error**. 140 → 166 tests.
- **QUIC Phase 1** (`gudea-network`): pure-Rust packet layer — long/short
  headers with 1–4-byte truncated packet numbers (RFC 9000 A.3), the
  `STREAM`/`MAX_DATA`/`MAX_STREAM_DATA`/blocked/`PING`/`CONNECTION_CLOSE`/
  `NEW_CONNECTION_ID`/`RETIRE_CONNECTION_ID` codecs, an out-of-order
  `StreamAssembler` with caps, a synchronous `QuicTransport` seam with an
  in-memory loopback fake, and a deliberately **non-interoperable**
  QPACK-literal HTTP/3 client. 60 tests; 582 → 642. No sockets, TLS/ALPN,
  encryption, congestion control or loss recovery — interop not claimed.
- **JS async/generator replay fix** (`gudea-javascript`): the trace now
  snapshots loop and block environments across suspensions, so
  `await`/`yield` in a loop resumes at the right iteration instead of
  re-deriving the counter (one test previously hung, one gave wrong
  values). Three previously `#[ignore]`d tests now pass + three new ones:
  **517 passed, 0 ignored** (was 511 + 3 ignored). Documented gaps remain:
  `catch`/`switch` scopes are not snapshotted; `for…of` over a generator
  re-derives items across a suspension.
- **Parser hardening** (`gudea-html`/`gudea-css`): nine reproducible **stack
  overflows** converted to typed errors behind **measured** caps
  (`MAX_RULE_NESTING_DEPTH` 32, `MAX_SUPPORTS_NESTING_DEPTH` 32,
  `MAX_SELECTOR_NESTING_DEPTH` 64, `MAX_MATH_NESTING_DEPTH` 64,
  condition-term caps 256). The first attempt used 256/128 and still crashed:
  a guard test now runs every recursive parser at its cap on a 1 MiB thread,
  so an over-deep cap fails locally instead of as a nameless CI abort. Plus
  three correctness fixes (entity-table
  panic on a multibyte prefix, missing `&#x7F;` control-ref error,
  `pre`/`listing` leading-newline rule that broke serialize/parse fixed
  points). New fuzz/property suites: html 236 → 262, css 232 → 260.
- **Conformance growth** (`gudea-tests`): new families c112 (canvas 2D
  subset), c113 (canvas page blit), c114 (process launch shaping) and seven
  new result-table modes — **415 → 426 verified**, 0 failing, 0 pending,
  1 allowlisted (981 machine checks). 302 → 322 tests.
- **Documentation reconciliation**: stale "Planned" labels flipped where the
  code shipped (HSTS, authored `minmax()`, dynamic `import()`,
  templates/fragments, canvas), counts re-measured, six broken relative
  links repaired, and honest gaps tightened in `dependencies.md`/
  `security.md` (lockfile package count; the precise meaning of the
  zero-`unsafe` measurement, which greps `forbid(unsafe_code)` attributes
  too).

Verification (final integrated run, 2026-12-13):
`cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets
-- -D warnings` exit 0 (with the three documented MSRV-clippy allowances);
`cargo test --workspace` → **4,991 passed, 0 failed, 25 ignored across 168
suites**; `cargo check --workspace --all-targets` exit 0 on the pinned MSRV
Rust 1.88; conformance **114 files / 427 scenarios / 426 verified / 1
allowlisted / 0 failing / 0 pending**. CI green on `ddfdf0b`
(run 49154757388).

Two integration lessons from this wave's CI debugging, both now enforced
rather than remembered:

* **Stack-depth caps must be measured, not guessed.** The parser caps were
  first set to 256/128, which passes on a 2 MiB stack but aborted the Linux
  runner with `STATUS_STACK_OVERFLOW`. Caps are now measured against real
  consumption and a guard test drives every recursive parser at its cap on a
  1 MiB thread.
* **MSRV must be checked with `--all-targets`.** A test file that only newer
  rustc accepts (`T = &str` vs `T = str` inference) compiled locally but
  failed inside `cargo test` on 1.88 with no per-test name. CI now runs
  `cargo check --workspace --all-targets` on 1.88 as its own annotated step,
  and test output is de-colorized so failures are never anonymous.

All entries are verified milestones: every wave was built, tested, audited and
pushed only after a green workspace run. No performance or compatibility
number appears here without a live measurement behind it; see
[documentation/status.md](documentation/status.md) for the authoritative
feature matrix and [documentation/benchmarks.md](documentation/benchmarks.md)
for how measurements are produced.

## Waves 21–22

- **Canvas raster replay** (`gudea-webapi`): recorded 2D operations now paint
  into a straight-RGBA buffer host-side (`Runtime::canvas_rgba_for_test`):
  src-over fills, pixel-center coverage, `clearRect` clearing to transparent,
  and `save`/`restore` as replay no-ops because each recorded fill captures its
  effective `fillStyle`. The wave exposed and fixed a real setter bug: the
  documented-but-rejected `#rgba` hex form now expands to `#rrggbbaa`.
  Honest limits: `hsl()`/`hsla()`/`var()` fill styles replay transparent, and
  backings above the rasterizer pixel cap replay to `None`.
- **`<canvas>` blits into rendered pages, end to end** (`gudea-layout`,
  `gudea-browser`, `gudea-renderer`): layout treats `<canvas>` as a replaced
  element with the spec intrinsic size (300×150 default, `width`/`height`
  attributes honoured) under a synthetic image-cache key; the browser pipeline
  rasterizes script-painted canvases after scripts run and feeds the bitmaps
  into the image cache; the renderer blits them through the existing
  `DrawImage` path. A canvas with no bitmap paints nothing (transparent) and
  never the broken-image placeholder.
- **Canvas accessors** (`gudea-webapi`): `ctx.canvas` back-reference,
  `getImageData(x, y, w, h)` returning a plain `Array` (documented typed-array
  divergence; non-positive dimensions and oversized regions throw), and
  `canvas.toDataURL(type?)` encoding the current raster as PNG through the
  first-party stored-format encoder (other types fall back to PNG per spec).
  Canvas coverage at the end of Wave 22: 34 tests in
  `crates/gudea-webapi/tests/canvas_tests.rs`. Still missing: `toBlob`,
  `putImageData`, paths, text, transforms, gradients, patterns, images and
  `OffscreenCanvas`.
- **`ProcessConfig` → `ChildSpec` bridge** (Wave 21 Phase 0, `gudea-platform`):
  every spawn specification is now built from the supervisor's `ProcessConfig`
  template. The environment is deny-by-default (`env_clear` plus allowlist
  pass-through; full inheritance only through the explicit
  `EnvPolicy::InheritAll` opt-in) and the working directory is **applied** by
  `StdChildFactory` at spawn. Resource limits and the sandbox plan are still
  carried as data only: no OS sandbox is applied and children are **not**
  sandboxed. 5 new tests (105 in the crate).
- **No dependency was added** by either wave: canvas recording, raster replay,
  the PNG `data:` URL encoder and the process-config bridge are all first-party
  code over the existing approved infrastructure crates.

Verification: `cargo clippy --workspace --all-targets -- -D warnings` exits 0
and `cargo fmt --all -- --check` is clean on these commits; the workspace MSRV
is Rust 1.88 and CI installs and pins that toolchain. GitHub CI is green on
`3b29c66` (run **48988878661** — the first fully-green run: Build ✅ Test ✅
Clippy ✅ Fmt ✅) and stayed green on `f36233c` (run **49016809918**).
Conformance is unchanged at **415 verified / 1 allowlisted / 0 failing /
0 pending** (111 files / 416 scenarios; 918 machine checks). No workspace-wide
test total is cited for these waves: the authoritative full-suite run follows
the next integration.

## Wave 20

- **Canvas 2D (recording subset)** in `gudea-webapi`: `canvas.width/height`
  with spec defaults (300×150), attribute reflection and WebIDL conversion;
  `getContext('2d')` stable per element (other modes → `null`);
  `fillStyle` with spec serialization/ignore rules; `fillRect`/`clearRect`;
  `save`/`restore`. Ops are recorded host-side (no rasterization yet) and
  exposed via the documented `Runtime::canvas_ops_for_test` seam. 20 tests.
- **Linux CI fixes** (first GitHub CI run failed at the Test step):
  `gudea-storage` credential FileKey tests now pin `0o600` under
  `#[cfg(unix)]` so the Unix permission check passes; `gudea-ui` href
  resolution test split by `cfg(windows)` (Unix `Path` semantics differ).
  GPU/winit, font-discovery, fixed-port and tempdir hypotheses were ruled
  out by inspection. A green CI run was observed later (see the
  Verification paragraph below).
- **Dependency audits completed**: `cargo-deny 0.22.3` and `cargo-audit
  0.23.0` installed and run — `cargo deny check` exit 0 after bumping two
  yanked transitive crates in `Cargo.lock` (`pin-project-lite` 0.2.18→0.2.19,
  `owned_ttf_parser` 0.25.1→0.25.3); `cargo audit` exit 0 (0 vulnerabilities,
  7 allowed warnings). CI pinned to Rust 1.88 (MSRV).
- **Scouting reports** (no code): OS sandboxing (recommend ADR-first,
  one audited `sandbox::windows` FFI module in `gudea-platform`, Windows
  Job-Object limits → AppContainer; also found real children currently
  inherit the full parent environment — `env_clear` bridge is Phase 0),
  QUIC transport options, JIT feasibility vs the zero-unsafe policy, and
  PDF viewer phasing. NEEDS-DECISION items; see the Wave 20 notes in
  `documentation/status.md`.

Verification: touched suites 887 passed / 0 failed; fmt + clippy `-D
warnings` clean on touched crates. **First fully-green GitHub CI run:
48988878661 on `3b29c66` — Build ✅ Test ✅ Clippy ✅ Fmt ✅** (Ubuntu,
Rust 1.88). Getting there took three fixes: Linux windowing dev libraries
in the workflow, `ab_glyph` 0.2.33 (0.2.32 broke against the de-yanked
`owned_ttf_parser` 0.25.3), and two MSRV-clippy-only lints fixed at the
source (`const_is_empty` in benchmarks tests, `useless_conversion` in
engine tests) plus three purely-stylistic 1.88-only lints allowed in CI
(`uninlined_format_args`, `manual_flatten`, `nonminimal_bool`).

## Wave 19

- **Dynamic `import()` and `import.meta`**: `import(specifier)` resolves
  through the same registry static imports use (modules already in the graph
  plus resolver-supplied sources), evaluates the target's dependency closure
  dependency-first exactly once, and fulfils with the identical namespace
  object static imports see; unknown/non-string specifiers and
  top-level-`await` targets under synchronous evaluation reject with a
  `TypeError`. `import.meta` is a per-module object (created once, like the
  spec's `[[ImportMeta]]`) whose `url` is the module's specifier verbatim
  (V1 has no URL resolution layer), bound in the module environment so
  functions defined in a module read their own meta object whenever called;
  `import.meta` remains a `SyntaxError` in classic scripts. 10 dynamic-import
  tests + 6 `import.meta` tests (`crates/gudea-javascript/tests/`); conformance
  c79 gained machine-verified rows (pending 10 → 9).
- **Flexbox `wrap-reverse` / `justify-content: space-evenly` end-to-end**: the
  style engine already modelled both values (Wave 19 enum work); layout now
  honours them — `wrap-reverse` breaks lines like `wrap` and mirrors the
  cross axis (line stacking, `align-content` packing and per-line
  `flex-start`/`flex-end` alignment), and `space-evenly` main-axis
  distribution is wired from the computed style (geometry tests in
  `gudea-layout`, computed-style tests in `gudea-engine`).
- **`element.style` (CSSStyleDeclaration subset)**: `getPropertyValue` /
  `setProperty` / `removeProperty` (kebab-case, plus camelCase names on the
  generic methods), camelCase accessors for a documented property set
  (`color`, `backgroundColor`, `display`, `width`, `height`, `marginTop`,
  `paddingLeft`, `fontSize`, `visibility`, `opacity`, `top`), `cssText`
  get/set with CSS error recovery (invalid names/values dropped, never
  corrupting the attribute), custom properties with case preserved,
  `!important` handling, and two-way reflection with the inline `style`
  attribute (`gudea-webapi`). 32 real-JS tests.
- **Workspace hygiene / no temp clutter**: test scratch and VS Code task logs
  now live under the git-ignored `target/` directory (`.cargo/config.toml`
  routes `TEMP`/`TMP` there; the three duplicate root-logging VS Code tasks
  were removed); root `*.log` / `*-summary.txt` outputs are git-ignored and
  stray demo/log files were deleted.
- **Lint fixes**: clippy deny-level errors fixed (`absurd_extreme_comparisons`
  in the robustness fuzz test, `erasing_op` in an ignored GPU test);
  `cargo clippy --workspace --all-targets` exits 0 (advisory warnings remain,
  per the CI workflow's documented warning-only policy).

- **Conformance closure**: the last 9 pending sections (c103 async/microtask
  ordering, c107 MessagePort scheduling, c108 pagination geometry, c109
  SVG/MathML tree shape, c110 accessibility roles/names, c79 dynamic
  `import()`/`import.meta`) are now machine-verified end-to-end against the
  real engines — **415 verified / 1 allowlisted / 0 failing / 0 pending**
  (918 machine checks). HSTS (subset: no preload/PSL/persistence) and
  authored-CSS `minmax()` parsing were verified already-implemented and the
  stale "Planned/pending" documentation rows corrected.
- **20-agent finish wave**: every crate taken to zero clippy warnings
  (403 advisory warnings fixed across all crates; the workspace now passes
  `cargo clippy --workspace --all-targets -- -D warnings`, and CI gates on
  it). Reviews found and fixed 4 real `element.style` bugs (camelCase
  setters accepting `!important`, `setProperty(name, undefined)` deleting
  declarations, `split_important` false positives, non-CSS opacity
  spellings), added 14 hostile-input a11y dispatch tests and 16
  async-ordering tests, fixed a misleading `run.ps1` example, and added
  `#![forbid(unsafe_code)]` to the remaining lib/bin roots — workspace
  invariant audit confirms zero `unsafe`, zero embedded-engine deps.

Verification (final run, 2026-12-12): `cargo fmt --all -- --check` clean;
`cargo clippy --workspace --all-targets -- -D warnings` exit 0;
`cargo test --workspace` → **4732 passed, 0 failed (27 ignored)** across
160 suites; conformance **111 files / 416 scenarios / 415 verified /
1 allowlisted / 0 failing / 0 pending**. (3 async-generator replay tests
remain `#[ignore]`d: loop environment chains are not snapshotted by the
trace-replay suspension mechanism, so those cases hang on replay — a
documented suspension-redesign limitation, not a silent pass.)

## Wave 18

- **Template element**: `<template>` now follows the WHATWG tree-construction
  rules. `gudea-dom` gains a `DocumentFragment` node type and
  `Document::template_contents`/`template_contents_of`: a template's children
  are stored in a detached fragment owned by the element (the
  `HTMLTemplateElement.content` model) and serialized as the element's
  content. `gudea-html` gains the "in template" insertion mode (with the
  template-mode stack), the formatting marker, template-aware foster
  parenting, `</template>` recovery, EOF-in-template recovery, nested
  templates and a `template` fragment context. Foreign (SVG/MathML)
  `template` elements are ordinary foreign elements. Downstream consumers
  updated: `innerHTML` get/set preserves template contents (`gudea-webapi`),
  the DevTools DOM inspector has a `fragment` node type, layout treats a
  fragment as a transparent container, and range/serialization handles the
  new node. New tests in `crates/gudea-html/tests/template.rs` and
  `crates/gudea-dom/tests/template_contents.rs`, plus conformance scenario
  c111. Verified: `cargo test --workspace` → **4635 passed, 0 failed
  (27 ignored)**; conformance **111 files / 416 scenarios / 405 verified /
  1 allowlisted / 0 failing / 10 pending**.

## Wave 17

- **Documentation reconciliation**: the detailed status tables, roadmap phase
  overview, README milestone table and MSRV references now agree with the
  Wave 16 milestone summary and changelog.
- **Windows checkout correctness**: a root `.gitattributes` pins LF endings so
  byte-exact HTML fixtures don't fail under `core.autocrlf=true`.
- **Module top-level `await`** (documented subset): `parse_module` accepts
  `await` at module top level (still rejected in classic scripts and nested
  non-async functions); `ModuleGraph::evaluate_async` and `eval_module_async`
  drive suspended module bodies through the existing host-pumped FIFO
  microtask queue, preserving dependency-first ordering. Synchronous
  `evaluate` reports a clear error for such graphs. No new dependency, no
  implicit event loop, no JIT — JIT remains Planned.
- **Separate content-script global environment**: `Runtime::isolated_from`
  builds a fresh interpreter over shared host state; `ContentScriptRunner`
  gains `World::Shared` (default) and `World::Isolated`, giving each extension
  its own globals while sharing the DOM, console, timers and storage. This is
  **not** a JS realm, sandbox or privilege boundary. 6 new tests. No new
  dependency.
- **Download transfer**: injected `DownloadTransport`/`DownloadSink` seams and
  a host-pumped `DownloadDriver` keep `gudea-downloads` std-only and fully
  deterministic (8 tests, including per-record sink separation). `FetchSession::fetch_with_headers` carries a real
  `Range` request, and `gudea-ui::download_io` supplies the HTTP adapter plus a
  safe `.part` file sink that renames on commit (5 tests). No OS save dialog,
  UI buttons or virus scanning; reported totals are not yet stored on records.
- **Mouse link clicking**: deterministic `gudea-layout::hit_test` over the box
  tree (reverse paint order, ancestor clips, fragment-rect inline hits);
  `RenderedPage` retains its layout and anchor list; the native window maps
  physical clicks to page CSS pixels and follows the enclosing `<a href>`
  (relative hrefs resolved, non-navigable schemes ignored). No hover, drag,
  chrome/panel mouse input, form activation or JS click dispatch. 7 layout
  tests + browser/UI integration tests.
- **Cache 206-poisoning fix**: `206 Partial Content` is removed from the
  cacheable-status list and guarded in `insert`/`apply_revalidation` — a
  partial body is never stored under the method+URL key and never evicts or
  replaces a stored full response. A single-range request may be synthesized
  by slicing a fresh stored `200` (`cache::range`); multi-range, malformed
  and `If-Range` requests bypass lookup and no ranged network response is
  stored. Deterministic regression tests at store and session level. No
  range merging is claimed.
- **CSS media range syntax**: `(width >= 700px)`, `(600px <= width)` and
  double-bound forms parse into a typed `MediaRangeFeature` (canonical
  serialization, AST fixed point) and evaluate in `gudea-engine` for
  `width`/`height`/`resolution`. No `or` conditions, `calc()` values or
  discrete-feature ranges.
- **DOM Range**: `selectNode`, `selectNodeContents` and `collapse` on top of
  the existing boundary-point model, with 4 integration tests (21 in the
  range target). No live-range behavior.
- **Accessibility**: `aria-pressed` is now carried in `AxState` (with
  `is_empty` updated) and covered by tests; `attr_is_true` collapses
  `"mixed"` to `false`, which stays documented.
- **`:has()` matching**: relative selectors are now evaluated forward in
  `gudea-engine` (leading `> + ~` or implicit descendant, chains, lists,
  nesting and `:not(:has())`), with a new engine test. Previously the AST
  parsed but always returned false.
- **Inline `vertical-align`**: atomic inline boxes honor
  `top`/`middle`/`bottom` against the line box using their margin-box height
  (5 geometry tests). Baseline stays top-aligned: no baseline metrics exist.
  `sub`/`super`/lengths remain unsupported.
- **Downloads UI wiring**: new `gudea-ui::ShellDownloads` owns an in-memory
  `DownloadManager` with injected transport and per-record sink factory;
  `download:<url>` in the address bar enqueues (absolute http/https/`file://`
  only), `--download-dir` picks the target directory (default
  `<profile>/downloads`), and the window's `AboutToWait` pumps active
  downloads synchronously into per-record `.part` file sinks, refreshing the
  downloads panel on completion/failure. Shell records are memory-only and
  lost on exit; `file://` downloads are not copied locally (no local-file
  reader in the transport); no pause/cancel UI, threads or OS save dialog.
- **Isolated-world P0 fixes**: `window_value` moved from shared host state to
  per-`Runtime` ownership in `gudea-webapi` (isolated runtimes can no longer
  overwrite the page window or each other's), content-script hint/chrome
  installation is now saved/restored on the target runtime on both success
  and error paths, and a minimal `chrome.runtime.id` / `chrome.runtime.getURL`
  (`chrome-extension://<id>/…`, `..` segments rejected) is exposed during
  synchronous content-script evaluation. Still not a security realm.
- **Supervisor attestation gate + audit**: `ProcessSupervisor::send()` now
  runs the same attestation gate as `dispatch()` before writing any bytes
  (denied attempts write nothing), and every send/dispatch attempt appends
  exactly one record to a read-only decision audit log (monotonic sequence
  numbers, typed allow/deny reasons; no wall clock). Children remain NOT
  sandboxed; the attestation model has no expiry/revocation states.
- **AX diff/action core**: pure `diff()` over two built AX trees
  (Added/Removed/Updated with aspect flags, DOM-id keys with path fallback,
  deterministic ordering) and validated `apply()` for Focus/Activate/
  Expand/Collapse actions with typed errors. No platform accessibility
  bindings and no real dispatch.
- **HTTP/3 data slice**: new dependency-free `gudea-network::http3` module —
  RFC 9000 varint codec, HTTP/3 frame-type tags and frame-header codec
  (unknown/grease types preserved), Alt-Svc discovery parsing, and pure
  protocol selection. No QUIC transport, packets, sockets or crypto.
- **JS Map/Set + prototype statics**: `Map`/`Set` (SameValueZero keys,
  insertion order, `forEach`, live `keys()/values()/entries()` iterators,
  iterable constructors), `Object.create` (data-descriptor subset),
  `Object.getPrototypeOf`/`Object.setPrototypeOf`, and `__proto__` cycle
  rejection with visited-set guards in every prototype walk. No `Symbol.*`;
  Map/Set entries are opaque to the cycle collector (host must root them).
- **`@supports` evaluation, `@property`/`env()` subsets**: `@supports`
  conditions gate rules in the cascade (registry-validated declarations,
  `not`/`and`/`or`/nesting; no `selector()`/`font-tech()`); `@property`
  registers custom properties with `inherits` filtering, validated
  initial values and syntax checks for `"*"`/`<length>`/`<color>`/
  `<number>`; `env(safe-area-inset-*)` resolves from new `Viewport` fields
  (a `0` inset counts as unset). `Viewport` gained safe-area fields with
  `..Viewport::default()` fixes at existing literal sites.
- **HTML fragment parsing**: `parse_fragment` with generic, table-family,
  select, RCDATA (`title`/`textarea`) and RAWTEXT (`script`/`style`)
  contexts, seeded through the ordinary insertion rules with scaffold
  elements spliced out; unsupported contexts (incl. `template`) fall back
  to generic. The returned document node is the fragment container (no
  DocumentFragment type in `gudea-dom`).
- **Grid `minmax()` layout sizing**: new layout-owned
  `LayoutTrackBreadth::MinMax` track model with `LayoutExtras` overrides —
  fixed-max tracks take `max(min, max)`, flexible-max tracks join fr
  distribution with iterative freeze/redistribute at their floors.
  Authored-CSS `minmax()` parsing in `gudea-css`/`gudea-engine` is still
  pending (documented follow-up), so end-to-end `minmax()` is not claimed.
- **Lint hygiene**: unused imports relocated into the test module that uses
  them; test-support `dead_code` and per-target `unused_crate_dependencies`
  warnings annotated with justification. No test behaviour changed.

Verification: `cargo fmt --all -- --check` clean and the full
`cargo test --workspace` run green after the nine-slice wave above:
4517 tests passed, 0 failed, 25 ignored. No performance or compatibility
count is claimed.

## Wave 16 (10 parallel squads)

- `async`/`await` and generators in the JS engine via deterministic replay
  over the microtask queue; host-driven collection remains explicit.
- HTTP/2 fetch integration with protocol-preference data and the existing
  cache/cookie/privacy paths.
- Opt-in process-backed navigation demo with typed IPC and capability
  attestation (children are NOT sandboxed).
- GPU backend parity: text atlas, gradients, shadows and offscreen group
  compositing; software rasterizer remains the default.
- MessageChannel/MessagePort with transfer lists; threadless host pumping.
- CSS fragmentation subset: `break-*`, `@page` data and page-band slicing.
- SVG/MathML foreign content with namespace-aware DOM and serialization.
- New `gudea-a11y` crate: DOM+layout → accessibility tree with ARIA data.
- Encrypted sync transport (ChaCha20-Poly1305 + PBKDF2).
- WPT-style conformance c103–c110; 10 pending rows are honestly labelled.

Verification: 4199 tests passed, 0 failed; conformance 110 files / 414
scenarios / 403 verified / 1 allowlisted / 0 failing / 10 pending; audits
clean.

## Wave 15 (9 parallel squads)

- Process supervisor with typed length-prefixed IPC and capability attestation
  (fake children in tests; no OS sandbox applied).
- Host-driven JS cycle collector with measured, idempotent stats.
- HTTP/2 multiplexed streams with per-stream flow control and error isolation.
- Audited extension content-script execution in the shared page realm.
- Cascade layers (including !important reversal), container-query and nesting
  evaluation in the style engine.
- Optional wGPU raster backend; software rasterizer remains the default.
- History/bookmarks/downloads panels in the native window.
- WPT-style conformance slice c95–c102 (128 real engine checks).
- Visible form controls and `gudea forms` submission data in the CLI.

Verification: 3784 tests passed, 0 failed; conformance 102 files / 395
scenarios / 393 verified / 1 allowlisted / 0 failing / 1 pending; audits clean.

## Wave 14 (10 parallel squads)

- Animation interpolation/easing with injected clock and animated layout
  overrides; compressed PNG via `flate2` with stored fallback and an
  independent decoder round-trip test.
- CSS nesting/`&`, `:has()` AST, `@layer`/`@container` parsing (no evaluation).
- Promise + host-driven FIFO microtask queue in the JS engine.
- Threadless Web Workers with structured-clone messaging and pumped scheduling.
- DNS hosts/cache/resolver facade with injected time and no DNS packets.
- Credential store with ChaCha20-Poly1305 at rest and exact-origin capability
  gating; no OS keychain.
- F12 DevTools overlay with DOM/style/display-list/benchmark panels.
- `gudea-sync` change journal with LWW/conflict reconciliation (encryption is
  a trait only; no data leaves the process).
- Conformance c87–c94; all wave-14 scenarios machine-verified.

Verification: 3370 tests passed, 0 failed; conformance 94 files / 373
scenarios / 371 verified / 1 allowlisted / 0 failing / 1 pending (dynamic
`import()` non-goal); `cargo deny check` and `cargo audit` clean.

## Wave 13 (10 parallel squads + integration fixes)

- Real font stack: system font discovery, rustybuzz shaping, skrifa outline
  masks with a bounded LRU; bitmap font retained as explicit fallback.
- ES module runtime: live bindings, cycles, re-exports, namespace imports.
- CSS table layout and HTML form model (controls, `FormData`, validation data).
- WebSocket client subset with first-party SHA-1/base64 and deterministic masks.
- URL/URLSearchParams, TextEncoder/Decoder, Blob and structuredClone Web APIs.
- `gudea-downloads`, `gudea-platform` and site-isolation decision models.
- Native settings page, Ctrl+K command palette and viewport-aware re-render.
- Conformance c79–c86; the c19 textarea oracle was corrected to the real
  WHATWG parse/serialize fixed point, and the font scenario is now verified.

Verification: 2899 tests passed, 0 failed; conformance 86 files / 351
scenarios / 349 verified / 1 allowlisted / 0 failing / 1 pending (dynamic
`import()` non-goal); `cargo deny check` and `cargo audit` clean with a
documented rustybuzz exception.

## Wave 12 (10 parallel squads + oracle reconciliation)

- DOM: mutation observers, ranges, passive listeners and element collections.
- HTML: table-family insertion modes with implied `tbody`/`tr` and foster
  parenting; table oracles reconciled with WHATWG.
- CSS: `calc()/min()/max()/clamp()` ASTs, `:is/:where/:not/:nth-*`, `@supports`.
- Style: math evaluation and transition/animation spec data.
- Layout: min/max constraints, flex `order`/`align-content`/`space-evenly`.
- Renderer: gradients, box shadows and affine transforms in display lists.
- JS: JSON, `Function.call/apply`, error prototypes, regex string methods.
- Web APIs: intervals, `Event`/`CustomEvent`, NodeLists, element helpers.
- Network: `Vary` variants, shared directives, opt-in heuristics and cache
  persistence.
- Privacy: regex network rules, `$removeparam`/`$replace`, `:has()`/has-text.

Verification: 2346 tests passed, 0 failed; conformance 78 files / 324
scenarios / 323 verified / 1 allowlisted / 0 failing / 0 pending;
`cargo deny check` and `cargo audit` clean.

## Wave 11

- First-party RegExp engine in `gudea-javascript`: literals, `test`/`exec`,
  captures, flags, backreferences and bounded backtracking; the last pending
  conformance scenario is now verified.
- `<img>` rendering: approved `image` decoder, image boxes with intrinsic and
  attribute sizing, display-list `DrawImage`, local/data-URL sources only.
- HTTP/2 framing subset: strict frame codec, preface/SETTINGS, HPACK-lite and
  an injected-stream connection state machine (no Huffman or multiplexing).
- New `gudea-devtools` (inspectors + benchmark dashboard) and
  `gudea-extensions` (manifest/permissions/registry) crates.
- Native window reader mode (F3) with first-party article extraction.
- Workspace MSRV raised to 1.88 for `image`; audits re-run clean.

Verification: 1824 tests passed, 0 failed; conformance 76 files / 315
scenarios / 314 verified / 1 allowlisted / 0 failing / 0 pending.

## Wave 10 (pushed as `ae31f13`)

- CSS Grid subset: explicit/fractional/percentage/repeat tracks, gaps, lines,
  spans, sparse auto-placement and alignment, with geometry tests.
- Web APIs: synchronous `fetchText`/`fetchStatus`, URI encoding and
  origin-scoped `localStorage`/`sessionStorage`.
- Privacy Shield enforced in `FetchSession` (blocked requests never reach a
  socket) and in page rendering (`##` element hiding).
- Native window: engine-rasterized on-screen address bar and two-tab strip.
- JS fixes found by the test262-style corpus: sloppy `this`, `charAt(-1)`,
  `SyntaxError` constructor, regex-vs-division goal at ASI boundaries.
- Conformance c69–c76; benchmark harness expanded to 16 live stages.

Verification: 1499 tests passed, 0 failed; conformance 76 files / 315
scenarios / 313 verified / 1 allowlisted / 0 failing / 1 pending (RegExp
evaluation); `cargo deny check` and `cargo audit` clean.

## Wave 9 (pushed as `51f97fb`)

- Inline page scripts execute against the DOM before style/layout/raster;
  Web APIs gained node creation/mutation, `classList`, `innerHTML` subset,
  `Event` objects and listener removal.
- Strict HTML tree construction: `in select` mode, spec `</body>` handling and
  empty-`p` insertion for stray `</p>`; oracles reconciled with html5lib/parse5.
- CSS float/clear subset with exact geometry tests.
- `FetchSession` integrates cache freshness/304 revalidation and cookies.
- Origin-scoped `WebStorage` with quotas and persistence.
- Deterministic parser robustness fuzz tests and conformance c61–c68.

Verification: 1274 tests passed, 0 failed.

## Wave 8

- Benchmark harness completed: eight live-measured engine stages, text/JSON
  reports, no cited numbers.
- Six parallel agent waves: JS builtins, flexbox, HTTP cache/HTTPS-first,
  element hiding, Smart Memory/session persistence and `gudea-security`
  (origin model, CSP decisions, IPC capabilities).
- Native `gudea-ui` window: winit + wgpu presentation of the engine's own
  raster output, URL navigation via rustls, reload and keyboard URL entry.
- JS ↔ DOM bindings in the new `gudea-webapi` crate.

## Wave 5 (baseline of this repository snapshot)

- JS tokenizer/parser/interpreter, tab manager, border-color pipeline and
  conformance triage.

Earlier milestones (waves 1–4) built the DOM, HTML, CSS, style, layout,
renderer, networking, privacy and storage crates from scratch in Rust.
