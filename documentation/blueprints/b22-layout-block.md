# B22 — Layout: Block Formatting and Margin Collapsing

Blueprint for normal-flow block layout and vertical margin collapsing in
`crates/gudea-layout`, on top of its existing box-tree substrate.

## 1. Purpose and scope

In scope: normal-flow block-level boxes in a block formatting context (BFC) —
stacking of block children, used width/height resolution, and collapsing of
adjoining vertical margins per CSS 2.2 (W3C Recommendation) §8.3.1: sibling,
parent/first-child and parent/last-child collapse-through, self-collapsing
boxes, negative margins, root bottom-margin rule. Out of scope: inline
formatting/line breaking; floats and clearance (reserved hook only); positioned
boxes; flex/grid/table layout; replaced-element sizing; writing modes beyond
horizontal-tb.

## 2. Current status

**Planned.** `documentation/status.md` lists "Block formatting" as Planned; no
block-formatting or margin code exists. Substrate in `crates/gudea-layout`:
`tree.rs` (`build_box_tree`, anonymous-block fixup), `model.rs` (`LayoutBox`,
`BoxKind`, `LayoutResult`), `geometry.rs` (`Rect`, `resolve_px`), `text.rs`
(`TextMeasurer`), `style_source.rs` (`StyleMap`). `crate::layout_document` is
named in `model.rs` docs but not defined in `lib.rs`. `gudea-engine::style`
supplies `ComputedStyle`, `SizeValue`, `EdgeSizes`, `EdgeF32`, `BoxSizing`.

## 3. Proposed crate/module layout

New code stays in `crates/gudea-layout`; no new crates; dependencies point
downward only (architecture.md §1.3): layout → `gudea-engine`, `gudea-dom`,
never reverse.

| Module | Contents | Status |
| --- | --- | --- |
| `block.rs` | BFC traversal; width (§10.3.3), height (§10.6.3) | Planned |
| `margin.rs` | `AdjoiningMargins`, `UsedMargins`, §8.3.1 collapse | Planned |
| `bfc.rs` | Per-BFC state: containing width, clearance stub | Planned |
| `lib.rs` | `layout_document(doc, style, measurer, viewport) -> LayoutResult` | Planned |

## 4. Core data structures

```rust
/// §8.3.1 set: collapsed = max(positives) + min(negatives).
struct AdjoiningMargins { max_positive: f32, min_negative: f32 }
struct UsedMargins { margin: EdgeF32, border: EdgeF32, padding: EdgeF32,
                     content_width: f32, content_height: f32, height_is_auto: bool }
struct BlockContext<'a> { containing_width: f32, height_is_definite: bool,
                          text: &'a dyn TextMeasurer, clearance: Option<f32> }
```

A `MarginCollapseState` threads through the recursion instead of living on
`LayoutBox`: a child takes the parent's pending top margin set on entry and
reports its bottom set on return; sets fold into two `f32`s, so per-box
allocation stays zero. This subsystem computes `LayoutResult::root_height`
("total height including root margins").

## 5. Key algorithms

1. **BFC block layout (recursive, one pass).** Per container: resolve
   horizontal sizes (§10.3.3; recompute `margin-right` when over-constrained in
   LTR), then place children top-to-bottom. **O(n)** boxes, O(1) per box.
2. **Margin collapsing (§8.3.1).** Margins are adjoining when no border,
   padding, clearance, or line box separates them; they collapse to the most
   positive plus the most negative member. An accumulator inside algorithm 1 —
   no second traversal; a self-collapsing box (empty content, `height: auto`,
   zero border/padding) forwards its collapsed margin upward. **O(n)** total.
3. **Height resolution (§10.6.3).** `height: auto` is the stack of children's
   collapsed margin boxes; `collapse_top`/`collapse_bottom` flags handle
   parent↔first/last-child collapse; `min-height`/`max-height` clamp afterwards.

Edge cases: negative margins in a set; BFC roots (`overflow: hidden`,
`inline-block`, floats) stop collapse-through at their boundary; the root's
bottom margin never collapses out of the root; percentage heights need
`height_is_definite`.

## 6. Interfaces

| Direction | Counterparty | Contract |
| --- | --- | --- |
| Called by | `gudea-engine`; later `gudea-renderer` | DOM + `StyleSource` + `TextMeasurer` + viewport `Rect` → `LayoutResult` |
| Calls | `gudea-engine::style` | Read-only `ComputedStyle`, `SizeValue`, `EdgeSizes`, `EdgeF32`, `BoxSizing` |
| Calls | `gudea-dom` | `NodeId` only; layout never mutates the DOM |
| Consumed by | `gudea-renderer` (future) | `LayoutResult` geometry → display list |

Internal helpers: `tree.rs`, `geometry.rs`, `text.rs`. No reverse
dependencies (architecture.md §1.3 rule 6).

## 7. Testing strategy

- **Unit tests** in `crates/gudea-layout`: every §8.3.1 case (siblings,
  parent/first-, parent/last-child, self-collapsing, empty blocks, negative
  margins, root bottom margin), §10.3.3 over-constraint, min/max clamping;
  deterministic via `FixedWidthMeasurer`.
- **Spec conformance:** W3C CSS 2.2 test suite and web-platform-tests
  `css/CSS2/margin-margin-collapse`, `css/CSS2/normal-flow`, run via
  `gudea-tests` when a harness exists. No pass rates claimed before tests run;
  results go to `documentation/status.md`.
- **Property tests** (crate per `dependencies.md`): determinism/idempotence;
  absent negative margins and floats, root height ≥ 0, siblings' border boxes
  never overlap, horizontal bounds stay inside the containing block.

## 8. Risks and open questions

| Risk / question | Notes |
| --- | --- |
| Clearance × collapse-through | Subtle (§8.3.1); deferred until floats; `margin.rs` reserves the slot |
| Self-collapsing × min/max-height | Fix the rule only after explicit spec tests |
| Anonymous-block fixup | Must match CSS 2.2 §9.2.1.1 or BFC boundaries break |
| `f32` drift | Sub-pixel accumulation in deep trees; revisit snapping at raster time |
| Writing modes | Block axis kept abstract; horizontal-tb first |

## 9. Milestones

1. **M1 — Width and stacking:** `layout_document`, §10.3.3, vertical stacking
   without collapsing; unit tests.
2. **M2 — Margin collapsing:** §8.3.1 accumulator; self-collapsing and
   negative-margin tests.
3. **M3 — Height rules:** §10.6.3 auto height, clamping, root bottom-margin rule.
4. **M4 — Conformance:** CSS 2.2/WPT harness in `gudea-tests`; record real
   measurements in `documentation/status.md`.
5. **M5 — Integration:** `gudea-engine` → `layout_document` hand-off; CLI smoke
   tests.

Status: Planned
