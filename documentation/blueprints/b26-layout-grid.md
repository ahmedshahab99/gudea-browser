# B26 — Layout: CSS Grid Algorithm

Blueprint for the grid formatting context in `gudea-layout`. Governing spec:
**W3C CSS Grid Layout Module Level 2** (placement §8, track sizing §12), with
**CSS Sizing Module Level 3** terms and **CSS Box Alignment Module Level 3**;
conformance via W3C **web-platform-tests (WPT)** `css/css-grid`.

## 1. Purpose and scope

The grid container formatting context: template representation, item placement
(explicit and automatic), track sizing (`px`, `auto`, `minmax()`, `fr`), and
grid-area-to-box positioning. In scope: `grid-template-columns/rows` (tracks,
`<line-name>`, `repeat()` incl. `auto-fill`/`auto-fit`), `grid-template-areas`,
`grid-column/row` (indices, `span`, named lines), `grid-auto-flow`
(`row`/`column`/`dense`), `gap`, grid `justify-*`/`align-*`. Out of scope for v1
(never faked): subgrid (§8.1), fragmentation, masonry.

## 2. Current status

**Planned — nothing exists.** Verified: `crates/gudea-layout/src/lib.rs`
documents `display: flex`/`grid` falling back to block layout ("Planned —
unsupported"); the crate has only `block`, `inline`, `position`, `tree`.
`gudea-engine/src/values.rs` parses `display: grid` into `DisplayMode::Grid`,
but `ComputedStyle` has no `grid-*` properties and `gudea-css` stores grid
declarations without value semantics.

## 3. Proposed crate/module layout

Grid lives inside the existing `gudea-layout` crate (architecture.md §1.2
assigns grid to it); no new crate or crate edges.

| Module | Contents |
| --- | --- |
| `grid/mod.rs` | `layout_grid_container()`: placement → sizing → item layout → alignment |
| `grid/template.rs` | Track lists, line names, named areas |
| `grid/placement.rs` | Explicit resolution, auto-placement cursor (§8.5) |
| `grid/track_sizing.rs` | Track sizing (§12) |
| `gudea-engine/src/values.rs` | Computed-value types: `grid-template-*`, `grid-auto-*`, `grid-row/column`, `gap` |

Typed grid-value parsing goes in `gudea-engine` (as with `display`);
`gudea-css` stays value-agnostic.

## 4. Core data structures (sketch)

```rust
pub enum TrackSize { Fixed(f32), Auto, MinMax(Box<TrackSize>, Box<TrackSize>), Flex(f32) }
pub struct GridTemplate { columns: Vec<TrackSize>, rows: Vec<TrackSize>, areas: AreaMap }
pub enum Line { Auto, Num(i32), Span(u16), Named(String) }
pub struct GridItem { col: (Line, Line), row: (Line, Line), order: u32,
                      min_content: f32, max_content: f32, box_index: usize }
pub struct Track { base: f32, growth_limit: f32, flex: Option<f32> }
```

Named lines/areas expand to numeric placements at template resolution.

## 5. Key algorithms

1. **Placement (§8.5).** Resolve names to indices, blockify items, run the
   auto-placement cursor in order-modified document order — sparse (cursor
   never moves backward) or dense (cursor resets per item). O(I + E + I·R·C)
   worst case for the occupied-area scan.
2. **Track sizing (§12).** Init base/growth-limit; size non-spanning items to
   intrinsic contributions; distribute ≥ 2-track spans (§12.4–12.5) honouring
   `auto` floors; maximize tracks (§12.6); resolve `fr` (§12.7). O(T + I·S),
   S = max span; spanning loops must terminate (monotonically rising bases).
3. **fr resolution.** Definite free space: `max(fr_fraction·factor, base)`, one
   sort of `base/factor` ratios (O(T log T)). Indefinite free space: flexible
   tracks take their max-content contributions instead.
4. **Positions/alignment.** Sum tracks + gutters for the content box;
   `justify-content`/`align-content` distribute leftovers; `justify-self`/
   `align-self` place each item in its area (Box Alignment L3). Items lay out
   subtrees via recursive block/inline layout.

## 6. Interfaces to neighboring subsystems

| Direction | Interface |
| --- | --- |
| Called by | `layout_document`/`block` dispatcher on `DisplayMode::Grid` (ComputedStyle via `style_source::StyleSource`) |
| Calls | `text::TextMeasurer`, `geometry::Rect`, recursive block/inline layout, `position::positioning_pass` (out-of-flow static position = grid-area start, §9) |
| Out | Unchanged `LayoutBox` rects (absolute px); `gudea-renderer` needs no grid awareness |

Dependency-direction rules (architecture §1.3) hold unchanged.

## 7. Testing strategy

* **Unit tests** per phase: `repeat()`/name/area expansion; placement
  (definite, sparse, dense); sizing (fixed, `auto`, `minmax`, spanning, `fr`);
  gutters; alignment.
* **Spec conformance**: curated WPT `css/css-grid` cases; until reftests exist,
  assert box geometry against hand-read reference values (no invented data).
* **Property tests** (hand-rolled if `proptest` is unapproved in
  `dependencies.md`): placements in bounds; base ≤ growth limit; tracks +
  gutters equal resolved content-box size; dense placement idempotent.
* **Regression**: grid is a pure addition — block/inline/positioning tests stay
  green and `display: grid` leaves the block-fallback path.

## 8. Risks and open questions

* Spanning items with flexible tracks (§12.6/§12.7 loop ordering) are the
  hardest corner; wrong ordering gives plausible-but-wrong sizes — needs
  WPT-derived unit tests.
* Intrinsic contributions recurse into nested grids; cache per (item, available
  space) to avoid blow-up.
* `auto-fill`/`auto-fit` need available inline size for track count; the
  indefinite fallback (one track) needs defined behaviour and tests.
* `subgrid` is invalid per its grammar until implemented — never faked.
* Open: keep `gap` grid-local until flexbox lands (recommended). Open: WPT
  reftests depend on the renderer; geometry harness is the interim fallback.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | Typed `grid-*` values; `template.rs` with name/area expansion |
| M2 | Explicit + auto placement (sparse, dense), unit tests |
| M3 | Sizing for fixed/`auto`/`minmax` (no `fr`), gutters, basic alignment |
| M4 | Intrinsic sizing, spanning items, maximize-tracks |
| M5 | `fr` resolution, `auto-fill`/`auto-fit` |
| M6 | Item-subtree integration, out-of-flow static positions, WPT subset |

Status: Planned
