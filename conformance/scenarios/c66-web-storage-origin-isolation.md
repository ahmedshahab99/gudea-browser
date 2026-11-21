# C66 — Web storage origin isolation (decision layer)

Scenario kind: web-storage

Oracle: the real `gudea_security::origin` and `gudea_security::capability`
decision APIs. A storage partition is keyed by the engine's canonical origin
key; access to a partition is gated by the deny-by-default capability checker.
Every row is executed against the engine; a wrong expected value is a hard
failure. These are **pure decisions as data** — no DOM `localStorage` binding is
claimed (the WebAPI crate lists it as a non-goal), and no filesystem write is
performed.

Table notation:
* `origin-key`: `url` → `Origin::parse(url).origin_key()` (or `ERROR:<variant>`).
* `origin-relation`: `urlA;urlB` → `same-origin`, `same-site` or `different`.
* `origin-site-key`: `url` → the schemeful site key.
* `registrable-domain`: `host` → the documented heuristic result.
* `storage-capability`: `scope;grant_ops;caller_url;requested_op` → `allow` or
  `deny/<typed reason>`. `scope` is `exact:<url>`, `site:<url>` or `any`;
  `grant_ops` is a comma list or `-`.

| Section | Property |
|---|---|
| partition-keys | canonical origin keys identify storage partitions |
| relations | same-origin / same-site separation |
| capability | storage access is denied outside the granted scope |

### partition-keys
Expected result table:
```text
# name :: mode :: input :: expected
default-https :: origin-key :: https://example.com/a :: https://example.com
explicit-default-port :: origin-key :: https://example.com:443/a :: https://example.com
custom-port :: origin-key :: https://example.com:8443/a :: https://example.com:8443
case-userinfo-root-dot :: origin-key :: HTTPS://User:pass@Example.COM.:8080/a :: https://example.com:8080
scheme-is-part-of-key :: origin-key :: http://example.com/a :: http://example.com
opaque-origin-error :: origin-key :: data:text/html,hi :: ERROR:MissingAuthority
site-key-subdomain :: origin-site-key :: https://deep.a.example.com:8443/x :: https://example.com
site-key-multi-label-suffix :: origin-site-key :: https://a.example.co.uk/x :: https://example.co.uk
site-key-ip :: origin-site-key :: http://127.0.0.1/x :: http://127.0.0.1
rd-multi-label :: registrable-domain :: a.example.co.uk :: example.co.uk
rd-ipv4 :: registrable-domain :: 192.168.1.10 :: 192.168.1.10
```
Oracle: origins are `(scheme, host, effective port)` tuples canonicalized to
lowercase with DNS root dots, userinfo and default ports removed. The full
origin key is the storage partition key; the site key deliberately drops ports
and subdomains. The registrable-domain helper is the documented heuristic,
not the Public Suffix List.
Status: Design complete — machine verified against gudea-security

### relations
Expected result table:
```text
# name :: mode :: input :: expected
same-origin-default-port :: origin-relation :: https://example.com/a;https://example.com:443/b :: same-origin
different-port-same-site :: origin-relation :: https://example.com;https://example.com:8443 :: same-site
different-scheme :: origin-relation :: https://example.com;http://example.com :: different
same-site-subdomains :: origin-relation :: https://news.example.com;https://shop.example.com :: same-site
different-registrable-domain :: origin-relation :: https://example.com;https://example.org :: different
schemeful-site :: origin-relation :: https://news.example.com;http://news.example.com :: different
opaque-error :: origin-relation :: about:blank;https://example.com :: ERROR:A:MissingAuthority
```
Oracle: `same_origin` requires an exact tuple match; `same_site` is schemeful
and uses the registrable-domain heuristic, so subdomains and different ports of
one registrable domain share a site, but a scheme change does not.
Status: Design complete — machine verified against gudea-security

### capability
Expected result table:
```text
# name :: mode :: input :: expected
same-origin-read :: storage-capability :: exact:https://example.com;storage-read;https://example.com/page;storage-read :: allow
other-origin-denied :: storage-capability :: exact:https://example.com;storage-read;https://other.example/page;storage-read :: deny/origin-out-of-scope
different-port-denied :: storage-capability :: exact:https://example.com;storage-read;https://example.com:8443/page;storage-read :: deny/origin-out-of-scope
wrong-operation :: storage-capability :: exact:https://example.com;storage-read;https://example.com;storage-write :: deny/operation-not-granted
site-scope-sibling :: storage-capability :: site:https://example.com;storage-write;https://news.example.com;storage-write :: allow
site-scope-other-domain :: storage-capability :: site:https://example.com;storage-write;https://example.org;storage-write :: deny/origin-out-of-scope
no-grants :: storage-capability :: any;-;https://example.com;storage-read :: deny/operation-not-granted
any-scope :: storage-capability :: any;storage-read;https://anything.test;storage-read :: allow
```
Oracle: a token grants storage access only when the caller origin is inside its
scope **and** the operation appears in its granted set. Denial order is
operation-not-granted before origin-out-of-scope; an empty grant set denies
everything. Tokens are data, not cryptographic capabilities (documented).
Status: Design complete — machine verified against gudea-security
