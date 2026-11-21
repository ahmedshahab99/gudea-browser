# B08 — JavaScript Engine: Classes and `super` Semantics

Blueprint for ECMAScript class evaluation inside `gudea-javascript`:
declarations/expressions, constructors, prototype and static members, private
members, heritage (`extends`), and all `super` forms. Builds on the AST
contract ([b03-js-ast.md](b03-js-ast.md)) and the bytecode/compiler design
([b04-js-bytecode.md](b04-js-bytecode.md)). Related:
[architecture.md](../architecture.md), [status.md](../status.md).

## 1. Purpose and scope

Specify how classes become runtime objects and how `super` resolves, so the
parser, compiler, VM, and GC agree on one model. In scope: `class` declarations
and expressions; constructor semantics (`new.target`, derived-constructor
`this` initialization); prototype methods, accessors, static methods, static
blocks; computed method keys; `super()` calls and `super.prop` / `super[expr]`
property access via home objects; private fields, private methods, and their
brand checks. Out of scope: value/GC representation (b04, future GC blueprint),
DOM/Web API host classes (owned by `gudea-webapi`), decorators (a TC39 proposal
not part of ECMA-262), and the class-fields evaluation-order timing of host
exotic objects.

Normative references: ECMA-262 (ECMAScript Language Specification) —
`ClassDefinitionEvaluation`, `InitializeInstanceElements`, `MakeMethod`,
[[HomeObject]] internal methods, PrivateElement records, and the static early
errors for `super`; test262 as the conformance suite. Networking RFCs do not
apply here; `<script>` kind selection follows the WHATWG HTML scripting section
(as in b04 §6).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains only
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`; there
is no `gudea-javascript` crate, and a grep for class/super/heritage machinery
over `crates/**/*.rs` matches only unrelated CSS pseudo-class and DOM
`has_class` code. Nothing in this document is implemented. No conformance
number is claimed; per [status.md](../status.md) the class area is "not yet
measured".

## 3. Proposed crate/module layout

All of the following lives inside `gudea-javascript` (engine layer, workspace
dependency rules per [ADR 0001](../adr/0001-workspace-layout.md) rule 5: no
DOM dependency; `gudea-webapi` may depend on this crate and subclass its host
objects).

```text
crates/gudea-javascript/src/
  parser/class.rs      class AST lowering + static early errors
  scope/private_env.rs private-name resolution and per-class private scopes
  compiler/class.rs    class evaluation lowering (init method, fields, super ops)
  vm/class.rs          ClassDefinitionEvaluation, instance-element initialization
  vm/super.rs          super() call path, home-object property access
  value/private.rs     PrivateName interning, per-instance PrivateElement storage
```

These are modules, not crates: class evaluation touches AST, bytecode, VM, and
GC types simultaneously.

## 4. Core data structures (sketches)

```rust
pub struct ClassDef {
    pub name: Option<InternedStr>,        // lexical binding inside the body
    pub heritage: Option<Expr>,           // `extends` expression
    pub ctor: Option<FunctionNode>,       // implicit default ctor when None
    pub elements: Vec<ClassElement>,      // methods, accessors, fields, static block
}

pub enum MethodKind { Method, Getter, Setter, Constructor }
// ClassElement carries MethodKind, static flag, computed-key Expr, FunctionNode.

pub struct PrivateName(u32);              // interned, per-class unique

pub enum PrivateElement {                 // stored per instance / per constructor
    Field(Value),
    Method(Rc<BytecodeFunction>),         // brand check on call
    Accessor { get: Option<..>, set: Option<..> },
}
```

Bytecode additions (extending b04's set): `GetSuperProp`/`SetSuperProp`
(operand carries the home-object register), `SuperCall` (derived constructors),
`CheckThisInit` (derived `this` TDZ), `InitField`/`DefinePrivate`,
`CheckPrivateBrand`/`AddPrivateBrand`, `RunStaticBlock`. Every method function
carries a `home_object` upvalue; non-method functions reject `super` at compile
time (an ECMA-262 early error).

## 5. Key algorithms

| Pass | Work | Complexity |
| --- | --- | --- |
| Parse + early errors | reject `super()` outside derived constructors, `super.prop` outside methods, duplicate private names, `constructor` in static/field positions | O(a) AST nodes |
| ClassDefinitionEvaluation | create constructor function (class constructors are non-constructible-by-`call`, [[ClassKind]] base/derived), create prototype with `constructor` property, install methods/accessors with [[HomeObject]], evaluate heritage first, bind inner class name, run static blocks in source order | O(m) per class evaluation, m = element count |
| Instance construction | `OrdinaryCreateFromConstructor` honoring `new.target` (prototype taken from `new.target.prototype`), derived ctor calls `super()` which creates and binds `this`, then `InitializeInstanceElements` adds private and public fields | O(f) fields per construction |
| `super.prop` | get: `OrdinaryGet` on `home_object.[[Prototype]]` with `thisValue` receiver; set: `OrdinarySet` with receiver — property lookup is O(d) prototype-chain depth in v0 (inline caches are a later JIT concern) | O(d) per access |
| Private lookup | `PrivateGet`/`PrivateSet` against the instance's PrivateElement list; brand checks throw `TypeError` on mismatch | O(p) private members, p small |

Derived constructors leave `this` in a TDZ until `super()` returns; returning
an object literal from any constructor overrides `this` per spec.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| parser/AST (b02/b03) | feeds this design | `ClassDef`/`ClassElement` nodes frozen with the AST contract; early-error list returned as `Diagnostic`s (parser stays total: never panics) |
| bytecode/compiler (b04) | this lowers into it | class init emits the new opcodes above; method functions are ordinary `BytecodeFunction`s plus `home_object` and optional private-brand metadata |
| VM / GC | executes and owns | constructor functions, prototypes, and per-instance PrivateElement tables are GC roots like any object; design must not assume a moving or non-moving heap (open question in b04 §8) |
| `gudea-webapi` | calls this crate | host classes (e.g. DOM element constructors) subclass engine classes; the `HostObject` trait exposes a `new.target`-aware construction hook |
| test262 harness | verifies | class slices under `language/statements/class` and `language/expressions/class`; raw pass/fail counts only |

## 7. Testing strategy

- **Unit tests:** early-error matrices (each `super` misuse form); AST shapes
  for every ClassElement variant; golden disassembly pinning the class-init
  bytecode (constructor, home-object wiring, field init order).
- **Semantic tests:** derived `this` TDZ, `new.target` propagation through
  `extends`, `super.prop` receiver binding, accessor resolution via
  `home_object.[[Prototype]]`, static-block ordering, private-brand
  `TypeError`s, `return`-object override in constructors.
- **Spec conformance:** test262 class-related test slices through the b04
  harness (YAML frontmatter-driven); publish raw pass/fail counts only, never
  a compatibility percentage.
- **Property tests:** generated class trees (chains of `extends` with random
  members) vs. a test-only reference evaluator asserting instance shape and
  lookup results; invariant: private members never leak across instances.
- **Fuzzing:** mutated class sources into parser/compiler; invariants: no
  panic, no unbounded prototype-chain walk, correct early errors.

## 8. Risks and open questions

1. **Private members and `eval`:** direct `eval` inside a method can reach
   private names lexically; the private-environment escape hatch must not
   regress the static-scope fast path (same tension as b04 §8 item 2).
2. **`super` in object literals** shares the home-object mechanism; object
   literals and classes must compile through one code path or subtle
   divergences will appear.
3. **Field initialization timing** (instance fields after `super()` returns,
   static blocks in source order, computed keys evaluated once at class
   definition) is heavily tested by test262 and easy to get subtly wrong.
4. **Subclassing host builtins:** `extends HTMLElement`-style hierarchies need
   `new.target`-aware exotic construction in `gudea-webapi`; the host hook is
   sketched but unspecified.
5. **Private brand storage cost:** per-instance side tables vs. hidden object
   slots interact with the future GC layout — unresolved.
6. **Decorators and class-static-block edge cases:** static blocks are
   ECMA-262; decorators remain a proposal and are explicitly deferred.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | Class AST + early-error matrix wired into the parser contract (b03) | Planned |
| M2 | Base classes: implicit/explicit constructor, prototype methods, `new` semantics | Planned |
| M3 | Heritage + `super()` + `super.prop`/`super[expr]` (home objects), `new.target` | Planned |
| M4 | Accessors, static methods, computed keys, static blocks | Planned |
| M5 | Private fields/methods/brand checks + instance-element initialization | Planned |
| M6 | test262 class slices green enough for first-working-version gate; raw counts published | Planned |

---

Status: Design complete
