# C92 — DNS hosts and cache decisions

Scenario kind: dns

Oracle: the real first-party DNS facade in `gudea-network::dns`: `HostsFile`
(parse + case-insensitive lookup), `DnsCache` (positive/negative answers, TTL,
LRU eviction) and `Resolver` (hosts → cache → injected system lookup). All time
is caller-supplied and the final system lookup is an injected closure, so no
socket, OS resolver or wall clock is consulted. A wrong expected value is a hard
failure.

Table notation:
* `hosts-lookup`: `lines|query` → `addrs=<comma list|none>;canonical=<name|none>;len=<entries>`,
  where `~` separates hosts-file lines.
* `dns-cache`: `capacity|ops` → one result per op. Ops are `;`-separated:
  `put(name,ip,ttl,now)`, `putneg(name,not-found|no-addresses,ttl,now)`,
  `get(name,now)`, `peek(name,now)`, `evict(now)`, `len`. Times are seconds from
  the UNIX epoch.
* `dns-resolve`: `lines|system_map|queries` → `source/addrs/terminal` or
  `err/<reason>` per query. `system_map` is `name=ip;...`; queries are
  `name@now;...`.

| Section | Property |
|---|---|
| hosts | comments, malformed lines, aliases, case-insensitive merge |
| cache | positive/negative hits, TTL expiry, zero TTL, LRU eviction |
| resolver | literal → hosts → cache → system precedence |

### hosts
Expected result table:
```text
# name :: mode :: input :: expected
merge-and-skip :: hosts-lookup :: 127.0.0.1 localhost www~10.0.0.1 localhost~# comment~bad.line|localhost :: addrs=127.0.0.1,10.0.0.1;canonical=localhost;len=1
alias-lookup :: hosts-lookup :: 127.0.0.1 alpha.test alias.test~192.168.1.2 ALIAS.TEST|alias.test :: addrs=127.0.0.1,192.168.1.2;canonical=alpha.test;len=1
case-and-fqdn :: hosts-lookup :: 10.0.0.1 a.test~10.0.0.2 a.test|A.TEST. :: addrs=10.0.0.1,10.0.0.2;canonical=a.test;len=1
unknown :: hosts-lookup :: 127.0.0.1 known.test|missing.test :: addrs=none;canonical=none;len=1
```
Oracle: names are normalized (trimmed, trailing dot dropped, lowercased) for
lookup; repeated names merge addresses in first-seen order; malformed lines are
skipped.
Status: Design complete — machine verified against gudea-network

### cache
Expected result table:
```text
# name :: mode :: input :: expected
ttl-expiry :: dns-cache :: 2|put(a.test,1.2.3.4,60,0);get(a.test,10);get(a.test,61) :: put//-;get/pos/1.2.3.4/-;get/expired
lru-eviction :: dns-cache :: 1|put(a.test,1.2.3.4,60,0);put(b.test,5.6.7.8,60,1);get(a.test,2);len :: put//-;put//a.test;get/miss;len/1
negative :: dns-cache :: 2|putneg(gone.test,not-found,30,0);get(gone.test,10);get(gone.test,31) :: putneg//-;get/neg/not-found;get/expired
recency :: dns-cache :: 1|put(a.test,1.2.3.4,60,0);put(b.test,5.6.7.8,60,1);get(a.test,2);put(c.test,9.9.9.9,60,3);get(b.test,4) :: put//-;put//a.test;get/miss;put//b.test;get/miss
zero-capacity :: dns-cache :: 0|put(a.test,1.2.3.4,60,0);len :: put//-;len/0
zero-ttl :: dns-cache :: 2|put(a.test,1.2.3.4,0,0);len :: put//-;len/0
```
Oracle: a TTL of zero and capacity zero store nothing; `get` removes an expired
entry; at capacity the least-recently-used key is evicted using a monotonic
operation counter, so recency updates on reads are deterministic.
Status: Design complete — machine verified against gudea-network

### resolver
Expected result table:
```text
# name :: mode :: input :: expected
precedence :: dns-resolve :: 127.0.0.1 local.test|remote.test=8.8.8.8|local.test@0;remote.test@0;remote.test@1;127.0.0.9@0;missing.test@0 :: hosts/127.0.0.1/local.test;system/8.8.8.8/remote.test;cache/8.8.8.8/remote.test;literal/127.0.0.9/127.0.0.9;err/not-found/system
injected-system :: dns-resolve :: |alias.test=203.0.113.5;target.test=203.0.113.9|alias.test@0 :: system/203.0.113.5/alias.test
```
Oracle: IP literals need no lookup; a hosts hit wins over the injected system
answer; a system answer is cached so the second query reports `cache`; a name
absent everywhere yields a typed not-found error.
Status: Design complete — machine verified against gudea-network
