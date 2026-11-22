# C101 — Networking contract: cache, HTTPS-first and DNS decisions

Scenario kind: network-decision

Oracle: the real pure decision APIs in `gudea-network`. `cache-*` rows use a
real `StoredResponse` with caller-injected times (no wall clock); `https-*`
rows use the real `https_first` decision helpers; `hosts-lookup`/`dns-cache`/
`dns-resolve` rows use the real `HostsFile`, `DnsCache` and `Resolver` with an
injected system lookup (no socket or OS resolver). Every row calls a real
engine API and a wrong expected value is a hard failure.

Table notation (see c61/c62/c92 for the full DSL):

* `https-decision`: `mode;url;attempt` → `Action/Reason`.
* `https-rewrite` / `local-host`: `url` / `host` → value.
* `cache-control`: header value → `max-age=N/...` digest.
* `cache-lifetime` / `cache-age` / `cache-lookup`: `headers|received|now`.
* `hosts-lookup`: `lines~query` → `addrs=...;canonical=...;len=...`.
* `dns-cache`: `capacity|ops` → one digest per operation.
* `dns-resolve`: `lines|system_map|queries` → `source/addrs/terminal` per query.

| Section | Decision property |
|---|---|
| https-first | mode × attempt table, exemptions, pure helpers |
| cache | RFC 9111 freshness, age and lookup decisions |
| dns | hosts precedence, TTL/LRU cache, resolver order |

### https-first
Expected result table:
```text
# name :: mode :: input :: expected
optional-upgrade :: https-decision :: optional;http://example.com/a;initial :: Https/Upgrade
optional-connect-fallback :: https-decision :: optional;http://example.com/a;connect-failed :: Http/ConnectFailureFallback
optional-nonconnect-fails-closed :: https-decision :: optional;http://example.com/a;non-connect-failure :: FailClosed/NoFallback
always-never-falls-back :: https-decision :: always;http://example.com/a;connect-failed :: FailClosed/NoFallback
disabled-never-upgrades :: https-decision :: disabled;http://example.com/a;initial :: Http/PolicyDisabled
explicit-https :: https-decision :: always;https://example.com/a;connect-failed :: Https/AlreadySecure
localhost-exempt :: https-decision :: always;http://localhost:8080/a;initial :: Http/LocalhostExempt
lookalike-upgraded :: https-decision :: always;http://localhost.example.com/x;initial :: Https/Upgrade
unsupported-scheme :: https-decision :: always;ftp://example.com/a;initial :: Unchanged/UnsupportedScheme
rewrite-preserves-authority :: https-rewrite :: HTTP://User:pass@Example.COM:8080/a/b?x=1#f :: https://User:pass@Example.COM:8080/a/b?x=1#f
rewrite-https-none :: https-rewrite :: https://example.com/a :: none
local-host-case :: local-host :: LOCALHOST :: true
local-host-lookalike :: local-host :: localhost.example.com :: false
```
Oracle: Optional upgrades and falls back only on a connect failure; Always
fails closed; Disabled never upgrades. Explicit HTTPS, loopback and unsupported
schemes are evaluated before the mode. `rewrite_to_https` changes only the
scheme; `is_local_host` is ASCII-case insensitive and excludes lookalikes.
Status: Design complete — machine verified against gudea-network

### cache
Expected result table:
```text
# name :: mode :: input :: expected
directives :: cache-control :: max-age=60, no-store, no-cache, must-revalidate :: max-age=60/no-store/no-cache/must-revalidate
unknown-directives-ignored :: cache-control :: s-maxage=99, private, max-age=-5 :: none
lifetime-max-age :: cache-lifetime :: Cache-Control=max-age=100|1000|1000 :: 100
lifetime-no-cache-zero :: cache-lifetime :: Cache-Control=max-age=100, no-cache|1000|1000 :: 0
age-resident :: cache-age :: Cache-Control=max-age=100|1000|1010 :: 10
age-header-plus-resident :: cache-age :: Cache-Control=max-age=100;Age=20|1000|1010 :: 30
miss-without-entry :: cache-lookup :: -|1000|1000 :: Miss
fresh-hit :: cache-lookup :: Cache-Control=max-age=100|1000|1001 :: Hit
stale-allowed :: cache-lookup :: Cache-Control=max-age=5|1000|1010 :: StaleAllowed
must-revalidate :: cache-lookup :: Cache-Control=max-age=5, must-revalidate|1000|1010 :: Revalidate
no-store-always-miss :: cache-lookup :: Cache-Control=no-store;Age=9999|1000|9999 :: Miss
```
Oracle: unknown or invalid directives are ignored; `no-cache` forces a zero
freshness lifetime; current age is the `Age` header plus resident time; lookup
uses strict `age < lifetime`, with `must-revalidate`/`no-cache` upgrading a
stale entry to `Revalidate` and `no-store` always a miss.
Status: Design complete — machine verified against gudea-network

### dns
Expected result table:
```text
# name :: mode :: input :: expected
hosts-merge :: hosts-lookup :: 127.0.0.1 localhost www~10.0.0.1 localhost~# comment~bad.line|localhost :: addrs=127.0.0.1,10.0.0.1;canonical=localhost;len=1
hosts-alias :: hosts-lookup :: 127.0.0.1 alpha.test alias.test~192.168.1.2 ALIAS.TEST|alias.test :: addrs=127.0.0.1,192.168.1.2;canonical=alpha.test;len=1
cache-ttl-expiry :: dns-cache :: 2|put(a.test,1.2.3.4,60,0);get(a.test,10);get(a.test,61) :: put//-;get/pos/1.2.3.4/-;get/expired
cache-lru :: dns-cache :: 1|put(a.test,1.2.3.4,60,0);put(b.test,5.6.7.8,60,1);get(a.test,2);len :: put//-;put//a.test;get/miss;len/1
cache-negative :: dns-cache :: 2|putneg(gone.test,not-found,30,0);get(gone.test,10) :: putneg//-;get/neg/not-found
resolver-precedence :: dns-resolve :: 127.0.0.1 local.test|remote.test=8.8.8.8|local.test@0;remote.test@0;remote.test@1;127.0.0.9@0;missing.test@0 :: hosts/127.0.0.1/local.test;system/8.8.8.8/remote.test;cache/8.8.8.8/remote.test;literal/127.0.0.9/127.0.0.9;err/not-found/system
```
Oracle: hosts names are normalised and aliases merged; a zero TTL or capacity
stores nothing and LRU eviction is deterministic; resolution order is IP
literal → hosts → cache → injected system, with negative results typed.
Status: Design complete — machine verified against gudea-network
