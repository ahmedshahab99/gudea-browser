# b02 — JavaScript Engine: Parser and Grammar Coverage

Blueprint for the lexer/parser front end of `gudea-javascript`. Spec anchor:
ECMAScript (ECMA-262), including Annex B web-compat grammar; integration points
with the WHATWG HTML Standard (script processing) are named in §6.

## 1. Purpose and scope

Convert JavaScript source text into an AST with source spans, detect all
statically detectable errors ("Early Errors"), and support both goal symbols of
ECMA-262: *Script* and *Module*. Scope: the full lexical grammar (Unicode
identifiers, numeric literals incl. BigInt, strings with legacy octal escapes,
template literals, regex literals), cover grammars (parenthesized expressions
vs. arrow parameters; object literals vs. destructuring patterns), ASI, and
class/function/generator/async syntax. Out of scope: bytecode, interpretation,
GC, regex matching semantics, DOM/Web API bindings (`gudea-webapi`).

## 2. Current status

**Planned — nothing exists yet.** Verified in the workspace: `crates/` holds
only `gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`;
there is no `gudea-javascript` crate and no JS parsing code anywhere. Related
gaps already recorded elsewhere: `gudea-html` marks `document.write` and
scripting-related behaviors **Blocked** pending a scripting engine, and its
tokenizer runs `<script>` content in RAWTEXT mode with the spec's script-data
states **Planned**.

## 3. Proposed crate/module layout

All under `crates/gudea-javascript/`, per [architecture.md](../architecture.md)
§1.2. Dependencies: **std-only** ([ADR 0004](../adr/0004-std-only-first-party.md))
and **no dependency on `gudea-dom`** (architecture.md §1.3 rule 5).

| Module | Responsibility |
| --- | --- |
| `lib.rs` | Public API: `parse_script`, `parse_module` |
| `lexer/` | `token.rs` (frozen token contract, like `gudea-html::token`), cursor, numeric/string scanning, template and regex sub-lexing |
| `ast.rs` | AST node types with `Span` (byte offsets into source) |
| `parser/` | `expression.rs`, `statement.rs`, `declaration.rs`, `class.rs`, `pattern.rs` (cover-grammar reinterpretation), `module.rs` |
| `early_errors.rs` | Scope analysis, strict-mode checks, static semantics |
| `coverage.rs` | Grammar-feature matrix used to report real conformance data |
| `tests/` | Unit tests, round-trip tests, test262 harness adapter |

Later interpreter/GC modules join this crate as siblings (architecture.md lists
one `gudea-javascript` crate); a parser-only split is an open question (§8).

## 4. Core data structures

```rust
pub struct Span { pub start: u32, pub end: u32 }      // byte offsets
pub struct Token { pub kind: TokenKind, pub span: Span }
pub enum TokenKind {
    Punctuator(Punct), Keyword(Kw), IdentifierName(Atom),
    NumericLiteral(NumLit), StringLiteral(Atom),
    RegexLiteral { pattern: Atom, flags: Atom },
    TemplateChunk { cooked: Option<Atom>, tail: bool },
    Eof,
}
pub struct Program { pub kind: Goal /* Script | Module */, pub body: Vec<Stmt> }
pub struct Parser<'a> { source: &'a str, lexer: Lexer<'a>, peeked: Option<Token>,
                        ctx: Context /* fn/async/gen flags, strict, depth */ }
```

Identifiers are interned in a crate-local `Atom` interner (std `HashMap` +
string arena) so equality checks are O(1). Errors follow the workspace
convention (`gudea-html`/`gudea-css` style): `ParseError { kind, span,
message }`; a parse stops at the first syntax error, with room to accumulate
early-error warnings.

## 5. Key algorithms

- **Lexing:** single forward pass, O(n) time, O(1) auxiliary space. Longest-match
  punctuators; numeric scanning per ECMA-262 `NumericLiteral` (hex/binary/octal,
  separators, `n` suffix). The lexer records flags the parser needs later (e.g.
  legacy octal escape seen → early error in strict code).
- **Regex vs. division:** parser-directed lexing — the parser signals operand
  position (regex literal) vs. operator position (division), via a lexer
  checkpoint/rewind or mode hint; O(1) amortized.
- **Template literals:** a mode stack for head/middle/tail; `${...}`
  substitutions parse expressions recursively and resume template lexing. O(n).
- **Cover grammars:** `(a, b) => c` parses the parenthesized form once, then
  reinterpretation to an arrow parameter list on `=>` (and to a pattern in
  binding position), O(size of the covered subtree); ambiguity is resolved with
  bounded lookahead, no unbounded backtracking.
- **Binary expressions:** precedence climbing (Pratt), O(n); ASI and restricted
  productions (`return`/`throw`/`break`/`continue`/`yield`, arrow `=>`) live in
  the statement layer.
- **Hardening:** an explicit nesting-depth counter and token budget return
  `ParseError` instead of overflowing the stack — DoS resistance for hostile
  page scripts.

## 6. Interfaces to neighboring subsystems

| Direction | Crate | Contract |
| --- | --- | --- |
| Called by | `gudea-webapi` (Planned) | `parse_script(&str) -> Result<Program, ParseError>` / `parse_module(...)` as the first stage of script evaluation |
| Called by | `gudea-engine` / host glue (Planned) | Parse the text of `<script>` elements extracted from the DOM; `type=module` selects the Module goal |
| Calls | nothing in the workspace | std-only leaf-side crate (rule: dependencies point downward) |
| Produces for | interpreter (Planned, same crate) | `Program` AST; later, source maps for devtools via `Span` |

`gudea-html` does **not** call this crate; it stays engine-agnostic. Nothing in
today's code calls it — all rows except "Calls" are Planned.

## 7. Testing strategy

- **Unit tests** per token and per production, in the style of
  `gudea-html/tests/tokenizer.rs` (spans, edge inputs, error cases).
- **Round-trip tests:** an AST printer emits source that must re-parse to an
  equal AST (mirrors `gudea-tests/tests/roundtrip.rs`).
- **Spec conformance:** a test262 (ECMA-262 official suite) adapter — frontmatter
  parsing, negative tests matched by parse-phase errors, Script vs. Module
  goals. Pass/fail counts reported **only from actual runs**; no percentages
  claimed in advance. Annex B tests tracked separately in `coverage.rs`.
- **Property/fuzz tests:** a deterministic in-repo generator (own std PRNG,
  first-party code is std-only) producing random token streams and mutated real
  code. Invariants: never panic, never hang (depth/fuel limits), print→parse
  round-trip stability; seeds recorded for reproduction.
- **Early-error tests** transcribed from ECMA-262 "Static Semantics: Early
  Errors" productions.

## 8. Risks and open questions

- **Cover-grammar subtleties** (arrow params vs. parenthesized expressions,
  object literal vs. pattern) are the classic source of silent mis-parses;
  early errors attached to the wrong production are hard to spot.
- **Annex B policy:** real pages depend on web-compat legacy grammar (sloppy
  octal, function-in-if); plan is to implement Annex B where browsers do,
  flagged distinctly in the coverage matrix — confirm as ADR.
- **Unicode tables:** ID_Start/ID_Continue need generated tables under the
  std-only rule; generation tooling and table size are open.
- **ASI and restricted productions:** high edge-case density around line
  terminators.
- **Regex literal boundary scanning** vs. a full regex parser: only the literal
  boundary belongs here; the pattern grammar belongs to the future regex
  engine.
- **Open question:** one crate with the interpreter (as architecture.md lists)
  vs. a split `gudea-js-parser` for tooling; plan keeps one crate with hard
  module boundaries.

## 9. Milestones to a first working version

| # | Deliverable |
| --- | --- |
| M1 | Full lexical grammar + frozen `token.rs` contract + lexer unit tests |
| M2 | Expression grammar incl. cover grammars, arrows, destructuring, templates |
| M3 | Statements, declarations, functions, classes, ASI; core early errors |
| M4 | Module goal, scope analysis, strict-mode early errors |
| M5 | test262 harness + `coverage.rs` reporting measured pass/fail counts |
| M6 | Hardening (depth/fuel limits, deterministic fuzzing) + integration stubs with `gudea-webapi` |

Status: Design complete
