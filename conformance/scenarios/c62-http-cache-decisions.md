# C62 — HTTP cache decisions (pure data table)

Scenario kind: cache

Oracle: the real `gudea_network::cache` functions. Every row is executed against
the engine. Time is **injected** (`UNIX_EPOCH + N seconds`); nothing reads the
wall clock. A wrong expected value is a hard failure. This is the documented
RFC 9111 subset only — no heuristic freshness, no `Vary`, no shared-cache
directives.

Table notation: `name :: mode :: input :: expected`.
* `cache-control`: input is one `Cache-Control` field value; expected is
  `max-age=N/no-store/no-cache/must-revalidate` in that fixed order (`none` when
  nothing is set).
* `cache-lifetime`, `cache-age`, `cache-lookup`: input is
  `headers|received_secs|now_secs`. `headers` is `Name=Value;Name=Value` (a `-`
  means no stored entry, valid for `cache-lookup`). Expected for `cache-lifetime`
  is seconds or `none`; for `cache-age` it is seconds; for `cache-lookup` it is
  the `Lookup` variant name.

| Section | Property |
|---|---|
| directives | parsing and merging `Cache-Control` |
| freshness | lifetime and current-age arithmetic |
| lookup | the Miss / Hit / Revalidate / StaleAllowed decision table |

### directives
Expected result table:
```text
# name :: mode :: input :: expected
max-age-only :: cache-control :: max-age=100 :: max-age=100
all-supported :: cache-control :: max-age=60, no-store, no-cache, must-revalidate :: max-age=60/no-store/no-cache/must-revalidate
case-insensitive :: cache-control :: MAX-AGE=120, No-Store :: max-age=120/no-store
unknown-ignored :: cache-control :: s-maxage=99, private, max-age=-5 :: none
later-valid-wins :: cache-control :: max-age=nope, max-age=30 :: max-age=30
quoted-comma :: cache-control :: no-cache="Set-Cookie, Authorization", max-age="45" :: max-age=45/no-cache
qualified-no-cache :: cache-control :: no-cache="field" :: no-cache
```
Oracle: unknown/invalid directives are ignored; directive names are ASCII case
insensitive; a later valid `max-age` overrides an earlier invalid one; commas
inside quoted strings do not split directives; the qualified `no-cache="field"`
form is treated as plain `no-cache` (documented simplification).
Status: Design complete — machine verified against gudea-network

### freshness
Expected result table:
```text
# name :: mode :: input :: expected
max-age-lifetime :: cache-lifetime :: Cache-Control=max-age=100|1000|1000 :: 100
expires-lifetime :: cache-lifetime :: Date=Wed, 21 Oct 2015 07:28:00 GMT;Expires=Wed, 21 Oct 2015 07:38:00 GMT|1000|1000 :: 600
no-cache-zero-lifetime :: cache-lifetime :: Cache-Control=max-age=100, no-cache|1000|1000 :: 0
no-explicit-freshness :: cache-lifetime :: Last-Modified=Wed, 21 Oct 2015 07:28:00 GMT|1000|1000 :: none
resident-age :: cache-age :: Cache-Control=max-age=100|1000|1010 :: 10
age-header-wins :: cache-age :: Cache-Control=max-age=100;Age=20|1000|1000 :: 20
age-plus-resident :: cache-age :: Cache-Control=max-age=100;Age=20|1000|1010 :: 30
future-date-age-wins :: cache-age :: Cache-Control=max-age=100;Age=5;Date=Wed, 21 Oct 2015 07:28:00 GMT|1000|1000 :: 5
```
Oracle: `max-age` wins over `Expires`; `Expires - Date` supplies the lifetime
when `max-age` is absent; `no-cache` forces a zero lifetime; with no explicit
freshness the entry is stale (never guessed fresh). Current age is
`max(0, received - Date)` vs the `Age` header, plus resident time at `now`.
Status: Design complete — machine verified against gudea-network

### lookup
Expected result table:
```text
# name :: mode :: input :: expected
no-entry-is-miss :: cache-lookup :: -|1000|1000 :: Miss
fresh-hit :: cache-lookup :: Cache-Control=max-age=100|1000|1001 :: Hit
boundary-is-stale :: cache-lookup :: Cache-Control=max-age=10|1000|1010 :: StaleAllowed
stale-may-be-served :: cache-lookup :: Cache-Control=max-age=5|1000|1010 :: StaleAllowed
must-revalidate :: cache-lookup :: Cache-Control=max-age=5, must-revalidate|1000|1010 :: Revalidate
no-cache-revalidates :: cache-lookup :: Cache-Control=max-age=100, no-cache|1000|1000 :: Revalidate
no-store-is-miss :: cache-lookup :: Cache-Control=max-age=100, no-store|1000|1000 :: Miss
no-store-high-age :: cache-lookup :: Cache-Control=no-store;Age=9999|1000|9999 :: Miss
```
Oracle: freshness is strict (`age < lifetime`); a stale entry with
`must-revalidate` or `no-cache` requires revalidation, otherwise a stale copy
*may* be served (`StaleAllowed`); `no-store` is always a miss, even with a high
`Age` header.
Status: Design complete — machine verified against gudea-network
