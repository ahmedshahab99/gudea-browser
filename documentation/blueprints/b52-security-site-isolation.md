# B52 — Security: Site Isolation and Origin Model

Blueprint. Spec anchors: WHATWG URL Standard (origin computation), WHATWG
HTML Standard (origin, opaque origins, sandboxing), WHATWG Fetch Standard
(CORS), RFC 3986, RFC 6454 (Web Origin Concept), RFC 5891 (IDNA), RFC 6265.

## 1. Purpose and scope

Define GUDEA's origin model and site isolation: how an `Origin` is computed
from a URL, how a `Site` (scheme + eTLD+1) is derived, how cross-site
documents get separate content processes, and how cross-process messages are
authorized by capability instead of ambient authority. Out of scope: OS
sandbox policy (`gudea-platform`, security.md §3), TLS policy
(`gudea-network`), Privacy Capsule UX (`gudea-privacy`) — all consume these
types.

## 2. Current status

**Planned — nothing exists in the workspace.** Verified by inspection:
`crates/` holds `gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`,
`gudea-tests`, `gudea-engine`, `gudea-layout`, `gudea-network`,
`gudea-storage`, `gudea-renderer`, `gudea-javascript`; there is no
`gudea-security` crate, and a grep for origin/site/isolation types finds only
unrelated matches (cascade origins in `gudea-engine`, geometry origins in
`gudea-layout`). Design intent lives only in architecture.md §4 and
security.md §2–§4.

## 3. Proposed crate/module layout

New engine-layer crate `gudea-security` (architecture.md §1.3 dependency
rules: downward arrows only; here `STOR → SEC → PLAT` per §3.1).

| Module | Contents |
| --- | --- |
| `origin.rs` | `Origin`, opaque origins, RFC 6454 serialization |
| `site.rs` | `Site`, eTLD+1 via vendored Public Suffix List |
| `idna.rs` | Host normalization (UTS 46 / RFC 5891 subset) |
| `process_model.rs` | `SiteProcessTable`, process assignment/swaps |
| `capability.rs`, `ipc_schema.rs` | Capability grants; versioned, deny-by-default IPC envelope |
| `partition.rs` | Storage/cookie partition keys (site + capsule id) |

Depends on `std` and `gudea-platform` only — never on `gudea-dom`,
`gudea-webapi`, or application crates.

## 4. Core data structures (sketches)

```rust
pub enum Scheme { Http, Https, File, Data, Blob, About, Extension, Custom(u64) }
pub struct Host;                       // IDNA-normalized or IP literal
pub enum Origin {
    Tuple { scheme: Scheme, host: Host, port: Option<u16> },
    Opaque { nonce: u64 },             // data:, sandboxed frames, some blob:
}
pub struct Site { scheme: Scheme, registrable_domain: Host }
pub struct OriginId(u32); pub struct SiteId(u32);   // interned, O(1) eq
pub struct SiteProcessTable {
    site_to_process: HashMap<SiteId, ProcessId>,
    process_to_sites: HashMap<ProcessId, SmallVec<[SiteId; 1]>>,
}
pub enum Capability { Fetch { endpoint: OriginId }, Storage { key: PartitionKey }, FileHandle { token: u64 } }
pub struct IpcEnvelope { version: u16, msg_type: u16, caps: Vec<Capability>, payload: &[u8] }
```

Tuple equality is structural; opaque origins are distinct by nonce, per HTML
Standard semantics. `document.domain` relaxation is deliberately not modeled.

## 5. Key algorithms

1. **Origin computation** — O(1) after host normalization; `data:`/`file:`/
   non-special schemes yield opaque origins. IDNA is O(len(host)).
2. **Site computation** — longest match down a PSL trie, O(len(host)), one
   step per label; IP literals and `localhost` are their own site.
3. **Same-origin check** — O(1) on interned `OriginId`; the interner is owned
   by the browser process, mirrored read-only into renderers.
4. **Process assignment** (navigation) — O(1) amortized lookup; cross-site
   navigation triggers a process swap before the response body reaches any
   renderer; same-site navigation reuses the process.
5. **IPC capability check** — deny-by-default decode: unknown `msg_type` or
   missing capability is rejected before dispatch, O(caps) per message.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-webapi` | same-origin checks, CORS (Fetch Standard) |
| called by | `gudea-network` | `Site` for cookie scoping (RFC 6265) |
| called by | `gudea-storage` | `PartitionKey` for stores and capsules |
| called by | `gudea-browser` / `gudea-ui` | process spawn/adopt/kill |
| calls | `gudea-platform` | sandbox primitives (§3 of security.md) |

## 7. Testing strategy

- **Unit tests:** origin parsing tables (special vs non-special schemes,
  default ports, IPv6) per WHATWG URL behavior; PSL wildcard/private-section
  cases.
- **Property tests:** same-origin is an equivalence relation over generated
  URL pairs; site computation is idempotent; two `SiteId`s never share a
  process.
- **Spec conformance:** relevant `web-platform-tests` subsets (origin,
  sandboxed iframe, CORS) once `gudea-webapi` exists; per-test pass/fail
  ledger — no compatibility percentage is claimed until measured.
- **Fuzzing:** IPC envelope decoder rejects malformed payloads without
  panics; reject-unknown as fuzz oracle. PSL data validated against upstream
  self-tests at each update.

## 8. Risks and open questions

- PSL staleness under-isolates sites; needs an update procedure and version
  stamp in `--version`.
- Opaque-origin proliferation stresses the interner and storage keys; reclaim
  policy open.
- `blob:`/`filesystem:` origin inheritance is non-obvious; defer, keep the
  enum extensible.
- COOP/COEP cross-origin isolation interacts with process assignment;
  undesigned.
- IPC schema version skew across updates; envelope versioning is specified,
  upgrade policy is not.
- Site isolation alone is not a sandbox claim (security.md §3 forbids claims
  before per-OS verification).

## 9. Milestones

| # | Deliverable | Depends on |
| --- | --- | --- |
| M1 | `origin.rs` + `idna.rs`, unit/property tests | — |
| M2 | `site.rs` + vendored PSL + tests | M1 |
| M3 | `process_model.rs` in a simulated single-process harness | M2 |
| M4 | `ipc_schema.rs` + `capability.rs`, fuzz-verified decoder | M3 |
| M5 | Origin checks in `gudea-webapi`, partition keys in `gudea-storage` | M4 |
| M6 | Real multi-process wiring (roadmap Phase 8) + per-OS sandbox verification | M5, `gudea-platform` |

Status: Planned
