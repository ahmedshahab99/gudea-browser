# Blueprint b42 — Networking: HTTP/3 and QUIC

Client-side HTTP/3 for `gudea-network`. Spec basis: RFC 9000 (QUIC transport),
RFC 9001 (QUIC-TLS), RFC 9002 (loss detection/congestion control), RFC 9114
(HTTP/3), RFC 9204 (QPACK), RFC 9110 (HTTP semantics), RFC 8446 (TLS 1.3),
RFC 7301 (ALPN, "h3"), RFC 7838 (Alt-Svc), RFC 9460 (SVCB/HTTPS records).

## 1. Purpose and scope

Multiplex fetches over UDP without head-of-line blocking: QUIC v1 transport,
packet protection and TLS 1.3 handshake (RFC 9001), streams and flow control,
loss recovery (RFC 9002), the HTTP/3 mapping and QPACK, server discovery via
Alt-Svc/HTTPS records, and mandatory fallback to h2 (b41) / h1.1 (b40).
Client-only. Out of scope: 0-RTT (replay risk), connection migration, QUIC v2
(RFC 9369), WebTransport and HTTP Datagrams (RFC 9297), server push, server
role.

## 2. Current status

**This subsystem is Planned.** Verified in the workspace: `gudea-network`
contains `http` (HTTP/1.1 messaging), `cookies` (RFC 6265), and `connection`
(blocking TCP `HttpConnection`) — all *Implemented and tested* — and its crate
docs list "HTTP/3 (QUIC)" under *Planned*. No QUIC, UDP, or HTTP/3 code exists
in `crates/`. This document is a design artifact only.

## 3. Proposed crate/module layout

No new crate: `documentation/architecture.md` assigns HTTP/3 to
`gudea-network`; engine crates never depend on application crates.

| Module | Responsibility |
| --- | --- |
| `quic::wire` | RFC 9000 §16 varints; §17 long/short headers, version negotiation, Retry |
| `quic::frames` | RFC 9000 §19 frame codecs (ACK ranges, STREAM, CRYPTO, flow control, connection control) |
| `quic::crypto` | RFC 9001 HKDF key schedule, header protection, AEAD seal/open |
| `quic::tls` | TLS 1.3 handshake integration via `rustls`'s QUIC API (`dependencies.md` forbids hand-rolled TLS) |
| `quic::streams` | Stream state machines, connection/stream flow control (RFC 9000 §3–4) |
| `quic::loss` | RFC 9002 loss detection, RTT, congestion control |
| `quic::connection` | Driver: `std::net::UdpSocket` I/O, timers, packet-number spaces |
| `http3::qpack` | RFC 9204 encoder/decoder, dynamic table, blocked streams |
| `http3::wire` | HTTP/3 stream types; SETTINGS/DATA/HEADERS frames |
| `http3::request` | Map `http::{Request, Response}` onto bidirectional QUIC streams |
| `http3::error` | QUIC transport error codes (RFC 9000 §20) and HTTP/3 codes |

Crypto uses only approved crates (`sha2`, `aes-gcm`, `chacha20poly1305`,
`hkdf`, `x25519-dalek`, `ring`); a third-party QUIC stack is not on the
approved list, so the transport itself is first-party.

## 4. Core data structures

```rust
struct ConnectionId(Vec<u8>);            // 1..=20 bytes (RFC 9000 §5.1)
enum PacketNumberSpace { Initial, Handshake, Application }
struct QuicConnection {
    local_cid: ConnectionId, remote_cid: ConnectionId,
    spaces: [PacketNumberSpace; 3],       // per-space keys, largest_acked
    streams: BTreeMap<StreamId, Stream>, flow: FlowControl,
    loss: LossRecovery, tls: TlsState, timers: TimerSet,
}
enum Frame { Padding, Ping, Ack(AckFrame), ResetStream(..), StopSending(..),
    Crypto(..), NewToken(..), Stream(StreamFrame), MaxData(..),
    MaxStreamData(..), MaxStreams(..), ConnectionClose(..) }
struct Stream { id: StreamId, state: StreamState, send: SendBuffer,
    recv: RecvBuffer, offsets: OffsetWindow }
```

`http::{Request, Response}` is reused unchanged as the RFC 9110 semantic
model; `http3::request` is a third wire backend alongside h1.1 and h2. The
planned `ConnectionPool` (shared with b41) chooses h3/h2/h1.1 and owns the
fallback decision.

## 5. Key algorithms

- **Packet protection (RFC 9001):** initial secrets from destination CID via
  HKDF; per-packet header protection + AEAD seal/open — O(packet size); never
  hand-rolled primitives.
- **Varints / packet numbers (RFC 9000 §16, §A.3):** O(1) decode/encode.
- **ACK handling:** range codec O(ranges); sent-packet map keyed by packet
  number, O(log n) per event; cumulative bookkeeping.
- **Loss recovery (RFC 9002):** time threshold plus packet threshold 3,
  smoothed RTT; timer-driven, targeted at RFC 9002 Appendix A pseudocode.
- **Congestion control:** RFC 9002 §B NewReno-style slow start / avoidance /
  recovery; O(1) per ack or loss event.
- **Flow control:** O(1) amortized per frame; MAX_DATA/MAX_STREAM_DATA credit
  replenishment; buffers reclaimed on stream completion.
- **QPACK:** encode/decode O(header bytes); dynamic-table eviction and
  blocked-stream caps bound memory; decoder must tolerate bounded blocking.
- **Driver:** one loop per connection (recv, timers, loss check, send) over
  `UdpSocket`; O(log n) timer/sent-packet updates via `BTreeMap`.

## 6. Interfaces to neighboring subsystems

- **Callers:** `gudea-webapi` (WHATWG Fetch Standard) via the shared
  request/response API; `gudea-privacy` policy hooks at the network boundary
  (architecture.md).
- **Called by us:** `rustls` (QUIC TLS API) and approved crypto crates;
  `std::net::UdpSocket`; name resolution via `ToSocketAddrs` until the custom
  resolver lands (then HTTPS/SVCB lookups, RFC 9460).
- **Data out:** response bytes flow unchanged to `gudea-html`'s tokenizer —
  HTTP/3 is invisible above the message layer, like h1.1 and h2.
- **Coordination:** the connection pool negotiates "h3" via ALPN and honors
  Alt-Svc; UDP blockage or handshake failure falls back to h2/h1.1.

## 7. Testing strategy

- **Unit:** frame/header round-trips (`parse(serialize(x)) == x`), varint and
  packet-number edge cases (RFC 9000 §16/§A.3), QPACK decode of RFC 9204
  examples, flow-credit invariant checks (offsets monotone, caps enforced).
- **Property:** codec round-trips; seal→open identity; loss state machine
  never exceeds `bytes_in_flight` accounting or emits inconsistent numbers.
- **Loopback integration:** in-process minimal QUIC/HTTP-3 server on
  `127.0.0.1:0`, mirroring `connection::tests` — no external network.
- **Conformance (Planned):** RFC 9002 Appendix A as recovery reference;
  interop against independent implementations via the QUIC Interop Runner;
  parser fuzzing. Raw pass/fail matrices only — no percentages claimed before
  measurement.

## 8. Risks and open questions

| Item | Notes |
| --- | --- |
| RFC 9001 coupling | TLS and transport interleave (CRYPTO streams, key updates); `rustls` QUIC API pinning is an integration risk |
| Async model | `dependencies.md` leaves "std threads + executor" vs third-party runtime open; QUIC timers need ms resolution |
| UDP reality | Path MTU discovery (RFC 9000 §14), socket buffers, NAT/UDP blocking — the h2/h1.1 fallback must be exercised |
| Memory bounds | Hard caps on per-stream buffers and QPACK blocked streams; downloads stream, never fully buffer |
| Side channels | Constant-time behavior only from audited primitives; first-party code does no raw key math |
| Deferred features | 0-RTT replay semantics and migration/path validation need their own design before any code |

## 9. Milestones

1. **M1 — Codecs:** `quic::wire` + `quic::frames` round-trip tests green.
2. **M2 — Crypto:** RFC 9001 key schedule, header protection, AEAD open/seal
   round-trips.
3. **M3 — Handshake:** `rustls` QUIC API deriving 1-RTT keys against a
   loopback reference server.
4. **M4 — Connection:** driver + streams + flow control; loopback
   request/response.
5. **M5 — Recovery:** RFC 9002 loss/congestion control; deterministic
   simulated-network tests.
6. **M6 — HTTP/3:** QPACK + `http::{Request, Response}` mapping; loopback
   end-to-end fetch.
7. **M7 — Integration:** Alt-Svc/ALPN selection, h2/h1.1 fallback, interop
   runs, docs updated.

Status: Planned
