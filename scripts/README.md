# scripts/ — build, test, and policy tooling

Helper scripts for building, testing, and auditing the GUDEA workspace on
Windows. All scripts are PowerShell and run under both Windows PowerShell 5.1
(`powershell -File ...`) and PowerShell 7 (`pwsh ...`). Every script can be
invoked from any directory; it always operates on the workspace root (the
parent of `scripts/`).

## Scripts

| Script | What it does | How to run | Status |
| --- | --- | --- | --- |
| `scripts/build.ps1` | Runs `cargo build --workspace`, echoes a clear `BUILD: PASS` / `BUILD: FAIL` banner, exits nonzero on failure. | `powershell -File scripts/build.ps1` | **Implemented and tested** (ran 2026-11-20; PASS) |
| `scripts/test.ps1` | Runs `cargo test --workspace`, prints the full output plus a per-crate summary of the harness `test result:` lines, exits nonzero on failure. | `powershell -File scripts/test.ps1` | **Implemented and tested** (ran 2026-11-20; script logic verified against current cargo output 2026-12-12 — full suite last run centrally, see git history) |
| `scripts/run.ps1` | Passthrough to the GUDEA CLI: `cargo run -q -p gudea-browser -- <args>`, preserving the CLI's exit code. Note: do **not** add a `--` separator before the args (e.g. `run.ps1 -- --version`): PowerShell forwards it verbatim and the CLI rejects it as an unknown command. | `powershell -File scripts/run.ps1 --version`<br>`pwsh scripts/run.ps1 parse tests\fixtures\sample.html` | **Implemented and tested** (ran 2026-11-20; re-verified 2026-12-12: `--version` → stdout exactly `gudea 0.1.0`, exit 0) |
| `scripts/audit.ps1` | Runs `cargo deny check` and `cargo audit` when installed. If a tool is missing it prints the exact install command (`cargo install cargo-deny` / `cargo install cargo-audit`) and exits 0 with a warning; exits nonzero only when an audit that actually ran failed. It never installs anything. | `powershell -File scripts/audit.ps1` | **Implemented and tested** (2026-12-12 run on this machine: neither tool installed — both skipped with install instructions, exit 0. Earlier full runs with both tools installed passed; see git history) |

Note on test status: **1056 tests, 0 failures** was the count after wave 8
(historical benchmark only — waves 9–17 have landed since, so the current
count is higher; a full count requires running the suite). Re-run
`scripts/test.ps1` after any new wave lands. The benchmark harness and native
window binaries are built from the same workspace member list.

## Policy and CI files

| File | What it does | Status |
| --- | --- | --- |
| `deny.toml` | cargo-deny policy: RustSec advisories deny vulnerabilities and yanked crates (three documented unmaintained exceptions); license allow-list (MIT, Apache-2.0, BSD-2/3, ISC, Unicode-3.0, Zlib, BSL-1.0, 0BSD, CC0-1.0, MPL-2.0 flagged weak copyleft, CDLA-Permissive-2.0 for root-CA data); duplicate versions warn; explicit `[bans].deny` list of embedded-browser-engine crates (Chromium/CEF, Gecko, Servo, WebKit/WebKitGTK, WebView/WebView2, Tauri/Wry) per the project rule that GUDEA never embeds or wraps an existing engine; crates.io-only sources (no git, no unknown registries). | **Implemented and tested** — full `cargo deny check` passed in earlier runs with the tool installed (see git history); not re-run 2026-12-12 (tool absent, see audit.ps1 row). |
| `rustfmt.toml` | Conservative stable rustfmt options (`max_width = 100`, `edition = "2021"`). | Provided; parsed cleanly by `cargo fmt`. |
| `.editorconfig` | UTF-8, LF, final newline; 4-space indent for Rust/TOML; 2-space for YAML/JSON; Markdown trailing whitespace preserved (hard line breaks). | Provided. |
| `.github/workflows/ci.yml` | GitHub Actions: checkout, install stable Rust (rustfmt+clippy), `cargo build --workspace`, `cargo test --workspace`, `cargo clippy` (warning-only while the codebase is actively landing), `cargo fmt --check`. | **Provided; no CI run verified** — a GitHub remote is configured but no run has been verified from this checkout; nothing here claims CI passes. Note the `main` vs local `master` branch mismatch flagged in the workflow header. |

## Policy background

The dependency rules encode two project decisions:

1. **No embedded engines.** GUDEA is an independently written engine
   (see `documentation/adr/0001-workspace-layout.md`). Any crate that embeds
   or wraps Chromium, Gecko, Servo, WebKit, or a system WebView is banned in
   `deny.toml`, including as a transitive dependency.
2. **MIT + permissive-only.** First-party code is MIT (ADR 0005); dependency
   licenses are restricted to a permissive allow-list. MPL-2.0 is allowed but
   flagged: weak copyleft is acceptable for tooling, review before any runtime
   use.
