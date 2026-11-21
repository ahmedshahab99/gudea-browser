# b47 — Networking: Fetch pipeline and CORS

Blueprint for the WHATWG Fetch pipeline and CORS protocol. Companions:
[b40-network-http1.md](b40-network-http1.md),
[b44-network-dns.md](b44-network-dns.md), [architecture.md](../architecture.md).

## 1. Purpose and scope

Every loaded byte — navigation HTML, CSS, JS, fonts, images, script requests —
must pass one policy-correct pipeline. The WHATWG **Fetch Standard** defines
it (request lifecycle, redirects, response filtering) plus the **CORS
protocol** gating cross-origin reads. In scope: the `fetch()` algorithm minus
its JS surface, request/response types, redirects, CORS checks and preflights,
response filtering, policy hooks (credentials, W3C CSP3 `connect-src`, W3C
Subresource Integrity). Out of scope: JS bindings (`gudea-webapi`), HTTP
caching (RFC 9111), WebSocket, transports (b40–b44), URL parsing per the
WHATWG **URL Standard** (home, see §8).

## 2. Current status

**Planned** — nothing exists. Verified by reading the workspace (no `cargo`):
`crates/gudea-network` has `http/` (RFC 9110/9112 messaging), `cookies/`
(RFC 6265), `connection/` (blocking `TcpStream`); `lib.rs` lists
"Fetch/CORS semantics" under *Planned*. No URL type, no origin type, no
`gudea-webapi` crate; nothing fetches resources today.

## 3. Proposed crate/module layout

Modules inside `gudea-network` (ADR 0001; std-only, no `unsafe` — ADR 0004):

| Module | Responsibility |
| --- | --- |
| `url` | WHATWG URL parse/serialize; `domain to ASCII`; origin tuples |
| `fetch::request` | `Request` model: method, URL, headers, body, mode, credentials, redirect mode |
| `fetch::run` | `fetch()` main algorithm: scheme dispatch, redirect loop, finalization |
| `fetch::cors` | Preflight, `Access-Control-*` checks, preflight cache |
| `fetch::filter` | Response filtering (`basic`/`cors`/`opaque`/`opaqueredirect`) |
| `fetch::hooks` | Trait seams: cache, cookies, CSP, privacy, integrity |

**Placement note (needs an ADR):** `lib.rs` and b40 assign Fetch/CORS to
`gudea-webapi`. This blueprint puts the spec *algorithm* here so all
consumers (`gudea-webapi`, `gudea-engine` subresources, `gudea-browser`
navigation) share one pipeline; only JS-visible objects stay in
`gudea-webapi`. Dependency direction (architecture.md §1.3) holds:
`gudea-network` calls no first-party crate.

## 4. Core data structures

```rust
pub struct Url { scheme: String, /* fields per WHATWG URL Standard */ }
pub enum Origin { Tuple { scheme, host, port: Option<u16> }, Opaque }
pub enum RequestMode { SameOrigin, NoCors, Cors, Navigate }
pub enum CredentialsMode { Include, SameOrigin, Omit }
pub enum RedirectMode { Error, Follow, Manual }
pub struct Request { method, url: Url, headers, body: Option<Body>,
    mode, credentials, redirect, referrer, initiator }
pub enum ResponseType { Basic, Cors, Opaque, OpaqueRedirect, Default }
pub struct Response { status: u16, headers, body: Body,
    type_: ResponseType, url_list: Vec<Url> }
pub enum FetchError { Network(HttpError), DisallowedRedirect,
    Cors(CorsFailure), MethodMismatch, BlockedByPolicy }
```

`Body` is a streaming handle (b40 M2) with a buffering adapter; today's
whole-message `Vec<u8>` is the M1 stopgap. Transport and policy are injected
traits (`HttpIO`, `FetchCache`, `FetchPolicy`) so tests need no sockets —
same seam style as `HostResolver` in b44.

## 5. Key algorithms

- **Main fetch loop** ("main fetch"): scheme dispatch, cookie attach (existing
  `cookies::jar`), CORS check before dispatch in `cors` mode, response
  classification. O(hops × message); hop cap (spec default 20) guarantees
  termination.
- **Redirects** (RFC 9110 §15.4: 301/302/303/307/308): 303 → GET, body
  dropped; 301/302 rewrite POST→GET (legacy); 307/308 preserve. Each hop
  re-runs CORS; `Authorization`/cookies stripped cross-origin. O(h) per hop.
- **CORS check** ("CORS check"): byte-wise `Access-Control-Allow-Origin` match
  against the serialized origin (`*` only without credentials) plus
  `Allow-Credentials: true` when credentialed. O(h).
- **Preflight** ("CORS-preflight fetch"): OPTIONS with
  `Access-Control-Request-Method`/`-Headers`; non-safelisted methods and
  headers must be allowed. Cache keyed (origin, URL, credentials), TTL from
  `Access-Control-Max-Age`, clamped. O(1) lookup.
- **Response filtering**: `basic` strips non-safelisted response headers
  (never `Set-Cookie`); `cors` also honors `Expose-Headers`; `opaque` yields
  status 0, empty body. O(h). CSP3/SRI policy hooks run before dispatch;
  denial short-circuits with `BlockedByPolicy`.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-webapi` | JS `fetch()`, XHR; WebSocket hand-off |
| called by | `gudea-engine` | HTML subresources, `@import`, `@font-face` (b31) |
| called by | `gudea-browser` | navigation, downloads |
| calls | `http`, `connection` (exists); `dns`/`tls`/`cache` (Planned) | messages, wire I/O (pool b40 M3), b44, b43, RFC 9111 revalidation |
| calls | `cookies` (exists) | attach/extract; `SameSite` enforcement lands here (§8) |
| policy | `gudea-privacy`, `gudea-security`, `gudea-storage` | blocklists, cert policy, persistence via `fetch::hooks` |

## 7. Testing strategy

- **Unit tests** (deterministic, no external network — workspace policy):
  scripted fake `HttpIO` for redirect chains, preflight outcomes, method
  rewriting, header stripping; loopback listener for simple GETs.
- **Spec conformance** (Planned): W3C/WHATWG **web-platform-tests** `fetch/api`
  and `cors/` via the `gudea-tests` conformance runner with an explicit
  subset allowlist — no percentage claims until the harness reports them.
- **Property tests** (Planned): redirect termination on arbitrary 3xx chains;
  preflight cache never serves past TTL; filter idempotence.
- **Security regressions**: `ACAO: null`, `*` with credentials, case and
  whitespace tricks in `Access-Control-*`, header injection via URLs.

## 8. Risks and open questions

- **Placement ADR** (§3): reconcile with `lib.rs`/b40, which assign Fetch to
  `gudea-webapi`.
- **URL home**: fine as a module here, but `gudea-javascript` (b11 module
  resolution) may need URLs without the network stack — extract `gudea-url`
  then. The workspace has no URL type today.
- **Async model**: blocking transport today; concurrent subresource fetches
  need the executor decision (dependencies.md Option A/B) before M3.
- **`SameSite`/`HttpOnly` enforcement** (RFC 6265bis) happens at fetch time;
  ownership split with `gudea-webapi` (script access) must be written down.
  Today the attribute is only parsed and stored.
- **Opaque origins** (sandboxed frames) always fail CORS; interplay with site
  isolation (`gudea-security`) is undesigned. Fetch is a living standard —
  pin a revision in the conformance runner.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `url`/`Origin`, `Request`/`Response`; same-origin GET over existing `http`+`connection` |
| M2 | Redirect loop: method rewrite, header stripping, hop cap |
| M3 | CORS: preflight, checks, preflight cache, `fetch::filter` |
| M4 | Credentials: cookies, `SameSite` enforcement, opaque responses |
| M5 | Policy hooks, streaming bodies, RFC 9111 cache interplay |
| M6 | WPT `fetch/` subset conformance gate in `gudea-tests` |

Status: Design complete
