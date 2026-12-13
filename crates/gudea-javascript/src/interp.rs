//! The GUDEA JavaScript interpreter: AST-walking evaluation core.
//!
//! # Architecture choice (honest note)
//!
//! The b04/b05 blueprints describe a bytecode compiler + register VM. That
//! design is **Planned**; this milestone implements a correct **AST-walking
//! interpreter** over the existing parser output instead (the standard
//! "reference evaluator" of b05 §7). The evaluator walks [`crate::ast`]
//! nodes directly with lexical [`crate::env`] chains. No bytecode exists or
//! is claimed. `Rc<RefCell<_>>` reference cycles (closure ↔ environment) are
//! handled by the deterministic, **host-driven** collector in [`crate::gc`],
//! invoked explicitly via [`Interp::collect_garbage`] — never implicitly.
//!
//! # Coverage and status
//!
//! ## Implemented and tested
//!
//! - **Expressions**: literals (incl. all numeric literal forms), identifiers
//!   (with `typeof` undeclared handling), `this`, `new.target`, member and
//!   computed access, optional chains (`?.`), calls, `new`, unary (`! - + ~
//!   typeof void delete`), `++`/`--`, all binary arithmetic/bitwise/shift/
//!   comparison operators with real `ToPrimitive`/`ToNumber`/`ToString`
//!   coercion for common cases (string `+` concat vs. numeric add, `==` vs
//!   `===`), relational string-vs-number comparison, `in`, `instanceof`,
//!   logical `&&`/`||`/`??` with short-circuit value return, conditional,
//!   assignment incl. all compound forms, destructuring assignment (array/
//!   object patterns, defaults, rest), spread in array literals and call
//!   arguments, template literals with `${}`, comma sequences.
//! - **Statements**: blocks, `var`/`let`/`const` (see [`crate::env`] for the
//!   exact hoisting/TDZ rules), `if`, `while`, `do-while`, `for` (all heads,
//!   with correct per-iteration `let` capture), `for-in` (object keys,
//!   insertion order), `for-of` (arrays and strings), `switch` with
//!   fall-through and `default` semantics, `try`/`catch`/`finally` incl.
//!   `finally` overriding pending returns/throws, `throw` of any value,
//!   labeled statements, `break`/`continue` (incl. labels), `return`,
//!   empty statements, `debugger` (no-op), function declarations,
//!   minimal classes (constructor + methods + getters/setters + `extends` +
//!   `super(...)`/`super.x`), object-literal methods and accessors.
//! - **Functions**: declarations/expressions/arrows, closures over the
//!   defining environment, `this` (sloppy plain calls get the global object;
//!   arrows capture lexically),
//!   `new` + constructors + `new.target`, minimal `arguments` array.
//! - **Errors**: [`JsError`] with message + line/column from AST spans;
//!   thrown JS values vs. engine errors distinguished (see
//!   [`crate::error`]).
//!
//! ## Planned / unsupported at runtime (parsed but never faked)
//!
//! - Bytecode compiler + VM (b04/b05). Cycle collection is implemented in
//!   [`crate::gc`] but is explicit/host-driven by design.
//! - `async`/`await` and generators — **Implemented and tested** via a
//!   deterministic execution-trace replay driver (see the coroutine trace
//!   section in this module). `for await`, async generators and top-level
//!   `await` remain **Planned** (honest engine / syntax errors). Loops with
//!   side-effecting update expressions around a suspension are a documented
//!   limitation of replay.
//! - Modules: `import`/`export` items are handled by [`crate::module`]
//!   (linking + evaluation with live bindings) — **Implemented and tested**.
//!   Registry-based dynamic `import()` is implemented there too (see
//!   [`crate::module`]); `import.meta` remains parse-only / **Planned**.
//! - BigInt — **Planned**. `with` — **Planned**. Direct `eval` — **Planned**.
//! - Class fields, private names (`#x`), static blocks, computed method keys
//!   with side effects ordering quirks — fields/private/static blocks raise
//!   an engine error when a class containing them is evaluated.
//! - Deterministic builtin subset ([`crate::builtins`]) — **Implemented and
//!   tested**: `Array.prototype` (10 methods), `String.prototype` (12 methods
//!   incl. `match`/`search`/`replace`), `Object` statics, `Math` (no `random`),
//!   global conversions and `Array.isArray`, plus `undefined`/`NaN`/`Infinity`.
//!   The `Error` family has real prototypes (`instanceof` works),
//!   `Function.prototype.call`/`apply` work for JS and native functions,
//!   and [`crate::json`] supplies `JSON.parse`/`JSON.stringify`.
//!   [`crate::mapset`] supplies `Map`/`Set` (documented subset, incl.
//!   `Object.create`/`getPrototypeOf`/`setPrototypeOf` cycle semantics in
//!   [`crate::builtins`]).
//!   `globalThis`, boxed wrappers and full property attributes —
//!   **Planned**. [`crate::promise`] supplies `Promise` and the host-driven
//!   microtask queue.
//! - Property attributes (writable/enumerable/configurable), symbols,
//!   proxies, proper tail calls — **Planned**.
//!
//! Documented divergences: sloppy plain calls bind `this` to a synthetic
//! global object (identity is stable per interpreter, but global *bindings*
//! are not properties of it — `globalThis` is **Planned**); strict functions
//! are not distinguished at runtime, so they also receive that object;
//! writes to primitive receivers throw `TypeError`, `delete` of bare
//! identifiers is rejected,
//! duplicate `let` names are not diagnosed, `for-in` key order is integer
//! indices ascending then property insertion order (spec agrees for
//! ordinary objects), string comparison uses code-point order (spec uses
//! UTF-16 code units — divergent only for astral vs. some BMP characters).
//!
//! AST note: [`Stmt::ForIn`]/[`Stmt::ForOf`] do not record the head's
//! declaration kind (`var`/`let`/`const` is dropped by the parser). The
//! interpreter recovers it from the source text between the head
//! parenthesis and the target pattern (exactly the one keyword token the
//! parser consumed there) — see [`for_head_decl_kind`].

use crate::ast::{
    ArrowBody, Class, ClassMember, Expr, ForInit, Function, MethodDef, MethodKind, ObjectPatProp,
    ObjectProp, Pattern, Program, PropKey, Stmt, TemplateExpr, VarDecl, VarKind,
};
use crate::env::{Binding, BindingKind, Env, EnvRef};
use crate::error::{JsError, JsErrorKind, SuspendKind, SuspendSignal};
use crate::gc::{GcArena, GcRoots, GcStats};
use crate::regexp::RegExpData;
use crate::span::Span;
use crate::value::{
    find_property_raw, number_to_js_string, parse_array_index, parse_number_literal, ClassInfo,
    FuncBody, JsFunction, JsObject, NativeFn, ObjectKind, ObjectRef, Property, Value,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Statement completion: normal (with an optional completion value) or an
/// abrupt completion. Thrown errors travel as `Err(JsError)`.
#[derive(Debug, Clone)]
pub(crate) enum Flow {
    /// Normal completion; `Some(v)` produced a completion value.
    Normal(Option<Value>),
    /// `break [label]`.
    Break(Option<String>),
    /// `continue [label]`.
    Continue(Option<String>),
    /// `return [value]`.
    Return(Value),
}

/// Environment + enclosing labels shared by the loop executors
/// (`exec_for`/`exec_for_items`/`exec_for_in`/`exec_for_of`).
struct LoopEnv<'a> {
    env: &'a EnvRef,
    labels: &'a [String],
}

/// Per-call evaluation context: `this`, `new.target`, `super` home.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub this: Value,
    pub new_target: Value,
    pub super_info: Option<Rc<ClassInfo>>,
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx {
            this: Value::Undefined,
            new_target: Value::Undefined,
            super_info: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Coroutine execution traces
// ---------------------------------------------------------------------------
//
// The evaluator is a synchronous AST walker. To suspend it at `await`/`yield`
// without threads or `unsafe`, we record a **deterministic execution trace**:
// every statement/expression evaluation is a numbered step whose completed
// result is memoized. When a coroutine suspends, the caller keeps the trace and
// the live environment/context. On resumption the body is evaluated again from
// the top, but every recorded step returns its memoized result without
// re-executing (so side effects happen exactly once). Steps before the
// suspension are skipped this way; the suspended step receives the injected
// value (or a thrown/returned completion) and new steps are recorded normally.
//
// This is honest about its cost: replay is O(n) in the number of steps already
// executed, and it relies on the program being deterministic across replay
// (which it is for this single-threaded evaluator: conditions and callees are
// themselves memoized steps). It is deliberately *not* a native stackful
// coroutine, and no such claim is made.
//
// Step results are not the only state a replay needs. Most mutable state lives
// in environments that stay alive across the suspension (`AsyncState::env`,
// `GeneratorState::env` and their outer chains), so replay simply continues
// from the last live value. A `for (let ...)` loop is the exception: the
// interpreter creates a **fresh per-iteration environment** for every
// iteration ([`Interp::exec_for`]) and drops it when the suspension unwinds, so
// a replay would re-derive the loop variable from the initializer instead of
// continuing from the iteration that suspended. The trace therefore also
// records, keyed by the loop statement's step id:
//
// - the cursor position just after the head initializer ran, so a replay can
//   jump over the initializer (its step ids are positional and must line up,
//   but its effects are already live — or re-supplied by the snapshot below);
// - the iteration index and the iteration environment's bindings at each
//   suspension ([`LoopSnapshot`]), restored when the replay reaches that
//   iteration;
// - the bindings of every block environment the suspension unwound out of
//   ([`Trace::env_snapshots`]), restored into the freshly created block
//   environment on replay (this is what keeps a loop body's own `let`
//   declarations — and any nested block scope — usable after resumption).
//
// Only the latest suspension of each loop is kept (an earlier one can no
// longer be reached by a replay) and every record is dropped when its
// construct completes, so memory stays bounded by the nesting depth of
// suspending loops/blocks and the size of their scopes. Scopes the interpreter
// creates outside a `Stmt::Block` (a `catch` clause's scope, a `switch` body)
// are not snapshotted: a local declared there and read after a resumption stays
// in its temporal dead zone (documented remaining limitation).

#[derive(Clone, Debug)]
enum StepResult {
    Value(Value),
    Flow(Flow),
}

/// Replay state of one lexical `for` loop that a coroutine suspended inside.
#[derive(Clone)]
struct LoopSnapshot {
    /// 0-based index of the iteration that was executing when the suspension
    /// unwound out of the loop.
    iter: usize,
    /// Bindings of the per-iteration environment at the suspension. Only
    /// lexical (`let`/`const`) heads need this: a `var` head writes to the live
    /// chain, which survives the suspension.
    bindings: Vec<(String, Binding)>,
}

/// State of one active `yield*` delegation (keyed by the yielding node id).
#[derive(Clone)]
struct DelegateState {
    iterator: Value,
    /// Cached `next()` results: (yielded/return value, done, return value).
    cache: Vec<(Value, bool, Value)>,
    /// How many cached results have already been consumed by replay.
    cursor: usize,
}

/// What the driver injects at the suspended step when a coroutine resumes.
#[derive(Clone, Debug)]
pub(crate) enum Inject {
    /// `next(v)` / a fulfilled `await` — the expression evaluates to `v`.
    Value(Value),
    /// `throw(e)` / a rejected `await` — the expression throws `e`.
    Throw(Value),
    /// `return(v)` — the coroutine completes abruptly with `v`.
    Return(Value),
}

#[derive(Clone)]
pub(crate) struct Trace {
    /// Total number of step ids ever assigned.
    next_id: usize,
    /// Replay position: the next step id to be visited.
    cursor: usize,
    /// Memoized results of completed steps.
    results: HashMap<usize, StepResult>,
    /// Number of descendant step ids consumed while each step ran. Used on
    /// replay to jump over a memoized step's whole subtree in one move.
    subtree_len: HashMap<usize, usize>,
    /// The step id at which the coroutine is currently suspended.
    target: usize,
    /// Injection to apply when `target` is reached again.
    inject: Option<Inject>,
    /// Active `yield*` delegations.
    delegates: HashMap<usize, DelegateState>,
    /// Replay state of loops a suspension unwound out of, keyed by loop step id.
    loops: HashMap<usize, LoopSnapshot>,
    /// Cursor position just after each loop's head initializer ran, keyed by
    /// loop step id. Lets a replay skip the initializer's steps as a unit.
    loop_init_end: HashMap<usize, usize>,
    /// Bindings of block environments a suspension unwound out of, keyed by
    /// block-statement step id (each visit of a block has its own id).
    env_snapshots: HashMap<usize, Vec<(String, Binding)>>,
}

impl Trace {
    fn new() -> Trace {
        Trace {
            next_id: 0,
            cursor: 0,
            results: HashMap::new(),
            subtree_len: HashMap::new(),
            target: 0,
            inject: None,
            delegates: HashMap::new(),
            loops: HashMap::new(),
            loop_init_end: HashMap::new(),
            env_snapshots: HashMap::new(),
        }
    }

    /// Peek at the next step id without consuming it.
    fn begin(&self) -> (usize, bool) {
        (self.cursor, self.cursor < self.next_id)
    }

    /// True while this trace is re-running already recorded steps.
    fn replaying(&self) -> bool {
        self.cursor < self.next_id
    }

    /// We are about to really execute step `id`.
    fn advance(&mut self, id: usize) {
        self.cursor = id + 1;
    }

    /// Skip a memoized step (and its recorded subtree) on replay.
    fn skip(&mut self, id: usize) -> Option<StepResult> {
        let result = self.results.get(&id).cloned()?;
        let len = self.subtree_len.get(&id).copied().unwrap_or(0);
        self.cursor = id + 1 + len;
        Some(result)
    }

    fn complete(&mut self, id: usize, result: StepResult) {
        let len = self.cursor.saturating_sub(id + 1);
        self.subtree_len.insert(id, len);
        self.results.insert(id, result);
        if self.cursor > self.next_id {
            self.next_id = self.cursor;
        }
    }

    /// Mark `id` as the suspension point (its result is intentionally absent).
    fn note_suspend(&mut self, id: usize) {
        self.target = id;
        if self.cursor > self.next_id {
            self.next_id = self.cursor;
        }
    }

    /// Prepare a replay from the beginning with `inject` at the target step.
    fn set_inject(&mut self, inject: Inject) {
        self.inject = Some(inject);
        self.cursor = 0;
    }

    /// Note that a suspension unwound through the loop with step id `id`
    /// while iteration `iter` was executing (see [`LoopSnapshot`]).
    fn note_loop_suspend(&mut self, id: usize, iter: usize, env: &EnvRef) {
        self.loops.insert(
            id,
            LoopSnapshot {
                iter,
                bindings: Env::snapshot_bindings(env),
            },
        );
    }

    /// Position of the first step after the loop's head initializer.
    fn loop_init_end(&self, id: usize) -> Option<usize> {
        self.loop_init_end.get(&id).copied()
    }

    /// Note that a suspension unwound out of the block whose statement step is
    /// `id`, whose environment would otherwise be lost.
    fn note_env_suspend(&mut self, id: usize, env: &EnvRef) {
        self.env_snapshots.insert(id, Env::snapshot_bindings(env));
    }
}

thread_local! {
    /// Active coroutine trace, if any. Ordinary function calls temporarily
    /// remove it so their (uncoroutine) steps are not recorded — otherwise a
    /// replay would skip them and step ids would drift.
    static ACTIVE_TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
    /// Step id currently being evaluated (set by the traced wrappers).
    static CURRENT_STEP: Cell<usize> = const { Cell::new(0) };
}

fn trace_begin() -> (Option<usize>, bool) {
    ACTIVE_TRACE.with(|t| {
        let b = t.borrow();
        match b.as_ref() {
            Some(tr) => {
                let (id, replay) = tr.begin();
                (Some(id), replay)
            }
            None => (None, false),
        }
    })
}

fn trace_skip(id: usize) -> Option<StepResult> {
    ACTIVE_TRACE.with(|t| {
        let mut b = t.borrow_mut();
        b.as_mut().and_then(|tr| tr.skip(id))
    })
}

fn trace_advance(id: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.advance(id);
        }
    });
}

fn trace_complete(id: usize, result: StepResult) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.complete(id, result);
        }
    });
}

fn trace_note_suspend(id: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.note_suspend(id);
        }
    });
}

fn trace_set_current(id: usize) -> usize {
    CURRENT_STEP.with(|c| c.replace(id))
}

fn trace_restore_current(old: usize) {
    CURRENT_STEP.with(|c| c.set(old));
}

fn trace_current() -> usize {
    CURRENT_STEP.with(|c| c.get())
}

fn trace_take_inject(id: usize) -> Option<Inject> {
    ACTIVE_TRACE.with(|t| {
        let mut b = t.borrow_mut();
        match b.as_mut() {
            Some(tr) if tr.target == id => tr.inject.take(),
            _ => None,
        }
    })
}

fn trace_take() -> Option<Trace> {
    ACTIVE_TRACE.with(|t| t.borrow_mut().take())
}

fn trace_install(tr: Trace) {
    ACTIVE_TRACE.with(|t| *t.borrow_mut() = Some(tr));
}

fn trace_delegate(id: usize) -> Option<DelegateState> {
    ACTIVE_TRACE.with(|t| {
        t.borrow()
            .as_ref()
            .and_then(|tr| tr.delegates.get(&id).cloned())
    })
}

fn trace_set_delegate(id: usize, state: DelegateState) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.delegates.insert(id, state);
        }
    });
}

/// True while the active trace is replaying recorded steps (never during the
/// first execution of a coroutine body, and never outside a coroutine).
fn trace_replaying() -> bool {
    ACTIVE_TRACE.with(|t| t.borrow().as_ref().is_some_and(|tr| tr.replaying()))
}

/// Replay state recorded for the loop whose statement step is `id`, if any.
fn trace_loop_snapshot(id: usize) -> Option<LoopSnapshot> {
    ACTIVE_TRACE.with(|t| {
        t.borrow()
            .as_ref()
            .and_then(|tr| tr.loops.get(&id).cloned())
    })
}

/// Cursor position just after the loop's head initializer, if it already ran.
fn trace_loop_init_end(id: usize) -> Option<usize> {
    ACTIVE_TRACE.with(|t| t.borrow().as_ref().and_then(|tr| tr.loop_init_end(id)))
}

/// Record where a loop's head initializer ends (`cursor` now).
fn trace_set_loop_init_end(id: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            let cursor = tr.cursor;
            tr.loop_init_end.insert(id, cursor);
        }
    });
}

/// Move the replay cursor forward to `new_cursor`, skipping recorded steps
/// whose effects are already reflected in the live environment.
fn trace_jump_to(new_cursor: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            if new_cursor > tr.cursor {
                tr.cursor = new_cursor;
            }
        }
    });
}

/// Record loop replay state when a suspension unwinds through a loop.
fn note_loop_suspend(err: &JsError, id: usize, iter: usize, env: &EnvRef) {
    if matches!(err.kind, JsErrorKind::Suspend(_)) {
        ACTIVE_TRACE.with(|t| {
            if let Some(tr) = t.borrow_mut().as_mut() {
                tr.note_loop_suspend(id, iter, env);
            }
        });
    }
}

/// Drop the replay state of a loop that finished (it can no longer be
/// reached by a replay from the top, and keeping it would grow memory in
/// long-running coroutines).
fn trace_clear_loop(id: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.loops.remove(&id);
            tr.loop_init_end.remove(&id);
        }
    });
}

/// Environment bindings recorded for the block whose statement step is `id`,
/// if a suspension unwound out of it.
fn trace_env_snapshot(id: usize) -> Option<Vec<(String, Binding)>> {
    ACTIVE_TRACE.with(|t| {
        t.borrow()
            .as_ref()
            .and_then(|tr| tr.env_snapshots.get(&id).cloned())
    })
}

/// Record a block environment's bindings when a suspension unwinds out of it.
fn note_env_suspend(err: &JsError, id: usize, env: &EnvRef) {
    if matches!(err.kind, JsErrorKind::Suspend(_)) {
        ACTIVE_TRACE.with(|t| {
            if let Some(tr) = t.borrow_mut().as_mut() {
                tr.note_env_suspend(id, env);
            }
        });
    }
}

/// Drop the recorded bindings of a block that completed.
fn trace_clear_env(id: usize) {
    ACTIVE_TRACE.with(|t| {
        if let Some(tr) = t.borrow_mut().as_mut() {
            tr.env_snapshots.remove(&id);
        }
    });
}

/// Shared state behind dynamic `import()` (registry-based V1, see
/// [`crate::module`]). One instance is shared — via `Rc` — between a
/// `ModuleGraph`, its interpreter, and every later interpreter created for
/// callbacks of functions that graph produced, so the namespace cache and
/// the already-loaded module sources survive the graph itself.
pub(crate) struct DynamicImportState {
    /// `(specifier, promise)` pairs recorded while a module graph is
    /// evaluating; the graph settles them as it processes its queue.
    pub(crate) pending: Vec<(String, Value)>,
    /// Namespaces of modules that have finished evaluating, by specifier.
    /// Repeated `import()` of a specifier resolves to the same object.
    pub(crate) cache: HashMap<String, Value>,
    /// Source text of every module loaded so far, by specifier. Lets a
    /// dynamic import that happens *after* graph evaluation build a fresh
    /// graph over the interpreter's shared global environment.
    pub(crate) sources: HashMap<String, String>,
    /// Global environment of the owning graph's interpreter (set once the
    /// graph exists).
    pub(crate) global: Option<EnvRef>,
    /// GC arena of the owning graph's interpreter.
    pub(crate) arena: Option<Rc<GcArena>>,
    /// True while a module graph is inside its evaluation entry points.
    /// While active, `import()` records a pending request instead of
    /// evaluating inline (the interpreter is borrowed by the graph then).
    pub(crate) active: bool,
}

impl DynamicImportState {
    pub(crate) fn new() -> Self {
        DynamicImportState {
            pending: Vec::new(),
            cache: HashMap::new(),
            sources: HashMap::new(),
            global: None,
            arena: None,
            active: false,
        }
    }
}

/// Shared handle to a [`DynamicImportState`].
pub(crate) type DynamicImportStateRef = Rc<RefCell<DynamicImportState>>;

thread_local! {
    static DYNAMIC_IMPORT_STATE: RefCell<Option<DynamicImportStateRef>> =
        const { RefCell::new(None) };
}

/// The registry installed on this thread, if any. Mirrors the thread-local
/// promise-prototype registry in [`crate::promise`]: the engine is
/// single-threaded (`Rc` values), so this is the channel through which
/// callback interpreters (which are created fresh by `call_raw`) can still
/// reach the registry of the graph that produced their functions.
pub(crate) fn current_dynamic_import_state() -> Option<DynamicImportStateRef> {
    DYNAMIC_IMPORT_STATE.with(|s| s.borrow().clone())
}

/// Install `state` as this thread's dynamic-import registry, replacing any
/// previous one. Called by [`crate::module::ModuleGraph`] when it creates
/// its shared interpreter.
pub(crate) fn install_dynamic_import_state(state: DynamicImportStateRef) {
    DYNAMIC_IMPORT_STATE.with(|s| *s.borrow_mut() = Some(state));
}

/// The AST-walking interpreter (see module docs).
pub struct Interp {
    source: Rc<str>,
    global: EnvRef,
    /// The synthetic global object used as the default `this` for a plain
    /// function call in sloppy (non-strict) code. Identity is stable for the
    /// lifetime of the interpreter. Bindings live in `global` (an [`EnvRef`]),
    /// not on this object, because global object property semantics are
    /// **Planned**; this value exists so `this !== undefined` in sloppy calls.
    global_this: Value,
    /// The synthetic `RegExp.prototype` object. RegExp literals use it as
    /// their prototype so `test`, `exec`, `source`, `flags` and `lastIndex`
    /// resolve through the same path as `new RegExp(...)` instances.
    regexp_proto: ObjectRef,
    /// `Function.prototype`, used as the prototype of every user function so
    /// `call`/`apply` and `instanceof Function` resolve through a real chain.
    function_proto: ObjectRef,
    /// Error constructor name -> its real prototype object. Used by `catch`
    /// to materialize runtime errors with the correct `instanceof` identity.
    error_protos: HashMap<String, ObjectRef>,
    /// While a module body runs, assignments to unbound names are
    /// `ReferenceError` instead of creating implicit globals (strict mode).
    module_strict: bool,
    /// Weak-reference registry for every object/environment created under
    /// this interpreter. Collection is explicit only (see `collect_garbage`).
    arena: Rc<GcArena>,
    /// Additional strong roots owned by the host (e.g. Values captured inside
    /// `NativeFn` closures). Tracing cannot see inside opaque Rust closures.
    gc_roots: Vec<Value>,
    /// Additional environment roots owned by the host (active scopes).
    gc_env_roots: Vec<EnvRef>,
    /// Registry consulted by `import(...)`. Installed by
    /// [`crate::module::ModuleGraph`] on its shared interpreter; also read
    /// from a thread-local slot so interpreters created later for callbacks
    /// (`call_raw`, promise reactions, coroutine forks) keep resolving
    /// against the same registry. `None` until a module graph installs one
    /// (plain scripts then reject dynamic imports).
    dynamic_imports: Option<DynamicImportStateRef>,
}

impl Interp {
    /// Create an interpreter with a fresh global environment (builtins
    /// installed) for `source` (used for error locations).
    pub fn new(source: &str) -> Interp {
        let arena = Rc::new(GcArena::new());
        let global: EnvRef;
        let error_protos: HashMap<String, ObjectRef>;
        let regexp_proto: ObjectRef;
        let function_proto: ObjectRef;
        let global_this: Value;
        {
            // Track all construction-time objects (builtins, prototypes, the
            // synthetic global object) in this interpreter's arena. The guard
            // restores the previous active arena for nested interpreters.
            let _gc_guard = crate::gc::enter_arena(&arena);
            global = Env::global();
            error_protos = install_builtins(&global, source);
            regexp_proto = match Env::try_get(&global, "RegExp").ok().flatten() {
                Some(regexp) => match find_property_raw(&regexp, "prototype") {
                    Some(Property::Data(Value::Object(o))) => o,
                    _ => JsObject::ordinary(None),
                },
                None => JsObject::ordinary(None),
            };
            function_proto = match Env::try_get(&global, "Function").ok().flatten() {
                Some(f) => match find_property_raw(&f, "prototype") {
                    Some(Property::Data(Value::Object(o))) => o,
                    _ => JsObject::ordinary(None),
                },
                None => JsObject::ordinary(None),
            };
            global_this = Value::Object(JsObject::ordinary(None));
        }
        Interp {
            source: Rc::from(source),
            global,
            global_this,
            regexp_proto,
            function_proto,
            error_protos,
            module_strict: false,
            arena,
            gc_roots: Vec::new(),
            gc_env_roots: Vec::new(),
            dynamic_imports: current_dynamic_import_state(),
        }
    }

    /// Create an interpreter with builtins **and** host-provided globals
    /// installed. Hosts are declared as builtin bindings in the global
    /// environment, so they are visible to every function the script creates
    /// (functions capture the global environment).
    ///
    /// Host globals may be primitives or objects — in particular objects
    /// built from [`crate::value::JsObject`] with
    /// [`crate::value::ObjectKind::Native`] callable properties, which is how
    /// embedding crates (e.g. `gudea-webapi`) expose host APIs without any
    /// `unsafe` code. Redeclaration of an existing name overwrites it.
    pub fn new_with_hosts<I>(source: &str, hosts: I) -> Interp
    where
        I: IntoIterator<Item = (String, Value)>,
    {
        let mut interp = Interp::new(source);
        for (name, value) in hosts {
            interp.install_host(&name, value);
        }
        interp
    }

    /// Install (or replace) a host binding in this interpreter's global
    /// environment. Safe to call at any time, including after a program has
    /// already run.
    ///
    /// The value's object graph is registered with the collector and rooted:
    /// the host is handing it to the interpreter, so it must stay alive.
    pub fn install_host(&mut self, name: &str, value: Value) {
        self.add_gc_root(value.clone());
        Env::declare(&self.global, name, value, BindingKind::Builtin);
    }

    /// The interpreter's global environment, exposed so a host can build
    /// forwarding objects (e.g. a `window` alias) with its own accessors.
    pub fn global_env(&self) -> EnvRef {
        self.global.clone()
    }

    // -- explicit, host-driven cycle collection -----------------------------

    /// The weak-reference arena used by this interpreter.
    pub fn gc_arena(&self) -> Rc<GcArena> {
        self.arena.clone()
    }

    /// Register an object graph with the collector **without** rooting it.
    /// Useful for host objects created outside evaluation that the host does
    /// not want to keep alive across collections.
    pub fn register_gc_value(&self, value: &Value) {
        self.arena.register_value(value);
    }

    /// Keep `value` alive across collections.
    ///
    /// Values a host owns but that the collector cannot see — most notably
    /// Values captured inside a Rust `NativeFn` closure — must be registered
    /// here (or passed in a custom [`GcRoots`]). Otherwise a collection may
    /// cut their properties. In contrast, values reachable through a **JS**
    /// closure are traced automatically via `JsFunction::env`.
    pub fn add_gc_root(&mut self, value: Value) {
        self.arena.register_value(&value);
        self.gc_roots.push(value);
    }

    /// Stop treating `value` as a host root (compares by pointer identity for
    /// objects, by value for primitives).
    pub fn remove_gc_root(&mut self, value: &Value) {
        self.gc_roots.retain(|v| !v.strict_equals(value));
    }

    /// Keep an environment (e.g. an active scope) alive across collections.
    pub fn add_gc_root_env(&mut self, env: EnvRef) {
        self.arena.register_env(&env);
        self.gc_env_roots.push(env);
    }

    /// Run one cycle collection and return measured statistics.
    ///
    /// This is the **only** way collection happens: nothing in evaluation
    /// calls it, so there are no observable GC timing effects. Roots are the
    /// global environment, the synthetic global object, the well-known
    /// prototypes, all host globals installed via [`Interp::install_host`],
    /// and any extra roots added with [`Interp::add_gc_root`] /
    /// [`Interp::add_gc_root_env`].
    pub fn collect_garbage(&self) -> GcStats {
        let mut roots = GcRoots::new();
        roots.add_env(&self.global);
        roots.add_value(&self.global_this);
        roots.add_value(&Value::Object(self.regexp_proto.clone()));
        roots.add_value(&Value::Object(self.function_proto.clone()));
        for proto in self.error_protos.values() {
            roots.add_value(&Value::Object(proto.clone()));
        }
        for env in &self.gc_env_roots {
            roots.add_env(env);
        }
        for value in &self.gc_roots {
            roots.add_value(value);
        }
        self.arena.collect(&roots)
    }

    /// Evaluate a parsed program; returns the program completion value.
    pub fn run_program(&mut self, program: &Program) -> Result<Value, JsError> {
        let _gc_guard = crate::gc::enter_arena(&self.arena);
        let mut ctx = Ctx::default();
        let env = self.global.clone();
        let flow = self.exec_stmt_list(&program.body, &env, &mut ctx)?;
        Ok(match flow {
            Flow::Normal(Some(v)) => v,
            _ => Value::Undefined,
        })
    }

    /// Run an already-linked module body in its own environment. All
    /// `import`/`export` items must have been lowered to ordinary statements
    /// by [`crate::module`] (this evaluator deliberately stays module-agnostic).
    pub(crate) fn run_module_stmts(
        &mut self,
        stmts: &[Stmt],
        env: &EnvRef,
    ) -> Result<Value, JsError> {
        let _gc_guard = crate::gc::enter_arena(&self.arena);
        let mut ctx = Ctx::default();
        let flow = self.exec_stmt_list(stmts, env, &mut ctx)?;
        Ok(match flow {
            Flow::Normal(Some(v)) => v,
            _ => Value::Undefined,
        })
    }

    /// Hoist a module body's declarations *without* executing it. Called for
    /// every module before any body runs, so cyclic imports of hoisted
    /// function declarations resolve instead of raising a spurious
    /// `ReferenceError`.
    pub(crate) fn hoist_module_stmts(
        &mut self,
        stmts: &[Stmt],
        env: &EnvRef,
    ) -> Result<(), JsError> {
        let _gc_guard = crate::gc::enter_arena(&self.arena);
        let mut ctx = Ctx::default();
        self.hoist(stmts, env, &mut ctx)
    }

    /// Enable/disable strict-mode assignment checks (module bodies set this
    /// for the duration of their evaluation).
    pub(crate) fn set_module_strict(&mut self, strict: bool) {
        self.module_strict = strict;
    }

    /// Evaluate `import.meta`: the per-module meta object installed in the
    /// module environment where the running code was defined (see
    /// [`crate::module`]'s `ensure_environments`). Looking it up through the
    /// lexical env chain binds it to the *defining* module — functions keep
    /// working after their module body finished evaluating, and code from
    /// different modules never sees each other's meta object. The object is
    /// created once per module (like the spec's `[[ImportMeta]]`), so
    /// repeated reads are identical. The parser already rejects
    /// `import.meta` in scripts; a missing binding here means hand-built
    /// ASTs or host code, which gets a defensive error instead.
    fn import_meta_value(&mut self, env: &EnvRef, span: Span) -> Result<Value, JsError> {
        match Env::try_get(env, crate::module::IMPORT_META_BINDING) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => Err(self.ierr("`import.meta` outside a module", span)),
            Err(e) => Err(self.wrap(e)),
        }
    }

    /// Install the dynamic-import registry consulted by `import(...)` in
    /// code running under this interpreter (see [`DynamicImportState`]).
    pub(crate) fn set_dynamic_imports(&mut self, state: DynamicImportStateRef) {
        self.dynamic_imports = Some(state);
    }

    // -- error helpers (attach line/column from the source) ----------------

    fn wrap(&self, e: JsError) -> JsError {
        e.at(&self.source)
    }

    fn terr(&self, msg: impl Into<String>, span: Span) -> JsError {
        self.wrap(JsError::type_error(msg, span))
    }

    fn rerr(&self, msg: impl Into<String>, span: Span) -> JsError {
        self.wrap(JsError::reference(msg, span))
    }

    fn ierr(&self, msg: impl Into<String>, span: Span) -> JsError {
        self.wrap(JsError::internal(msg, span))
    }

    fn thrown(&self, value: Value, span: Span) -> JsError {
        self.wrap(JsError::thrown(value, span))
    }
}

/// Call a function value with no interpreter state (used by coercion's
/// `ToPrimitive`, e.g. user-defined `toString`/`valueOf`). The callee's
/// captured environment chain already contains its globals.
pub fn call_raw(f: &Value, this: Value, args: Vec<Value>) -> Result<Value, JsError> {
    call_raw_with_source(f, this, args, "", Span::default())
}

/// Like [`call_raw`], but builds the temporary interpreter with `source` so
/// errors raised inside a native-builtin callback keep their original
/// line/column (AST spans are byte offsets into that same source).
pub(crate) fn call_raw_with_source(
    f: &Value,
    this: Value,
    args: Vec<Value>,
    source: &str,
    span: Span,
) -> Result<Value, JsError> {
    let mut interp = Interp::new(source);
    interp.call_value(f, this, args, Value::Undefined, span)
}

/// Install global bindings: `undefined`, `NaN`, `Infinity`, the `Error`
/// family (with real prototypes), `Function`, `JSON` and the deterministic
/// builtin subset from [`crate::builtins`]. Returns the error prototypes so
/// the interpreter can attach them to caught engine errors.
fn install_builtins(global: &EnvRef, source: &str) -> HashMap<String, ObjectRef> {
    Env::declare(global, "undefined", Value::Undefined, BindingKind::Builtin);
    Env::declare(global, "NaN", Value::Number(f64::NAN), BindingKind::Builtin);
    Env::declare(
        global,
        "Infinity",
        Value::Number(f64::INFINITY),
        BindingKind::Builtin,
    );
    let error_protos = crate::builtins::install_error_constructors(global);
    crate::builtins::install_function_global(global, source);
    crate::builtins::install(global, source);
    crate::mapset::install(global, source);
    crate::json::install(global, source);
    crate::promise::install(global, source);
    error_protos
}

/// Set an own data property directly (no setters/prototypes involved).
fn set_own_data(obj: &Value, key: &str, value: Value) -> Result<(), JsError> {
    if let Value::Object(o) = obj {
        let mut ob = o.borrow_mut();
        if parse_array_index(key).is_some() {
            let idx = parse_array_index(key).unwrap() as usize;
            if idx >= ob.elements.len() {
                ob.elements.resize(idx + 1, None);
            }
            ob.elements[idx] = Some(value);
        } else if !ob.props.contains_key(key) {
            ob.props.insert(key.to_string(), Property::Data(value));
            ob.prop_order.push(key.to_string());
        } else {
            ob.props.insert(key.to_string(), Property::Data(value));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Hoisting collectors
// ---------------------------------------------------------------------------

fn collect_pattern_names(pat: &Pattern, out: &mut Vec<String>) {
    match pat {
        Pattern::Ident(id) => out.push(id.name.clone()),
        Pattern::Array { elements, .. } => {
            for e in elements.iter().flatten() {
                collect_pattern_names(e, out);
            }
        }
        Pattern::Object { props, rest, .. } => {
            for p in props {
                match p {
                    ObjectPatProp::Prop { value, .. } => collect_pattern_names(value, out),
                    ObjectPatProp::Rest { target, .. } => collect_pattern_names(target, out),
                }
            }
            if let Some(r) = rest {
                collect_pattern_names(r, out);
            }
        }
        Pattern::Assign { target, .. } => collect_pattern_names(target, out),
        Pattern::Rest { target, .. } => collect_pattern_names(target, out),
        Pattern::Member { .. } => {}
    }
}

/// Collect `var` names hoisted from `stmt` (recursing through nested
/// statements, stopping at nested functions/arrows/classes).
fn collect_var_names(src: &str, stmt: &Stmt, out: &mut Vec<String>) {
    match stmt {
        Stmt::VarDecl { decl, .. } => {
            if decl.kind == VarKind::Var {
                for d in &decl.decls {
                    collect_pattern_names(&d.pat, out);
                }
            }
        }
        Stmt::Block { body, .. } => {
            for s in body {
                collect_var_names(src, s, out);
            }
        }
        Stmt::If {
            consequent,
            alternate,
            ..
        } => {
            collect_var_names(src, consequent, out);
            if let Some(a) = alternate {
                collect_var_names(src, a, out);
            }
        }
        Stmt::For { init, body, .. } => {
            if let Some(ForInit::Var(vd)) = init {
                if vd.kind == VarKind::Var {
                    for d in &vd.decls {
                        collect_pattern_names(&d.pat, out);
                    }
                }
            }
            collect_var_names(src, body, out);
        }
        Stmt::ForIn {
            target,
            object,
            body,
            span,
        }
        | Stmt::ForOf {
            target,
            object,
            body,
            span,
            ..
        } => {
            if for_head_decl_kind(src, *span, target_span(target), object_span(object))
                == Some(VarKind::Var)
            {
                collect_pattern_names(target, out);
            }
            collect_var_names(src, body, out);
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => {
            collect_var_names(src, body, out);
        }
        Stmt::Switch { cases, .. } => {
            for c in cases {
                for s in &c.body {
                    collect_var_names(src, s, out);
                }
            }
        }
        Stmt::Try {
            block,
            handler,
            finalizer,
            ..
        } => {
            for s in block {
                collect_var_names(src, s, out);
            }
            if let Some(h) = handler {
                for s in &h.body {
                    collect_var_names(src, s, out);
                }
            }
            if let Some(f) = finalizer {
                for s in f {
                    collect_var_names(src, s, out);
                }
            }
        }
        Stmt::Labeled { body, .. } | Stmt::With { body, .. } => {
            collect_var_names(src, body, out);
        }
        _ => {}
    }
}

fn target_span(pat: &Pattern) -> Span {
    match pat {
        Pattern::Ident(i) => i.span,
        Pattern::Array { span, .. }
        | Pattern::Object { span, .. }
        | Pattern::Assign { span, .. }
        | Pattern::Rest { span, .. }
        | Pattern::Member { span, .. } => *span,
    }
}

fn object_span(e: &Expr) -> Span {
    expr_span(e)
}

fn expr_span(e: &Expr) -> Span {
    use Expr::*;
    match e {
        Ident(i) => i.span,
        Num { span, .. }
        | Str { span, .. }
        | Bool { span, .. }
        | Null { span }
        | This { span }
        | Super { span }
        | NewTarget { span }
        | ImportMeta { span }
        | ImportCall { span, .. }
        | Regex { span, .. }
        | Paren { span, .. }
        | Unary { span, .. }
        | Update { span, .. }
        | Binary { span, .. }
        | Logical { span, .. }
        | Assign { span, .. }
        | Cond { span, .. }
        | Sequence { span, .. }
        | Call { span, .. }
        | New { span, .. }
        | Member { span, .. }
        | TaggedTemplate { span, .. }
        | Yield { span, .. }
        | Await { span, .. } => *span,
        Template(t) => t.span,
        Array(a) => a.span,
        Object(o) => o.span,
        Function(f) => f.span,
        Arrow(a) => a.span,
        Class(c) => c.span,
        Spread(s) => s.span,
    }
}

/// Recover the `var`/`let`/`const` kind of a `for-in`/`for-of` head from the
/// source text between the statement start and the target pattern (see
/// module docs). `None` = assignment-target form (`for (x of ...)`).
fn for_head_decl_kind(src: &str, stmt: Span, target: Span, _object: Span) -> Option<VarKind> {
    let start = stmt.start as usize;
    let end = target.start as usize;
    if start >= end || end > src.len() {
        return None;
    }
    let text = &src[start..end];
    // Mini-token scan: skip trivia (whitespace + comments), collect words
    // and single punctuation chars. Expected: "for" ["await"] "(" [kind].
    let mut tokens: Vec<String> = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(b.len());
            }
            b'/' if i + 1 < b.len() && b[i + 1] == b'/' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            c if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => {
                let s = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$')
                {
                    i += 1;
                }
                tokens.push(text[s..i].to_string());
            }
            _ => {
                tokens.push((b[i] as char).to_string());
                i += 1;
            }
        }
    }
    // Shape: ["for", "("] or ["for", "await", "("] (+ optional kind word).
    let n = tokens.len();
    if n < 2 || tokens[0] != "for" {
        return None;
    }
    let (paren_idx, kind_idx) = if n >= 3 && tokens[1] == "await" {
        (2, 3)
    } else {
        (1, 2)
    };
    if tokens.get(paren_idx).map(String::as_str) != Some("(") {
        return None;
    }
    match tokens.get(kind_idx).map(String::as_str) {
        Some("var") => Some(VarKind::Var),
        Some("let") => Some(VarKind::Let),
        Some("const") => Some(VarKind::Const),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

impl Interp {
    /// Execute a statement list: hoist `var`/function declarations and
    /// `let`/`const` (TDZ) first, then run statements in order. The
    /// completion value is that of the last value-producing statement
    /// (expression statements always produce one).
    fn exec_stmt_list(
        &mut self,
        stmts: &[Stmt],
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Flow, JsError> {
        self.hoist(stmts, env, ctx)?;
        let mut last: Option<Value> = None;
        for s in stmts {
            match self.exec_stmt(s, env, ctx)? {
                Flow::Normal(v) => {
                    if v.is_some() {
                        last = v;
                    }
                }
                abrupt => return Ok(abrupt),
            }
        }
        Ok(Flow::Normal(last))
    }

    /// Execute a statement list without re-running hoisting. Used when a
    /// top-level-await body is replayed from its trace: declarations were
    /// hoisted once before the first execution, and re-declaring them would
    /// overwrite bindings that earlier statements already initialised.
    fn exec_stmt_list_no_hoist(
        &mut self,
        stmts: &[Stmt],
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Flow, JsError> {
        let mut last: Option<Value> = None;
        for s in stmts {
            match self.exec_stmt(s, env, ctx)? {
                Flow::Normal(v) => {
                    if v.is_some() {
                        last = v;
                    }
                }
                abrupt => return Ok(abrupt),
            }
        }
        Ok(Flow::Normal(last))
    }

    /// Hoisting for one statement list (see [`crate::env`] module docs for
    /// the exact rules).
    fn hoist(&mut self, stmts: &[Stmt], env: &EnvRef, ctx: &mut Ctx) -> Result<(), JsError> {
        let mut vars: Vec<String> = Vec::new();
        for s in stmts {
            collect_var_names(&self.source.clone(), s, &mut vars);
        }
        for name in &vars {
            Env::declare_var(env, name);
        }
        for s in stmts {
            if let Stmt::VarDecl { decl, .. } = s {
                if decl.kind != VarKind::Var {
                    let mut names = Vec::new();
                    for d in &decl.decls {
                        collect_pattern_names(&d.pat, &mut names);
                    }
                    for name in names {
                        Env::declare_uninitialized(env, &name, BindingKind::Let);
                    }
                }
            }
        }
        for s in stmts {
            if let Stmt::FunctionDecl(f) = s {
                let v = self.make_function(f, env)?;
                let name = f
                    .name
                    .as_ref()
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "anonymous".to_string());
                Env::declare(env, &name, v, BindingKind::Function);
            }
        }
        let _ = ctx;
        Ok(())
    }

    /// Traced entry point for statement execution (see coroutine trace docs).
    fn exec_stmt(&mut self, stmt: &Stmt, env: &EnvRef, ctx: &mut Ctx) -> Result<Flow, JsError> {
        let (id, replay) = trace_begin();
        match id {
            None => self.exec_stmt_inner(stmt, env, ctx),
            Some(id) => {
                if replay {
                    if let Some(StepResult::Flow(f)) = trace_skip(id) {
                        return Ok(f);
                    }
                }
                trace_advance(id);
                let old = trace_set_current(id);
                let result = self.exec_stmt_inner(stmt, env, ctx);
                trace_restore_current(old);
                if let Ok(flow) = &result {
                    trace_complete(id, StepResult::Flow(flow.clone()));
                }
                result
            }
        }
    }

    fn exec_stmt_inner(
        &mut self,
        stmt: &Stmt,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Flow, JsError> {
        self.exec_stmt_with_labels(stmt, env, ctx, &[])
    }

    fn exec_stmt_with_labels(
        &mut self,
        stmt: &Stmt,
        env: &EnvRef,
        ctx: &mut Ctx,
        labels: &[String],
    ) -> Result<Flow, JsError> {
        match stmt {
            Stmt::Expr { expr, .. } => {
                let v = self.eval_expr(expr, env, ctx)?;
                Ok(Flow::Normal(Some(v)))
            }
            Stmt::Block { body, .. } => {
                let block_env = Env::child(env);
                // A suspension that unwound out of this block destroyed its
                // environment. Replay recreates the block scope, so put the
                // recorded bindings back before the body runs (see the
                // coroutine trace docs at the top of this file).
                let block_id = trace_current();
                if let Some(saved) = trace_env_snapshot(block_id) {
                    Env::restore_bindings(&block_env, &saved);
                }
                let flow = self.exec_stmt_list(body, &block_env, ctx);
                match flow {
                    Ok(f) => {
                        trace_clear_env(block_id);
                        Ok(f)
                    }
                    Err(e) => {
                        note_env_suspend(&e, block_id, &block_env);
                        Err(e)
                    }
                }
            }
            Stmt::Empty { .. } => Ok(Flow::Normal(None)),
            Stmt::VarDecl { decl, .. } => {
                self.exec_var_decl(decl, env, ctx)?;
                Ok(Flow::Normal(None))
            }
            Stmt::If {
                test,
                consequent,
                alternate,
                ..
            } => {
                let t = self.eval_expr(test, env, ctx)?;
                if t.to_boolean() {
                    self.exec_stmt(consequent, env, ctx)
                } else if let Some(a) = alternate {
                    self.exec_stmt(a, env, ctx)
                } else {
                    Ok(Flow::Normal(None))
                }
            }
            Stmt::While { test, body, .. } => self.exec_while(test, body, env, ctx, labels),
            Stmt::DoWhile { body, test, .. } => self.exec_do_while(body, test, env, ctx, labels),
            Stmt::For {
                init,
                test,
                update,
                body,
                ..
            } => self.exec_for(init, test, update, body, ctx, LoopEnv { env, labels }),
            Stmt::ForIn {
                target,
                object,
                body,
                span,
            } => {
                let kind =
                    for_head_decl_kind(&self.source.clone(), *span, target_span(target), *span);
                self.exec_for_in(target, object, body, kind, ctx, LoopEnv { env, labels })
            }
            Stmt::ForOf {
                target,
                object,
                body,
                is_await,
                span,
            } => {
                if *is_await {
                    return Err(self.ierr("`for await` is not supported (Planned)", *span));
                }
                let kind =
                    for_head_decl_kind(&self.source.clone(), *span, target_span(target), *span);
                self.exec_for_of(target, object, body, kind, ctx, LoopEnv { env, labels })
            }
            Stmt::Switch {
                discriminant,
                cases,
                ..
            } => self.exec_switch(discriminant, cases, env, ctx, labels),
            Stmt::Try {
                block,
                handler,
                finalizer,
                span,
            } => self.exec_try(block, handler, finalizer, *span, env, ctx),
            Stmt::Throw { argument, span } => {
                let v = self.eval_expr(argument, env, ctx)?;
                Err(self.thrown(v, *span))
            }
            Stmt::Return { argument, .. } => {
                let v = match argument {
                    Some(a) => self.eval_expr(a, env, ctx)?,
                    None => Value::Undefined,
                };
                Ok(Flow::Return(v))
            }
            Stmt::Break { label, .. } => Ok(Flow::Break(label.as_ref().map(|l| l.name.clone()))),
            Stmt::Continue { label, .. } => {
                Ok(Flow::Continue(label.as_ref().map(|l| l.name.clone())))
            }
            Stmt::Labeled { label, body, .. } => {
                // Collect the label chain wrapping an iteration/switch
                // statement so `break`/`continue` can target any label.
                let mut chain: Vec<String> = vec![label.name.clone()];
                let mut cur: &Stmt = body;
                while let Stmt::Labeled {
                    label: l2,
                    body: b2,
                    ..
                } = cur
                {
                    chain.push(l2.name.clone());
                    cur = b2;
                }
                match cur {
                    Stmt::While { .. }
                    | Stmt::DoWhile { .. }
                    | Stmt::For { .. }
                    | Stmt::ForIn { .. }
                    | Stmt::ForOf { .. }
                    | Stmt::Switch { .. } => self.exec_stmt_with_labels(cur, env, ctx, &chain),
                    _ => match self.exec_stmt(cur, env, ctx)? {
                        Flow::Break(Some(l)) if chain.contains(&l) => Ok(Flow::Normal(None)),
                        f => Ok(f),
                    },
                }
            }
            Stmt::Debugger { .. } => Ok(Flow::Normal(None)),
            Stmt::FunctionDecl(f) => {
                let v = self.make_function(f, env)?;
                let name = f
                    .name
                    .as_ref()
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "anonymous".to_string());
                Env::declare(env, &name, v, BindingKind::Function);
                Ok(Flow::Normal(None))
            }
            Stmt::ClassDecl(c) => {
                let v = self.eval_class(c, env, ctx)?;
                let name = c
                    .name
                    .as_ref()
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "anonymous".to_string());
                Env::initialize(env, &name, v, BindingKind::Let);
                Ok(Flow::Normal(None))
            }
            Stmt::With { span, .. } => Err(self.ierr("`with` is not supported (Planned)", *span)),
            Stmt::Import(d) => Err(self.ierr(
                "module evaluation is not supported (parse-only, Planned)",
                d.span,
            )),
            Stmt::Export(d) => Err(self.ierr(
                "module evaluation is not supported (parse-only, Planned)",
                export_span(d),
            )),
        }
    }

    /// `var`/`let`/`const` declaration execution.
    fn exec_var_decl(
        &mut self,
        decl: &VarDecl,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<(), JsError> {
        for d in &decl.decls {
            match (&d.init, decl.kind) {
                (None, VarKind::Var) => {
                    let mut names = Vec::new();
                    collect_pattern_names(&d.pat, &mut names);
                    for n in names {
                        Env::declare_var(env, &n);
                    }
                }
                (init, kind) => {
                    let v = match init {
                        Some(e) => self.eval_expr(e, env, ctx)?,
                        None => Value::Undefined,
                    };
                    self.bind_pattern(&d.pat, &v, env, ctx, binding_kind(kind))?;
                }
            }
        }
        Ok(())
    }
}

impl Interp {
    /// `while (test) body`.
    fn exec_while(
        &mut self,
        test: &Expr,
        body: &Stmt,
        env: &EnvRef,
        ctx: &mut Ctx,
        labels: &[String],
    ) -> Result<Flow, JsError> {
        let mut last: Option<Value> = None;
        loop {
            let t = self.eval_expr(test, env, ctx)?;
            if !t.to_boolean() {
                break;
            }
            match self.exec_stmt(body, env, ctx)? {
                Flow::Normal(v) => {
                    if v.is_some() {
                        last = v;
                    }
                }
                Flow::Break(None) => break,
                Flow::Continue(None) => {}
                Flow::Break(Some(l)) if labels.contains(&l) => break,
                Flow::Continue(Some(l)) if labels.contains(&l) => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal(last))
    }

    /// `do body while (test)`.
    fn exec_do_while(
        &mut self,
        body: &Stmt,
        test: &Expr,
        env: &EnvRef,
        ctx: &mut Ctx,
        labels: &[String],
    ) -> Result<Flow, JsError> {
        let mut last: Option<Value> = None;
        loop {
            match self.exec_stmt(body, env, ctx)? {
                Flow::Normal(v) => {
                    if v.is_some() {
                        last = v;
                    }
                }
                Flow::Break(None) => break,
                Flow::Continue(None) => {}
                Flow::Break(Some(l)) if labels.contains(&l) => break,
                Flow::Continue(Some(l)) if labels.contains(&l) => {}
                other => return Ok(other),
            }
            let t = self.eval_expr(test, env, ctx)?;
            if !t.to_boolean() {
                break;
            }
        }
        Ok(Flow::Normal(last))
    }

    /// `for (init; test; update) body` — with correct per-iteration `let`
    /// capture: each iteration's lexical bindings live in a fresh
    /// environment, copied *before* the update runs (so closures created in
    /// iteration k observe iteration k's final binding value).
    ///
    /// Coroutine replay: a `for (let ...)` iteration environment is created by
    /// this method and dropped while a suspension unwinds, so the trace cannot
    /// recover it from the live environment chain. The trace records it (see
    /// [`LoopSnapshot`]) and replay restores the recorded iteration instead of
    /// re-deriving the loop variable from the initializer.
    ///
    /// Replay also jumps over the head initializer's recorded steps (their ids
    /// must stay aligned with the rest of the trace, but re-running the
    /// initializer would re-assign the loop variable to its start value) and
    /// stops doing so only when the initializer itself was the thing that
    /// suspended, in which case it has to be re-entered to receive the
    /// injected value.
    fn exec_for(
        &mut self,
        init: &Option<ForInit>,
        test: &Option<Expr>,
        update: &Option<Expr>,
        body: &Stmt,
        ctx: &mut Ctx,
        loop_env: LoopEnv<'_>,
    ) -> Result<Flow, JsError> {
        // Step id of the `for` statement itself: the key this loop's replay
        // state is recorded under.
        let loop_id = trace_current();
        let result = 'run: {
            let LoopEnv { env, labels } = loop_env;
            let mut last: Option<Value> = None;
            let recorded = trace_loop_snapshot(loop_id);
            // A recorded initializer end means it already ran to completion:
            // skip its steps instead of running it again. When it is absent the
            // initializer is either running for the first time or was the
            // suspension point, and either way has to execute.
            let init_end = if trace_replaying() {
                trace_loop_init_end(loop_id)
            } else {
                None
            };
            if let Some(end) = init_end {
                trace_jump_to(end);
            }
            let skip_init = init_end.is_some();
            let lexical = matches!(
                init,
                Some(ForInit::Var(vd)) if vd.kind != VarKind::Var
            );
            if lexical {
                let vd = match init {
                    Some(ForInit::Var(vd)) => vd,
                    _ => unreachable!(),
                };
                let mut iter_env = Env::child(env);
                if !skip_init {
                    if let Err(e) = self.exec_var_decl(vd, &iter_env, ctx) {
                        break 'run Err(e);
                    }
                    trace_set_loop_init_end(loop_id);
                }
                let mut iter = 0usize;
                loop {
                    // The iteration environment is recreated from scratch on
                    // replay; put the recorded bindings back before the test
                    // and body run, so the loop continues in the iteration it
                    // suspended in (and with that iteration's values).
                    if let Some(r) = &recorded {
                        if r.iter == iter {
                            Env::restore_bindings(&iter_env, &r.bindings);
                        }
                    }
                    if let Some(t) = test {
                        let value = match self.eval_expr(t, &iter_env, ctx) {
                            Ok(v) => v,
                            Err(e) => {
                                note_loop_suspend(&e, loop_id, iter, &iter_env);
                                break 'run Err(e);
                            }
                        };
                        if !value.to_boolean() {
                            break;
                        }
                    }
                    let body_env = Env::child(&iter_env);
                    match self.exec_stmt(body, &body_env, ctx) {
                        Ok(Flow::Normal(v)) => {
                            if v.is_some() {
                                last = v;
                            }
                        }
                        Ok(Flow::Break(None)) => break,
                        Ok(Flow::Continue(None)) => {}
                        Ok(Flow::Break(Some(l))) if labels.contains(&l) => break,
                        Ok(Flow::Continue(Some(l))) if labels.contains(&l) => {}
                        Ok(other) => break 'run Ok(other),
                        Err(e) => {
                            note_loop_suspend(&e, loop_id, iter, &iter_env);
                            break 'run Err(e);
                        }
                    }
                    // Fresh per-iteration environment; copy bindings, then run
                    // the update in the copy (see method docs).
                    let next_env = Env::child(env);
                    Env::copy_lexical(&iter_env, &next_env);
                    iter_env = next_env;
                    if let Some(u) = update {
                        if let Err(e) = self.eval_expr(u, &iter_env, ctx) {
                            // `iter_env` here is a copy of this iteration's
                            // bindings made just before the update, so a
                            // suspension in the update belongs to `iter`.
                            note_loop_suspend(&e, loop_id, iter, &iter_env);
                            break 'run Err(e);
                        }
                    }
                    iter += 1;
                }
            } else {
                // A head without per-iteration bindings writes to the live
                // environment chain, which a suspension keeps alive, so replay
                // resumes from the live value and needs no snapshot.
                if !skip_init {
                    let init_result = match init {
                        Some(ForInit::Var(vd)) => self.exec_var_decl(vd, env, ctx),
                        Some(ForInit::Expr(e)) => self.eval_expr(e, env, ctx).map(|_| ()),
                        None => Ok(()),
                    };
                    if let Err(e) = init_result {
                        break 'run Err(e);
                    }
                    trace_set_loop_init_end(loop_id);
                }
                loop {
                    if let Some(t) = test {
                        if !self.eval_expr(t, env, ctx)?.to_boolean() {
                            break;
                        }
                    }
                    match self.exec_stmt(body, env, ctx)? {
                        Flow::Normal(v) => {
                            if v.is_some() {
                                last = v;
                            }
                        }
                        Flow::Break(None) => break,
                        Flow::Continue(None) => {}
                        Flow::Break(Some(l)) if labels.contains(&l) => break,
                        Flow::Continue(Some(l)) if labels.contains(&l) => {}
                        other => break 'run Ok(other),
                    }
                    if let Some(u) = update {
                        self.eval_expr(u, env, ctx)?;
                    }
                }
            }
            Ok(Flow::Normal(last))
        };
        if result.is_ok() {
            // The loop finished (normally or with a break/return): its record
            // is unreachable from a later replay.
            trace_clear_loop(loop_id);
        }
        result
    }

    /// Bind one iteration target of for-in/for-of. `var` names are hoisted
    /// to the function scope; `let`/`const` get a fresh per-iteration
    /// environment (passed in as `env`); the assignment form writes through.
    fn bind_iteration_target(
        &mut self,
        target: &Pattern,
        value: &Value,
        env: &EnvRef,
        ctx: &mut Ctx,
        kind: Option<VarKind>,
    ) -> Result<(), JsError> {
        match kind {
            Some(VarKind::Let) | Some(VarKind::Const) => {
                self.bind_pattern(target, value, env, ctx, binding_kind(kind.unwrap()))
            }
            Some(VarKind::Var) => self.bind_pattern(target, value, env, ctx, BindingKind::Var),
            None => {
                self.assign_pattern(target, value, env, ctx)?;
                Ok(())
            }
        }
    }

    /// Shared skeleton for for-in/for-of over a prepared item list.
    fn exec_for_items(
        &mut self,
        target: &Pattern,
        items: Vec<Value>,
        kind: Option<VarKind>,
        body: &Stmt,
        ctx: &mut Ctx,
        loop_env: LoopEnv<'_>,
    ) -> Result<Flow, JsError> {
        let LoopEnv { env, labels } = loop_env;
        let mut last: Option<Value> = None;
        let lexical = matches!(kind, Some(VarKind::Let) | Some(VarKind::Const));
        for item in items {
            let iter_env = if lexical {
                Env::child(env)
            } else {
                env.clone()
            };
            self.bind_iteration_target(target, &item, &iter_env, ctx, kind)?;
            match self.exec_stmt(body, &iter_env, ctx)? {
                Flow::Normal(v) => {
                    if v.is_some() {
                        last = v;
                    }
                }
                Flow::Break(None) => break,
                Flow::Continue(None) => {}
                Flow::Break(Some(l)) if labels.contains(&l) => break,
                Flow::Continue(Some(l)) if labels.contains(&l) => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal(last))
    }

    /// `for (target in object)` — own keys: integer indices ascending, then
    /// string keys in property insertion order.
    fn exec_for_in(
        &mut self,
        target: &Pattern,
        object: &Expr,
        body: &Stmt,
        kind: Option<VarKind>,
        ctx: &mut Ctx,
        loop_env: LoopEnv<'_>,
    ) -> Result<Flow, JsError> {
        let obj_v = self.eval_expr(object, loop_env.env, ctx)?;
        let keys = self.enumerate_keys(&obj_v);
        let items = keys.into_iter().map(Value::str).collect();
        self.exec_for_items(target, items, kind, body, ctx, loop_env)
    }

    /// `for (target of object)` — arrays and strings (minimal iteration
    /// protocol; user-defined `Symbol.iterator` is **Planned**).
    fn exec_for_of(
        &mut self,
        target: &Pattern,
        object: &Expr,
        body: &Stmt,
        kind: Option<VarKind>,
        ctx: &mut Ctx,
        loop_env: LoopEnv<'_>,
    ) -> Result<Flow, JsError> {
        let obj_v = self.eval_expr(object, loop_env.env, ctx)?;
        let items = self.iter_values(&obj_v, expr_span(object))?;
        self.exec_for_items(target, items, kind, body, ctx, loop_env)
    }

    /// `switch` with fall-through: case tests are compared with `===` in
    /// order; when none matches, execution starts at `default` (if any) and
    /// falls through the remaining cases.
    fn exec_switch(
        &mut self,
        discriminant: &Expr,
        cases: &[crate::ast::SwitchCase],
        env: &EnvRef,
        ctx: &mut Ctx,
        labels: &[String],
    ) -> Result<Flow, JsError> {
        let d = self.eval_expr(discriminant, env, ctx)?;
        let switch_env = Env::child(env);
        // Phase 1: find the first matching case, or the default.
        let mut start: Option<usize> = None;
        let mut default_idx: Option<usize> = None;
        for (i, c) in cases.iter().enumerate() {
            match &c.test {
                Some(t) => {
                    let v = self.eval_expr(t, &switch_env, ctx)?;
                    if d.strict_equals(&v) {
                        start = Some(i);
                        break;
                    }
                }
                None => {
                    if default_idx.is_none() {
                        default_idx = Some(i);
                    }
                }
            }
        }
        let start = match start {
            Some(i) => i,
            None => match default_idx {
                Some(i) => i,
                None => return Ok(Flow::Normal(None)),
            },
        };
        // Phase 2: execute from the chosen case with fall-through.
        let mut last: Option<Value> = None;
        for c in &cases[start..] {
            for s in &c.body {
                match self.exec_stmt(s, &switch_env, ctx)? {
                    Flow::Normal(v) => {
                        if v.is_some() {
                            last = v;
                        }
                    }
                    Flow::Break(None) => return Ok(Flow::Normal(last)),
                    Flow::Break(Some(l)) if labels.contains(&l) => return Ok(Flow::Normal(last)),
                    other => return Ok(other),
                }
            }
        }
        Ok(Flow::Normal(last))
    }

    /// `try`/`catch`/`finally` with correct abrupt-completion precedence: a
    /// `return`/`break`/`continue` (or throw) in `finally` overrides a
    /// pending completion, including a pending throw.
    fn exec_try(
        &mut self,
        block: &[Stmt],
        handler: &Option<crate::ast::CatchClause>,
        finalizer: &Option<Vec<Stmt>>,
        span: Span,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Flow, JsError> {
        let mut flow = Flow::Normal(None);
        let mut pending: Option<JsError> = None;
        match self.exec_stmt_list(block, env, ctx) {
            Ok(f) => flow = f,
            Err(e) => {
                if e.is_catchable() {
                    if let Some(h) = handler {
                        let catch_env = Env::child(env);
                        if let Some(p) = &h.param {
                            let ev = match &e.kind {
                                JsErrorKind::Thrown(v) => v.clone(),
                                _ => {
                                    let name = e.error_name();
                                    let proto = self.error_protos.get(name).cloned();
                                    crate::builtins::make_error_value(
                                        name,
                                        &[Value::str(e.message.clone())],
                                        proto,
                                    )
                                }
                            };
                            self.bind_pattern(p, &ev, &catch_env, ctx, BindingKind::Let)?;
                        }
                        match self.exec_stmt_list(&h.body, &catch_env, ctx) {
                            Ok(f) => flow = f,
                            Err(e2) => pending = Some(e2),
                        }
                    } else {
                        pending = Some(e);
                    }
                } else {
                    pending = Some(e);
                }
            }
        }
        if let Some(fin) = finalizer {
            match self.exec_stmt_list(fin, env, ctx) {
                Ok(f) => match f {
                    Flow::Normal(v) => {
                        if v.is_some() && matches!(flow, Flow::Normal(_)) {
                            flow = Flow::Normal(v);
                        }
                    }
                    abrupt => {
                        flow = abrupt;
                        pending = None;
                    }
                },
                Err(e) => {
                    pending = Some(e);
                    flow = Flow::Normal(None);
                }
            }
        }
        match pending {
            Some(e) => Err(e),
            None => {
                let _ = span;
                Ok(flow)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

/// A resolved assignment/update target: a name in an environment, or a
/// property of a value.
enum Ref {
    Name(String, EnvRef),
    Prop(Value, String),
}

impl Interp {
    /// Traced entry point for expression evaluation.
    fn eval_expr(&mut self, expr: &Expr, env: &EnvRef, ctx: &mut Ctx) -> Result<Value, JsError> {
        let (id, replay) = trace_begin();
        match id {
            None => self.eval_expr_inner(expr, env, ctx),
            Some(id) => {
                if replay {
                    if let Some(StepResult::Value(v)) = trace_skip(id) {
                        return Ok(v);
                    }
                }
                trace_advance(id);
                let old = trace_set_current(id);
                let result = self.eval_expr_inner(expr, env, ctx);
                trace_restore_current(old);
                if let Ok(v) = &result {
                    trace_complete(id, StepResult::Value(v.clone()));
                }
                result
            }
        }
    }

    /// Evaluate `import(specifier)` (registry-based V1, see
    /// [`crate::module`]). Never throws for a bad specifier: per spec the
    /// failure is a *rejected promise*, not a synchronous throw. The
    /// specifier is **not** coerced — anything but a string primitive
    /// rejects with a `TypeError`.
    fn dynamic_import(&mut self, specifier_value: Value, span: Span) -> Result<Value, JsError> {
        fn rejected(err: JsError) -> Value {
            let p = crate::promise::new_pending();
            crate::promise::reject(&p, crate::promise::error_to_reason(&err));
            p
        }
        let specifier = match &specifier_value {
            Value::String(s) => s.to_string(),
            _ => {
                return Ok(rejected(self.terr(
                    "dynamic import() specifier must be a string \
                     (GUDEA V1 does not coerce specifiers)",
                    span,
                )));
            }
        };
        let state = match self
            .dynamic_imports
            .clone()
            .or_else(current_dynamic_import_state)
        {
            Some(s) => s,
            None => {
                return Ok(rejected(self.terr(
                    format!(
                        "Cannot find module '{specifier}' \
                         (no module registry is installed for dynamic import())"
                    ),
                    span,
                )));
            }
        };
        enum Action {
            Fulfilled(Value),
            Pending(Value),
            Evaluate,
        }
        let action = {
            let mut st = state.borrow_mut();
            if let Some(ns) = st.cache.get(&specifier) {
                Action::Fulfilled(ns.clone())
            } else if st.active {
                // A module graph is evaluating right now (this interpreter
                // is borrowed by it), so the load is deferred: the graph
                // processes the pending queue between module bodies and
                // settles this promise with the namespace.
                let p = crate::promise::new_pending();
                st.pending.push((specifier.clone(), p.clone()));
                Action::Pending(p)
            } else {
                Action::Evaluate
            }
        };
        match action {
            Action::Fulfilled(ns) => {
                let p = crate::promise::new_pending();
                crate::promise::fulfill(&p, ns);
                Ok(p)
            }
            Action::Pending(p) => Ok(p),
            Action::Evaluate => {
                // No graph is evaluating (e.g. an exported async function
                // called by the host after evaluation): load and evaluate
                // the module now, behind the returned promise, over the
                // already-loaded sources of the registry.
                match crate::module::evaluate_registered_dynamic(&specifier, &state) {
                    Ok(ns) => {
                        let p = crate::promise::new_pending();
                        crate::promise::fulfill(&p, ns);
                        Ok(p)
                    }
                    Err(e) => Ok(rejected(e)),
                }
            }
        }
    }

    fn eval_expr_inner(
        &mut self,
        expr: &Expr,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        match expr {
            Expr::Ident(id) => match Env::try_get(env, &id.name).map_err(|e| self.wrap(e))? {
                Some(v) => Ok(v),
                None => Err(self.rerr(format!("{} is not defined", id.name), id.span)),
            },
            Expr::Num { raw, span } => {
                parse_number_literal(raw)
                    .map(Value::Number)
                    .map_err(|mut e| {
                        e.span = *span;
                        self.wrap(e)
                    })
            }
            Expr::Str { cooked, .. } => Ok(Value::str(cooked.clone())),
            Expr::Bool { value, .. } => Ok(Value::Bool(*value)),
            Expr::Null { .. } => Ok(Value::Null),
            Expr::This { .. } => Ok(ctx.this.clone()),
            Expr::NewTarget { .. } => Ok(ctx.new_target.clone()),
            Expr::Paren { inner, .. } => self.eval_expr(inner, env, ctx),
            Expr::Super { span } => {
                Err(self.ierr("`super` outside a class method (unsupported)", *span))
            }
            Expr::ImportMeta { span } => self.import_meta_value(env, *span),
            Expr::ImportCall { source, span } => {
                let specifier = self.eval_expr(source, env, ctx)?;
                self.dynamic_import(specifier, *span)
            }
            Expr::Regex {
                pattern,
                flags,
                span,
            } => {
                let data = RegExpData::new(pattern, flags)
                    .map_err(|msg| self.wrap(JsError::new(JsErrorKind::SyntaxError, msg, *span)))?;
                Ok(Value::Object(JsObject::new(
                    Some(self.regexp_proto.clone()),
                    ObjectKind::RegExp(Rc::new(std::cell::RefCell::new(data))),
                )))
            }
            Expr::Yield {
                argument,
                delegate,
                span,
            } => {
                let id = trace_current();
                let value = match argument {
                    Some(a) => self.eval_expr(a, env, ctx)?,
                    None => Value::Undefined,
                };
                let injected = trace_take_inject(id);
                if *delegate {
                    // The coroutine driver already forwarded the resume value
                    // to the delegated iterator before replaying this node.
                    let _ = injected;
                } else if let Some(inj) = injected {
                    return self.apply_injection(inj, *span);
                }
                if *delegate {
                    return self.eval_yield_star(value, id, *span);
                }
                trace_note_suspend(id);
                Err(JsError::new(
                    JsErrorKind::Suspend(SuspendSignal {
                        kind: SuspendKind::Yield,
                        value,
                        node_id: id,
                    }),
                    "coroutine yield",
                    *span,
                ))
            }
            Expr::Await { argument, span } => {
                let id = trace_current();
                let awaited = self.eval_expr(argument, env, ctx)?;
                if let Some(inj) = trace_take_inject(id) {
                    return self.apply_injection(inj, *span);
                }
                trace_note_suspend(id);
                Err(JsError::new(
                    JsErrorKind::Suspend(SuspendSignal {
                        kind: SuspendKind::Await,
                        value: awaited,
                        node_id: id,
                    }),
                    "coroutine await",
                    *span,
                ))
            }
            Expr::Spread(s) => Err(self.ierr("spread in this position is not supported", s.span)),
            Expr::Template(t) => self.eval_template(t, env, ctx),
            Expr::Array(a) => self.eval_array(a, env, ctx),
            Expr::Object(o) => self.eval_object(o, env, ctx),
            Expr::Function(f) => self.eval_function_expr(f, env),
            Expr::Arrow(a) => self.eval_arrow(a, env, ctx),
            Expr::Class(c) => self.eval_class(c, env, ctx),
            Expr::Unary {
                op, argument, span, ..
            } => self.eval_unary(*op, argument, *span, env, ctx),
            Expr::Update {
                op,
                prefix,
                argument,
                span,
                ..
            } => self.eval_update(*op, *prefix, argument, *span, env, ctx),
            Expr::Binary {
                op,
                left,
                right,
                span,
                ..
            } => {
                let l = self.eval_expr(left, env, ctx)?;
                let r = self.eval_expr(right, env, ctx)?;
                self.binary_op(*op, &l, &r, *span)
            }
            Expr::Logical {
                op, left, right, ..
            } => {
                let l = self.eval_expr(left, env, ctx)?;
                let take_right = match op {
                    crate::ast::LogicalOp::And => l.to_boolean(),
                    crate::ast::LogicalOp::Or => !l.to_boolean(),
                    crate::ast::LogicalOp::Coalesce => l.is_undefined() || l.is_null(),
                };
                if take_right {
                    self.eval_expr(right, env, ctx)
                } else {
                    Ok(l)
                }
            }
            Expr::Cond {
                test,
                consequent,
                alternate,
                ..
            } => {
                let t = self.eval_expr(test, env, ctx)?;
                if t.to_boolean() {
                    self.eval_expr(consequent, env, ctx)
                } else {
                    self.eval_expr(alternate, env, ctx)
                }
            }
            Expr::Sequence { exprs, .. } => {
                let mut last = Value::Undefined;
                for e in exprs {
                    last = self.eval_expr(e, env, ctx)?;
                }
                Ok(last)
            }
            Expr::Assign {
                op,
                target,
                value,
                span,
                ..
            } => self.eval_assign(*op, target, value, *span, env, ctx),
            Expr::Call { .. } | Expr::Member { .. } => {
                // Optional-chain aware: a short-circuited chain evaluates
                // to `undefined` while suppressing the rest of the links.
                Ok(self.eval_chain(expr, env, ctx)?.unwrap_or(Value::Undefined))
            }
            Expr::New {
                callee, args, span, ..
            } => {
                let f = self.eval_expr(callee, env, ctx)?;
                let argv = self.eval_args(args, env, ctx)?;
                self.construct(&f, argv, *span)
            }
            Expr::TaggedTemplate {
                tag,
                template,
                span,
            } => self.eval_tagged_template(tag, template, *span, env, ctx),
        }
    }

    fn eval_unary(
        &mut self,
        op: crate::ast::UnaryOp,
        argument: &Expr,
        span: Span,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        use crate::ast::UnaryOp;
        match op {
            UnaryOp::Typeof => {
                // typeof on an unresolvable identifier is "undefined".
                if let Expr::Ident(id) = argument {
                    match Env::try_get(env, &id.name).map_err(|e| self.wrap(e))? {
                        Some(v) => return Ok(Value::str(v.type_of())),
                        None => return Ok(Value::str("undefined")),
                    }
                }
                let v = self.eval_expr(argument, env, ctx)?;
                Ok(Value::str(v.type_of()))
            }
            UnaryOp::Void => {
                self.eval_expr(argument, env, ctx)?;
                Ok(Value::Undefined)
            }
            UnaryOp::Not => {
                let v = self.eval_expr(argument, env, ctx)?;
                Ok(Value::Bool(!v.to_boolean()))
            }
            UnaryOp::Minus => {
                let v = self.eval_expr(argument, env, ctx)?;
                let n = v.to_number().map_err(|e| self.wrap(e))?;
                Ok(Value::Number(-n))
            }
            UnaryOp::Plus => {
                let v = self.eval_expr(argument, env, ctx)?;
                let n = v.to_number().map_err(|e| self.wrap(e))?;
                Ok(Value::Number(n))
            }
            UnaryOp::BitNot => {
                let v = self.eval_expr(argument, env, ctx)?;
                let n = v.to_number().map_err(|e| self.wrap(e))?;
                Ok(Value::Number((!crate::value::to_int32(n)) as f64))
            }
            UnaryOp::Delete => match argument {
                Expr::Member {
                    object,
                    property,
                    span: mspan,
                    ..
                } => {
                    if let Expr::Super { .. } = &**object {
                        return Err(self.ierr("`delete super.x` is not supported", *mspan));
                    }
                    let obj = self.eval_expr(object, env, ctx)?;
                    let key = self.prop_key_string(property, env, ctx)?;
                    self.delete_property(&obj, &key, span)
                }
                Expr::Ident(id) => Err(self.ierr(
                    "`delete` of an identifier binding is not supported (exotic)",
                    id.span,
                )),
                _ => {
                    self.eval_expr(argument, env, ctx)?;
                    Ok(Value::Bool(true))
                }
            },
        }
    }

    fn eval_update(
        &mut self,
        op: crate::ast::UpdateOp,
        prefix: bool,
        argument: &Expr,
        span: Span,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let r = self.ref_from_expr(argument, env, ctx)?;
        let old = self.ref_get(&r, span)?;
        let n = old.to_number().map_err(|e| self.wrap(e))?;
        let new = match op {
            crate::ast::UpdateOp::Inc => n + 1.0,
            crate::ast::UpdateOp::Dec => n - 1.0,
        };
        self.ref_set(&r, Value::Number(new), span)?;
        Ok(if prefix {
            Value::Number(new)
        } else {
            Value::Number(n)
        })
    }

    /// All non-logical binary operators.
    fn binary_op(
        &mut self,
        op: crate::ast::BinaryOp,
        l: &Value,
        r: &Value,
        span: Span,
    ) -> Result<Value, JsError> {
        use crate::ast::BinaryOp;
        use crate::value::{to_int32, to_uint32};
        let w = |e: JsError| self.wrap(e);
        match op {
            BinaryOp::Add => {
                let lp = l.to_primitive(crate::value::Hint::Number).map_err(w)?;
                let rp = r.to_primitive(crate::value::Hint::Number).map_err(w)?;
                if matches!(lp, Value::String(_)) || matches!(rp, Value::String(_)) {
                    let mut s = lp.to_js_string().map_err(w)?;
                    s.push_str(&rp.to_js_string().map_err(w)?);
                    Ok(Value::str(s))
                } else {
                    let a = lp.to_number().map_err(w)?;
                    let b = rp.to_number().map_err(w)?;
                    Ok(Value::Number(a + b))
                }
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod | BinaryOp::Pow => {
                let a = l.to_number().map_err(w)?;
                let b = r.to_number().map_err(w)?;
                Ok(Value::Number(match op {
                    BinaryOp::Sub => a - b,
                    BinaryOp::Mul => a * b,
                    BinaryOp::Div => a / b,
                    BinaryOp::Mod => a % b,
                    BinaryOp::Pow => a.powf(b),
                    _ => unreachable!(),
                }))
            }
            BinaryOp::Shl => {
                let a = to_int32(l.to_number().map_err(w)?);
                let s = to_uint32(r.to_number().map_err(w)?) & 31;
                Ok(Value::Number(a.wrapping_shl(s) as f64))
            }
            BinaryOp::Shr => {
                let a = to_int32(l.to_number().map_err(w)?);
                let s = to_uint32(r.to_number().map_err(w)?) & 31;
                Ok(Value::Number((a >> s) as f64))
            }
            BinaryOp::Ushr => {
                let a = to_uint32(l.to_number().map_err(w)?);
                let s = to_uint32(r.to_number().map_err(w)?) & 31;
                Ok(Value::Number((a >> s) as f64))
            }
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor => {
                let a = to_int32(l.to_number().map_err(w)?);
                let b = to_int32(r.to_number().map_err(w)?);
                Ok(Value::Number(
                    (match op {
                        BinaryOp::BitAnd => a & b,
                        BinaryOp::BitOr => a | b,
                        BinaryOp::BitXor => a ^ b,
                        _ => unreachable!(),
                    }) as f64,
                ))
            }
            BinaryOp::Eq => Ok(Value::Bool(l.abstract_equals(r).map_err(w)?)),
            BinaryOp::NotEq => Ok(Value::Bool(!l.abstract_equals(r).map_err(w)?)),
            BinaryOp::StrictEq => Ok(Value::Bool(l.strict_equals(r))),
            BinaryOp::StrictNotEq => Ok(Value::Bool(!l.strict_equals(r))),
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => self.relational(op, l, r),
            BinaryOp::In => {
                if !r.is_object() {
                    return Err(
                        self.terr("Cannot use 'in' operator to search for a non-object", span)
                    );
                }
                let key = l.to_property_key().map_err(w)?;
                Ok(Value::Bool(self.has_property(r, &key)))
            }
            BinaryOp::Instanceof => self.instanceof(l, r, span),
        }
    }

    /// `<` `<=` `>` `>=` with ToPrimitive; string-vs-string compares
    /// strings, everything else compares numbers. NaN is incomparable:
    /// every relational comparison with NaN is `false` (including `<=`
    /// and `>=`).
    fn relational(
        &mut self,
        op: crate::ast::BinaryOp,
        l: &Value,
        r: &Value,
    ) -> Result<Value, JsError> {
        use crate::ast::BinaryOp;
        use std::cmp::Ordering;
        let w = |e: JsError| self.wrap(e);
        let lp = l.to_primitive(crate::value::Hint::Number).map_err(w)?;
        let rp = r.to_primitive(crate::value::Hint::Number).map_err(w)?;
        let ord: Option<Ordering> = if let (Value::String(a), Value::String(b)) = (&lp, &rp) {
            // Code-point order (documented divergence: spec uses UTF-16).
            Some(a.chars().cmp(b.chars()))
        } else {
            let a = lp.to_number().map_err(w)?;
            let b = rp.to_number().map_err(w)?;
            a.partial_cmp(&b)
        };
        Ok(Value::Bool(match op {
            BinaryOp::Lt => ord == Some(Ordering::Less),
            BinaryOp::Le => matches!(ord, Some(Ordering::Less) | Some(Ordering::Equal)),
            BinaryOp::Gt => ord == Some(Ordering::Greater),
            BinaryOp::Ge => matches!(ord, Some(Ordering::Greater) | Some(Ordering::Equal)),
            _ => unreachable!(),
        }))
    }

    /// `lhs instanceof rhs`.
    fn instanceof(&mut self, l: &Value, r: &Value, span: Span) -> Result<Value, JsError> {
        if !r.is_callable() {
            return Err(self.terr("Right-hand side of 'instanceof' is not callable", span));
        }
        let proto = match self.get_property(r, "prototype", span)? {
            Value::Object(o) => o,
            _ => {
                return Err(self.terr(
                    "Right-hand side of 'instanceof' has a non-object 'prototype'",
                    span,
                ))
            }
        };
        let mut cur = match l {
            Value::Object(o) => Some(o.clone()),
            _ => None,
        };
        // Cycle-guarded: a forged prototype cycle ends the walk as `false`.
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        while let Some(o) = cur {
            if !seen.insert(Rc::as_ptr(&o) as usize) {
                return Ok(Value::Bool(false));
            }
            let next = o.borrow().proto.clone();
            if let Some(n) = &next {
                if std::rc::Rc::ptr_eq(n, &proto) {
                    return Ok(Value::Bool(true));
                }
            }
            cur = next;
        }
        Ok(Value::Bool(false))
    }

    // -- references / assignment -------------------------------------------

    fn ref_from_expr(&mut self, expr: &Expr, env: &EnvRef, ctx: &mut Ctx) -> Result<Ref, JsError> {
        match expr {
            Expr::Ident(id) => Ok(Ref::Name(id.name.clone(), env.clone())),
            Expr::Member {
                object,
                property,
                span,
                ..
            } => {
                if let Expr::Super { .. } = &**object {
                    return Err(self.ierr("`super` as an assignment target", *span));
                }
                let obj = self.eval_expr(object, env, ctx)?;
                let key = self.prop_key_string(property, env, ctx)?;
                Ok(Ref::Prop(obj, key))
            }
            Expr::Paren { inner, .. } => self.ref_from_expr(inner, env, ctx),
            other => Err(self.terr("Invalid assignment target", expr_span(other))),
        }
    }

    fn ref_from_pattern(
        &mut self,
        pat: &Pattern,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Ref, JsError> {
        match pat {
            Pattern::Ident(id) => Ok(Ref::Name(id.name.clone(), env.clone())),
            Pattern::Member {
                object,
                property,
                span,
                ..
            } => {
                if let Expr::Super { .. } = object {
                    return Err(self.ierr("`super` as an assignment target", *span));
                }
                let obj = self.eval_expr(object, env, ctx)?;
                let key = self.prop_key_string(property, env, ctx)?;
                Ok(Ref::Prop(obj, key))
            }
            other => Err(self.terr("Invalid assignment target", target_span(other))),
        }
    }

    fn ref_get(&mut self, r: &Ref, span: Span) -> Result<Value, JsError> {
        match r {
            Ref::Name(name, e) => Env::get(e, name)
                .map_err(|err| self.wrap(JsError::new(err.kind, err.message, span))),
            Ref::Prop(obj, key) => self.get_property(obj, key, span),
        }
    }

    fn ref_set(&mut self, r: &Ref, value: Value, span: Span) -> Result<(), JsError> {
        match r {
            Ref::Name(name, e) => {
                if !Env::set(e, name, value.clone())
                    .map_err(|err| self.wrap(JsError::new(err.kind, err.message, span)))?
                {
                    if self.module_strict {
                        // Module code is always strict: no implicit globals.
                        return Err(
                            self.wrap(JsError::reference(format!("{name} is not defined"), span))
                        );
                    }
                    // Implicit global (sloppy-script behavior).
                    let top = topmost_env(e);
                    Env::declare(&top, name, value, BindingKind::Var);
                }
                Ok(())
            }
            Ref::Prop(obj, key) => self.set_property(obj, key, value, span),
        }
    }

    /// Assignment expression (`=`, compounds, `&&=`/`||=`/`??=`) incl.
    /// destructuring targets.
    fn eval_assign(
        &mut self,
        op: crate::ast::AssignOp,
        target: &Pattern,
        value: &Expr,
        span: Span,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        use crate::ast::AssignOp;
        if !matches!(target, Pattern::Ident(_) | Pattern::Member { .. }) {
            let v = self.eval_expr(value, env, ctx)?;
            return self.assign_pattern(target, &v, env, ctx);
        }
        let r = self.ref_from_pattern(target, env, ctx)?;
        match op {
            AssignOp::Assign => {
                let v = self.eval_expr(value, env, ctx)?;
                self.ref_set(&r, v.clone(), span)?;
                Ok(v)
            }
            AssignOp::And => {
                let old = self.ref_get(&r, span)?;
                if !old.to_boolean() {
                    Ok(old)
                } else {
                    let v = self.eval_expr(value, env, ctx)?;
                    self.ref_set(&r, v.clone(), span)?;
                    Ok(v)
                }
            }
            AssignOp::Or => {
                let old = self.ref_get(&r, span)?;
                if old.to_boolean() {
                    Ok(old)
                } else {
                    let v = self.eval_expr(value, env, ctx)?;
                    self.ref_set(&r, v.clone(), span)?;
                    Ok(v)
                }
            }
            AssignOp::Coalesce => {
                let old = self.ref_get(&r, span)?;
                if !old.is_undefined() && !old.is_null() {
                    Ok(old)
                } else {
                    let v = self.eval_expr(value, env, ctx)?;
                    self.ref_set(&r, v.clone(), span)?;
                    Ok(v)
                }
            }
            _ => {
                let old = self.ref_get(&r, span)?;
                let rhs = self.eval_expr(value, env, ctx)?;
                let bin = match op {
                    AssignOp::Add => crate::ast::BinaryOp::Add,
                    AssignOp::Sub => crate::ast::BinaryOp::Sub,
                    AssignOp::Mul => crate::ast::BinaryOp::Mul,
                    AssignOp::Div => crate::ast::BinaryOp::Div,
                    AssignOp::Mod => crate::ast::BinaryOp::Mod,
                    AssignOp::Pow => crate::ast::BinaryOp::Pow,
                    AssignOp::Shl => crate::ast::BinaryOp::Shl,
                    AssignOp::Shr => crate::ast::BinaryOp::Shr,
                    AssignOp::Ushr => crate::ast::BinaryOp::Ushr,
                    AssignOp::BitAnd => crate::ast::BinaryOp::BitAnd,
                    AssignOp::BitOr => crate::ast::BinaryOp::BitOr,
                    AssignOp::BitXor => crate::ast::BinaryOp::BitXor,
                    _ => unreachable!(),
                };
                let v = self.binary_op(bin, &old, &rhs, span)?;
                self.ref_set(&r, v.clone(), span)?;
                Ok(v)
            }
        }
    }

    // -- calls, literals, functions ---------------------------------------

    /// Evaluate an optional chain (`a?.b.c()`, ...). `Ok(None)` means the
    /// chain short-circuited on a nullish base: the whole chain evaluates
    /// to `undefined` and the remaining links are suppressed (parentheses
    /// break the chain, as in the spec).
    fn eval_chain(
        &mut self,
        expr: &Expr,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Option<Value>, JsError> {
        match expr {
            Expr::Member {
                object,
                property,
                optional,
                span,
                ..
            } => {
                if let Expr::Super { .. } = &**object {
                    let key = self.prop_key_string(property, env, ctx)?;
                    return Ok(Some(self.super_get(&key, *span, ctx)?));
                }
                let base = match self.chain_base(object, env, ctx)? {
                    Some(v) => v,
                    None => return Ok(None),
                };
                if *optional && (base.is_undefined() || base.is_null()) {
                    return Ok(None);
                }
                let key = self.prop_key_string(property, env, ctx)?;
                Ok(Some(self.get_property(&base, &key, *span)?))
            }
            Expr::Call {
                callee,
                args,
                optional,
                span,
            } => {
                // `super(args)` — parent constructor call; the result is
                // `undefined` per spec.
                if let Expr::Super { .. } = &**callee {
                    let ci = ctx.super_info.clone().ok_or_else(|| {
                        self.ierr("`super()` outside a derived constructor", *span)
                    })?;
                    let parent = ci
                        .parent_ctor
                        .clone()
                        .ok_or_else(|| self.terr("`super()` called on a base class", *span))?;
                    let argv = self.eval_args(args, env, ctx)?;
                    self.call_value(
                        &parent,
                        ctx.this.clone(),
                        argv,
                        ctx.new_target.clone(),
                        *span,
                    )?;
                    return Ok(Some(Value::Undefined));
                }
                let (f, this) = if let Expr::Member {
                    object,
                    property,
                    optional: mopt,
                    span: mspan,
                    ..
                } = &**callee
                {
                    if let Expr::Super { .. } = &**object {
                        let key = self.prop_key_string(property, env, ctx)?;
                        let v = self.super_get(&key, *mspan, ctx)?;
                        (v, ctx.this.clone())
                    } else {
                        let base = match self.chain_base(object, env, ctx)? {
                            Some(v) => v,
                            None => return Ok(None),
                        };
                        if *mopt && (base.is_undefined() || base.is_null()) {
                            return Ok(None);
                        }
                        let key = self.prop_key_string(property, env, ctx)?;
                        let f = self.get_property(&base, &key, *mspan)?;
                        (f, base)
                    }
                } else if is_chain_link(callee) {
                    // Chained call used as callee: `f()()`. A plain call binds
                    // `this` to the global object (sloppy default this).
                    let f = match self.eval_chain(callee, env, ctx)? {
                        Some(v) => v,
                        None => return Ok(None),
                    };
                    (f, self.global_this.clone())
                } else {
                    match self.eval_callee(callee, env, ctx)? {
                        Some(t) => t,
                        None => return Ok(None),
                    }
                };
                if *optional && (f.is_undefined() || f.is_null()) {
                    return Ok(None);
                }
                let argv = self.eval_args(args, env, ctx)?;
                Ok(Some(self.call_value(
                    &f,
                    this,
                    argv,
                    Value::Undefined,
                    *span,
                )?))
            }
            _ => Ok(Some(self.eval_expr(expr, env, ctx)?)),
        }
    }

    /// Evaluate a chain base: chainable links go through [`Self::eval_chain`];
    /// anything else (incl. parentheses, which break chains per spec)
    /// evaluates normally.
    fn chain_base(
        &mut self,
        object: &Expr,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Option<Value>, JsError> {
        if is_chain_link(object) {
            self.eval_chain(object, env, ctx)
        } else {
            Ok(Some(self.eval_expr(object, env, ctx)?))
        }
    }

    /// Evaluate a callee to `(function, this)`; `None` = optional-chain
    /// short-circuit on a nullish base.
    fn eval_callee(
        &mut self,
        callee: &Expr,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Option<(Value, Value)>, JsError> {
        match callee {
            Expr::Member {
                object,
                property,
                optional,
                span,
                ..
            } => {
                if let Expr::Super { .. } = &**object {
                    let key = self.prop_key_string(property, env, ctx)?;
                    let v = self.super_get(&key, *span, ctx)?;
                    return Ok(Some((v, ctx.this.clone())));
                }
                let obj = self.eval_expr(object, env, ctx)?;
                if *optional && (obj.is_undefined() || obj.is_null()) {
                    return Ok(None);
                }
                let key = self.prop_key_string(property, env, ctx)?;
                let v = self.get_property(&obj, &key, *span)?;
                Ok(Some((v, obj)))
            }
            Expr::Paren { inner, .. } => self.eval_callee(inner, env, ctx),
            other => {
                let v = self.eval_expr(other, env, ctx)?;
                // ECMA-262: a plain call is `EvaluateCall(func, ref, args,
                // tail)` with `thisValue = undefined`; a sloppy (non-strict)
                // user function replaces that with the global object. Methods
                // (the `Expr::Member` arm above) keep their receiver.
                Ok(Some((v, self.global_this.clone())))
            }
        }
    }

    fn eval_args(
        &mut self,
        args: &[Expr],
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Vec<Value>, JsError> {
        let mut out = Vec::new();
        for a in args {
            match a {
                Expr::Spread(s) => {
                    let v = self.eval_expr(&s.argument, env, ctx)?;
                    let items = self.iter_values(&v, s.span)?;
                    out.extend(items);
                }
                other => out.push(self.eval_expr(other, env, ctx)?),
            }
        }
        Ok(out)
    }

    fn eval_template(
        &mut self,
        t: &TemplateExpr,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let mut s = String::new();
        for (i, chunk) in t.chunks.iter().enumerate() {
            s.push_str(chunk.cooked.as_deref().unwrap_or(""));
            if i < t.substitutions.len() {
                let v = self.eval_expr(&t.substitutions[i], env, ctx)?;
                s.push_str(&v.to_js_string().map_err(|e| self.wrap(e))?);
            }
        }
        Ok(Value::str(s))
    }

    fn eval_tagged_template(
        &mut self,
        tag: &Expr,
        template: &TemplateExpr,
        span: Span,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let (f, this) = match self.eval_callee(tag, env, ctx)? {
            Some(t) => t,
            None => return Ok(Value::Undefined),
        };
        // First argument: the cooked-chunk array with a `raw` property.
        let cooked = JsObject::array();
        let raw = JsObject::array();
        for c in &template.chunks {
            {
                let mut o = cooked.borrow_mut();
                o.elements.push(Some(match &c.cooked {
                    Some(s) => Value::str(s.clone()),
                    None => Value::Undefined,
                }));
            }
            {
                let mut o = raw.borrow_mut();
                o.elements.push(Some(Value::str(c.raw.clone())));
            }
        }
        let cooked_val = Value::Object(cooked.clone());
        set_own_data(&cooked_val, "raw", Value::Object(raw))?;
        let mut argv = vec![cooked_val];
        for s in &template.substitutions {
            argv.push(self.eval_expr(s, env, ctx)?);
        }
        self.call_value(&f, this, argv, Value::Undefined, span)
    }

    fn eval_array(
        &mut self,
        a: &crate::ast::ArrayLit,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let arr = JsObject::array();
        for el in &a.elements {
            let mut o = arr.borrow_mut();
            match el {
                None => o.elements.push(None),
                Some(Expr::Spread(s)) => {
                    drop(o);
                    let v = self.eval_expr(&s.argument, env, ctx)?;
                    let items = self.iter_values(&v, s.span)?;
                    let mut o = arr.borrow_mut();
                    for item in items {
                        o.elements.push(Some(item));
                    }
                }
                Some(e) => {
                    drop(o);
                    let v = self.eval_expr(e, env, ctx)?;
                    arr.borrow_mut().elements.push(Some(v));
                }
            }
        }
        Ok(Value::Object(arr))
    }

    fn eval_object(
        &mut self,
        o: &crate::ast::ObjectLit,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let obj = JsObject::ordinary(None);
        let base = Value::Object(obj.clone());
        for prop in &o.props {
            match prop {
                ObjectProp::Prop { key, value, span } => {
                    let k = self.prop_key_string(key, env, ctx)?;
                    let v = self.eval_expr(value, env, ctx)?;
                    self.set_property(&base, &k, v, *span)?;
                }
                ObjectProp::Shorthand { name, .. } => {
                    let v = Env::get(env, &name.name).map_err(|e| self.wrap(e))?;
                    self.set_property(&base, &name.name, v, name.span)?;
                }
                ObjectProp::ShorthandDefault { span, .. } => {
                    return Err(
                        self.ierr("shorthand-default outside a destructuring pattern", *span)
                    );
                }
                ObjectProp::Method { method } => {
                    let k = self.prop_key_string(&method.key, env, ctx)?;
                    match method.kind {
                        MethodKind::Get | MethodKind::Set => {
                            let f = self.make_method(method, env, None)?;
                            self.define_accessor(&base, &k, f, method.kind == MethodKind::Get);
                        }
                        _ => {
                            let f = self.make_method(method, env, None)?;
                            self.set_property(&base, &k, f, method.span)?;
                        }
                    }
                }
                ObjectProp::Spread { spread } => {
                    let v = self.eval_expr(&spread.argument, env, ctx)?;
                    self.copy_own_properties(&v, &base, spread.span)?;
                }
            }
        }
        Ok(base)
    }

    fn eval_function_expr(&mut self, f: &Function, env: &EnvRef) -> Result<Value, JsError> {
        let name = f.name.as_ref().map(|i| i.name.clone());
        if let Some(n) = &name {
            // Named function expressions bind their own name in an inner
            // scope (self-reference for recursion).
            let inner = Env::child(env);
            let v = self.make_function(f, &inner)?;
            Env::declare(&inner, n, v.clone(), BindingKind::Let);
            return Ok(v);
        }
        self.make_function(f, env)
    }

    fn eval_arrow(
        &mut self,
        a: &crate::ast::ArrowFn,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        let body = match &a.body {
            ArrowBody::Expr(e) => FuncBody::Expr(e.clone()),
            ArrowBody::Block(stmts) => FuncBody::Block(stmts.clone()),
        };
        Ok(Value::Object(JsObject::new(
            Some(self.function_proto.clone()),
            ObjectKind::Function(Rc::new(JsFunction {
                name: None,
                params: a.params.clone(),
                body,
                env: env.clone(),
                this_mode: crate::value::ThisMode::Lexical,
                this: ctx.this.clone(),
                is_constructor: false,
                is_async: a.is_async,
                is_generator: false,
                class: None,
            })),
        )))
    }

    /// Resolve a [`PropKey`] to its string key.
    fn prop_key_string(
        &mut self,
        key: &PropKey,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<String, JsError> {
        match key {
            PropKey::Ident(id) => Ok(id.name.clone()),
            PropKey::Str { cooked, .. } => Ok(cooked.clone()),
            PropKey::Num { raw, .. } => {
                let n = parse_number_literal(raw).map_err(|e| self.wrap(e))?;
                Ok(number_to_js_string(n))
            }
            PropKey::Computed { expr, .. } => {
                let v = self.eval_expr(expr, env, ctx)?;
                v.to_property_key().map_err(|e| self.wrap(e))
            }
            PropKey::Private { name, span } => Err(self.ierr(
                format!("private name #{name} is not supported (Planned)"),
                *span,
            )),
        }
    }

    // -- properties -------------------------------------------------------

    /// Property read with prototype-chain walk. String primitives support
    /// `length` and index access (code points; documented divergence: the
    /// spec counts UTF-16 code units). No builtin prototypes exist yet
    /// (Planned), so other primitive reads yield `undefined`.
    fn get_property(&mut self, base: &Value, key: &str, span: Span) -> Result<Value, JsError> {
        match base {
            Value::Object(o) => {
                let base_value = Value::Object(o.clone());
                let is_array = matches!(o.borrow().kind, ObjectKind::Array);
                let is_callable = o.borrow().is_callable();
                // Builtin array instance methods are resolved by name; a real
                // own/inherited property still shadows them.
                if is_array && find_property_raw(&base_value, key).is_none() {
                    if let Some(f) = crate::builtins::lookup_array_method(key, &self.source) {
                        return Ok(f);
                    }
                }
                // `call`/`apply` are resolved by name for every callable so
                // they work for native builtins (which have no prototype) as
                // well as user functions. Real own/inherited properties win.
                if is_callable && find_property_raw(&base_value, key).is_none() {
                    match key {
                        "call" => {
                            return Ok(crate::builtins::call_method_for(base_value, &self.source))
                        }
                        "apply" => {
                            return Ok(crate::builtins::apply_method_for(base_value, &self.source))
                        }
                        _ => {}
                    }
                }
                self.get_object_property(o, key, base_value, span)
            }
            Value::String(s) => {
                // String primitives have no prototype object in this model;
                // their builtin methods are resolved by name.
                if let Some(f) = crate::builtins::lookup_string_method(key, &self.source) {
                    return Ok(f);
                }
                if key == "length" {
                    Ok(Value::Number(s.chars().count() as f64))
                } else if let Some(idx) = parse_array_index(key) {
                    Ok(s.chars()
                        .nth(idx as usize)
                        .map(|c| Value::str(c.to_string()))
                        .unwrap_or(Value::Undefined))
                } else {
                    Ok(Value::Undefined)
                }
            }
            Value::Number(_) | Value::Bool(_) => Ok(Value::Undefined),
            Value::Undefined | Value::Null => Err(self.terr(
                format!(
                    "Cannot read properties of {} (reading '{}')",
                    match base {
                        Value::Null => "null".to_string(),
                        _ => "undefined".to_string(),
                    },
                    key
                ),
                span,
            )),
        }
    }

    fn get_object_property(
        &mut self,
        o: &ObjectRef,
        key: &str,
        base: Value,
        span: Span,
    ) -> Result<Value, JsError> {
        let mut cur = o.clone();
        // Cycle guard: a forged prototype cycle (direct Rust `proto`
        // writes) must terminate as "not found", never loop. JS-level
        // cycles are rejected at set time (see `set_property`).
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        loop {
            if !seen.insert(Rc::as_ptr(&cur) as usize) {
                return Ok(Value::Undefined);
            }
            let (own, proto) = {
                let obj = cur.borrow();
                let own = if let Some(idx) = parse_array_index(key) {
                    if (idx as usize) < obj.elements.len() {
                        obj.elements[idx as usize].clone().map(Property::Data)
                    } else {
                        None
                    }
                } else if key == "length" && matches!(obj.kind, ObjectKind::Array) {
                    // Array exotic `length` (own property).
                    Some(Property::Data(Value::Number(obj.elements.len() as f64)))
                } else {
                    obj.props.get(key).cloned()
                };
                (own, obj.proto.clone())
            };
            if let Some(p) = own {
                return match p {
                    Property::Data(v) => Ok(v),
                    Property::Accessor {
                        getter: Some(g), ..
                    } => self.call_value(&g, base.clone(), vec![], Value::Undefined, span),
                    Property::Accessor { getter: None, .. } => Ok(Value::Undefined),
                };
            }
            // Emulated `__proto__` accessor (documented minimal path; the
            // legacy accessor normally lives on Object.prototype).
            if key == "__proto__" {
                return Ok(match proto.clone() {
                    Some(p) => Value::Object(p),
                    None => Value::Null,
                });
            }
            match proto {
                Some(p) => cur = p,
                None => return Ok(Value::Undefined),
            }
        }
    }

    /// `super.name` — read from the parent prototype with `this` bound.
    fn super_get(&mut self, key: &str, span: Span, ctx: &mut Ctx) -> Result<Value, JsError> {
        let ci = ctx
            .super_info
            .clone()
            .ok_or_else(|| self.ierr("`super` outside a class method", span))?;
        match &ci.parent_proto {
            Some(p) => {
                let base = ctx.this.clone();
                self.get_object_property(p, key, base, span)
            }
            None => Ok(Value::Undefined),
        }
    }

    /// Property write: own data, accessor setter (own or inherited),
    /// `__proto__` link (documented minimal path), array `length`, the
    /// small-int index path, or a new own data property.
    fn set_property(
        &mut self,
        base: &Value,
        key: &str,
        value: Value,
        span: Span,
    ) -> Result<(), JsError> {
        let o = match base {
            Value::Object(o) => o.clone(),
            Value::Undefined | Value::Null => {
                return Err(self.terr(
                    format!(
                        "Cannot set properties of {} (reading '{}')",
                        match base {
                            Value::Null => "null".to_string(),
                            _ => "undefined".to_string(),
                        },
                        key
                    ),
                    span,
                ))
            }
            _ => {
                return Err(self.terr(
                    "Cannot set properties of a primitive value (strict semantics)",
                    span,
                ))
            }
        };
        // Own property?
        let own = {
            let obj = o.borrow();
            if let Some(idx) = parse_array_index(key) {
                if (idx as usize) < obj.elements.len() {
                    obj.elements[idx as usize].clone().map(Property::Data)
                } else {
                    None
                }
            } else {
                obj.props.get(key).cloned()
            }
        };
        match own {
            Some(Property::Accessor { setter, .. }) => {
                if let Some(s) = setter {
                    self.call_value(&s, base.clone(), vec![value], Value::Undefined, span)?;
                }
                return Ok(());
            }
            Some(Property::Data(_)) => {
                let mut obj = o.borrow_mut();
                if let Some(idx) = parse_array_index(key) {
                    let idx = idx as usize;
                    if idx >= obj.elements.len() {
                        obj.elements.resize(idx + 1, None);
                    }
                    obj.elements[idx] = Some(value);
                } else {
                    obj.props.insert(key.to_string(), Property::Data(value));
                }
                return Ok(());
            }
            None => {}
        }
        // `__proto__` setter (documented minimal path; legacy accessor
        // semantics): only an object or `null` is accepted — any other
        // value is ignored — and a prototype that would create a cycle is
        // rejected (the assignment is a silent no-op, matching the legacy
        // setter returning `false`; the prototype is left unchanged).
        if key == "__proto__" {
            let new_proto = match &value {
                Value::Object(p) => Some(p.clone()),
                Value::Null => None,
                _ => return Ok(()),
            };
            if crate::value::would_create_proto_cycle(&o, &new_proto) {
                return Ok(());
            }
            o.borrow_mut().proto = new_proto;
            return Ok(());
        }
        // Array `length`.
        let is_array = matches!(o.borrow().kind, ObjectKind::Array);
        if is_array && key == "length" {
            let n = value.to_number().map_err(|e| self.wrap(e))? as usize;
            let mut obj = o.borrow_mut();
            obj.elements.resize(n, None);
            return Ok(());
        }
        // Inherited accessor setter? (cycle-guarded walk, as in reads)
        let mut cur = o.borrow().proto.clone();
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        while let Some(p) = cur {
            if !seen.insert(Rc::as_ptr(&p) as usize) {
                break;
            }
            let (prop, next) = {
                let obj = p.borrow();
                (obj.props.get(key).cloned(), obj.proto.clone())
            };
            if let Some(Property::Accessor { setter, .. }) = prop {
                if let Some(s) = setter {
                    self.call_value(&s, base.clone(), vec![value], Value::Undefined, span)?;
                }
                return Ok(());
            }
            if prop.is_some() {
                break; // inherited data property: shadow with own below
            }
            cur = next;
        }
        // Index path or new own property.
        let mut obj = o.borrow_mut();
        if let Some(idx) = parse_array_index(key) {
            let idx = idx as usize;
            if idx >= obj.elements.len() {
                obj.elements.resize(idx + 1, None);
            }
            obj.elements[idx] = Some(value);
        } else {
            if !obj.props.contains_key(key) {
                obj.prop_order.push(key.to_string());
            }
            obj.props.insert(key.to_string(), Property::Data(value));
        }
        Ok(())
    }

    /// Define or merge a getter/setter on `key`.
    fn define_accessor(&mut self, base: &Value, key: &str, f: Value, is_get: bool) {
        if let Value::Object(o) = base {
            let mut obj = o.borrow_mut();
            if let Some(idx) = parse_array_index(key) {
                let idx = idx as usize;
                if idx >= obj.elements.len() {
                    obj.elements.resize(idx + 1, None);
                }
                obj.elements[idx] = Some(f);
                return;
            }
            let existing = obj.props.get(key).cloned();
            match existing {
                Some(Property::Accessor { getter, setter }) => {
                    let (mut g, mut s) = (getter, setter);
                    if is_get {
                        g = Some(f);
                    } else {
                        s = Some(f);
                    }
                    obj.props.insert(
                        key.to_string(),
                        Property::Accessor {
                            getter: g,
                            setter: s,
                        },
                    );
                }
                Some(Property::Data(_)) => {
                    // An accessor replaces an existing data property with
                    // only this half (documented simplification).
                    obj.props.insert(
                        key.to_string(),
                        if is_get {
                            Property::Accessor {
                                getter: Some(f),
                                setter: None,
                            }
                        } else {
                            Property::Accessor {
                                getter: None,
                                setter: Some(f),
                            }
                        },
                    );
                }
                None => {
                    obj.prop_order.push(key.to_string());
                    obj.props.insert(
                        key.to_string(),
                        if is_get {
                            Property::Accessor {
                                getter: Some(f),
                                setter: None,
                            }
                        } else {
                            Property::Accessor {
                                getter: None,
                                setter: Some(f),
                            }
                        },
                    );
                }
            }
        }
    }

    fn delete_property(&mut self, base: &Value, key: &str, span: Span) -> Result<Value, JsError> {
        if let Value::Object(o) = base {
            let mut obj = o.borrow_mut();
            if let Some(idx) = parse_array_index(key) {
                let idx = idx as usize;
                if idx < obj.elements.len() {
                    obj.elements[idx] = None;
                }
            } else {
                obj.props.remove(key);
                obj.prop_order.retain(|k| k != key);
            }
            let _ = span;
            Ok(Value::Bool(true))
        } else {
            Ok(Value::Bool(true))
        }
    }

    fn has_property(&mut self, base: &Value, key: &str) -> bool {
        if let Value::Object(o) = base {
            let mut cur = Some(o.clone());
            // Cycle-guarded: a forged prototype cycle ends the walk.
            let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
            while let Some(o) = cur {
                if !seen.insert(Rc::as_ptr(&o) as usize) {
                    return false;
                }
                let (found, proto) = {
                    let obj = o.borrow();
                    let found = if let Some(idx) = parse_array_index(key) {
                        (idx as usize) < obj.elements.len() && obj.elements[idx as usize].is_some()
                    } else {
                        obj.props.contains_key(key)
                    };
                    (found, obj.proto.clone())
                };
                if found {
                    return true;
                }
                if key == "__proto__" {
                    return true;
                }
                cur = proto;
            }
        }
        false
    }

    /// Own enumerable keys: integer indices ascending, then string keys in
    /// insertion order (matches the spec for ordinary objects).
    fn enumerate_keys(&mut self, base: &Value) -> Vec<String> {
        let mut out = Vec::new();
        match base {
            Value::Object(o) => {
                let obj = o.borrow();
                for (i, element) in obj.elements.iter().enumerate() {
                    if element.is_some() {
                        out.push(i.to_string());
                    }
                }
                for k in &obj.prop_order {
                    if !out.contains(k) {
                        out.push(k.clone());
                    }
                }
            }
            Value::String(s) => {
                for i in 0..s.chars().count() {
                    out.push(i.to_string());
                }
            }
            _ => {}
        }
        out
    }

    /// Copy own enumerable properties from `src` to `dst` (`{...src}`).
    fn copy_own_properties(&mut self, src: &Value, dst: &Value, span: Span) -> Result<(), JsError> {
        let keys = self.enumerate_keys(src);
        for k in keys {
            let v = self.get_property(src, &k, span)?;
            self.set_property(dst, &k, v, span)?;
        }
        Ok(())
    }
}

/// Span of any export declaration variant.
fn export_span(d: &crate::ast::ExportDecl) -> Span {
    use crate::ast::ExportDecl;
    match d {
        ExportDecl::Named { span, .. }
        | ExportDecl::All { span, .. }
        | ExportDecl::Default { span, .. }
        | ExportDecl::Decl { span, .. } => *span,
    }
}

/// Map AST declaration kind to runtime binding kind.
fn binding_kind(vk: VarKind) -> BindingKind {
    match vk {
        VarKind::Var => BindingKind::Var,
        VarKind::Let => BindingKind::Let,
        VarKind::Const => BindingKind::Const,
    }
}

/// True when `e` is a member/call link of an optional chain.
fn is_chain_link(e: &Expr) -> bool {
    matches!(e, Expr::Member { .. } | Expr::Call { .. })
}

/// The outermost environment of a chain (the function's real global).
fn topmost_env(env: &EnvRef) -> EnvRef {
    let mut cur = env.clone();
    while let Some(o) = Env::outer(&cur) {
        cur = o;
    }
    cur
}

/// Build an array value from a slice.
fn make_array(items: &[Value]) -> Value {
    let arr = JsObject::array();
    {
        let mut o = arr.borrow_mut();
        for v in items {
            o.elements.push(Some(v.clone()));
        }
    }
    Value::Object(arr)
}

enum Callee {
    Native(Rc<NativeFn>),
    User(Rc<JsFunction>),
}

impl Interp {
    /// Call a function value (`this` provided by the call site).
    fn call_value(
        &mut self,
        f: &Value,
        this: Value,
        args: Vec<Value>,
        new_target: Value,
        span: Span,
    ) -> Result<Value, JsError> {
        // A nested call is not part of the *current* coroutine's replay trace:
        // on replay the enclosing call expression is itself memoized, so the
        // nested steps must not consume step ids. Save and clear the trace.
        let saved_trace = trace_take();
        let result = self.call_value_inner(f, this, args, new_target, span);
        // A coroutine started by this call must have restored the outer trace
        // to `None` before returning; be defensive and never leak one.
        let _leaked = trace_take();
        if let Some(tr) = saved_trace {
            trace_install(tr);
        }
        result
    }

    fn call_value_inner(
        &mut self,
        f: &Value,
        this: Value,
        args: Vec<Value>,
        new_target: Value,
        span: Span,
    ) -> Result<Value, JsError> {
        let _gc_guard = crate::gc::enter_arena(&self.arena);
        let callee = match f {
            Value::Object(o) => {
                let obj = o.borrow();
                match &obj.kind {
                    ObjectKind::Native(n) => Callee::Native(n.clone()),
                    ObjectKind::Function(fun) => Callee::User(fun.clone()),
                    _ => {
                        return Err(
                            self.terr(format!("{} is not a function", f.to_debug_string()), span)
                        )
                    }
                }
            }
            _ => return Err(self.terr(format!("{} is not a function", f.to_debug_string()), span)),
        };
        match callee {
            Callee::Native(n) => (n.func)(Some(this), &args).map_err(|mut e| {
                // Builtin errors are created with a default span; attach the
                // real call-site span so line/column point at the invocation.
                if e.span == Span::default() {
                    e.span = span;
                }
                self.wrap(e)
            }),
            Callee::User(fun) => {
                if fun.is_async && fun.is_generator {
                    Err(self.ierr(
                        "async generator functions are not supported (Planned)",
                        span,
                    ))
                } else if fun.is_async {
                    self.call_async(&fun, this, args, span)
                } else if fun.is_generator {
                    self.make_generator(&fun, this, args, span)
                } else {
                    self.call_user_function(&fun, this, args, new_target, span)
                }
            }
        }
    }

    fn call_user_function(
        &mut self,
        fun: &Rc<JsFunction>,
        this: Value,
        args: Vec<Value>,
        new_target: Value,
        span: Span,
    ) -> Result<Value, JsError> {
        let this = if fun.this_mode == crate::value::ThisMode::Lexical {
            fun.this.clone()
        } else {
            this
        };
        let call_env = Env::function_scope(&fun.env);
        // Minimal `arguments` (array-like): bound before parameters so a
        // parameter named `arguments` shadows it (documented divergence:
        // no sloppy-mode parameter aliasing).
        if fun.this_mode == crate::value::ThisMode::Bound {
            Env::declare(&call_env, "arguments", make_array(&args), BindingKind::Var);
        }
        let mut ctx = Ctx {
            this,
            new_target,
            super_info: fun.class.clone(),
        };
        self.bind_params(&fun.params, &args, &call_env, &mut ctx)?;
        let flow = match &fun.body {
            FuncBody::Block(stmts) => self.exec_stmt_list(stmts, &call_env, &mut ctx)?,
            FuncBody::Expr(e) => Flow::Normal(Some(self.eval_expr(e, &call_env, &mut ctx)?)),
            FuncBody::DefaultCtor { derived } => {
                if *derived {
                    if let Some(ci) = &fun.class {
                        if let Some(parent) = &ci.parent_ctor {
                            self.call_value(
                                parent,
                                ctx.this.clone(),
                                args.clone(),
                                ctx.new_target.clone(),
                                span,
                            )?;
                        }
                    }
                }
                Flow::Normal(None)
            }
        };
        Ok(match flow {
            Flow::Return(v) => v,
            Flow::Normal(v) => v.unwrap_or(Value::Undefined),
            _ => Value::Undefined,
        })
    }

    /// `new C(...)`.
    fn construct(
        &mut self,
        callee: &Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, JsError> {
        let is_ctor = match callee {
            Value::Object(o) => {
                let obj = o.borrow();
                match &obj.kind {
                    ObjectKind::Function(f) => f.is_constructor,
                    ObjectKind::Native(_) => true,
                    _ => false,
                }
            }
            _ => false,
        };
        if !is_ctor {
            return Err(self.terr(
                format!("{} is not a constructor", callee.to_debug_string()),
                span,
            ));
        }
        let proto = match self.get_property(callee, "prototype", span)? {
            Value::Object(p) => Some(p),
            _ => None,
        };
        let obj = JsObject::ordinary(proto);
        let result = self.call_value(
            callee,
            Value::Object(obj.clone()),
            args,
            callee.clone(),
            span,
        )?;
        Ok(if result.is_object() {
            result
        } else {
            Value::Object(obj)
        })
    }

    /// Build a function value from a declaration/expression. `async` and
    /// generator functions are real callables with dedicated call paths.
    fn make_function(&mut self, f: &Function, env: &EnvRef) -> Result<Value, JsError> {
        if f.is_async && f.is_generator {
            return Err(self.ierr(
                "async generator functions are not supported (Planned)",
                f.span,
            ));
        }
        let name = f.name.as_ref().map(|i| i.name.clone());
        let fnval = Value::Object(JsObject::new(
            Some(self.function_proto.clone()),
            ObjectKind::Function(Rc::new(JsFunction {
                name,
                params: f.params.clone(),
                body: FuncBody::Block(f.body.clone()),
                env: env.clone(),
                this_mode: crate::value::ThisMode::Bound,
                this: Value::Undefined,
                is_constructor: true,
                is_async: f.is_async,
                is_generator: f.is_generator,
                class: None,
            })),
        ));
        let proto = JsObject::ordinary(None);
        set_own_data(&fnval, "prototype", Value::Object(proto.clone()))?;
        set_own_data(&Value::Object(proto), "constructor", fnval.clone())?;
        Ok(fnval)
    }

    /// Build a method value (object literals and class bodies).
    fn make_method(
        &mut self,
        m: &MethodDef,
        env: &EnvRef,
        class: Option<Rc<ClassInfo>>,
    ) -> Result<Value, JsError> {
        if m.is_async && m.is_generator {
            return Err(self.ierr(
                "async generator methods are not supported (Planned)",
                m.span,
            ));
        }
        let name = match &m.key {
            PropKey::Ident(id) => Some(id.name.clone()),
            PropKey::Str { cooked, .. } => Some(cooked.clone()),
            PropKey::Num { raw, .. } => {
                let n = parse_number_literal(raw).map_err(|e| self.wrap(e))?;
                Some(number_to_js_string(n))
            }
            PropKey::Computed { .. } => None,
            PropKey::Private { name, span } => {
                return Err(self.ierr(
                    format!("private name #{name} is not supported (Planned)"),
                    *span,
                ))
            }
        };
        Ok(Value::Object(JsObject::new(
            Some(self.function_proto.clone()),
            ObjectKind::Function(Rc::new(JsFunction {
                name,
                params: m.params.clone(),
                body: FuncBody::Block(m.body.clone()),
                env: env.clone(),
                this_mode: crate::value::ThisMode::Bound,
                this: Value::Undefined,
                is_constructor: m.kind == MethodKind::Constructor,
                is_async: m.is_async,
                is_generator: m.is_generator,
                class,
            })),
        )))
    }

    fn bind_params(
        &mut self,
        params: &[Pattern],
        args: &[Value],
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<(), JsError> {
        for (i, p) in params.iter().enumerate() {
            let v = args.get(i).cloned().unwrap_or(Value::Undefined);
            self.bind_pattern(p, &v, env, ctx, BindingKind::Param)?;
        }
        Ok(())
    }

    /// Destructuring *binding* (declarations, parameters, catch).
    fn bind_pattern(
        &mut self,
        pat: &Pattern,
        value: &Value,
        env: &EnvRef,
        ctx: &mut Ctx,
        kind: BindingKind,
    ) -> Result<(), JsError> {
        match pat {
            Pattern::Ident(id) => {
                match kind {
                    BindingKind::Var => {
                        Env::declare_var(env, &id.name);
                        Env::set(env, &id.name, value.clone())
                            .map_err(|e| self.wrap(JsError::new(e.kind, e.message, id.span)))?;
                    }
                    BindingKind::Let | BindingKind::Const => {
                        Env::initialize(env, &id.name, value.clone(), kind);
                    }
                    _ => Env::declare(env, &id.name, value.clone(), kind),
                }
                Ok(())
            }
            Pattern::Assign {
                target,
                value: default,
                ..
            } => {
                let v = if value.is_undefined() {
                    self.eval_expr(default, env, ctx)?
                } else {
                    value.clone()
                };
                self.bind_pattern(target, &v, env, ctx, kind)
            }
            Pattern::Array { elements, span, .. } => {
                let vals = self.iter_values(value, *span)?;
                let mut idx = 0usize;
                for el in elements {
                    match el {
                        None => idx += 1,
                        Some(Pattern::Rest { target, .. }) => {
                            let rest: Vec<Value> = vals.iter().skip(idx).cloned().collect();
                            let arr = make_array(&rest);
                            self.bind_pattern(target, &arr, env, ctx, kind)?;
                            idx = vals.len();
                        }
                        Some(p) => {
                            let v = vals.get(idx).cloned().unwrap_or(Value::Undefined);
                            self.bind_pattern(p, &v, env, ctx, kind)?;
                            idx += 1;
                        }
                    }
                }
                Ok(())
            }
            Pattern::Object { props, rest, span } => {
                let mut used: Vec<String> = Vec::new();
                for p in props {
                    match p {
                        ObjectPatProp::Prop {
                            key,
                            value: sub,
                            span: pspan,
                        } => {
                            let k = self.prop_key_string(key, env, ctx)?;
                            let v = self.get_property(value, &k, *pspan)?;
                            used.push(k);
                            self.bind_pattern(sub, &v, env, ctx, kind)?;
                        }
                        ObjectPatProp::Rest { target, .. } => {
                            let obj = self.rest_object(value, &used, *span)?;
                            self.bind_pattern(target, &obj, env, ctx, kind)?;
                        }
                    }
                }
                if let Some(r) = rest {
                    let obj = self.rest_object(value, &used, *span)?;
                    self.bind_pattern(r, &obj, env, ctx, kind)?;
                }
                Ok(())
            }
            Pattern::Rest { span, .. } => {
                Err(self.ierr("rest element outside an array/object pattern", *span))
            }
            Pattern::Member { span, .. } => {
                Err(self.ierr("member expression in a binding pattern", *span))
            }
        }
    }

    /// Build the `{...rest}` object: own enumerable keys not in `used`.
    fn rest_object(
        &mut self,
        value: &Value,
        used: &[String],
        span: Span,
    ) -> Result<Value, JsError> {
        let obj = JsObject::ordinary(None);
        for k in self.enumerate_keys(value) {
            if !used.contains(&k) {
                let v = self.get_property(value, &k, span)?;
                self.set_property(&Value::Object(obj.clone()), &k, v, span)?;
            }
        }
        Ok(Value::Object(obj))
    }

    /// Destructuring *assignment* (assignment expressions, for-in/of heads).
    fn assign_pattern(
        &mut self,
        pat: &Pattern,
        value: &Value,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Value, JsError> {
        match pat {
            Pattern::Ident(id) => {
                let r = Ref::Name(id.name.clone(), env.clone());
                self.ref_set(&r, value.clone(), id.span)?;
                Ok(value.clone())
            }
            Pattern::Member { .. } => {
                let r = self.ref_from_pattern(pat, env, ctx)?;
                self.ref_set(&r, value.clone(), target_span(pat))?;
                Ok(value.clone())
            }
            Pattern::Assign {
                target,
                value: default,
                ..
            } => {
                let v = if value.is_undefined() {
                    self.eval_expr(default, env, ctx)?
                } else {
                    value.clone()
                };
                self.assign_pattern(target, &v, env, ctx)
            }
            Pattern::Array { elements, span, .. } => {
                let vals = self.iter_values(value, *span)?;
                let mut idx = 0usize;
                for el in elements {
                    match el {
                        None => idx += 1,
                        Some(Pattern::Rest { target, .. }) => {
                            let rest: Vec<Value> = vals.iter().skip(idx).cloned().collect();
                            let arr = make_array(&rest);
                            self.assign_pattern(target, &arr, env, ctx)?;
                            idx = vals.len();
                        }
                        Some(p) => {
                            let v = vals.get(idx).cloned().unwrap_or(Value::Undefined);
                            self.assign_pattern(p, &v, env, ctx)?;
                            idx += 1;
                        }
                    }
                }
                Ok(value.clone())
            }
            Pattern::Object { props, rest, span } => {
                let mut used: Vec<String> = Vec::new();
                for p in props {
                    match p {
                        ObjectPatProp::Prop {
                            key,
                            value: sub,
                            span: pspan,
                        } => {
                            let k = self.prop_key_string(key, env, ctx)?;
                            let v = self.get_property(value, &k, *pspan)?;
                            used.push(k);
                            self.assign_pattern(sub, &v, env, ctx)?;
                        }
                        ObjectPatProp::Rest { target, .. } => {
                            let obj = self.rest_object(value, &used, *span)?;
                            self.assign_pattern(target, &obj, env, ctx)?;
                        }
                    }
                }
                if let Some(r) = rest {
                    let obj = self.rest_object(value, &used, *span)?;
                    self.assign_pattern(r, &obj, env, ctx)?;
                }
                Ok(value.clone())
            }
            Pattern::Rest { span, .. } => {
                Err(self.ierr("rest element outside an array/object pattern", *span))
            }
        }
    }

    /// Minimal iteration values: arrays (holes → `undefined`), strings
    /// (code points), iterators produced by generator functions, and
    /// `Map`/`Set` instances plus the iterators their prototype methods
    /// return (see [`crate::mapset`]).
    /// User-defined `Symbol.iterator` — **Planned** (no `Symbol` exists).
    fn iter_values(&mut self, v: &Value, span: Span) -> Result<Vec<Value>, JsError> {
        if is_generator_iterator(v) || crate::mapset::is_mapset_iterator(v) {
            let mut out = Vec::new();
            loop {
                let r = self.iterator_next(v, Value::Undefined, span)?;
                if r.1 {
                    break;
                }
                out.push(r.0);
            }
            return Ok(out);
        }
        match v {
            Value::Object(o) => {
                if let Some(items) = crate::mapset::iterable_snapshot(v) {
                    return Ok(items);
                }
                let obj = o.borrow();
                match &obj.kind {
                    ObjectKind::Array => Ok(obj
                        .elements
                        .iter()
                        .map(|s| s.clone().unwrap_or(Value::Undefined))
                        .collect()),
                    _ => Err(self.terr(
                        format!(
                            "{} is not iterable (arrays, strings, generators, Map and Set supported)",
                            v.to_debug_string()
                        ),
                        span,
                    )),
                }
            }
            Value::String(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
            _ => Err(self.terr(
                format!(
                    "{} is not iterable (arrays, strings, generators, Map and Set supported)",
                    v.to_debug_string()
                ),
                span,
            )),
        }
    }

    /// Minimal class evaluation: constructor + methods (+ getters/setters),
    /// `extends` with `super(...)`/`super.x`. Fields, private names and
    /// static blocks raise an honest engine error (**Planned**).
    fn eval_class(&mut self, c: &Class, env: &EnvRef, ctx: &mut Ctx) -> Result<Value, JsError> {
        for m in &c.members {
            match m {
                ClassMember::Field { span, .. } => {
                    return Err(self.ierr("class fields are not supported (Planned)", *span))
                }
                ClassMember::StaticBlock { span, .. } => {
                    return Err(self.ierr("static blocks are not supported (Planned)", *span))
                }
                ClassMember::Method(md) => {
                    if md.is_async && md.is_generator {
                        return Err(self.ierr(
                            "async generator methods are not supported (Planned)",
                            md.span,
                        ));
                    }
                    if let PropKey::Private { span, .. } = &md.key {
                        return Err(
                            self.ierr("private class members are not supported (Planned)", *span)
                        );
                    }
                }
            }
        }
        let (parent_ctor, parent_proto) = match &c.super_class {
            Some(e) => {
                let s = self.eval_expr(e, env, ctx)?;
                if s.is_null() || s.is_undefined() {
                    (None, None)
                } else if s.is_callable() {
                    let p = match self.get_property(&s, "prototype", expr_span(e))? {
                        Value::Object(p) => Some(p),
                        _ => None,
                    };
                    (Some(s), p)
                } else {
                    return Err(self.terr("class extends value is not a constructor", expr_span(e)));
                }
            }
            None => (None, None),
        };
        let class_env = Env::child(env);
        let info = Rc::new(ClassInfo {
            parent_ctor,
            parent_proto,
        });
        let proto = JsObject::ordinary(info.parent_proto.clone());
        // Constructor: explicit `constructor()` or the synthesized default.
        let ctor_def = c.members.iter().find_map(|m| match m {
            ClassMember::Method(md) if md.kind == MethodKind::Constructor => Some(md),
            _ => None,
        });
        let ctor_val = match ctor_def {
            Some(md) => self.make_method(md, &class_env, Some(info.clone()))?,
            None => {
                let derived = info.parent_ctor.is_some();
                Value::Object(JsObject::new(
                    Some(self.function_proto.clone()),
                    ObjectKind::Function(Rc::new(JsFunction {
                        name: c.name.as_ref().map(|i| i.name.clone()),
                        params: vec![],
                        body: FuncBody::DefaultCtor { derived },
                        env: class_env.clone(),
                        this_mode: crate::value::ThisMode::Bound,
                        this: Value::Undefined,
                        is_constructor: true,
                        is_async: false,
                        is_generator: false,
                        class: Some(info.clone()),
                    })),
                ))
            }
        };
        set_own_data(&ctor_val, "prototype", Value::Object(proto.clone()))?;
        set_own_data(
            &Value::Object(proto.clone()),
            "constructor",
            ctor_val.clone(),
        )?;
        // Methods onto the prototype (instance) or the constructor (static).
        for m in &c.members {
            if let ClassMember::Method(md) = m {
                if md.kind == MethodKind::Constructor {
                    continue;
                }
                let k = self.prop_key_string(&md.key, env, ctx)?;
                let f = self.make_method(md, &class_env, Some(info.clone()))?;
                let target = if md.is_static {
                    ctor_val.clone()
                } else {
                    Value::Object(proto.clone())
                };
                match md.kind {
                    MethodKind::Get => self.define_accessor(&target, &k, f, true),
                    MethodKind::Set => self.define_accessor(&target, &k, f, false),
                    _ => self.set_property(&target, &k, f, md.span)?,
                }
            }
        }
        // Self-reference binding for the class name inside methods.
        if let Some(n) = &c.name {
            Env::declare(&class_env, &n.name, ctor_val.clone(), BindingKind::Let);
        }
        let _ = ctx;
        Ok(ctor_val)
    }
}

// ---------------------------------------------------------------------------
// async / await and generators
// ---------------------------------------------------------------------------

const GENERATOR_MARKER: &str = "__gudeaGenerator";
const ARRAY_ITERATOR_MARKER: &str = "__gudeaArrayIterator";

fn is_generator_iterator(v: &Value) -> bool {
    matches!(
        find_property_raw(v, GENERATOR_MARKER),
        Some(Property::Data(Value::Bool(true)))
    )
}

fn is_array_iterator(v: &Value) -> bool {
    matches!(
        find_property_raw(v, ARRAY_ITERATOR_MARKER),
        Some(Property::Data(Value::Bool(true)))
    )
}

/// True for values this engine's minimal iteration protocol can drive via
/// `next()`: generator iterators and array iterators (Map/Set iterators are
/// recognized by [`crate::mapset`] separately). Used by the `Map`/`Set`
/// constructor iterable handling in [`crate::mapset`].
pub(crate) fn is_engine_iterator(v: &Value) -> bool {
    is_generator_iterator(v) || is_array_iterator(v)
}

fn iterator_result(value: Value, done: bool) -> Value {
    let v = Value::Object(JsObject::ordinary(None));
    crate::builtins::set_prop(&v, "value", value);
    crate::builtins::set_prop(&v, "done", Value::Bool(done));
    v
}

fn flow_value(flow: Flow) -> Value {
    match flow {
        Flow::Return(v) | Flow::Normal(Some(v)) => v,
        _ => Value::Undefined,
    }
}

/// Live state of an async function invocation, carried across microtasks.
struct AsyncState {
    interp: Interp,
    fun: Rc<JsFunction>,
    env: EnvRef,
    ctx: Ctx,
    trace: Trace,
    promise: Value,
    source: Rc<str>,
}

impl Interp {
    /// An independent interpreter sharing this interpreter's global
    /// environment, prototypes and GC arena. Used by coroutines so their
    /// resumption microtasks own their evaluator while still seeing exactly
    /// the same JavaScript globals as the call site.
    fn fork(&self) -> Interp {
        Interp {
            source: self.source.clone(),
            global: self.global.clone(),
            global_this: self.global_this.clone(),
            regexp_proto: self.regexp_proto.clone(),
            function_proto: self.function_proto.clone(),
            error_protos: self.error_protos.clone(),
            module_strict: self.module_strict,
            arena: self.arena.clone(),
            gc_roots: self.gc_roots.clone(),
            gc_env_roots: self.gc_env_roots.clone(),
            dynamic_imports: self.dynamic_imports.clone(),
        }
    }

    /// An interpreter over an *existing* global environment (no builtins are
    /// re-installed, so identities such as the `Promise` constructor object
    /// are preserved). Used to evaluate a dynamically imported module after
    /// its owning graph has finished: the new module's environment is
    /// parented to the same global environment, so host globals and
    /// builtins are exactly the ones the importing code sees.
    pub(crate) fn fork_with_global(source: &str, global: &EnvRef, arena: Rc<GcArena>) -> Interp {
        let _gc_guard = crate::gc::enter_arena(&arena);
        let regexp_proto = match Env::try_get(global, "RegExp").ok().flatten() {
            Some(regexp) => match find_property_raw(&regexp, "prototype") {
                Some(Property::Data(Value::Object(o))) => o,
                _ => JsObject::ordinary(None),
            },
            None => JsObject::ordinary(None),
        };
        let function_proto = match Env::try_get(global, "Function").ok().flatten() {
            Some(f) => match find_property_raw(&f, "prototype") {
                Some(Property::Data(Value::Object(o))) => o,
                _ => JsObject::ordinary(None),
            },
            None => JsObject::ordinary(None),
        };
        let mut error_protos: HashMap<String, ObjectRef> = HashMap::new();
        for name in [
            "Error",
            "TypeError",
            "ReferenceError",
            "RangeError",
            "SyntaxError",
        ] {
            if let Ok(Some(Value::Object(o))) = Env::try_get(global, name) {
                if let Some(Property::Data(Value::Object(proto))) =
                    find_property_raw(&Value::Object(o), "prototype")
                {
                    error_protos.insert(name.to_string(), proto);
                }
            }
        }
        Interp {
            source: Rc::from(source),
            global: global.clone(),
            global_this: Value::Object(JsObject::ordinary(None)),
            regexp_proto,
            function_proto,
            error_protos,
            module_strict: false,
            arena,
            gc_roots: Vec::new(),
            gc_env_roots: Vec::new(),
            dynamic_imports: current_dynamic_import_state(),
        }
    }

    /// Shared prologue of every user call: resolve `this`, create the scope,
    /// bind parameters (including defaults) and build the context.
    fn prepare_call_env(
        &mut self,
        fun: &JsFunction,
        this: Value,
        args: &[Value],
    ) -> Result<(EnvRef, Ctx), JsError> {
        let this = if fun.this_mode == crate::value::ThisMode::Lexical {
            fun.this.clone()
        } else {
            this
        };
        let call_env = Env::function_scope(&fun.env);
        if fun.this_mode == crate::value::ThisMode::Bound {
            Env::declare(&call_env, "arguments", make_array(args), BindingKind::Var);
        }
        let mut ctx = Ctx {
            this,
            new_target: Value::Undefined,
            super_info: fun.class.clone(),
        };
        self.bind_params(&fun.params, args, &call_env, &mut ctx)?;
        Ok((call_env, ctx))
    }

    /// Run a coroutine body with the active trace. The body may complete,
    /// throw, or suspend with a [`SuspendSignal`] unwound to this driver.
    fn run_coroutine_body(
        &mut self,
        fun: &JsFunction,
        env: &EnvRef,
        ctx: &mut Ctx,
    ) -> Result<Flow, JsError> {
        match &fun.body {
            FuncBody::Block(stmts) => self.exec_stmt_list(stmts, env, ctx),
            FuncBody::Expr(e) => Ok(Flow::Normal(Some(self.eval_expr(e, env, ctx)?))),
            FuncBody::DefaultCtor { .. } => Ok(Flow::Normal(None)),
        }
    }

    /// An `async` call: install a fresh trace, run until the first `await`
    /// (or completion), and return the promise immediately.
    fn call_async(
        &mut self,
        fun: &Rc<JsFunction>,
        this: Value,
        args: Vec<Value>,
        _span: Span,
    ) -> Result<Value, JsError> {
        let (env, ctx) = self.prepare_call_env(fun, this, &args)?;
        let promise = crate::promise::new_pending();
        let state = AsyncState {
            interp: self.fork(),
            fun: fun.clone(),
            env,
            ctx,
            trace: Trace::new(),
            promise: promise.clone(),
            source: self.source.clone(),
        };
        drive_async_state(state, None)?;
        Ok(promise)
    }

    /// A generator call: do **not** run the body. Return an iterator whose
    /// `next`/`return`/`throw` methods drive it.
    fn make_generator(
        &mut self,
        fun: &Rc<JsFunction>,
        this: Value,
        args: Vec<Value>,
        _span: Span,
    ) -> Result<Value, JsError> {
        let (env, ctx) = self.prepare_call_env(fun, this, &args)?;
        let state = Rc::new(RefCell::new(GeneratorState {
            interp: self.fork(),
            fun: fun.clone(),
            env,
            ctx,
            trace: Trace::new(),
            done: false,
            pending_kind: None,
        }));
        let iter = Value::Object(JsObject::ordinary(None));
        set_own_data(&iter, GENERATOR_MARKER, Value::Bool(true))?;
        for (name, mode) in [("next", 0u8), ("return", 1), ("throw", 2)] {
            let s = state.clone();
            let method = crate::builtins::native_named(name, move |_, a| {
                let arg = a.first().cloned().unwrap_or(Value::Undefined);
                let inject = match mode {
                    0 => Inject::Value(arg),
                    1 => Inject::Return(arg),
                    _ => Inject::Throw(arg),
                };
                drive_generator(&s, inject)
            });
            set_own_data(&iter, name, method)?;
        }
        Ok(iter)
    }

    /// Injection -> expression result / abrupt completion.
    fn apply_injection(&self, inject: Inject, span: Span) -> Result<Value, JsError> {
        match inject {
            Inject::Value(v) => Ok(v),
            Inject::Throw(v) => Err(self.thrown(v, span)),
            Inject::Return(v) => Err(JsError::new(
                JsErrorKind::CoroutineReturn(v),
                "coroutine return",
                span,
            )),
        }
    }

    /// `yield*` over an array, string, generator iterator or `Map`/`Set`
    /// (and their iterators). Delegation state (including cached `next()`
    /// results) lives in the trace so replay never advances the delegated
    /// iterator twice.
    fn eval_yield_star(&mut self, value: Value, id: usize, span: Span) -> Result<Value, JsError> {
        let mut ds = match trace_delegate(id) {
            Some(d) => d,
            None => {
                let iterator = if is_generator_iterator(&value)
                    || is_array_iterator(&value)
                    || crate::mapset::is_mapset_iterator(&value)
                {
                    value.clone()
                } else if let Some(it) = crate::mapset::make_iterator(&value) {
                    it
                } else {
                    self.make_array_iterator(&value, span)?
                };
                let d = DelegateState {
                    iterator,
                    cache: Vec::new(),
                    cursor: 0,
                };
                trace_set_delegate(id, d.clone());
                d
            }
        };
        loop {
            if ds.cursor + 1 < ds.cache.len() {
                // A delegation step from an earlier replay whose resume was
                // already delivered: advance without suspending again.
                ds.cursor += 1;
                trace_set_delegate(id, ds.clone());
                continue;
            }
            if ds.cursor < ds.cache.len() {
                // The driver pushed exactly one fresh `next()` result before
                // starting this replay; deliver (or complete with) that one.
                let (val, done, ret) = ds.cache[ds.cursor].clone();
                ds.cursor += 1;
                trace_set_delegate(id, ds.clone());
                if done {
                    return Ok(ret);
                }
                trace_note_suspend(id);
                return Err(JsError::new(
                    JsErrorKind::Suspend(SuspendSignal {
                        kind: SuspendKind::YieldDelegate,
                        value: val,
                        node_id: id,
                    }),
                    "coroutine yield*",
                    span,
                ));
            }
            let r = self.iterator_next(&ds.iterator, Value::Undefined, span)?;
            let entry = if r.1 {
                (r.0.clone(), true, r.0.clone())
            } else {
                (r.0.clone(), false, Value::Undefined)
            };
            ds.cache.push(entry);
            ds.cursor += 1;
            trace_set_delegate(id, ds.clone());
            if r.1 {
                return Ok(r.0);
            }
            trace_note_suspend(id);
            return Err(JsError::new(
                JsErrorKind::Suspend(SuspendSignal {
                    kind: SuspendKind::YieldDelegate,
                    value: r.0,
                    node_id: id,
                }),
                "coroutine yield*",
                span,
            ));
        }
    }

    /// Wrap an array/string in a tiny native iterator for `yield*`.
    fn make_array_iterator(&self, value: &Value, span: Span) -> Result<Value, JsError> {
        let values: Vec<Value> = match value {
            Value::Object(o) if matches!(o.borrow().kind, ObjectKind::Array) => o
                .borrow()
                .elements
                .iter()
                .map(|s| s.clone().unwrap_or(Value::Undefined))
                .collect(),
            Value::String(s) => s.chars().map(|c| Value::str(c.to_string())).collect(),
            _ => {
                return Err(self.terr(
                    format!(
                        "{} is not iterable (arrays, strings, generators, Map and Set supported)",
                        value.to_debug_string()
                    ),
                    span,
                ))
            }
        };
        let idx = Rc::new(std::cell::RefCell::new(0usize));
        let iter = Value::Object(JsObject::ordinary(None));
        set_own_data(&iter, ARRAY_ITERATOR_MARKER, Value::Bool(true))?;
        let next = {
            let i = idx.clone();
            crate::builtins::native_named("next", move |_, _| {
                let mut n = i.borrow_mut();
                let out = if *n < values.len() {
                    iterator_result(values[*n].clone(), false)
                } else {
                    iterator_result(Value::Undefined, true)
                };
                *n += 1;
                Ok(out)
            })
        };
        set_own_data(&iter, "next", next)?;
        Ok(iter)
    }

    /// Advance an iterator via its `next` method and decode `{value, done}`.
    fn iterator_next(
        &mut self,
        iter: &Value,
        arg: Value,
        span: Span,
    ) -> Result<(Value, bool, Value), JsError> {
        if !is_generator_iterator(iter)
            && !is_array_iterator(iter)
            && !crate::mapset::is_mapset_iterator(iter)
        {
            return Err(self.terr("value is not an iterator", span));
        }
        let next = self.get_property(iter, "next", span)?;
        let r = self.call_value(&next, iter.clone(), vec![arg], Value::Undefined, span)?;
        if !r.is_object() {
            return Err(self.terr("iterator.next() did not return an object", span));
        }
        let value = self.get_property(&r, "value", span)?;
        let done = self.get_property(&r, "done", span)?.to_boolean();
        Ok((value.clone(), done, value))
    }
}

/// Run (or resume) one async coroutine step.
fn drive_async_state(mut st: AsyncState, inject: Option<Inject>) -> Result<Value, JsError> {
    let promise = st.promise.clone();
    let source = st.source.clone();
    if let Some(inj) = inject {
        st.trace.set_inject(inj);
    }
    let trace = std::mem::replace(&mut st.trace, Trace::new());
    trace_install(trace);
    let result = st.interp.run_coroutine_body(&st.fun, &st.env, &mut st.ctx);
    st.trace = trace_take().unwrap_or_else(Trace::new);

    match result {
        Err(e) => match e.kind {
            JsErrorKind::Suspend(sig) => {
                if sig.kind == SuspendKind::Await {
                    let cell = Rc::new(RefCell::new(Some(st)));
                    schedule_await_resume(&cell, sig.value, &source);
                }
                Ok(promise)
            }
            JsErrorKind::CoroutineReturn(v) => {
                crate::promise::fulfill(&promise, v);
                Ok(promise)
            }
            _ if e.is_catchable() => {
                crate::promise::reject(&promise, crate::promise::error_to_reason(&e));
                Ok(promise)
            }
            _ => Err(e),
        },
        Ok(flow) => {
            crate::promise::resolve(&promise, flow_value(flow), &source);
            Ok(promise)
        }
    }
}

/// Attach `then` handlers to the awaited value so the coroutine continues from
/// a FIFO microtask in either direction (fulfillment or rejection).
fn schedule_await_resume(cell: &Rc<RefCell<Option<AsyncState>>>, awaited: Value, source: &str) {
    let p = crate::promise::resolve_to_promise(awaited, source);
    let on_ok = {
        let c = cell.clone();
        crate::builtins::native_named("await-resume", move |_, args| {
            let v = args.first().cloned().unwrap_or(Value::Undefined);
            let cell = c.clone();
            crate::promise::queue_microtask(move || {
                if let Some(st) = cell.borrow_mut().take() {
                    let _ = drive_async_state(st, Some(Inject::Value(v)))?;
                }
                Ok(())
            });
            Ok(Value::Undefined)
        })
    };
    let on_err = {
        let c = cell.clone();
        crate::builtins::native_named("await-reject", move |_, args| {
            let reason = args.first().cloned().unwrap_or(Value::Undefined);
            let cell = c.clone();
            crate::promise::queue_microtask(move || {
                if let Some(st) = cell.borrow_mut().take() {
                    let _ = drive_async_state(st, Some(Inject::Throw(reason)))?;
                }
                Ok(())
            });
            Ok(Value::Undefined)
        })
    };
    crate::promise::then(&p, Some(on_ok), Some(on_err), source);
}

/// Live state of a module body suspended at top-level `await`.
///
/// The interpreter is forked so the resumption microtask owns its evaluator,
/// exactly like an async-function coroutine, while sharing globals and the GC
/// arena with the module graph.
pub(crate) struct TopLevelState {
    interp: Interp,
    stmts: Vec<Stmt>,
    env: EnvRef,
    ctx: Ctx,
    trace: Trace,
    source: Rc<str>,
    done: Rc<Cell<bool>>,
}

impl Interp {
    /// Start a module body under a fresh trace. `done` is set once the body
    /// completes (normally or abruptly), never while it is suspended.
    pub(crate) fn start_top_level(
        &self,
        stmts: &[Stmt],
        env: &EnvRef,
        source: &str,
        done: Rc<Cell<bool>>,
    ) -> TopLevelState {
        TopLevelState {
            interp: self.fork(),
            stmts: stmts.to_vec(),
            env: env.clone(),
            ctx: Ctx::default(),
            trace: Trace::new(),
            source: source.into(),
            done,
        }
    }
}

/// Run (or resume) one module top-level body. Returns `None` when the body
/// suspended at an `await`; the resume is scheduled as a FIFO microtask.
pub(crate) fn drive_top_level(
    mut st: TopLevelState,
    inject: Option<Inject>,
) -> Result<Option<Value>, JsError> {
    if let Some(inj) = inject {
        st.trace.set_inject(inj);
    }
    let trace = std::mem::replace(&mut st.trace, Trace::new());
    trace_install(trace);
    let _gc_guard = crate::gc::enter_arena(&st.interp.arena);
    let result = st
        .interp
        .exec_stmt_list_no_hoist(&st.stmts, &st.env, &mut st.ctx);
    st.trace = trace_take().unwrap_or_else(Trace::new);

    match result {
        Err(e) => match &e.kind {
            JsErrorKind::Suspend(sig) if sig.kind == SuspendKind::Await => {
                let awaited = sig.value.clone();
                let source = st.source.clone();
                let cell = Rc::new(RefCell::new(Some(st)));
                schedule_top_level_resume(&cell, awaited, &source);
                Ok(None)
            }
            _ => {
                st.done.set(true);
                Err(e)
            }
        },
        Ok(flow) => {
            st.done.set(true);
            Ok(Some(flow_value(flow)))
        }
    }
}

/// Attach `then` handlers that restart a suspended module body from a
/// microtask, mirroring [`schedule_await_resume`] for async functions.
fn schedule_top_level_resume(
    cell: &Rc<RefCell<Option<TopLevelState>>>,
    awaited: Value,
    source: &str,
) {
    let p = crate::promise::resolve_to_promise(awaited, source);
    let on_ok = {
        let c = cell.clone();
        crate::builtins::native_named("module-await-resume", move |_, args| {
            let v = args.first().cloned().unwrap_or(Value::Undefined);
            let c = c.clone();
            crate::promise::queue_microtask(move || {
                if let Some(st) = c.borrow_mut().take() {
                    drive_top_level(st, Some(Inject::Value(v)))?;
                }
                Ok(())
            });
            Ok(Value::Undefined)
        })
    };
    let on_err = {
        let c = cell.clone();
        crate::builtins::native_named("module-await-reject", move |_, args| {
            let reason = args.first().cloned().unwrap_or(Value::Undefined);
            let c = c.clone();
            crate::promise::queue_microtask(move || {
                if let Some(st) = c.borrow_mut().take() {
                    drive_top_level(st, Some(Inject::Throw(reason)))?;
                }
                Ok(())
            });
            Ok(Value::Undefined)
        })
    };
    crate::promise::then(&p, Some(on_ok), Some(on_err), source);
}

/// Live state of a generator invocation.
struct GeneratorState {
    interp: Interp,
    fun: Rc<JsFunction>,
    env: EnvRef,
    ctx: Ctx,
    trace: Trace,
    done: bool,
    pending_kind: Option<SuspendKind>,
}

/// Run the generator body to the next `yield`, completion or error.
fn drive_generator(state: &Rc<RefCell<GeneratorState>>, inject: Inject) -> Result<Value, JsError> {
    let mut st = state.borrow_mut();
    if st.done {
        return Ok(iterator_result(Value::Undefined, true));
    }
    if st.pending_kind == Some(SuspendKind::YieldDelegate) {
        let target = st.trace.target;
        let delegate = st.trace.delegates.get(&target).cloned();
        match (&inject, delegate) {
            (Inject::Value(v), Some(ds)) => {
                let r = st
                    .interp
                    .iterator_next(&ds.iterator, v.clone(), Span::default())?;
                if let Some(entry) = st.trace.delegates.get_mut(&target) {
                    entry.cache.push(if r.1 {
                        (r.0.clone(), true, r.0.clone())
                    } else {
                        (r.0.clone(), false, Value::Undefined)
                    });
                }
            }
            (Inject::Return(v) | Inject::Throw(v), Some(ds)) => {
                let is_return = matches!(inject, Inject::Return(_));
                let finish = st.interp.get_property(
                    &ds.iterator,
                    if is_return { "return" } else { "throw" },
                    Span::default(),
                )?;
                if finish.is_callable() {
                    let _ = st.interp.call_value(
                        &finish,
                        ds.iterator.clone(),
                        vec![v.clone()],
                        Value::Undefined,
                        Span::default(),
                    );
                }
                st.done = true;
                return Ok(iterator_result(v.clone(), true));
            }
            _ => {}
        }
    }
    st.trace.set_inject(inject);
    let trace = std::mem::replace(&mut st.trace, Trace::new());
    trace_install(trace);
    let result = {
        let state = &mut *st;
        let GeneratorState {
            interp,
            fun,
            env,
            ctx,
            ..
        } = state;
        interp.run_coroutine_body(fun, env, ctx)
    };
    st.trace = trace_take().unwrap_or_else(Trace::new);
    match result {
        Err(e) => match e.kind {
            JsErrorKind::Suspend(sig) => {
                st.pending_kind = Some(sig.kind);
                Ok(iterator_result(sig.value, false))
            }
            JsErrorKind::CoroutineReturn(v) => {
                st.done = true;
                Ok(iterator_result(v, true))
            }
            _ if e.is_catchable() => {
                st.done = true;
                Err(e)
            }
            _ => Err(e),
        },
        Ok(flow) => {
            st.done = true;
            Ok(iterator_result(flow_value(flow), true))
        }
    }
}
