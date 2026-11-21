# C68 — Fetch URL and redirect decisions (pure data table)

Scenario kind: fetch-url

Oracle: the real `gudea_network::fetch` and `gudea_network::https_first`
functions. All rows are pure: URL parsing, redirect resolution, redirect status
classification and the initial-URL choice. No socket is opened and no clock is
read. A wrong expected value is a hard failure.

Table notation:
* `url-parse`: `url` → `scheme|host|port|host_header|target` or `ERROR:<Debug>`.
* `url-redirect`: `base;location;redirects;limit` → resolved URL or typed error.
* `redirect-status`: `status` → `true`/`false`.
* `fetch-policy`: `url;mode` → the initial URL chosen by `choose_initial_url`,
  or a compact `ERROR:<class>`.

Fields contain no `::` (the harness' row separator), so bracketed IPv6 literals
are not used here (they are covered by the engine's own unit tests).

| Section | Property |
|---|---|
| parsing | normalization, fragments, ports and validation |
| redirects | absolute/relative resolution, dot segments and the hop limit |
| policy | HTTPS-first choice of the initial URL |

### parsing
Expected result table:
```text
# name :: mode :: input :: expected
default-port :: url-parse :: http://example.com/a :: http|example.com|80|example.com|/a
fragment-stripped :: url-parse :: https://example.test/p?q=1#frag :: https|example.test|443|example.test|/p?q=1
explicit-port :: url-parse :: https://example.test:8443/x :: https|example.test|8443|example.test:8443|/x
userinfo-dropped :: url-parse :: http://user:pass@example.test/a :: http|example.test|80|example.test|/a
scheme-case :: url-parse :: HTTP://Example.COM/A :: http|Example.COM|80|Example.COM|/A
root-target :: url-parse :: http://example.test?q=1 :: http|example.test|80|example.test|/?q=1
missing-scheme :: url-parse :: example.com/a :: ERROR:InvalidUrl("example.com/a")
unsupported-scheme :: url-parse :: ftp://example.com/a :: ERROR:UnsupportedScheme("ftp")
bad-port :: url-parse :: http://host:99999/ :: ERROR:InvalidUrl("http://host:99999/")
```
Oracle: parsing is strict — missing/unsupported schemes, empty authorities and
out-of-range ports are typed errors; userinfo is dropped, fragments are
stripped, default ports are omitted from `Host`, and an empty path becomes `/`.
Status: Design complete — machine verified against gudea-network

### redirects
Expected result table:
```text
# name :: mode :: input :: expected
absolute :: url-redirect :: https://example.test/a/b/c?x=1#f;http://other.test/z;0;10 :: http://other.test/z
scheme-relative :: url-redirect :: https://example.test/a/b/c;//other.test/z;0;10 :: https://other.test/z
absolute-path :: url-redirect :: https://example.test/a/b/c;/z?y=2;0;10 :: https://example.test/z?y=2
query-only :: url-redirect :: https://example.test/a/b/c?x=1;?y=2;0;10 :: https://example.test/a/b/c?y=2
fragment-only :: url-redirect :: https://example.test/a/b/c?x=1#f;#g;0;10 :: https://example.test/a/b/c?x=1#g
relative-path :: url-redirect :: http://example.test/a/b/c;d;0;10 :: http://example.test/a/b/d
parent-segment :: url-redirect :: http://example.test/a/b/c;../d;0;10 :: http://example.test/a/d
dot-segments :: url-redirect :: http://example.test/a/b/c;./d/../e;0;10 :: http://example.test/a/b/e
limit-reached :: url-redirect :: http://a.test/x;/y;10;10 :: ERROR:RedirectLimit(10)
under-limit :: url-redirect :: http://a.test/x;/y;9;10 :: http://a.test/y
status-301 :: redirect-status :: 301 :: true
status-308 :: redirect-status :: 308 :: true
status-304 :: redirect-status :: 304 :: false
status-200 :: redirect-status :: 200 :: false
```
Oracle: `Location` is resolved against the current URL (absolute,
scheme-relative, absolute-path, query-only, fragment-only or relative with dot
segment normalization). The hop limit is checked **before** resolving a hop.
Only 301/302/303/307/308 carry a followed `Location`.
Status: Design complete — machine verified against gudea-network

### policy
Expected result table:
```text
# name :: mode :: input :: expected
remote-optional :: fetch-policy :: http://example.test/a;optional :: https://example.test/a
remote-disabled :: fetch-policy :: http://example.test/a;disabled :: http://example.test/a
remote-always :: fetch-policy :: http://example.test/a;always :: https://example.test/a
loopback-exempt :: fetch-policy :: http://127.0.0.1/a;optional :: http://127.0.0.1/a
already-secure :: fetch-policy :: https://example.test/a;always :: https://example.test/a
unsupported-scheme :: fetch-policy :: ftp://example.test/a;always :: ERROR:unsupported-scheme
```
Oracle: `choose_initial_url` validates the scheme, then applies the pure
HTTPS-first decision table. Remote http URLs are upgraded in Optional and
Always modes; loopback and explicit https URLs are left alone; unsupported
schemes fail before any connection is attempted.
Status: Design complete — machine verified against gudea-network
