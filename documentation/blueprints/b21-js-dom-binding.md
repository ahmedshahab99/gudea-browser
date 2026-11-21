# B21 — JavaScript DOM Binding and Web IDL-Equivalent Layer

Blueprint for the glue exposing `gudea-dom` to the GUDEA JavaScript engine.
Spec touchpoints: ECMA-262 (ECMAScript), WHATWG Web IDL Standard, WHATWG DOM
Standard, WHATWG HTML Standard, WHATWG Infra Standard.

## 1. Purpose and scope

A Web IDL-equivalent layer that (a) describes DOM/Web API interfaces in
machine-checkable form (names, inheritance, attributes, operations, constants,
type conversions, exceptions) and (b) generates the Rust glue converting
ECMA-262 values to and from `gudea-dom` types: prototype chains, property
access, `this`-brand checks, argument coercion, DOMException mapping, callback
invocation, identity caching. In scope for v1: `Node`, `Document`, `Element`,
`Text`, `CharacterData`, `EventTarget`/`Event`, `NodeList`/`HTMLCollection`,
`DOMTokenList`, plus the IDL machinery. Out of scope: Fetch/XHR, timers,
storage, Canvas, Workers (later `gudea-webapi` modules).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains `gudea-dom`,
`gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`, `gudea-engine`,
`gudea-layout`, `gudea-network`; no `gudea-javascript` or `gudea-webapi` crate
exists, and searching `crates/**/*.rs` for JS-value/Web IDL symbols returns
nothing. Everything below is design. Per architecture.md §1.3 rule 5 the JS
engine must land first or in parallel; this blueprint assumes its public
value/native-function API.

## 3. Proposed crate/module layout

| Path | Responsibility |
| --- | --- |
| `crates/gudea-webapi` | Binding crate; depends on `gudea-javascript` + `gudea-dom` only (rule 5); later also `gudea-network`/`gudea-storage`. |
| `::idl` | Static `InterfaceDesc` tables: name, parent, attrs, ops, consts. `ArgType`/`RetType` mirror Web IDL types (`DOMString`, `boolean`, `long`, `unrestricted double`, `sequence<T>`, `Promise<T>`, nullable/union as needed). |
| `::convert` | Web IDL type conversions both directions (USVString per Infra where specified). |
| `::wrapper` | Per-realm wrapper cache: DOM node ↔ JS object identity. |
| `::dispatch` | Property lookup/define, prototype setup, brand checks, operation thunks. |
| `::exception` | `DOMException` from the WHATWG DOM name table (`HierarchyRequestError`, …). |
| `::callback` | IDL callbacks: Rust callables as JS functions, invoked per Web IDL. |
| `::legacy` | Legacy platform object semantics: indexed/named properties. |

IDL tables are declarative macros or a CI-run codegen step — std-only (rule 7),
no runtime IDL parser dependency.

## 4. Core data structures

```rust
pub struct InterfaceDesc {
    pub name: &'static str,          // Web IDL identifier, e.g. "Element"
    pub parent: Option<InterfaceId>, // Element -> Node -> EventTarget
    pub attrs: &'static [AttrDesc],  // { name, ty, getter: fn, setter: Option<fn> }
    pub ops: &'static [OpDesc],      // { name, args, call: fn }
}
pub struct WrapperKey { pub realm: RealmId, pub node: NodeId }
pub struct WrapperCache { map: HashMap<WrapperKey, GcObjectId> } // weak-valued
```

Plus `FromJs`/`IntoJs` conversion traits, one impl per Web IDL type. GC
contract: `gudea-javascript` exposes a tracing visitor; per-realm state marks
prototypes and wrappers of live DOM nodes. Wrappers store `NodeId` plus a
generation token — ADR 0002's arena can recycle slots, so a stale wrapper must
fail the brand check rather than alias a new node.

## 5. Key algorithms

- **Prototype construction** — O(I) per realm (I = interface count):
  topological order by `parent`, one prototype each, installed via the JS
  crate's `define_native_fn`/`define_property` API; once per realm.
- **Property get on a wrapper** — O(D) prototype walk; D ≤ 4 for the DOM
  hierarchy. Cacheable later via JS-engine hidden classes; binding stays
  cache-agnostic.
- **Wrapper lookup/creation** — O(1) expected on `(RealmId, NodeId)`; on miss
  allocate with the right prototype. Identity invariant: one JS object per
  (realm, node).
- **Operation call** — O(1) thunk, argument coercion O(Σ arg sizes) (strings
  O(length)), brand check, then the `gudea-dom` mutation (its own O(k) scan
  costs); `DomError` → DOMException name in O(1).
- **Indexed properties** (`HTMLCollection`) — O(1) index bounds check against
  a live count; O(n) named lookup (attribute-name scan), per Web IDL legacy
  platform object rules.
- **Event dispatch** — O(listeners × propagation path) per the WHATWG DOM
  dispatch algorithm; listeners invoked through `callback::invoke` with the
  wrapper as `this`.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-javascript` | called by us | `Value`, `Realm`, `GcObjectId`, `define_native_fn`, property ops, `invoke`, trace hook. The engine never sees the DOM (rule 5). |
| `gudea-dom` | called by us | `Document`, `NodeId`, accessors, mutations, `DomError`; likely a small addition exposing node generation for stale-wrapper detection. |
| `gudea-engine` / `gudea-layout` | call us later | Script mutations flow through a mutation queue before style/layout; bindings are never re-entered from layout threads. |
| `gudea-network` / `gudea-storage` | later | Fetch/storage interfaces register into the same realm. |

All edges point downward per architecture.md §1.3: `gudea-webapi` is
integration-layer; nothing below depends on it.

## 7. Testing strategy

- **Unit tests:** coercion edge cases (`undefined`/`null` for nullable types,
  `long` clamping per Web IDL), brand-check rejection, DOMException mapping,
  prototype-chain shape.
- **Spec conformance:** WPT (web-platform-tests) DOM/events subsets via a
  script runner once the JS engine executes scripts; only measured pass/fail is
  reported — no unmeasured compatibility claims. The engine keeps its own
  test262 target.
- **Property tests:** random DOM trees + operation sequences assert wrapper
  identity, wrapper liveness after node removal, and serialization stability.
- **Re-entrancy tests:** getters/listeners mutating the DOM mid-dispatch; no
  panics, defined ordering.

## 8. Risks and open questions

1. **GC ↔ arena coupling:** stale wrappers must not alias recycled `NodeId`
   slots; a generation counter touches `gudea-dom` — API shape open.
2. **Multiple realms:** per-(realm, node) wrappers are spec-correct but
   complicate tracing once iframes land; open: distinct vs. shared.
3. **Legacy platform object semantics** are subtle (property shadowing,
   `[[DefineOwnProperty]]`); divergence risk — mitigate with WPT subsets.
4. **IDL table drift** from the living specs; open: IDL source-of-truth plus a
   checker.
5. **Re-entrancy discipline:** no `&mut Document` borrow may live across a JS
   call; needs borrow splitting or a mutation-command queue.
6. **Allocation churn** in coercion-heavy APIs (`setAttribute`); interned
   strings are a deferred optimization candidate.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M0 | JS value/native-fn API stabilized; `idl`, `convert`, `exception` with unit tests. |
| M1 | `EventTarget`→`Node`→`Element`/`Document`/`Text` wrappers, identity cache, brand checks; `getElementById`, `createElement`, `appendChild`/`removeChild`, `textContent`, attributes. |
| M2 | Callbacks: `addEventListener`, `Event` dispatch per WHATWG DOM; re-entrancy discipline proven. |
| M3 | `NodeList`, `HTMLCollection` (indexed/named legacy properties), `DOMTokenList`. |
| M4 | WPT DOM-subset runner in `gudea-tests`; property-test harness; documented measured results. |

Status: Planned
