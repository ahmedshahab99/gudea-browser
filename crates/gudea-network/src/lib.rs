//! # gudea-network
//!
//! GUDEA's networking subsystem: HTTP/1.1 messaging, RFC 6265 cookies, a
//! connection layer over [`std::net::TcpStream`], and navigational fetching.
//! All GUDEA code here is first-party Rust with **no `unsafe`** (workspace
//! policy). TLS is **not** hand-rolled: [`fetch`] uses the audited `rustls`
//! crate with the `webpki-roots` CA bundle.
//!
//! ## Modules
//!
//! * [`http`] — HTTP/1.1 request/response model, wire-format parsing and
//!   serialization, body framing (`Content-Length`, `Transfer-Encoding:
//!   chunked`, connection-close), trailers, and connection-persistence
//!   metadata. **Status: Implemented and tested.**
//! * [`cookies`] — RFC 6265 `Set-Cookie` parsing, cookie storage (persistent
//!   vs session, expiry eviction, per-host structure), and cookie-string
//!   generation with domain/path matching and RFC 6265 §5.4 ordering.
//!   **Status: Implemented and tested** (with the documented simplifications
//!   below).
//! * [`connection`] — `HttpConnection` over [`std::net::TcpStream`]: connect
//!   with timeout, `send_request`, `read_response` with read timeouts,
//!   exercised against a loopback `TcpListener` in tests. **Status:
//!   Implemented and tested.**
//! * [`cache`] — RFC 9111 private-cache subset: `Cache-Control` directives,
//!   `Age`/`Expires` freshness with injected time, ETag/`Last-Modified`
//!   conditional requests and 304 revalidation. **Status: Implemented and
//!   tested.**
//! * [`https_first`] — HTTPS-first mode (Disabled/Optional/Always) and a
//!   pure upgrade/fallback decision table with a loopback exemption.
//!   **Status: Implemented and tested** (decision logic only).
//! * [`hsts`] — RFC 6797 Strict Transport Security subset: header parsing,
//!   an in-memory per-host store with `max-age` expiry (injected clock),
//!   `includeSubDomains` matching and `max-age=0` deletion, wired into
//!   [`fetch::FetchSession`] (HSTS upgrades win over HTTPS-first Disabled).
//!   **Status: Implemented and tested** (no preload list; `preload` is
//!   parsed as data only).
//! * [`fetch`] — `fetch_url`: URL parsing/normalization, GET with
//!   `Host`/`User-Agent`/`Connection`, followed relative redirects (limit 10),
//!   HTTP over TCP and HTTPS via rustls + webpki-roots, reusing the HTTP
//!   response parser. **Status: Implemented and tested** (loopback tests;
//!   live-internet test `#[ignore]`d).
//! * [`h2`] — HTTP/2 subset: strict 9-byte frame codec, client preface and
//!   SETTINGS negotiation (capped limits, ACKs, flow-control bookkeeping),
//!   a static-table/literal HPACK subset, a single-stream GET connection
//!   state machine, and a multiplexer with per-stream state, flow control and
//!   error isolation over an injected `Read + Write`, plus a fetch-facing
//!   `H2FetchSession` and an opt-in HTTP/2 transport factory on
//!   [`fetch::FetchSession`] (default remains HTTP/1.1). **Status: Partially
//!   implemented (documented subset)** — see [`h2`] for explicit non-goals
//!   (no Huffman, no dynamic HPACK table, no push, no priority tree, no
//!   ALPN automation, h2c upgrade or HTTP/3).
//! * [`websocket`] — RFC 6455 client subset: first-party Base64/SHA-1, the
//!   GET upgrade handshake and response validation, strict masked frame
//!   codec with configurable caps, fragmentation reassembly, automatic pongs
//!   and a close handshake over an injected `Read + Write`. **Status:
//!   Partially implemented (documented subset)** — see [`websocket`] for
//!   explicit non-goals (no TLS wrapper, no compression extensions, no server
//!   role; callers supply their own CSPRNG-backed key/mask sources).
//! * [`dns`] — first-party resolver *facade*: a hosts-file parser, a TTL cache
//!   with injected `SystemTime` and deterministic LRU eviction, and a resolver
//!   combining hosts → cache → `ToSocketAddrs` with typed errors, timeout
//!   metadata as data and a CNAME chain from a supplied table. **Status:
//!   Implemented and tested** for the facade (no DNS wire protocol — see the
//!   module for explicit non-goals).
//! * [`quic`] — QUIC (RFC 9000) **packet and frame data layer** plus minimal
//!   HTTP/3 request framing over an injected transport: long/short header
//!   codecs, truncated packet numbers, the `STREAM`/flow-control/`PADDING`/
//!   `PING`/`CONNECTION_CLOSE`/connection-ID frames, out-of-order
//!   `StreamAssembler` reassembly with caps, a synchronous `QuicTransport`
//!   seam with an in-memory loopback fake, and a deliberately
//!   non-interoperable QPACK-literal HTTP/3 client. **Status: Phase 1 data
//!   layer implemented and tested** — no UDP sockets, no TLS/ALPN, no
//!   cryptography and no congestion control (see [`quic`] for the exact
//!   non-claims; real transport is Phase 2).
//!
//! ## Coverage
//!
//! Status labels follow `documentation/status.md`
//! (*Implemented and tested* / *Implemented but not fully tested* /
//! *Partially implemented* / *Planned* / *Blocked*).
//!
//! ### Implemented and tested
//!
//! * HTTP/1.1 request and response messages: method, request target, status
//!   code and reason phrase, version, headers (case-insensitive names,
//!   ordered multi-value semantics), body as `Vec<u8>`, trailers.
//! * Real wire-format parsing: start lines, header field lines, rejection of
//!   obsolete line folding (`obs-fold`) and whitespace before the colon,
//!   `Content-Length` framing (validated digits, duplicate values must
//!   agree), `Transfer-Encoding: chunked` decoding (chunk extensions
//!   accepted and ignored, trailer section parsed), connection-close framing
//!   for responses, no-body statuses (1xx/204/304).
//! * Typed parse errors: [`http::HttpError`].
//! * Serialization back to bytes with framing normalization; round-trip
//!   property `parse(serialize(msg)) == msg` covered by tests.
//! * Keep-alive/connection semantics as metadata:
//!   [`http::connection_persistence`] (HTTP/1.1 default keep-alive,
//!   HTTP/1.0 default close).
//! * RFC 6265 cookies: `Set-Cookie` parsing (Domain/Path/Expires/Max-Age/
//!   Secure/HttpOnly/SameSite with per-attribute error handling per RFC 6265
//!   §5.2), storage model (§5.3: domain and path defaulting, public-suffix
//!   check, persistent vs session, expiry, name+domain+path replacement),
//!   request cookie-string generation (§5.4: domain-match §5.1.3, path-match
//!   §5.1.4, longer-path-first then earlier-creation-time ordering),
//!   creation-time expiry where `Max-Age` beats `Expires`, `__Host-` /
//!   `__Secure-` name prefix rules (RFC 6265bis §5.6), `SameSite`
//!   enforcement (Strict/Lax/None subset; absent or invalid values behave
//!   as Lax; `SameSite=None` requires `Secure`), and contextful retrieval
//!   via `cookie_header_in_context`.
//! * Connection layer over `std::net::TcpStream` with connect timeout and
//!   `set_read_timeout`-based read timeouts, tested deterministically
//!   against a `std::net::TcpListener` on `127.0.0.1:0` (loopback only, no
//!   external network).
//! * RFC 9111 cache subset: eight `Cache-Control` directives (including the
//!   shared-cache ones as data), `Age`, `Expires`/`Date`, current-age and
//!   freshness calculation with an injected clock and an explicit opt-in
//!   heuristic policy, ETag/`Last-Modified` conditional headers, 304 header
//!   merging, an in-memory keyed store with `Vary` variants (`*` is never
//!   reused), and optional versioned, corruption-tolerant cache persistence
//!   with in-memory and file-backed stores. No freshness is guessed unless a
//!   caller opts in, and no code path reads the wall clock.
//! * HTTPS-first decisions for all three modes, including the localhost
//!   exemption and "fall back to HTTP only on CONNECT failure" for Optional
//!   mode. The function is pure; it performs no network I/O.
//! * Navigation fetching: strict URL parsing (including userinfo/IPv6 and
//!   CRLF rejection), origin-form request targets, required request headers,
//!   absolute/scheme-relative/relative redirect resolution with dot-segment
//!   normalization and a fixed limit, rustls client configuration backed by
//!   the Mozilla root bundle, DNS/IP server-name validation, and real GET
//!   fetches against a loopback server. No test reads the clock or needs the
//!   internet.
//! * Privacy Shield enforcement in [`fetch::FetchSession`]: an optional
//!   `gudea_privacy::RuleSet` classifies the initial URL, HTTPS-first upgrade,
//!   fallback and every redirect target *before* any cache lookup, transport
//!   call or socket. Blocks return the typed [`fetch::FetchError::Blocked`]
//!   with the matched rule and URL; [`fetch::FetchSession::check_privacy`]
//!   and [`fetch::FetchSession::privacy_decisions`] expose verdicts as data.
//!   Deterministic injected-transport tests prove no socket is touched.
//! * Resolver facade ([`dns`]): hosts-file strings with IPv4/IPv6, comments,
//!   aliases, case-insensitive lookups and canonical names; positive/negative
//!   TTL entries with an injected clock; capacity-bounded LRU eviction that is
//!   deterministic even with a pinned clock; hosts → cache → injected system
//!   lookup precedence with typed errors. No test reads the OS hosts file,
//!   the wall clock or the network. [`fetch::FetchSession`] accepts an optional
//!   resolver hook; the default path is unchanged.
//!
//! ### Documented simplifications (honest scope)
//!
//! * **Public suffix check** (`cookies`): a *simplified* built-in test — a
//!   single-label domain (`com`, `net`, …) or one of a small built-in list of
//!   two-label suffixes (`co.uk`, `com.au`, …) is treated as a public
//!   suffix. The full Public Suffix List is **Planned**.
//! * **Cookie dates** (`cookies`): the RFC 6265 §5.1.1 date parser accepts
//!   the standard cookie-date shapes (`Wdy, DD Mon YYYY HH:MM:SS GMT` and
//!   close variants: optional comma/dashes, optional seconds, 2-digit
//!   years). Unparseable `Expires` values are ignored per §5.2.2.
//! * Chunk extensions are accepted and ignored; transfer codings other than
//!   `chunked` (e.g. `gzip`) are rejected with a typed error.
//! * Message parsing is whole-message (byte slice); incremental framing
//!   readiness is exposed via [`http::message_completeness`] and used by
//!   [`connection`].
//!
//! ### Partially implemented (honest scope)
//!
//! * **HTTP/2** ([`h2`]): frames, preface/SETTINGS, a static-table HPACK
//!   subset, a single-stream GET exchange, multiplexed streams with flow
//!   control, and a fetch-facing GET/POST session (typed responses from
//!   HEADERS + DATA, protocol-preference decisions) are implemented and
//!   tested. Huffman coding, the HPACK dynamic table, server push, priority
//!   scheduling, TLS/ALPN automation, h2c upgrade and HTTP/3 are non-goals
//!   and are documented in the module.
//! * **WebSocket** ([`websocket`]): handshake, frame codec, masking,
//!   fragmentation, pong replies and close handshake are implemented and
//!   tested over in-memory streams. TLS wrapping (supply a rustls stream
//!   externally), `permessage-deflate`/extensions and the server role remain
//!   **Planned** and are documented in the module.
//! * **QUIC data layer** ([`quic`]): packet headers, packet numbers, frames,
//!   stream reassembly, the transport seam + loopback fake and a minimal
//!   HTTP/3 request client are implemented and tested. A real UDP transport,
//!   TLS 1.3/ALPN handshake, packet encryption, loss recovery and congestion
//!   control remain **Planned** (Phase 2) and are documented in the module.
//!
//! ### Planned (not implemented — never faked)
//!
//! * **HTTP/3 transport (QUIC over UDP with TLS 1.3)**: the Phase 1 packet/
//!   frame data layer in [`quic`] is implemented and tested, but no socket is
//!   opened, nothing is encrypted and no congestion controller exists. The
//!   data layer's HTTP/3 client is explicitly non-interoperable.
//! * **DNS wire protocols** (DNS-over-UDP/TCP, DNS-over-TLS/HTTPS, EDNS(0),
//!   DNSSEC, real CNAME lookup). The [`dns`] facade is implemented and tested:
//!   it parses hosts files, caches answers and delegates the final lookup to
//!   `std::net::ToSocketAddrs` (or an injected test double), but sends no DNS
//!   packets and reads no CNAME records from the network.
//! * **Proxy support** (CONNECT tunnels, `Proxy-*`) and the `public` cache
//!   directive. `Vary` variants, shared-cache directives as data (`s-maxage`,
//!   `private`, `no-transform`, `must-understand`), opt-in heuristic freshness
//!   and optional versioned cache persistence are implemented — see [`cache`].
//! * **WebSocket TLS/extension integration**. The RFC 6455 client subset in
//!   [`websocket`] is implemented — see the partially implemented section.
//! * CORS/policy enforcement (belongs to `gudea-webapi`/policy layers).
//!   Cache freshness/304 revalidation and cookie-jar wiring are implemented
//!   by [`fetch::FetchSession`]; HSTS state lives in [`hsts`] (no preload
//!   list, no Public Suffix List).
//! * Cookie jar persistence to disk and `HttpOnly` enforcement against
//!   script access (a `gudea-webapi` concern).
//!
//! See the module docs for per-module coverage sections.

#![forbid(unsafe_code)]

pub mod cache;
pub mod connection;
pub mod cookies;
pub mod dns;
pub mod fetch;
pub mod h2;
pub mod hsts;
pub mod http;
pub mod http3;
pub mod https_first;
pub mod quic;
pub mod websocket;

pub use http3::{
    decode_frame_header, decode_u64, decode_varint, encode_frame_header, encode_u64, encode_varint,
    is_grease_frame_type, parse_alt_svc, select_from_alt_svc, select_from_alt_svc_header,
    select_protocol, AltSvcEntry, FrameHeader, FrameType, H3Error, SelectedProtocol,
    SelectionPolicy, FRAME_TYPE_CANCEL_PUSH, FRAME_TYPE_DATA, FRAME_TYPE_DUPLICATE_PUSH,
    FRAME_TYPE_GOAWAY, FRAME_TYPE_HEADERS, FRAME_TYPE_MAX_PUSH_ID, FRAME_TYPE_PUSH_PROMISE,
    FRAME_TYPE_SETTINGS, MAX_VARINT_VALUE,
};

pub use quic::{
    decode_frame, decode_header_block, decode_http3_frames, decode_packet_number, decode_settings,
    encode_frame, encode_header_block, encode_http3_frame, encode_packet_number,
    encode_prefix_integer, encode_settings_frame, encode_truncated_packet_number,
    packet_number_len, Frame, Http3Client, Http3Response, LongHeader, LoopbackConnection,
    LoopbackQuic, PacketType, QuicConnection, QuicError, QuicTransport, ShortHeader,
    StreamAssembler, QUIC_VERSION_1,
};
