# B33 — Renderer: Text Rasterization

Blueprint for glyph rasterization inside `gudea-renderer`; see
[architecture.md](../architecture.md) for crate map and dependency rules.

## 1. Purpose and scope

Convert shaped glyph runs into pixel coverage masks for the display-list
rasterizer. In scope: font loading and `glyf` outline extraction (CFF later),
outline flattening, grayscale anti-aliased rasterization (deterministic
reference path), glyph caching, subpixel positioning, and advance measurement
backing `gudea-layout`'s `TextMeasurer`. Out of scope: shaping/kerning, font
selection/fallback, line breaking, GPU atlas.

## 2. Current status

**Planned.** Verified: `crates/gudea-renderer/src/lib.rs` is an 8-line stub;
no glyph, font, or rasterization types exist in `crates/` (grep: only CSS
`@font-face` parsing, font-property computation). `gudea-layout/src/text.rs`
has `TextMeasurer` + placeholder `FixedWidthMeasurer` (0.5 × font-size per
char). Nothing below is implemented.

## 3. Proposed crate/module layout

Inside `gudea-renderer`; → `gudea-layout`/`gudea-platform` matches ADR 0001.
OS font access stays behind `gudea-platform` traits.

```text
crates/gudea-renderer/src/text/
  mod.rs     — API: FontDb, GlyphRasterizer, RasterizedGlyph
  font.rs    — FontKey/FontInstanceKey, FontProvider
  sfnt.rs    — tables: head/hhea/hmtx/maxp/loca/glyf
  outline.rs — glyph path segments
  flatten.rs — Bézier flattening
  raster.rs  — scanline coverage (grayscale AA)
  cache.rs   — LRU glyph cache
  run.rs     — TextRun input contract
  color.rs   — COLR/CPAL, bitmap glyphs (later)
```

## 4. Core data structures (sketch)

```rust
struct FontKey(u32); struct FontInstanceKey { face: FontKey, px_size: f32 }
struct GlyphId(u16);                        // cmap result
struct GlyphKey { inst: FontInstanceKey, gid: GlyphId, off: (u8,u8), aa: AaMode }
enum AaMode { Grayscale, LcdRgba }
struct PositionedGlyph { gid: GlyphId, x: f32, y: f32, advance: f32 }
struct TextRun { glyphs: Vec<PositionedGlyph>, font: FontInstanceKey }
struct RasterizedGlyph { w: u32, h: u32, left: i32, top: i32,
                         advance: f32, coverage: Vec<u8> }  // 8-bit alpha
trait GlyphRasterizer { fn rasterize(&mut self, k: &GlyphKey)
    -> Result<&RasterizedGlyph, TextError>; }
```

Coverage: linear 8-bit alpha; y-down px, f32 baselines; subpixel offsets
bucketed at cache insertion.

## 5. Key algorithms

| Algorithm | Complexity / notes |
| --- | --- |
| sfnt fetch | O(1) via `loca`; composites recursive, depth-capped (malicious-font defense). |
| flatten | Adaptive De Casteljau, flatness ε ≈ 0.1 px; O(s)/curve, hard cap. |
| coverage | Signed-area accumulation per edge crossing (non-zero winding); O(E + A)/glyph; fixed-point for determinism. |
| cache | LRU on `GlyphKey`, O(1); x-offsets bucketed (1/4 px). |
| LCD (later) | 5-tap FIR, 3× oversampled, premultiplied-linear. |

Run cost O(G·(E+A)) for G glyphs; cache hits O(1).

## 6. Interfaces to neighboring subsystems

- **`gudea-layout`** — renderer implements `gudea_layout::text::TextMeasurer`
  (trait-object handoff keeps dependency direction): `measure(text, font_size)
  -> f32` from `hmtx` advances.
- **Display list** (internal caller) — `TextRun` items feed `GlyphRasterizer`;
  bitmaps composite as coverage masks.
- **`gudea-platform`** (renderer calls) — font enumeration and font bytes via
  `FontProvider`.
- **`gudea-engine`** (data in) — `ComputedStyle` font properties; matching
  yields `FontKey` lists.
- **Shaper (future)** (data in) — `PositionedGlyph` runs (UAX #29; OpenType,
  ISO/IEC 14496-22); not built here.

## 7. Testing strategy

- **Unit/property:** sfnt parsing on a vendored OFL test font; flattening
  deviation ≤ ε; coverage invariants (0..=255, empty = 0, tight bbox);
  composite depth cap; integer-translation equivariance; advance additivity
  `measure(a+b) == measure(a) + measure(b)`; LRU invariants.
- **Golden images:** checked-in bitmaps as regression baselines only; no
  accuracy claims versus other engines.
- **Conformance (later):** cmap/hmtx cases per the OpenType specification;
  WOFF 2.0 (W3C Recommendation); UAX #29; no percentages claimed. **Fuzzing
  (later):** sfnt parser — fonts are attacker-controlled.

## 8. Risks and open questions

1. Build vs. buy for shaping/font parsing (`dependencies.md`); gates full
   text, not this rasterizer.
2. std-only rule motivates the fixed-point, hinting-free first path.
3. TrueType hinting (bytecode interpreter) is a large security surface;
   unhinted-only planned.
4. Gamma correctness of coverage vs. LCD filtering needs an ADR.
5. Color/variable fonts (COLR/CPAL, `fvar`/`gvar`) deferred past grayscale.
6. Cache memory bounds/eviction tuning unresolved.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | sfnt tables + metrics for one test font; `FontDb`/`FontProvider`. |
| M2 | `glyf` outlines (simple + composite), flattening. |
| M3 | Grayscale rasterizer + `GlyphCache`; golden tests green. |
| M4 | `TextMeasurer` impl replacing `FixedWidthMeasurer` in layout tests. |
| M5 | End-to-end `TextRun` rasterization (software back end). |
| M6 | Subpixel positioning + LCD filtering; gamma ADR. |
| M7 | Shaping integration, fallback, color glyphs. |

Status: Planned
