# B49 — Networking: Proxy Support (Blueprint)

## 1. Purpose and scope

Route traffic through configured proxies: HTTP forward proxies (absolute-form
requests, `CONNECT` tunnels — RFC 9112), HTTPS proxies (TLS to the proxy),
SOCKS4/4a/5 (RFC 1928, RFC 1929), proxy auth (`Proxy-Authorization` /
`Proxy-Authenticate`, RFC 9110), automatic config (PAC, WPAD), and bypass
rules. In scope: proxy *selection*, *connection establishment*, *credential
interfaces*. Out of scope: HTTP messaging, TLS policy, cookies, Fetch/CORS.

## 2. Current status

**Planned — nothing exists yet.** Verified by inspection: `crates/gudea-network`
holds only `http/`, `cookies/`, `connection/` (`HttpConnection` over
`std::net::TcpStream`). Searching `proxy|SOCKS|CONNECT` across `*.rs` matches
only the `Method::Connect` constant and doc comments marking proxy support
**Planned** (`lib.rs`: "proxy support (CONNECT tunnels, `Proxy-*`)"). No proxy
config, matcher, handshake, or test code exists.

## 3. Proposed crate/module layout

All proxy code lives in the engine crate `gudea-network`, std-only and
zero-`unsafe`, per `documentation/architecture.md` §1.3:

```text
crates/gudea-network/src/proxy/
    mod.rs     ProxyResolver entry point; ProxyDecision
    config.rs  ProxyKind, ProxyEndpoint, ProxyAuth, ProxyConfig
    bypass.rs  BypassList (host/suffix/CIDR/<local> rules)
    http.rs    absolute-form forwarding, CONNECT tunnel
    socks.rs   SOCKS4/4a and SOCKS5 handshakes
    auth.rs    Proxy-Authorization (Basic first; scheme trait)
    pac.rs     PAC interface only (trait PacEvaluator), no JS engine
    tests.rs   loopback fake-proxy tests
```

PAC files are JavaScript, but `gudea-network` must not depend on
`gudea-javascript`; the browser process evaluates `FindProxyForURL` and passes
results down as plain data.

## 4. Core data structures (sketch)

```rust
pub enum ProxyKind { Http, Https, Socks4, Socks5 }

pub struct ProxyEndpoint {
    pub kind: ProxyKind,
    pub host: String,   // IP literal or DNS name (RFC 3986 authority)
    pub port: u16,
    pub auth: Option<ProxyAuth>,
}

pub enum ProxyAuth { Basic { username: String, password: String } } // RFC 7617

pub struct ProxyConfig {
    pub default: Option<ProxyEndpoint>,
    pub per_scheme: Vec<(String, Option<ProxyEndpoint>)>, // http/https/ws/wss
    pub bypass: BypassList,
    pub pac: Option<Arc<dyn PacEvaluator>>,
    pub resolve_order: ResolveOrder,  // Manual | Pac | Wpad | System
}

pub enum BypassRule { Exact(String), Suffix(String), IpCidr(IpAddr, u8), LocalOnly }
pub enum ProxyDecision { Direct, Via(ProxyEndpoint), Unreachable }
```

The connection layer grows a `Connector` abstraction
(`connect_target(&Authority, &ProxyDecision) -> Box<dyn IoStream>`) so callers
cannot observe whether bytes flow through a tunnel.

## 5. Key algorithms (complexity)

1. **Resolution** `resolve(target)`: bypass → PAC → per-scheme → default.
   Bypass matching is a linear scan of *n* rules, **O(n)**/request (*n* < 100
   typical; trie only if profiling demands). PAC results cached per (URL,
   config-generation) in a bounded LRU.
2. **HTTP forward proxy**: absolute-form request-target (RFC 9112 §3.2.2),
   strip hop-by-hop headers incl. `Connection`-named ones (RFC 9110 §7.6.1),
   attach `Proxy-Authorization`. **O(h)** in header count.
3. **CONNECT tunnel**: TCP (or TLS for `ProxyKind::Https`) to the proxy;
   `CONNECT host:port` (authority-form); on `407` retry with
   `Proxy-Authorization` per scheme; on `2xx` the duplex stream becomes the
   tunnel and origin TLS runs through it. 1 RTT (+1 on 407); reuse follows
   existing connection-persistence metadata.
4. **SOCKS5** (RFC 1928): greeting → method selection → optional RFC 1929
   auth → CONNECT with ATYP (IPv4/IPv6/domain) → reply. 2 RTTs (3 with auth),
   O(1) bytes; fixed-size framing prevents over-read; SOCKS4a adds
   proxy-side domain resolution.
5. **PAC failover**: parse `FindProxyForURL` returns ("DIRECT; PROXY h:p;
   SOCKS h:p") into ordered candidates; first reachable wins at connect time.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `http`, `cookies`, `connection` | proxy calls | reuse message/framing types; `Connector` opens streams |
| `gudea-webapi` (Planned) | calls proxy | `resolve()` before every `connect_target()` |
| `gudea-privacy` (Planned) | policy hook | Privacy Shield runs before proxy selection; blocked requests never reach a proxy |
| `gudea-platform` (Planned) | config source | OS proxy settings + WPAD resolved to plain `ProxyConfig` |
| `gudea-storage` (Planned) | credentials | secure credential store, credential-provider callback |
| `gudea-ui` / `gudea-browser` (Planned) | settings | manual config UI / CLI flags feed `ProxyConfig` |

## 7. Testing strategy

- **Unit:** bypass matching (exact vs suffix, `<local>`, IPv4/IPv6 CIDR, case
  folding, punycode); fallback ordering; `Proxy-Authorization` construction;
  PAC return-string parsing.
- **Loopback integration** (pattern of `connection/tests.rs`): scripted fake
  HTTP proxy on `127.0.0.1:0` (absolute-form, CONNECT success, 407 → auth
  retry, malformed input) and a fake SOCKS5 server covering all ATYPs and
  auth negotiation.
- **Spec vectors:** RFC 9112 CONNECT/absolute-form cases; RFC 1928/1929
  wire-level byte sequences as literal vectors.
- **Property tests:** `resolve()` never panics on arbitrary hosts; bypass
  matching is case-idempotent; SOCKS reply parser rejects truncated input.
- **PAC conformance:** fixture scripts with mocked `dnsResolve`/`isInNet`
  through `PacEvaluator`, once `gudea-javascript` exists.

## 8. Risks and open questions

- **PAC needs JavaScript:** delegate to `gudea-javascript` in the browser
  process, or build a minimal PAC interpreter — open decision.
- **Enterprise auth:** Digest/NTLM/Negotiate are stateful and hostile to
  retries; Basic-only for v1.
- **WPAD security:** poisonable on hostile networks; restrict to managed
  environments, fetch PAC HTTPS-first (policy in `gudea-privacy`).
- **TLS inspection:** trusting an HTTPS proxy's CA must be explicit, never
  silent; credentials must never reach logs, errors, or `Via` headers.
- **HTTP/2-3 proxies:** extended CONNECT (MASQUE, RFC 9298) waits on HTTP/2/3;
  v1 tunnels are HTTP/1.1-only. Failover budget per fetch is a product call.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `config.rs` + `bypass.rs` unit-tested; `resolve()` ordering |
| M2 | HTTP forward proxy + `Connector` integration |
| M3 | CONNECT tunnels incl. 407 → Basic auth retry |
| M4 | SOCKS5 + SOCKS4a with loopback conformance vectors |
| M5 | System settings import (`gudea-platform`), env-var proxies |
| M6 | PAC via `PacEvaluator` + `gudea-javascript`; WPAD policy hook |

Each milestone extends `ConnectionError` with typed proxy variants; nothing
reaches Fetch before M2+M3 pass their suites.

Status: Planned
