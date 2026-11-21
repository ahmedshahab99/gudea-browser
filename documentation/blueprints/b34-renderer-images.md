# B34 — Renderer: image decoding and scaling pipeline

Implementation blueprint; all items are design intent.

## 1. Purpose and scope

Decode image bytes (PNG, JPEG, GIF, WebP; later AVIF) into scaled pixel buffers for the rasterizer/compositor. Scope: sniffing, resource-limited decode, color/alpha normalization, resampling, mip chains, a decoded-image cache, and the layout/Web-API contract. v1: static images, first frame only; no encoding/SVG/GPU upload.

## 2. Current status

**Planned.** Verified: `crates/gudea-renderer` is a stub (`src/lib.rs`); no image, pixel, or scaling types exist in the workspace. Per `documentation/dependencies.md` §3 the `image` crate is approved for decode only; all pixel work stays first-party.

## 3. Proposed crate/module layout

Keep the pipeline in `gudea-renderer` (charter: image rasterization) as a std-only module subtree under `crates/gudea-renderer/src/image/`, per [architecture.md](../architecture.md) §1.3: `mod.rs` (contract types), `sniff.rs` (magic bytes), `decode.rs` (limits + orchestration; sole `image`-crate user), `color.rs` (EXIF, sRGB→linear, premultiply), `scale.rs` (resampling, mips), `cache.rs` (byte budget, LRU). Extract to a leaf crate `gudea-image` if `gudea-webapi` needs decode without the renderer.

## 4. Core data structures

```rust
pub enum ImageFormat { Png, Jpeg, Gif, WebP, Avif, Bmp, Ico }
pub struct ImageDescriptor { width: u32, height: u32, format: ImageFormat,
    color: ColorSpace, alpha: AlphaMode, orientation: ExifOrientation }
pub struct DecodedImage { desc: ImageDescriptor, pixels: Vec<u8>, stride: usize }
pub enum FilterQuality { Nearest, Bilinear, Box } // Box: downscale >= 2x
pub enum DecodeError { UnknownFormat, Truncated, Malformed(&'static str),
    LimitsExceeded, Unsupported(&'static str) }
```

`DecodedImage`: `Send + Sync`, premultiplied linear RGBA8. Cache = `HashMap<(ImageId, u32, u32, FilterQuality), Arc<DecodedImage>>`, byte budget, LRU. `DimensionsOnly` serves layout's intrinsic-size query.

## 5. Key algorithms (complexity)

- **Sniffing:** magic prefixes (PNG signature, JPEG `FF D8 FF`, GIF87a/89a, RIFF….WEBP, AVIF `ftyp`, BMP `BM`); O(1); never trust Content-Type.
- **Decode:** header first; limits (max dimension, W·H, decoded bytes, frames) before allocation; body via `image`; O(W·H).
- **Color:** EXIF orientation (CIPA DC-008), sRGB (IEC 61966-2-1)/ICC, linearize, premultiply; one fused O(W·H) pass.
- **Scaling:** box filter for downscale ≥2× (mips ≈ (4/3)·W·H reads); bilinear else O(Wₜ·Hₜ); nearest per `image-rendering: pixelated` (CSS Images L3).
- **Cache:** key (image, target, filter, DPR); O(1) lookup; LRU eviction at budget.

## 6. Interfaces to neighboring subsystems

| Neighbor (all Planned) | Contract |
| --- | --- |
| `gudea-network` → this | response bytes; `gudea-engine` wires fetch→decode; module never fetches |
| `gudea-layout` → this | `DimensionsOnly` for intrinsic sizing; WHATWG HTML `img`/`srcset` stays above |
| `gudea-webapi` → this | `HTMLImageElement`, `createImageBitmap`, `Canvas.drawImage` scaling |
| rasterizer (in-crate) | samples `DecodedImage`/mips in display-list items |
| `gudea-platform` ← this | worker decode pool (architecture.md §5); later GPU upload |

## 7. Testing strategy

- **Unit:** sniffing table; error taxonomy (truncated, oversized, bad checksum); limits reject pre-allocation; golden fixtures; orientation/premultiply round-trips.
- **Conformance:** PNG per ISO/IEC 15948 / W3C PNG 2nd Edition (interlace, 16-bit, palette, tRNS) on a PngSuite-style corpus; JPEG per ITU-T T.81 (baseline+progressive); GIF89a; WebP per RFC 9649; assert pixels; reject malformed files.
- **Property/fuzz:** no panics on arbitrary bytes (seeded corpus); box downscale conserves mean color; dimensions preserved; cache budget holds; deterministic filters.

## 8. Risks and open questions

1. **Decoder vulnerabilities:** mitigated by the audited `image` crate (dependencies.md §3), limits, fuzzing; first-party codecs must clear the same bar.
2. **Memory bombs:** huge declared dimensions; caught by header-checked limits.
3. **Partial/progressive decode** may be missing from the `image` API; v1 accepts full decode.
4. **Half-decoded display/animation** need compositor coordination — separate note.
5. **Open:** `gudea-image` split; linear-blending cost; ICC beyond sRGB in v1 (assume sRGB); `Arc<DecodedImage>` sharing across threads.

## 9. Milestones to a first working version

| # | Deliverable | Exit criterion |
| --- | --- | --- |
| M1 | Contract types, sniffing, errors, limits | unit tests; no backend |
| M2 | Static PNG/JPEG/GIF/WebP → premultiplied RGBA8 | golden fixtures; fuzz clean |
| M3 | Nearest, bilinear, box + mips | property tests; `image-rendering` mapped |
| M4 | Cache, async worker decode, `DimensionsOnly` | budget enforced; layout sizing works |
| M5 | AVIF, animation, progressive, ICC | follow-up notes |

Status: Planned
