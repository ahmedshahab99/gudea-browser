# ADR 0002: Arena DOM — `NodeId` indices instead of `Rc<RefCell<Node>>`

- **Status:** Accepted (implemented in `gudea-dom`)
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team

## Context

The DOM is a mutable tree of nodes with parent and child links — a classic
double-linked structure. The idiomatic Rust encoding, `Rc<RefCell<Node>>` with
`Weak` back-pointers, has well-known costs: runtime borrow-checking that can
panic under re-entrancy (common in event-driven DOM code), reference cycles
that leak unless every back-pointer is `Weak`, poor locality (pointer chasing
across the heap), and pervasive `clone()` noise. Browser DOMs are hot data
structures traversed by parsing, layout, and serialization; both safety and
locality matter.

## Decision

Use an **arena** (`Vec<Node>`) inside `Document`, with nodes addressed by a
copyable `NodeId(u32)` index. Parent/child relationships are stored as
`Option<NodeId>` and `Vec<NodeId>`. Mutation methods (`append_child`,
`insert_before`, `remove_child`, `detach`) validate ids and **reject cycles**
(`DomError::WouldCreateCycle`) by walking the ancestor chain. Lookups return
borrowed references scoped to `&self`/`&mut self` borrows of the document.

## Consequences

- **No `Rc`/`RefCell`, no runtime borrow panics, no reference cycles.**
  Memory safety is structural: a `NodeId` is just an index and cannot outlive
  the arena meaningfully (invalid ids are reported as `DomError::UnknownNode`).
- **Deterministic layout and cheap traversal:** children are contiguous
  indices; the pre-order walk (`DomWalk`) uses an explicit stack with no
  pointer chasing.
- **Serialization while iterating is trivial:** the serializer borrows the
  document immutably and walks indices; no aliasing hazards.
- **Trade-off — reallocation invalidation is avoided by index addressing**,
  but holding `&Node` across a mutation is impossible; callers use ids. This
  is exactly the discipline a browser engine wants (graph algorithms over
  stable keys).
- **Trade-off:** removals leave holes unless compacted; a free-list or
  compaction pass can be added later without changing the public API
  (`NodeId` stays opaque).
- The single borrow discipline makes later multithreading *easier*: a future
  design can move whole documents across threads (send arenas wholesale)
  instead of sharing `Rc` graphs.

## Alternatives considered

- **`Rc<RefCell<Node>>` + `Weak` parents:** familiar, but borrow panics under
  re-entrancy, cycle-leak risk, and bad locality; rejected.
- **Indices into a slab third-party crate:** would add a dependency to the
  std-only core ([ADR 0004](0004-std-only-first-party.md)) for little gain —
  `Vec<Node>` suffices; rejected.
- **Persistent/immutable tree with structural sharing:** elegant, but DOM
  mutation patterns (parser building millions of nodes) make copying costs
  unacceptable; rejected.

## Related

[node.rs](../../crates/gudea-dom/src/node.rs),
[document.rs](../../crates/gudea-dom/src/document.rs),
[architecture.md](../architecture.md),
[ADR 0001](0001-workspace-layout.md).
