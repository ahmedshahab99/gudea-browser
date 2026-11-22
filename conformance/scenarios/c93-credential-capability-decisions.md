# C93 — Credential capability decisions

Scenario kind: credential

Oracle: the real deny-by-default capability checker in `gudea-security`:
`Capability`, `OriginScope`, `CapabilityChecker::check`, the stricter
`check_exact_origin` required for origin-secret credential operations, and
`Capability::attenuate`. Every row calls a real public API; a wrong expected
value is a hard failure. Tokens are plain data — no IPC sender is authenticated
here, and the scenario only checks policy decisions.

Table notation:
* `credential-check`: `scope;grants;caller;op;normal|exact` → `allow` or a typed
  deny reason. `scope` is `exact:<url>`, `site:<url>` or `any`; `grants` is a
  comma list of operations (or `-`).
* `credential-attenuate`: `grants;subset;scope;caller;op` → attenuation result
  followed by an exact-scope decision.

| Section | Property |
|---|---|
| exact-scope | credential reads require an Exact token, not Site/Any |
| deny reasons | unknown operation, out-of-scope origin, missing grant |
| attenuation | a token can only lose operations, never gain them or widen scope |

### exact-scope
Expected result table:
```text
# name :: mode :: input :: expected
exact-allow :: credential-check :: exact:https://vault.example.com;credential-read;https://vault.example.com;credential-read;exact :: allow
site-normal-allows :: credential-check :: site:https://vault.example.com;credential-read;https://other.example.com;credential-read;normal :: allow
site-exact-denies :: credential-check :: site:https://vault.example.com;credential-read;https://other.example.com;credential-read;exact :: deny/origin-out-of-scope
any-exact-denies :: credential-check :: any;credential-read;https://vault.example.com;credential-read;exact :: deny/origin-out-of-scope
sibling-origin-denies :: credential-check :: exact:https://vault.example.com;credential-read;https://evil.test;credential-read;exact :: deny/origin-out-of-scope
```
Oracle: the ordinary check accepts a site-scoped sibling, but the credential
path additionally requires `OriginScope::Exact(exact) == caller`.
Status: Design complete — machine verified against gudea-security

### deny-reasons
Expected result table:
```text
# name :: mode :: input :: expected
wrong-operation :: credential-check :: exact:https://vault.example.com;credential-read;https://vault.example.com;storage-read;exact :: deny/operation-not-granted
no-grant :: credential-check :: exact:https://vault.example.com;-;https://vault.example.com;credential-read;exact :: deny/operation-not-granted
```
Oracle: the first denial wins — an ungranted operation is reported even when
the origin would otherwise match exactly.
Status: Design complete — machine verified against gudea-security

### attenuation
Expected result table:
```text
# name :: mode :: input :: expected
subset-allowed :: credential-attenuate :: credential-read,storage-read;credential-read;exact:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=ok;result=allow
escalation-rejected :: credential-attenuate :: credential-read;credential-read,storage-read;exact:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=none
scope-preserved :: credential-attenuate :: credential-read;credential-read;site:https://vault.example.com;https://vault.example.com;credential-read :: attenuate=ok;result=deny/origin-out-of-scope
```
Oracle: attenuation rejects any operation not already granted and keeps the
original scope, so it cannot turn a Site token into an Exact credential token.
Status: Design complete — machine verified against gudea-security
