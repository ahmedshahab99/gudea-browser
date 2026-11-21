# B09 — JavaScript Engine: Garbage Collector (Mark-Sweep First)

Blueprint for the heap and garbage collector of `gudea-javascript`:
allocation, tracing, marking, sweeping, and the root/handle discipline the
interpreter and bindings rely on. Related: [architecture.md](../architecture.md),
[b04-js-bytecode.md](b04-js-bytecode.md), [b05-js-interpreter.md](b05-js-interpreter.md),
[b06-js-scopes-closures.md](b06-js-scopes-closures.md),
[b07-js-objects-prototypes.md](b07-js-objects-prototypes.md),
[b08-js-classes.md](b08-js-classes.md).

## 1. Purpose and scope

Define a correct, simple, precise garbage collector so JS programs never
observe dangling objects and never leak unreachable ones. Phase one is a
**stop-the-world, non-moving, precise mark-sweep collector** with explicit
roots — the simplest algorithm that is provably correct and testable.
In scope: heap layout and allocation, the `Trace` protocol, root/handle
management, mark and sweep, collection triggering, heap statistics.
Out of scope (later blueprints): incremental/generational collection and
write barriers, compaction/moving, `WeakRef`/`FinalizationRegistry`
(ECMA-262; cleanup-job timing via the WHATWG HTML event loop), worker/shared
heaps (one heap per script thread, architecture.md §5), JIT interactions.

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`,
`gudea-engine`, `gudea-layout`, `gudea-network` — no `gudea-javascript`
crate exists, and a workspace search finds no mark-sweep or heap code.
Nothing described here is implemented; no measurements are claimed.

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md) rule 5, `gudea-javascript`
depends on nothing in the workspace (std only, [ADR 0004](../adr/0004-std-only-first-party.md));
DOM wrappers live in `gudea-webapi` and contribute only *roots*.

```text
crates/gudea-javascript/src/gc/
  mod.rs     public surface: Heap, GcRef<T>, allocate(), collect(), stats
  trace.rs   Trace trait, Visitor (edge enumeration)
  root.rs    RootSet, HandleScope, Handle<'scope, T> (RAII rooted refs)
  block.rs   chunked allocator: blocks, size-class free lists
  sweep.rs   mark worklist, sweep pass, allocation-trigger policy
```

## 4. Core data structures (sketches)

```rust
// Opaque Copy handle, never dereferenced outside the Heap; index-based so a
// slot table or moving GC stays possible later (b04 risk 5).
pub struct GcRef<T> { idx: u32, _tag: PhantomData<T> }
pub trait Trace { fn trace(&self, v: &mut Visitor<'_>); }

pub struct Heap {
    blocks: Vec<Block>,   // chunks of same-size cells (header + payload)
    free: Vec<FreeList>,  // one free list per size class
    mark_bits: Vec<u64>,  // side bitmap, one bit per allocated cell
    gray: Vec<GcRaw>,     // explicit mark worklist (no recursion)
    bytes_allocated: usize,
    gc_threshold: usize,  // next-collection trigger
    roots: RootSet,       // active HandleScopes, stack discipline
}
```

- **Cell header:** mark bit (mirrored in the bitmap) plus a `Trace` vtable.
- **`HandleScope`/`Handle<T>`:** RAII root registration; the VM keeps live
  registers/frame slots (b04/b05) in one scope per turn, and `gudea-webapi`
  holds DOM-wrapper objects in handles (b07: bindings own roots).
- **Interned strings/symbols (b07):** the intern table is a *strong root* in
  v0; weakening it is follow-up work (ECMA-262 symbol-identity rules).

## 5. Key algorithms

| Algorithm | Complexity | Notes |
| --- | --- | --- |
| Allocate | amortized O(1) | pop size-class free list; if over `gc_threshold`, collect first, then grow |
| Mark | O(V + E) | seed gray list from `RootSet`; pop cell, run tracer, mark/queue children; explicit worklist — deep graphs cannot overflow the Rust stack |
| Sweep | O(B + V) | one pass over all blocks; unmarked cells return to free lists; mark bits reset; no compaction in v0 |
| Trigger | O(1) check | after collection: `gc_threshold = max(minimum, bytes_live * growth_factor)`; factor tuned later with real measurements (none claimed) |

Stop-the-world and precise: the native stack is never scanned, so
correctness rests on the root discipline of §4 — every interpreter register,
exception value, and host-held object must be reachable from the `RootSet`
at a collection point. Collections occur only at allocation sites (plus
explicit `collect()` for tests), so v0 needs no safepoints.

## 6. Interfaces to neighboring subsystems

| Direction | Who | Contract |
| --- | --- | --- |
| calls GC | interpreter (b05), objects (b07), envs/upvalues (b06), classes (b08) | `Heap::allocate(...) -> GcRef<T>`; `Trace` for `Value`, `JsObject`, `Shape`, `Env`, upvalue cells, private-element tables (b08) |
| called by | `gudea-webapi` (planned) | long-lived roots via `HandleScope`; never stores raw `GcRef` across calls unhandled |
| calls out | nothing in the workspace | std-only; no DOM dependency (ADR 0001 rule 5) |
| host hooks | job queue / realm (b04 `HostHooks`) | realm intrinsics are permanent roots; later `FinalizationRegistry` cleanup enqueues jobs via the host (ECMA-262, WHATWG HTML event loop) |

## 7. Testing strategy

- **Unit tests:** allocation and size-class reuse; test builds expose
  `live_cells()` after `collect()` and assert exact liveness on hand-built
  graphs (cycles die, rooted chains survive); handle-scope unwind; trigger
  policy.
- **Property tests:** random allocation/edge-mutation scripts from a
  deterministic std-only PRNG, checked against a reference reachability BFS
  on a shadow graph: live cells after `collect()` must equal BFS-reachable
  cells exactly. (Third-party `proptest` only if approved by
  [dependencies.md](../dependencies.md).)
- **Spec conformance:** GC has no standalone spec; observability comes
  through **test262** (ECMA-262 conformance) once the interpreter lands.
  No pass rates are claimed here.
- **Stress:** deep recursive graphs (worklist, not stack), allocation
  storms, and a differential test that collections at every allocation site
  leave interpreter results identical to a no-GC run.

## 8. Risks and open questions

1. **Moving vs non-moving** (open in b04 risk 5, b08 risk 5): index handles
   keep both paths open, but `GcRef`'s shape must freeze before the
   interpreter lands.
2. **Hidden roots:** a cached `GcRef` not registered via `Trace` causes
   use-after-free. Defense: live-cell counters, property tests, and a debug
   mode that poisons freed cells and validates the root set before sweep.
3. **Weak intern tables:** weakening strings/symbols requires re-deriving
   identity guarantees from ECMA-262.
4. **Finalization:** ECMA-262 promises no promptness; v0 ships without
   finalizers, avoiding observable-timing entanglement with the HTML event
   loop.
5. **Threads:** per-script-thread heaps (architecture.md §5) need no
   cross-thread collection; a shared allocator would change the design.

## 9. Milestones to a first working version

1. **M1 — Heap and tracing:** blocks/free lists, cell headers,
   `Trace`/`Visitor`, `GcRef`; allocation/reuse unit tests.
2. **M2 — Roots:** `RootSet`/`HandleScope`/`Handle`, permanent realm roots;
   scope-unwind tests.
3. **M3 — Mark-sweep:** gray worklist, sweep pass, threshold policy,
   `collect()` + stats; liveness tests.
4. **M4 — Integration:** interpreter registers/frames traced; alloc-site
   triggers; no-GC-vs-GC differential test.
5. **M5 — Hardening:** property tests vs reference BFS, stress tests,
   test262 soak after M4; publish measured numbers only after real runs.
6. **Later:** weak intern table, `WeakRef`/`FinalizationRegistry`,
   incremental marking with write barriers.

Status: Planned
