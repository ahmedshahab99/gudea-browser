# b03 — JavaScript engine: AST design and source positions

## 1. Purpose and scope

Blueprint for the `gudea-javascript` front end: tokenizer, parser, and AST with
faithful source-position tracking, per ECMA-262 (current edition). Scope:
lexing to tokens with spans; parsing *Script* and *Module* grammar goals;
grammar-required early errors; a stable AST contract for consumers. Out of
scope: interpreter/bytecode, GC, module loading, DOM/Web API bindings
(`gudea-webapi`). Spans matter beyond debugging: error stacks, devtools, and
`Function.prototype.toString` fidelity depend on them.

## 2. Current status

**Planned.** Verified: no `gudea-javascript` crate exists under `crates/`;
[architecture.md](../architecture.md) lists it as planned. Nothing of this
subsystem exists yet; all below is design only.

## 3. Proposed crate/module layout

One crate, `crates/gudea-javascript` ([ADR 0001](../adr/0001-workspace-layout.md)):

| Module | Responsibility |
| --- | --- |
| `span` | `Span` (byte offsets), `LineMap` for line/column lookup |
| `token` | `Token`/`TokenKind`, punctuator/keyword enums — frozen contract, cf. `gudea-html`'s `token.rs` |
| `lexer` | Hand-written scanner; lexical goal symbols (Div / RegExp / TemplateTail / Hashbang) |
| `ast` | Expressions, statements, patterns, declarations, modules |
| `parser` | Recursive descent + precedence climbing; error recovery |
| `early_errors` | Strict-mode rules, duplicate bindings, assignment-target checks |
| `printer` | AST → source (round-trip tests; `toString` later) |

**Dependencies:** none — std-only per
[ADR 0004](../adr/0004-std-only-first-party.md); must never depend on
`gudea-dom` (architecture rule 5), keeping it testable against conformance
suites.

## 4. Core data structures

```rust
pub struct Span { pub start: u32, pub end: u32 }      // byte offsets
pub struct LineMap;               // line-start table; O(log L) line/col lookup
pub struct Token { pub kind: TokenKind, pub span: Span }
pub enum TokenKind { Ident(Atom), Keyword(Kw), NumberLit /* raw text kept */,
    StringLit(Atom), TemplateHead { cooked: Atom, raw: Atom },
    Punct(Punct), RegExp { pattern: Atom, flags: Atom }, Eof }
pub enum Expr { Ident(Ident), Literal(Lit), Binary(Box<Binary>),
    Arrow(Box<Arrow>), Template(Box<Template>) /* … */ }
```

Decisions: **boxed tree, not arena** — the AST is short-lived and top-down
consumed (unlike the DOM, ADR 0002); revisit on profiling. **Every node
carries a `Span`**; literals keep *raw text*, numeric values (f64/BigInt)
computed lazily to avoid precision loss. **Binding patterns and assignment
targets are distinct shapes**; ECMA-262 cover grammars (parenthesized → arrow
params/destructuring) resolve at the closing token, never stored ambiguously.
**`Atom`** is a std-only interned string handle (parse-context string table).

## 5. Key algorithms

| Algorithm | Approach | Complexity |
| --- | --- | --- |
| Lexing | Hand-written scanner, maximal-munch punctuators | O(n) bytes |
| Regex vs division | Parser selects the ECMA-262 lexical goal (`/` after `)`/ident → Div; after operators/`(`/`return` → RegExp) | O(1)/token |
| Templates | `TemplateHead/Middle/Tail` with scanner re-entry on `}` | O(n) total |
| Expressions | Precedence climbing; bounded cover-grammar lookahead for `async`/arrow heads; no general backtracking | O(n) tokens |
| Statements | Recursive descent; ASI as a stream wrapper (restricted productions: `return`, `throw`, `break`, `continue`) | O(n) |
| Error recovery | Sync at `;`, `}`, statement keywords; collect `ParseError` like `gudea-html`; never panic on hostile input | O(n) |

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| Called by | `gudea-webapi` | `parse_script`/`parse_module` → `Result<Program, Vec<ParseError>>`; later eval binding AST to host objects |
| Called by | `gudea-browser`, `gudea-tests` | Optional `parse-js`/`tokens-js` CLI; contract/fixture tests over frozen `token`/`ast` APIs |
| Calls | none | Leaf engine crate; a future interpreter consumes this AST in-crate |

Spans must survive into runtime objects for error stacks and `toString`.

## 7. Testing strategy

- **Unit tests** per token class (numeric separators, BigInt, escapes,
  template re-lexing, ASI edges) and per production.
- **Spec conformance** via the TC39 **test262** suite for syntax/early-error
  cases; `gudea-tests` hosts a runner reporting per-feature pass/total.
- **Property tests** (std-only generators): round-trip
  `parse(print(parse(s))) == parse(s)`; span invariants — child spans nest in
  parents, offsets are UTF-8 boundaries, token spans tile the source.
- **Fuzzing** (later): byte-level target asserting termination and no panics —
  untrusted input is a security requirement.

## 8. Risks and open questions

1. **Cover grammars and ASI** are the classic correctness traps
   (destructuring parens, `async` arrows, restricted productions) — densest
   early test investment.
2. **RegExp goal-symbol errors** mis-parse silently; needs targeted tests.
3. **Recovery quality vs. spec purity**: a browser must not halt on one syntax
   error; first-milestone recovery depth is open.
4. **AST memory** for large bundles; boxed nodes may need an arena (ADR 0002).
5. **ECMA-262 annual releases** — which proposals (decorators, temporal) to
   adopt is a standing product question.
6. **`Atom` interning** may later be shared with `gudea-css`.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `span` + `token` + lexer for the full lexical grammar (goal symbols, template re-lexing); token tests |
| M2 | Expressions: precedence climbing, cover-grammar resolution, arrow functions; printer stub |
| M3 | Statements/declarations: ASI, functions, classes (initial), `for` forms; error recovery |
| M4 | `Module` goal + early-error pass (strict mode, duplicate bindings, invalid targets) |
| M5 | test262 syntax/early-error harness + property tests → first working parser |

Status: Planned
