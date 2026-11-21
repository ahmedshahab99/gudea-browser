# B01 — JavaScript Engine: Tokenizer and Scanner

Blueprint for the lexical layer of `gudea-javascript`. Specification reference:
ECMA-262 (ECMAScript Language Specification), lexical grammar productions
(*SourceCharacter*, *WhiteSpace*, *LineTerminator*, *Comment*, *IdentifierName*,
*ReservedWord*, *Punctuator*, *NumericLiteral*, *StringLiteral*, *Template*,
*RegularExpressionLiteral*, *HashbangComment*) and the lexical-goal mechanism
(*InputElementDiv*, *InputElementRegExp*, *InputElementRegExpOrTemplate*,
*InputElementTemplateTail*). Clause numbers shift between ECMA-262 editions, so
this document names grammar productions rather than clause numbers. Supporting
standards: the Unicode Standard (ID_Start/ID_Continue property definitions,
UAX #31 semantics; UAX #15 NFC normalization for identifier comparison),
test262 (official ECMA conformance suite), RFC 8259 (the JSON-superset change
admitting U+2028/U+2029 inside string literals), WHATWG HTML (script extraction
only — handled by `gudea-html`, not here).

## 1. Purpose and scope

Convert UTF-8 JavaScript source into a token stream with exact source spans, as
defined by the ECMA-262 lexical grammar. In scope: trivia (WhiteSpace,
LineTerminator, comments, hashbang), identifiers and keyword resolution,
reserved words, punctuators (including multi-char forms and private
identifiers `#x`), numeric literals (decimal, hex/octal/binary, separators,
exponents, BigInt `n`), string literals with escape processing, template
literals (cooked and raw forms, substitution boundaries), regular-expression
literals (pattern/flags capture only — no regex compilation), and the
line-terminator metadata the parser needs for automatic semicolon insertion
(ASI) and restricted productions. Out of scope: parsing/AST construction,
evaluation, garbage collection, module resolution, regex engine, source-map
decoding. The scanner is a strict, spec-faithful lexer; error tolerance for
editors is a possible later mode, not a first-version goal.

## 2. Current status

**Status: Planned.** Verified against the workspace: `crates/` contains
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests` only;
no `gudea-javascript` crate and no JS scanning code exists anywhere in the
tree. The HTML tokenizer (`gudea-html`) and CSS tokenizer (`gudea-css`) are
different languages and are not reusable here. Nothing in this blueprint is
implemented.

## 3. Proposed crate/module layout

Per `documentation/architecture.md` §1.2–1.3, all of this lives inside the
planned `gudea-javascript` crate (engine layer, std-only for this milestone per
ADR 0004):

| Module | Responsibility |
| --- | --- |
| `lexer/mod.rs` | `Scanner`, trivia handling, goal switching, token pull API |
| `lexer/token.rs` | `Token`, `TokenKind`, `TokenFlags`, `Span` — the frozen token contract |
| `lexer/number.rs` | Numeric literal scanning (separators, radix prefixes, BigInt) |
| `lexer/string.rs` | String literal scanning + escape processing into cooked values |
| `lexer/template.rs` | Template raw/cooked scanning; head/middle/tail classification |
| `lexer/regexp.rs` | Regex literal body/flags scanning (class and escape states) |
| `lexer/keyword.rs` | Reserved-word table, strict-mode words, future reserved words |
| `lexer/unicode_tables.rs` | Generated ID_Start/ID_Continue tables (vendored data) |
| `interner.rs` | Optional identifier interning, shared with the parser |

Dependency rules: `gudea-javascript` depends on **nothing** in the workspace
(never `gudea-dom` — architecture rule 5 keeps the JS engine testable against
test262 without a DOM). The future `parser` module consumes `lexer`; the
tokenizer knows nothing about the parser except the *lexical goal* hint the
parser passes in.

## 4. Core data structures

```rust
pub struct Span { pub start: u32, pub end: u32 }   // byte offsets into source

bitflags-ish TokenFlags: PRECEDING_LINE_TERMINATOR, CONTAINS_ESCAPE (idents),
   OCTAL_ESCAPE (legacy, strict-mode error), MULTILINE_TEMPLATE, ...

pub enum TokenKind {
    Identifier(&str),          // slice into source; keyword resolution is a table lookup
    PrivateIdentifier(&str),
    Punctuator(Punct),         // e.g. Plus, Arrow, StrictEq, Ellipsis, QuestionDot, ...
    Numeric { raw: &str, value: NumValue },  // NumValue: f64 | BigInt digits
    StringLit { raw: &str, cooked: Box<str> },
    Template { raw: &str, cooked: Result<Box<str>, LexError>, pos: Head|Middle|Tail },
    RegularExpression { pattern: &str, flags: &str },
    Eof,
}

pub enum LexGoal { Div, RegExp, RegExpOrTemplate, TemplateTail }

pub struct Scanner<'a> { src: &'a str, cursor: usize, goal: LexGoal, ... }

pub struct LexError { pub kind: LexErrorKind, pub span: Span }
```

Tokens borrow the source (`&str` slices) — zero copy; cooked values are owned.
The parser interns identifiers when it needs identity comparison; the tokenizer
itself does not. `Template.cooked` is `Result` because escape errors in cooked
values are legal only where raw is still usable (template literals in tagged
position). Spans are `u32`; sources beyond 4 GiB are rejected up front with a
clear error rather than silently wrapping. Spec strings are UTF-16 code-unit
sequences and may contain lone surrogates via `\uD800`; representation of cooked
values is open question OQ-2 (§8).

## 5. Key algorithms

| Algorithm | Notes / complexity |
| --- | --- |
| Trivia skipping | Whitespace, line terminators (CR, LF, CRLF, LS U+2028, PS U+2029 normalized logically, not in the buffer), single-line/multi-line comments, `#!` hashbang at offset 0 only, SingleLineHTMLCloseComment (`-->`) trivia at line start. O(n) total. |
| Punctuator selection | Maximal munch over a fixed table (longest: `>>>=`, `...`, `??=`, `?.`); bounded 4-byte lookahead, no backtracking. O(k) per token, k ≤ 4. |
| Identifier scan | ID_Start, then ID_Continue ∪ {ZWNJ, ZWJ}; `\uXXXX`/`\u{...}` escapes decoded and validated against the same properties; an escaped code point that makes the text a reserved word (e.g. `\u0069f`) is an early error reported as `LexError`. O(m) per identifier. |
| Keyword resolution | Table lookup (binary search over sorted reserved words) after scanning; no escapes allowed in reserved words. O(log 32). |
| Numeric literal | Radix prefixes `0x/0o/0b`, legacy octal `0755` (flagged for strict mode), decimal with `.`/exponent, `_` separators with placement validation (`1__0`, `1_`, `1_.2` are errors), BigInt suffix `n` (disallowed on decimals with `.`/exponent). O(len). Contextual early errors like `3in` are resolved by the parser, not the scanner. |
| String literal | Escape machine (`\n`, `\xHH`, `\uHHHH`, `\u{...}`, line continuation, legacy octal escapes) writing cooked output into a scratch buffer while raw spans stay zero-copy. Unterminated string at line end is an error. O(len). |
| Template literal | Scan raw until `` ` `` or `${`; compute cooked in the same pass; emit Head/Middle/Tail. Goal switching: `${` → `Div`; the parser calls `next_token_in_goal(TemplateTail)` after a substitution expression's `}` so a block `}` and a template `}` never confuse each other. |
| Regex literal | Entered only when the parser's goal is `RegExp` (after operators, `(`, `return`, …) vs `Div` (after identifiers, literals, `)`). Body scan tracks escape and `[...]`-class state so `[/]/` and `a\/b` classify correctly; flags validated as IdentifierPart. Uncompiled here. |
| ASI metadata | Every token records whether any line terminator preceded it (`PRECEDING_LINE_TERMINATOR`); the parser uses this for `return`/`throw`/`break`/`continue`, postfix `++`/`--`, and ASI rule 1. |

Whole-source tokenization is O(n) with O(1) amortized lookahead and no
backtracking beyond the punctuator table.

## 6. Interfaces to neighboring subsystems

| Direction | Caller / callee | Contract |
| --- | --- | --- |
| Called by | `gudea-javascript::parser` (same crate, planned) | `Scanner::next_token(goal) -> Result<Token, LexError>`; pull model like `gudea-html::Tokenizer` |
| Called by | `gudea-webapi` (planned) | Supplies script source strings (from `<script>` text content and event-handler attributes); never touches the scanner directly — goes through the JS engine entry point |
| Called by | `gudea-devtools` / CLI (planned) | Token dumps and diagnostics; needs spans and error list |
| Calls | std only | No workspace crates; `gudea-html` extracts `<script>` text (its raw-text mode already exists) — the tokenizer must not depend on it |
| Forbidden | `gudea-dom`, `gudea-css`, `gudea-webapi` | Architecture rule 5; keeps test262 harness DOM-free |

## 7. Testing strategy

- **Unit tests** per token class, mirroring the HTML tokenizer's split
  (`tests/tokenizer.rs` style): every punctuator, keyword vs contextual
  keyword (`async`, `of`, `get`), numeric edge cases (`0x`, `1_`, `1n`,
  `1.2.3`, `08`, `0o8`), escape corners (`\u{110000}`, `\uD800`,
  `\u0069f`), unterminated string/template/regex, hashbang placement,
  goal-dependent `/` disambiguation, template tail re-entry.
- **Golden token dumps**: fixed inputs → expected `(kind, span, flags)`
  sequences; guards against accidental contract drift.
- **Property tests**: (a) spans are ordered, non-overlapping, and cover every
  non-trivia byte; concatenating raw slices plus trivia reconstructs the source
  exactly; (b) `next_token` never panics and always terminates on arbitrary
  UTF-8 input; (fuzzing with an arbitrary-bytes → lossy-UTF-8 adapter).
- **Spec conformance**: test262 syntax tests exercised at the parser level once
  the parser exists; until then a curated subset of early-error cases
  (escaped reserved words, invalid escapes, strict-mode octal) is asserted at
  the tokenizer level. Differential token dumps against a reference engine are
  a harness idea for later, not a present capability.
- **Strict vs sloppy**: every legacy-feature token carries flags so the same
  token stream serves both modes; tests cover both.

## 8. Risks and open questions

| ID | Item |
| --- | --- |
| R1 | Goal switching is the classic failure mode: misclassifying `/` (regex vs division) or a template `}` silently breaks valid programs. Mitigated by parser-driven goals (§5) and dedicated tests. |
| R2 | Unicode tables under the std-only rule (ADR 0004): ID_Start/ID_Continue tables must be vendored as generated data with a pinned Unicode version; table size vs build time is a trade-off. Identifier NFC normalization for identity comparison is deferred to the interner but must not diverge from the scanner's validity rules. |
| OQ-1 | Error recovery: strict `Result`-based lexing (chosen for v1) vs recover-and-continue mode for future editor/devtools support. |
| OQ-2 | Cooked string representation for lone surrogates (`\uD800`): WTF-8-style encoding vs UTF-16 code units (`Vec<u16>`); affects the future interpreter's string type, decided with it, not here. |
| R3 | Performance: zero-copy slices tie token lifetimes to the source buffer; interning moves cost to the parser. A `bench` mode (like `gudea-browser`'s `bench`) should measure before optimizing. |
| R4 | `u32` spans cap source at 4 GiB — acceptable for web scripts; must be a loud error, not silent wraparound. |

## 9. Milestones to a first working version

| Milestone | Deliverable | Exit criteria |
| --- | --- | --- |
| M1 | `token.rs` contract, `Scanner`, trivia, identifiers, keywords, punctuators | Unit tests green; golden dumps for trivia + ident/punct streams |
| M2 | Numbers, strings, escapes, legacy-octal flags | Numeric/string edge-case suite green |
| M3 | Templates (goal switching), regex literals, hashbang | `/` disambiguation and template tail tests green |
| M4 | Property tests + fuzz target + span invariant suite | No panics on fuzz corpus; round-trip reconstruction holds |
| M5 | Early-error taxonomy finalized; interner hooks; test262 harness scaffold (parser-dependent parts blocked on parser) | Documented token contract frozen like `gudea-html`'s `token.rs` |

Status: Planned
