# System Architecture

Status of this document: describes the real code of the current milestone and
the planned architecture of later phases. Every item carries a status label:
*Implemented and tested*, *Implemented but not fully tested*, *Partially
implemented*, *Planned*, or *Blocked* (legend in
[status.md](status.md)). Nothing planned is described as existing.

Related documents: [feasibility-report.md](feasibility-report.md),
[roadmap.md](roadmap.md), [dependencies.md](dependencies.md),
[security.md](security.md), [ADR 0001](adr/0001-workspace-layout.md),
[ADR 0002](adr/0002-arena-dom.md).

---

## 1. Crate map

### 1.1 Crates in this workspace today

| Crate | Responsibility | Status |
| --- | --- | --- |
| `gudea-dom` | Arena DOM, mutation, attributes, events, ranges, HTML serialization | **Implemented and tested** (140 tests) |
| `gudea-html` | WHATWG tokenizer + tree builder (full entity table, adoption agency, active formatting elements, SVG/MathML foreign content, templates); `parse()`, `tokenize()`, `parse_traced()` | **Implemented and tested** (documented subset; 236 tests; frameset and incremental parsing Planned) |
| `gudea-css` | CSS Syntax subset, rules/declarations, selectors, specificity, `@media`, serialization | **Implemented and tested** (subset; 232 tests) |
| `gudea-engine` | Style integration: matching (incl. `:has()`), cascade, computed values, media evaluation, custom properties | **Implemented and tested** (291 tests) |
| `gudea-font` | System font discovery, selection, shaping, glyph masks | **Implemented but not fully tested** (26 tests + 4 ignored) |
| `gudea-layout` | Box tree, block/inline/flex/grid/float/table layout, `<canvas>`/`<img>` replaced boxes, pagination subset, hit-testing | **Implemented and tested** (core; 297 tests) |
| `gudea-renderer` | Display lists, software rasterizer, opt-in wGPU backend, PPM/PNG output, image decoding, canvas blits | **Implemented and tested** (182 tests, 19 ignored) |
| `gudea-javascript` | ES tokenizer/parser/AST, bytecode interpreter, builtins, modules, async/await, top-level await, dynamic `import()`/`import.meta` | **Partially implemented** (511 tests; JIT Planned) |
| `gudea-webapi` | JS ↔ DOM bindings: `document`, element accessors, `style` subset, `console`, deterministic timers, events, Workers, MessagePorts, Canvas 2D recording | **Implemented and tested** (subset; 473 tests) |
| `gudea-network` | HTTP/1.1 + HTTP/2 messaging, cookies, connections, RFC 9111 cache, HSTS + HTTPS-first policy, rustls-based fetch, HTTP/3 data slice | **Partially implemented** (582 tests; QUIC transport Planned) |
| `gudea-privacy` | Privacy Shield rule engine, request classifier, element hiding, fingerprinting hints | **Partially implemented** (161 tests) |
| `gudea-storage` | Crash-safe KV, history, bookmarks, downloads, credential store, versioned envelopes | **Implemented and tested** (131 tests) |
| `gudea-downloads` | Download state machine, byte-range resume, safe filenames, transfer driver | **Partially implemented** (55 tests + 5 `gudea-ui` adapter tests) |
| `gudea-tabs` | Tab tree, workspaces, session persistence, Smart Memory suspension model | **Implemented and tested** (model; 61 tests) |
| `gudea-security` | Origin/site model, CSP parser + decisions, IPC capability tokens, attestation (data model) | **Implemented and tested** (91 tests; no OS sandbox applied) |
| `gudea-platform` | OS detection, capability probes, sandbox plans as data, process supervisor + typed IPC; `ProcessConfig` env/cwd applied at spawn | **Implemented and tested** (105 tests; limits/plan are data only, no OS sandbox applied) |
| `gudea-ui` | Native winit window; wgpu presentation of the engine canvas; address bar/tabs, reader, palette, DevTools, panels | **Implemented but not fully tested** (297 tests; page link clicks only — no hover, drag or chrome/panel mouse input) |
| `gudea-browser` | CLI `gudea` (`parse`, `tokens`, `bench`, `render`, `run`, `eval`, `script`, `forms`); shared render pipeline | **Implemented and tested** (140 tests) |
| `gudea-devtools` | DOM/style/layout/display-list inspectors, benchmark dashboards | **Implemented and tested** (86 tests) |
| `gudea-a11y` | DOM + layout → accessibility tree with ARIA roles/states/names | **Implemented and tested** (94 tests; no platform bindings) |
| `gudea-extensions` | Manifest, permissions, host matching, audited content-script execution, separate globals | **Implemented and tested** (data model; 128 tests) |
| `gudea-sync` | Change journal, LWW reconciliation, encrypted transport (ChaCha20-Poly1305 + PBKDF2) | **Implemented and tested** (99 tests; no network I/O) |
| `gudea-tests` | Cross-crate tests + runtime conformance harness over `conformance/scenarios/` | **Implemented and tested** (302 tests) |
| `benchmarks` | `gudea-bench`: 16 live-measured engine stages, text/JSON reports | **Implemented and tested** (51 tests) |

### 1.2 Planned subsystems (no crate is Planned-only)

No workspace crate is Planned-only; every crate above exists. Remaining
Planned subsystems inside existing crates: the rest of Canvas 2D in
`gudea-webapi` (paths, text, transforms, gradients, `putImageData`,
`OffscreenCanvas`; recording, raster replay and page blits are implemented),
JIT in `gudea-javascript`, the QUIC transport behind the HTTP/3 data slice in
`gudea-network`, frameset and incremental parsing in `gudea-html`, advanced
grid features and UAX #14 line breaking in `gudea-layout`, OS sandbox
enforcement and site isolation enforcement in
`gudea-security`/`gudea-platform`, and platform accessibility bindings in
`gudea-a11y`.

### 1.3 Dependency-direction rules

These rules are enforced by review (see [ADR 0001](adr/0001-workspace-layout.md)):

1. **Dependencies point "downward" only:** `gudea-browser` (and later
   `gudea-ui`) → integration/feature crates → engine crates → `gudea-dom`.
   No engine crate depends on an application crate.
2. **`gudea-dom` depends on nothing** (std only). It is the leaf of the graph.
3. **`gudea-html` may depend on `gudea-dom` only.** The tokenizer does not know
   the DOM; the tree builder writes into it. `gudea-dom` never depends on
   `gudea-html`.
4. **`gudea-css` depends on nothing** in this milestone. When selector matching
   lands, the *matching* code may take DOM types as input, but `gudea-dom` must
   not depend on `gudea-css`; the style/integration layer (`gudea-engine`)
   mediates between DOM and CSS.
5. **The JavaScript engine (`gudea-javascript`) must not depend on the DOM.**
   DOM/Web API bindings live in `gudea-webapi`, which may depend on both. This
   keeps the JS engine independently testable (e.g. against test262).
6. **Cross-subsystem coupling goes through the integration layer**
   (`gudea-engine`) or explicit data contracts (tokens, display lists), never
   through ad-hoc reverse dependencies.
7. **Browser semantics are first-party.** Approved infrastructure crates
   (`winit`/`wgpu`, `rustls`/`webpki-roots`, `image`/`flate2`, the font stack,
   RustCrypto) are used only in the crates listed in
   [dependencies.md](dependencies.md) §2; no browser engine is ever embedded.

## 2. Data flow

### 2.1 Implemented data flow today

```text
HTML source text (&str)
    │
    ▼
gudea_html::Tokenizer ──── recoverable TokenizeError list ──► stderr / caller
    │  Token stream (Token::Doctype | StartTag | EndTag | Comment |
    │               Character | EndOfFile — frozen contract in token.rs)
    ▼
gudea_html::tree_builder::parse ── recoverable ParseError list ─► stderr / caller
    │
    ▼
gudea_dom::Document  (arena of Node, addressed by NodeId)
    │
    ├─► walk()            pre-order traversal (DomWalk iterator)
    ├─► text_content()    concatenated descendant text
    └─► serialize() / serialize_pretty()   HTML serialization
```

The `gudea` CLI drives exactly this pipeline: `tokens` prints the token
stream, `parse` prints the serialized tree, and `bench` times `parse()` with
real measurements on the running machine.

### 2.2 End-to-end data flow (implemented across the workspace)

```text
network bytes ─► gudea-network (HTTP, TLS, cache) ─► HTML bytes ─► tokenizer ─► tree builder ─► DOM ─┐
CSS bytes ─────────────────────────────► gudea-css parse ─► stylesheet ─► cascade / computed style ─┤
                                                                                                     ▼
JS source ─► gudea-javascript ◄──gudea-webapi──► DOM/Web APIs ─────────────► gudea-layout (box tree)
                                                                                     │
                                                                             display list
                                                                                     ▼
                                                                     gudea-renderer (raster / GPU composite)
                                                                                     ▼
                                                                          screen (via gudea-platform)
```

- **Network → HTML:** `gudea-network` fetches bytes (HTTP/1.1 and an HTTP/2
  subset; TLS via audited rustls). Decoded text feeds the tokenizer.
  **Partially implemented** (HTTP/3 Planned).
- **CSS → layout:** parsed stylesheets feed the cascade and computed-style
  machinery in `gudea-engine`; computed styles attach to the box tree that
  `gudea-layout` builds from the DOM. **Implemented and tested** (documented
  subsets).
- **JS ↔ DOM/Web APIs:** `gudea-javascript` executes scripts;
  `gudea-webapi` binds DOM nodes, Fetch subset, timers, storage, Workers and
  MessagePorts to the JS global; the Canvas 2D recording subset (with host-side
  raster replay and page blits through `gudea-layout`/`gudea-browser`/
  `gudea-renderer`) is implemented, while paths/text/transforms/gradients are
  Planned. **Partially implemented.**
- **Layout → screen:** layout emits display lists; `gudea-renderer` turns
  them into draw commands (software raster by default, opt-in wGPU) and
  `gudea-ui` presents them in a native winit window. **Implemented and
  tested** for the documented subset.
- **Privacy Shield:** `gudea-privacy` intercepts request policy (blocklists,
  HTTPS-first, fingerprinting defense hints) at the `gudea-network` boundary
  and in element hiding. **Partially implemented.**
- **Storage:** `gudea-storage` owns cache persistence, profile data (history,
  bookmarks, downloads) and encrypted credentials; consulted by
  `gudea-network` and `gudea-webapi`. **Implemented and tested.**
- **Tabs/UI:** `gudea-tabs`/`gudea-ui` orchestrate sessions and present the
  browser surface. **Partially implemented** (keyboard-first UI, page link
  clicks; no OS sandbox).

## 3. Diagrams

### 3.1 Mermaid — engine crate dependency direction

```mermaid
graph TD
    subgraph app [Application layer]
        UI[gudea-ui — native UI, Implemented but not fully tested]
        BR[gudea-browser — CLI, Implemented and tested]
        TABS[gudea-tabs / downloads / extensions / sync / devtools, Implemented subsets]
    end

    subgraph integration [Integration layer]
        ENG[gudea-engine — style/integration, Implemented and tested]
        WAPI[gudea-webapi — Web API bindings, Implemented subset]
    end

    subgraph engine [Engine layer]
        LAY[gudea-layout, Implemented core]
        REN[gudea-renderer, Implemented and tested]
        JS[gudea-javascript, Partially implemented]
        NET[gudea-network, Partially implemented]
        PRIV[gudea-privacy, Partially implemented]
        SEC[gudea-security, Data model]
        STOR[gudea-storage, Implemented and tested]
        PLAT[gudea-platform, Implemented data model]
    end

    subgraph core [Core parsing]
        CSS[gudea-css — Implemented subset]
        HTML[gudea-html — Implemented subset]
        DOM[gudea-dom — Implemented and tested]
    end

    BR --> HTML
    BR --> DOM
    UI --> ENG
    UI --> TABS
    TABS --> WAPI
    ENG --> CSS
    ENG --> DOM
    WAPI --> JS
    WAPI --> DOM
    WAPI --> NET
    LAY --> ENG
    REN --> LAY
    REN --> PLAT
    HTML --> DOM
    NET --> PRIV
    SEC --> PLAT
    STOR --> SEC
```

Arrows mean "depends on / uses". `gudea-dom` sits at the bottom and depends on
nothing.

### 3.2 ASCII fallback — dependency direction

```text
        ┌──────────────────────────── application ────────────────────────────┐
        │   gudea-ui (Impl. not fully tested)   gudea-browser (Impl. tested)  │
        │   gudea-tabs / downloads / extensions / sync / devtools (subsets)   │
        └───────────────┬──────────────────────────────┬──────────────────────┘
                        │                              │
                        ▼                              ▼
        ┌───────────────────────────┐        ┌──────────────────────────────┐
        │ gudea-engine (Impl+tested)│        │                              │
        │  style / integration      │        │                              │
        └───────┬───────────┬───────┘        │                              │
                │           │                │                              │
                ▼           ▼                ▼                              │
        ┌────────────┐ ┌──────────┐   ┌──────────────┐                      │
        │ gudea-css  │ │ gudea-   │   │ gudea-html   │                      │
        │ (subset)   │ │ webapi   │   │ (subset)     │                      │
        └────────────┘ │ (subset) │   └──────┬───────┘                      │
                       └────┬─────┘          │                              │
                            │                │                              │
                            ▼                ▼                              │
                       ┌─────────┐      ┌──────────┐   gudea-layout (core)  │
                       │ gudea-  │      │ gudea-   │   gudea-renderer (ok)  │
                       │ javascr │      │ dom      │   gudea-network (part) │
                       │ (partial│      │ (Impl.   │   gudea-security (data)│
                       └─────────┘      │ & tested)│   gudea-privacy (part) │
                                        └──────────┘   gudea-storage (ok)   │
                                                       gudea-platform (data)│
                                                                            ▼
```

### 3.3 Mermaid — pipeline data flow

```mermaid
flowchart LR
    NET[gudea-network<br/>HTTP/1.1+2/TLS/DNS/cookies/cache<br/>Partially implemented] --> BYTES[HTML bytes]
    BYTES --> TOK[gudea-html tokenizer<br/>Implemented subset]
    TOK --> TB[tree builder<br/>Implemented subset]
    TB --> DOM[(gudea-dom<br/>Implemented and tested)]
    CSSB[CSS bytes] --> CSSP[gudea-css parser<br/>Implemented subset]
    CSSP --> SS[stylesheet]
    SS --> CASC[cascade / computed style<br/>gudea-engine — Implemented]
    DOM --> CASC
    CASC --> LAY[gudea-layout<br/>Implemented core]
    LAY --> DL[display list]
    DL --> REN[gudea-renderer<br/>Implemented and tested]
    REN --> SCREEN[screen via gudea-ui<br/>Implemented subset]
    JS[gudea-javascript<br/>Partially implemented] <--> WAPI[gudea-webapi<br/>Implemented subset]
    WAPI <--> DOM
    PRIV[gudea-privacy / Privacy Shield<br/>Partially implemented] -.-> NET
```

### 3.4 ASCII fallback — pipeline data flow

```text
 network bytes ─► [gudea-network: HTTP/1.1+2/TLS/DNS/cookies/cache]  (Partially impl.)
        │
        ▼
 HTML bytes ─► [tokenizer] ─► [tree builder] ─► [(gudea-dom arena)]  (Subset / Impl. and tested)
                                                       │
 CSS bytes ─► [gudea-css parse] ─► [stylesheet]        │           (Subset)
                                     │                │
                                     ▼                ▼
                          [cascade / computed style ─ gudea-engine]  (Impl. and tested)
                                     │
                                     ▼
                          [gudea-layout : box tree + formatting]     (Implemented core)
                                     │
                                     ▼  display list
                          [gudea-renderer : raster / GPU composite]  (Impl. and tested)
                                     │
                                     ▼
                          [gudea-ui : window / surface]              (Subset)

 [gudea-javascript] ◄──► [gudea-webapi] ◄──► DOM / Fetch / timers / storage   (Subsets)
 [gudea-privacy : Privacy Shield] ──► request policy at the network boundary  (Partially implemented)
```

## 4. Multi-process model

**Partially implemented (data model + demonstration).** `gudea-platform` has a
process supervisor with typed length-prefixed IPC and capability attestation,
and `gudea-ui` has an opt-in process-backed navigation demonstration. **No OS
sandbox is applied** and the default is still single-process; the target
architecture follows the principle that web content must not run in the same
trust domain as the browser itself:

| Process | Contents | Trust level |
| --- | --- | --- |
| Browser process | UI, tabs, session management, downloads, extensions management, permissions prompts | Trusted |
| Renderer / content processes | One per site (site isolation): HTML/DOM/CSS/layout/JS per page | Untrusted, sandboxed |
| GPU process | Compositing and rasterization through driver code | Semi-trusted, sandboxed (drivers are a real attack surface) |
| Network service | Sockets, TLS, DNS, cache, cookies policy | Semi-trusted, sandboxed |

Design points:

- **Site isolation:** each content process hosts exactly one site
  (scheme + eTLD+1); cross-site navigation gets a different process. This
  bounds the damage of a renderer compromise (see [security.md](security.md)).
- **Secure IPC:** all inter-process messages cross a typed, validated,
  capability-checked channel. Renderers receive *capabilities* (e.g. "this
  session may talk to this network endpoint") rather than ambient authority.
  Message schemas are deny-by-default: unknown message types are rejected.
- **No direct filesystem or GPU driver access from content processes.** Files
  go through the browser process (downloads, storage); GPU work goes through
  the GPU process.
- **Planned status:** OS-level enforcement of the multi-process split is a
  Phase 8 deliverable ([roadmap.md](roadmap.md)). The typed IPC and
  capability-attestation data model plus an opt-in demonstration exist; no
  child is sandboxed, and the sandbox claims in [security.md](security.md)
  remain *Planned*.

## 5. Threading model

**Partially implemented** (engine crates are single-threaded; `gudea-dom` is
plain `&mut`/`&` data with no internal locking, and web workers are threadless
and host-pumped — see [ADR 0002](adr/0002-arena-dom.md)).

Planned rules per process:

| Thread | Role |
| --- | --- |
| Main / UI thread | Native event loop (`gudea-ui`), input, browser-process logic |
| Script threads (one per content process or agent cluster) | JS execution + DOM mutation; DOM is *not* shared across threads — no data races by construction |
| Layout thread | Style resolution and layout, consuming immutable DOM snapshots or single-owner mutation queues |
| Renderer / compositor thread | Display-list rasterization and frame scheduling; talks to the GPU process |
| Network threads | Async I/O for sockets/DNS in the network service |
| Worker threads | Web Workers and parallelizable engine work (image decode, font loading) |

Cross-thread communication is message passing (channels), never shared mutable
DOM state. The choice between "std threads + own executor" and a third-party
async runtime for the network service is recorded in
[dependencies.md](dependencies.md).

## 6. Security boundaries

Summarized here; full treatment in [security.md](security.md).

1. **Process boundary** (planned): content processes are sandboxed per OS and
   communicate only via the typed IPC described above.
2. **Origin boundary** (planned): site isolation ensures same-process content
   shares one origin.
3. **Privilege boundary:** permission prompts and capability grants happen in
   the browser process, visible to the user.
4. **Memory boundary (today):** the arena DOM and zero `unsafe` first-party
   code mean the current milestone has no memory-unsafety surface in first-party
   code — measured `unsafe` blocks / functions / impls / traits / extern blocks
   in `crates/`: **0** (`unsafe` appears only in `#![forbid(unsafe_code)]`
   attributes and prose).
