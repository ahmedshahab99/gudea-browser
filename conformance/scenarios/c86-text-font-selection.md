# C86 — Text and font selection decisions

Scenario kind: text-font

Oracle: the real deterministic text metrics (`gudea_layout::FixedWidthMeasurer`),
the real computed text properties (`gudea_engine::StyleEngine`) and the real
font-selection helpers (`gudea_font`). Every row calls a real engine API; a
wrong expected value is a hard failure. System font availability is
machine-dependent, so machine-verified rows use only deterministic helpers:
generic-family preference lists and an empty font book's fallback decision.

Table notation:
* `text-measure`: `text;ratio;font_size` → `FixedWidthMeasurer::measure` in CSS px
  (`ratio=default` selects the documented 0.5 ratio).
* `computed-font`: `tag=<tag>;css=<css>;prop=<prop>` → computed
  `font-size`/`font-weight`/`line-height`. CSS has a single declaration.

| Section | Property |
|---|---|
| measurement | glyph count × ratio × font size is deterministic |
| computed-text | font-size/weight/line-height are computed, not guessed |

### measurement
Expected result table:
```text
# name :: mode :: input :: expected
ascii-run :: text-measure :: hello;default;16 :: 40
empty-run :: text-measure :: ;default;16 :: 0
unicode-scalars :: text-measure :: aé中;default;16 :: 24
custom-ratio :: text-measure :: abcd;0.25;20 :: 20
```
Oracle: `FixedWidthMeasurer` advances every Unicode scalar by
`ratio × font_size`, deterministically and without any real font rasterization.
Status: Design complete — machine verified against gudea-layout

### computed-text
Expected result table:
```text
# name :: mode :: input :: expected
default-size :: computed-font :: tag=p;css=;prop=font-size :: 16
em-size :: computed-font :: tag=p;css=p { font-size: 2em };prop=font-size :: 32
bold-weight :: computed-font :: tag=p;css=p { font-weight: 700 };prop=font-weight :: 700
line-height-number :: computed-font :: tag=p;css=p { line-height: 2 };prop=line-height :: 32
```
Oracle: the style engine computes font-size (including relative units),
font-weight (including the bolder/lighter table) and line-height with the
documented CSS subset.
Status: Design complete — machine verified against gudea-engine

### font-family-selection
Verification: machine
Oracle: `generic-family` calls `gudea_font::generic_preferences` and compares
the concrete family list; `empty-book-fallback` calls `FontBook::select` on an
empty book and must return `fallback` so the renderer uses its bitmap font.
Neither depends on which fonts happen to be installed.
Status: Verified

Expected result table:
```text
# name :: mode :: input :: expected
sans-preferences :: generic-family :: sans-serif :: Arial, Segoe UI, DejaVu Sans, Liberation Sans, Helvetica, Noto Sans, Calibri
mono-preferences :: generic-family :: monospace :: Consolas, Courier New, DejaVu Sans Mono, Liberation Mono, Menlo, Noto Sans Mono
unknown-generic :: generic-family :: fantasy :: none
empty-book :: empty-book-fallback :: Arial :: fallback
```
