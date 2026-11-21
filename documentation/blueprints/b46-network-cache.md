# b46 — Networking: HTTP cache

Blueprint for HTTP caching in `gudea-network`. Companions:
[b40-network-http1.md](b40-network-http1.md), [b44-network-dns.md](b44-network-dns.md),
[architecture.md](../architecture.md).

## 1. Purpose and scope

Store, reuse, revalidate, and invalidate HTTP responses per RFC 9111 (HTTP
Caching), so repeat loads skip the network. In scope: storing responses,
freshness/current-age math, request and response `Cache-Control` semantics,
conditional revalidation (ETag / `Last-Modified`; RFC 9110 §8.8, §13), `Vary`
variant matching (secondary keys, RFC 9111 §4.1), invalidation on unsafe
methods (§4.4), `stale-while-revalidate` / `stale-if-error` (RFC 5861),
`immutable` (RFC 8246), and a bounded in-memory plus persistent store. Out of
scope: Fetch cache-mode plumbing and CORS (WHATWG Fetch, `gudea-webapi`),
Range/partial assembly (RFC 9110 §14 — see §8), push/preload, service workers.
GUDEA's cache is *private* (one profile): shared-cache directives (`s-maxage`,
`public`, `proxy-revalidate`) parse but are non-binding; `private`/`no-store`
remain binding.

## 2. Current status

**Planned.** Verified by reading the workspace (no `cargo` run):
`crates/gudea-network` has `http/`, `cookies/`, `connection/` only; no cache
code exists in the tree. [lib.rs](../../crates/gudea-network/src/lib.rs) lists
"HTTP cache" under *Planned (not implemented — never faked)*, and
[status.md](../status.md) marks the row Planned. The types it will reuse
(`http::message::Request`/`Response`, `http::headers`) are real code;
everything below is design only.

## 3. Proposed crate/module layout

Module subtree inside `gudea-network` (ADR 0001, std-only, no `unsafe`), per
the `cache` row reserved in b40's module map. All Planned:

| Module | Responsibility |
| --- | --- |
| `cache::directive` | `Cache-Control` parsing (RFC 9111 §5.2), `Expires`/`Age`/`Date` |
| `cache::freshness` | Lifetime, current age, stale windows (RFC 9111 §4.2, RFC 5861) |
| `cache::key` | Primary key (method, normalized URI) + `Vary` secondary keys (§4.1) |
| `cache::store` | `CacheStore` trait; `MemoryStore` (hash index + LRU, byte budget) |
| `cache::policy` | Store/lookup/serve/revalidate/invalidation decisions (§3–§4.4) |
| `cache::persist` | `CacheStore` adapter over `gudea-storage` (Planned), crash-tolerant records |

Per architecture.md §1.3, `gudea-network` depends on no first-party crate;
`gudea-storage` supplies the disk backend behind the store trait or a narrow
blob contract, never a reverse dependency. A `Clock` trait (`now() -> Instant`)
abstracts `std::time` for fake-clock tests.

## 4. Core data structures

```rust
pub struct CacheKey { method: Method, uri: NormalizedUri }        // primary
pub struct SecondaryKey { fields: Box<[(HeaderName, HeaderValue)]> } // §4.1
pub struct StoredResponse {
    request_headers: HeaderMap,   // subset used for Vary matching
    status: u16,
    response_headers: HeaderMap,  // stored per §3.2
    body: BodyRef,                // Arc<[u8]> or store handle
    request_time: Instant, response_time: Instant,  // age math
    initial_age: Duration,        // corrected_initial_age, §4.2.3
}
pub enum Freshness { Fresh { lifetime: Duration }, Stale { lifetime: Duration }, Opaque }
pub struct Directives { max_age: Option<Duration>, s_maxage: Option<Duration>,
    no_cache: NoCache, no_store: bool, must_revalidate: bool,
    stale_while_revalidate: Option<Duration>, stale_if_error: Option<Duration>,
    immutable: bool }
pub enum CacheError { Io, CorruptEntry, BudgetExceeded, VaryStar }
pub trait CacheStore {
    fn get(&self, k: &CacheKey) -> Vec<StoredResponse>;
    fn put(&mut self, k: CacheKey, v: StoredResponse);
    fn invalidate_uri(&mut self, uri: &NormalizedUri);
}
```

`NormalizedUri` lowercases scheme/host, strips the default port and fragment
(WHATWG URL). `BodyRef` keeps large bodies off the stack and lets `persist`
swap `Arc<[u8]>` for a disk offset later.

## 5. Key algorithms

- **Store decision (§3)** — O(h) header scan: method understood (GET/HEAD
  always; others only with explicit freshness), status final, no
  `no-store`/`private` violation, `Vary: *` → never store. `Set-Cookie` is a
  `cookies` concern, not part of the cache key.
- **Age/freshness (§4.2)** — `current_age = initial_age + resident_time`;
  lifetime from `s-maxage`/`max-age`/`Expires`, else heuristic (≤10% of
  `Date − Last-Modified`, capped; §4.2.2). O(1), saturating arithmetic, ages
  never negative.
- **Lookup (§4–§4.1)** — O(1) hash on the primary key, then compare each
  candidate's `SecondaryKey` to the request headers, preferring the variant
  with most matching fields (§4.1); worst case O(v·h) over v variants.
- **Serving** — fresh → serve; stale within `stale-while-revalidate` → serve
  stale, revalidate in background (RFC 5861); `must-revalidate`/request
  `no-cache` → revalidate first; request `max-age`/`min-fresh`/`max-stale`/
  `only-if-cached` shift the boundary or fail without network.
- **Revalidation (§4.3)** — `If-None-Match` (weak comparison) else
  `If-Modified-Since`; on 304, merge headers per the §4.3.4 precedence list
  and reset age metadata. O(h).
- **Invalidation (§4.4)** — unsafe-method success deletes the target URI's
  entry plus same-origin `Location`/`Content-Location` URIs. O(1) per URI.
- **Eviction** — byte-budget LRU; O(1) amortized; `persist` sweeps lazily plus
  periodically (as in b44's DNS cache).

## 6. Interfaces to neighboring subsystems

| Direction | Subsystem | Contract |
| --- | --- | --- |
| Called by | `connection` / planned `fetch` in `gudea-network` | lookup → miss → network → store; 304 merge; serves HTML/CSS/script/image bytes |
| Called by | `gudea-webapi` (Planned) | WHATWG Fetch cache modes (`default`, `no-store`, `reload`, `no-cache`, `force-cache`, `only-if-cached`) map to lookup/serve decisions |
| Consulted | `gudea-privacy` (Planned) | clear-cache API, per-scheme policy (HTTPS-first) at the network boundary |
| Calls | `http` (real) | existing `Request`/`Response`, `HeaderMap`; no new wire format |
| Calls | `cookies` (real) | jar applied around cache hits; `Set-Cookie` never cached here |
| Calls | `gudea-storage` (Planned) | profile-scoped persistent entry blobs via `CacheStore` |

All callers sit above `gudea-network` in the graph (architecture.md §1.3
rule 1); nothing here depends on them.

## 7. Testing strategy

- **Unit** — directive parsing (unknown directives ignored; quoted forms);
  age math with injected fake clock; heuristic edge cases (`Last-Modified` in
  the future, missing `Date`); §4.3.4 precedence table as explicit cases.
- **Deterministic I/O** — scripted fake connection (loopback style, like
  `connection`'s tests) replaying 200/304/5xx; assert hit costs zero network
  calls, revalidation headers, and `stale-if-error` fallback.
- **Conformance** — table-driven RFC 9111 §3 store rules, §4.2 freshness, §4.3
  revalidation, §4.4 invalidation; RFC 5861 windows; RFC 8246 `immutable`;
  WHATWG Fetch cache-mode expectations; applicable web-platform-tests cache
  scenarios.
- **Property tests** (`proptest`, permitted for tests per dependencies.md) —
  ages monotone and non-negative; store/lookup round-trip; byte budget holds
  under random insert/evict traces; header merge idempotent.
- **Persistence** — corrupt/truncated entries skipped, not fatal; restart
  loses nothing flushed; concurrent access serialized behind the store handle.

## 8. Risks and open questions

- **Range/partial content** — caching 206s and assembling ranges (RFC 9110
  §14) is deferred; early versions bypass the cache for `Range` requests.
  Whether to store single ranges is open.
- **Request collapsing** — one revalidation should serve all waiters; needs an
  in-flight registry, and the blocking-vs-async executor question (b44 §8)
  shapes it.
- **Clock skew** — server `Date` vs local clock; heuristic expiry mixes both.
  Exact behavior needs documenting and tests.
- **Correctness traps** — `no-cache` ≠ `no-store`; weak vs strong validators;
  `Vary` normalization (field-name case, order): the classic interop bugs,
  each getting dedicated table cases.
- **Ownership/privacy** — persistence depends on `gudea-storage` landing;
  `MemoryStore` alone is usable meanwhile. Cache is per-profile and cleared on
  profile delete and via a `gudea-privacy` hook; Private Browsing policy
  (second store vs bypass) undecided.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `cache::directive` + `cache::freshness`: parsing, age math, fake-clock tests |
| M2 | `MemoryStore` + `cache::policy` lookup/store/serve vs a scripted fake connection |
| M3 | Revalidation (304 merge, validators) + `Vary` secondary keys + request directives |
| M4 | Invalidation (§4.4), LRU byte budget, property tests green |
| M5 | `persist` over `gudea-storage`; RFC 5861/8246 extras; Fetch cache-mode mapping |

Status: Planned
