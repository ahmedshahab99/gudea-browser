# b50 — Privacy Shield: request blocking engine

Blueprint for the request-level blocking engine inside `gudea-privacy`.
Companions: [b47-network-fetch.md](b47-network-fetch.md) (policy hook seam),
[b43-network-tls.md](b43-network-tls.md), [architecture.md](../architecture.md).

## 1. Purpose and scope

Every subresource request — script, image, stylesheet, font, XHR/fetch, media,
subdocument — passes a blocking decision before `gudea-network` dispatches it.
Privacy Shield decides from community filter lists in the de-facto
EasyList/Adblock Plus filter syntax (a community convention, not a formal
standard). In scope: list parsing to a rule IR, request matching (URL patterns,
resource-kind and third-party options, domain scoping, exception rules),
per-site toggles, block counters. Out of scope: cosmetic filtering (DOM hooks,
separate blueprint), fingerprinting defense and Privacy Capsules, list
distribution/signing, HTTPS-first mechanics (b43 owns them; Shield only
recommends), CNAME uncloaking (§8). Inputs derive from the WHATWG **Fetch
Standard** request lifecycle and **URL Standard** host decomposition.

## 2. Current status

**Planned.** Verified by reading the workspace (no `cargo`): `crates/` contains
no `gudea-privacy` and no blocking code; a workspace-wide grep for
privacy/shield/blocklist terms matches only documentation. The network
blueprints reserve the seam: b47 `fetch::hooks` lists a privacy hook, and
b40/b41/b44/b46 name `gudea-privacy` at the network boundary.

## 3. Proposed crate/module layout

New crate `gudea-privacy` (architecture.md §1.2; std-only, no `unsafe` —
ADR 0004). It is a leaf with no first-party dependencies, so
`gudea-network → gudea-privacy` (architecture.md §3.1) creates no cycle; all
inputs cross the boundary as plain data (rule 6).

| Module | Responsibility |
| --- | --- |
| `list::syntax` | Filter-list parser: comments, `@@` exceptions, `$` options |
| `list::rule` | Rule IR: pattern, anchors, option flags, `domain=` sets |
| `list::store` | `ListStore` trait seam: installed lists, staged updates |
| `engine::index` | Domain-bucketed rule index; candidate lookup |
| `engine::match` | Pattern matching, exception arbitration |
| `engine::decision` | `Decision`, per-site toggles, counters |
| `report` | Blocked-request log for UI/devtools |

## 4. Core data structures

```rust
pub enum ResourceKind { Document, Subdocument, Script, Stylesheet,
    Image, Font, Media, Xhr, Websocket, Other }

// Plain-data contract populated by gudea-network from the Fetch request.
pub struct RequestContext { pub url: UrlParts, pub kind: ResourceKind,
    pub third_party: bool }   // initiator site vs. request site (eTLD+1)
pub struct UrlParts { pub scheme: String, pub host: String,
    pub port: Option<u16>, pub path_query: String }

pub enum Decision { Allow, Block { rule: RuleId },
    UpgradeHttps { rule: RuleId } }   // applied by gudea-network

pub struct CompiledRule {
    id: RuleId,                    // (list_id, line_no) for debuggability
    pattern: Pattern,              // Literal | Wildcard | Separator tokens
    anchor: Anchor,                // Start | End | Domain | Any
    opts: OptionFlags,             // script/image/…/third-party/important
    domains: Option<DomainSet>,    // $domain= include/exclude label sets
    exception: bool,               // @@ rules
}
pub struct ShieldEngine { index: EngineIndex, lists: Vec<LoadedList>,
    site_state: SiteStateMap }
```

Compilation is two-phase (syntax → `CompiledRule` at load); request-time work
never touches raw list text.

## 5. Key algorithms

- **List compilation.** One pass per list, O(L) in list bytes; invalid lines
  are skipped with diagnostics, never fatal. `$` options parse to a bit mask
  plus a `DomainSet`.
- **Candidate lookup (domain bucketing).** Rules register under the host
  labels they can match; unconstrained rules share a global bucket. A request
  probes O(h) hash buckets (h = host label count) plus the global bucket:
  O(1) probes on average + O(C) candidates; worst case degrades to O(R) per
  request — property tests watch for this.
- **Pattern match.** Token scan of the URL against `*` (any run) and `^`
  (separator char or URL end, per the ABP convention): O(p × u) worst case
  (p pattern, u URL length); typical candidates fail on the first token.
- **Exception arbitration.** Block and exception candidates match the same
  request; any matching `@@` rule forces `Allow` unless the block rule is
  `important`. Kind/`third-party`/`domain=` checks are O(1) bit tests applied
  before pattern matching.
- **Third-party test.** eTLD+1 comparison of initiator vs. request host using
  Public Suffix List data: O(label count) after PSL load.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-network` | `fetch::hooks` policy seam (b47): `check(&RequestContext) -> Decision` before dispatch; blocked URLs must not populate the cache (b46) |
| called by | `gudea-ui` / `gudea-tabs` | shield state, per-site toggle, counters |
| called by | `gudea-devtools` | blocked-request log (`report`) |
| calls | nothing first-party | leaf crate; `ListStore`, clock, PSL data are injected traits |
| data from | `gudea-storage` | list enablement, per-site overrides, staged updates (wired by the caller) |
| data from | `gudea-network` | list downloads arrive as bytes; Shield never opens sockets |

## 7. Testing strategy

- **Unit tests** (deterministic, no network — workspace policy): hand-written
  fixture lists covering anchors, wildcards, separators, each supported
  option, `domain=` include/exclude, exceptions, `important`, malformed lines;
  request tables asserting `Decision` per case.
- **Conformance**: the ABP syntax has no formal test suite; pin a documented
  syntax subset and run a checked-in (rule, URL, expected decision) corpus as
  the gate inside `gudea-tests`, with an explicit subset allowlist — no
  compatibility percentages until the harness reports them.
- **Property tests** (Planned): parse→compile never panics on arbitrary bytes;
  matching is deterministic and line-order independent; a matching exception
  yields `Allow` unless `important`; bucketed candidates ⊇ a naive O(R)
  reference matcher's matches (equivalence).
- **Performance**: a measured benchmark over a large synthetic rule set and
  request stream, recorded only once it actually runs.

## 8. Risks and open questions

- **Syntax dialect drift**: uBlock Origin extends ABP syntax; the IR must
  tolerate extension without redesign.
- **PSL ownership**: third-party tests need Public Suffix List data —
  `gudea-network`'s URL module (b47 §8), a future `gudea-url`, or here?
  Sharing must not create a `gudea-network`↔`gudea-privacy` cycle.
- **List supply chain**: lists are untrusted, unbounded input; staged updates,
  size caps, and signing belong to `gudea-storage`/`gudea-security`.
- **Cache / service-worker interplay**: blocked requests must not populate the
  RFC 9111 cache (b46) and must respect Fetch interception (b47).
- **Memory footprint**: compiled lists in std-only Rust may be large; measured
  numbers must precede any efficiency claim.
- **HTTPS-first / fingerprinting defense** share the hook; their split of
  responsibility with Shield is only sketched.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `list::syntax` + rule IR: ABP core subset (URL pattern, anchors, `$` options, `domain=`) + fixture corpus |
| M2 | Domain-bucketed matcher + exception arbitration; naive reference matcher for equivalence tests |
| M3 | `fetch::hooks` integration (b47 M5): `check()` before dispatch, cache suppression, `report` counters |
| M4 | Per-site toggle + persistence via `gudea-storage`; list state through `ListStore` |
| M5 | HTTPS-first recommendation parity with b43; blocked-request log to UI/devtools |
| M6 | Property-test suite + corpus gate in `gudea-tests`; first recorded benchmark |

Status: Design complete
