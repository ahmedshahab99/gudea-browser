# b44 — Networking: DNS resolution

Blueprint for DNS in `gudea-network`. Companions:
[b40-network-http1.md](b40-network-http1.md), [architecture.md](../architecture.md),
[dependencies.md](../dependencies.md).

## 1. Purpose and scope

Resolve host names to socket addresses for the connection layer and, later,
Fetch. In scope: host normalization (WHATWG URL `domain to ASCII`, IDNA), DNS
wire messages (RFC 1035; AAAA per RFC 3596), a stub resolver with CNAME
chasing, an in-memory cache with negative caching (RFC 2308), special-use
names (RFC 6761), and a stable resolver interface. Out of scope: authoritative
service, root recursion, DNSSEC (§8), SRV (RFC 2782), encrypted transports
(DoT RFC 7858, DoH RFC 8484 — milestone M5).

## 2. Current status

**Planned.** Verified by reading the workspace (no `cargo` run):
`crates/gudea-network` contains `http/`, `cookies/`, `connection/`, but no DNS
code exists anywhere in the tree. Name resolution today is one
`std::net::ToSocketAddrs` call in `HttpConnection::connect`
([connection/mod.rs](../../crates/gudea-network/src/connection/mod.rs)); the
module docs there and in `lib.rs` label a custom resolver Planned.

## 3. Proposed crate/module layout

Modules inside `gudea-network` (ADR 0001; std-only, no `unsafe`), all Planned:

| Module | Responsibility |
| --- | --- |
| `dns::name` | Labels; IDNA `domain to ASCII`; case folding (RFC 4343); IP-literal detection |
| `dns::message` | RFC 1035 codec: header, question, records, name compression |
| `dns::resolver` | Stub queries, retransmit/timeout budget, CNAME chase, A+AAAA |
| `dns::cache` | TTL-clamped positive + negative cache (RFC 2308) |
| `dns::special` | RFC 6761 `localhost` / `.invalid` / `.test` / `.example` rules |

Per architecture.md §1.3, `gudea-network` depends on no first-party crate;
`gudea-webapi`, `gudea-engine`, `gudea-browser` call it, never the reverse. OS
resolver config and sockets come from `gudea-platform` (Planned) behind a
narrow trait so `dns` stays testable without it.

## 4. Core data structures

```rust
pub struct Name { labels: Vec<Label> }      // ≤63 B/label, ≤255 B total
pub enum RecordData { A(Ipv4Addr), Aaaa(Ipv6Addr), Cname(Name), Unknown(u16, Vec<u8>) }
pub struct ResourceRecord { name: Name, rtype: u16, ttl: u32, data: RecordData }
pub struct Message { id: u16, flags: Flags, question: Question,
                     answers: Vec<ResourceRecord>, /* authority, additional */ }
pub struct Resolved { addrs: Vec<SocketAddr>, ttl: Option<Duration>, source: Source }
pub enum DnsError { Timeout, NxDomain, ServFail(Rcode), Malformed, NoAddresses, CnameLoop }
pub trait HostResolver { fn resolve(&self, host: &str, o: &ResolveOpts) -> Result<Resolved, DnsError>; }
```

`HostResolver` is the seam: `HttpConnection` accepts `&dyn HostResolver`;
tests inject fakes. Cache keys are (lowercase `Name`, qtype) per RFC 4343;
`Resolved` keeps families separate for Happy Eyeballs ordering (RFC 8305).

## 5. Key algorithms

- **Name codec** — linear pass; decode follows compression pointers
  (RFC 1035 §4.1.4) with a visited-offset set and jump cap (loop →
  `Malformed`); encode reuses suffix offsets. O(n).
- **IDNA** — `domain to ASCII` (IDNA 2008 / UTS #46, RFC 5890–5891); O(n) per
  label; failed conversion errors out; IP literals skip the network.
- **Stub resolution** — parallel A/AAAA; CNAME chase with seen-set and depth
  cap (~8); retransmit with backoff inside a total budget. O(q) messages.
- **Cache** — O(1) hash lookup; clamped TTLs; lazy eviction plus periodic
  sweep O(m); negative entries per RFC 2308 (SOA minimum when present).
- **Special-use names** — `localhost` → loopback, `.invalid` → failure,
  `.test`/`.example` → refused, all before any I/O (RFC 6761). O(1).

## 6. Interfaces to neighboring subsystems

| Direction | Subsystem | Contract |
| --- | --- | --- |
| Called by | `connection` | replaces `ToSocketAddrs` in `HttpConnection::connect`; `connect_addrs` keeps pre-resolved paths |
| Called by | `gudea-webapi` (Planned) | host → `Resolved` for Fetch/XHR; later DNS prefetch (WHATWG HTML) |
| Consulted | `gudea-privacy` (Planned) | per-query policy at the network boundary (blocklists, HTTPS-first) |
| Calls | `gudea-platform` (Planned) | resolver configuration, sockets, sandboxing |
| Placement | network service (architecture.md §4) | semi-trusted; content processes never query DNS directly |

## 7. Testing strategy

- **Unit** — codec round-trips `parse(encode(m)) == m`; pointer loops, oversized
  labels/names, truncation → typed `DnsError`.
- **Deterministic I/O** — fake UDP server on 127.0.0.1:0, as `connection`'s
  loopback tests already do; no external network.
- **Property** — random bounded names/records round-trip; arbitrary byte
  corpora never panic (total codec).
- **Conformance** — RFC 1035 formats; RFC 2308 negative caching; RFC 4343 case
  folding; RFC 6761; UTS #46 IDNA test vectors; WPT `url` suite host-parsing
  expectations.
- **Integration** — `connect` with a fake resolver returning 127.0.0.1;
  fake-clock cache expiry; forgery resistance (random IDs + port entropy,
  RFC 5452).

## 8. Risks and open questions

- **Blocking vs async** — std-only blocking UDP fits today; the network service
  wants concurrency, and the executor choice in dependencies.md constrains the
  resolver API. Open.
- **DNSSEC** — assumed out of scope (rely on the recursive resolver plus
  TLS/certificate validation, security.md). Revisit.
- **DoT/DoH** — needed for Privacy Shield but pulls TLS/HTTP into `dns`; define
  a transport trait now, build in M5.
- **Platform config** — OS DNS settings and search-domain suffixes belong to
  `gudea-platform`; suffix behavior undecided.
- **IDNA depth** — full UTS #46 conformance is substantial; M1 ships ASCII-only
  and records the gap. DNAME (RFC 6672) deferred.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `dns::name` + `dns::message` codec (ASCII); unit + property tests |
| M2 | UDP stub resolver behind `HostResolver`; `connect` drops `ToSocketAddrs` |
| M3 | `dns::cache`: TTL clamping + RFC 2308 negative caching; fake-clock tests |
| M4 | RFC 6761 names; IDNA (UTS #46); full `DnsError` taxonomy; fuzz corpus |
| M5 | DoT/DoH; Happy Eyeballs (RFC 8305); DNS prefetch; network-service placement |

Status: Design complete
