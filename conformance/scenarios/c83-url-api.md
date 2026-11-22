# C83 — URL and URLSearchParams APIs

Scenario kind: url-api

Oracle: the real WebAPI host bindings installed on `gudea_webapi::Runtime`
(`URL`, `URLSearchParams`). Each row evaluates a real script and compares the
captured console output; a wrong expected value is a hard failure. The documented
divergence is that URL parsing is a deterministic subset (no base-relative form),
which the oracle states explicitly rather than pretending WHATWG conformance.

Table notation:
* `web-api`: `script` → console lines joined with ` | `, or `-` for no output.

| Section | Property |
|---|---|
| url-parts | URL components are exposed as real JS getters |
| params | URLSearchParams parses, mutates and serializes ordered pairs |
| shared-state | `url.searchParams` writes are reflected in `url.href` |

### url-parts
Expected result table:
```text
# name :: mode :: input :: expected
components :: web-api :: const u = new URL('https://user:pw@Example.COM:8443/a/b?q=1#f'); console.log(u.protocol, u.hostname, u.port, u.pathname, u.hash); :: https: example.com 8443 /a/b #f
default-port :: web-api :: const u = new URL('http://example.com/a'); console.log(u.port === '', u.host); :: true example.com
bad-url :: web-api :: try { new URL('nope'); } catch (e) { console.log(e.name, e instanceof TypeError); } :: TypeError true
```
Oracle: a real `URL` object exposes `protocol`, `hostname`, `port`, `pathname`,
`hash` and `href`; a scheme-less string raises a JS `TypeError`.
Status: Design complete — machine verified against gudea-webapi

### params
Expected result table:
```text
# name :: mode :: input :: expected
get-all :: web-api :: const p = new URLSearchParams('a=1&b=hello+world&a=2'); console.log(p.get('a'), p.getAll('a').join(','), p.get('b')); :: 1 1,2 hello world
append :: web-api :: const p = new URLSearchParams(); p.append('z','1'); p.append('a','2'); console.log(p.toString()); :: z=1&a=2
set :: web-api :: const p = new URLSearchParams('a=1'); p.set('a','9'); console.log(p.toString()); :: a=9
delete :: web-api :: const p = new URLSearchParams('a=1&b=2'); p.delete('a'); console.log(p.toString()); :: b=2
encoding :: web-api :: const p = new URLSearchParams(); p.append('q','a b&c'); console.log(p.toString()); :: q=a+b%26c
missing :: web-api :: const p = new URLSearchParams('a=1'); console.log(p.get('z'), p.has('z')); :: null false
keys :: web-api :: const p = new URLSearchParams('a=1&b=2'); console.log(p.keys().join(',')); :: a,b
```
Oracle: `URLSearchParams` keeps ordered pairs, decodes `+`/`%XX`, and re-encodes
with `+` for spaces; `getAll`, `set`, `append`, `delete`, `keys` and `toString`
operate on real shared state. `sort()` is not implemented by the current binding
(a `TypeError` is raised), so no conformance row claims it works.
Status: Design complete — machine verified against gudea-webapi

### shared-state
Expected result table:
```text
# name :: mode :: input :: expected
search-mutation :: web-api :: const u = new URL('https://example.com/a?x=1&y=2'); u.searchParams.delete('x'); u.searchParams.append('z','3'); console.log(u.href); :: https://example.com/a?y=2&z=3
string-caching :: web-api :: const u = new URL('https://example.com/a?a=1'); const p1 = u.searchParams; const p2 = u.searchParams; p1.set('a','9'); console.log(p2.get('a')); :: 9
```
Oracle: the cached `URLSearchParams` view shares the URL's parameter list, so a
write through one handle is visible through the other and in `href`.
Status: Design complete — machine verified against gudea-webapi
