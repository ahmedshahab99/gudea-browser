# B32 — Renderer: Display List Design

Blueprint for the display-list data contract between layout and the renderer
(architecture.md §1.3 rule 6: coupling via explicit contracts).

## 1. Purpose and scope

A display list is a flattened, paint-ordered "what to draw" description built
from laid-out geometry and consumed by raster/GPU back ends. In scope: paint
items (fills, borders, rounded rects, text, images), the clip stack, painting
order, viewport culling, std-only serialization for the future renderer→GPU IPC
channel. Out of scope: layout, font shaping, hit testing, compositing,
transforms/opacity.

## 2. Current status

Planned. Verified in the workspace: no `crates/gudea-renderer` and no
display-list types exist (`DisplayList` occurs only in documentation). The
input side is partly real: `gudea-layout` emits `LayoutResult` whose
`LayoutBox` carries absolute border/padding/content rects, `TextFragment` text
placement, and `clip_rect` (`crates/gudea-layout/src/model.rs`);
`gudea-engine` supplies `ComputedStyle` and `Color`. §4–§5 are design only.

## 3. Proposed crate/module layout

Layout must not depend on the renderer (direction: `gudea-renderer →
gudea-layout`), so the contract lives in a std-only leaf crate, like the frozen
token contract in `gudea-html`:

| Path | Contents | Depends on |
| --- | --- | --- |
| `crates/gudea-display-list` | items, list, std-only encoding | nothing (ADR 0004) |
| `gudea-renderer/src/builder.rs` | `build_display_list(&LayoutResult)` | display-list, layout, engine |
| `gudea-renderer/src/raster/` + `gpu/` | CPU reference and `wgpu` back ends | display-list, platform |

Fallback: `gudea_layout::display_list` as contract module.

## 4. Core data structures (sketch)

```rust
pub struct DisplayList { pub size: (f32, f32), pub items: Vec<DisplayItem> }
pub enum DisplayItem {
    FillRect   { rect: Rect, color: Color, radius: CornerRadius },
    StrokeRect { rect: Rect, color: Color, width: f32, sides: SideSet },
    TextRun    { origin: (f32, f32), font: FontKey, size: f32, text: String },
    Image      { rect: Rect, key: ImageKey },
    PushClip   { rect: Rect, radius: CornerRadius },
    PopClip,
}
```

Items form a flat `Vec` in painting order; nesting is expressed by balanced
`PushClip`/`PopClip`, never a tree, keeping traversal, culling, serialization
and batching iterative. `FontKey`/`ImageKey` are opaque cache handles (no
font/image bytes in the contract). Optional `node: Option<NodeId>`, stripped
before IPC, supports future hit testing.

## 5. Key algorithms

- **Build:** one DFS over `LayoutBox`, emitting each block's background and
  border before its descendants, out-of-flow boxes after in-flow content —
  painting order per CSS 2.1 Appendix E (W3C), v1 subset (no floats/tables).
  O(n) boxes → O(k) items.
- **Culling:** drop items whose AABB misses clip ∩ viewport, O(k); tile index
  is a later scroll optimization.
- **GPU batching:** sweep-merge equal-paint fills, O(k); tile splitting O(k·t)
  worst case, off the v1 path.
- **Serialization:** length-prefixed std-only encoding for IPC, O(k).

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| `gudea-layout` | builder consumes | `LayoutResult`, `TextFragment` placements |
| `gudea-engine` | mutual | `ComputedStyle`/`Color`; drives layout → build |
| `gudea-platform` | renderer calls | surfaces, fonts, present |
| `gudea-ui`/`gudea-browser` | future callers | frame → display list → pixels |
| font stack (ADR pending) | renderer calls | `FontKey` → glyphs; no shaper details in items |

## 7. Testing strategy

- **Unit/property:** expected `DisplayItem` sequences per box tree; clip-stack
  balance; random-tree tests asserting finite rects and sound culling (culled
  build agrees with an unculled reference on visible items); serialize →
  deserialize → compare round-trip.
- **Spec conformance:** painting order vs CSS 2.1 Appendix E (subset);
  borders/radii vs CSS Backgrounds and Borders L3; colors vs CSS Color 4.
  Golden-image CPU-vs-GPU tests arrive with the first raster back end. No pass
  rates are claimed; none have been measured.

## 8. Risks and open questions

1. Painting order (floats, stacking contexts, `z-index`) concentrates visual
   bugs; v1 must publish its subset (cf. ADR 0003).
2. f32 seams between adjacent rects: snapping policy is an open raster question.
3. The deferred shaping decision (dependencies.md §3) must not leak into
   `TextRun`; late glyph-run additions cause rework.
4. IPC payload size of flat lists needs measurement before Phase 8.
5. Scope creep (shadows, Compositing and Blending Level 1 effects) stays out.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `gudea-display-list`: items, list, encoding, unit + property tests |
| M2 | Builder over `LayoutResult`: fills, text, clips, borders; order tests |
| M3 | CPU raster back end + golden-image tests via `gudea-platform` |
| M4 | `wgpu` back end: culling, batching, CPU-vs-GPU tolerance tests |
| M5 | IPC frame serialization; hit-test index (input blueprint) |

Status: Planned
