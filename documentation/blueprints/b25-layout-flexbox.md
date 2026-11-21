# B25 — Layout: Flexbox Algorithm

Flexbox formatting context for `gudea-layout`. Normative reference: **CSS
Flexible Box Layout Module Level 1** (W3C), plus **CSS Display L3**, **CSS Box
Alignment L3**, **CSS Box Sizing L3**.

## 1. Purpose and scope

Lay out flex items along one or two axes: flexible sizing
(`flex-grow`/`flex-shrink`/`flex-basis`), wrapping, `order`, alignment
(`justify-content`, `align-items`/`align-self`, `align-content`), `gap`,
`min-width: auto` clamping (§4.5). v1 excludes baseline alignment (needs font
metrics), fragmentation, logical property aliases.

## 2. Current status

**Planned.** Verified in the workspace: `gudea-layout` implements
block/inline/positioning contexts; `src/lib.rs` lists "flexbox layout" under
*Planned* and documents that `display: flex` **falls back to block layout**.
`gudea-engine/src/values.rs` maps it to `DisplayMode::Flex`, but no flex
properties exist anywhere (grep-verified). No algorithm code exists.

## 3. Proposed crate/module layout

Flexbox is a formatting context, not a subsystem: it stays in `gudea-layout`
(existing `→ gudea-engine` edge, ADR 0001). No new crate.

| Path | Contents |
| --- | --- |
| `src/flex/mod.rs` | Entry; dispatch from `block::layout_block` on `DisplayMode::Flex` |
| `src/flex/collect.rs` | Item collection, `order` sort, base/hypothetical main sizes |
| `src/flex/resolve.rs` | Line breaking; resolve-flexible-lengths loop |
| `src/flex/align.rs` | Main/cross alignment, auto margins, `align-content` |

Parsing lands in `gudea-engine/src/values.rs` (frozen-contract change) as
`FlexStyle` on `ComputedStyle`, read via `StyleSource`.

## 4. Core data structures

```rust
pub struct FlexStyle { direction: FlexDirection, wrap: FlexWrap,
    grow: f32, shrink: f32, basis: FlexBasis, // Auto | Content | Length
    justify_content: JustifyContent, align_items: AlignItems,
    align_self: Option<AlignItems>, align_content: AlignContent,
    order: i32, row_gap: SizeValue, column_gap: SizeValue } // gudea-engine
struct FlexItem<'a> { item_box: &'a mut LayoutBox, order: i32,
    flex_base_size: f32, hypothetical_main: f32, target_main: f32,
    frozen: bool, min_main: f32, max_main: f32 /* margins incl. auto */ }
struct FlexLine { items: Range<usize>, main_size: f32, cross_size: f32 }
```

Lines index items by range; the resolve loop avoids aliasing, so
`#![forbid(unsafe_code)]` holds.

## 5. Key algorithms

Per CSS Flexbox L1 §9:

1. **Collect (§9.1)** — blockify children; stable-sort by `(order, tree
   order)`; base size from `flex-basis` or shrink-to-fit. O(n log n).
2. **Line breaking (§9.3)** — pack by accumulated hypothetical main sizes;
   `nowrap` forces one line. O(n).
3. **Resolve flexible lengths (§9.7)** — freeze constraint-violating items,
   distribute free space by `flex-factor × base size`, repeat to convergence.
   Worst case O(n²)/line; ≤ 3 passes in practice.
4. **Cross sizes (§9.4)** — each item as an independent block formatting
   context at `target_main`; stretch auto cross sizes; pack lines per
   `align-content`.
5. **Alignment (§9.5–9.6)** — `justify-content`; `margin: auto` absorbs free
   space first; place via existing `place_at`/`translate`. Reverse variants
   negate packing direction only.

## 6. Interfaces to neighboring subsystems

| Direction | Interface |
| --- | --- |
| Called by | `block::layout_block` (dispatch on `DisplayMode::Flex`); `position::positioning_pass` treats the container as block-level; abs-positioned children excluded from item collection (§4) |
| Calls | `gudea_engine::style::{ComputedStyle, FlexStyle}` via `StyleSource`; `text::TextMeasurer` for sizing; `gudea_dom::NodeId` as provenance only |
| Consumed by | `gudea-renderer` reads `LayoutBox` geometry unchanged |

## 7. Testing strategy

- **Unit tests** (`src/tests/`): grow/shrink distributions, freezing rules,
  `order` stability, auto-margin centering, wrap boundaries, % basis.
- **Spec conformance**: fixtures from the **WPT `css/css-flexbox/`** suite
  (non-baseline subset first); no pass-rate claims before measurement.
- **Property tests**: random `(grow, shrink, basis, width)` — no NaN/negative
  rects, shrink sums fit, deterministic output.
- **Regression**: block-fallback snapshots change only where flex differs.

## 8. Risks and open questions

1. `FlexStyle` extends `gudea-engine`'s frozen values contract — needs
   cross-crate coordination and a contract note.
2. Intrinsic sizing (column/nested flex) uses the placeholder
   `FixedWidthMeasurer` — approximate until real font metrics land.
3. Baseline alignment (§8.5) is blocked on font metrics/`vertical-align`;
   v1 ships a labelled start-alignment fallback or omits it.
4. `wrap-reverse`/logical aliases deferred to writing modes; direction
   handling isolated in `flex/mod.rs` to limit rework.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `FlexStyle` parsing; row/nowrap flex with explicit basis: grow/shrink + `justify-content` |
| M2 | `flex-wrap: wrap`, `gap`, `align-items` stretch/start/end/center, auto margins |
| M3 | Column axis, `*-reverse`, `order`, `align-content`, `min-width: auto` clamping |
| M4 | Nested flex, flex as atomic inline; property tests green; WPT harness with recorded pass rate |

Status: Planned
