# B19 — JavaScript Engine: Strings, UTF-16 and Unicode Semantics

Anchors: ECMA-262 (String type, `String.prototype`), UAX #15 (normalization),
UAX #44 (UCD), RFC 3629 (UTF-8), RFC 2781 (UTF-16), Web IDL (DOMString/
USVString), WHATWG Encoding.

## 1. Purpose and scope

ECMAScript strings are UTF-16 code-unit sequences; lone surrogates are legal
(ECMA-262). Lengths, indices, and search are code-unit-based; case conversion
and normalization act on code points. Scope: the `gudea-javascript` string
core — dual Latin-1/UTF-16 repr, rope concat, unit/code-point access, search,
case mapping + `Canonicalize`, normalization, UTF-8/UTF-16 codecs, identifier
atoms. Out of scope: String/RegExp builtins (consumers of this core), ECMA-402
locale-sensitive operations, DOM strings beyond Web IDL conversions.

## 2. Current status

**Planned.** Verified: no `gudea-javascript` crate; grep of `crates/` for
`utf16`, `JsString`, `javascript` finds no string/JS code. Present:
`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`, `gudea-tests`,
`gudea-engine`, `gudea-layout`, `gudea-network`
([architecture.md](../architecture.md)). Nothing here is implemented.

## 3. Proposed crate/module layout

Per [architecture.md](../architecture.md) §1.3 rule 5 the JS engine must not
depend on the DOM; this module is std-only (rule 7) and uses no workspace
crate. Internals and `gudea-webapi` call into `::string`; never the reverse.

```text
crates/gudea-javascript/src/string/
  mod.rs    — JsString, JsChar, iterators
  repr.rs   — Latin1/Utf16/Rope forms, flattening
  utf16.rs  — surrogate pairing, WTF-8/WTF-16 codecs
  case.rs   — case mapping, Canonicalize
  norm.rs   — NFD/NFC/NFKD/NFKC (UAX #15)
  atoms.rs  — interned identifiers / keys
  tables/   — generated UCD data; committed
```

## 4. Core data structures

```rust
pub type JsChar = u16;            // one UTF-16 code unit
enum Repr { Latin1(Box<[u8]>), Utf16(Box<[JsChar]>),  // surrogates kept
            Rope { lhs: Arc<Repr>, rhs: Arc<Repr>, units: usize, depth: u8 } }
pub struct JsString { repr: Repr }
pub struct Atom(u32);             // intern-table index
```

Latin-1 halves memory for ASCII text. `Rope` keeps `+` O(1); a depth cap
flattens. Lone surrogates survive verbatim; codecs emit WTF-8 and substitute
U+FFFD only where mandated (USVString).

## 5. Key algorithms

| Operation | Approach | Complexity |
| --- | --- | --- |
| length / unit index | flat slice; rope descent + flatten | O(1) / O(depth) |
| concat | rope node, depth cap | O(1) amortized |
| code-point iteration | surrogate pairing | O(n) |
| toLowerCase/toUpperCase | full case mapping; length may change (ECMA-262) | O(n) |
| Canonicalize | simple uppercase of one unit | O(1)/unit |
| normalization | decompose, order, compose (UAX #15) | O(n) typical |
| indexOf | two-way / Horspool on flat form | sublinear |
| UTF-8 codec | RFC 3629; WTF-8 keeps lone surrogates | O(n) |

Case/normalization data come from the pinned UCD version in `tables/`; the pin
is bumped deliberately.

## 6. Interfaces to neighboring subsystems

- **Calls:** std only; embedded UCD tables.
- **`gudea-javascript`:** lexer/parser (literals, escapes), interpreter
  (property keys, `+`, templates), String/RegExp builtins.
- **`gudea-webapi` (planned):** Web IDL — DOMString identity on WTF-16; USVString
  maps lone surrogates to U+FFFD; ByteString via WHATWG Encoding;
  TextEncoder/TextDecoder wrap codecs.
- **Boundary:** `gudea-dom`/`gudea-layout`/`gudea-css` never see `JsString`;
  `gudea-engine` converts to `str` (architecture.md §1.3).

## 7. Testing strategy

- **Unit:** Latin-1→UTF-16 upgrade preserves units; rope flatten preserves
  order/length; lone-surrogate edge cases.
- **Conformance:** test262 (the ECMAScript conformance suite) string sections as
  acceptance bar — no pass rate claimed before measurement; UCD
  NormalizationTest.txt, CaseFolding.txt, SpecialCasing.txt data-driven.
- **Properties:** `len(a+b)=len(a)+len(b)`; encode/decode round-trip; NFC
  idempotent; Canonicalize agrees with case-insensitive compare (framework per
  [dependencies.md](../dependencies.md)).
- **Fuzzing:** codec inputs; no panics; U+FFFD only where mandated.

## 8. Risks and open questions

1. **Rope vs. flat:** harder O(1) indexing and GC tracing; flatten past a depth
   cap and measure.
2. **UCD pin:** initial Unicode version and upgrade cadence.
3. **Length-changing case maps** (ß → SS); simple mapping suffices only for
   Canonicalize.
4. **Atom table:** per-realm vs. process-wide (architecture.md §5).
5. **ECMA-402** (Turkish dotted I) deferred to an Intl blueprint.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | Flat `JsString` (Latin-1 + UTF-16), indexing, iteration, slice |
| M2 | Rope concat + flatten threshold; benchmarks |
| M3 | Case mapping + Canonicalize over pinned UCD |
| M4 | NFD/NFC/NFKD/NFKC passing NormalizationTest.txt |
| M5 | UTF-8/WTF-8 codecs + Web IDL entry points |
| M6 | Atom interning in lexer; test262 baseline recorded |

Status: Planned
