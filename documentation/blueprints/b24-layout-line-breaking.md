# B24 — Layout: Line Breaking and Word Wrap

Blueprint for inline fragmentation in `gudea-layout`.

## 1. Purpose and scope

Define how inline content (text runs, inline boxes, atomic inlines) fragments into
line boxes in a block container: break-opportunity detection (UAX #14), greedy and
optimal line assembly, wrapping under `white-space`, `overflow-wrap`/`word-break`,
`hyphens`, `text-wrap`, plus min/max-content widths from the same break
opportunities. Out of scope: font shaping/fallback, bidi (UAX #9), vertical modes.

## 2. Current status

A simplified version exists in `crates/gudea-layout/src/inline.rs`: greedy
assembly wrapping only at collapsed whitespace and around atomic inlines, with
`white-space: normal/nowrap/pre`, `text-align: left/center/right`, and
line-height-driven `LineFragment`s; `preferred_widths` computes shrink-to-fit
widths from the same rules. Documented gaps: no UAX #14 breaking (nothing breaks
at script boundaries), no `vertical-align` (items top-aligned), no per-line inline
border boxes. This blueprint supersedes the whitespace-only break policy; the
flatten → break → finalize pipeline shape is kept.

## 3. Proposed crate/module layout

All work stays in `crates/gudea-layout` per `documentation/architecture.md`
(engine crate consuming DOM snapshots and computed styles). New modules beside
`inline.rs`: `inline::breaking` (UAX #14 classes, pair table, `BreakIterator`),
`inline::line_breaker` (greedy + optimal assembly), `inline::hyphenation`
(trait-based dictionaries), `inline::measure` (min/max-content widths).
`inline.rs` keeps flattening and finalization. Dependency direction unchanged:
`gudea-layout` → `gudea-css`/`gudea-dom`; measurement stays behind the measurer
abstraction so a future shaping crate plugs in without touching breaking.

## 4. Core data structures

```rust
pub enum BreakClass { /* AL, BA, BB, CL, HY, ID, IN, NU, SP, ZW, ... */ }

pub struct BreakOpportunity {
    pub offset: usize,     // UTF-8 byte index into the run
    pub mandatory: bool,   // hard break (LF)
    pub class_before: BreakClass,
    pub class_after: BreakClass,
}

pub struct BreakIterator<'a> { /* text, class cache, cursor */ }
// Iterator<Item = BreakOpportunity>; O(n) to walk a run.

pub enum WrapPolicy { Normal, Nowrap, Pre, PreWrap, PreLine,
                      OverflowWrapAnywhere, WordBreakBreakAll }

pub struct LineBreaker {
    pub policy: WrapPolicy,
    pub width: f32,
    pub hyphenator: Option<Box<dyn Hyphenator>>,
    pub optimize: bool,    // text-wrap: balance/pretty (Planned)
}
```

Existing `LineBuild`/`TextFragment`/`LineFragment` types in `model.rs` remain the
output shape; breaking only changes where pieces are cut.

## 5. Key algorithms

1. **UAX #14 classification + pair resolution**: classify characters, resolve
   breaks with the standard pair table and LB rules (LB1–LB31). One pass, O(n)
   time, O(1) extra memory; classes cached per text node.
2. **Greedy assembly** (default, `text-wrap: wrap`): walk opportunities,
   accumulate widths, break at the last fitting opportunity; O(n) total. Overlong
   words overflow unless `overflow-wrap: break-word` allows a last-resort break.
3. **Optimal breaking** (Knuth–Plass-style DP for `text-wrap: pretty` and
   `text-align: justify`): minimize squared slack, O(n·b) with b candidates per
   line window. Milestone 3.
4. **Min/max-content width**: max-content = unbroken run width minus dropped edge
   spaces; min-content = widest unbreakable piece (hyphenatable fragment with
   `hyphens: auto`). Same iterator, so measurement and layout cannot disagree.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
|---|---|---|
| `block.rs` | calls in | `layout_inline(container, content_width, ...)` stays stable |
| `position.rs` | calls in | shrink-to-fit via `preferred_widths` |
| Style (`style_source.rs`, `gudea-css`) | called by us | `white-space`, `overflow-wrap`, `word-break`, `hyphens`, `text-align`, `text-wrap`, `tab-size` |
| Text measurement | called by us | measurer trait: shaped-substring advance; later a shaping crate |
| `gudea-renderer` | consumes | `LineFragment`/`TextFragment` output unchanged |
| DOM snapshot | called by us | UTF-8 text (decoded per RFC 3629 upstream) |

## 7. Testing strategy

- **Unit tests**: pair-table corners (SP, ZW, numeric clusters, HY before
  digits), mandatory breaks, edge-space dropping, `pre`/`pre-wrap`,
  `overflow-wrap: anywhere` vs. min-content.
- **Spec conformance**: generated test over UAX #14 `LineBreakTest.txt` from the
  Unicode Character Database; WPT `css-text` line-breaking/white-space suites once
  the harness supports them; CSS Text Module Level 3/4 `text-wrap` behavior.
- **Property tests**: fragments reproduce input modulo dropped spaces; line width
  ≤ available width unless one unbreakable piece overflows; greedy never leaves an
  unused fitting break on the previous line; min-content ≤ max-content.
- **Golden fixtures** in `gudea-tests`: multi-line HTML with expected line counts
  and fragment offsets.

## 8. Risks and open questions

- **Shaping**: breaks fall on grapheme-cluster boundaries (UAX #29); measuring
  candidate lines risks double shaping — needs shaped-run caching.
- **Bidi (UAX #9)**: breaking is logical-order only until bidi lands; open
  question whether to break on visual runs or logical text afterwards.
- **Hyphenation**: dictionary format, licensing, memory — behind a trait so
  `hyphens: auto` is a no-op initially.
- **Performance**: no numbers until baselines exist; hot path is `layout_inline`
  per reflow.
- **`text-wrap: balance/pretty`**: CSS Text 4 heuristics are loose; ship the DP
  core first.

## 9. Milestones

1. **M1 — UAX #14 core**: `inline::breaking` (pair table + iterator), unit and
   `LineBreakTest.txt` conformance; wire into greedy assembly; in-word breaks only
   via `overflow-wrap: break-word`.
2. **M2 — wrap properties**: `overflow-wrap`, `word-break: break-all`,
   `pre-wrap`/`pre-line`, `tab-size`; min/max-content from the shared iterator;
   property tests green.
3. **M3 — optimal pass**: DP breaking for `text-align: justify` and
   `text-wrap: pretty/balance`; golden fixtures.
4. **M4 — hyphenation**: `hyphens: auto` with an optional bundled dictionary.

Status: Design complete
