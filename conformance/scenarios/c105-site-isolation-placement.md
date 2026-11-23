# c105 — Site-isolation placement decisions

Scenario kind: isolation-placement

Every row calls real `gudea-security` placement APIs. No process is spawned;
the engine produces typed placement data, which is exactly what is verified.
Sites are URLs or `opaque:<id>`.

## Browsing-context-group placement

The `placement-join` mode builds a real `BrowsingContextGroup`, adds the listed
members, then calls `evaluate_join` and `can_join` for the candidate under the
named `SiteIsolationPolicy`. The first conflicting member wins.

### Strict and permissive placement

Status: verified — real `BrowsingContextGroup::evaluate_join` oracle

Result table:

```
cross-site denied :: placement-join :: strict|https://a.example|https://b.example :: eval=MustNotShare(CrossSite);can=false;members=1
cross-site allowed :: placement-join :: permissive|https://a.example|https://b.example :: eval=MayShare;can=true;members=1
same-site different port denied :: placement-join :: strict|https://a.example:8443|https://a.example:9443 :: eval=MustNotShare(DifferentOrigin);can=false;members=1
same-site different port allowed :: placement-join :: origin-off|https://a.example:8443|https://a.example:9443 :: eval=MayShare;can=true;members=1
opaque member denied :: placement-join :: strict|opaque:7|https://a.example :: eval=MustNotShare(OpaqueOrigin);can=false;members=1
first conflicting member wins :: placement-join :: strict|https://a.example,https://b.example|https://c.example :: eval=MustNotShare(CrossSite);can=false;members=2
identical candidate joins :: placement-join :: permissive|https://a.example,https://b.example|https://a.example :: eval=MayShare;can=true;members=2
```

## Capability carry-over across a navigation

The `placement-transfer` mode grants a real capability token then calls
`SiteIsolationPolicy::check_capability_transfer`. A required process boundary
is reported before the token check.

### Transfer is blocked at process boundaries first

Status: verified — real `check_capability_transfer` oracle

Result table:

```
cross-site boundary blocks :: placement-transfer :: strict|https://a.example|https://b.example|any|read-dom|read-dom :: transfer=Deny(ProcessBoundary(CrossSite))
permissive token grants :: placement-transfer :: permissive|https://a.example|https://b.example|any|read-dom|read-dom :: transfer=Allow
opaque target blocks :: placement-transfer :: strict|https://a.example|opaque:9|any|read-dom|read-dom :: transfer=Deny(ProcessBoundary(OpaqueOrigin))
same instance but missing op :: placement-transfer :: strict|https://a.example|https://a.example|site:https://a.example|read-dom|network-fetch :: transfer=Deny(Capability(OperationNotGranted { token: 7, operation: NetworkFetch }))
```
