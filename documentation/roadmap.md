# Roadmap — Phases 1–11

Status labels: *Implemented and tested*, *Implemented but not fully tested*,
*Partially implemented*, *Planned*, *Blocked* (legend in
[status.md](status.md)). Phases are audited milestones: a phase is done only
when its "definition of done" items in
[feasibility-report.md §4](feasibility-report.md) hold. No dates are promised;
completion is gated on audits, not calendars. No performance numbers appear
here — see [dependencies.md](dependencies.md) and the `gudea bench` harness for
how measurement works.

Related documents: [architecture.md](architecture.md),
[status.md](status.md), [feasibility-report.md](feasibility-report.md),
[security.md](security.md).

---

## Phase overview

| Phase | Name | Status today |
| --- | --- | --- |
| 1 | Foundation | **Implemented and tested** |
| 2 | HTML/DOM | **Partially implemented** (236 HTML tests; 111 files / 416 scenarios / 415 verified / 1 allowlisted / 0 failing / 0 pending) |
| 3 | CSS/layout | **Partially implemented** (CSS parse + cascade + media/vars + layers/nesting/containers, block/inline + flexbox + float + grid + table subsets; pagination subset shipped, advanced grid Planned) |
| 4 | Rendering | **Partially implemented** (software reference back end, opt-in wGPU back end, font stack and image decoding shipped; frame scheduling Planned) |
| 5 | JavaScript | **Partially implemented** (parser + interpreter + builtins + GC + modules + Promise/microtasks + async/await + top-level await + dynamic `import()`/`import.meta`; JIT Planned) |
| 6 | Networking | **Partially implemented** (HTTP/1.1, cookies, cache, HSTS + HTTPS-first, TLS via rustls, DNS facade, WebSocket, HTTP/2 subset; HTTP/3 data slice only — QUIC transport Planned) |
| 7 | Browser application | **Partially implemented** (CLI + native window, address bar/tabs, F3 reader, Ctrl+K palette, F12 DevTools, Ctrl+H/B/J panels, page link clicks; chrome/panel mouse, hover and drag Planned) |
| 8 | Security/privacy | **Partially implemented** (CSP/origin/capability data model and opt-in IPC demo, tracker/element rules enforced in fetch and rendering; OS sandboxing Planned) |
| 9 | Advanced features | **Partially implemented** (tab suspension, workspaces, extensions data model, encrypted sync and DevTools exist; isolated worlds, network sync and OS sandbox Planned) |
| 10 | Compatibility/optimization | **Partially implemented** (16-stage live benchmark harness, 172 newer scenarios / 918 checks, parser robustness fuzz, test262-style JS slice; no cross-browser claims) |
| 11 | Release | **Planned** |

---

## Phase 1 — Foundation
**Status: Implemented and tested** (for this milestone's scope).

Deliverables:
- Cargo workspace with strict crate boundaries and dependency-direction rules
  ([ADR 0001](adr/0001-workspace-layout.md)) — done.
- `gudea-dom`: arena-based DOM (`Document`/`Node`/`NodeId`/`NodeData`/
  `Attribute`/`DomError`/`DomWalk`), tree mutation with cycle rejection,
  attributes (ASCII case-insensitive), `text_content`, pre-order walk, HTML
  serialization (void + raw-text elements, escaping per the HTML fragment
  serialization algorithm) — done, **22 unit tests passing** (verified).
- Engineering documentation suite (this directory) and MIT licensing — done.
- Toolchain policy: edition 2021, `rust-version = "1.88"`, std-only first-party
  code ([ADR 0004](adr/0004-std-only-first-party.md)) — done.

## Phase 2 — HTML/DOM
**Status: Partially implemented** (milestone in progress).

Deliverables:
- `gudea-html` tokenizer: WHATWG tokenization subset — data, tags, attributes
  (all quoting styles), comments, doctypes, character references (common named
  + numeric), RAWTEXT/RCDATA special-text modes, error recovery —
  **Partially implemented** (documented subset; milestone in progress).
- `gudea-html` tree builder: implied `html`/`head`/`body`, void elements,
  raw-text elements (`script`/`style`/`textarea`/`title`), implied end tags
  (`p`/`li`/`dt`/`dd`/`option`/`optgroup`/`tr`/`td`/`th`/`thead`/`tbody`/
  `tfoot`, …), comments, doctype, attribute fixups, end-tag recovery —
  **Partially implemented** (documented subset; milestone in progress).
- Explicitly deferred: `frameset`, incremental parsing — **Planned** (later
  iterations of this phase). Adoption agency, SVG/MathML foreign content,
  foster parenting, fragment parsing and template contents are implemented.
- DOM growth (live collections, events, mutation observers, ranges) —
  **Implemented and tested** in `gudea-dom` (140 tests).

## Phase 3 — CSS/layout
**Status: Partially implemented** (CSS parsing/cascade/media/vars/layers/
nesting/containers and block/inline/flex/float/grid/table layout shipped;
advanced grid features and UAX #14 line breaking remain Planned).

Deliverables:
- `gudea-css` parsing foundation: CSS Syntax L3 tokenizer subset, stylesheet/
  rule/declaration parser with error recovery, selector AST (type/class/id/
  universal/attribute/combinators/basic pseudo-classes), specificity,
  serialization round-trip — **Implemented and tested** (documented subset;
  selectors L4, nesting, `@layer`/`@container`/`@page` ASTs, `@property` rule
  data and math values included; 232 tests).
- Selector matching against the DOM, cascade, computed styles, inheritance —
  **Implemented and tested** in `gudea-engine` (documented subset; 291 tests).
- Media-query evaluation (including range syntax), animations/transitions —
  **Implemented and tested** (documented subset, injected clock).
- `gudea-layout`: block and inline formatting, text line breaking, positioned
  boxes, flexbox, grid — **Implemented and tested** (documented subset;
  297 tests; baseline metrics and UAX #14 line breaking not claimed).

## Phase 4 — Rendering
**Status: Partially implemented** (software reference back end, opt-in wGPU
back end, font stack and image decoding shipped; frame scheduling and damage
tracking remain Planned).

Deliverables:
- `gudea-renderer`: display lists from layout, text rasterization, image
  drawing, compositing.
- GPU back ends via approved infrastructure (`wgpu`, `winit` —
  [dependencies.md](dependencies.md) §3); display-list architecture keeps
  layout independent of back end.
- Frame scheduling and damage tracking; correctness tests before performance
  work. Any speed claims remain "not yet measured" until harnesses exist.

## Phase 5 — JavaScript
**Status: Partially implemented** (parser, interpreter, builtins,
host-driven GC, modules, `Promise`/microtasks, top-level await, dynamic
`import()` and `import.meta` shipped; JIT remains Planned).

Deliverables:
- `gudea-javascript`: tokenizer, parser (ESTree-style AST), interpreter,
  garbage collector, closures/prototypes/full ES object model, modules.
- Correctness first (test262-driven growth), interpreter before any JIT.
- `gudea-webapi` begins here: JS ↔ DOM bindings, timers, basic events.

## Phase 6 — Networking
**Status: Partially implemented** (HTTP/1.1, TLS via rustls, cookies, cache,
DNS facade, WebSocket, HTTP/2 subset and an HTTP/3 **data slice** shipped; the
QUIC transport remains Planned).

Deliverables:
- `gudea-network`: HTTP/1.1, then HTTP/2, then HTTP/3; TLS via audited
  infrastructure (`rustls`); DNS; cookies (RFC 6265); cache semantics.
- Fetch/XHR/WebSocket in `gudea-webapi`; Workers.
- HTTPS-first upgrade policy hooks for Phase 8.

## Phase 7 — Browser application
**Status: Partially implemented** (CLI and native window with address bar,
tabs, F3 reader, Ctrl+K palette, F12 DevTools, Ctrl+H/B/J panels and page link
clicks; chrome/panel mouse input, hover, drag, PDF viewer and vertical tabs
remain Planned).

Deliverables:
- `gudea-ui`: native desktop UI (window, tabs, address bar, navigation,
  settings) on `gudea-platform`.
- `gudea-tabs`: session/tab model; workspaces; command palette.
- Downloads manager (`gudea-downloads`); PDF viewer; reader mode.
- The CLI remains as a debugging front end; the engine crates do not change.

## Phase 8 — Security/privacy
**Status: Partially implemented** (CSP/origin/capability data model, opt-in
process-backed navigation demo, tracker/element rules enforced in fetch and
rendering, HTTPS-first + HSTS subset wired into fetch; OS sandboxing and signed
updates remain Planned).

Deliverables:
- Multi-process model: browser process, site-isolated renderer processes, GPU
  process, network service, with typed secure IPC
  ([architecture.md §4](architecture.md)).
- Per-OS sandboxing (Windows 10/11, Linux, macOS) via OS primitives in Rust
  (`gudea-platform`, `gudea-security`).
- `gudea-privacy`: Privacy Shield (ad/tracker blocking, fingerprinting
  defense, HTTPS-first), Privacy Capsules.
- Secure storage (password manager, cookies, OS keychain integration),
  certificate validation policy, signed update verification
  ([security.md](security.md)).

## Phase 9 — Advanced features
**Status: Partially implemented** (extensions data model, encrypted sync,
DevTools and tab suspension shipped; each extension gets a separate global
environment but that is **not** a security realm, so real isolated worlds, real
network sync and OS sandbox remain Planned).

Deliverables:
- Extensions platform (`gudea-extensions`) with a permissioned API surface.
- Sync (`gudea-sync`, end-to-end encrypted), devtools (`gudea-devtools`).
- Performance core: tab suspension, resource dashboards (Smart Memory,
  Resource Intelligence — [status.md](status.md)).
- GUDEA Intelligence (on-device assistance features), Command Center,
  Site Inspector.

## Phase 10 — Compatibility/optimization
**Status: Partially implemented** (16 live-measured stages, fuzz robustness,
test262-style and WPT-style conformance; no cross-browser compatibility claims).

Deliverables:
- Conformance runs: W3C Web Platform Tests, WHATWG HTML tests, CSS test
  suites, test262; results recorded in [status.md](status.md) per feature.
- Fuzzing of parsers (HTML/CSS/JS), robustness hardening.
- Performance work strictly measurement-driven (`gudea bench` and successor
  harnesses); claims published only with reproducible methodology.

## Phase 11 — Release
**Status: Planned**.

Deliverables:
- Security review and external audit of the sandbox and network stack before
  any "secure" claim ([security.md](security.md)).
- Signed updates with verified provenance; reproducible release builds where
  achievable.
- Installers for Windows 10/11, Linux, macOS; licensing and notices (MIT —
  [ADR 0005](adr/0005-mit-license.md)).
- Honest release notes: measured facts only.

---

## Dependency between phases

```text
1 Foundation ──► 2 HTML/DOM ──► 3 CSS/layout ──► 4 Rendering ──► 7 Browser application
                     │                │                │                    │
                     ▼                ▼                ▼                    ▼
                 5 JavaScript ◄── 6 Networking   8 Security/privacy ──► 9 Advanced features
                                                             │
                                                             ▼
                                             10 Compatibility/optimization ──► 11 Release
```

Phases 5 and 6 can proceed in parallel after Phase 2; Phase 8 requires the
process model from Phase 7 and feeds the audit gate of Phase 11.
