# B05 — JavaScript Engine: Interpreter Core Loop

Blueprint for the execution core of `gudea-javascript`: the register-VM
interpreter that runs the bytecode defined in
[b04-js-bytecode.md](b04-js-bytecode.md). Spec anchors: ECMA-262 execution
semantics; WHATWG HTML event-loop integration for the job queue. Related:
[architecture.md](../architecture.md), [status.md](../status.md).

## 1. Purpose and scope

Define the interpreter core loop and its runtime support: instruction
dispatch, call frames, values, closures/upvalues, exceptions, prototype-chain
property access, generator/async resumption, and host integration points.
In scope: everything between "bytecode function + arguments" and "completion
value or thrown exception". Out of scope: parsing/compilation (B01–B04), the
garbage collector (planned separately), JIT tiers (never before a correct
interpreter), DOM bindings (owned by `gudea-webapi`, ADR 0001 rule 5).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` contains only
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`; no
`gudea-javascript` crate or VM code exists (glob over `crates/**/*.rs`).
No execution results or conformance counts exist; test262 stays "not yet
measured" per [status.md](../status.md) until the suite actually runs.

## 3. Proposed crate/module layout

Inside the single `gudea-javascript` crate (engine layer, std-only, no
workspace dependencies):

```text
crates/gudea-javascript/src/
  lexer/ parser/ scope/ bytecode/ compiler/   (B01–B04 front end)
  value/        Value repr, ToPrimitive/ToNumber/ToString helpers
  vm/
    mod.rs      dispatch loop: fetch–decode–execute
    frame.rs    CallFrame, register window, return linkage
    except.rs   throw/unwind, handler-table search, try/finally
    closure.rs  open/closed upvalue list
    object.rs   properties, prototype chain
    generator.rs  suspended-frame heap objects, resume entry points
  realm.rs      Realm: global object, intrinsics, script entry
  host.rs       HostHooks + HostObject traits (implemented in gudea-webapi)
  api.rs        run(), call_function(), job-queue drain
```

Dependency direction stays acyclic: `gudea-webapi` → `gudea-javascript` →
std only (architecture §1.3).

## 4. Core data structures (sketches)

```rust
pub enum Value {
    Undefined, Null, Bool(bool),
    Int(i32), Float(f64),          // Number is f64 per ECMA-262
    Str(InternedStr), BigInt(BigInt),
    Obj(GcRef<JsObject>),         // GcRef is a GC handle; plain enum in v0
}

pub struct JsObject {
    pub props: Vec<(InternedStr, Property)>,  // dictionary mode v0
    pub proto: Option<GcRef<JsObject>>,       // null prototype supported
    pub kind: ObjectKind,        // Ordinary | Function | Array | Host(id) | …
}

pub struct CallFrame {
    pub func: GcRef<BytecodeFunction>,
    pub regs: Vec<Value>,        // reg_count slots; 0..param_count = args
    pub pc: usize,
    pub open_upvalues: Vec<OpenUpvalue>,
    pub this: Value,
    pub return_reg: u8,
}
```

Completions mirror ECMA-262 Completion Records:
`Normal | Return | Throw | Break | Continue` (break/continue are mostly
resolved at compile time). Exception dispatch uses
`BytecodeFunction::handlers` (pc ranges → handler pc, frozen in B04). A
suspended generator/async is `SuspendedFrame { frame: CallFrame, state }`.

## 5. Key algorithms

| Algorithm | Approach | Complexity |
| --- | --- | --- |
| Dispatch loop | `match` on opcode decoded from `Inst(u32)`; direct pc arithmetic; signed jump offsets (AsBx) | O(1) per instruction |
| Call / return | fresh register window, push frame, link `return_reg`; natives via `HostObject` | O(reg_count) per call |
| Property get/set | prototype-chain walk; shapes/inline caches deferred | O(chain depth) v0; O(1) amortized after caches (later) |
| Throw / unwind | binary-search sorted `handlers` for innermost range; pop frames until a handler; `finally` lowers to TryBegin + completion replay | O(log h) per throw; O(frames popped) unwind |
| Closures | open-upvalue list per frame; capture shares the slot (O(1)), close-on-exit copies it | O(open upvalues) at close |
| Generator/async | `Yield`/`Await` freeze the frame into a heap `SuspendedFrame`; resume re-enters at the saved pc (no stack slicing) | O(frame size) suspend/resume |
| Interrupt watchdog | host instruction budget checked every N dispatches (keeps the browser responsive against infinite loops) | O(1) amortized |

Operator coercion (`==`, `ToPrimitive` order, `typeof`, `instanceof`) lives in
small `value/` helpers; `eval`/`with` scopes get environment objects per B04.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-webapi` | calls this crate | `Realm::run_function(&BytecodeFunction, args) -> Result<Value, JsError>`; property get/set/call; job-queue drain; errors carry pc + debug line |
| `gudea-webapi` | implements for this crate | `HostObject` (DOM nodes, timers) and `HostHooks` (microtask/job queue per the WHATWG HTML event-loop section, `console`, unhandled-rejection reporting). No concrete DOM type crosses the boundary |
| `gudea-javascript::compiler` | same crate | `BytecodeFunction`, `Constant`, `ExceptionRange`, `UpvalueDesc` as frozen in B04 |
| `gudea-engine` | orchestrates | decides when scripts run; receives completion outcomes; requests interrupts (navigation) via the watchdog |
| `gudea-html` | indirect | `<script>` source text; classic-vs-module kind per the WHATWG HTML scripting section |

## 7. Testing strategy

- **Unit tests, per opcode:** numeric edge cases (NaN, ±0, infinities),
  comparison coercion order, property edge cases (getters, prototype
  shadowing), frame/return linkage, shared-slot closure identity, generator
  resume determinism.
- **Exception tests:** nested try/catch/finally ordering, throw across
  frames, rethrow in `finally`, handler-range boundaries; invariant asserted:
  unwinding leaves the frame count balanced.
- **Spec conformance:** test262 (official ECMA-262 suite) driven by its YAML
  frontmatter; only raw pass/fail counts are published — never a
  compatibility percentage (status.md).
- **Property/differential tests:** generated small programs vs. a test-only
  AST-walking reference evaluator (shared with B04); fuzzing mutated
  bytecode: no panic, no hang past the instruction budget.
- **Host-integration tests:** job-queue ordering (promise reactions vs.
  timers) against WHATWG HTML event-loop rules using a mock `HostHooks`.

## 8. Risks and open questions

1. **Value repr vs. zero-`unsafe` policy** (architecture §6): a tagged enum
   is safe but slow; NaN-boxing needs `unsafe`. v0 uses the enum; revisit
   with an ADR and measured evidence.
2. **`eval`/`with`** force dictionary-mode environment lookups on hot paths;
   cost unmeasured.
3. **`finally` abrupt-completion override** is the classic interpreter-bug
   source; the TryBegin/replay lowering needs differential tests.
4. **Proper tail calls** are normative in ECMA-262 for tail-position calls;
   conforming constrains frame allocation. Open: conform vs. document
   divergence until a JIT exists.
5. **Suspended frames pin the GC design** (moving vs. non-moving) — same
   unresolved item as B04 §8.
6. **Throughput without a JIT** will lag on real pages; inline caches are the
   planned mitigation but must not complicate v0 semantics.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| I1 | Dispatch loop over the B04 M2 subset (constants, arithmetic, jumps, calls); completion values | Planned |
| I2 | Exceptions: unwind, handler tables, try/catch/finally replay | Planned |
| I3 | Closures/upvalues, ordinary objects, prototype-chain ops, `new` | Planned |
| I4 | Generators/async resumption + job-queue integration via `HostHooks` | Planned |
| I5 | test262 harness running the interpreter; raw pass/fail counts in CI | Planned |

Depends on B04 milestones M1–M3 (front end and compiler) landing first.

---

Status: Planned
