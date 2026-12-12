//! # gudea-javascript
//!
//! GUDEA's independent ECMAScript engine. No existing JavaScript engine
//! (V8, SpiderMonkey, JavaScriptCore, QuickJS, Boa, ...) is used, wrapped,
//! or copied from. std-only, zero `unsafe`.
//!
//! Implementation blueprints for this crate live in
//! `documentation/blueprints/` (b01-js-tokenizer, b02-js-parser, b03-js-ast,
//! b04-js-bytecode, b05-js-interpreter, ...).
//!
//! ## Entry points
//!
//! - [`eval_program`] — parse **and evaluate** a classic script, returning
//!   the program completion value (the value of the last value-producing
//!   statement; expression statements always produce one).
//! - [`parse_script`] — parse a classic script ([`ProgramKind::Script`]).
//! - [`parse_module`] — parse an ES module (always strict).
//! - [`eval_module`] / [`ModuleGraph`] — **link and evaluate** ES modules with
//!   caller-supplied source resolution (no filesystem/URL I/O), live bindings,
//!   re-exports and cycle support.
//! - [`to_debug_string`] / `Program::to_debug_string` — deterministic
//!   structural dump of the AST (test/tooling aid, *not* a source printer).
//! - [`Value::to_debug_string`] — stable, test-friendly value rendering.
//!
//! ## Coverage and status
//!
//! ### Implemented and tested
//!
//! - **Tokenizer** ([`tokenizer`]): identifiers/keywords/reserved words with
//!   unicode escapes in identifiers (escaped reserved words rejected);
//!   numeric literals (decimal, hex `0x`, octal `0o`, binary `0b`, `_`
//!   separators, exponents, BigInt `1n`, leading-dot `.5`, legacy octal
//!   `0755`/`08` flagged for strict mode); string literals (all escapes,
//!   `\u{...}`, `\xNN`, `\uNNNN`, line continuations, legacy octal escapes
//!   flagged); template literals with cooked/raw chunks and `${}` nesting;
//!   regex literals (body/flags only) with flag validation; all punctuators
//!   (`?? ?. ??= ||= &&= **= ** => ... >>>=` etc., maximal munch, `?.`
//!   splits before digits); comments, hashbang `#!`, Annex B `-->`/`<!--`
//!   line comments; exact byte spans ([`Span`]) and per-token flags.
//! - **Goal switching** (regex vs. division): parser-directed via
//!   [`token::LexGoal`]; template tails resume through
//!   `Tokenizer::next_template_chunk` so `}` never confuses blocks and
//!   templates.
//! - **Parser** ([`parser`]): full expression grammar with correct
//!   precedence/associativity (incl. `**` right-associativity, unary
//!   operand errors, `??`/`||`/`&&` mixing errors); conditional, sequence,
//!   assignment (all compounds), `new`/`new.target`, calls, member/optional
//!   chains, tagged templates, `yield`/`yield*`, `await`, dynamic
//!   `import()`/`import.meta`; arrow functions (incl. `async`, single-param
//!   and paren cover disambiguation); destructuring patterns in parameters,
//!   assignments and declarations (defaults, rest, computed keys); spread;
//!   object literals (shorthand, computed, methods, getters/setters,
//!   generators, async); classes (`extends`, `super` parsing, `static`,
//!   `#private` fields/methods, static blocks, constructors); all statements
//!   (var/let/const, if/else, for/for-in/for-of incl. `for await`, while,
//!   do-while, switch, try/catch (optional binding)/finally, throw, return,
//!   break/continue with labels, labeled statements, `with`, `debugger`);
//!   function declarations/expressions (incl. generators and async);
//!   module syntax (`import`/`export` with `as`, default, namespace,
//!   re-exports).
//! - **ASI** is implemented in the parser (documented choice): explicit
//!   rules over tokenizer `NEWLINE_BEFORE` flags, including restricted
//!   productions (`return`/`throw`/`break`/`continue`/`yield`, postfix
//!   `++`/`--`, do-while).
//! - **Errors**: [`SyntaxError`] with kind + byte span + message; parsing
//!   stops at the first error; early errors include `??` mixing, invalid
//!   assignment targets, rest placement, `**` unary operand, duplicate
//!   private names/constructors, getter/setter arity, labels, and the core
//!   strict-mode set (`with`, legacy octal, strict-reserved bindings,
//!   `delete` of bare identifiers, top-level `return`).
//! - **Hardening**: nesting-depth limit ([`parser::MAX_NESTING_DEPTH`])
//!   returns an error instead of overflowing the stack; sources > 4 GiB
//!   rejected (spans are `u32`).
//! - **Interpreter** ([`interp`], this milestone — an **AST-walking**
//!   evaluator; the bytecode/VM design of b04/b05 is **Planned**):
//!   values ([`value`]: Undefined/Null/Bool/Number/String/Object with
//!   prototype links, a documented small-int index path, and function
//!   objects — user closures *and* native Rust closures); lexical
//!   environments ([`env`]: scope chains, `var`/`let`/`const`, TDZ,
//!   closures, per-iteration `for (let ...)` capture, minimal
//!   `arguments`); full expression evaluation (member/call/computed
//!   access, `new`, unary, `++`/`--`, binary arithmetic/bitwise/shift/
//!   comparison with real `ToPrimitive`/`ToNumber`/`ToString` coercion for
//!   common cases, `==` vs `===`, `&&`/`||`/`??` with short-circuit value
//!   return, conditional, all compound assignments, basic destructuring
//!   assignment, spread in calls/arrays, template literals, comma);
//!   statements (blocks, declarations with documented hoisting rules,
//!   `if`/`while`/`do-while`/`for` (all heads, let-per-iteration done
//!   correctly)/`for-in`/`for-of` (arrays/strings), `switch` fall-through,
//!   `try`/`catch`/`finally` incl. `finally` overriding returns and
//!   throws, `throw` of any value, labeled statements, labeled
//!   `break`/`continue`, `return`, `debugger` no-op, function
//!   declarations, minimal classes — constructor + methods +
//!   getters/setters + `extends` + `super(...)`/`super.x`); runtime errors
//!   ([`JsError`]) carry message + line/column derived from AST spans, and
//!   thrown JS values are distinguished from engine errors (engine
//!   limitation errors are deliberately not catchable).
//!
//! ### Planned (not implemented — never faked)
//!
//! - **Bytecode / register VM** (b04/b05) — **Planned**. This crate is an
//!   AST-walking interpreter by design choice; no bytecode exists or is
//!   claimed.
//! - **Deterministic cycle collector** ([`gc`]) — **Implemented and tested**.
//!   [`gc::GcArena`] keeps weak references to every `JsObject`/`Env` created
//!   by an interpreter; [`interp::Interp::collect_garbage`] traces from
//!   explicitly supplied roots and cuts the edges of unreachable cycles.
//!   It is **host-driven only** (never implicit during evaluation) and is
//!   deliberately **not** a moving GC: no JS `WeakRef`/finalizers, and Values
//!   captured inside opaque host closures must be rooted by the embedder
//!   ([`interp::Interp::add_gc_root`]). See [`gc`] for the full contract.
//! - **Promises + microtask queue** ([`promise`]) — **Implemented and tested**:
//!   `Promise` with `resolve`/`reject`/`all`/`race`/`allSettled`/`any`, the
//!   `then`/`catch`/`finally` prototype methods, thenable assimilation,
//!   once-only settle, self-resolution `TypeError`, and a **host-driven** FIFO
//!   microtask queue ([`queue_microtask`], [`drain_microtasks`]) that is never
//!   drained implicitly by [`eval_program`]. Non-goals: real I/O/timers and
//!   unhandled-rejection reporting.
//! - **`async`/`await` and generators** — **Implemented and tested**:
//!   `async function` / `async` arrows / async methods return a Promise
//!   immediately; `await` suspends a coroutine and resumes from a FIFO
//!   microtask (a rejected await throws catchably at the await expression).
//!   `function*` functions/methods return an iterator with `next(value)`,
//!   `return(value)` and `throw(value)` producing `{value, done}`; `yield*`
//!   and `for...of` work over arrays, strings and generators. Resumption uses
//!   deterministic **execution-trace replay** (memoized step results so side
//!   effects happen once); it is single-threaded, std-only and `unsafe`-free.
//!   Non-goals: top-level `await` (including module top level), runtime
//!   `for await` / async iterators (parse-only, honest engine error),
//!   `async function*`, a `finally` block running *at the instant* of
//!   suspension (it runs when replay completes normally), re-entering a
//!   `yield*` node from a loop, and loops whose *update expression* has side
//!   effects (e.g. `for (let i = 0; i < n; i++) { await ... }`) — the memoized
//!   update is skipped on replay, so such loops do not advance correctly.
//! - **Module evaluation/resolution/loading** — **Implemented and tested**
//!   ([`module`]): host-driven linking/evaluation with live bindings,
//!   re-export forwarding, deterministic cycle detection, module scope
//!   isolation and side-effect imports, and registry-based dynamic
//!   `import()` (see [`module`] for its V1 limits). Non-goals:
//!   `import.meta` evaluation, real URL/path resolution
//!   and import attributes (`with { type: "json" }`) — all **Planned**.
//! - **Builtins** ([`builtins`]): a deterministic subset is **Implemented and
//!   tested** — `Array.prototype` (`map`/`filter`/`reduce`/`forEach`/`push`/
//!   `pop`/`join`/`slice`/`indexOf`/`includes`), `String.prototype` (`charAt`/
//!   `indexOf`/`slice`/`substring`/`split`/`toUpperCase`/`toLowerCase`/`trim`/
//!   `repeat`, plus `match`/`search`/`replace` backed by the RegExp engine),
//!   `Object` (`keys`/`values`/`entries`/`assign`/`create`/`getPrototypeOf`/
//!   `setPrototypeOf`), `Map`/`Set` (documented subset, see [`mapset`]),
//!   `Math` (`abs`/
//!   `min`/`max`/`floor`/`ceil`/`round`/`pow`/`sqrt`/`sign`/`trunc` — no
//!   `random`), global `Number`/`Boolean`/`String` conversions and
//!   `Array.isArray`, alongside `undefined`/`NaN`/`Infinity`. The `Error`
//!   family has **real prototype objects** (`instanceof` works, subtypes
//!   inherit from `Error.prototype`, `name`/`message` preserved) and
//!   `Function.prototype.call`/`apply` work for both JS and native functions.
//!   [`json`] supplies first-party `JSON.parse`/`JSON.stringify` (full JSON
//!   grammar with unicode escapes/surrogate pairs, duplicate keys last-wins,
//!   replacer function/array, indentation, and a typed `RangeError` for
//!   cycles). The rest (`globalThis`, boxed
//!   `new Number(...)`, `Math.random`, `toJSON`, full property attributes) is
//!   **Planned**. BigInt — **Planned** (literals error at runtime). `with` and
//!   direct `eval` — **Planned**. `Promise` is implemented in [`promise`].
//! - **RegExp** ([`regexp`], this milestone): a first-party backtracking
//!   matcher. Regex literals and the `RegExp` constructor produce first-class
//!   objects with `test`/`exec`, `source`/`flags`, flag accessors and mutable
//!   `lastIndex`. The exact supported subset and non-goals are documented in
//!   [`regexp`].
//! - **Class fields, private names (`#x`), static blocks** — **Planned**
//!   (evaluating a class containing them raises an engine error).
//! - **Proxies, Reflect, Symbols, property attributes**
//!   (writable/enumerable/configurable), proper tail calls, Annex B
//!   web-compat runtime quirks (function-in-block copies) — **Planned**.
//! - **test262 harness / coverage matrix** — **Planned** (no conformance
//!   percentages are claimed; only real runs will be reported).
//! - **`Atom` interning**, **source printer**
//!   (`Function.prototype.toString` fidelity) and **`LineMap`** (persistent
//!   offset→line/column index; errors currently compute line/column by
//!   scanning the source) — **Planned**.
//! - **Full regex engine** (b15) — the documented subset in [`regexp`] is
//!   implemented; lookbehind, named groups, Unicode property escapes and
//!   Unicode Sets remain **Planned** (never faked).
//! - **Error recovery** (multi-error, re-sync) — **Planned** (v1 stops at
//!   the first error).
//! - **Annex B web-compat grammar extensions** (function-in-if-head etc.),
//!   **`__proto__` duplicate-key early error**, **`#x in obj`** brand
//!   checks, **decorators** — **Planned**.
//!
//! Known early-error imprecision: cover shorthand-default (`{ a = 1 }`)
//! error tracking forgives errors inside default-value subtrees of converted
//! patterns and does not scan block-bodied arrow/function bodies (see
//! `parser.rs`); invalid programs in those corners may be accepted.

#![forbid(unsafe_code)]

pub mod ast;
pub mod builtins;
pub mod env;
pub mod error;
pub mod gc;
pub mod interp;
pub mod json;
pub mod mapset;
pub mod module;
pub mod parser;
pub mod promise;
pub mod regexp;
pub mod span;
pub mod token;
pub mod tokenizer;
pub mod value;

pub use crate::ast::{to_debug_string, Program, ProgramKind};
pub use crate::error::{JsError, JsErrorKind, SyntaxError, SyntaxErrorKind};
pub use crate::gc::{GcArena, GcRoots, GcStats};
pub use crate::module::{
    eval_module, eval_module_async, eval_module_with_hosts, eval_modules, ModuleGraph,
    ModuleNamespace,
};
pub use crate::parser::{parse_module, parse_script};
pub use crate::promise::{clear_microtasks, drain_microtasks, queue_microtask};
pub use crate::span::Span;
pub use crate::value::Value;

/// Parse and evaluate a classic script; returns the program completion
/// value (the value of the last value-producing statement — expression
/// statements always produce one; `undefined` when none does).
///
/// Syntax errors surface as [`JsErrorKind::SyntaxError`]; runtime failures
/// as the corresponding [`JsErrorKind`], with `Thrown` carrying a
/// user-thrown value verbatim.
pub fn eval_program(source: &str) -> Result<Value, JsError> {
    let program = parse_script(source).map_err(|e| JsError::from_syntax(&e, source))?;
    let mut interp = interp::Interp::new(source);
    interp.run_program(&program).map_err(|e| e.at(source))
}

/// Parse and evaluate a classic script with host-provided globals installed.
///
/// This is a convenience wrapper for
/// [`interp::Interp::new_with_hosts`] + [`interp::Interp::run_program`]. Host
/// names are declared as builtin global bindings before the program runs, so
/// they are visible to every function the script defines. Existing builtins
/// and [`eval_program`] are untouched: with an empty `hosts` iterator this
/// behaves exactly like [`eval_program`].
///
/// Hosts are typically objects whose methods are
/// [`value::NativeFn`] values (see `gudea-webapi` for a real example). No
/// `unsafe` code is involved — hosts share state with the embedding crate via
/// ordinary `Rc<RefCell<_>>` closures.
pub fn eval_with_host<I>(source: &str, hosts: I) -> Result<Value, JsError>
where
    I: IntoIterator<Item = (String, Value)>,
{
    let program = parse_script(source).map_err(|e| JsError::from_syntax(&e, source))?;
    let mut interp = interp::Interp::new_with_hosts(source, hosts);
    interp.run_program(&program).map_err(|e| e.at(source))
}
