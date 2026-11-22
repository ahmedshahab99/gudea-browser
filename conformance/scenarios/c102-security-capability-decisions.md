# C102 — Security contract: capability and origin decisions

Scenario kind: security-decision

Oracle: the real deny-by-default APIs in `gudea-security`: `CapabilityChecker`
(`check` and the stricter `check_exact_origin`), `Capability::attenuate`,
`Origin`, `same_origin`/`same_site`, `site_key`, `registrable_domain` and
`SiteIsolationPolicy::decide`. No token is authenticated as a real IPC sender —
these are policy decisions as data. Every row calls a real engine API and a
wrong expected value is a hard failure.

Table notation (see c66/c93/c85 for the full DSL):

* `credential-check`: `scope;grants;caller;op;normal|exact` → `allow` or a typed deny.
* `credential-attenuate`: `grants;subset;scope;caller;op` → attenuation then exact check.
* `storage-capability`: `scope;grants;caller;op` → `allow` or a typed deny.
* `origin-key` / `origin-site-key` / `registrable-domain`: `url` / `host` → key.
* `origin-relation`: `urlA;urlB` → `same-origin` / `same-site` / `different`.
* `isolate-decision`: `policy;siteA;siteB` → isolation decision.

| Section | Security property |
|---|---|
| credentials | exact scope required; ungranted operations denied; attenuation only loses power |
| storage | partition access requires scope + grant |
| origins | canonical partition keys, schemeful site, same-origin vs same-site |
| isolation | strict vs permissive site-isolation decisions |

### credentials
Expected result table:
```text
# name :: mode :: input :: expected
exact-allows :: credential-check :: exact:https://vault.example.com;credential-read;https://vault.example.com;credential-read;exact :: allow
site-exact-denies :: credential-check :: site:https://vault.example.com;credential-read;https://other.example.com;credential-read;exact :: deny/origin-out-of-scope
any-exact-denies :: credential-check :: any;credential-read;https://vault.example.com;credential-read;exact :: deny/origin-out-of-scope
ungranted-operation :: credential-check :: exact:https://vault.example.com;credential-read;https://vault.example.com;storage-read;exact :: deny/operation-not-granted
no-grants :: credential-check :: exact:https://vault.example.com;-;https://vault.example.com;credential-read;exact :: deny/operation-not-granted
site-normal-allows :: credential-check :: site:https://vault.example.com;credential-read;https://other.example.com;credential-read;normal :: allow
attenuation-subset :: credential-attenuate :: credential-read,storage-read;credential-read;exact:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=ok;result=allow
attenuation-escalation :: credential-attenuate :: credential-read;credential-read,storage-read;exact:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=none
attenuation-keeps-scope :: credential-attenuate :: credential-read;credential-read;site:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=ok;result=deny/origin-out-of-scope
```
Oracle: ordinary checks accept a site-scoped sibling, but the credential path
additionally requires the caller's origin to equal the exact scope. Attenuation
rejects any operation not already granted and preserves the original scope, so
it cannot widen a Site token into an Exact credential token.
Status: Design complete — machine verified against gudea-security

### storage
Expected result table:
```text
# name :: mode :: input :: expected
same-origin-read :: storage-capability :: exact:https://example.com;storage-read;https://example.com/page;storage-read :: allow
other-origin-denied :: storage-capability :: exact:https://example.com;storage-read;https://other.example/page;storage-read :: deny/origin-out-of-scope
different-port-denied :: storage-capability :: exact:https://example.com;storage-read;https://example.com:8443/page;storage-read :: deny/origin-out-of-scope
wrong-operation :: storage-capability :: exact:https://example.com;storage-read;https://example.com;storage-write :: deny/operation-not-granted
site-sibling :: storage-capability :: site:https://example.com;storage-write;https://news.example.com;storage-write :: allow
site-other-domain :: storage-capability :: site:https://example.com;storage-write;https://example.org;storage-write :: deny/origin-out-of-scope
no-grants :: storage-capability :: any;-;https://example.com;storage-read :: deny/operation-not-granted
```
Oracle: access requires both an in-scope caller and a granted operation; an
ungranted operation is reported before an out-of-scope origin; an empty grant
set denies everything.
Status: Design complete — machine verified against gudea-security

### origins
Expected result table:
```text
# name :: mode :: input :: expected
canonical-key :: origin-key :: HTTPS://User:pass@Example.COM.:8080/a :: https://example.com:8080
default-port-key :: origin-key :: https://example.com:443/a :: https://example.com
opaque-error :: origin-key :: data:text/html,hi :: ERROR:MissingAuthority
site-key-subdomain :: origin-site-key :: https://deep.a.example.com:8443/x :: https://example.com
registrable-domain :: registrable-domain :: a.example.co.uk :: example.co.uk
same-origin :: origin-relation :: https://example.com/a;https://example.com:443/b :: same-origin
same-site-different-port :: origin-relation :: https://example.com;https://example.com:8443 :: same-site
different-scheme :: origin-relation :: https://example.com;http://example.com :: different
opaque-relation-error :: origin-relation :: about:blank;https://example.com :: ERROR:A:MissingAuthority
```
Oracle: origin keys are canonical `(scheme, host, effective port)` tuples;
site keys drop subdomains and ports; `same_origin` is an exact tuple match and
`same_site` is schemeful, using the documented registrable-domain heuristic.
Status: Design complete — machine verified against gudea-security

### isolation
Expected result table:
```text
# name :: mode :: input :: expected
strict-cross-site :: isolate-decision :: strict;https://example.com;https://example.org :: must-not-share:cross-site
strict-same-site-origin :: isolate-decision :: strict;https://example.com;https://example.com:8443 :: must-not-share:different-origin
permissive-cross-site :: isolate-decision :: permissive;https://example.com;https://example.org :: may-share
cross-off :: isolate-decision :: cross-off;https://example.com;https://example.org :: may-share
opaque-default :: isolate-decision :: strict;opaque:7;https://example.com :: must-not-share:opaque-origin
```
Oracle: strict policy isolates cross-site pairs, same-site origins with
different ports, and opaque origins; permissive policy and the `cross-off`
override share them.
Status: Design complete — machine verified against gudea-security
