# B43 — Networking: TLS 1.3 via rustls

## 1. Purpose and scope

This blueprint specifies how GUDEA terminates TLS for `https://` fetches. It covers
the TLS 1.3 client (RFC 8446) with TLS 1.2 (RFC 5246) as an explicit policy question,
certificate and hostname verification (RFC 5280 path validation, RFC 6125 identity
rules), ALPN negotiation (RFC 7301) feeding HTTP/2 (RFC 8740) and HTTP/1.1, session
resumption, and the security information surfaced to the UI (certificate summary,
connection state).

Out of scope: HTTP semantics (B40/B41), DNS (separate `dns` module), HTTP/3 — QUIC
carries TLS 1.3 internally (RFC 9001) and will use rustls' QUIC API in a future
blueprint; Encrypted Client Hello (still an IETF draft, tracked but not planned for
the first version); and any hand-written cryptography. Per
[dependencies.md](../dependencies.md) §3 and [ADR 0004](../adr/0004-std-only-first-party.md),
TLS is one of the categories where an audited third-party crate is mandatory:
**rustls**, with platform root trust. Hand-rolling TLS is permanently rejected.

## 2. Current status

**Planned.** Verified against the workspace: `crates/gudea-network/src/` contains
`connection/` (plain `TcpStream` HTTP/1.1), `http/`, and `cookies/` only. The
connection module states explicitly that it is cleartext-only until TLS lands. No
`tls` module, no rustls dependency, and no `https://` fetch path exist. Docs
([status.md](../status.md), [security.md](../security.md), [roadmap.md](../roadmap.md))
list TLS via rustls as **Planned** in the `gudea-network` crate.

## 3. Proposed crate/module layout

TLS is a module of `gudea-network` (matching the `tls` module slot anticipated in
B40), not a new crate: it is thin policy and glue over rustls, and keeping it in the
network crate preserves the dependency-direction rules of
[architecture.md](../architecture.md) §1.3 (engine crates depend inward; no reverse
dependencies; third-party deps follow dependencies.md).

```
crates/gudea-network/
  src/
    tls/
      mod.rs        // public surface: TlsConnector, TlsStream, TlsError
      config.rs     // TlsConfig builder: versions, roots, ALPN, policy knobs
      connector.rs  // handshake driver over rustls::ClientConnection
      stream.rs     // TlsStream<S: Read + Write> adapter (Read/Write impl)
      verify.rs     // verification policy: roots, hostname, CT/revocation hooks
      session.rs    // resumption cache (PSK/session tickets), keyed per host
      error.rs      // TlsError and mapping from rustls/webpki errors
```

`Cargo.toml` additions (feature-gated `tls` until it stabilizes): `rustls`,
`rustls-platform-verifier` (or `webpki-roots` where no platform verifier exists),
with the mandatory justification comment required by dependencies.md §3.

## 4. Core data structures (sketches)

```rust
pub struct TlsConfig {          // immutable, shared via Arc
    versions: VersionPolicy,    // Tls13Only | Tls12And13
    alpn: Vec<Vec<u8>>,         // e.g. [b"h2", b"http/1.1"]
    roots: RootStore,           // Platform | WebPki | Custom(Arc<RootCertStore>)
    verification: VerificationPolicy,
    resumption: ResumptionPolicy,
    enable_early_data: bool,    // 0-RTT; default false (see Risks)
}

pub struct TlsConnector { cfg: Arc<TlsConfig>, sessions: SessionCacheHandle }

pub struct TlsStream<S: Read + Write> {
    conn: rustls::ClientConnection,
    io: S,
    // buffered plaintext/ciphertext state for the read/write pumps
}

pub struct SessionCache { /* host -> SessionStore; bounded, LRU-evicted */ }

pub enum TlsError {
    DnsNameInvalid, HandshakeFailed(String), CertificateInvalid(CertProblem),
    AlpnMismatch, Timeout, Io(io::Error), VersionUnsupported,
}

pub struct SecurityInfo {       // surfaced to UI / devtools
    protocol: TlsVersion, cipher_suite: &'static str,
    alpn: Option<Vec<u8>>, peer_certs: Vec<CertSummary>, resumed: bool,
}
```

`Connection` gains an `HttpsConnection` variant wrapping `TlsStream<TcpStream>`
behind the same request/response interface as today's `HttpConnection`.

## 5. Key algorithms

- **Handshake drive loop.** rustls owns the TLS 1.3 state machine (RFC 8446 §2,
  HelloRetryRequest, key schedule §7.1); our code pumps `conn.write_tls` /
  `conn.read_tls` over the socket and drains `process_new_packets`. Per iteration
  cost is O(record size) with records bounded at 16 KiB plaintext; the loop is
  linear in handshake + application data volume. Readiness timeouts come from the
  existing socket timeout hooks.
- **Certificate path validation.** Delegated to rustls/webpki (RFC 5280 chain
  building, validity windows, basic constraints, name constraints) plus
  `rustls-platform-verifier` for the platform root store. Our layer only maps
  failures to `TlsError::CertificateInvalid` and extracts `CertSummary` data.
- **Hostname verification.** RFC 6125 / RFC 6066 SNI rules: dNSName SAN matching
  with wildcard restrictions; IP literals handled per RFC 2818-style rules. O(n)
  in the number of SAN entries.
- **ALPN negotiation.** Client offers the ordered list; server picks one (RFC 7301).
  The result selects the HTTP layer: `h2` → B41, `http/1.1` → B40. Mismatch with
  what the HTTP layer expects is a fatal `AlpnMismatch`.
- **Session resumption.** PSK with session tickets (RFC 8446 §2.2, §4.6.1): cache
  tickets per host with bounded capacity (LRU, O(1) lookup); early data (0-RTT) is
  disabled by default because it is replayable; if ever enabled it is restricted to
  idempotent requests per [security.md](../security.md).
- **Key update.** rustls handles KeyUpdate (RFC 8446 §4.6.3); no GUDEA code, but
  long-lived connections must not assume a static key lifetime.

Complexity overall: O(bytes transferred) time, O(1) per-connection memory beyond
rustls' internal buffers plus O(hosts) bounded session cache.

## 6. Interfaces to neighboring subsystems

| Direction | Subsystem | Contract |
|---|---|---|
| called by | `gudea-network::connection` | `HttpsConnection` = `TlsStream<TcpStream>` under HTTP/1.1/2 framing |
| called by | fetch layer / `gudea-webapi` | `fetch`, XHR, WebSocket (RFC 6455 `wss://`) get a byte stream + `SecurityInfo` |
| called by | `gudea-privacy` (Planned) | request-policy hook at the network boundary (HTTPS-first, no cleartext downgrade after HTTPS) |
| called by | `gudea-ui` / devtools | `SecurityInfo` for the padlock / certificate viewer |
| calls | `std::net::TcpStream` | connection establishment, timeouts |
| calls | `rustls` + platform root verifier | all cryptography, record layer, path validation |
| calls | `gudea-network::dns` (Planned) | hostname resolution before connect; IP + name passed to SNI/verification |

No engine crate depends on `gudea-network`; the direction is one-way as required by
architecture.md §1.3.

## 7. Testing strategy

- **Unit tests:** handshake against a loopback rustls *server* (test-only `server.rs`
  fixture or `rustls` server config in tests); error mapping; `TlsConfig` builder
  validation; ALPN mismatch handling; session cache eviction and per-host isolation.
- **Property tests** (`proptest`): session cache never exceeds bounds and never
  mixes hosts; error mapping is total (every rustls error maps to exactly one
  `TlsError`); read/write pumps are byte-lossless over arbitrary chunk boundaries
  (an `io::Cursor`-style faulting stream).
- **Spec conformance:** record-layer and handshake behaviors traced against
  RFC 8446 text; certificate acceptance/rejection matrix (expired, wrong host,
  unknown root, name-constraint violation) per RFC 5280/6125. Optionally adopt an
  external TLS test harness (e.g. BoGo-style) later — no results claimed here.
- **Integration:** `https://` fetch against a loopback TLS server end-to-end;
  HTTP/2-over-TLS per RFC 8740 once B41 lands. Real-site smoke tests are manual
  and reported separately, never as claimed numbers here.

## 8. Risks and open questions

| Risk / question | Notes |
|---|---|
| Trust store choice | `rustls-platform-verifier` (OS-managed roots, enterprise MITM proxies) vs `webpki-roots` (static Mozilla set). Affects user-visible failures; open question. |
| Revocation | rustls does not fetch OCSP (RFC 6960) or CRLs by default; decide whether to add OCSP stapling (RFC 6066 `status_request`) or rely on short-lived certs + CT. |
| Certificate Transparency | RFC 6962/9162 SCT checking is not in rustls; policy decision for a later milestone. |
| TLS 1.2 support | Browsers still negotiate TLS 1.2 (RFC 5246) with older servers. Ship 1.3-first but enable 1.2 behind a policy flag? Open. |
| 0-RTT replay | Early data is replayable; keep disabled until a request-class policy exists. |
| rustls API churn | Pin exact versions at adoption; upgrade cadence reviewed with `cargo-audit` per ADR 0004. |
| Downgrade / HTTPS-first | Enforcing "no cleartext after HTTPS" (security.md) is fetch-layer policy but must see TLS state; interface kept minimal. |

## 9. Milestones to a first working version

| Milestone | Deliverable |
|---|---|
| M1 | `tls` module skeleton: `TlsConfig`, `TlsError`, feature flag, dependency justification comment |
| M2 | `TlsStream` client handshake over loopback with SNI + ALPN; pump unit tests green |
| M3 | Verification policy: platform roots, hostname checks, error mapping, `CertSummary` extraction |
| M4 | `HttpsConnection` wired into `connection`; `https://` HTTP/1.1 fetch works end-to-end on loopback |
| M5 | Session resumption cache + connection reuse; 0-RTT explicitly disabled and tested |
| M6 | `SecurityInfo` to UI/devtools; `gudea-privacy` policy hook; RFC 8740 path with B41 |
| M7 | Hardening review: revocation/CT/TLS 1.2 policy decisions, dependency audit, fuzzing of the wrapper boundary |

Status: Planned
