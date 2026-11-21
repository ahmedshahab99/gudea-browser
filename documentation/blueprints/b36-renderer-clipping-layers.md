# B36 — Renderer: Clipping, Transforms and Transparency

Blueprint for the clipping, coordinate-transform and transparency stages of
`gudea-renderer`. Companions: [b32 (display list)](b32-renderer-display-list.md),
[b35 (compositor)](b35-renderer-compositor.md).

## 1. Purpose and scope

Define how GUDEA confines painting to regions (clipping), maps local to
device coordinates (transforms), and composites transparent content
(transparency). In scope: clip-stack semantics and shapes, the CSS
Transforms Level 1 affine subset, group opacity and blend compositing, and
the raster/GPU contract for all three. Out of scope: cascade and computed
values (`gudea-engine`), box construction (`gudea-layout`), layer promotion
policy (b35), filter effects and 3-D transforms (later).

## 2. Current status

Verified by reading the workspace now:

| Capability | Status | Where |
|---|---|---|
| Axis-aligned rect clip stack (`PushClip`/`PopClip`, intersection) | Implemented | `crates/gudea-renderer/src/raster.rs`, `display_list.rs` |
| Group opacity via offscreen layers (`PushLayer`/`PopLayer`) | Implemented | `raster.rs` (`Canvas::composite_from`) |
| Straight-alpha src-over blending | Implemented | `raster.rs` |
| Rounded-rect / path clipping (`border-radius`, `clip-path`) | Planned | — |
| Transforms (translate/scale/rotate/skew), 3-D | Planned | — |
| Per-primitive opacity, `mix-blend-mode`, `isolation` | Planned | — |
| Antialiased clip edges, premultiplied intermediates | Planned | — |

None of the implemented rows has been test-verified by this author. Note:
b32 sketched `PushClip { rect, radius }`; the frozen enum carries
`PushClip { rect }` only — rounded clips extend it additively.

## 3. Proposed crate/module layout

Inside `gudea-renderer` only (dependencies stay downward per
[architecture.md](../architecture.md): renderer → `gudea-layout`,
`gudea-engine`). No new crates.

| Module | Responsibility |
|---|---|
| `gudea-renderer/src/clip.rs` | `ClipShape`, clip stack, path flattening to scanline spans |
| `gudea-renderer/src/transform.rs` | `Transform2D` (affine 3×3): compose, map points/rects, inverse |
| `gudea-renderer/src/composite.rs` | Premultiplied blend kernels, group-opacity pass, blend-mode dispatch |
| `raster.rs` (existing) | Owns clip/transform state during replay; delegates to the above |

## 4. Core data structures (sketch)

```rust
pub struct Transform2D { pub m: [f32; 6] }        // [a b c d e f], affine
pub enum ClipShape { Rect(Rect), Rounded { rect: Rect, radii: [f32; 4] },
                     Path(Vec<PathVerb>) }        // M/L/Q/C/Z, flattened on use
pub struct ClipFrame { shape: ClipShape, transform: Transform2D, inverse: Transform2D }
pub struct ClipStack(Vec<ClipFrame>);             // effective clip = intersection
pub struct GroupSurface { pixels: Vec<Pixel>,     // premultiplied while compositing
                          opacity: f32, blend: BlendMode }
```

Display-list additions (additive growth): `PushTransform(Transform2D)`,
`PopTransform`, extended clip command. Per b35, `Layer.transform` is reused
rather than duplicated.

## 5. Key algorithms

- **Effective clip.** Running intersection of axis-aligned rects is O(1)
  amortised per push. Non-rect shapes: intersect lazily at fill time, O(d)
  for stack depth d, or pre-flatten to per-scanline x-spans in O(p + h)
  (path length p, height h). Rounded corners derive per-scanline intervals
  from the corner-circle equations — no per-pixel mask.
- **Transforms.** Point mapping O(1); rect mapping via four corners + AABB,
  O(1). Rasterization inverts the matrix incrementally per scanline: O(n)
  covered pixels at two multiply-adds per step. Near-singular matrices fall
  back to a conservative bounding box; invert once per command, not per
  pixel.
- **Group opacity** (existing offscreen model generalised): render the
  group into a premultiplied buffer, composite onto the parent in O(area).
  This is what gives CSS group-opacity semantics — overlapping children
  under `opacity < 1` blend as a unit, never double-blended. Premultiplied
  intermediates avoid dark fringes.
- **Antialiasing** (later): analytic per-span coverage, O(perimeter) extra;
  deterministic (no stochastic sampling), matching the std-only testable
  rasterizer policy (ADR 0004).

## 6. Interfaces to neighboring subsystems

- **Callers:** `gudea-renderer::builder` (overflow clips today; later emits
  transform/rounded-clip commands from computed style), rasterizer replay,
  the future wgpu back end consuming the same display list unchanged, b35
  compositor for layer transforms.
- **Callees:** `gudea_layout` geometry (`Rect`), `gudea_engine::style`
  (`Color`, `EdgeF32`; later `border-radius`, `transform`, `opacity`,
  `mix-blend-mode` computed values). No DOM/JS/network dependency.

## 7. Testing strategy

- **Unit tests** (`src/tests/`): clip-stack corner cases (empty
  intersection, balanced push/pop), matrix compose/inverse round-trips,
  premultiplied blends against hand-computed pixels, the group-opacity
  non-double-blend invariant (two opaque children under opacity 0.5 yield
  uniform 0.5 coverage).
- **Property tests:** random clip stacks ≡ per-pixel reference predicate;
  `inverse(t) ∘ t ≈ id` within 1e-4 for well-conditioned matrices;
  transformed rasterization never touches pixels outside mapped geometry.
- **Spec conformance:** W3C CSS Masking Level 1 (clip shapes), W3C CSS
  Transforms Level 1 (matrix semantics), W3C CSS Color 4 (alpha
  compositing). Golden images compared pixel-exact; the software path is
  deterministic.

## 8. Risks and open questions

1. `Canvas` is straight-alpha today while group compositing wants
   premultiplied intermediates — migration must not silently change golden
   outputs.
2. `clip-path` scope cliff (`clip-rule`, SVG shapes); v1 restricts to rect,
   rounded rect, `inset()`/`circle()`/`ellipse()` (CSS Masking).
3. Transforms interact with b35 layer promotion: which transformed subtrees
   become layers is policy, not geometry; keep the split sharp.
4. f32 accumulation order across nesting depths may break determinism;
   consider f64 matrix intermediates.
5. `filter`/`backdrop-filter` will need the same offscreen machinery —
   design `GroupSurface` so filters attach without a second compositing
   path.

## 9. Milestones to a first working version

| Milestone | Deliverable |
|---|---|
| M1 | `transform.rs`; `Push/PopTransform` in the display list; transformed rect fills; unit + property tests |
| M2 | Rounded-rect scanline clips; `ClipShape` extension of `PushClip`; antialiased edges |
| M3 | `composite.rs` premultiplied group compositing; per-primitive `opacity`; `multiply`/`screen` blend modes |
| M4 | Builder emits `transform`/`border-radius`/`opacity` from computed style; golden-image suite; wgpu-consumability review with b35 |

Status: Partially implemented
