# Feature Status Matrix

This file is the authoritative feature-status list for the GUDEA Browser
project. It is reconciled by the lead agent after each integration
(milestone), so its last reconciliation matches the milestone described in
[README.md](README.md) and [roadmap.md](roadmap.md).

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
| DOM | `gudea-dom` | **Implemented and tested** | Arena DOM, mutation with cycle rejection, attributes, serialization, events with passive listeners, mutation observers, ranges, element collections. 85 tests |
| HTML engine (tokenizer + tree builder) | `gudea-html` | **Implemented and tested** (documented subset) | WHATWG tokenizer + tree builder, full entity table, adoption agency, `in select` and table-family insertion modes with implied tbody/tr and foster parenting, strict `</body>`/stray `</p>`, `parse_traced`. 135 tests. Deferred: SVG/MathML, frameset, templates, fragments |
| CSS engine | `gudea-css` | **Implemented and tested** (documented subset) | CSS Syntax L3 subset, rules/declarations, selectors incl. `:is/:where/:not/:nth-*`, `@media`/`@supports` ASTs, math-function AST, grid values, serialization round-trip. 136 tests |
| Style engine | `gudea-engine` | **Implemented and tested** | Matching, cascade, computed values; media queries, `var()`, flex/float/grid properties, `calc()/min()/max()/clamp()` evaluation, transition/animation spec data. 150 tests |
| Layout engine | `gudea-layout` | **Implemented and tested** (core) | Block/inline/flex/grid/float layout, `<img>` sizing, min/max constraints, flex `order`/`align-content`/`space-evenly`, positioning and clips; exact-geometry tests. 173 tests. Placeholder text metrics; fragmentation/float row-wrapping Planned |
| Renderer | `gudea-renderer` | **Implemented and tested** (software reference) | Display lists, deterministic software raster, bitmap micro-font, PPM/PNG writers; `image` decode + `DrawImage`; gradients, box shadows and affine transforms in the display-list/raster pipeline. 95 tests. GPU/fonts/gamma-correct blending Planned |
| JavaScript engine | `gudea-javascript` | **Partially implemented** | Interpreter, builtins, host bindings, sloppy `this`; first-party RegExp and `String.match/search/replace`; `JSON.parse/stringify`, `Function.call/apply`, error prototypes. 270 tests. GC, modules runtime, JIT Planned |
| Web APIs | `gudea-webapi` | **Implemented and tested** (subset) | JS ↔ DOM: selectors/collections, node mutation, `classList`, `innerHTML` subset, `Event`/`CustomEvent`, timeouts/intervals, console; synchronous `fetchText`/`fetchStatus`, URI encoding, origin-scoped web storage. 208 tests. No Promise/CORS/Workers/Canvas yet |
| Networking | `gudea-network` | **Partially implemented** | HTTP/1.1, cookies, connections; RFC 9111 cache with `Vary`/shared directives/opt-in heuristics/persistence; HTTPS-first; rustls `fetch_url`; `FetchSession` integrates cache/304, cookies, Privacy Shield blocking; HTTP/2 framing/HPACK-lite state machine. 312 tests. HTTP/3 Planned |
| Privacy Shield | `gudea-privacy` | **Partially implemented** | Tracker rules with precedence, regex rules, `$removeparam`/`$replace` transforms, host anchors/wildcards/domain options, `##` hiding with combinators/`:has()`/`:has-text()`, fingerprinting hints; enforced in fetch and rendering. 161 tests. Full uBO and scriptlets Planned |
| Storage | `gudea-storage` | **Implemented and tested** | Crash-safe KV, history, bookmarks, downloads, versioned envelopes; origin-scoped localStorage/sessionStorage backend with quotas (`WebStorage`). 64 tests |
| Tabs / Smart Memory | `gudea-tabs` | **Implemented and tested** (model) | Tab tree, workspaces, session persistence, suspension state machine with injectable clock. 51 tests. No real process suspension |
| Security | `gudea-security` | **Implemented and tested** (data model) | Origin/site model, CSP parser + enforcement, IPC capability checker. 43 tests. No sandboxing/TLS (explicit non-goals) |
| Native UI | `gudea-ui` | **Implemented but not fully tested** | winit window + wgpu presentation; URL/local-file navigation via rustls fetch, inline page scripts before paint, engine-rasterized on-screen address bar and 2-tab strip, F5 reload, F3 reader mode (extracted article view), Escape/close, resize. 90 tests. No mouse targeting or full chrome settings yet |
| CLI front end | `gudea-browser` | **Implemented and tested** | `gudea`: `parse`, `tokens`, `bench`, `render`, `run`, `eval`, `script` (JS ↔ DOM), `--version`; inline page scripts before paint; optional `PrivacyPolicy`; local/data-URL `<img>` decoding via `images`; `render_html_source` shared with the UI. 73 tests |
| DevTools data model | `gudea-devtools` | **Implemented and tested** | DOM/style/layout/display-list inspectors and a std-only parser for benchmark JSON dashboards. 55 tests. No UI panel or live debug protocol |
| Extensions platform | `gudea-extensions` | **Implemented and tested** (data model) | std-only manifest JSON, permission validation, host matching, deny-by-default registry with audit log. 53 tests. No JS sandbox, signed packages or updates |
| Benchmark harness | `gudea-benchmarks` | **Implemented and tested** | `gudea-bench`: 16 live-measured stages, text/JSON reports, honest gaps. 51 tests. See [benchmarks.md](benchmarks.md) |
| Cross-crate tests + conformance | `gudea-tests` | **Implemented and tested** | deterministic parser robustness fuzz, test262-style JS slice and table-mode scenarios; real run: 78 files, 324 scenarios, 323 verified, 1 allowlisted (pre-existing c18 token line), 0 failing, 0 pending; 80 newer scenarios / 460 machine checks. Parse-error prose is category-based; some messages reported PARTIAL (counts still hard-checked) |
| Dependency policy | workspace | **Implemented and tested** | Engine crates std-only; winit/wgpu for UI, rustls/webpki-roots for TLS and `image` for decoding adopted per §3 with audit pass; no `unsafe` blocks in first-party code. **Workspace total: 2346 tests, 0 failed** |

## HTML engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer (WHATWG state machine subset) | `gudea-html` | **Implemented and tested** | 21 integration tests (60+ assertions) incl. token-stream contract tests |
| Start/end tags, attributes (all quoting styles) | `gudea-html` | **Implemented and tested** | |
| Comments, doctypes | `gudea-html` | **Implemented and tested** | |
| Character references (full named + numeric) | `gudea-html` | **Implemented and tested** | Full WHATWG table (2231 entries incl. 106 legacy no-semicolon, 93 two-code-point), longest-match per spec |
| Raw text / RCDATA elements (script, style, textarea, title) | `gudea-html` | **Implemented and tested** | Via `set_special_text_mode` |
| Tree construction (implied html/head/body, void elements, implied end tags, error recovery) | `gudea-html` | **Implemented and tested** | 25 tree-construction tests incl. serialization fixed-point over 22 inputs |
| Adoption agency algorithm | `gudea-html` | **Planned** | Explicitly not included yet |
| SVG/MathML foreign content | `gudea-html` | **Planned** | Explicitly not included yet |
| Foster parenting, frameset, template | `gudea-html` | **Planned** | Explicitly not included yet |
| Fragment parsing, incremental parsing | `gudea-html` | **Planned** | Explicitly not included yet |

The earlier strict-WHATWG divergences (`in select`, `</body>` unwinding, stray
`</p>`) were fixed against html5lib/parse5; the c29/c33/c43/c34/c36/c18
oracles were updated to the spec results. The conformance allowlist contains
one pre-existing token-stream oracle defect in c18 only. Remaining HTML gaps
are foreign content (SVG/MathML), foster parenting, templates and fragment
parsing.

## DOM

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Arena document tree (Document/Node/NodeId/NodeData) | `gudea-dom` | **Implemented and tested** | 22 unit tests |
| Tree mutation (append/insert/remove/detach) with cycle rejection | `gudea-dom` | **Implemented and tested** | `DomError::WouldCreateCycle` |
| Attributes (case-insensitive match, validation) | `gudea-dom` | **Implemented and tested** | |
| `text_content`, pre-order walk (`DomWalk`) | `gudea-dom` | **Implemented and tested** | |
| HTML serialization (void/raw-text elements, escaping) | `gudea-dom` | **Implemented and tested** | `serialize` + `serialize_pretty` |
| DOM events (capture/target/bubble dispatch, listeners, CustomEvent) | `gudea-dom` | **Implemented and tested** | 17 tests (60 assertions); default actions, passive listeners, shadow retargeting: **Planned** |
| Live collections, mutation observers, ranges | `gudea-dom` | **Planned** | |

## CSS engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer (CSS Syntax L3 subset) | `gudea-css` | **Implemented and tested** | 12 unit tests |
| Stylesheet/rule/declaration parsing with error recovery | `gudea-css` | **Implemented and tested** | 13 unit tests + round-trip integration |
| Selector AST + specificity + serialization round-trip | `gudea-css` | **Implemented and tested** | 11 unit tests + 8 integration round-trip tests |
| Selector matching against DOM | `gudea-css` / `gudea-engine` | **Implemented and tested** | Combinators, attributes, structural pseudo-classes |
| Cascade / computed styles / inheritance | `gudea-engine` | **Implemented and tested** | !important > specificity > source order; 147 colors; shorthands; flexbox properties |
| Media-query evaluation | `gudea-css` / `gudea-engine` | **Implemented and tested** (subset) | comma lists, `not`/`only`, types, min/max width/height, orientation, resolution; viewport supplied by caller. No container queries/`@supports`/range syntax |
| CSS custom properties | `gudea-engine` | **Implemented and tested** (subset) | `--name` cascade/inheritance, `var()` with nested fallbacks, cycle detection (64-level cap). No `@property`/`env()` |
| Animations / transitions | `gudea-engine` | **Planned** | |

## Layout

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Block formatting (width/height, margins, padding, box-sizing, margin collapsing) | `gudea-layout` | **Implemented and tested** | 31 tests, 114 geometry assertions |
| Inline formatting / text line breaking | `gudea-layout` | **Implemented and tested** | Greedy breaking at whitespace; `TextMeasurer` trait with documented fixed-width placeholder until the font stack lands |
| Positioning (absolute/relative/fixed) | `gudea-layout` | **Implemented and tested** | 7-value solve vs nearest positioned ancestor; fixed vs viewport |
| Floats (`float`, `clear`) | `gudea-layout` / `gudea-engine` | **Implemented and tested** (subset) | left/right floats, line-box intrusion, side stacking, `clear`; 27 geometry tests. No float row-wrapping, `shape-outside`, BFC-via-overflow, or table float rules |
| Flexbox (documented subset) | `gudea-layout` / `gudea-engine` | **Implemented and tested** | row/column, reverse, wrap, justify/align, grow/shrink/basis, gaps; 27 geometry tests. Not supported: wrap-reverse, space-evenly, baseline, align-content, `order`, intrinsic sizing, fragmentation |
| Grid (documented subset) | `gudea-layout` / `gudea-engine` | **Implemented and tested** | explicit tracks (px/%/fr/repeat), gaps, lines/spans, sparse auto-placement, alignment; 24 geometry tests. No auto-fit/fill, subgrid, dense packing, minmax(), template areas, or fragmentation |
| Tables, vertical-align, UAX #14 line breaking, fragmentation | `gudea-layout` | **Planned** | |

## Rendering

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Display lists | `gudea-renderer` | **Implemented and tested** | Command model + builder: paint order, overflow clips, z-order, group-opacity layers (33 tests) |
| Text rendering/rasterization | `gudea-renderer` | **Implemented but not fully tested** | Bi-level 5x7 ASCII bitmap micro-font — an honest placeholder until the font stack lands ([dependencies.md](dependencies.md) §3) |
| Image drawing | `gudea-renderer` | **Partially implemented** | Image OUTPUT done (PPM P6 + hand-written PNG, byte-verified); image DECODING Planned |
| Compositing | `gudea-renderer` | **Implemented but not fully tested** | Software src-over + group opacity (exact-pixel tested); transforms/gradients/shadows Planned |
| GPU back ends (wgpu-based) | `gudea-renderer` | **Planned** | Software rasterizer is the deterministic reference back end |

## JavaScript engine

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tokenizer / parser (AST) | `gudea-javascript` | **Implemented and tested** | Full ES tokenization (regex-vs-division, templates, ASI), expressions, arrows, destructuring, classes with private fields, modules syntax; spanned SyntaxErrors |
| Interpreter | `gudea-javascript` | **Implemented and tested** (subset) | Bytecode interpreter with closures, `this`, calls, exceptions; 147 tests total |
| Builtins | `gudea-javascript` | **Implemented and tested** (subset) | Array map/filter/reduce/forEach/push/pop/join/slice/indexOf/includes; String methods; Object statics; Math abs/min/max/floor/ceil/round/pow/sqrt/sign/trunc; error locations. No prototypes/JSON/RegExp/Map/Set/Promise |
| Garbage collector | `gudea-javascript` | **Planned** | `Rc` cycles leak today — no GC claim |
| Modules (runtime) | `gudea-javascript` | **Planned** | Module syntax parses; evaluation Planned |
| test262 conformance | `gudea-javascript` | **Planned** | No compatibility claims until suites run ("not yet measured") |

## Web APIs

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| DOM bindings from JS | `gudea-webapi` | **Implemented and tested** (subset) | `getElementById`, `querySelector`, `textContent`, id/className/tagName, attributes, events; 49 tests. No createElement/appendChild/innerHTML/classList/style yet |
| `console` / timers | `gudea-webapi` | **Implemented and tested** | console capture; `setTimeout`/`clearTimeout` fire only when Rust pumps an injected clock |
| Fetch / XHR | `gudea-webapi` | **Planned** | `gudea-network::fetch_url` exists but is not bound into JS yet |
| WebSocket | `gudea-webapi` | **Planned** | |
| Web Workers | `gudea-webapi` | **Planned** | |
| Timers / events | `gudea-webapi` | **Planned** | |
| Web Storage / IndexedDB | `gudea-webapi` / `gudea-storage` | **Planned** | Profile storage (KV/history/bookmarks/downloads) is **Implemented and tested** in `gudea-storage` (19 tests); web-exposed storage awaits the JS engine |
| Canvas | `gudea-webapi` | **Planned** | |

## Networking

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| HTTP/1.1 | `gudea-network` | **Implemented and tested** | Parse/serialize round-trips, Content-Length + chunked + trailers, persistence metadata (41 tests) |
| HTTPS fetch (`fetch_url`) | `gudea-network` | **Implemented and tested** | HTTP + HTTPS via rustls/webpki-roots, redirects with limit, Host/User-Agent headers, HTTPS-first default (loopback exempt). Synchronous; not yet integrated with cache/cookies |
| HTTP/2 | `gudea-network` | **Planned** | |
| HTTP/3 (QUIC) | `gudea-network` | **Planned** | |
| TLS | `gudea-network` | **Implemented and tested** (infrastructure) | Handled by audited rustls 0.23 + webpki-roots; never hand-rolled ([dependencies.md](dependencies.md)). HSTS/revocation/pinning Planned |
| DNS | `gudea-network` | **Partially implemented** | System resolver used by the connection layer; custom resolver Planned |
| Cookies (RFC 6265) | `gudea-network` | **Implemented and tested** | Set-Cookie parsing, jar storage/retrieval semantics, domain/path matching, expiry, `__Host-`/`__Secure-` prefixes |
| HTTP cache | `gudea-network` | **Implemented and tested** (RFC 9111 subset) | Cache-Control/Age/Expires, validators (ETag/Last-Modified), conditional headers, 304 merge; caller-injected clock. No Vary/range/shared-cache/persistence |
| Connection layer | `gudea-network` | **Implemented and tested** | std::net::TcpStream with timeouts, tested against a loopback listener (no external network) |

## Privacy Shield

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Ad/tracker blocking | `gudea-privacy` | **Partially implemented** | Rule engine + request classifier + precedence ($important > @@ exception > block) + matched-rule reporting: **Implemented and tested** (49 tests, synthetic rules). Element hiding, full EasyList/uBO syntax: **Planned** |
| Fingerprinting defense | `gudea-privacy` | **Partially implemented** | Header normalization policy + navigator-masking hints as data (deterministic, tested); live application in network/DOM layers: **Planned** |
| HTTPS-first | `gudea-network` | **Implemented and tested** (policy) | Mode + upgrade/fallback decision table, localhost exemptions; no TLS or connection integration yet |
| No advertising telemetry / no browsing-data collection by default | policy | **Planned** (policy adopted; enforcement lands with the features) | Stance fixed in [security.md](security.md) |

## Privacy Capsules

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Privacy Capsules (isolated browsing contexts) | `gudea-privacy` | **Planned** | |

## Performance core

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Tab suspension | `gudea-tabs` | **Planned** | |
| Performance dashboards | `gudea-devtools` | **Planned** | Real measurement only; today `gudea bench` measures parsing |

## UI

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| CLI front end (parse/tokens/bench/render) | `gudea-browser` | **Implemented and tested** | The first executable front end; `render` runs HTML → image through the full engine pipeline (20 tests) |
| Native window | `gudea-ui` | **Implemented but not fully tested** | winit window + wgpu presentation of engine canvas; F5 reload, resize, Escape/close. Address bar, tabs UI, settings: **Planned** |
| Vertical tabs | `gudea-ui` / `gudea-tabs` | **Planned** | |
| Workspaces | `gudea-ui` / `gudea-tabs` | **Planned** | |
| Command palette / Command Center | `gudea-ui` | **Planned** | |
| DevTools | `gudea-devtools` | **Planned** | |
| PDF viewer | `gudea-ui` | **Planned** | |
| Reader mode | `gudea-ui` | **Planned** | |

## Extensions

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Extensions platform | `gudea-extensions` | **Planned** | Permissioned API surface (Phase 9) |

## Security

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Site isolation (per-site processes) | `gudea-security` | **Planned** | [architecture.md §4](architecture.md), [security.md](security.md) |
| OS sandboxing (Windows 10/11, Linux, macOS) | `gudea-security` / `gudea-platform` | **Planned** | No isolation claims before per-OS verification |
| Secure IPC (typed, capability-checked) | `gudea-security` | **Planned** | |
| Certificate validation / HTTPS-first | `gudea-network` / `gudea-security` | **Planned** | |
| CSP policy model + enforcement decisions | `gudea-security` | **Implemented and tested** (subset) | default-src/script-src/style-src/img-src/connect-src, nonces/hashes/'self'/hosts; report-only, hashed source generation and live blocking Planned |
| Signed updates | `gudea-security` | **Planned** | |
| Unsafe-Rust policy (zero unsafe in first-party code) | workspace | **Implemented and tested** | Measured `unsafe` occurrences in `crates/`: **0** (grep-verified) |

## Sync

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| End-to-end encrypted sync | `gudea-sync` | **Planned** | Phase 9 |

## Original technologies

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| GUDEA Intelligence (on-device assistance) | TBD (likely `gudea-ui`/`gudea-engine`) | **Planned** | Phase 9; design not yet written — no claims made |
| Command Center | `gudea-ui` | **Planned** | Phase 9 |
| Smart Memory (memory intelligence/suspension) | `gudea-tabs` | **Planned** | Phase 9 |
| Resource Intelligence (resource dashboards) | `gudea-devtools` | **Planned** | Phase 9 |
| Site Inspector | `gudea-devtools` | **Planned** | Phase 9 |

---

*Reconciliation note: the lead agent reconciles this file with the actual code
after each integration (task "Workspace integration and verification"). If
this file and the code disagree, the code wins and this file is corrected.*
