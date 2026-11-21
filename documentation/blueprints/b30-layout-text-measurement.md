# B30 — Layout: Text Measurement and Shaping Interface

Blueprint for the measurement/shaping boundary of `gudea-layout`.

## 1. Purpose and scope

Define how layout obtains text metrics: the trait boundary between layout and
the font stack, the data crossing it (styled runs in, shaped glyph runs out),
run caching, and font matching/fallback. Includes measurement for line
building and preferred widths and the shaped-run contract `gudea-renderer`
paints. Excludes rasterization/hinting, bidi (UAX #9), and break selection
(UAX #14, [b24](b24-layout-line-breaking.md)).

## 2. Current status

Verified in the workspace: a measurement abstraction exists and is wired
through layout; the shaping interface does not.

| Piece | State |
|---|---|
| `TextMeasurer` trait (`measure(&str, font_size) -> f32`) in `crates/gudea-layout/src/text.rs` | **Implemented but not fully tested** |
| `FixedWidthMeasurer` placeholder (0.5 × size per scalar) | **Implemented but not fully tested** — ignores kerning, ligatures, shaping, hinting by design |
| Call sites in `inline.rs`, `block.rs`, `position.rs`, `layout_document` | **Implemented and tested** (against the placeholder) |
| Real metrics, font matching/fallback, GSUB/GPOS shaping, cluster mapping, run cache | **Planned** — nothing exists |

`documentation/dependencies.md` §3 defers the font stack (Option A:
`read-fonts`/`skrifa`/`rustybuzz`; Option B: self-written) to an ADR before
Phase 3 text work; this design keeps both open.

## 3. Proposed crate/module layout

All interface work stays in `crates/gudea-layout` (engine crate; dependency
direction per [architecture.md](../architecture.md) unchanged). `text` grows
into a directory:

```text
text/
  mod.rs      TextMeasurer (kept), blanket impl for every Shaper, re-exports
  run.rs      TextRun, RunStyle, itemization (UAX #24 scripts, UAX #29 clusters)
  shaping.rs  Shaper trait, ShapedRun, GlyphInstance
  font.rs     FontProvider, FontQuery, FontId (CSS Fonts 4 matching)
  metrics.rs  BaselineMetrics (ascent, descent, line_gap, x-/cap-height)
  cache.rs    ShapedRunCache (LRU)
  fallback.rs per-cluster .notdef fallback over the family list
```

The GSUB/GPOS engine lives behind `FontProvider`/`Shaper`, in a new
`gudea-font` crate or self-written modules per the pending ADR
(`gudea-platform` keeps OS font enumeration either way). Existing
`TextMeasurer` signatures stay valid.

## 4. Core data structures

```rust
pub struct TextRun<'a> {        // one styled, same-direction segment
    pub text: &'a str,          // UTF-8 slice of the text node
    pub style: RunStyle,        // font query + size + letter/word-spacing
    pub script: Script,         // UAX #24
    pub direction: Direction,   // logical; visual order until bidi lands
}
pub struct GlyphInstance {
    pub cluster: u32,           // byte offset of the source cluster
    pub glyph: GlyphId,
    pub x_advance: f32, pub y_advance: f32,
    pub x_offset: f32,  pub y_offset: f32,
}
pub struct ShapedRun {
    pub glyphs: Vec<GlyphInstance>,
    pub advances: Vec<f32>,     // prefix sums: O(1) substring widths
    pub metrics: BaselineMetrics,
}
pub trait Shaper {
    fn shape(&self, run: &TextRun) -> ShapedRun;  // deterministic, pure
    fn measure(&self, run: &TextRun) -> f32;
}
pub trait FontProvider {
    fn match_font(&self, q: &FontQuery) -> FontMatch;
    fn glyph_for(&self, font: FontId, c: char) -> Option<GlyphId>;
}
```

`TextMeasurer` is retained and blanket-implemented for every `Shaper`, so the
placeholder and real shapers are interchangeable at existing call sites.

## 5. Key algorithms

| Algorithm | Complexity / notes |
|---|---|
| Font matching (CSS Fonts Module Level 4) | O(f) over the family list, cached per `FontQuery` |
| Itemization (UAX #24 scripts, UAX #29 clusters, style changes) | O(n) one pass, O(1) extra memory |
| Shaping (OpenType GSUB/GPOS) | O(n) in practice (table-driven); cluster mapping survives ligatures/reordering |
| Substring width | prefix sums: O(1) per cluster-aligned query after O(n) shaping |
| Fallback | per `.notdef` cluster re-shaped against next family: O(n·k), k = fallback depth |
| Run cache | LRU keyed by (text, FontId, size, features, script, direction); O(1) |

Width-affecting CSS Text L3 properties (`letter-spacing`, `word-spacing`,
`text-transform`, `tab-size`) apply in `RunStyle` before shaping, keeping the
shaper font-pure.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
|---|---|---|
| `inline.rs`/`block.rs`/`position.rs` | calls us | `TextMeasurer` unchanged; later `Shaper` for cluster-accurate fragments (b23, b24) |
| `gudea-engine` | called by us | computed `font-*` properties → `FontQuery`/`RunStyle` |
| `gudea-platform` | called by us | OS font enumeration/loading (Planned) |
| `gudea-renderer` | consumes | `ShapedRun` glyph positions in the display list; no re-shaping |
| `gudea-webapi` | calls us | Canvas `measureText`/`TextMetrics` (WHATWG Canvas) from `ShapedRun` + `BaselineMetrics` |

## 7. Testing strategy

- **Unit tests**: cluster mapping through ligatures/combining marks; prefix
  sums vs naive sums; cache hit/miss/eviction; ASCII adapter equivalence;
  determinism (same input ⇒ identical output).
- **Spec conformance**: UAX #29 `GraphemeBreakTest.txt` and UAX #24
  `Scripts.txt` from the Unicode Character Database; WPT `css-fonts` matching
  tests; shaping fixtures against a reference shaper (e.g. HarfBuzz output)
  for Latin, Arabic, Devanagari, CJK. No percentages claimed before suites run.
- **Property tests**: width additive across same-style runs; substring width ≤
  whole; cache on/off yields identical geometry; call-order independence.
- **Golden fixtures**: pinned test fonts so geometry tests stop relying on the
  placeholder's fictional metrics.

## 8. Risks and open questions

- **Shaper decision pending** (Option A vs B); a self-written GSUB/GPOS shaper
  for complex scripts is a multi-year effort (feasibility-report.md). Traits
  must leak no implementation types; ADR 0004 (std-only first-party) must be
  reconciled with any infrastructure choice.
- **Double shaping**: b24 measures candidate lines; without the run cache this
  reshapes repeatedly. Cache-key completeness (e.g. `font-variant` inputs) is
  the main correctness hazard.
- **f32 determinism**: cross-platform float variance may break golden
  fixtures; a fixed rounding policy at the trait boundary is open.
- **Bidi (UAX #9)**: runs stay logical order until reordering lands; visual
  x-positions may need a second pass.
- **Variable/color fonts**: out of scope initially; `FontId`/`GlyphId` stay
  opaque so they can be added without breaking callers.

## 9. Milestones

1. **M1 — Interface**: `text/` split; `Shaper`/`FontProvider` traits; blanket
   `TextMeasurer` adapter; prefix-sum advances; placeholder remains sole impl.
2. **M2 — Real metrics**: platform font loading; ascent/descent/line-gap
   replace placeholder heights; CSS Fonts 4 matching.
3. **M3 — Shaping**: GSUB/GPOS for Latin (kerning, ligatures) via the
   ADR-selected engine; cluster-accurate `TextFragment` offsets.
4. **M4 — Cache and fallback**: `ShapedRunCache`, per-cluster fallback; line
   measurement shared with b24.
5. **M5 — Complex scripts**: Arabic joining, Indic reordering, CJK metrics;
   §7 suites in CI; gaps recorded in `documentation/status.md`.

Status: Design complete
