# B18 — JavaScript Engine: Proxy and Reflect

Blueprint for ECMAScript `Proxy` exotic objects and the `Reflect` built-in in
`gudea-javascript`, per ECMA-262 (ECMAScript Language Specification)
"Reflection" (`ProxyCreate`, `ProxyRevocable`, the thirteen `Reflect` methods).
Related: [b07-js-objects-prototypes.md](b07-js-objects-prototypes.md),
[b05-js-interpreter.md](b05-js-interpreter.md),
[b13-js-builtins-core.md](b13-js-builtins-core.md),
[architecture.md](../architecture.md).

## 1. Purpose and scope

Intercept the fundamental object internal methods (`[[GetPrototypeOf]]`,
`[[SetPrototypeOf]]`, `[[IsExtensible]]`, `[[PreventExtensions]]`,
`[[GetOwnProperty]]`, `[[DefineOwnProperty]]`, `[[HasProperty]]`, `[[Get]]`,
`[[Set]]`, `[[Delete]]`, `[[OwnPropertyKeys]]`, `[[Call]]`, `[[Construct]]`)
through user-supplied handler *traps*, and expose the same operations via
`Reflect`. In scope: the proxy exotic object, `%Proxy%` + `Proxy.revocable`,
per-operation invariant enforcement (a trap result inconsistent with the
target throws `TypeError`), `%Reflect%`, reentrancy and revocation semantics.
Out of scope: the object model itself (b07), GC (b09), interpreter (b05), DOM
membranes (owned by `gudea-webapi`, §8).

## 2. Current status

**Planned.** Verified in the workspace: `crates/` holds `gudea-dom`,
`gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`, `gudea-engine`,
`gudea-layout`, `gudea-network`; no `gudea-javascript` crate and no
Proxy/Reflect code exists (only an unrelated HTTP-proxy comment in
`gudea-network`). b07 reserves an `ObjectFlags::Proxy` dispatch variant.
Nothing here is implemented; no conformance numbers are claimed.

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md) rule 5, `gudea-javascript`
depends on nothing in the workspace; Proxy/Reflect stays inside it.

```text
crates/gudea-javascript/src/
  object/
    proxy.rs     ProxyObject, trap dispatch, invariant checks, revocation
    internal.rs  internal-method dispatch (b07 enum gains a Proxy arm)
  builtin/
    proxy.rs     %Proxy% (no `prototype` property), %Proxy%.revocable
    reflect.rs   %Reflect%: 13 methods forwarding to internal methods
```

`Reflect.enumerate` is deliberately absent (removed from the standard).

## 4. Core data structures (sketches)

```rust
pub struct ProxyObject {
    // Both slots become None on revocation (ProxyRevocable semantics).
    pub target:  Option<Gc<JsObject>>,
    pub handler: Option<Gc<JsObject>>,
}
```

Every proxy internal method follows one pattern: (1) read `handler`; `None`
(revoked) throws `TypeError`; (2) `GetMethod(handler, trapName)`; `undefined`
means forward to the target's internal method; (3) `Call(trap, handler, args)`;
(4) run the invariant checks of §5; (5) return the validated result. The proxy
is callable/constructor iff its target is.

## 5. Key algorithms

| Algorithm (ECMA-262 name) | Work | Complexity |
| --- | --- | --- |
| Trap dispatch | one `GetMethod` on the handler + one JS call | O(1) average lookup (shape-based, b07); O(k) for k args |
| `[[Get]]/[[Set]]/[[Define]]/[[Delete]]/[[GetPrototypeOf]]` invariants | compare trap result with target descriptor, value, proto, extensibility | O(1) via `IsCompatiblePropertyDescriptor` (b07) |
| `[[OwnPropertyKeys]]` invariants | `CreateListFromArrayLike`, dedup, completeness vs. target keys | O(n) + O(n log n) validation |
| `Proxy.revocable` / revoke | null both proxy slots; idempotent | O(1) |
| Revoked-proxy entry | null-slot test per internal-method call | O(1) |

Invariant highlights — any violation throws `TypeError`: reported
non-configurable properties must exist compatibly on the target;
`[[DefineOwnProperty]]` must satisfy `IsCompatiblePropertyDescriptor` against
the target; non-writable/non-configurable (or setter-less accessor) `[[Get]]`
must return the target value and `[[Set]]` must fail; `[[Delete]]` must return
`false` for non-configurable target properties; `[[PreventExtensions]]` may
succeed only if the target is non-extensible; proto must match the target's
when the target is non-extensible; `[[OwnPropertyKeys]]` must contain all
non-configurable target keys (all keys if non-extensible), no duplicates.

Design rules: invariant checks live in the dispatch layer, never inside
individual traps; traps are looked up per call (the handler is mutable state),
so future caching must be shape+identity guarded; traps may reenter the same
proxy, so the interpreter call-depth guard (b05) bounds recursion.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `object/` dispatch (b07) | caller | `GetProp`/`SetProp`/`in`/enumeration go through internal methods, so proxies interpose transparently (`Object.keys`, `instanceof`, spread need no proxy awareness) |
| `vm/` + function machinery (b05/b08) | caller | `[[Call]]`/`[[Construct]]` forwarding; `apply` trap gets `(target, thisArg, args)`, `construct` gets `(target, args, newTarget)` |
| `builtin/` (b13) + `realm.rs` (b07) | caller | `%Proxy%`/`%Reflect%` installed per realm in the intrinsic table |
| `gc/` (b09) | owner | `ProxyObject` traces `target`/`handler` when present; revocation drops both |
| `gudea-webapi` | consumer | planned revocable-proxy membranes around host objects; no DOM type crosses in |

## 7. Testing strategy

- **Unit tests:** each §5 invariant as a violation test (hostile trap result →
  exact `TypeError`); revoked-proxy calls; revoke idempotence; non-object
  target/handler at construction; `%Proxy%` without `prototype`.
- **Transparency property tests:** pass-through handler forwarding to
  `Reflect`; random op sequences on the proxy and a twin plain object must
  produce identical observable results.
- **Reentrancy:** traps that mutate the handler, delete their own trap, or
  revoke mid-call must follow spec order (trap fetched before the call;
  revocation effective from the next internal-method entry).
- **Spec conformance:** test262 (ECMA-262 official suite) `built-ins/Proxy`
  and `built-ins/Reflect`, raw pass/fail counts only — never a percentage.
- **Fuzzing:** hostile handlers (duplicate `ownKeys` entries, wrong descriptor
  shapes, huge key lists, deep proxy chains) with invariants: no panic, bounded
  recursion.

## 8. Risks and open questions

1. **Trap-lookup cost** — spec-mandated lookup per call; any cache must be
   invalidated when the handler or its prototype chain changes.
2. **Reentrancy depth** — traps may reenter arbitrarily; dedicated proxy-depth
   counter vs. the general call-depth limit is open.
3. **Invariant-check cost on hot paths** — checks must never be skippable;
   acceptable overhead needs measurement.
4. **Revocation + GC** — confirm the revocation function's
   `[[RevocableProxy]]` slot is cleared so cycles do not retain the proxy.
5. **Membrane placement** — reusable membrane code for `gudea-webapi`/worker
   boundaries: in `gudea-webapi` or a shared module? Cross-realm trap behavior
   is deferred to multi-realm support (b07 risk 6).

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | `ProxyObject`, `%Proxy%` validation, dispatch skeleton | Planned |
| M2 | Data traps (`get`, `set`, `has`, `deleteProperty`, `defineProperty`, `getOwnPropertyDescriptor`) + invariants | Planned |
| M3 | Meta traps (`getPrototypeOf`, `setPrototypeOf`, `isExtensible`, `preventExtensions`, `ownKeys`) + ordering validation | Planned |
| M4 | `apply`/`construct` traps wired to interpreter call machinery | Planned |
| M5 | `Proxy.revocable`, revocation semantics across GC | Planned |
| M6 | `%Reflect%` (13 methods), transparency property tests, test262 raw counts = first-working-version gate | Planned |

---

Status: Design complete
