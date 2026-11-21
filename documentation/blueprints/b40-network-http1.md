# b40 — Networking: HTTP/1.1

Blueprint for HTTP/1.1 messaging in `gudea-network`. Companions:
[architecture.md](../architecture.md), [dependencies.md](../dependencies.md).

## 1. Purpose and scope

HTTP/1.1 turns requests into response bytes for the HTML tokenizer. In scope:
message model, wire parsing/serialization, body framing (`Content-Length`,
`chunked`, close-delimited), trailers, connection persistence, and a
connection layer over `std::net::TcpStream` — per RFC 9112 (obsoletes
RFC 7230) and RFC 9110. Out of scope: TLS (`rustls` per dependencies.md),
HTTP/2 (RFC 9113), HTTP/3 (RFC 9114), DNS, caching (RFC 9111), Fetch/CORS
(WHATWG Fetch — `gudea-webapi`).

## 2. Current status

Verified by reading the workspace (no `cargo` run; tests not executed here).
Contrary to the placeholder in architecture.md §1.2, `crates/gudea-network`
**exists today**:

| Module | Contents | State |
| --- | --- | --- |
| `http/` | message, headers, parse, serialize, framing, `HttpError` | Code + tests present |
| `connection/` | `HttpConnection` over `TcpStream` | Code + loopback tests |
| `cookies/` | RFC 6265 parsing and jar | Code + tests; simplified suffix check |

Missing for HTTP/1.1: streaming bodies, pooling, size limits, `Expect:
100-continue`. **Planned**: TLS, HTTP/2/3, DNS, cache, proxies. The
"Planned" label in architecture.md is documentation drift.

## 3. Proposed crate/module layout

One crate (ADR 0001); std-only, no `unsafe` (ADR 0004).

| Module | Responsibility | State |
| --- | --- | --- |
| `http::{message,headers,parse,serialize,framing}` | Message model, codec, body-length rules (RFC 9112 §6) | Exists |
| `connection` (+ `pool`) | Blocking I/O; keep-alive reuse | Pool: Planned |
| `dns`, `tls`, `cache` | Resolver; `rustls` wrapper; RFC 9111 cache | Planned |

Rule: `gudea-network` depends on no first-party crate; `gudea-webapi`,
`gudea-engine`, `gudea-browser` call it, never the reverse.

## 4. Core data structures

```rust
pub enum HttpVersion { Http10, Http11 }
pub enum Method { Get, Post, /* … */ Extension(String) }
pub enum BodyFraming { Empty, ContentLength(u64), Chunked, CloseDelimited }
pub enum Persistence { KeepAlive, Close }
pub struct Headers { /* insertion-ordered multi-map, case-insensitive */ }
pub struct Request  { method, target, version, headers, body: Vec<u8>, trailers: Headers }
pub struct Response { version, status: u16, reason, headers, body: Vec<u8>, trailers: Headers }
pub enum HttpError { Incomplete, ObsFoldRejected, AmbiguousFraming, /* … */ }
pub struct HttpConnection { stream: TcpStream }
```

Framing and persistence are derived via `body_framing()` / `persistence()`.

## 5. Key algorithms

- **Parse** — linear pass: start line, header lines (obs-fold and
  whitespace-before-colon rejected), body per framing. O(n).
- **Framing** (RFC 9112 §6) — `Content-Length` + `Transfer-Encoding` together
  → `AmbiguousFraming` (smuggling defense); duplicate lengths must agree;
  only `chunked` accepted. O(h).
- **Chunked decode** — linear; extensions ignored; trailers parsed. O(n).
- **`message_completeness`** — head/body lengths → `Complete(n)`,
  `Incomplete`, `NeedsEof`; the connection loop grows a buffer until complete
  (O(k·n) rescans — revisit for streaming bodies).
- **Persistence** — HTTP/1.1 keep-alive, HTTP/1.0 close, per `Connection`
  tokens (RFC 9112 §9.3). O(h). Serialization round-trips: `parse(write(m)) == m`.

## 6. Interfaces to neighboring subsystems

Callers: `gudea-webapi` (Fetch/XHR: `Request` → `Response`, cookie
attach/extract), `gudea-engine` loader (HTML/CSS/JS bytes), `gudea-browser`.
Consulted: `gudea-storage` (cookie persistence, Planned), `gudea-security`
(certificate policy once TLS lands, Planned), `gudea-privacy` (request policy
hook, Planned). Calls out: `std::net` today; audited `rustls` for TLS — never
hand-rolled. `HttpOnly`/`SameSite` enforcement stays in policy layers.

## 7. Testing strategy

- **Unit tests** (present): parsing/typed errors, serialization round-trips,
  blocking I/O against a loopback `TcpListener`; no external network.
- **Property tests** (Planned): round-trip identity, chunked encode/decode
  identity, framing totality over generated headers.
- **Spec conformance** (Planned): table-driven RFC 9112 vectors — obs-fold,
  smuggling shapes, 1xx/204/304 no-body rules.
- **Fuzzing** (Planned): parsers must never panic on arbitrary bytes.

## 8. Risks and open questions

- **Smuggling** — framing must stay strict under future proxies (CONNECT,
  absolute-form).
- **Buffering** — whole-message bodies block large downloads; streaming body
  API needed before the downloads feature.
- **Concurrency** — thread-per-connection vs first-party executor
  (dependencies.md Option A/B); ADR before pooling, mandatory before HTTP/2.
- **Limits** — max header block, max body, idle timeouts need defaults.
- **Undesigned** — `Expect: 100-continue`, `Host` validation, certificate
  policy ownership split.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | Message model, codec, framing, blocking connection — code and tests exist in-tree |
| M2 | Streaming bodies, size/time limits, `Host` validation |
| M3 | Keep-alive pool, per-origin reuse |
| M4 | TLS via `rustls`; `https://` fetches |
| M5 | Redirects and Fetch integration via `gudea-webapi` |

Status: Design complete
