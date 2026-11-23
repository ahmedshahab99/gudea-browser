//! Optional GPU back end for the shared [`DisplayList`](crate::DisplayList).
//!
//! This module is deliberately split in two halves:
//!
//! * [`translate`] is **wgpu-free**. It lowers a display list into a flat list
//!   of axis-aligned quads ([`GpuQuad`]) through the [`QuadSink`] trait, so the
//!   command semantics can be tested unconditionally with a recording fake —
//!   no adapter, no driver, no window.
//! * [`backend`] and [`surface`] contain the actual wgpu code. Nothing there is
//!   reachable from the software rasterizer ([`crate::Rasterizer`]); a caller
//!   must explicitly construct a [`GpuSurface`] (or supply its own device and
//!   queue to [`GpuRasterizer::new`]) to touch the GPU. There is no hidden
//!   adapter probing on any default path.
//!
//! # Supported commands
//!
//! | Command | GPU handling |
//! | --- | --- |
//! | [`DisplayCommand::FillRect`] | solid textured-free quad, src-over blend |
//! | [`DisplayCommand::DrawBorder`] | lowered to four non-overlapping rects (top/bottom/left/right) |
//! | [`DisplayCommand::PushClip`] / `PopClip` | device-space integer scissor rects, intersected; also applied to group compositing at pop |
//! | [`DisplayCommand::PushLayer`] / `PopLayer` | real group opacity via an offscreen RGBA8 texture, composited once at pop |
//! | [`DisplayCommand::DrawImage`] | textured quad (nearest or bilinear sampler) |
//! | [`DisplayCommand::DrawText`] | CPU coverage masks from `gudea-font` packed into a bounded glyph atlas (512×512, cached by face/size/glyph), drawn as textured quads; requires a configured font engine |
//! | [`DisplayCommand::FillGradient`] | gradient quad; a small WGSL shader interpolates up to 8 sorted stops in sRGB space |
//! | [`DisplayCommand::DrawShadow`] | CPU box-blurred coverage uploaded as an alpha-mask texture and drawn as a textured quad |
//! | [`DisplayCommand::PushTransform`] / `PopTransform` | affine corners mapped to an **axis-aligned bounding quad** (approximation) |
//!
//! # Documented approximations and non-goals
//!
//! * **Group opacity is a real offscreen pass.** [`translate::build_gpu_passes`]
//!   pairs layer markers into a tree and plans one offscreen render pass per
//!   group. The group texture is composited into its parent once, at pop, with
//!   the layer opacity and the clip active at pop time (matching the software
//!   rasterizer's clip stacking). Child draws carry only their own opacity;
//!   the old per-draw-alpha approximation is gone.
//! * **Text is shaped and rasterized on the CPU.** [`DisplayCommand::DrawText`]
//!   uses `gudea-font` (rustybuzz + skrifa) coverage masks uploaded as a
//!   bounded 512×512 glyph atlas. Nothing is faked: without a configured
//!   [`GpuSurface::with_fonts`] / [`GpuRasterizer::with_fonts`] the run is
//!   skipped, and masked glyphs that do not fit the bounded atlas are skipped
//!   and counted (see [`translate::GlyphAtlas::overflow`]).
//! * **Gradients interpolate in sRGB.** The WGSL shader lerps gamma-encoded
//!   channel values, matching the software rasterizer's documented behavior.
//!   No linear-light interpolation and no color management. Stops beyond
//!   [`MAX_GRADIENT_STOPS`] are discarded after sorting.
//! * **Shadow blur is CPU-side.** The deterministic separable box blur in
//!   [`crate::raster::shadow_mask`] produces the coverage texture; the GPU only
//!   samples it. There is no GPU blur, and no true Gaussian blur anywhere.
//! * **Transforms are bounding-box approximations.** Rotation/shear is not
//!   sampled per pixel; the four transformed corners are enclosed in an
//!   axis-aligned quad. Axis-aligned translate/scale are exact. There are no
//!   perspective transforms.
//! * **No window / surface / swap-chain integration here.** The device and
//!   queue are injected; the only render target is an offscreen RGBA8 texture
//!   read back into `Vec<u8>` for tests. Presentation belongs to `gudea-ui`.
//! * **Readback formats.** Only [`wgpu::TextureFormat::Rgba8Unorm`] and
//!   `Bgra8Unorm` are accepted as target formats (BGRA is channel-swapped on
//!   readback). Other formats return [`GpuError::UnsupportedFormat`]. The
//!   blend equation stores `src.rgb × src.a` for translucent pixels, so RGB
//!   in the readback is alpha-scaled; the alpha channel is authoritative.
//!
//! [`DisplayCommand`]: crate::DisplayCommand
//! [`DisplayCommand::FillRect`]: crate::DisplayCommand::FillRect
//! [`DisplayCommand::DrawBorder`]: crate::DisplayCommand::DrawBorder
//! [`DisplayCommand::PushClip`]: crate::DisplayCommand::PushClip
//! [`DisplayCommand::PopClip`]: crate::DisplayCommand::PopClip
//! [`DisplayCommand::PushLayer`]: crate::DisplayCommand::PushLayer
//! [`DisplayCommand::PopLayer`]: crate::DisplayCommand::PopLayer
//! [`DisplayCommand::DrawImage`]: crate::DisplayCommand::DrawImage
//! [`DisplayCommand::DrawText`]: crate::DisplayCommand::DrawText
//! [`DisplayCommand::FillGradient`]: crate::DisplayCommand::FillGradient
//! [`DisplayCommand::DrawShadow`]: crate::DisplayCommand::DrawShadow
//! [`DisplayCommand::PushTransform`]: crate::DisplayCommand::PushTransform
//! [`DisplayCommand::PopTransform`]: crate::DisplayCommand::PopTransform

use std::fmt;

pub mod backend;
pub mod surface;
pub mod translate;

pub use backend::GpuRasterizer;
pub use surface::GpuSurface;
pub use translate::{
    build_gpu_passes, group_quads, lower_glyphs, translate_display_list,
    translate_display_list_with_fonts, translate_to_quads, translate_to_quads_with_fonts,
    FontContext, GlyphAtlas, GlyphKey, GpuDraw, GpuFrame, GpuNode, GpuPass, GpuQuad, GpuQuadKind,
    PixelRect, PlacedGlyph, QuadSink, GLYPH_ATLAS_HEIGHT, GLYPH_ATLAS_WIDTH, MAX_GRADIENT_STOPS,
};

/// Errors from the GPU back end. Every failure is data: no GPU API call here
/// panics on an expected error (validation errors are still surfaced by wgpu's
/// own error sink, which callers can install on the injected device).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuError {
    /// No suitable adapter was found by the explicit adapter request.
    NoAdapter,
    /// Device creation failed.
    DeviceRequest(String),
    /// The injected target format cannot be read back as 8-bit RGBA.
    UnsupportedFormat(wgpu::TextureFormat),
    /// A GPU buffer could not be mapped for reading.
    MapFailed(String),
    /// The requested surface dimension was zero (or the readback overflowed).
    InvalidDimensions(u32, u32),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter => f.write_str("gudea-renderer: no suitable GPU adapter"),
            GpuError::DeviceRequest(e) => {
                write!(f, "gudea-renderer: GPU device request failed: {e}")
            }
            GpuError::UnsupportedFormat(fmt) => {
                write!(
                    f,
                    "gudea-renderer: unsupported GPU readback format: {fmt:?}"
                )
            }
            GpuError::MapFailed(e) => write!(f, "gudea-renderer: GPU buffer map failed: {e}"),
            GpuError::InvalidDimensions(w, h) => {
                write!(f, "gudea-renderer: invalid GPU surface size {w}×{h}")
            }
        }
    }
}

impl std::error::Error for GpuError {}
