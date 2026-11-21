# b48 — Networking: WebSockets

## 1. Purpose and scope

WebSocket client support in `gudea-network`: the HTTP/1.1 opening handshake
(RFC 6455 §4), the framed data protocol (RFC 6455 §5), close and ping/pong
semantics (RFC 6455 §5.5, §7), and the transport contract that `gudea-webapi`
binds to the WHATWG HTML `WebSocket` API. GUDEA is a *client* only; we never
accept inbound connections. Out of scope for v1: RFC 7692
`permessage-deflate`, WebSocket over HTTP/2 or HTTP/3, and server behavior.

## 2. Current status

**Planned** — nothing of it exists. Verified by reading
`crates/gudea-network/src/lib.rs`: the crate has `http` (HTTP/1.1 messaging
and framing), `cookies` (RFC 6265), and `connection` (blocking `HttpConnection`
over `std::net::TcpStream`, loopback-tested). WebSocket appears only as a
bullet under "Planned (not implemented)". No `ws` module, no handshake code,
no frame codec. `wss://` additionally depends on TLS (b43, itself Planned).

## 3. Proposed crate/module layout

Inside the existing engine crate (dependency rules, `documentation/architecture.md`
§1.3 — the JS-facing API lives in `gudea-webapi`, which may depend on
`gudea-network`, never the reverse):

| Module | Responsibility |
| --- | --- |
| `ws/mod.rs` | Public surface: `WsClient`, `WsMessage`, `WsError` |
| `ws/handshake.rs` | Client handshake, response validation, `Sec-WebSocket-Accept`, subprotocol selection |
| `ws/frame.rs` | Frame header parse/serialize (RFC 6455 §5.2), masking (§5.3) |
| `ws/codec.rs` | Incremental read/write state machine, fragment reassembly (§5.4), streaming UTF-8 validation |
| `ws/limits.rs` | Caps: max message/frame size, read deadlines |
| `ws/tests.rs` | Unit + loopback integration tests (mirroring `connection/tests.rs`) |

## 4. Core data structures (sketches)

```rust
pub enum Opcode { Continuation, Text, Binary, Close, Ping, Pong }

pub struct FrameHeader {
    pub fin: bool,
    pub rsv1_3: u8,        // 0 unless an extension is negotiated
    pub opcode: Opcode,
    pub masked: bool,      // client→server must be true (§5.1)
    pub payload_len: u64,  // 7-bit / +16 / +64 extended forms
    pub mask_key: Option<[u8; 4]>,
}

pub enum WsMessage { Text(String), Binary(Vec<u8>) }
pub struct CloseFrame { pub code: u16, pub reason: Vec<u8> }  // §7.4 codes
pub enum WsState { Connecting, Open, Closing, Closed }

pub struct WsClient {
    stream: Box<dyn ByteStream>,  // TcpStream now; TLS stream per b43
    state: WsState,
    read_buf: Vec<u8>,            // partial-frame accumulator
    limits: Limits,
}
```

`ByteStream` is a small `Read + Write + set_timeout` trait so one codec runs
over plain TCP and later the b43 TLS wrapper. Handshake messages reuse
`gudea_network::http` header types instead of a second header parser.

## 5. Key algorithms

1. **Opening handshake (§4.1–§4.2).** Generate a 16-byte nonce, base64 into
   `Sec-WebSocket-Key`; send `GET` with `Upgrade: websocket`,
   `Connection: Upgrade`, `Sec-WebSocket-Version: 13`. Validate the `101` and
   check `Sec-WebSocket-Accept = base64(SHA-1(key + RFC6455-GUID))`. Known
   vector (RFC 6455 §1.3): key `dGhlIHNhbXBsZSBub25jZQ==` yields accept
   `s3pPLMBiTxaQ9kYGzzhZRbK+xOo=`. O(1), one round trip. Cookies attach from
   the jar; `Set-Cookie` on the 101 is stored (b45).
2. **Frame codec (§5.2–§5.3).** Header parse O(1); masking is an in-place
   4-byte-key XOR, O(n), zero extra allocations. Reject non-minimal lengths,
   RSV bits without a negotiated extension, fragmented or >125-byte control
   frames, unmasked client frames.
3. **Fragment reassembly (§5.4).** Buffer continuation frames until `fin`;
   control frames may interleave and dispatch immediately. Streaming UTF-8
   validation *across* fragment boundaries for `Text` (§8.1) — never build an
   unvalidated `String`. O(n) total; `limits` bounds memory (message bombs).
4. **Close handshake (§7).** `Open → Closing → Closed`: send `Close` with a
   status code, echo the peer's, close the stream; a read deadline hard-closes
   if the peer never answers.
5. **Ping/pong (§5.5.2–§5.5.3).** Auto-answer pings; optional keepalive pings
   with an idle deadline. O(1) per control frame.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-webapi` | WHATWG `WebSocket` constructor, `send()`, `close()`, `bufferedAmount`, `open`/`message`/`error`/`close` events; `binaryType` bridges to typed arrays (b17) |
| calls | `gudea-network::http` | header types, handshake serialization |
| calls | `gudea-network::connection` | `ByteStream` transport (TCP today; TLS per b43) |
| calls | `gudea-network::cookies` | cookie attach, `Set-Cookie` on response (b45) |
| policy | `gudea-privacy`, `gudea-security` | Privacy Shield screening, `wss://` trust decisions |

`ws` stays inside `gudea-network` (engine layer) and knows nothing of JS or
the DOM.

## 7. Testing strategy

- **Unit:** codec round-trips; the RFC 6455 §1.3 handshake vector; masking
  XOR; extended lengths; a malformed-frame rejection table.
- **Property:** `parse(serialize(frame)) == frame` over arbitrary frames —
  deterministic seeded generation keeps ADR 0004's std-only policy unless an
  approved dev-dependency is granted.
- **Loopback integration:** `std::net::TcpListener` echo peer as in
  `connection/tests.rs` — handshake, fragmented text, interleaved ping, close
  codes. Deterministic, no external network.
- **Conformance:** the Autobahn Testsuite (cases 1.x–7.x) via a loopback
  harness; UTF-8 code points split across fragments. Recorded in
  `gudea-tests`.
- **Adversarial:** oversize lengths, deep fragmentation, control floods,
  TCP close mid-frame.

## 8. Risks and open questions

- **SHA-1 + base64** are mandated by RFC 6455 but absent from `std`:
  small first-party implementations (RFC-vector-tested, no `unsafe`) vs. an
  approved crate per `dependencies.md`. Open.
- **I/O model:** `connection` is blocking; a live socket must pump events into
  the JS event loop. Executor choice is undecided (`architecture.md` §5); v1
  targets blocking I/O with a reader thread.
- **`wss://` is blocked on TLS (b43)**; `ws://` can ship first.
- **RFC 7692 deferred:** deflate context memory and compression bombs are a
  DoS surface.
- **Proxy CONNECT (b40/b47), handshake 401s, and redirects:** handshake should
  follow fetch policy; needs an ADR.
- **Backpressure:** `bufferedAmount` and send-queue caps for slow peers.

## 9. Milestones to a first working version

1. **M1 — Frame codec:** `ws/frame.rs`, `ws/limits.rs`; round-trip and
   malformed-input tests.
2. **M2 — Handshake:** `ws/handshake.rs` with the §1.3 vector; loopback 101
   upgrade over `TcpStream`.
3. **M3 — Session:** fragmentation, control frames, close handshake,
   ping/pong in `ws/codec.rs`.
4. **M4 — Robustness:** streaming UTF-8 validation, limits, deadlines,
   adversarial tests; Autobahn harness subset.
5. **M5 — Bindings:** `WsClient` behind `gudea-webapi`'s WHATWG `WebSocket`
   with cookie and Privacy Shield hooks.
6. **M6 — Secure transport:** `wss://` via the b43 TLS stream.

Status: Planned
