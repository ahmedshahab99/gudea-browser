# B04 — JavaScript Engine: Bytecode Format and Compiler

Blueprint for the `gudea-javascript` pipeline: source → tokens →
ESTree-style AST → register bytecode → interpreter. Related:
[architecture.md](../architecture.md), [status.md](../status.md).

## 1. Purpose and scope

Define the bytecode format and the compiler lowering ECMAScript (ECMA-262)
ASTs into it, so interpreter, GC, and a later baseline JIT share one stable
IR. In scope: AST contract, scope analysis, instruction set v0, constant
pool, emission, disassembly, module/linker contract. Out of scope: value
representation, GC algorithm, JIT tiers, DOM bindings (owned by
`gudea-webapi`).

## 2. Current status

**Planned.** Verified against the workspace: `crates/` holds only
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`; no
`gudea-javascript` crate or bytecode code exists (grep over `crates/**/*.rs`
finds nothing). Nothing here is implemented. Per
[status.md](../status.md), no conformance percentage is claimed until
test262 actually runs ("not yet measured").

## 3. Proposed crate/module layout

Per [ADR 0001](../adr/0001-workspace-layout.md) rule 5, `gudea-javascript`
must not depend on `gudea-dom`; it is an engine-layer crate depending on
nothing in the workspace. DOM bindings live in `gudea-webapi`, which may
depend on both.

```text
crates/gudea-javascript/src/
  lexer/       JS tokenizer (goal symbols; regex/division disambiguation)
  parser/      ESTree-style AST + recursive-descent parser, error recovery
  scope/       scope analysis, identifier resolution, slot allocation
  bytecode/    OpCode, Inst encoding, BytecodeFunction, Constant pool
  compiler/    AST → bytecode lowering, jump resolution, peephole passes
  disasm/      readable disassembly (debug + test-failure output)
  value/       Value, interning (no unsafe in v0)
  vm/, gc/     (sibling scopes) interpreter and heap
  api.rs       public surface: compile(), Realm, HostHooks trait
```

Bytecode and compiler are modules, not separate crates (shared AST/Value
types). First-party code stays std-only per
[dependencies.md](../dependencies.md).

## 4. Core data structures (sketches)

```rust
/// 32-bit word. Formats: ABC (op + 3×8-bit), ABx (op + 16-bit const index),
/// AsBx (op + signed jump offset).
pub struct Inst(pub u32);

pub enum Constant {
    Null, Undefined,
    Int(i32), Float(f64), Str(InternedStr), BigInt(String),
    Func(Rc<BytecodeFunction>),        // nested functions / closures
}

pub struct BytecodeFunction {
    pub name: Option<InternedStr>,
    pub param_count: u16,
    pub reg_count: u16,                // frame size = max live registers
    pub code: Vec<Inst>,
    pub consts: Vec<Constant>,
    pub handlers: Vec<ExceptionRange>, // pc ranges → handler pc + reg
    pub upvalues: Vec<UpvalueDesc>,    // capture parent reg / parent upvalue
    pub debug: Option<DebugInfo>,      // pc → source line (on in v0)
}
```

Instruction families (v0): `LoadConst`/`Move`, arithmetic and comparison
(strict and non-strict), `GetProp`/`SetProp`/`GetElem`/`SetElem`,
`Call`/`CallMethod`/`New`, `Jump`/`JumpIfTrue/False/Nullish`, `MakeClosure`/
`GetUpval`/`SetUpval`, `Return`, `Throw`, `TryBegin/TryEnd`, iterator ops,
`Await`/`Yield` markers. Register-based, not stack-based: fewer dispatches
per expression, simple frames, direct path to a register-machine JIT.

## 5. Key algorithms

| Pass | Work | Complexity |
| --- | --- | --- |
| Lex + parse | source → AST, one-token lookahead | O(n) source length |
| Scope analysis | resolve identifiers to register/upvalue/global slot; hoist `var`/functions; detect strict mode and Annex B cases | O(a) AST nodes |
| Constant interning | dedupe strings/floats via hash map | O(a) amortized |
| Emission + backpatching | one AST walk emits `Inst`s; jump targets patched when labels close (forward-ref list per label) | O(a) time and code size |
| Peephole | constant folding, dead-jump threading, `Move` coalescing | O(code) per pass |

Generators/async: `Yield`/`Await` capture the register frame as a heap
object resumable at the saved pc — no stack slicing in v0.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-webapi` | calls this crate | `compile(source, kind: Script\|Module) -> BytecodeFunction`, errors as `Vec<Diagnostic>` (compiler is total: never panics); `Realm::run_function()`; host objects via a `HostObject` trait implemented in `gudea-webapi` |
| host, upward | this crate calls out | `HostHooks`: job queue (promise reactions, per the WHATWG HTML event-loop integration), microtasks, timers, `console`, unhandled-rejection reporting; no concrete DOM type crosses the boundary |
| `gudea-html` | indirect | `<script>` text arrives as source; classic-vs-module kind decided per the WHATWG HTML scripting section |
| `gudea-engine` | orchestrates | owns when scripts run in the page lifecycle; receives `Result`-shaped outcomes |

Graph stays acyclic: `gudea-webapi` → `gudea-javascript` → (std only).

## 7. Testing strategy

- **Unit tests:** lexer streams (ASI, template literals, regex-vs-division),
  parser AST shapes, slot allocation, golden-file disassembly pinning exact
  `Inst` output.
- **Compiler/VM agreement:** per construct, run compiled bytecode and assert
  results, exceptions, side-effect order.
- **Spec conformance:** test262 (the ECMA-262 official suite) through a
  harness reading its YAML frontmatter; only raw pass/fail counts are
  published, never a compatibility percentage.
- **Property tests:** random small programs compiled/executed vs. a
  test-only AST-walking reference evaluator; bytecode serialization
  round-trip (bytes → `BytecodeFunction` → bytes).
- **Fuzzing:** mutated sources into parser/compiler under approved test-only
  tooling ([dependencies.md](../dependencies.md)); invariant: no panic, no
  infinite loop.

## 8. Risks and open questions

1. **Annex B** (ECMA-262 normative optional annex) web-compat behaviors
   (function-in-block, `for`-loop closure capture) are needed for real
   pages; placement between scope analysis and emission is open.
2. **`eval` / `with`** defeat static slot allocation; provisional answer: an
   environment-object escape hatch per affected scope (dictionary lookups);
   hot-path cost unmeasured.
3. **Encoding limits:** 8-bit operand fields overflow on >255 registers or
   large constant pools; needs `Ext` prefix words — revisit on a large
   real-world script.
4. **Value repr / NaN-boxing** needs `unsafe`, conflicting with the
   zero-`unsafe` first-party policy (architecture §6).
5. **Async/generator frame capture** must not constrain the future GC
   (moving vs. non-moving heap) — unresolved.
6. **Module graph** (cycles, live bindings, dynamic `import()`): binding
   cells at link time vs. runtime — deferred until classic scripts are solid.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | Lexer + parser for the expression/statement core; AST contract frozen like `gudea-html`'s `token.rs` | Planned |
| M2 | Bytecode format v0 (`Inst`, `Constant`, `BytecodeFunction`) + disassembler | Planned |
| M3 | Compiler for the M1 subset: scopes, jumps, calls; golden disassembly tests | Planned |
| M4 | Interpreter loop over bytecode; exceptions, closures, prototype property ops | Planned |
| M5 | test262 harness in CI; raw pass/fail counts published | Planned |
| M6 | Generators/async, modules, Annex B hardening → first-working-version gate | Planned |

---

Status: Design complete
