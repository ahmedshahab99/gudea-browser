//! # gudea-network
//!
//! GUDEA's networking subsystem: HTTP/1.1 messaging, RFC 6265 cookies, and a
//! small connection layer over [`std::net::TcpStream`]. Everything in this
//! crate is first-party Rust using **`std` only** — no third-party
//! dependencies and no `unsafe` code (workspace policy).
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
//!   creation-time expiry where `Max-Age` beats `Expires`, and `__Host-` /
//!   `__Secure-` name prefix rules (RFC 6265bis §5.6).
//! * Connection layer over `std::net::TcpStream` with connect timeout and
//!   `set_read_timeout`-based read timeouts, tested deterministically
//!   against a `std::net::TcpListener` on `127.0.0.1:0` (loopback only, no
//!   external network).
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
//! ### Planned (not implemented — never faked)
//!
//! * **TLS** (e.g. `rustls`, per `documentation/dependencies.md`; never
//!   hand-rolled).
//! * **HTTP/2**, **HTTP/3 (QUIC)**.
//! * **DNS resolution** (custom resolver; today name resolution uses the
//!   operating system via `std::net::ToSocketAddrs`).
//! * **HTTP cache**, **proxy support** (CONNECT tunnels, `Proxy-*`).
//! * **WebSocket**.
//! * **Fetch/CORS semantics** (belongs to `gudea-webapi`/policy layers).
//! * Cookie jar persistence to disk, `SameSite` *enforcement* (the attribute
//!   is parsed and stored; enforcement is a browser-policy concern), and
//!   `HttpOnly` enforcement against script access (a `gudea-webapi` concern).
//!
//! See the module docs for per-module coverage sections.

pub mod connection;
pub mod cookies;
pub mod http;
