# B16 — JavaScript engine: Date and temporal groundwork

Design blueprint for the date/time layer of `gudea-javascript`. Nothing
described here exists yet.

## 1. Purpose and scope

Internal date/time machinery for the JS engine: the ECMA-262 time-value model,
civil (calendar) arithmetic, time-zone offset resolution, Date
parsing/formatting, and groundwork types a future Temporal implementation
(TC39 Temporal proposal, the intended successor to `Date`) can build on.

In scope: `Date` semantics (ECMA-262 "Numbers and Dates" clause), ISO 8601 /
RFC 3339 parsing, legacy `Date.parse` fallback formats, tzdata offset lookup
(TZif, RFC 8536), UTC formatting, `[[DateValue]]` plumbing. Out of scope:
ECMA-402 `Intl` locale formatting (`toLocale*String` gets a fixed-English
fallback and a documented deviation), timer scheduling (`gudea-webapi` timers
use a monotonic clock per W3C High Resolution Time), and the full Temporal
surface.

## 2. Current status

**Planned.** Verified 2026-11-20: `crates/gudea-javascript/` does not exist
(present crates: `gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`,
`gudea-tests`, `gudea-engine`, `gudea-layout`, `gudea-network`); grep over
`crates/` finds no date/time/temporal code.

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md) and
[architecture.md](../architecture.md) §1.3: the JS engine must not depend on
the DOM; dependencies point downward only. Primary home, in the planned
`gudea-javascript` crate:

```text
crates/gudea-javascript/src/temporal/
  mod.rs        public surface         parse.rs   ISO 8601/RFC 3339 + legacy
  time_value.rs TimeValue, TimeClip    format.rs  toISOString/toUTCString/…
  civil.rs      fields; MakeDay/Date   duration.rs  Temporal groundwork units
  convert.rs    civil<->days (O(1))    date_object.rs  [[DateValue]] hook
  tz.rs         TimeZone, TZif (RFC 8536) reader, offset cache
```

Extraction path: when `gudea-network` needs HTTP-date (RFC 9110 IMF-fixdate)
and cookie expiry (RFC 6265) parsing, move the pure modules into a std-only
leaf crate `gudea-time` (like `gudea-dom`, zero first-party deps):
`gudea-javascript` -> `gudea-time` <- `gudea-network`. Never let
`gudea-network` depend on `gudea-javascript`.

## 4. Core data structures

```rust
pub struct TimeValue(pub f64);   // ECMA-262 time value: ms since epoch;
                                 // NaN = invalid ([[DateValue]]); +/-8.64e15
pub struct CivilDateTime { year: i32, month: u8, day: u8,
                           hour: u8, minute: u8, second: u8, ms: u16 }
pub enum TimeZone { Utc, FixedOffset(i32 /* minutes */), Iana(TzId) }
pub struct TzDatabase { zones: Vec<TzIfZone>, offset_cache: OffsetCache }
```

`TimeValue` keeps the spec's f64 semantics (NaN propagation, year 0-99 maps to
1900+y) instead of hiding them behind `i64`. A JS `Date` holds one
`TimeValue`; `get*`/`set*` project through `civil`/`tz`. `duration.rs` splits
calendar units (`years, months, weeks, days`) from clock units
(`hours...ms`) — the split Temporal requires — and stays internal until
Temporal is scheduled.

## 5. Key algorithms

| Algorithm | Basis | Complexity |
| --- | --- | --- |
| `days_from_civil` / `civil_from_days` | closed-form era-based integer arithmetic, MakeDay/MakeDate shape | O(1) |
| `TimeClip` | NaN outside +/-8.64e15 ms; truncate fractional ms | O(1) |
| local offset lookup | binary search the zone's TZif transition table (RFC 8536), then cache | O(log T) then O(1); T = transitions per zone (low hundreds) |
| ISO 8601 / RFC 3339 parse | hand-rolled single-pass scanner (no regex dependency) | O(n) |
| legacy `Date.parse` | scanner over RFC 2822/5322-style and common variants | O(n) per candidate |
| formatting (`toISOString`, ...) | fixed-width integer formatting | O(1) |
| constructor overloads | 1-7-arg MakeDate path; 2-arg year mapping | O(1) |
| DST gap/fold | earlier offset for ambiguous local times | O(log T) |

Wall-clock work is pure over `(TimeValue, TimeZone, TzDatabase)`; the system
clock is read only at the API edge (`Date.now`, `new Date()`) through an
injected clock.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| called by | `gudea-javascript` builtins | `Date` ctor, `now`, `parse`, `Date.prototype.*`; `date_object.rs` owns `[[DateValue]]` |
| called by | `gudea-webapi` (planned) | wall-clock timestamps only; timers use a monotonic clock (W3C HR-Time) |
| called by | `gudea-network` (post-extraction) | HTTP-date (RFC 9110), cookie expiry (RFC 6265) |
| calls | `std::time::SystemTime` / `gudea-platform` (planned) | host wall clock, host time-zone name, tzdata load path |
| calls | nothing else | std-only; **no DOM dependency** (rule 5) |

## 7. Testing strategy

- Unit tests: civil<->epoch round trips (leap years, month lengths), year
  0-99 mapping, `TimeClip` at exactly +/-8.64e15, MakeDay spillover, padding.
- Spec conformance: test262 (ECMA-262 suite) `built-ins/Date` once the builtin
  layer exists; rule 5 keeps the engine testable without the DOM. Legacy
  `Date.parse` is implementation-defined — pin our subset with our own
  fixtures and document the supported grammar.
- Property tests: `civil_from_days(days_from_civil(d)) == d` over wide ranges;
  `parse(format(t)) == t` for UTC-anchored values; cached vs. uncached offset
  equality (tooling subject to `dependencies.md` approval).
- TZ fixtures: frozen TZif dataset covering spring-forward gaps, fall-back
  folds, +05:30 and +05:45 offsets; tests never read host zoneinfo or the real
  clock.

## 8. Risks and open questions

1. tzdata supply: bundled TZif snapshot (IANA database) vs. OS zoneinfo —
   freshness, size, update flow.
2. `Date.parse` divergence: engines disagree on legacy formats; pick and
   document a subset.
3. Temporal churn: the proposal's shape has changed over its lifetime; verify
   its current stage and design before fixing names.
4. ECMA-402 scope creep: the fixed-English `toLocale*String` fallback must be
   a documented, test-visible deviation.
5. f64 time values: mixing `i64` internals with the f64 API invites rounding
   bugs; follow TimeClip exactly.
6. Clock discipline: a stray `SystemTime::now()` outside the injected edge
   makes tests flaky under clock skew.

## 9. Milestones to a first working version

| Milestone | Deliverable | Exit criterion |
| --- | --- | --- |
| M1 | `time_value.rs`, `civil.rs`, `convert.rs` | arithmetic unit + property tests pass |
| M2 | `parse.rs`, `format.rs` (UTC only) | ISO 8601/RFC 3339 round-trip tests pass |
| M3 | `tz.rs`: TZif reader, offsets, cache | DST gap/fold fixture tests pass |
| M4 | `date_object.rs` + builtin wiring | ctor overloads, `now`, `parse`, `get*`/`set*` green on the claimed test262 Date subset |
| M5 | `duration.rs` groundwork + Temporal notes | design reviewed; no Temporal surface shipped |

Status: Design complete
