# B39 — Renderer: Scrolling and Hit Testing

## 1. Purpose and scope

Covers the renderer-side machinery that (a) tracks scroll containers, applies
user and programmatic scroll input, and (b) performs hit testing — mapping a
client-space point to the topmost element, which underlies mouse/touch event
targeting, `elementFromPoint()`, and caret placement. In scope: the scroll
tree, offset state and clamping, overscroll chaining, smooth scrolling, the
hit-test item index, and coordinate transforms between client, layout, and
scroll-local space. Out of scope: scrollbar widgets (native UI), scroll-linked
animations (B38), display-list generation (B32), layer rasterization (B36/B37).

## 2. Current status

**Planned — none of this subsystem exists.** Verified in the workspace:
`crates/gudea-renderer/src` holds only `display_list.rs`, `builder.rs`,
`raster.rs`, `font.rs`, `image.rs`; `gudea-layout` documents that clip rects
are recorded but "scrolling is not implemented"; the only related code is
parsing of `overflow: visible|hidden|auto|scroll` (tested in `gudea-engine`)
and `OverflowMode` in `gudea-engine/src/style.rs`. No scroll state, hit-test
index, or scroll event dispatch exists anywhere.

## 3. Proposed crate/module layout

Per `documentation/architecture.md`, this lives in `gudea-renderer` (planned:
display lists, rasterization, compositing, GPU back ends). Renderer never
depends on `gudea-dom`; DOM identity crosses as an opaque `NodeId` minted by
`gudea-engine`.

| Module | Responsibility |
|---|---|
| `src/scroll.rs` | `ScrollTree`, offsets, clamping, overscroll chaining |
| `src/hit_test.rs` | Hit-test items, spatial index, point→item resolution |
| `src/input_scroll.rs` | Wheel/keyboard/touch → `ScrollDelta`, smooth-scroll animator |
| `src/coords.rs` | Client ↔ layout ↔ scroll-local conversions incl. transforms |

The scroll tree is built by the `gudea-engine` layout integration from the
fragment tree plus computed `overflow`, and consumed by the compositor (B35).

## 4. Core data structures (sketch)

```rust
pub struct NodeId(u32);               // opaque; matches gudea-engine's DOM id

pub struct ScrollTree {
    nodes: Vec<ScrollNode>,           // index 0 = root viewport
    order: Vec<ScrollNodeId>,         // tree order for chaining
}

pub struct ScrollNode {
    parent: Option<ScrollNodeId>,
    external_id: Option<NodeId>,
    clip_rect: Rect,                  // container viewport, in parent space
    content_size: Size,               // scrollable overflow box
    offset: Vector2,                  // current scroll offset (logical px)
    overscroll: OverscrollBehavior,   // auto | contain | none (CSS Overflow 3)
}

pub struct HitTestItem {
    rect: Rect,
    to_client: Transform2D,           // accumulated from ancestors
    node: NodeId,
    z_order: u32,
    flags: HitFlags,                  // POINTER_EVENTS_NONE, text-run, ...
}

pub struct HitTestResult {
    pub node: NodeId,
    pub local_point: Point,
    pub offset_in_text: Option<usize>,
}
```

`ScrollDelta { x: f32, y: f32, unit: Pixel | Line | Page, behavior: Auto | Smooth }`
models input; CSSOM View `scrollTo`/`scrollBy` options map onto it.

## 5. Key algorithms

- **Offset application and clamping.** Clamp `offset` to `[0, content −
  viewport]` per axis; unconsumed delta chains to the nearest scrollable
  ancestor unless `overscroll-behavior` is `contain`/`none` (CSS Overflow
  Module Level 3, W3C). O(d) per event, d = chain depth.
- **Hit testing.** Traverse items in reverse paint order; an item matches when
  the inverse-transformed point lies in its rect and inside all ancestor clips.
  Baseline linear scan O(n) per query; a grid/R-tree over pre-transformed
  bounds gives O(log n + k) expected. Ship the linear scan behind the index
  interface first so the index is drop-in.
- **Coordinate mapping.** Event targeting and `elementFromPoint` need client →
  visual viewport → layout → scroll-local conversions; each scroll ancestor
  adds a translation, each transform a matrix (CSS Transforms, W3C). All
  conversions live in `coords.rs` and are tested in isolation — this is the
  classic source of off-by-one-viewport bugs.
- **Smooth scrolling.** Per-frame critically damped animation toward the
  target offset, cancelled on new input; ticks come from the compositor frame
  callback (B35).
- **Caret hit testing.** `caretPositionFromPoint` (CSSOM View) snaps to the
  nearest grapheme boundary in a text run using inline fragment geometry from
  `gudea-layout` (B23).

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
|---|---|---|
| `gudea-engine` (layout integration) | in | builds `ScrollTree`, `HitTestItem[]` from fragment tree + computed `overflow`, `pointer-events`, `z-index` |
| `gudea-webapi` | caller | `scroll`/`scrollTo`/`scrollBy`, `scrollTop/Left`, `elementFromPoint`, `getBoundingClientRect`, `caretPositionFromPoint` (CSSOM View, W3C) |
| Input dispatch (`gudea-engine`) | caller | wheel/touch/key events (WHATWG UI Events, Pointer Events) → scroll deltas and hit-test targets |
| Compositor (B35) | both | per-frame offset reads for layer translation; frame ticks for smooth scroll |
| Clipping/layers (B36), raster (B34/B37) | consumer | offsets feed clip rects and tile invalidation |

## 7. Testing strategy

- **Unit tests** (`src/tests/`): clamping edges (content < viewport, zero
  sizes), chaining with `contain`/`none`, RTL/negative logical origins, nested
  scrollers, transform round-trips in `coords.rs`.
- **Property tests** — small deterministic generator loops (workspace is
  std-only per ADR 0004, no external property-test crate initially): offset
  stays legal after any delta sequence; hit test returns an item containing
  the point or none; map/unmap round-trips within epsilon.
- **Spec conformance**: table-driven tests encoding expectations from W3C
  suites — CSSOM View (`elementFromPoint`, scrolling APIs), CSS Overflow 3
  (overscroll), WHATWG UI Events (event target resolution) — ported as data
  tables before any WPT runner integration.

## 8. Risks and open questions

1. **Async vs. main-thread scrolling.** Compositor-thread offsets diverge from
   event-time hit testing; needs a "latest committed offset" snapshot rule.
2. **Transforms + nested clips** cause hard coordinate bugs; mitigated by
   centralizing conversions and property tests.
3. **Scroll anchoring** (CSS Overflow 4) deferred; content-shift UX gap.
4. **Negative `scrollLeft` origins** in RTL — API choice for `gudea-webapi`.
5. **Text-run granularity** for caret placement may need a side table from
   `gudea-layout` if the display list does not retain inline geometry.

## 9. Milestones to a first working version

1. **M1** — `ScrollTree`, clamping, offset persistence; unit-tested alone.
2. **M2** — wheel/keyboard scrolling via input dispatch; `scroll` events
   (CSSOM View); programmatic `scrollTo`/`scrollTop`.
3. **M3** — hit testing without transforms (linear scan); `elementFromPoint`
   and mouse targeting correct for nested clipped boxes.
4. **M4** — transforms and nested scroll-container mapping; property tests green.
5. **M5** — smooth scrolling on compositor ticks; overscroll chaining; first
   spec-conformance tables from CSSOM View / UI Events suites.

Status: Planned
