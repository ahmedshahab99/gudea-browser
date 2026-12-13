# B51 — Privacy Capsules: Isolation Architecture

Implementation blueprint for user-facing container isolation inside
`gudea-privacy`. Companion to [b50-privacy-shield-engine.md](b50-privacy-shield-engine.md)
(request blocking) and [security.md](../security.md) §2.

## 1. Purpose and scope

A **Privacy Capsule** is a named, user-visible container that partitions all
persistent and ephemeral state — cookies, storage, HTTP cache, connection
pools — so distinct identities (work, personal, per-project) never share
state in one session. Scope: partition-key model, capsule lifecycle, and the
interfaces through which other crates resolve partitions. Out of scope:
blocking policy (B50), fingerprinting defense, encryption at rest
(`gudea-storage`), OS sandboxing, and capsule sync (`gudea-sync`).

## 2. Current status

**Planned.** Verified by workspace inspection: `gudea-privacy` does not exist
yet; a grep for `capsule` finds only documentation (`architecture.md`,
`security.md`, `status.md`, `roadmap.md`) and design commentary in
`gudea-storage`'s `memory.rs`/`lib.rs` docs. The one implemented building
block is `gudea-storage::memory::MemoryKv` (**Implemented and tested**), the
memory-only `KvStore` a capsule will bind for private use; its doc comments
already sketch the intended wiring. Nothing below exists in code.

## 3. Proposed crate/module layout

New crate `gudea-privacy` (architecture.md §1.2, std-only, no `unsafe`).
Capsules are a module beside the B50 shield engine:

```text
crates/gudea-privacy/
  src/lib.rs            # public contract: policy + capsule re-exports
  src/shield/           # B50 request-blocking engine
  src/capsule/
    mod.rs              # Capsule, CapsulePolicy
    registry.rs         # CapsuleRegistry: create/switch/close
    keys.rs             # StorageKey, NetworkPartitionKey derivation
    jar.rs              # per-capsule cookie jar (RFC 6265 scoped view)
```

Dependency direction (architecture.md §1.3): `gudea-network` → `gudea-privacy`
(B50 policy hooks), `gudea-storage` and `gudea-webapi` consume capsule key
types as plain data. `gudea-privacy` depends only on `gudea-storage`'s
`KvStore` trait surface — never on `gudea-network`, `gudea-webapi`, or
`gudea-ui` — keeping the graph acyclic.

## 4. Core data structures (sketch)

```rust
pub struct CapsuleId(u64);              // opaque, random, never reused
pub struct SiteKey { scheme: Scheme, registrable_domain: String } // eTLD+1

pub struct Capsule {
    id: CapsuleId,
    name: String,
    policy: CapsulePolicy,               // blocking profile, network scope
    store: Box<dyn KvStore>,             // KvEngine (persistent) or MemoryKv
}

pub struct StorageKey {                  // WHATWG Storage "storage key"
    capsule: CapsuleId,
    site: SiteKey,
}

pub struct NetworkPartitionKey {         // WHATWG Fetch "network partition key"
    capsule: CapsuleId,
    top_level_site: SiteKey,             // double-keyed with the capsule
}

pub struct CapsuleRegistry {
    capsules: HashMap<CapsuleId, Capsule>,
    active: CapsuleId,                   // default capsule id = 0
}
```

`CapsulePolicy` reuses B50's blocklist profile handle rather than duplicating
rules. Cookie jars are keyed `(CapsuleId, SiteKey)` inside `jar.rs`.

## 5. Key algorithms

| Algorithm | Behavior | Complexity |
| --- | --- | --- |
| Key derivation | `(CapsuleId, SiteKey)` tuple assembly; `SiteKey` from a pre-parsed origin | O(1); `SiteKey` computation O(len of host) once per navigation |
| Cookie retrieval | RFC 6265 retrieval algorithm over the jar for `(capsule, site)` only | O(n) over that jar; jars are disjoint across capsules |
| Cache lookup | Cache map keyed by `NetworkPartitionKey`; hits never cross keys | O(1) expected |
| Capsule close | Drop the capsule's `KvStore`, cookie jars, cache, pooled connections; ids tombstoned, never recycled | O(size of dropped state); no secure erase claimed (matches `MemoryKv` docs) |
| Cross-capsule navigation | Target site in another capsule opens a new browsing context there; context state immutable | O(1) per navigation |

## 6. Interfaces to neighboring subsystems

| Crate | Direction | Contract |
| --- | --- | --- |
| `gudea-ui` / `gudea-tabs` | calls us | create/switch/close capsule, set active capsule for new contexts |
| `gudea-network` | calls us | `NetworkPartitionKey` for cache (RFC 9111), cookie jar selection (RFC 6265), connection-pool scoping |
| `gudea-webapi` | calls us | `StorageKey` resolution for Web Storage / IndexedDB access per capsule |
| `gudea-storage` | called by us | `KvStore` binding per capsule (`KvEngine` or `MemoryKv`, `is_private` assertion) |
| `gudea-security` | called by us | site-key computation (eTLD+1), later process-per-capsule assignment |
| `gudea-sync` (Planned) | consults us | capsule boundaries decide what may ever sync; default: capsules never sync |

All requests carry an explicit `CapsuleId` in their context struct; no
ambient "current capsule" globals, so the future multi-process phase maps the
id to a capability token unchanged.

## 7. Testing strategy

- **Unit tests:** registry lifecycle (create/switch/close, id non-reuse),
  key derivation determinism, jar scoping (cookie set in capsule A is
  invisible in capsule B for the same site).
- **Property tests:** for any two distinct capsules, derived
  `StorageKey`/`NetworkPartitionKey` sets are disjoint; derivation is a pure
  function of (capsule, site); close removes exactly the capsule's state.
- **Spec conformance:** RFC 6265 §5.3/§5.4 retrieval behavior preserved
  inside a single jar; WHATWG Storage/Fetch partition semantics where our
  subset applies (documented deviations kept in this file).
- **Cross-crate integration (gudea-tests):** two capsules hitting the same
  site observe disjoint cookies and cache.

## 8. Risks and open questions

- Storage/network partitioning in the WHATWG Fetch and Storage standards is
  still evolving (e.g. partitioned cookies); do not assume today's drafts freeze.
- eTLD+1 needs Public Suffix List data; its owner crate (`gudea-network` vs
  `gudea-security`) is undecided (open, as in B45).
- Before the multi-process phase, capsules are logical partitions only — no
  sandbox claim may rest on them (security.md "not yet verified" rule).
- Secure-erase of closed capsule memory is not guaranteed by `MemoryKv`;
  do not market capsule close as forensic erasure.
- Third-party cookie policy inside a capsule (block by default?) belongs to
  B50; the boundary between the two engines must stay in one place.
- Extension access to capsule state (`gudea-extensions`) is undesigned.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `capsule/keys.rs` + `registry.rs` types with unit and property tests |
| M2 | `KvStore` binding per capsule (persistent and `MemoryKv` private path) |
| M3 | `jar.rs`: per-capsule cookie jars wired into the RFC 6265 retrieval path |
| M4 | `NetworkPartitionKey` applied to cache and connection pools in `gudea-network` |
| M5 | CLI/UI commands: create, switch, close capsule; teardown verification tests |
| M6 | (Post–multi-process) capsule↔process assignment with `gudea-security` |

Status: Planned
