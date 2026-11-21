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
| DOM | `gudea-dom` | **Implemented and tested** | Arena-based `Document`/`Node`/`NodeId`/`NodeData`; mutation with cycle rejection; attributes (ASCII case-insensitive); `text_content`; pre-order walk; HTML serialization (void + raw-text elements, escaping per the HTML fragment serialization algorithm); **DOM events** (capture/target/bubble dispatch, listener registry). 39 tests (22 unit + 17 events) |
| HTML engine (tokenizer + tree builder) | `gudea-html` | **Implemented and tested** (documented subset) | WHATWG tokenizer + tree-building parser producing `gudea_dom::Document`, **full 2231-entry named character reference table**. 57 tests (29 tokenizer, 25 tree construction incl. serialization fixed-point, 3 entity-table). NOT included (Planned): adoption agency algorithm, SVG/MathML foreign content, foster parenting, frameset, template, fragment parsing, incremental parsing |
| CSS engine (parsing foundation) | `gudea-css` | **Implemented and tested** (parsing foundation) | CSS Syntax L3 tokenizer subset; stylesheet/rule/declaration parsing with error recovery; selector AST; specificity; serialization round-trip. 46 tests. NOT included (Planned): media-query evaluation, animations |
| Style engine (matching, cascade, computed styles) | `gudea-engine` | **Implemented and tested** | Selector matching vs DOM (combinators, attributes, structural pseudo-classes), cascade (!important > specificity > source order), inheritance, value computation (147 named colors, em/rem/%, shorthands). 31 tests |
| Layout engine | `gudea-layout` | **Implemented and tested** (core) | Box tree, block formatting + margin collapsing, inline line breaking, white-space/text-align, absolute/relative/fixed positioning, clip rects. 31 tests (114 geometry assertions). Text metrics = documented placeholder measurer |
| Renderer | `gudea-renderer` | **Implemented and tested** (software reference back end) | Display list + builder (paint order, clips, layers), deterministic software rasterizer (src-over, group opacity), 5x7 bitmap micro-font placeholder, PPM + hand-written PNG output. 33 tests |
| JavaScript engine | `gudea-javascript` | **Partially implemented** | ES tokenizer + parser + spanned AST (ASI, regex-vs-division, destructuring, classes, modules syntax): **Implemented and tested** (75 tests). Bytecode/interpreter/GC/module evaluation: **Planned** |
| Networking | `gudea-network` | **Implemented and tested** (foundation) | HTTP/1.1 messaging (parse/serialize/chunked/trailers/round-trips), RFC 6265 cookies, loopback-tested connection layer. 41 tests. TLS/HTTP2/HTTP3/cache: **Planned** |
| Privacy Shield | `gudea-privacy` | **Partially implemented** | Rule engine + request classifier + precedence ($important > @@ > block) + matched-rule reporting: **Implemented and tested** (49 tests, synthetic rules). Element hiding, full EasyList compat, live header/navigator masking: **Planned** |
| Storage | `gudea-storage` | **Implemented and tested** | Crash-safe KV (torn-tail recovery, compaction), history, bookmarks (cycle-safe tree), downloads, private-mode memory engine. 19 tests (149 assertions) |
| CLI front end | `gudea-browser` | **Implemented and tested** | `gudea` binary: `parse`, `tokens`, `bench`, `render` (HTML → PNG/PPM end-to-end through the full engine pipeline), `--version`. 20 tests. `bench` reports real measured timings; no numbers are cited in the docs |
| Cross-crate tests + conformance harness | `gudea-tests` | **Implemented and tested** | Fixture/round-trip/DOM-contract suites + runtime-driven conformance harness over `conformance/scenarios/` (corpus verification runs as the corpus lands) |
| First-party dependency policy | workspace | **Implemented and tested** | Std-only first-party code; zero third-party dependencies (verified against `Cargo.lock`); zero `unsafe` occurrences in `crates/` (verified by grep). **Workspace total: 469 tests, 0 failed** |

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
| Selector matching against DOM | `gudea-css` / `gudea-engine` | **Planned** | |
| Cascade / computed styles / inheritance | `gudea-engine` | **Planned** | |
| Media-query evaluation | `gudea-css` / `gudea-engine` | **Planned** | |
| Animations / transitions | `gudea-engine` | **Planned** | |

## Layout

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Block formatting (width/height, margins, padding, box-sizing, margin collapsing) | `gudea-layout` | **Implemented and tested** | 31 tests, 114 geometry assertions |
| Inline formatting / text line breaking | `gudea-layout` | **Implemented and tested** | Greedy breaking at whitespace; `TextMeasurer` trait with documented fixed-width placeholder until the font stack lands |
| Positioning (absolute/relative/fixed) | `gudea-layout` | **Implemented and tested** | 7-value solve vs nearest positioned ancestor; fixed vs viewport |
| Floats | `gudea-layout` | **Planned** | |
| Flexbox | `gudea-layout` | **Planned** | |
| Grid | `gudea-layout` | **Planned** | |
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
| Tokenizer / parser (AST) | `gudea-javascript` | **Implemented and tested** | 75 tests (~120 assertions): full ES tokenization (regex-vs-division, templates, ASI), expressions/precedence, arrows, destructuring, classes with private fields, modules syntax; spanned SyntaxErrors |
| Interpreter | `gudea-javascript` | **Planned** | Interpreter before any JIT |
| Garbage collector | `gudea-javascript` | **Planned** | |
| Modules | `gudea-javascript` | **Planned** | |
| test262 conformance | `gudea-javascript` | **Planned** | No compatibility claims until suites run ("not yet measured") |

## Web APIs

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| DOM bindings from JS | `gudea-webapi` | **Planned** | |
| Fetch / XHR | `gudea-webapi` | **Planned** | |
| WebSocket | `gudea-webapi` | **Planned** | |
| Web Workers | `gudea-webapi` | **Planned** | |
| Timers / events | `gudea-webapi` | **Planned** | |
| Web Storage / IndexedDB | `gudea-webapi` / `gudea-storage` | **Planned** | Profile storage (KV/history/bookmarks/downloads) is **Implemented and tested** in `gudea-storage` (19 tests); web-exposed storage awaits the JS engine |
| Canvas | `gudea-webapi` | **Planned** | |

## Networking

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| HTTP/1.1 | `gudea-network` | **Implemented and tested** | Parse/serialize round-trips, Content-Length + chunked + trailers, persistence metadata (41 tests) |
| HTTP/2 | `gudea-network` | **Planned** | |
| HTTP/3 (QUIC) | `gudea-network` | **Planned** | |
| TLS (via audited infrastructure, e.g. rustls) | `gudea-network` | **Planned** | Never hand-rolled ([dependencies.md](dependencies.md)) |
| DNS | `gudea-network` | **Partially implemented** | System resolver used by the connection layer; custom resolver Planned |
| Cookies (RFC 6265) | `gudea-network` | **Implemented and tested** | Set-Cookie parsing, jar storage/retrieval semantics, domain/path matching, expiry, `__Host-`/`__Secure-` prefixes |
| HTTP cache | `gudea-network` | **Planned** | |
| Connection layer | `gudea-network` | **Implemented and tested** | std::net::TcpStream with timeouts, tested against a loopback listener (no external network) |

## Privacy Shield

| Feature | Crate | Status | Notes |
| --- | --- | --- | --- |
| Ad/tracker blocking | `gudea-privacy` | **Partially implemented** | Rule engine + request classifier + precedence ($important > @@ exception > block) + matched-rule reporting: **Implemented and tested** (49 tests, synthetic rules). Element hiding, full EasyList/uBO syntax: **Planned** |
| Fingerprinting defense | `gudea-privacy` | **Partially implemented** | Header normalization policy + navigator-masking hints as data (deterministic, tested); live application in network/DOM layers: **Planned** |
| HTTPS-first | `gudea-privacy` / `gudea-network` | **Planned** | |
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
| Native window/tabs/address bar | `gudea-ui` | **Planned** | Phase 7 |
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
| CSP enforcement | `gudea-security` | **Planned** | |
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
