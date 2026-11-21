# B45 — Networking: cookie store (RFC 6265)

Blueprint for GUDEA's cookie engine: `Set-Cookie` parsing, storage, and
request cookie-string generation. Spec anchors: **RFC 6265**; prefixes and
eviction from **RFC 6265bis**; header syntax from **RFC 9110**.

## 1. Purpose and scope

In scope: the RFC 6265 state-management model — §5.1 matching primitives,
§5.2 `Set-Cookie` parsing (per-attribute error handling), §5.3 storage
(domain/path defaulting, public-suffix check, persistent vs session, expiry,
replacement), §5.4 cookie-string generation and ordering — plus eviction,
`__Host-`/`__Secure-` prefix rules (RFC 6265bis §5.6), and a persistence
contract for `gudea-storage`. Out of scope: `SameSite`/`HttpOnly`
*enforcement* and `document.cookie` formatting (WHATWG Fetch / HTML document
cookie model) — `gudea-webapi`/policy concerns that consume this crate.

## 2. Current status (verified in the workspace)

The in-memory RFC 6265 core **already exists** in
`crates/gudea-network/src/cookies/` (`mod.rs`, `date.rs`, `jar.rs`,
`tests.rs`): §5.2 parsing, §5.3 storage, §5.4 retrieval with ordering,
cookie-date parsing (§5.1.1), prefix rules, expiry/session eviction, with
unit tests written per algorithm. The tests were **not executed in this
session** (concurrent builds; no `cargo` runs allowed).
`documentation/architecture.md` still labels `gudea-network` *Planned* — the
label lags the code. Not implemented: jar persistence, the full Public
Suffix List (a simplified single-label + seven-entry two-label check stands
in), `SameSite`/`HttpOnly` enforcement, CHIPS partitioned cookies (RFC
6265bis §2.1), per-site eviction caps.

## 3. Proposed crate/module layout

Per `documentation/architecture.md` §1.3 (ADR 0001): cookies live inside the
engine crate `gudea-network` (std-only this milestone), called downward from
`gudea-webapi` and the future network service.

| Path | Contents | Status |
| --- | --- | --- |
| `cookies/mod.rs` | `SetCookie`, `Cookie`, `CookieError`; §5.1–5.2 primitives | Implemented |
| `cookies/date.rs` | §5.1.1 cookie-date parse/format | Implemented |
| `cookies/jar.rs` | `CookieJar`, `StoreOutcome`: §5.3 storage, §5.4 retrieval, eviction | Implemented |
| `cookies/persist.rs` | Jar snapshot conversion for `gudea-storage` | Planned |
| `cookies/psl.rs` | Full Public Suffix List lookup | Planned |

## 4. Core data structures

Types in `cookies/mod.rs`: `SetCookie` (name, value, `Option<String>`
domain/path, `Option<SystemTime>` expires, `Option<i64>` max_age, secure,
http_only, `Option<SameSite>`); `Cookie` (name, value, domain,
`host_only: bool`, path, `persistent: bool`, `expires_at: Option<SystemTime>`,
secure, http_only, same_site, creation_time, last_access_time);
`CookieJar { hosts: BTreeMap<String, Vec<Cookie>> }` keyed by cookie-domain.
Planned: a `PartitionKey` (top-level site) on `Cookie` and jar key
`(partition, cookie-domain)` for CHIPS; a versioned `JarSnapshot` row format
owned by `gudea-storage`, converted here.

## 5. Key algorithms

| Algorithm | Spec | Complexity (n = jar size, k = matches) |
| --- | --- | --- |
| `parse_set_cookie` | §5.2 | O(len) single pass over attributes |
| `domain_matches` / `path_matches` / `default_path` | §5.1.3–5.1.4 | O(host/path length) |
| `set_cookie` (storage) | §5.3 | O(bucket) scan for name+domain+path replacement |
| `cookies_for_request` | §5.4 | O(n) scan + O(k log k) sort (longer path first, then earlier creation time) |
| `evict_expired` / `evict_session_cookies` | RFC 6265bis §5.7 | O(n) retain passes |
| PSL lookup (planned) | Public Suffix List | O(labels) vs pre-parsed suffix set |

Invariants: replacement preserves `creation_time` (§5.4 ordering); `Max-Age`
beats `Expires`; already-expired storage removes the matching entry and
stores nothing.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| Called by | `gudea-network` `http`/`connection` | Inject `Cookie:` on requests; extract `Set-Cookie` values (RFC 9110; multiple fields kept as a list) |
| Called by | `gudea-webapi` (Fetch/XHR, `document.cookie`) | `store_set_cookie`, `cookie_header`; caller filters `HttpOnly` before script-visible reads |
| Called by | `gudea-privacy` / `gudea-security` | SameSite/site decisions pass context in; the jar stores attributes, never decides policy |
| Calls | `gudea-storage` (Planned) | Persist/restore snapshots; session-cookie eviction on shutdown; at-rest protection per `documentation/security.md` |

Dependency direction is downward-only: `gudea-network` must not depend on
`gudea-webapi` or feature crates.

## 7. Testing strategy

- **Unit tests** (in `cookies/tests.rs`, not run here): attribute edge cases,
  cookie-date shapes (leap years, invalid days), domain/path matching tables,
  host-only vs domain cookies, public-suffix rejection, expiry deletion,
  replacement ordering, `Secure` gating, prefix rules.
- **Spec conformance:** port RFC 6265 §5.2–5.4 example sets and public
  `Set-Cookie` vectors as data-driven tables; PSL vectors once `psl.rs`
  lands.
- **Property tests:** `cookie_header` re-parses to the same name/value
  multiset; retrieval never yields an expired cookie; cookie-date
  parse/format round-trip; eviction never removes unexpired cookies.
- **Integration:** loopback HTTP exchange setting and returning cookies
  through `connection`.

## 8. Risks and open questions

1. **Public Suffix List** — the simplified check over/under-rejects; PSL data
   licensing and update cadence need a decision per
   `documentation/dependencies.md`.
2. **SameSite** — enforcement needs schemeful-same-site computation; owning
   crate (`gudea-security` vs here) is open.
3. **Eviction caps** — jar size is unbounded; RFC 6265bis per-site/total
   limits needed before untrusted content can grow it.
4. **Clock rollback** — APIs take `now: SystemTime` (test-friendly);
   wall-clock rollback behavior unspecified.
5. **Persistence format** — versioning and corruption tolerance must be
   agreed with `gudea-storage` before `persist.rs`.

## 9. Milestones to a first working version

1. **M1** — RFC 6265 core (done; pending test execution): parse, store,
   retrieve, evict.
2. **M2** — Wire integration: `Set-Cookie`/`Cookie` in the HTTP path, with a
   loopback integration test.
3. **M3** — Full Public Suffix List (`psl.rs`) replacing the simplified
   check.
4. **M4** — Persistence contract with `gudea-storage` (`persist.rs`),
   session-cookie shutdown eviction.
5. **M5** — Policy hooks (SameSite/HttpOnly enforcement inputs), eviction
   caps (RFC 6265bis), CHIPS partition keys.

Status: Partially implemented
