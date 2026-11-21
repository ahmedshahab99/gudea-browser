# B13 — JS Engine: Object, Function, Boolean and Number Builtins

Blueprint for the `%Object%`, `%Function%`, `%Boolean%`, `%Number%` builtin
families of `gudea-javascript`, per ECMA-262. Related:
[architecture.md](../architecture.md), [b05-js-interpreter.md](b05-js-interpreter.md),
[b07-js-objects-prototypes.md](b07-js-objects-prototypes.md).

## 1. Purpose and scope

Implement each family's constructor (with and without `new`), prototype and
static methods, and the property attributes installed at realm initialization
per ECMA-262. In scope: `Object` statics (`keys`, `values`, `entries`,
`assign`, `create`, `defineProperty`, `freeze`, `seal`, `isFrozen`, …);
`Function.prototype.{call,apply,bind,toString}` and the bound-function exotic
object; the `Function` constructor (dynamic compilation); `Boolean`/`Number`
wrappers (`[[BooleanData]]`/`[[NumberData]]`); `Number` constants and
`Number.prototype` formatting (`toString(radix)`, `toFixed`, `toExponential`,
`toPrecision`, `valueOf`). Out of scope: `String`, `Array`, `Math`, `Date`,
`RegExp`, `Proxy`/`Reflect`, `BigInt`, `Intl`, host exotic objects (owned by
`gudea-webapi` via b07 traits). b07 M4 covers only the minimal methods the
object model needs; this blueprint supersedes it for these families.

## 2. Current status

**Planned.** Verified against the workspace: `crates/` holds `gudea-dom`,
`gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`, `gudea-engine`,
`gudea-layout`, `gudea-network`; no `gudea-javascript` crate and no builtin,
value or GC code exists. Nothing here is implemented; no conformance results
are claimed.

## 3. Proposed crate/module layout

All code lives in `crates/gudea-javascript` (Planned), std-only per ADR 0001
rule 5; b07's `builtin/` splits per family:

```text
crates/gudea-javascript/src/builtin/
  mod.rs       BuiltinFn convention; Realm intrinsic registration
  object.rs    %Object% constructor + prototype methods
  function.rs  %Function% constructor + %Function.prototype% methods
  bind.rs      bound-function exotic object ([[Call]]/[[Construct]] forwarding)
  boolean.rs   %Boolean% + [[BooleanData]] wrappers
  number.rs    %Number% + [[NumberData]] wrappers, constants
  numfmt.rs    toString(radix), toFixed/toExponential/toPrecision (f64 -> String)
  ../value/convert.rs   ToPrimitive/ToNumber/ToString/ToObject, shared with vm/
```

## 4. Core data structures (sketches)

```rust
pub type BuiltinFn = fn(&mut Vm, Value /*this*/, &[Value]) -> Result<Value, JsError>;
pub struct BoundFunction { target: Gc<JsObject>, bound_this: Value, bound_args: Vec<Value> }
pub struct NumberObject { number_data: f64 }    // [[NumberData]]
pub struct BooleanObject { boolean_data: bool } // [[BooleanData]]
```

Wrappers are ordinary objects plus one internal slot behind the b07 exotic
enum, so `valueOf`/`==`/`typeof` recover the primitive; construction uses
`OrdinaryCreateFromConstructor` so `class extends Number` (b08) needs no
special case. Builtins register once per Realm via `IntrinsicId` keys; each
method is a non-enumerable `BuiltinFn` data property. `gudea-webapi` extends
the same intrinsic table for host objects.

## 5. Key algorithms

| Algorithm (ECMA-262 name) | Notes | Complexity |
| --- | --- | --- |
| Realm intrinsic installation | one `[[DefineOwnProperty]]` per property, spec attributes | O(1) each, once per Realm |
| `Object.keys`/`getOwnPropertyNames`/`entries` | reuse `OrdinaryOwnPropertyKeys` ordering (b07) | O(p log p) |
| `Object.assign`/`create`/`freeze`/`seal` | own-key iteration via `ValidateAndApplyPropertyDescriptor` | O(Σ keys) |
| `Function.prototype.call`/`apply` | forward `[[Call]]`, swapped `thisArg`; `apply` copies args | O(1) + O(n) |
| `Function.prototype.bind` | build `BoundFunction`; `length` = max(0, target.length − k) | O(k) |
| Bound `[[Call]]`/`[[Construct]]` | prepend bound args; construct forwards `NewTarget` | O(k + n) |
| `Number::toString(radix)` | spec digit extraction for radix ≠ 10; shortest round-trip for radix 10 | O(d) digits |
| `toFixed`/`toExponential`/`toPrecision` | spec digit-selection; `RangeError` bounds | O(d) |
| `Function` constructor | join `(formals, body)`, compile via b02–b04 pipeline | O(source length) |

Conversions (`ToPrimitive`, `ToNumber`, `ToString`, `ToObject`) live once in
`value/convert.rs`, shared by builtins and the interpreter.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `vm/` (b04/b05, this crate) | caller | `Call`/`Construct` opcodes dispatch `[[Call]]`/`[[Construct]]`; `instanceof` uses `%Function.prototype%` `@@hasInstance` |
| parser + compiler (b02–b04) | called | `Function` constructor compiles source into a function object |
| object model (b07) | called | `[[DefineOwnProperty]]`, shapes/slots, descriptor validation, exotic enum |
| gc (b09) | owner | `Gc<JsObject>` for wrappers, bound functions, prototypes |
| `gudea-webapi` | calls here | installs realm intrinsics; may disable the `Function` constructor per page policy; no DOM type crosses the boundary |
| `gudea-engine` / `gudea-tests` | orchestrate / consume | realm-init timing; test262 runs against engine entry points |

Graph stays acyclic: `gudea-webapi` → `gudea-javascript` → std only.

## 7. Testing strategy

- **Unit tests:** property attributes of installed properties;
  `Boolean`/`Number` with vs. without `new` (primitive vs. wrapper); `bind`
  `length`/`name` derivation, `[[BoundTargetFunction]]` flattening,
  `[[Construct]]` forwarding; `toFixed`/`toPrecision` `RangeError` bounds.
- **Spec conformance:** test262 (official ECMA-262 suite) sections for the four
  families; raw pass/fail counts only — never a compatibility percentage.
- **Property tests:** `Number` formatting parses back within stated precision;
  `Object.keys` order matches the b07 reference model; `bound.length ==
  max(0, target.length - k)`.
- **Fuzzing:** hostile `Function` constructor inputs and adversarial
  `toString(radix)` digit counts; no panic, no unbounded recursion, bounded
  allocation.

## 8. Risks and open questions

1. **`Function` constructor is a compiler attack surface**, the target of
   CSP-style `unsafe-eval` policy; expose an enable/disable hook, policy owned
   by `gudea-webapi`.
2. **Float formatting fidelity:** spec digit-selection (rounding ties, exponent
   thresholds) does not match `format!("{:.n$}")`; port the ECMA-262 algorithms,
   pin to test262 before optimizing.
3. **Annex B web-compat:** `Object.prototype.__proto__` and other Annex B
   additions to these families are needed for real pages; decide explicitly
   which ship, tracked in test262 terms.
4. **Bound functions + classes (b08):** `extends` on a bound target and
   `new.target` forwarding must match ECMA-262 `[[Construct]]`; coordinate
   with the class machinery.
5. **Cross-realm identity** (`instanceof`, per-realm `Function.prototype`)
   deferred with b07 open question 6; wrapper churn depends on b09 GC quality.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | `value/convert.rs`; `BuiltinFn` convention; intrinsic registration with correct attributes | Planned |
| M2 | `%Object%` full static/prototype surface | Planned |
| M3 | `%Function%`: `call`/`apply`/`bind`/`toString`; bound-function exotic object | Planned |
| M4 | `%Boolean%`/`%Number%` constructors, wrappers, constants, `valueOf`/`toString` | Planned |
| M5 | `numfmt.rs`: `toString(radix)`, `toFixed`, `toExponential`, `toPrecision` | Planned |
| M6 | `Function` constructor behind a disable hook | Planned |
| M7 | test262 suites for the four families in `gudea-tests`, raw counts reported — first-working-version gate | Planned |

---

Status: Planned
