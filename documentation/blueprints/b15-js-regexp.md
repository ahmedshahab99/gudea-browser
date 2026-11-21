# B15 — JS Engine: Regular Expression Engine

Blueprint for the pattern compiler and matcher behind `RegExp` in
`gudea-javascript`. Spec anchors: ECMA-262 §22.2 (22.2.1 Pattern Syntax,
22.2.2 Pattern Semantics, 22.2.3–22.2.6), Annex B.1.4 (*Regular Expressions*),
UTS #18 (Unicode Regular Expressions), UCD (UAX #44). Related:
[architecture.md](../architecture.md), [b01-js-tokenizer.md](b01-js-tokenizer.md),
[b03-js-ast.md](b03-js-ast.md), [b05-js-interpreter.md](b05-js-interpreter.md),
[b07-js-objects-prototypes.md](b07-js-objects-prototypes.md),
[b13-js-builtins-core.md](b13-js-builtins-core.md).

## 1. Purpose and scope

Compile pattern/flag text into an internal program and match JS strings
(UTF-16 code units, §6.1.4), reproducing the §22.2.2 continuation matcher's
leftmost-first capture semantics exactly. In scope: capturing and named groups
(`(?<name>…)`), greedy/lazy quantifiers, alternation, classes incl.
`\d \w \s`, `\p{…}` property escapes, anchors `^ $ \b \B`, dotAll, lookaround
incl. lookbehind, backreferences (`\1`, `\k<name>`), and `v`-flag Unicode-set
classes (`\q{…}`, `--`, `&&`); flags `g i m s u y d v`. Out of scope: the
`%RegExp%` object surface shape (b07 exotic object, b13 conventions) and the
`String.prototype` regexp methods — those call the driver API defined here.

## 2. Current status

**Planned.** Verified in the workspace: `crates/` contains no
`gudea-javascript`, and grep of `crates/**/*.rs` for regexp/regex code matches
nothing. b01/b03 define only the raw `Token::RegExp { pattern, flags }` and
`/`-vs-division goal-symbol handling. Nothing described here exists; no
conformance results are claimed.

## 3. Proposed crate/module layout

Std-only modules inside the single `gudea-javascript` crate (engine layer;
ADR 0001 rule 5 — no DOM or workspace-internal dependencies), as a sibling of
`builtin/`:

```text
crates/gudea-javascript/src/regexp/
  mod.rs       driver: parse_pattern, CompiledRegExp, exec hooks
  parser.rs    grammar (§22.2.1 + Annex B.1.4) -> Ast; SyntaxError mapping
  ast.rs       Node enum; group table (index, name, span)
  class.rs     CharClass: sorted ranges, unicode properties, v-flag set algebra
  compile.rs   Ast -> Program bytecode; static analysis (fixed_prefix, backref_free)
  vm.rs        backtracking matcher, memo table, deadline hook
  exec.rs      RegExpBuiltinExec driver: sticky/global loop, captures, indices
  unicode.rs   vendored UCD tables (simple case folding, property lookup)
  builtin/regexp.rs  %RegExp% constructor + prototype methods (thin, per b13 layout)
```

## 4. Core data structures

```rust
pub struct Flags { global: bool, ignore_case: bool, multiline: bool,
    dot_all: bool, unicode: bool, sticky: bool, has_indices: bool,
    unicode_sets: bool }
pub enum Node {
    Empty, Char(char), Class(CharClass), Dot,
    Quant { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
    Group { index: Option<u32>, name: Option<Atom>, node: Box<Node> },
    Look { behind: bool, negate: bool, node: Box<Node> },
    BackRef(u32), Anchor(AnchorKind),   // Start | End | WordBoundary | NotWordBoundary
}
pub struct Program { insts: Vec<Inst>, group_count: u32, names: Vec<(Atom, u32)> }
enum Inst { Char(CharOperand), Class(u16), Split(u32, u32), Save(u32),
            Assert(AssertKind), BackRef(u32), Match }
pub struct CompiledRegExp { source: Atom, flags: Flags, program: Program,
    backref_free: bool, fixed_prefix: Option<Vec<u16>> }
```

Input is `&[u16]`; with `u`/`v` the matcher consumes code points (paired
surrogates), else code units. `MatchState` holds `Vec<Option<u32>>` capture
slots (uninitialized groups yield `undefined` in results) plus optional index
pairs for the `d` flag. The instance object (b07) carries `[[OriginalSource]]`,
`[[OriginalFlags]]`, `[[RegExpMatcher]]` and the observable `lastIndex` own
property.

## 5. Key algorithms

| Algorithm | Notes | Complexity |
| --- | --- | --- |
| Pattern parse (§22.2.1) | single scan; Annex B relaxations applied explicitly | O(p) |
| Compile to `Program` | one AST pass; `Save` slots numbered per §22.2.2 | O(p) |
| Backtracking match | spec-faithful first-match captures, greedy/lazy ordering | exponential worst case (e.g. `(a+)+b`) |
| Memoized backtracking | visited `(pc, pos)` pairs; sound only when `backref_free` | O(n·m) time/space |
| Linear tier (optional) | Pike-style thread list for backref-free, lookaround-free patterns | O(n·m) time, O(m) space |
| Fixed-prefix skip | `fixed_prefix` located by memchr-style scan before matching | O(n), sublinear skips |
| Class test | ASCII bitmask fast path; binary search over ranges; table lookup for `\p{…}` | O(1) / O(log r) |
| Case folding | simple folding (UCD CaseFolding C+S); `Canonicalize` under `u`/`v` | O(1) per unit |
| Sticky/global loop | `RegExpBuiltinExec` restarts at `lastIndex`; `AdvanceStringIndex` pairs surrogates under `u` | O(n) per pass |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| tokenizer (b01) | caller | hands raw pattern + flags text after literal-vs-division disambiguation |
| parser/early errors (b02/b03) | caller | literal patterns validated via `parse_pattern` at script parse time — invalid literal is an early `SyntaxError` |
| builtin layer (b13) | called | `builtin/regexp.rs` installs `%RegExp%` and prototype methods under b13's `BuiltinFn`/intrinsic conventions (b13 excludes `RegExp` deliberately) |
| String builtins | calls here | `match/replace/split/search/matchAll` use the `RegExpExec` abstraction (honors user-land `exec` overrides); `GetSubstitution` for `$&`, `` $` ``, `$'`, `$n`, `$<name>` |
| vm (b05) | caller | literals materialize as `Constant::RegExp`/`NewRegExp`; matcher loop polls a deadline hook |
| object model (b07) + gc (b09) | called | RegExp exotic object, `Gc<JsObject>` results, `lastIndex` via ordinary property ops |
| `value/convert` (b13 §4) | called | `ToString`/`ToLength` on `lastIndex` and arguments |

Graph stays acyclic: `gudea-webapi` → `gudea-javascript` → std only; the
matcher is pure over JS strings and never sees DOM or network types.

## 7. Testing strategy

- **Unit tests:** parser accept/reject matrix per §22.2.1 (early errors:
  duplicate group names, quantifier-of-nothing); Annex B cases tracked
  separately; capture numbering; per-flag `exec` effects; `d`-flag indices
  incl. nested and unmatched groups.
- **Spec conformance:** test262 (official ECMA-262 suite) sections
  `language/literals/regexp`, `built-ins/RegExp`, and RegExp-driven
  `built-ins/String/prototype/*`, run via `gudea-tests`; raw pass/fail counts
  only — never a compatibility percentage.
- **Property tests:** backref-free patterns cross-checked against a brute-force
  reference matcher on random inputs, captures included; invariants like
  `result.length == group_count + 1` and monotonic `lastIndex` under `g`.
- **Fuzzing:** grammar-driven random patterns plus pathological inputs
  (`(a+)+b`, nested quantifiers); criteria: no panic, bounded allocation,
  termination; a hang is filed as a ReDoS defect, not a spec exemption.

## 8. Risks and open questions

1. **ReDoS vs. spec fidelity.** Untrusted page patterns can hang a renderer.
   Memoization bounds the runtime only for backref-free patterns — with
   backreferences the `(pc, pos)` memo key is unsound (continuations depend on
   captured text), so those remain exponential. Open question: memoization
   only, or a page-configurable step budget (which truncates results and
   deviates from spec — needs an explicit policy/ADR).
2. **Leftmost-first captures** must match §22.2.2 exactly; a Pike tier must
   preserve first-match capture choice via thread ordering, not POSIX
   leftmost-longest. Gate it on property tests.
3. **UTF-16 duality:** without `u`/`v`, `.` and classes see code units and lone
   surrogates are ordinary input; with `u`/`v`, atoms consume code points. Two
   match modes is a correctness trap.
4. **Annex B.1.4 web-compat:** real pages rely on its grammar relaxations
   (`]`, `{` as literals, class escapes outside classes). Scope it in M1
   explicitly rather than silently skipping it.
5. **Unicode tables** must be generated offline from the UCD and vendored
   (std-only, never fetched at runtime); where the generator lives (outside
   `crates/`? dev-only crate?) needs a workspace decision.
6. **`v`-flag set algebra** (`\q{…}` strings, `--`, `&&`) changes the class
   representation; design `CharClass` for it in M1 even though matching is M6.
7. **Subclassing/overrides:** `RegExp` subclasses (b08) and user-land `exec`
   overrides must be honored through `RegExpExec`; `@@matchAll` clones via the
   species constructor. Coordinate with the String builtin owner.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | Pattern parser + AST + `CharClass`, Annex B subset, early-error mapping | Planned |
| M2 | Bytecode + backtracking VM: captures, greedy/lazy, anchors (no backrefs) | Planned |
| M3 | Flags `g i m s u y d`, `lastIndex` semantics, `exec`/`test`/`toString`, `[[RegExpMatcher]]` wiring | Planned |
| M4 | Backreferences, lookaround, named groups, `d`-flag indices, `$`-substitutions | Planned |
| M5 | Memoization for backref-free patterns; fixed-prefix/class fast paths; deadline hook | Planned |
| M6 | `\p{…}` property escapes + `v`-flag sets + vendored UCD tables | Planned |
| M7 | String-method integration (`match/replace/split/search/matchAll`) + test262 raw-count gate in `gudea-tests` | Planned |

---

Status: Planned
