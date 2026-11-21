# Dependency Policy

Status of this document: policy for the whole project. Current milestone
status: **Implemented and tested** as a policy (the workspace builds and tests
with zero third-party dependencies — verified against `Cargo.lock`).

Related documents: [ADR 0004](adr/0004-std-only-first-party.md),
[security.md](security.md), [architecture.md](architecture.md),
[feasibility-report.md](feasibility-report.md).

---

## 1. Policy summary

1. **First-party browser functionality is Rust and, for this milestone,
   std-only.** Browser semantics — parsing, DOM, CSS, layout, rendering
   policy, JS semantics — are implemented in this workspace, not imported.
2. **Infrastructure dependencies are allowed only from the approved list in
   §3**, each with a written justification, only when the milestone genuinely
   needs them.
3. **Every dependency use is documented.** Any crate added to any
   `Cargo.toml` must appear in this file with its role and justification.
4. **Every dependency is audited** with `cargo-deny` and `cargo-audit`
   (licenses, advisories, duplicates, version policy) before acceptance and
   periodically after.
5. **The deny list (§4) is absolute**: no dependency may embed or bridge an
   existing browser engine.

## 2. Current dependencies (this milestone)

**None.** Verified facts from the workspace as it stands:

| Crate | Third-party dependencies | Verification |
| --- | --- | --- |
| `gudea-dom` | none (`[dependencies]` empty) | `Cargo.toml` + `Cargo.lock` |
| `gudea-html` | none (first-party path dep only: `gudea-dom`) | `Cargo.toml` + `Cargo.lock` |
| `gudea-css` | none (`[dependencies]` empty) | `Cargo.toml` + `Cargo.lock` |
| `gudea-browser` | none (first-party path deps only: `gudea-dom`, `gudea-html`) | `Cargo.toml` + `Cargo.lock` |

`Cargo.lock` contains exactly four packages — the four workspace members —
and no `source =` entries, i.e. zero third-party crates in the entire
dependency graph. Workspace metadata: edition 2021, `rust-version = "1.74"`,
license MIT.

## 3. Approved future infrastructure crates

These are permitted (and only these categories), each requiring the listed
justification and an audit pass before adoption. "First-party alternative"
notes what GUDEA would have to write itself otherwise. Nothing in this section
is a dependency today — all are **Planned** approvals.

| Category | Candidate crates | Justification | First-party alternative | Notes |
| --- | --- | --- | --- | --- |
| TLS | `rustls` (with `webpki-roots`/`rustls-platform-verifier`) | TLS is a security-critical protocol; hand-rolling TLS is an unacceptable risk. `rustls` is a memory-safe, audited implementation | Writing a TLS 1.3 stack — rejected as security risk | Mandatory justification whenever it lands: certificate validation behavior is documented in [security.md](security.md) |
| Cryptography | RustCrypto crates (`sha2`, `aes-gcm`, `chacha20poly1305`, `hkdf`, `x25519-dalek`) and/or `ring` | Hashing, AEAD, and key exchange for HTTP/3, cookies, sync, updates must be standard, reviewed primitives | Writing cryptography — rejected outright | Prefer pure-Rust, `#![forbid(unsafe_code)]`-style crates where performance allows |
| Compression | `flate2` (gzip/deflate), `brotli` | Content-Encoding is required for HTTP compatibility | Writing DEFLATE/Brotli decoders | Decoding at least; encoders only where HTTP requests need them |
| Image decoding | `image` (PNG, JPEG, GIF, WebP; AVIF via feature-gated codecs) | Decoders are large, fiddly, and a classic vulnerability source; audited decoders with fuzz history beat home-grown ones | Writing image decoders for every format | Decode only; all pixel work stays first-party |
| GPU / platform integration | `wgpu` (Vulkan/D3D12/Metal/GL), `winit` (windows/events), `raw-window-handle` | Portable GPU and windowing across OSes is pure infrastructure; the engine's rendering model stays first-party | OS-specific FFI for three platforms | `wgpu` pulls a sizable tree — justified only when Phase 4 starts; audit its tree then |
| Font parsing / shaping | Option A: `read-fonts` + `skrifa` (parsing/rasterization) + `rustybuzz` (OpenType shaping). Option B: self-written parser + shaper | Shaping (GSUB/GPOS) for complex scripts is years of work; Rust-native options exist with permissive licenses | Writing a full OpenType shaper | Decision deferred and to be recorded as an ADR before Phase 3 text work; evaluate on real scripts (Arabic, Devanagari, CJK) before choosing |
| Async runtime | Option A: `std` threads + a small first-party executor/channels. Option B: `tokio` | The network service needs concurrency, not necessarily a full runtime | First-party executor over `std::thread` + channels | Lean toward Option A to keep the graph small and the semantics auditable; revisit when HTTP/2 multiplexing lands; whichever is chosen, record the decision here and in an ADR |
| Serialization | `serde` + a format crate (`serde_json`, `serde_cbor`) for config, session, and IPC schemas | Robust, well-tested (de)serialization for persistence and IPC | Hand-rolled parsers for config/session formats | Only for infrastructure data (config, sessions, IPC), never for web-content parsing (HTML/CSS/JS stay first-party) |

Rules that apply to every row:

- Exact versions are pinned through `Cargo.lock` and reviewed on upgrade.
- The crate must build on all target platforms (Windows 10/11, Linux, macOS).
- License must be MIT/Apache-2.0/BSD/ISC-class (compatible with MIT —
  [ADR 0005](adr/0005-mit-license.md)).
- Adoption requires a `cargo-deny` + `cargo-audit` clean pass and an update to
  this file naming the crate, its role, and the milestone that adopted it.

## 4. Deny list (absolute)

**Never** a dependency that embeds, wraps, links, or bridges an existing
browser engine or web-content runtime. Specifically prohibited, directly or
transitively:

- **Chromium** (including CEF — Chromium Embedded Framework, Electron,
  Chrome-embedded shells)
- **Gecko** (including Firefox embeds, Servo-derived embeds)
- **Servo** (as an engine dependency; GUDEA does not build on Servo)
- **WebKit** (including WebKitGTK, WKWebView, Safari embeds)
- **Any OS WebView control** (WebView2, WKWebView, `webview` bindings, QtWebEngine, …)
- **Any JavaScript engine that is itself an existing engine embed** used as
  the browser's JS core (V8, SpiderMonkey, JavaScriptCore, QuickJS as the
  engine core). Note: the policy intent is that the *engine* is original; a
  decision to use or not use a third-party JS *library* in non-engine tooling
  is separate and would need its own ADR. The browser's JS engine is
  `gudea-javascript`, first-party (**Planned**).
- Any crate whose purpose is embedding HTML rendering (e.g. `html5ever` is
  likewise out: HTML parsing is first-party `gudea-html`).

Rationale: the project's identity and its security/architecture claims require
an original engine ([README](../README.md), [ADR 0003](adr/0003-html-subset-strategy.md)).
A dependency that smuggles in an engine would silently void those claims, so
the rule is enforced by review and by `cargo-deny` license/source checks.

## 5. Audit procedure

1. **On adoption:** run `cargo deny check` (licenses, advisories, bans,
   sources) and `cargo audit`; attach the result to the milestone record.
2. **Periodically:** re-run both on the lockfile; advisories in any
   first-party-adjacent tree block releases until resolved
   ([security.md](security.md)).
3. **Every use is written down:** a dependency appearing in a `Cargo.toml`
   without a row in §2/§3 of this file is a review failure, regardless of how
   small it is.
4. **Minimal-feature policy:** enable the fewest features of each dependency
   that the milestone needs; review feature lists on upgrade.

## 6. Summary table

| Question | Answer |
| --- | --- |
| Third-party dependencies today | **None** (verified via `Cargo.lock`) |
| First-party code policy | Rust, std-only, zero `unsafe` (measured count in `crates/`: **0**) |
| Allowed future deps | Approved infrastructure categories in §3 only |
| Forbidden deps | Anything embedding/bridging an existing browser engine (§4) |
| Audit tooling | `cargo-deny`, `cargo-audit` |
