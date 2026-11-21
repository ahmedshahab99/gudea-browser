# B12 — JavaScript Engine: Errors, Stack Traces and Debug Hooks

Blueprint for `gudea-javascript`'s error and debugging layer. Spec anchors:
ECMA-262 §19.5 (Error Objects, `cause`); TC39 Error Stacks proposal; WHATWG
HTML "report an exception" and muted errors; WHATWG Console Standard. Related:
[architecture.md](../architecture.md), [status.md](../status.md), B03–B05, B10.

## 1. Purpose and scope

In scope: the Error object model (Error, NativeError subtypes
EvalError/RangeError/ReferenceError/SyntaxError/TypeError/URIError,
AggregateError, `cause`), the Rust `JsError` carrier, `Error.prototype.stack`
capture/formatting, pc↔source mapping, breakpoint/step hooks, `debugger;`, and
the HTML "report an exception" bridge. Out of scope: unwinding mechanics
(`vm/except.rs`, B05), the devtools UI/wire protocol, source-map generation.

## 2. Current status

**Planned.** Verified by glob/grep: no `gudea-javascript` crate or error/stack/
debug code exists (`crates/gudea-javascript/**/*.rs` matches nothing; `crates/`
holds gudea-dom/html/css/browser/tests plus in-progress manifests). test262
remains "not yet measured" per [status.md](../status.md).

## 3. Proposed crate/module layout

All inside the single std-only `gudea-javascript` crate (ADR 0001 rule 5):

```text
crates/gudea-javascript/src/
  error/
    mod.rs         JsError: thrown Value + captured StackTrace
    kinds.rs       NativeError construction, message formatting
    stack.rs       StackFrame/StackTrace capture, lazy string formatting
    report.rs      HTML "report an exception" bridge via HostHooks
  debug/
    hooks.rs       DebugHooks trait, Resume actions
    breakpoints.rs Breakpoint, BreakpointSet, hit counts
    lines.rs       DebugInfo decode: pc <-> line/column
    stepping.rs    step-into/over/out state machine
    sourcemap.rs   minimal Source Map v3 reader (first-party JSON subset)
```

`vm/except.rs` (B05) calls into `error/` + `debug/` through small trait
objects; the reverse never happens, keeping the module graph acyclic.

## 4. Core data structures (sketches)

```rust
pub struct JsError { pub thrown: Value, pub stack: Option<StackTrace> }
pub struct StackTrace { frames: Vec<StackFrame> }        // innermost first
pub struct StackFrame {
    pub name: Option<InternedStr>, pub script: ScriptId,
    pub loc: SourceLocation,        // 1-based line; column convention §8
    pub kind: FrameKind,            // Function | Eval | Constructor |
                                    // Native | AsyncBoundary
}
pub struct Breakpoint {
    pub id: BreakpointId, pub script: ScriptId, pub line: u32,
    pub condition: Option<Rc<BytecodeFunction>>, pub hit_count: u32,
}
pub trait DebugHooks {
    fn on_script_load(&mut self, id: ScriptId, f: &BytecodeFunction);
    fn on_exception(&mut self, e: &JsError, caught: Option<SourceLocation>);
    fn on_breakpoint(&mut self, id: BreakpointId, f: &CallFrame) -> Resume;
    fn on_step(&mut self, f: &CallFrame) -> Resume;
}
pub enum Resume { Continue, StepInto, StepOver, StepOut }
```

Error objects are ordinary `JsObject`s (B07, `[[ErrorData]]` slots); `stack`
is a lazily formatted accessor that caches, so unread errors stay cheap on the
GC heap (B09). `DebugInfo` (B04) is the compiler-emitted pc→line table.

## 5. Key algorithms

| Algorithm | Approach | Complexity |
| --- | --- | --- |
| Stack capture | walk VM frames plus B10 `SuspendedFrame` async links; resolve pcs via `lines.rs`; tag native frames | O(d·log n) capture, O(f) format |
| pc → location | binary search over run-length line table | O(log n) |
| Throw notify | `vm/except.rs` fires `on_exception` at `Throw`; handler search (B05) yields caught vs uncaught; uncaught → `report.rs` | O(log h) unwind + O(1) hook |
| report an exception | HTML algorithm: muted-error check, host `error` event, Console Standard report | O(1) + host work |
| Breakpoints | `debug_active` dispatch flag; pc/line set at statement boundaries; conditions evaluate in-realm | 1 branch idle, O(1) active |
| Stepping | `StepOver` records frame depth, `StepOut` depth−1; resolved at call/return boundaries | O(1) per boundary |
| Source-map lookup | per-line decoded VLQ segments, binary search | O(log s) per mapping |
| `stack` string | lazy accessor formats once (`"TypeError: msg\n    at fn (url:line:col)"`) and caches | O(f) once |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `vm` (same crate) | in | throw path supplies frames/pcs; `error/` touches no registers |
| `gudea-webapi` | calls | host errors (DOMException — WHATWG DOM Standard / Web IDL names); reads `JsError` for handlers and `console.error`/`console.trace` (Console Standard) |
| `gudea-webapi` | implements | `HostHooks::report_exception`: window `error`/ErrorEvent, unhandled-rejection reporting (B10); no DOM types cross the boundary |
| `gudea-devtools` | consumes | `DebugHooks` stream, `StackTrace` data, breakpoint control, decoded source maps; wire protocol open (§8) |
| `gudea-engine` | orchestrates | script provenance (URL, classic/module per the WHATWG HTML scripting section); uncaught-error outcomes |

Direction stays acyclic: devtools/webapi → `gudea-javascript` → std only.

## 7. Testing strategy

- **Unit:** line-table round-trips; golden `stack` strings (frame ordering,
  `cause` chains); breakpoint hit counts; step state machine.
- **Conformance:** test262 for ECMA-262 §19.5 and `cause`; TC39 Error Stacks
  tests once they land in test262. Raw pass/fail counts only — never a
  compatibility percentage.
- **Property tests:** random programs under mock `DebugHooks`; invariants:
  frames innermost-first and never exceeding call depth; formatting is pure in
  captured frames; a breakpoint hits exactly once per line pass.
- **Host integration:** HTML report-an-exception with a mock host — muted
  cross-origin errors, `error` event ordering, unhandledrejection (B10).
- **Fuzz:** malformed Source Map v3 input and pathological stacks; decoders
  are total, no panic.

## 8. Risks and open questions

1. `Error.prototype.stack` is de-facto, not normative; the TC39 Error Stacks
   proposal may replace it. Mitigation: capture/format split stays stable.
2. Std-only vs. Source Map v3 JSON: a minimal first-party JSON reader is
   needed, or source maps slip past the first working version.
3. Debug-hook overhead must be near zero when detached; the `debug_active`
   flag is the design bet; not yet measured.
4. Columns: Source Map v3 counts UTF-16 units while B03 spans may track bytes;
   fix the convention before `lines.rs` freezes.
5. Async stack stitching shares suspended-frame/GC pinning questions (B09/B10).
6. Muted errors must mask cross-origin URLs exactly per HTML or stacks leak
   paths ([security.md](../security.md)).
7. DevTools wire protocol: CDP-compatible vs. first-party — open; owned by
   `gudea-devtools`.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| E1 | Error model + `JsError` through the B05 throw path (`cause`, NativeError kinds) | Planned |
| E2 | Line tables + `StackTrace` capture + lazy `Error.prototype.stack` | Planned |
| E3 | `report.rs`: HTML report-an-exception + Console Standard via `HostHooks` | Planned |
| E4 | `DebugHooks`: breakpoints, stepping, `debugger;` (no-op without a debugger) | Planned |
| E5 | Source Map v3 input + async stacks → devtools-ready export | Planned |

Depends on B04 `DebugInfo` and B05 milestones I1–I2.

---

Status: Planned
