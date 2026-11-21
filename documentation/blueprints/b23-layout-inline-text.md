# B23 — Layout: Inline Formatting and Text Runs

Blueprint for the inline formatting context (IFC) in `gudea-layout`: text
runs, whitespace processing, line breaking, per-line fragment placement.

## 1. Purpose and scope

Turn the inline-level children of a block container (text runs, inline boxes,
atomic `inline-block` boxes) into line boxes with positioned text fragments:
run building with whitespace processing (CSS Text Module Level 3), breakpoint
identification and greedy line breaking (Unicode UAX #14), per-line placement
with `line-height` (CSS Inline Layout Module Level 3) and `text-align`. Out of
scope for v1: bidi (UAX #9), vertical writing modes, justification, floats in
the IFC, `first-line`/`first-letter`, `text-overflow`, and font shaping (a
separate subsystem behind `TextMeasurer`).

## 2. Current status

**Status: Planned.** `documentation/status.md` lists "Inline formatting / text
line breaking" as *Planned*; no inline formatting algorithm exists in the
workspace. Verified scaffolding to honor:

- `TextMeasurer` + `FixedWidthMeasurer` placeholder — `crates/gudea-layout/src/text.rs`
- `TextFragment`/`LineFragment` output types — `src/model.rs`
- `BoxKind::{Inline, InlineBlock, Text}`, anonymous-block wrapping — `src/tree.rs`
- Call sites `crate::inline::layout_inline`, `crate::inline::preferred_widths` — `src/block.rs`
- Frozen style contract `gudea-engine::style::ComputedStyle`: `white_space`
  (`Normal | Pre | Nowrap` only), `line_height`, `text_align`, `font_size`

## 3. Proposed crate/module layout

No new crate: inline formatting lives inside `gudea-layout` (engine layer;
depends only on `gudea-dom`, `gudea-engine`, std, per
`documentation/architecture.md` §1.3):

```text
src/inline.rs           // IFC driver: layout_inline(), preferred_widths()
src/inline/text_run.rs  // run building + whitespace processing
src/inline/breaker.rs   // UAX #14 classification + greedy breaking
src/inline/line.rs      // line assembly, line-height, text-align
```

## 4. Core data structures

```rust
struct TextRun { text: String, node: NodeId, style: ComputedStyle, start_offset: usize }
struct BreakOpportunity { offset: usize, kind: BreakKind } // Mandatory|Allowed|NotAllowed
enum InlineItem { Run(TextRun), Atomic(LayoutBox), InlineBoxStart(BoxId), InlineBoxEnd(BoxId) }
```

Internal to `inline.rs`; public output stays `TextFragment`/`LineFragment`.
Whitespace collapsing spans run boundaries (collapse state carries across
items), so runs are processed in IFC document order, never in isolation.

## 5. Key algorithms

1. **Whitespace processing** (CSS Text 3): linear pass over inline items with
   carry state for collapsible whitespace. O(n).
2. **Breakpoint classification** (UAX #14): per-run scan yielding
   `BreakOpportunity` offsets; mandatory breaks at U+000A. v1 uses a subset
   pair table (space, hyphen, ideographic, U+00A0 non-breaking), isolated in
   `breaker.rs` so it can grow toward the full algorithm. O(n).
3. **Greedy line filling:** measure candidates via `TextMeasurer::measure`,
   break at the last fitting allowed opportunity; unbreakable overflow unless
   `overflow-wrap: break-word`. O(n) character work plus O(m) measurement
   calls, memoized per run substring.
4. **Line box construction** (css-inline-3): line height = max of item
   half-leading boxes; baseline placeholder `0.8 × line-height` until real
   font metrics land. O(k) per line.
5. **`preferred_widths`:** min-content = widest unbreakable piece;
   max-content = single-line width. O(n); feeds `block.rs` shrink-to-fit.

## 6. Interfaces to neighboring subsystems

| Direction | Interface |
| --- | --- |
| Called by `block.rs` | `layout_inline(&mut LayoutBox, avail_width, content_top, &dyn TextMeasurer) -> f32` (content height); `preferred_widths(...) -> (f32, f32)` — locked by existing call sites. |
| Calls `gudea-engine::style` | Reads `ComputedStyle` only; computes no styles. |
| Calls `gudea-dom` | `NodeId` for fragment provenance/hit testing. |
| Calls `TextMeasurer` | All widths; later backed by the font stack (`gudea-platform`), never by layout code. |
| Consumed by `gudea-renderer` (Planned) | Fragment geometry becomes display-list text draws. |

## 7. Testing strategy

- **Unit tests** with `FixedWidthMeasurer` (0.5 ratio, exact geometry):
  collapsing at run boundaries, `Pre` preservation, forced breaks, unbreakable
  overflow, `text-align` offsets, inline box fragmentation,
  `preferred_widths` monotonicity.
- **Property tests** (approved infrastructure only per
  `documentation/dependencies.md`): no line exceeds available width unless one
  unbreakable piece forces it; concatenated non-collapsible text unchanged and
  in order; fragment x-ranges disjoint within a line.
- **Conformance:** targeted CSS Text 3 cases, the web-platform-tests
  `css-text` corpus, UAX #14 `LineBreakTest` data; pass counts recorded before
  any conformance claim. UTF-8 edge cases: multi-byte scalars, combining marks
  (per-scalar measuring documented as a limitation), U+00A0, CRLF
  normalization (WHATWG Infra / HTML) as DOM input.

## 8. Risks and open questions

- **Placeholder metrics:** equal per-scalar widths shift every breakpoint when
  real fonts arrive; keep layout measurer-agnostic so only the `TextMeasurer`
  impl changes.
- **Bidi deferred:** v1 lays out logical order; UAX #9 later must reorder
  fragments without changing the `TextFragment` contract.
- **Partial UAX #14** may diverge from browsers on mixed-script text.
- **Inline box breaks:** decorations of inline boxes split across lines
  (css-inline-3) are subtle; v1 may place content only.
- **Hit testing:** `start_offset` must survive whitespace collapsing or
  selection mapping breaks.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `text_run.rs`: run building + whitespace processing (`Normal`/`Pre`/`Nowrap`), unit-tested. |
| M2 | `breaker.rs`: UAX #14 subset + greedy breaking with `FixedWidthMeasurer`. |
| M3 | `line.rs` + `layout_inline()`: line boxes, `line-height`, `text-align`; `block.rs` produces per-line output. |
| M4 | `preferred_widths()`; inline box content fragmentation. |
| M5 | Property tests + conformance runs; limitations (bidi, shaping, `pre-wrap`) recorded in `documentation/status.md`. |

Status: Planned
