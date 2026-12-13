# B35 — Renderer: Compositor and Layers

Blueprint for the compositing stage of `gudea-renderer`: layer construction,
damage tracking, frame scheduling, presentation. Builds on the display-list
contract (b32); obeys [architecture.md](../architecture.md) §1.3 dependency rules.

## 1. Purpose and scope

The compositor owns the back half of the pipeline: it turns display lists
(b32) plus scroll/transform/opacity state into presented pixels, keeping
scrolling and transform/opacity animation off the layout path. In scope:
layer tree and promotion rules, paint-order flattening, damage tracking, tile
caches, vsync scheduling, scroll compositing, CPU/GPU back-end seam. Out of
scope: layout, cascade, display-list construction (b32), font shaping, image
decoding, and the GPU driver layer (`gudea-platform`).

## 2. Current status

Planned. Verified in the workspace: `crates/gudea-renderer` is a stub
(Cargo.toml + an 8-line doc-only `lib.rs`); grep for
`Compositor|LayerTree|CompositingLayer` across `crates/` finds nothing. Input
side partly real: `gudea-layout` emits `LayoutResult`
(`crates/gudea-layout/src/model.rs`), `gudea-engine` supplies
`ComputedStyle`/`Color`. Sections 4–9 are design only.

## 3. Proposed crate/module layout

Layout never depends on the renderer (rule 1); the compositor lives inside
`gudea-renderer`, consuming the std-only display-list contract crate of b32:

| Path | Contents | Depends on |
| --- | --- | --- |
| `gudea-renderer/src/compositor/mod.rs` | `Compositor`, `LayerTree`, frame loop | display-list, platform |
| `.../compositor/layer.rs` | `Layer`, `LayerId`, promotion/demotion | display-list |
| `.../compositor/damage.rs` | dirty-region merge, tile grid + LRU | std only |
| `.../compositor/schedule.rs` | vsync pacing, animation-frame hook | std only |
| `gudea-renderer/src/raster/`, `gpu/` | back ends drawing flattened layers | platform |

## 4. Core data structures (sketch)

```rust
pub struct LayerId(u32);
pub struct Layer {
    id: LayerId,
    transform: Transform2D,   // CSS Transforms L1 affine subset
    opacity: f32,             // premultiplied alpha (CSS Color 4)
    clip: Option<Rect>,
    items: Vec<DisplayItem>,  // owned slice of the display list
    scroll: ScrollState,      // offset + scrollable extent
    tiles: TileCache,
}
pub struct LayerTree { root: LayerId, layers: Vec<Layer> }
pub struct DamageRegion { rects: Vec<Rect> }  // merged axis-aligned rects
```

`Compositor` holds the tree, pending display list, damage, and frame clock.
Layers carry no DOM state; per architecture.md §5, cross-thread input arrives
as messages to the compositor thread.

## 5. Key algorithms

- **Layer construction:** one pass over the display list (O(k) items);
  promote a layer at grouping boundaries — opacity < 1, non-identity
  transform, `will-change`, scroll container — per CSS Compositing and
  Blending Level 1 and CSS Will Change (W3C). O(L) layers.
- **Flattening:** iterative paint-order walk emitting layer draws in CSS 2.1
  Appendix E order (same subset as b32), intersecting clip stacks; O(L + k).
- **Damage tracking:** union of dirty rects from mutation and animation
  ticks; pairwise merge O(d²) for small d, full-viewport fallback past a
  threshold. Invariant: merged region covers every changed pixel.
- **Tile rasterization:** fixed grid per layer; raster tiles intersecting
  damage ∩ viewport only, O(t_visible) per frame; LRU eviction under a byte
  budget.
- **Occlusion culling:** AABB tests via a spatial index; O(L log L) typical,
  O(L²) worst.
- **Frame scheduling:** vsync-paced loop running animation-frame callbacks
  per the WHATWG HTML "update the rendering" steps; composite only when
  damage is non-empty; scroll/input events coalesced between frames.

Scroll-only frames skip layout and display-list build: O(L + t_visible).
Transform/opacity animation re-composites from cached tiles without re-raster.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-layout` | via `gudea-engine` | `LayoutResult` geometry; never calls up |
| display-list contract (b32) | consumed | `DisplayList`, `DisplayItem`, `FontKey`/`ImageKey` |
| `gudea-engine` | calls in | invalidation events on style/DOM change |
| `gudea-webapi` | calls in | rAF scheduling, scroll state (WHATWG HTML) |
| `gudea-platform` | called out | surfaces, vsync/present, input, `NodeId` hit testing |
| `gudea-ui` / `gudea-browser` | callers | frame lifecycle, resize, visibility |
| GPU process (Phase 8) | IPC | std-only serialized flattened frames (b32) |

Hit testing walks the layer tree top-down, resolving targets per W3C Pointer
Events via b32's optional `node` field.

## 7. Testing strategy

- **Unit:** each grouping trigger promotes exactly one layer; flatten order
  matches the unflattened reference; damage merge preserves coverage.
- **Property:** random layer trees — flatten-then-composite equals a per-layer
  reference raster within tolerance; scrolling preserves relative layer
  geometry; post-mutation damage covers exactly the changed region's union.
- **Spec conformance:** grouping vs CSS Compositing and Blending Level 1; 2D
  transforms vs CSS Transforms Level 1; premultiplied blending vs CSS Color 4;
  scroll containers vs CSS Overflow 3.
- **Golden-image** CPU-vs-GPU tolerance tests once both back ends exist (b32
  milestones). No pass rates are claimed; none have been measured.

## 8. Risks and open questions

1. Layer explosion from `will-change`/transform promotion needs a cap and a
   demotion policy; unbounded tile caches risk memory blowup.
2. f32 snapping seams at tile/layer boundaries (b32 risk 2) must be decided
   once, centrally, before either back end codifies policy.
3. 3D transforms (`preserve-3d`, perspective) and blend modes are deferred;
   the layer model must not preclude them.
4. Vsync timing differs per OS; the frame clock needs a platform abstraction
   with a fixed-step fallback so tests are deterministic.
5. Partial-update invalidation is the classic stale-pixel source; damage tests
   must cover partial updates. Compositor-thread ownership vs. the GPU-process
   split (architecture.md §4–§5) is unresolved.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `Layer`/`LayerTree` model + promotion rules, unit and property tests |
| M2 | Flattening with clip/paint-order conformance tests (2D, no scroll) |
| M3 | Damage tracking + tile cache with byte-budget LRU |
| M4 | Scroll compositing + frame scheduler (vsync abstraction, rAF hook) |
| M5 | CPU back-end golden-image tests; IPC frame encoding for the GPU process |

Status: Planned
