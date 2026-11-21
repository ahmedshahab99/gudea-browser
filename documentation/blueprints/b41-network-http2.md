# Blueprint b41 — Networking: HTTP/2

Client-side HTTP/2 ("h2") for `gudea-network`. Spec basis: RFC 9113 (HTTP/2),
RFC 7541 (HPACK), RFC 7301 (ALPN), RFC 8740 (TLS 1.3 with HTTP/2), RFC 9110
(HTTP semantics), RFC 9218 (Extensible Priorities).

## 1. Purpose and scope

Multiplex many requests over one TLS connection: connection preface and
SETTINGS handshake, frame layer, HPACK compression, stream multiplexing, flow
control (RFC 9113 §5.2), GOAWAY/PING/RST_STREAM, and ALPN negotiation ("h2").
Client-only — we never accept inbound h2. Out of scope: HTTP/3, WebSockets over
h2 (RFC 8441), and Alt-Svc/coalescing (RFC 7838; open question below).

## 2. Current status

**This subsystem is Planned.** `gudea-network` today has HTTP/1.1 messaging
(parse/serialize/framing), RFC 6265 cookies, and a blocking `HttpConnection`
over `std::net::TcpStream` — all *Implemented and tested*. No HTTP/2 code
exists: `http/mod.rs`, `connection/mod.rs`, and `documentation/status.md` all
list HTTP/2 as **Planned**. TLS is also Planned (`dependencies.md` mandates
`rustls`, never hand-rolled), so early h2 testing is loopback cleartext with
prior knowledge.

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md), a module tree inside the
existing `gudea-network` crate (no new crate):

| Module | Responsibility |
| --- | --- |
| `http2::frames` | 9-byte frame header; DATA, HEADERS, SETTINGS, WINDOW_UPDATE, PING, GOAWAY, RST_STREAM, PUSH_PROMISE, CONTINUATION, PRIORITY codecs |
| `http2::hpack` | RFC 7541 encoder/decoder: static/dynamic tables, Huffman (Appendix B) |
| `http2::settings` | Local/peer settings, validation, ACK bookkeeping |
| `http2::streams` | Per-stream state machine, `StreamId` allocation |
| `http2::flow` | Connection- and stream-level windows |
| `http2::connection` | `H2Connection`: preface, frame demux, scheduler, GOAWAY |
| `http2::error` | `H2Error` + wire error codes (RFC 9113 §7) |

Dependency rules hold: std-only first-party code, zero `unsafe`; `http2` may
use sibling modules (`http`, `cookies`) and std, never application crates.

## 4. Core data structures

```rust
struct FrameHeader { len: u32 /*24-bit*/, ty: FrameType, flags: u8, stream_id: StreamId }
enum Frame { Data(..), Headers(..), Settings(..), WindowUpdate(..), Ping(..),
             GoAway(..), RstStream(..), Continuation(..), Priority(..), PushPromise(..) }
struct StreamId(u32);            // 31-bit; client-initiated odd
enum StreamState { Idle, Open, HalfClosedLocal, HalfClosedRemote, Closed, Reserved }
struct H2Stream { state: StreamState, send_window: i64, recv_window: i64,
                  headers_buf: Vec<u8>, // HEADERS + CONTINUATION accumulation
                  request: Option<Request>, response_sink: Option<ResponseSink> }
struct HpackDecoder { dynamic: DynamicTable } // capped size, eviction queue
struct H2Connection { streams: BTreeMap<StreamId, H2Stream>,
                      conn_send_window: i64, conn_recv_window: i64,
                      local_settings: Settings, peer_settings: Settings,
                      hpack_enc: HpackEncoder, hpack_dec: HpackDecoder,
                      next_stream: u32, state: ConnState }
```

`Request`/`Response` reuse `http::message`; h2 maps them to `:method`,
`:scheme`, `:authority`, `:path` pseudo-headers (RFC 9113 §8.3).

## 5. Key algorithms

- **Frame decode:** O(1) header + O(len) payload; enforce peer
  `SETTINGS_MAX_FRAME_SIZE` (default 2^14, ceiling 2^24−1) before buffering.
- **HPACK decode:** O(total header bytes); table eviction O(entries evicted);
  Huffman is a table walk, O(output). Caps: `MAX_HEADER_LIST_SIZE`, default
  4096-octet dynamic table (RFC 7541 §4.2), CONTINUATION-count limit.
- **State machine:** O(1) transitions per frame; illegal frame/state pairs →
  `PROTOCOL_ERROR` (RFC 9113 §5.1). HPACK desync is fatal to the connection.
- **Flow control:** `i64` windows clamped to 2^31−1; sends gated per stream
  *and* per connection (RFC 9113 §5.2); WINDOW_UPDATE on consumption. O(1).
- **Scheduler:** weighted round-robin over data-ready streams, O(active
  streams) per pass. RFC 7540 priorities are deprecated; RFC 9218 urgency
  signals are the end state.

## 6. Interfaces to neighboring subsystems

- **Callers:** future `gudea-webapi` (Fetch) via the request/response API;
  `gudea-privacy` hooks request policy at the network boundary
  (architecture.md §2.2).
- **Called by us:** `http` (message model), `cookies` (header injection), the
  future `rustls` wrapper for ALPN.
- **Data out:** decoded response bytes go unchanged to `gudea-html`'s
  tokenizer — HTTP/2 is invisible above the message layer.

## 7. Testing strategy

- **Unit:** frame codec round-trips (arbitrary flags/lengths), HPACK vectors
  from RFC 7541 examples, state-transition table, flow-accounting overflow and
  underflow rejection.
- **Property:** `decode(encode(f)) == f` for frames and header blocks; random
  interleavings preserve per-stream ordering and never exceed flow caps.
- **Conformance:** `h2spec` suite against a loopback server on the connection
  layer; publish the raw pass/fail matrix — no percentages claimed before
  measurement.
- **Integration:** loopback `TcpListener` pairs (as `connection::tests` today):
  prior-knowledge handshake, multiplexed loads, GOAWAY drain.

## 8. Risks and open questions

| Item | Notes |
| --- | --- |
| TLS prerequisite | ALPN needs `rustls`; h2 ships loopback-first |
| Async model | `dependencies.md` defers "std threads + executor" vs `tokio` until h2 multiplexing lands; this blueprint forces that ADR |
| Rapid Reset (CVE-2023-44487) class | Cap concurrent streams, rate-limit RST_STREAM, GOAWAY on abuse |
| Memory bounds | Cap buffered header bytes and stream count per connection |
| Alt-Svc / coalescing | Needed for real-world perf; deferred, tracked here |

## 9. Milestones

1. **M1 — Frames:** `frames` + `error` codecs; round-trip tests green.
2. **M2 — HPACK:** decoder first (RFC 7541 examples), then encoder.
3. **M3 — Connection:** preface, SETTINGS, PING/GOAWAY; single-stream
   request/response over loopback.
4. **M4 — Multiplexing:** state machine, flow control, scheduler.
5. **M5 — Conformance:** `h2spec` matrix recorded; hardening limits; wire into
   `connection` with HTTP/1.1 fallback.

Status: Planned
