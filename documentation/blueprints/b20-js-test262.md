# B20 — JavaScript Engine: test262 Conformance Strategy

How GUDEA measures JavaScript correctness: a DOM-free harness for **test262**
(TC39's official ECMA-262 conformance suite), its data contracts, and the
reporting rules that keep conformance claims honest. Anchors: ECMA-262
(incl. Annex B, normative optional); WHATWG HTML event loop for job draining.
Related: [architecture.md](../architecture.md), [status.md](../status.md),
B01–B17.

## 1. Purpose and scope

Scope: index a pinned test262 checkout; parse each test's YAML frontmatter
(`flags`, `features`, `negative`, `includes`, `esid`); run tests through the
`gudea-javascript` public API with the suite's own `harness/*.js` support
files; classify outcomes; report raw counts and per-feature matrices; enforce
a CI regression gate. Out of scope: ECMAScript semantics themselves
(B01–B17), ECMA-402/Intl tests, WHATWG/W3C suites (WPT needs its own harness).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` holds `gudea-dom`,
`gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`, `gudea-engine`,
`gudea-layout`, `gudea-network`; no `gudea-javascript` crate exists, and grep
over `crates/` for test262/frontmatter/YAML code returns nothing.
`gudea-tests` covers only HTML/DOM integration tests. No conformance number
is claimed anywhere; test262 stays "not yet measured" (status.md).

## 3. Proposed crate/module layout

New test-infrastructure crate `crates/gudea-test262` (lib + binary, never
linked into the browser; std-only per ADR 0004):

| Module | Responsibility |
| --- | --- |
| `frontmatter.rs` | Parser for the restricted YAML subset in test262's `/*--- … ---*/` headers |
| `manifest.rs` | Walks `test262/test/{language,built-ins,annexB}` at a pinned revision; builds the `TestRecord` index |
| `engine.rs` | `ScriptEngine` seam over `gudea-javascript`; `FakeEngine` for harness self-tests |
| `runner.rs` | Per-test realm, include loading, wrapper synthesis, negative-phase assertion |
| `host.rs` | The `$262` object (`createRealm`, `evalScript`, `detachArrayBuffer`, `gc`, `IsHTMLDDA`) over B05 `HostHooks`/`HostObject` |
| `report.rs` | Raw counts, per-feature matrix, diff against `expectations.txt` |

Direction: `gudea-test262` → `gudea-javascript` → std (architecture §1.3);
`gudea-dom`/`gudea-webapi` forbidden (rule 5). The checkout is *data*, not a
Cargo dependency: a pinned git revision recorded in every report.

## 4. Core data structures (sketches)

```rust
pub struct TestRecord {
    pub rel_path: PathBuf,          // test/built-ins/…
    pub mode: Mode,                 // Script | Module
    pub negative: Option<Negative>, // phase: Parse|Resolution|Runtime; err_type
    pub flags: Vec<Flag>,           // raw, async, onlyStrict, noStrict, …
    pub features: Vec<String>,      // "Proxy", "BigInt", …
    pub includes: Vec<String>,      // harness files loaded first
}
pub enum Outcome {
    Pass, Fail { detail: String }, WrongNegativePhase,
    Timeout, UnsupportedFeature(String), HarnessBug(String),
}
pub struct RunReport {
    pub suite_rev: String,
    pub counts: BTreeMap<OutcomeKind, usize>,
    pub failures: Vec<Failure>,
    pub feature_matrix: BTreeMap<String, (usize, usize)>, // passed, total
}
```

Counting unit: the **(file, variant)** execution — a test run in both strict
and non-strict mode counts twice.

## 5. Key algorithms

| Algorithm | Approach | Complexity |
| --- | --- | --- |
| Manifest build | one directory walk; frontmatter parse per file | O(F) files; O(header) each |
| Frontmatter parse | line scanner over the header; `\|` block scalars for `description`; unknown keys recorded, never fatal | O(header) |
| Variant selection | `onlyStrict`/`noStrict`/`module`/`raw` → 1–2 variants; strict variant prepends `"use strict";` to the *wrapper*, not the file | O(1)/test |
| Wrapper synthesis | non-`raw` tests run inside a synthetic function (isolates completion, enables strict injection); line offset kept so errors map to source lines | O(source) |
| Negative assertion | compile first — `phase: parse` must fail there; else match thrown error's constructor identity against `negative.type` | O(1) after run |
| Per-test run | fresh Realm + intrinsics + includes + run + job drain for `async` (WHATWG HTML microtask semantics via `HostHooks`) | O(realm init + test cost) |
| Feature filter | frontmatter `features` ⊆ capability map → recorded `UnsupportedFeature` skip, never a pass | O(k)/test |
| Reporting | aggregate; diff vs `expectations.txt`; CI fails on new failures and unrecorded skip-set changes | O(T) |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-javascript` | called | parse/compile (B02/B04), `Realm::run_function`, job drain (B05), `JsError` with constructor identity (B12) |
| `$262` host surface | given to engine | B05 `HostHooks`/`HostObject`; `createRealm` builds a second realm; `detachArrayBuffer` needs B17 |
| `gudea-tests` / CI | consume | pinned-slice run; the binary emits the report from which status.md is updated |
| `gudea-browser` | optional | `gudea test262` CLI subcommand printing the report |
| `gudea-dom`, `gudea-webapi` | forbidden | rule 5: the harness stays DOM-free |

## 7. Testing strategy

- **Unit:** frontmatter parser against header fixtures copied verbatim from
  the pinned revision; wrapper invariants (`noStrict` never gains
  `"use strict";`, `raw` never wrapped, line offsets preserved).
- **Self-tests:** `FakeEngine` proves classification (wrong error type, wrong
  phase, timeout, skip) before `gudea-javascript` exists.
- **Property tests:** byte-fuzz the frontmatter parser (no panic, no hang);
  random flag sets respect `onlyStrict`/`noStrict` under variant selection.
- **Conformance:** pinned test262 revision over implemented slices; raw
  pass/fail/unsupported counts only — never a compatibility percentage.

## 8. Risks and open questions

1. **YAML drift** (block scalars, escapes): degrade to a recorded parse-skip,
   never guess.
2. **Suite drift** with TC39: pin a revision; upgrades are deliberate changes
   accompanied by a delta diff.
3. **Annex B** is normative-optional but web-critical: browser profile
   requiring `annexB/` slices vs. core profile — decide before first numbers.
4. **Realm-per-test cost** vs. contamination risk from recycling; v0 is slow
   and safe.
5. **`$262.agent`/SharedArrayBuffer** tests need workers (B10): visible skips,
   never silence.
6. **Cross-realm error matching:** `instanceof` fails across realms; match
   well-known intrinsic identity.
7. **Expectations files can hide rot:** show skip counts beside pass counts.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| T1 | `frontmatter.rs`, `manifest.rs`, `ScriptEngine` + `FakeEngine` classification tests (engine-independent) | Planned |
| T2 | `harness/*.js` loading, wrapper synthesis, `$262` stub (`createRealm`, `evalScript`) | Planned |
| T3 | First runs over the implemented slice; raw counts + `expectations.txt` baseline — first-working-version gate | Planned |
| T4 | `async` (needs B10), `module` tests (needs B11), `detachArrayBuffer` (needs B17) | Planned |
| T5 | CI shards + per-feature matrix; status.md updated only from measured runs | Planned |

T2+ depend on B05 I1 (interpreter) landing; T1 can start immediately.

---

Status: Planned
