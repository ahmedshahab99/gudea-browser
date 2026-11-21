# B17 — JavaScript Engine: Typed Arrays and ArrayBuffer

## 1. Purpose and scope

Blueprint for binary data in the JS engine: `ArrayBuffer`, `DataView`, the nine
`TypedArray` constructors (`Int8Array` … `Float64Array`, `BigInt64Array`,
`BigUint64Array`), and the integer-indexed exotic object model behind them.
Semantics follow the *ECMAScript Language Specification* (ECMA-262) clauses
*ArrayBuffer Objects*, *DataView Objects*, and *The %TypedArray% Intrinsic
Object*; TC39 `test262` is the acceptance oracle. Cross-cutting contracts
reference WHATWG HTML (Structured Serialize/Transfer: ArrayBuffers are
transferable) and RFC 6455 (WebSocket binary frames carry ArrayBuffer
payloads). In scope: backing stores, view construction, element access,
`%TypedArray%.prototype`, `DataView`, detach semantics. Out of scope:
`SharedArrayBuffer`/`Atomics` (needs B10 workers + memory model) and DOM/WebGL/
`Blob` surfaces (`gudea-webapi`).

## 2. Current status

**Planned.** Verified 2026-11-20: no `gudea-javascript` crate exists (`crates/`
holds `gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`,
`gudea-engine`, `gudea-layout`, `gudea-network`), and grep finds no
`TypedArray|ArrayBuffer|DataView` implementation — only out-of-scope notes in
[b14-js-collections.md](b14-js-collections.md) and the integer-indexed exotic
placeholder in [b07-js-objects-prototypes.md](b07-js-objects-prototypes.md).
Builds on B04/B05/B07/B09 (Planned or partial).

## 3. Proposed crate/module layout

In the future `gudea-javascript` crate (ADR 0001/0004: std-only, no workspace
deps; per architecture.md §1.3 it never depends on `gudea-dom`):

```text
crates/gudea-javascript/src/
  builtin/    array_buffer.rs  %ArrayBuffer% + prototype (byteLength, slice)
              data_view.rs     %DataView% + get*/set*
              typed_array.rs   %TypedArray%, nine aliases, prototype
  typedarray/ buffer.rs        ArrayBufferData backing store, detach
              view.rs          TypedArrayView, DataView state, conversions
              exotic.rs        integer-indexed exotic internal methods
```

## 4. Core data structures

```rust
pub struct ArrayBufferData {
    storage: Vec<u8>,               // zeroed backing block
    max_byte_length: Option<usize>, // reserved for resizable buffers (§8.2)
    detached: bool,
}
pub enum TaKind { I8, U8, U8C, I16, U16, I32, U32, F32, F64, BigI64, BigU64 }
pub struct TypedArrayView {
    buffer: Gc<ArrayBufferData>,    // views keep buffers alive
    byte_offset: usize,
    byte_length: usize,
    array_length: usize,            // element count
    kind: TaKind,
}
// Exotic object = B07 JsObject (ObjectKind::IntegerIndexed) wrapping the view;
// named properties live in a side property map. DataViewState =
// { buffer, byte_offset, byte_length }.
```

Canonical numeric index rules gate the exotic path: `"0"` is an index, `"01"`
is not, `-0` normalizes to `"0"`. Element conversion follows the spec's
element-size table (`ToNumber`/`ToBigInt`, wrap on write).

## 5. Key algorithms

| Algorithm | Work | Complexity |
| --- | --- | --- |
| Element `[[Get]]`/`[[Set]]`, valid index, attached | direct access at `byte_offset + i*size` | O(1) |
| Out-of-bounds index | get → `undefined`; set → no-op (no prototype fallback) | O(1) |
| `[[DefineOwnProperty]]` on integer index | TypeError for accessor/non-writable; names fall to side map | O(1) |
| `DataView` get/set | bounds check (else RangeError), `from_le_bytes`/`from_be_bytes` | O(1) |
| `subarray` | new view sharing buffer | O(1) |
| `slice`, `set` | copy; `set` uses the spec's clone-then-copy when regions alias | O(n) |
| `sort` | extract, compare, write back; re-check detach after callback | O(n log n) |
| Detach during user code | re-check `detached` before each element access; TypeError | O(1)/access |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `vm/` (B04/B05) | caller | `GetElem`/`SetElem` fast paths hit the exotic methods |
| `object/` (B07) | base | exotic internal methods; named props on the ordinary side map |
| `gc/` (B09) | owner | backing blocks are GC payloads traced via `ArrayBufferData`; detach drops storage early |
| `realm.rs` (B07) | installer | registers `%ArrayBuffer%`, `%DataView%`, `%TypedArray%`, nine constructors |
| `gudea-webapi` | caller | Fetch `arrayBuffer()`, WebSocket `binaryType`, Canvas `ImageData`, structured clone/transfer (WHATWG HTML) — public APIs only |
| B10 / workers | future | `SharedArrayBuffer`/`Atomics` with the agent-cluster memory model |

## 7. Testing strategy

- **Unit tests:** `ToIndex` clamping, byteOffset/length alignment, OOB access,
  detach-then-access, `DataView` bounds and both endiannesses, BigInt kinds,
  overlapping `set`, `subarray`/`slice` edge cases (empty ranges, truncation).
- **Spec conformance:** `test262` `built-ins/ArrayBuffer`, `DataView`,
  `TypedArray` suites via the B07 harness; raw pass/fail counts only, no
  unmeasured percentages.
- **Property tests:** std-only deterministic-PRNG harness (external property
  crates violate ADR 0004): `set(x)` then indexed `get` round-trips modulo
  element wrapping; overlap `set` equals a naive clone-then-copy model; every
  bounds violation throws RangeError and never reads outside `storage`.

## 8. Risks and open questions

1. **Detach mid-operation:** constructors and callback methods (`sort`, `set`)
   can run user code that detaches; follow the spec's check-after-steps order.
2. **Resizable ArrayBuffers** (ECMA-2024 `maxByteLength`/`resize`): defer from
   v1? Default: yes — but keep the field so the storage type stays stable.
3. **`SharedArrayBuffer`/`Atomics`:** blocked on B10 threading and a memory
   model; cross-origin isolation stays a `gudea-webapi`/network concern.
4. **Zero-`unsafe` policy:** typed access via safe chunked
   `to_le_bytes`/`from_le_bytes`; any later unsafe optimization needs an ADR.
5. **Huge allocations:** `new ArrayBuffer(2**32)` must raise RangeError
   (`AllocateArrayBuffer` failure), never abort the process.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `ArrayBufferData` + `%ArrayBuffer%` (constructor, `byteLength`, `slice`, detach) |
| M2 | Integer-indexed exotic + nine constructors + element get/set via interpreter fast paths |
| M3 | `%TypedArray%.prototype`: `subarray`, `set`, `slice`, iteration, search/copy, species |
| M4 | `%DataView%`, endianness-correct for all widths |
| M5 | `test262` ArrayBuffer/DataView/TypedArray suites run; failures triaged by raw count |
| M6 | Follow-ups: resizable buffers; `SharedArrayBuffer`/`Atomics` with B10 |

Status: Planned
