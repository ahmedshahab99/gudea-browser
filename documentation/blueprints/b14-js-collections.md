# B14 — JavaScript Engine: Array, Map, Set, WeakMap and WeakSet

## 1. Purpose and scope

Implementation blueprint for the built-in collections: the `Array` exotic object
and its prototype methods, plus `Map`, `Set`, `WeakMap`, `WeakSet`. Semantics
follow the *ECMAScript Language Specification* (ECMA-262), clauses *Indexed
Collections* and *Keyed Collections*; TC39 `test262` is the acceptance oracle.
In scope: element storage and the `length` invariant, iteration protocols,
`SameValueZero` equality, insertion-order iteration, weak-key GC handling. Out
of scope: `ArrayBuffer`/TypedArrays, `WeakRef`/`FinalizationRegistry` (B09),
DOM/Web API surfaces (`gudea-webapi`).

## 2. Current status

**Planned.** Verified 2026-11-20: no `gudea-javascript` crate exists (crates are
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`,
`gudea-engine`, `gudea-layout`, `gudea-network`) and grep finds no
`WeakMap|WeakSet|struct Array|JsMap|JsSet`. Builds on B04 (bytecode), B05
(interpreter), B07 (objects), B09 (GC) — themselves Planned/partial.

## 3. Proposed crate/module layout

Code lives in the future `gudea-javascript` crate (ADR 0001/0004: no workspace
deps, std-only; own ordered map, no `indexmap`):

```text
crates/gudea-javascript/src/
  builtin/  array.rs, array_prot.rs, map.rs, set.rs, weak.rs
            (%Array%, %Map%, %Set%, %WeakMap%, %WeakSet% + iterator prototypes;
             array.rs owns ArrayCreate/ArraySetLength and exotic methods)
  collections/  ordered.rs  OrderedMap: HashMap<K, u32> + Vec<Entry>, tombstones
                elements.rs ElementStorage: dense Vec<Value> | sparse HashMap
```

## 4. Core data structures

```rust
pub enum ElementStorage {
    Dense { elems: Vec<Value> },                     // packed 0..len-1
    Sparse { map: HashMap<u32, Value>, len: u64 },   // holes / huge indices
}
// Array = B07 JsObject (ObjectKind::Array) + ElementStorage.
// length: u64 clamped to 2^32-1; array index iff 0 <= i < 2^32-1.

pub struct OrderedMap<K> {
    index: HashMap<K, u32>,           // key -> slot
    entries: Vec<Option<(K, Value)>>, // None = tombstone
    live: u32,
}
// WeakEntries: HashMap<Gc<JsObject>, Value>; keys held weakly; the GC clears
// slots whose key died (see 8.1).
```

## 5. Key algorithms

| Algorithm | Work | Complexity |
| --- | --- | --- |
| Array exotic `[[DefineOwnProperty]]` | grow `length` iff new index ≥ current; strict throw on non-writable `length`; promote to `Sparse` past a density threshold | O(1) amort.; O(n) promote |
| `length` setter | `[[Delete]]` every element ≥ new length, honoring prototype accessors | O(deleted) |
| `Map`/`Set` `set`/`add` | `SameValueZero` (`NaN`≡`NaN`, `+0`≡`-0`); append or overwrite | O(1) avg |
| `delete` | tombstone; compact at >50% tombstones | O(1) amort. |
| Iteration / `forEach` | cursor over `entries` skipping tombstones; spec iterated-collection records govern delete-during-iteration | O(n) |
| `Array.prototype` methods | exact `HasProperty`/`Get`/`Set` steps (holes skipped); `ArraySpeciesCreate` for results | O(n); `sort` O(n log n) |
| Weak lookup | slot map; GC weak phase clears dead keys | O(1) |

Rules: delete-then-re-add moves a key to the end of order; dense→sparse
promotion bounds memory for `a[1e9] = 1`; iterators are the spec's Array/Map/Set
Iterator records (`%ArrayIteratorPrototype%` etc.).

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `vm/` (B04/B05) | caller | `GetElem`/`SetElem` fast paths; array literals build `%Array%` |
| `object/` (B07) | base | exotic `[[DefineOwnProperty]]`/`[[Delete]]`/`[[OwnPropertyKeys]]`; integer keys enumerate first |
| `gc/` (B09) | owner | values traced normally; weak key slots for WeakMap/WeakSet |
| `realm.rs` (B07) | installer | registers the five intrinsics + iterator prototypes |
| B10, `gudea-webapi` | callers | `Symbol.iterator` for iterable constructors and API sequence args |

## 7. Testing strategy

- **Unit tests:** hole handling (`[,,1].map` skips holes), `length` edge cases
  (non-writable, shrink deletes, descriptor setter), `SameValueZero`, order
  after delete/re-add.
- **Spec conformance:** `test262` built-ins/Array, Map, Set, WeakMap, WeakSet
  suites via the B07 M5 harness; raw counts only, no unmeasured percentages.
- **Property tests:** std-only deterministic-PRNG harness (external property
  crates violate ADR 0004): `a.length` ≥ largest defined index + 1 after any
  mutation; `map.size` = enumerated count; order stable under interleaved
  set/delete; weak entries unobservable after forced GC of the key.
- **GC interplay:** allocations across B09's collection threshold catch untraced
  values or accidental strong refs to weak keys.

## 8. Risks and open questions

1. **Weak semantics:** values must not keep keys alive (ephemeron-like). If B09
   lacks ephemeron/weak processing, WeakMap values must at least be cleared with
   their key; true ephemerons are an open question for B09.
2. **`length` semantics:** `ArraySetLength` must route through `[[Delete]]` and
   handle configurable trailing elements and prototype accessors.
3. **Dense/sparse threshold** needs measurement once the interpreter runs; no
   numbers are claimed here.
4. **Spec drift:** later additions (`Map.groupBy`, Iterator Helpers) become
   follow-up milestones, not silent test262 skips.
5. **Open:** do WeakMap/WeakSet accept registered symbols as keys (TC39
   *Symbols as WeakMap keys* proposal) in v1? Default: no, pending the
   ECMA-262 edition pin from B01/B02.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `ElementStorage` + array exotic `length` invariant and index internal methods |
| M2 | `Array.prototype` core methods + `%ArrayIteratorPrototype%`; literals wired through the interpreter |
| M3 | `OrderedMap` with tombstones/compaction; property tests green |
| M4 | `%Map%`/`%Set%`: iterable constructors, `forEach`, iterators |
| M5 | `%WeakMap%`/`%WeakSet%` + GC weak-slot processing (needs B09) |
| M6 | `test262` runs the four suites; failures triaged with raw counts |

Status: Planned
