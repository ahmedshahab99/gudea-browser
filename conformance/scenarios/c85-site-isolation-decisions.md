# C85 — Site-isolation decisions

Scenario kind: site-isolation

Oracle: the real `gudea_security::site_isolation` decision API
(`SiteIsolationPolicy::decide`) and the real origin-scoped `WebStorage`
compartment model. Every row calls a real engine API; a wrong expected value is
a hard failure. These are **decisions as data**: no process is actually created.

Table notation:
* `isolate-decision`: `policy;siteA;siteB` → `may-share` or `must-not-share:<reason>`.
  A site is a URL or `opaque:<id>`. Policies: `strict`, `permissive`,
  `cross-off`, `origin-off`, `sensitive-off`, `opaque-off`.
* `storage-compartment`: `urlA;areaA;urlB;areaB;key;value` → visibility digest.

| Section | Property |
|---|---|
| precedence | opaque > sensitive scheme > cross-site > same-site origin |
| toggles | each isolation rule can be disabled independently |
| compartments | storage is partitioned by tuple origin and area |

### precedence
Expected result table:
```text
# name :: mode :: input :: expected
same-origin :: isolate-decision :: strict;https://example.com/a;https://example.com/b :: may-share
cross-site :: isolate-decision :: strict;https://example.com;https://example.org :: must-not-share:cross-site
same-site-port :: isolate-decision :: strict;https://example.com;https://example.com:8443 :: must-not-share:different-origin
scheme-change :: isolate-decision :: strict;https://example.com;http://example.com :: must-not-share:cross-site
sensitive-scheme :: isolate-decision :: strict;file://localhost/etc/passwd;https://example.com :: must-not-share:sensitive-scheme
sensitive-chrome :: isolate-decision :: strict;chrome://settings;https://example.com :: must-not-share:sensitive-scheme
opaque-instances :: isolate-decision :: strict;opaque:1;opaque:2 :: must-not-share:opaque-origin
```
Oracle: `decide` applies the documented precedence (same instance → opaque →
sensitive scheme → cross-site → same-site-different-origin → may share).
Status: Design complete — machine verified against gudea-security

### toggles
Expected result table:
```text
# name :: mode :: input :: expected
opaque-off :: isolate-decision :: opaque-off;opaque:1;opaque:2 :: may-share
cross-off :: isolate-decision :: cross-off;https://example.com;https://example.org :: may-share
origin-off :: isolate-decision :: origin-off;https://example.com;https://example.com:8443 :: may-share
permissive :: isolate-decision :: permissive;https://example.com;https://example.org :: may-share
cross-off-keeps-origin :: isolate-decision :: cross-off;https://example.com;https://example.com:8443 :: must-not-share:different-origin
```
Oracle: disabling cross-site isolation does not implicitly disable same-site
origin isolation; `permissive` disables every rule.
Status: Design complete — machine verified against gudea-security

### compartments
Expected result table:
```text
# name :: mode :: input :: expected
same-origin :: storage-compartment :: https://example.com;local;https://example.com;local;k;v :: A=v;B=v;origins=1
cross-origin :: storage-compartment :: https://example.com;local;https://example.org;local;k;v :: A=v;B=-;origins=1
diff-port :: storage-compartment :: https://example.com;local;https://example.com:8443;local;k;v :: A=v;B=-;origins=1
diff-area :: storage-compartment :: https://example.com;local;https://example.com;session;k;v :: A=v;B=-;origins=1
```
Oracle: an in-memory `WebStorage` keys each compartment by `(area, origin key)`,
so a write is visible only to the same origin/area namespace. `origins()` counts
compartments actually created by writes, so a read from a different compartment
does not increase it.
Status: Design complete — machine verified against gudea-storage and gudea-security
