# B06 — JavaScript Engine: Scopes, Closures and Environments

Blueprint for the lexical-environment layer of `gudea-javascript`: how
identifiers bind to storage at compile time and how those bindings are
captured and accessed at run time. Extends the `scope/` + `UpvalueDesc` model
of [b04](b04-js-bytecode.md). Related: [b02](b02-js-parser.md),
[b03](b03-js-ast.md), [architecture.md](../architecture.md).

## 1. Purpose and scope

Define the machinery behind ECMA-262 *Lexical Environments* and *Environment
Records* (declarative, function, global, object, module) so variable access,
hoisting, closures, and `this` follow the ECMAScript specification. In scope:
compile-time scope analysis and slot allocation; run-time environment
objects; closure capture and lifetime; temporal dead zone (TDZ); per-iteration
loop bindings; the `eval`/`with` dynamic-scope escape hatch; module live
bindings. Out of scope: value representation and the GC algorithm (sibling
blueprint), bytecode encoding ([b04](b04-js-bytecode.md)), parsing
([b02](b02-js-parser.md)), DOM bindings (`gudea-webapi`).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains only
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`; no
`gudea-javascript` crate exists and no scope/environment code appears in the
tree. Nothing here is implemented; no conformance figure is claimed.

## 3. Proposed crate/module layout

Modules inside `gudea-javascript` (not separate crates), per
[ADR 0001](../adr/0001-workspace-layout.md) rule 5 — this crate depends on
nothing in the workspace, never on `gudea-dom`:

```text
crates/gudea-javascript/src/
  scope/            compile-time analysis (b04's scope/ module, expanded)
    analyze.rs      hoisting, binding tables, Annex B detection
    resolve.rs      identifier -> BindingLoc (Reg|Upvalue|Global|Dynamic)
  env/              run-time environments
    declarative.rs  fixed-slot DeclarativeEnv (fast path)
    dictionary.rs   hash-map env (direct eval / with fallback)
    global.rs       GlobalEnv (object + declarative record split)
    module.rs       ModuleEnv (immutable live bindings)
  vm/               frames own registers and open-upvalue lists
  gc/               envs and upvalues are heap-traced (sibling module)
  api.rs            Realm creates the global environment
```

## 4. Core data structures

Compile time (feeds b04's compiler):

```rust
enum BindingKind { Var, Let, Const, Function, Class, Param, CatchParam, Import }
enum BindingLoc  { Reg(u16), Upvalue(u16), Global(u32), Dynamic }

struct Binding { name: InternedStr, kind: BindingKind, loc: BindingLoc }
struct Scope {
    parent: Option<ScopeId>,       // static scope chain
    kind: ScopeKind,               // Module|Script|Function|Block|Catch|For|With
    bindings: Vec<Binding>,
    captures: Vec<UpvalueDesc>,    // b04: capture parent reg / parent upvalue
    needs_env_object: bool,        // eval/with forces dictionary mode
}
```

Run time (GC-managed, no `unsafe` in v0):

```rust
struct Env { outer: Option<Gc<Env>>, kind: EnvKind }
enum EnvKind {
    Declarative { slots: Vec<Value>, tdz: BitVec }, // one bit per binding
    Dictionary  { map: HashMap<InternedStr, Slot> }, // eval/with
    Function    { decl: Env, this: Value },
    Global      { object: Gc<JsObject>, declarative: Env,
                  var_names: HashSet<InternedStr> },
    Module      { exports: HashMap<InternedStr, Gc<Cell>> }, // live bindings
}
enum Upvalue {
    Open   { frame: Gc<FrameRef>, slot: u16 }, // points into a live frame
    Closed(Value),                             // frame gone; holds the value
}
```

Closures use the Lua-style open-upvalue scheme already implied by b04:
`MakeClosure` pairs a `BytecodeFunction` with one `Upvalue` per entry of its
`upvalues` table; reads/writes go through the upvalue, never copy the frame.

## 5. Key algorithms

| Algorithm | Work | Complexity |
| --- | --- | --- |
| Scope analysis | one AST walk: build scope tree; hoist `var`/function to nearest function or global scope; keep `let`/`const`/`class` in their block; record Annex B quirks | O(a) in AST nodes |
| Identifier resolution | walk the static chain per reference, emit `BindingLoc`; unresolved names become `Global`, or `Dynamic` inside `with`/direct `eval` | O(d) per name (d = nesting depth); O(1) at run time |
| Instantiation | function entry allocates registers and any per-call declarative env; script/module entry creates GlobalEnv/ModuleEnv | O(b) in bindings, once per call |
| Closure capture | `MakeClosure` wraps captured slots as open upvalues; frame exit closes them into `Closed(Value)` | O(1) capture; O(k) exit for k open upvalues |
| Per-iteration `for (let …)` | clone the loop's lexical bindings into a fresh environment per iteration | O(b) per iteration |
| TDZ check | one bit test on `let`/`const` access; unset raises `ReferenceError` | O(1) per access |
| Dynamic demotion | direct `eval`/`with` sets `needs_env_object`; emission switches that chain segment to dictionary lookups | O(b) rebind per dynamic entry |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| compiler/bytecode ([b04](b04-js-bytecode.md)) | consumes | analysis returns binding tables + `upvalues` descriptors; emitter turns `BindingLoc` into `Move`/`GetUpval`/`GetGlobal` |
| `vm/` (same crate) | consumes | frames own register slots and open-upvalue lists; calls push function environments; `Return` closes upvalues |
| `gc/` (same crate) | owns lifetimes | `Env` slots, module cells, and open upvalues are GC-traced edges |
| `gudea-webapi` | calls in via `Realm` | creates GlobalEnv, installs host bindings as global properties, reads module exports after linking |
| `gudea-engine` / `gudea-html` | indirect | script source + kind (classic vs module, per the WHATWG HTML scripting section); no concrete DOM type crosses in (rule 5) |

## 7. Testing strategy

- **Unit tests:** binding tables (var vs. let/const vs. function-in-block),
  shadowing resolution, TDZ `ReferenceError`s, per-iteration `for (let …)`
  closures, arrow-vs-function `this`, catch-parameter scoping.
- **Spec conformance:** test262 suites covering lexical environments,
  environment records, closures, destructuring binding, and `eval`; publish
  raw pass/fail counts only — never a compatibility percentage.
- **Property tests:** random nested-function ASTs run on both the VM and a
  test-only AST-walking reference evaluator; captured values must match.
  Invariant: closing upvalues never changes observable values.
- **Fuzzing:** mutated sources driving direct `eval`/`with` into the
  dictionary path; invariant: no panic, no unbounded scope-chain walk.

## 8. Risks and open questions

1. **`eval`/`with`** break static slots; dictionary mode is the fallback but
   its hot-path cost is unmeasured (cf. b04 risk 2).
2. **Upvalue repr without `unsafe`:** frame indirection via `Gc<FrameRef>`
   costs a pointer chase; a frame-arena index alternative interacts with a
   future moving GC (cf. b04 risk 5).
3. **Reference cycles:** an environment may hold a closure that captures it;
   plain refcounting leaks — envs must be GC-managed or parent links weak
   (open, tied to the GC blueprint).
4. **Annex B web-compat** (function-in-block, per-iteration captures) is
   needed for real pages; the v0 subset boundary is open (cf. b04 risk 1).
5. **Module live bindings / circular imports:** link-time binding cells vs.
   runtime resolution (cf. b04 risk 6) — deferred until classic scripts work.
6. **Generators/async:** environments must survive frame capture and
   resumption without constraining the GC.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | Scope tree, binding tables, `BindingLoc` resolution for the M1 subset | Planned |
| M2 | DeclarativeEnv slots, function envs, GlobalEnv; TDZ checks | Planned |
| M3 | Open-upvalue capture/close; closures over nested functions and loops | Planned |
| M4 | Per-iteration `for (let …)`, catch params, `this`, Annex B subset | Planned |
| M5 | Dictionary environments for direct `eval` and `with` | Planned |
| M6 | ModuleEnv live bindings → first-working-version gate with test262 raw counts | Planned |

---

Status: Design complete
