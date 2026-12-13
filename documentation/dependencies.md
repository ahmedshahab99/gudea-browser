# Dependency Policy

Status of this document: policy for the whole project. Current milestone
status: **Implemented and tested** as a policy (every **direct** third-party
dependency declared in a workspace `Cargo.toml` is listed in §2 below with its
role and justification; the transitive crates it pulls in are pinned in
`Cargo.lock` and covered by the audits in §2/§5).

Related documents: [ADR 0004](adr/0004-std-only-first-party.md),
[security.md](security.md), [architecture.md](architecture.md),
[feasibility-report.md](feasibility-report.md).

---

## 1. Policy summary

1. **First-party browser functionality is Rust.** Browser semantics —
   parsing, DOM, CSS, layout, rendering policy, JS semantics — are
   implemented in this workspace, not imported. Engine crates use the
   standard library plus only the approved infrastructure crates in §2.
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

Browser **semantics** (HTML, CSS, layout, rendering policy, JS, networking
messaging, privacy) are first-party code. Approved infrastructure crates are
adopted only in the crates below. Nothing from the absolute deny list (§4)
is present.

| Crate | Third-party dependencies | Verification |
| --- | --- | --- |
| `gudea-dom`, `-html`, `-css`, `-engine`, `-layout`, `-javascript`, `-privacy`, `-tabs`, `-security`, `-platform`, `-a11y`, `-downloads`, `-extensions`, `-devtools`, `-webapi`, `-tests`, `-browser`, `benchmarks` | none — first-party path deps only | `Cargo.toml` + `Cargo.lock` |
| `gudea-ui` | `winit 0.29.15`, `wgpu 0.19.4` (see below) | `Cargo.toml` + `Cargo.lock` + audits |
| `gudea-network` | `rustls 0.23.46`, `webpki-roots 0.26.11` (see below) | `Cargo.toml` + `Cargo.lock` + audits |
| `gudea-renderer` | `image 0.25.10`, `flate2 1.1.11`, `wgpu 0.19.4` (see below) | `Cargo.toml` + `Cargo.lock` + audits |
| `gudea-font` | `read-fonts 0.47.0`, `skrifa 0.50.0`, `rustybuzz 0.20.1` (see below) | `Cargo.toml` + `Cargo.lock` + audits |
| `gudea-storage` | `chacha20poly1305 0.11.0`, `sha2 0.10.9` (see below) | `Cargo.toml` + `Cargo.lock` + audits |
| `gudea-sync` | `chacha20poly1305 0.11.0`, `sha2 0.10.9`, `pbkdf2 0.12.2` (see below) | `Cargo.toml` + `Cargo.lock` + audits |

### Adoption record: native UI infrastructure

| Crate | Role | Justification | Features enabled |
| --- | --- | --- | --- |
| `winit 0.29.15` | OS window creation and input events | Portable windowing across Windows/Linux/macOS is infrastructure; writing OS-specific FFI for three platforms is out of scope. No web content is rendered by winit | default features (X11/Wayland on Linux, no-op elsewhere) |
| `wgpu 0.19.4` | Present the engine's RGBA canvas on screen | Portable GPU presentation is infrastructure; the display list, rasterizer and all drawing decisions remain first-party. No browser engine or WebView is involved | `wgsl`, `dx12`, `metal`, `vulkan-portability` (minimal set for native targets; `webgpu` disabled) |

### Adoption record: TLS for HTTPS navigation

| Crate | Role | Justification | Features enabled |
| --- | --- | --- | --- |
| `rustls 0.23.46` | TLS 1.2/1.3 client for `gudea_network::fetch` | TLS is security-critical; hand-rolling it is rejected by policy. `rustls` is a reviewed, memory-safe implementation | `ring`, `std`, `tls12`, `logging` (default features, including AWS-LC/quantum features, disabled) |
| `webpki-roots 0.26.11` | Trust anchors for certificate validation | Audited root set; no platform-specific code in the engine crate | default |

### Adoption record: image decoding

| Crate | Role | Justification | Features enabled |
| --- | --- | --- | --- |
| `image 0.25.10` | Decode PNG/JPEG/GIF/WebP for `<img>` elements | Decoders are a classic vulnerability source; an audited decoder with fuzz history is safer than a home-grown one. All pixel work, layout, painting and compositing stay first-party | `png`, `jpeg`, `gif`, `webp` only (default features off); no encoders beyond those required by decoder tests |

`image 0.25.10` declares MSRV 1.88, so the workspace `rust-version` was raised
from 1.74 to 1.88. Only the first frame of animated images is used; no
colour-management or gamma-correct blending is claimed.

### Adoption record: compression and credential encryption

| Crate | Version | Role / justification |
| --- | --- | --- |
| `flate2 1.1.11` | pure-Rust `rust_backend` only | PNG zlib/DEFLATE compression; the original hand-written stored-DEFLATE writer remains as a fallback and is still tested |
| `chacha20poly1305 0.11.0` | `alloc` only, `getrandom` OFF | Authenticated encryption for the credential store and encrypted sync transport; key and nonce are supplied by the caller (no hidden RNG) |
| `sha2 0.10.9` | `std` | AAD derivation binding origin+username to each encrypted credential, and sync record AAD |
| `pbkdf2 0.12.2` | `default-features` off; `hmac`, `sha2` | Passphrase → key derivation for `gudea-sync` encrypted transport |

None of these are browser engines or web-content parsers. `gudea-sync` uses
`chacha20poly1305`/`sha2` (same minimal features as storage) plus `pbkdf2`;
it has no key exchange, server authentication or network I/O.

### Adoption record: font parsing and shaping

| Crate | Version | Justification |
| --- | --- | --- |
| `read-fonts` | 0.47.0 | Font table parsing from the maintained fontations project |
| `skrifa` | 0.50.0 | Outline scaling/rasterization from the same project |
| `rustybuzz` | 0.20.1 | OpenType shaping; HarfBuzz-derived, permissive license |

`rustybuzz` is marked unmaintained upstream (RUSTSEC-2026-0206); it is a
documented audit exception, not a vulnerability. The maintained alternative
`harfrust` would require a shaper-API redesign and is a follow-up item. All
three crates are used only by `gudea-font`; the bitmap font remains an
explicit fallback when no system font is present.

`webpki-roots` is a data-only crate licensed `CDLA-Permissive-2.0`. It is
permissive and MIT-compatible (no copyleft, no field-of-use restriction) and
is added to `deny.toml`'s explicit license allow-list with a review note; it
supplies only root-CA data to rustls, not code.

TLS is **never hand-rolled**. The connection layer still uses `std::net`
plus rustls' `ClientConnection` over `TcpStream`; certificate validation is
delegated to rustls/webpki. HSTS is implemented and tested as a subset
(`gudea-network/src/hsts.rs`, `FetchSession`-wired; no preload/PSL/
persistence); no claim is made about revocation, certificate pinning, or
proxy support — those remain Planned.

Audit result for this milestone: `cargo audit` — 0 vulnerabilities, 3
allowed *unmaintained* warnings; `cargo deny check` — **advisories ok, bans
ok, licenses ok, sources ok** (three documented unmaintained exceptions in
`deny.toml`: `paste` via wgpu's macOS-only backend, `ttf-parser` via winit's
Wayland decorations, `rustybuzz`). Both tools were run locally on the
committed lockfile.
They were re-run green for Wave 20 (`cargo-deny 0.22.3`, `cargo-audit
0.23.0`), the last time dependencies changed; CI installs and pins Rust 1.88
for build/test/clippy/fmt but does **not** run the audit tools, which remain a
documented local step (CI currently exposes no audit job to cite).
Workspace metadata: edition 2021, `rust-version = "1.88"`, license MIT.

Waves 17–22 added **no dependency**: module top-level `await`, the
content-script separate-global-environment API, the LF checkout rule, the
Canvas recording/raster-replay/`data:`-URL work and the
`ProcessConfig`→`ChildSpec` spawn bridge are implemented with the existing
crates only (the Canvas PNG `data:` URL encoder is first-party). The only
lockfile changes since were the Wave 20 yanked-version bumps
(`pin-project-lite` 0.2.19, `owned_ttf_parser` 0.25.3) and `ab_glyph` 0.2.33 —
a transitive crate reached through winit's Wayland decorations
(`sctk-adwaita`), bumped because 0.2.32 did not build against the de-yanked
`owned_ttf_parser` 0.25.3. A QUIC transport and platform accessibility
bindings still require a new §3 row and an ADR before adoption; the sandbox FFI
behind ADR 0006 Phase 1b is **Proposed, not adopted** (see §3).

ADR 0006 Phase 1a added **no dependency** either (and no FFI): its OS-sandbox
enforcement seam is safe, `std`-only code in `gudea-platform`. The Windows Job
Object binding it proposes is a §3 row only — `windows-sys` is **Proposed, not
adopted** and appears in no `Cargo.toml` or `Cargo.lock`.

## 3. Approved future infrastructure crates

These are permitted (and only these categories), each requiring the listed
justification and an audit pass before adoption. "First-party alternative"
notes what GUDEA would have to write itself otherwise. Rows marked **Adopted**
are already dependencies today (see §2); the rest remain **Planned**
approvals with no crates adopted yet.

| Category | Candidate crates | Justification | First-party alternative | Notes |
| --- | --- | --- | --- | --- |
| TLS (**Adopted**) | `rustls` (with `webpki-roots`/`rustls-platform-verifier`) | TLS is a security-critical protocol; hand-rolling TLS is an unacceptable risk. `rustls` is a memory-safe, audited implementation | Writing a TLS 1.3 stack — rejected as security risk | Mandatory justification whenever it lands: certificate validation behavior is documented in [security.md](security.md) |
| Cryptography (**Partially adopted**: `sha2`, `chacha20poly1305`, `pbkdf2`; `aes-gcm`/`hkdf`/`x25519-dalek`/`ring` Planned) | RustCrypto crates (`sha2`, `aes-gcm`, `chacha20poly1305`, `hkdf`, `x25519-dalek`) and/or `ring` | Hashing, AEAD, and key exchange for HTTP/3, cookies, sync, updates must be standard, reviewed primitives | Writing cryptography — rejected outright | Prefer pure-Rust, `#![forbid(unsafe_code)]`-style crates where performance allows |
| Compression (**Adopted**: `flate2`; `brotli` Planned) | `flate2` (gzip/deflate), `brotli` | Content-Encoding is required for HTTP compatibility | Writing DEFLATE/Brotli decoders | Decoding at least; encoders only where HTTP requests need them |
| Image decoding (**Adopted**) | `image` (PNG, JPEG, GIF, WebP; AVIF via feature-gated codecs) | Decoders are large, fiddly, and a classic vulnerability source; audited decoders with fuzz history beat home-grown ones | Writing image decoders for every format | Decode only; all pixel work stays first-party |
| GPU / platform integration (**Adopted**) | `wgpu` (Vulkan/D3D12/Metal/GL), `winit` (windows/events), `raw-window-handle` | Portable GPU and windowing across OSes is pure infrastructure; the engine's rendering model stays first-party | OS-specific FFI for three platforms | Adopted for `gudea-renderer` (opt-in GPU backend) and `gudea-ui`; audited per §2 |
| Font parsing / shaping (**Adopted: Option A**) | Option A: `read-fonts` + `skrifa` (parsing/rasterization) + `rustybuzz` (OpenType shaping). Option B: self-written parser + shaper | Shaping (GSUB/GPOS) for complex scripts is years of work; Rust-native options exist with permissive licenses | Writing a full OpenType shaper | Option A adopted (see §2 font record); Option B rejected |
| Async runtime | Option A: `std` threads + a small first-party executor/channels. Option B: `tokio` | The network service needs concurrency, not necessarily a full runtime | First-party executor over `std::thread` + channels | Lean toward Option A to keep the graph small and the semantics auditable; revisit when HTTP/2 multiplexing lands; whichever is chosen, record the decision here and in an ADR |
| Serialization | `serde` + a format crate (`serde_json`, `serde_cbor`) for config, session, and IPC schemas | Robust, well-tested (de)serialization for persistence and IPC | Hand-rolled parsers for config/session formats | Only for infrastructure data (config, sessions, IPC), never for web-content parsing (HTML/CSS/JS stay first-party) |
| OS sandbox enforcement (**Proposed, not adopted**) | `windows-sys` with only `Win32_System_JobObjects` + `Win32_Foundation` | Job Objects are the Win32 primitive that bounds a child process tree's committed memory, job CPU time and process count. No `std`-only API exists for this, so it is genuine infrastructure rather than browser semantics. Proposed by [ADR 0006](adr/0006-os-sandbox-enforcement.md) Phase 1b behind the existing `EnforcementBackend` seam in `gudea-platform` | Hand-written `extern "system"` declarations (`CreateJobObjectW`, `SetInformationJobObject`, `AssignProcessToJobObject`) plus `#[link(name = "kernel32")]`; same reach, more unaudited `unsafe`. Retained as the fallback if adoption is refused | **Proposed, not adopted**: not in any `Cargo.toml`/`Cargo.lock` today; ADR 0006 Phase 1a is FFI-free and dependency-free. Adoption needs a §2 record, an MSRV-1.88 check, a `cargo-deny` + `cargo-audit` pass, and the unsafe-ledger row in [security.md](security.md) §8. Windows-only (`cfg(windows)`); Linux/macOS enforcement deferred |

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
  `gudea-javascript`, first-party (**Partially implemented**).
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
| Third-party dependencies today | `winit`/`wgpu` (ui + renderer GPU), `rustls`/`webpki-roots` (network), `image`/`flate2` (renderer), font stack (font), RustCrypto (storage/sync) — see §2; all other crates first-party only |
| First-party code policy | Rust; browser semantics first-party; zero `unsafe` in first-party code (measured count in `crates/`: **0**) |
| Allowed future deps | Approved infrastructure categories in §3 only |
| Forbidden deps | Anything embedding/bridging an existing browser engine (§4) |
| Audit tooling | `cargo-deny`, `cargo-audit` |
