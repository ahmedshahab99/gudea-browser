# B07 — JavaScript Engine: Objects, Prototypes and Property Lookup

Blueprint for the object model of `gudea-javascript`: object representation,
property storage, hidden-class shapes, the prototype chain, and property
lookup/set semantics per ECMA-262 (ECMAScript Language Specification).
Related: [architecture.md](../architecture.md), [b04-js-bytecode.md](b04-js-bytecode.md).

## 1. Purpose and scope

Define how JavaScript objects are represented and how `[[Get]]`, `[[Set]]`,
`[[DefineOwnProperty]]`, `[[HasProperty]]` and `[[OwnPropertyKeys]]` behave,
so the interpreter's `GetProp`/`SetProp`/`GetElem` instructions (B04) and
later `gudea-webapi` bindings share one object model. In scope: data and
accessor properties, property keys (string/symbol), descriptors, ordinary
objects, `Object.prototype`/`Function.prototype` intrinsics, shape-based
inline caching of lookups. Out of scope: GC algorithm (own blueprint), value
representation, `Proxy`/`Reflect` (later milestone), exotic host objects
(owned by `gudea-webapi` via traits defined here), builtins beyond `Object`
and `Function`.

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains only
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`; no
`gudea-javascript` crate or object-model code exists. Nothing described here
is implemented; no conformance numbers are claimed.

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md) rule 5, `gudea-javascript`
depends on nothing in the workspace (std only); DOM/Web API bindings stay in
`gudea-webapi`.

```text
crates/gudea-javascript/src/
  object/
    mod.rs       JsObject, ObjectFlags, internal-method dispatch table
    key.rs       PropertyKey (string / symbol / array index)
    property.rs  PropertyDescriptor, data vs accessor slots
    shape.rs     Shape, ShapeId, transition tree, property-to-slot map
    storage.rs   PropertyStorage (dense slots + dictionary fallback)
    proto.rs     prototype chain walk, cycle rejection (SetPrototypeOf)
    exotic.rs    exotic object traits: Array, String wrapper, Arguments,
                 Integer-Indexed (TypedArray views) — behind one enum
  builtin/
    object.rs    %Object.prototype%, %Object% methods
    function.rs  %Function.prototype%, call/construct plumbing
  realm.rs       intrinsic table per Realm (%Object.prototype%, …)
```

## 4. Core data structures (sketches)

```rust
pub enum PropertyKey { Str(InternedStr), Sym(SymbolId), Index(u32) }

pub enum Property {
    Data { value: Value, writable: bool },
    Accessor { get: Option<Gc<JsObject>>, set: Option<Gc<JsObject>> },
}

pub struct PropertyDescriptor {          // flags per ECMA-262
    pub prop: Option<Property>,
    pub enumerable: bool,
    pub configurable: bool,
}

pub struct Shape {                       // hidden class
    pub id: ShapeId,
    pub proto: Option<Gc<JsObject>>,
    pub props: HashMap<PropertyKey, (u16 /*slot*/, Attrs)>,
    pub parent: Option<ShapeId>,         // transition predecessor
    pub transitions: Vec<(PropertyKey, ShapeId)>,
}

pub struct JsObject {
    pub shape: Gc<Shape>,                // shared, immutable
    pub slots: Vec<Value>,               // dense data-property values
    pub dict: Option<Box<Dictionary>>,   // fallback after delete / many props
    pub flags: ObjectFlags,              // exotic kind, extensible, callable
}
```

Objects are GC-allocated (`Gc<JsObject>`); shapes are interned and shared so
objects created the same way share one `Shape`. Accessors live in the shape's
attribute map; their values live in `slots` alongside data values.

## 5. Key algorithms

| Algorithm (ECMA-262 name) | Work | Complexity |
| --- | --- | --- |
| `OrdinaryGetOwnProperty` | shape slot lookup | O(1) average (hash on interned key) |
| `[[Get]]` / `[[HasProperty]]` | own lookup, then walk prototype chain | O(1) per hop; O(d) for chain depth d |
| `[[Set]]` (OrdinarySetWithOwnDescriptor) | walk chain to find own data property or setter; define on receiver if absent and receiver is ordinary | O(d); setters shadow further prototype data |
| Shape transition on `[[DefineOwnProperty]]` | append slot, follow/create transition edge | O(1) amortized; one new `Shape` per distinct add sequence |
| Delete / non-configurable churn | demote object to dictionary mode (`dict` populated, `slots` vacated) | O(p) demote; O(log p) or O(1) thereafter |
| `OrdinaryOwnPropertyKeys` | integer-indexed keys ascending, then strings, then symbols (insertion order) | O(p log p) for ordering |

Design rules:

- **Integer-index fast path:** `PropertyKey::Index` avoids string interning
  for `obj[0]`; array exotic objects store length separately.
- **Inline caches (later):** `GetProp` sites record `(ShapeId, slot)` pairs;
  on shape match the lookup is a slot read. Invalidation is free because
  shapes are immutable — a changed property produces a new shape.
- **Prototype safety:** `SetPrototypeOf` (ECMA-262 `OrdinarySetPrototypeOf`)
  walks the chain to reject cycles; returns `false` rather than looping.
- **Descriptor semantics:** `ValidateAndApplyPropertyDescriptor` is
  implemented once and used by `[[DefineOwnProperty]]`, `Object.defineProperty`
  and argument-object behavior.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `vm/` interpreter (this crate) | caller | `GetProp/SetProp/GetElem/SetElem`, `in`, `instanceof` (chain walk), `Object.keys` enumeration order |
| `gc/` (this crate) | owner | `Gc<JsObject>`, `Gc<Shape>` allocation; shapes are traced roots via objects |
| `builtin/` + `parser/` (this crate) | callers | function objects need `[[Call]]`/`[[Construct]]` slots; `%Function.prototype%` anchors `instanceof` |
| `gudea-webapi` | calls this crate | implements `ExoticObject` trait for DOM wrappers (e.g. `Node` named properties); instantiates Realm intrinsics; no concrete DOM type crosses the boundary |
| `gudea-engine` | orchestrates | owns when scripts run; never touches object internals |

Graph stays acyclic: `gudea-webapi` → `gudea-javascript` → (std only).

## 7. Testing strategy

- **Unit tests:** shape transitions (same add order shares a `Shape`, divergent
  order forks), slot allocation, delete→dictionary demotion, cycle rejection
  in `SetPrototypeOf`, accessor get/set invocation order, integer vs string
  key ordering in `OrdinaryOwnPropertyKeys`.
- **Spec conformance:** test262 (ECMA-262 official suite) sections for
  `Object`, property descriptors, `instanceof`, `in`; raw pass/fail counts
  only — never a compatibility percentage.
- **Property tests:** random operation sequences (define/delete/get/set/clone)
  against a test-only map-based reference model; invariant: every observable
  result matches the reference.
- **Fuzzing:** hostile shapes (huge key counts, repeated delete/re-add,
  deep prototype chains) under approved test-only tooling
  ([dependencies.md](../dependencies.md)); invariant: no panic, no unbounded
  recursion (chain walks are iterative).

## 8. Risks and open questions

1. **Dictionary demotion threshold** — when delete-heavy objects lose shape
   benefits; threshold unmeasured, needs benchmarks before freezing.
2. **Shape memory blow-up** — one `Shape` per distinct add order can explode
   on dynamic keys; may need shape limits or hash-consing eviction.
3. **Recursion depth** — deep prototype chains and `instanceof` walks must be
   iterative to avoid stack overflow on adversarial pages.
4. **Proxy and `Reflect`** (ECMA-262) will force an internal-method dispatch
   abstraction now or a refactor later; provisional answer: enum dispatch on
   `ObjectFlags` with a reserved `Proxy` variant.
5. **String-wrapper and arguments exotic objects** (Annex B web-compat
   semantics) interact with the dictionary fallback; behavior must be pinned
   to test262 before tuning.
6. **Cross-realm objects** (`instanceof`, `Object.getPrototypeOf` across
   Realms) touch realm identity; deferred until multi-realm support exists.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | `PropertyKey`, `PropertyDescriptor`, `Property`; unit tests for descriptor semantics | Planned |
| M2 | `Shape` + `ShapeStorage`, transitions, dictionary fallback | Planned |
| M3 | Prototype chain walk: `[[Get]]/[[Set]]/[[HasProperty]]`, cycle rejection, `instanceof` | Planned |
| M4 | `%Object%` / `%Function.prototype%` builtins; `Object.defineProperty`, `Object.create`, keys ordering | Planned |
| M5 | Exotic Array/String-wrapper objects; test262 harness runs these suites with raw counts | Planned |
| M6 | Inline caches at `GetProp` sites + benchmarks → first-working-version gate | Planned |

---

Status: Design complete
