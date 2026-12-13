# GUDEA Browser

**An independently engineered web browser written entirely in Rust — its own
HTML engine, DOM, CSS engine, layout engine, rendering pipeline, JavaScript
engine, networking stack, native UI, and security architecture.**

GUDEA is not a fork of Chromium or Firefox, not a wrapper around Servo, and not
a WebView application. Every first-party component is implemented in this
workspace from specifications, in Rust, with audited milestones: each milestone
compiles, is tested, and measures what it claims.

## Mission

GUDEA combines:

- **Brave-class privacy** — tracker and ad blocking, fingerprinting defense,
  HTTPS-first, and no advertising telemetry or browsing-data collection by
  default.
- **Firefox-class user freedom** — user control over the browser's behavior,
  open internals, and an extension platform that serves the user.
- **Chrome-class usability** — polished, fast, predictable everyday browsing.
- **A completely original Rust engine** — no embedded browser engine of any
  kind. See [documentation/architecture.md](documentation/architecture.md).

## What GUDEA is

- A ground-up browser engine in Rust, built as a workspace of focused crates
  with strictly controlled dependency direction.
- A project that implements **documented subsets** of web standards first,
  expands toward full conformance with tests, and never fakes coverage.
- A project that reports only real, measured numbers — where a measurement does
  not exist, the documentation says "not yet measured".

## What GUDEA explicitly is NOT

- **Not a Chromium/Gecko/WebKit/CEF/Electron wrapper or fork.** No existing
  browser engine is embedded, linked, or bridged.
- **Not a Servo wrapper.** Servo code is not used; GUDEA's engine is written
  independently in this repository.
- **Not a WebView app.** No OS web-view control (WebView2, WKWebView,
  WebKitGTK) is used for web content.
- **Not a marketing project.** No benchmark, compatibility, or performance
  claim appears in this repository without a real measurement behind it.

## Current milestone status

The authoritative matrix is [documentation/status.md](documentation/status.md).
Summary for this milestone:

| Component | Crate | Status |
| --- | --- | --- |
| DOM (arena tree, mutation, serialization) | `gudea-dom` | **Implemented and tested** (140 tests) |
| HTML tokenizer + tree-building parser | `gudea-html` | **Implemented and tested** (documented subset; 262 tests) |
| CSS tokenizer/parser/selectors | `gudea-css` | **Implemented and tested** (260 tests) |
| Style engine / layout / renderer | `gudea-engine`, `gudea-layout`, `gudea-renderer` | **Implemented and tested** (291 / 297 / 182 tests) |
| JavaScript engine / Web APIs | `gudea-javascript`, `gudea-webapi` | **Partially implemented** (517 / 502 tests) |
| Networking / privacy / storage | `gudea-network`, `gudea-privacy`, `gudea-storage` | **Partially implemented / implemented and tested** (642 / 161 / 131 tests) |
| CLI front end | `gudea-browser` | **Implemented and tested** (166 tests; includes `gudea pdf` text extraction) |
| Cross-crate tests + conformance | `gudea-tests` | **Implemented and tested** (322 tests; 114 files / 427 scenarios / 426 verified / 1 allowlisted / 0 failing / 0 pending) |
| Everything else | all crates exist | OS **sandbox enforcement**, real **QUIC transport**, JIT and CORS remain **Planned**, and the Canvas 2D subset is still partial (no curves/text/patterns/images/`toBlob`) — see `status.md`. **Last full-workspace run (Wave 23, 2026-12-13): 4,990 tests passed, 0 failed (24 ignored) across 168 suites; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo fmt --all -- --check` clean. GitHub CI is green on Rust 1.88** |

Status labels used throughout the documentation: *Implemented and tested*,
*Implemented but not fully tested*, *Partially implemented*, *Planned*,
*Blocked*.

## Build and run

Requirements: Rust 1.88 or newer (edition 2021). The engine crates are
std-only; the optional native UI uses the approved `winit`/`wgpu`
infrastructure crates, and image decoding uses the approved `image` crate
(see [documentation/dependencies.md](documentation/dependencies.md)).

```console
cargo build --workspace
cargo test --workspace
```

The CLI binary is `gudea`, provided by the `gudea-browser` crate:

```console
cargo run -p gudea-browser -- parse <file.html>            # print the parsed DOM tree
cargo run -p gudea-browser -- tokens <file.html>           # print the HTML token stream
cargo run -p gudea-browser -- render <file.html> out.png   # render HTML to PNG (or .ppm)
cargo run -p gudea-browser -- bench <file.html> --iterations 20   # real measured parse timings
cargo run -p gudea-browser -- script page.html app.js      # run JS against a parsed page's DOM
cargo run -p gudea-browser -- --version                    # print the version

# Full-pipeline benchmark harness (every stage measured live, no cited numbers):
cargo run -p gudea-benchmarks --bin gudea-bench -- --profile medium --iterations 10
cargo run -p gudea-benchmarks --bin gudea-bench -- --stage layout --json

# Native window (renders a local HTML file, or the welcome page with no args):
cargo run -p gudea-ui --bin gudea-window -- tests/fixtures/sample.html
cargo run -p gudea-ui --bin gudea-window -- https://example.com   # HTTPS via rustls
```

`bench` reports real timings measured on the machine that runs it (min,
median, mean, max, total, and the node count of each parsed tree). This
repository cites no benchmark numbers; run `bench` yourself to obtain them.

## Repository layout

```text
.
├── Cargo.toml               # workspace: members, edition 2021, rust-version 1.88, MIT
├── LICENSE                  # MIT license
├── README.md                # this file
├── documentation/           # engineering documentation (see links below)
└── crates/
    ├── gudea-dom/           # arena DOM: tree, mutation, events, HTML serialization
    ├── gudea-html/          # WHATWG HTML tokenizer + tree builder (full entity table)
    ├── gudea-css/           # CSS tokenizer/parser/selectors/specificity
    ├── gudea-engine/        # style: selector matching, cascade, computed styles
    ├── gudea-layout/        # box tree, block/inline layout, positioning
    ├── gudea-renderer/      # display list + software rasterizer (PNG/PPM output)
    ├── gudea-javascript/    # independent ECMAScript engine (tokenizer/parser/AST)
    ├── gudea-network/       # HTTP/1.1 messaging, RFC 6265 cookies, connections
    ├── gudea-privacy/       # Privacy Shield: rule engine, request classifier
    ├── gudea-storage/       # crash-safe KV, history, bookmarks, downloads
    ├── gudea-tabs/          # tab model, sessions, Smart Memory suspension
    ├── gudea-webapi/        # JS ↔ DOM bindings, console, timers, events
    ├── gudea-security/      # origin/site model, CSP, IPC capability tokens
    ├── gudea-platform/      # OS detection, capability probes, process supervisor (sandbox plans: data only)
    ├── gudea-font/          # system font discovery, shaping and glyph masks
    ├── gudea-downloads/     # download state machine and resume bookkeeping
    ├── gudea-sync/          # change journal, LWW reconciliation (data only)
    ├── gudea-extensions/    # permissioned extension manifest/registry model
    ├── gudea-devtools/      # DOM/style/layout/display-list inspectors + dashboards
    ├── gudea-a11y/          # accessibility tree from DOM + layout
    ├── gudea-ui/            # native window (winit + wgpu presentation only)
    ├── gudea-browser/       # CLI front end (`gudea`: parse/tokens/render/bench)
    └── gudea-tests/         # cross-crate integration tests + conformance harness
├── benchmarks/               # `gudea-bench`: live, measured stage timings
```

All planned crates from the original roadmap have now been created; remaining work is depth and conformance, not new crate scaffolding. See
[documentation/roadmap.md](documentation/roadmap.md).

## Documentation

| Document | Contents |
| --- | --- |
| [documentation/feasibility-report.md](documentation/feasibility-report.md) | Honest engineering feasibility: scope reality, subsystem difficulty and risks, definition of done per phase |
| [documentation/architecture.md](documentation/architecture.md) | System architecture: crate map, dependency rules, data flow, process and threading models (Mermaid + ASCII diagrams) |
| [documentation/dependencies.md](documentation/dependencies.md) | Dependency policy: std-only first-party code, approved infrastructure crates, deny list, audit rules |
| [documentation/benchmarks.md](documentation/benchmarks.md) | `gudea-bench` harness: stages, honesty rules, how to run, what is deliberately not measured |
| [documentation/roadmap.md](documentation/roadmap.md) | Phases 1–11 with deliverables and status labels |
| [documentation/status.md](documentation/status.md) | Authoritative feature-status matrix |
| [documentation/security.md](documentation/security.md) | Threat model, site isolation, sandboxing, IPC, unsafe-Rust policy |
| [documentation/adr/0001-workspace-layout.md](documentation/adr/0001-workspace-layout.md) | ADR: crate boundaries and dependency direction |
| [documentation/adr/0002-arena-dom.md](documentation/adr/0002-arena-dom.md) | ADR: arena + `NodeId` instead of `Rc<RefCell<Node>>` |
| [documentation/adr/0003-html-subset-strategy.md](documentation/adr/0003-html-subset-strategy.md) | ADR: documented subsets first, expand with tests, never fake |
| [documentation/adr/0004-std-only-first-party.md](documentation/adr/0004-std-only-first-party.md) | ADR: no third-party dependencies in early milestones |
| [documentation/adr/0005-mit-license.md](documentation/adr/0005-mit-license.md) | ADR: MIT license (alternatives considered) |

## License

MIT — see [LICENSE](LICENSE). Copyright (c) 2026 GUDEA Browser contributors.
