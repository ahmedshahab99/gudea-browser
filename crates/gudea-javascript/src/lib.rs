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
//! - [`parse_script`] — parse a classic script ([`ProgramKind::Script`]).
//! - [`parse_module`] — parse an ES module (always strict).
//! - [`to_debug_string`] / `Program::to_debug_string` — deterministic
//!   structural dump of the AST (test/tooling aid, *not* a source printer).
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
//!
//! ### Planned (not implemented — never faked)
//!
//! - **Bytecode** (b04) — **Planned**.
//! - **Interpreter / evaluation** (b05) — **Planned**; `eval`-level
//!   semantics are the next milestone. Nothing is executed today.
//! - **GC** (b09) — **Planned**.
//! - **Scopes/closures runtime** (b06) — **Planned** (scope *analysis* is
//!   partial: label checks and strict binding checks exist; full scope
//!   resolution, hoisting, and duplicate-parameter checks are **Planned**).
//! - **Module evaluation/resolution/loading** — **Planned** (only module
//!   *syntax* is parsed). Import attributes (`with { type: "json" }`) —
//!   **Planned**.
//! - **Annex B web-compat quirks** — **Planned** except: legacy octal
//!   literals/escapes (accepted in sloppy mode, flagged), non-octal-decimal
//!   `08`/`09`, `\8`/`\9` escapes, `-->`/`<!--` line comments. Function-
//!   in-if-head and other Annex B grammar extensions are **Planned**.
//! - **Regex engine** — **Planned** (literals capture pattern/flags only).
//! - **Error recovery** (multi-error, re-sync) — **Planned** (v1 stops at
//!   the first error).
//! - **`Atom` interning** — **Planned** (AST names are `String`).
//! - **Source printer** (`Function.prototype.toString` fidelity) and
//!   `LineMap` (offset → line/column) — **Planned**.
//! - **test262 harness / coverage matrix** — **Planned** (no conformance
//!   percentages are claimed; only real runs will be reported).
//! - **`__proto__` duplicate-key early error**, **`#x in obj`** brand
//!   checks, **decorators** — **Planned**.
//!
//! Known early-error imprecision: cover shorthand-default (`{ a = 1 }`)
//! error tracking forgives errors inside default-value subtrees of converted
//! patterns and does not scan block-bodied arrow/function bodies (see
//! `parser.rs`); invalid programs in those corners may be accepted.

pub mod ast;
pub mod error;
pub mod parser;
pub mod span;
pub mod token;
pub mod tokenizer;

pub use crate::ast::{to_debug_string, Program, ProgramKind};
pub use crate::error::{SyntaxError, SyntaxErrorKind};
pub use crate::parser::{parse_module, parse_script};
pub use crate::span::Span;
