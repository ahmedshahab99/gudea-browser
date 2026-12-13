# B37 — Renderer: GPU Resources via wgpu

Blueprint for GPU resource management in `gudea-renderer`: device/queue
ownership, texture/buffer/sampler lifetimes, atlases, upload batching, device
loss. Serves the `wgpu` back end (b32 M4), compositor (b35), glyph atlas
(b33), image upload (b34). Obeys [architecture.md](../architecture.md) §1.3.

## 1. Purpose and scope

The GPU resource layer is the only holder of live driver objects. It maps the
std-only display-list/layer world to `wgpu` handles and back: create-and-cache
textures, buffers, samplers, pipelines behind generational keys; schedule
staging uploads; enforce a memory budget with LRU eviction; survive device
loss by replaying cached keys. In scope: instance/adapter/device/queue setup,
surface configuration, resource registries, staging-belt uploads, atlases,
deferred destruction, statistics. Out: drawing semantics (b32/b35), text
shaping (b33), image decoding (b34), windowing/vsync (`gudea-platform`), the
GPU-process sandbox (architecture.md §4–§5, [security.md](../security.md)).

## 2. Current status

Planned. Verified in the workspace: `crates/gudea-renderer/src/` holds
`builder.rs`, `display_list.rs`, `font.rs`, `image.rs`, `raster.rs` (CPU
pipeline implemented and tested per its `lib.rs`); there is no `gpu/` module
and grep over `crates/` finds `wgpu` only in doc comments naming the future
back end. `dependencies.md` approves `wgpu` (Vulkan/D3D12/Metal/GL) as
infrastructure, "justified only when Phase 4 starts; audit its tree then";
[ADR 0004](../adr/0004-std-only-first-party.md) permits that adoption. Sections
3–9 are design only.

## 3. Proposed crate/module layout

All inside `gudea-renderer` (b32's planned `src/gpu/`); no new crate, so
layout never depends upward on the renderer:

| Path | Contents | Depends on |
| --- | --- | --- |
| `src/gpu/mod.rs` | `GpuContext`, feature `gpu`, stats | wgpu, `gudea-platform` |
| `src/gpu/resource.rs` | `ResourceId`, `ResourceTable`, deferred destruction | std only |
| `src/gpu/cache.rs` | key-hashed texture/buffer caches, LRU + byte budget | std only |
| `src/gpu/upload.rs` | staging belt, aligned copies, upload queue | std only |
| `src/gpu/atlas.rs` | skyline shelf allocator (glyph/image atlases) | std only |
| `src/gpu/pipeline.rs` | `PipelineKey`, shader modules, bind-group cache | wgpu |
| `src/gpu/surface.rs` | surface configure, swap epoch | wgpu, platform |

`resource.rs`–`atlas.rs` stay wgpu-free so their tests need no adapter. The
`gpu` feature is off by default until the Phase 4 dependency audit; the CPU
rasterizer remains the reference back end.

## 4. Core data structures (sketch)

```rust
pub struct GpuContext { device: wgpu::Device, queue: wgpu::Queue,
                        surfaces: SurfaceState, epoch: FrameEpoch }
pub struct ResourceId<T> { index: u32, epoch: u32 }      // generational
pub struct ResourceTable<T> { slots: Vec<Slot<T>>, free: Vec<u32> }
pub struct TextureKey { size: [u32; 2], format: TexFormat, kind: TexKind }
pub struct Atlas { texture: ResourceId<Texture>, skyline: Vec<Segment>,
                   entries: HashMap<EntryKey, AtlasEntry>, lru: LruQueue }
pub struct UploadQueue { ops: Vec<UploadOp>, staging: StagingBelt }
pub struct PipelineKey { topology, blend, clip_depth, format, shader: ShaderId }
```

Cached resources are keyed by value (size/format/content-hash): equal keys
share one allocation. `FrameEpoch` advances per presented frame; a handle
released at epoch *e* is destroyed only after all in-flight frames < *e*
complete (the W3C WebGPU device-timeline contract), so the GPU never reads
freed memory.

## 5. Key algorithms

- **Key-hashed caching:** `HashMap` lookup by `TextureKey`/`PipelineKey`,
  amortized O(1); over budget, evict LRU until under — O(e) with an intrusive
  queue.
- **Staging-belt upload:** wraparound ring of staging buffers. WebGPU mandates
  256-byte buffer offsets and 256-byte `bytes_per_row` for texture copies; pad
  rows explicitly — O(bytes) copy per frame, O(1) per op. Dynamic uniforms
  suballocate from the same ring via dynamic offsets.
- **Atlas allocation (skyline, bottom-left):** pick the segment minimizing top
  then left; O(s) per alloc over s skyline segments; merge adjacent segments
  on free. LRU eviction on overflow; oversized entries get a dedicated
  texture (b33/b34 seam).
- **Deferred destruction:** released handles park in a per-epoch graveyard;
  reap O(r) at frame start once `epoch - release_epoch > MAX_FRAMES_IN_FLIGHT`
  (2–3).
- **Device-lost recovery:** rebuild device/queue, re-resolve every live key
  from description-bearing caches, O(n); surface reconfigures via
  `gudea-platform`.
- **Batching feed (b32):** one sweep emits `PipelineKey` runs, one bind per
  state change, O(k) per frame for k display items.

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| b32 GPU back end | in-crate consumer | borrows `GpuContext`; draws via `ResourceId` |
| b35 compositor | in-crate consumer | frame epochs, damage uploads, present |
| b33 text / b34 images | callers | glyph/image pixels → atlas/texture entries |
| `gudea-platform` | called out | raw surface handles (`raw-window-handle`), vsync |
| `wgpu` / `winit` | infrastructure | approved in `dependencies.md`; tree audited at Phase 4 |
| GPU process (Phase 8) | IPC | std-only serialized commands (b32/b35); `security.md` keeps all GPU work in the sandboxed GPU process with read-only shared memory |

Direction is downward only (§1.3): `gpu/` may depend on `gudea-platform` and
infrastructure, never on `gudea-dom`, `gudea-layout`, or app crates; inputs
are display lists and layer frames.

## 7. Testing strategy

- **Unit (no adapter):** stale `ResourceId` rejected; LRU honors budget;
  skyline allocations never overlap; graveyard reaps exactly after
  `MAX_FRAMES_IN_FLIGHT`; every upload offset/row pitch asserted a multiple of
  the WebGPU-mandated 256.
- **Property:** random alloc/free/evict keeps atlas non-overlap and byte
  accounting exact; random upload batches round-trip the ring across
  wraparound; equal keys map to one resource and evicted keys leak nothing.
- **Spec conformance:** W3C WebGPU + WGSL validation errors become typed
  `GpuError`, never panics; sRGB per CSS Color 4 (matching b32/b35
  premultiplied alpha).
- **Golden-image:** CPU-vs-GPU tolerance comparisons per b32 M4. No pass
  rates claimed; none measured. Adapter-less CI skips GPU tests explicitly,
  never vacuously.

## 8. Risks and open questions

1. `wgpu`'s sizable tree must pass the Phase 4 audit before `gpu` defaults on.
2. Device loss and driver variance across D3D12/Vulkan/Metal/GL
   (feasibility-report) need real-driver recovery runs, not just CI.
3. Device ownership — compositor thread vs. GPU process (architecture.md
   §4–§5, b35 risk 5) is unresolved; the key API must survive IPC unchanged.
4. Atlas fragmentation under mixed glyph sizes; measure before compaction.
5. `#![forbid(unsafe_code)]` holds only if all driver FFI stays in
   `wgpu`/`gudea-platform` (security.md routes it there); else `gpu/` moves to
   `gudea-platform`.
6. One byte-accounting owner must span atlases, image caches, and tile caches,
   or evictions fight each other.

## 9. Milestones to a first working version

| Milestone | Deliverable |
| --- | --- |
| M1 | `GpuContext` + surface config behind non-default `gpu`; headless smoke test that skips without an adapter |
| M2 | `ResourceTable`/`ResourceId` + LRU caches with byte budget; property tests (wgpu-free) |
| M3 | Staging belt, uniform ring, deferred destruction; alignment unit tests |
| M4 | Pipelines + batching drawing the b32 list (fills, clips); first CPU-vs-GPU golden-image run |
| M5 | Atlas for b33/b34 seams; device-loss replay; GPU-process command encoding (b35 M5) |

Status: Planned
