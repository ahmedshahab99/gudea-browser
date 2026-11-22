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
//! | [`DisplayCommand::PushClip`] / `PopClip` | device-space integer scissor rects, intersected |
//! | [`DisplayCommand::PushLayer`] / `PopLayer` | group opacity **approximated** as per-draw alpha (see below) |
//! | [`DisplayCommand::DrawImage`] | textured quad (nearest or bilinear sampler) |
//! | [`DisplayCommand::PushTransform`] / `PopTransform` | affine corners mapped to an **axis-aligned bounding quad** (approximation) |
//!
//! # Documented approximations and non-goals
//!
//! * **Group opacity is per-draw alpha.** The software path renders each layer
//!   into an offscreen texture so overlapping primitives blend once at pop
//!   time. The GPU path has no offscreen layer pass: every draw inside a layer
//!   simply multiplies its source alpha by the product of enclosing layer
//!   opacities. Two overlapping opaque primitives inside a 0.5 layer therefore
//!   composite twice (0.75 alpha) instead of once (0.5). This is an
//!   approximation, not group opacity, and is never claimed to be pixel-exact
//!   with the software path.
//! * **No text shaping / text rasterization on GPU.**
//!   [`DisplayCommand::DrawText`] is skipped in the GPU path. It is not faked:
//!   text using the GPU path is absent, and callers that need text must use
//!   the software rasterizer or composite a CPU-rendered texture themselves.
//! * **No gradients or shadows on GPU.**
//!   [`DisplayCommand::FillGradient`] and [`DisplayCommand::DrawShadow`] are
//!   skipped. The software path remains the reference for those effects.
//! * **Transforms are bounding-box approximations.** Rotation/shear is not
//!   sampled per pixel; the four transformed corners are enclosed in an
//!   axis-aligned quad. Axis-aligned translate/scale are exact.
//! * **No window / surface / swap-chain integration here.** The device and
//!   queue are injected; the only render target is an offscreen RGBA8 texture
//!   read back into `Vec<u8>` for tests. Presentation belongs to `gudea-ui`.
//! * **Readback formats.** Only [`wgpu::TextureFormat::Rgba8Unorm`] and
//!   `Bgra8Unorm` are accepted as target formats (BGRA is channel-swapped on
//!   readback). Other formats return [`GpuError::UnsupportedFormat`].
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
pub use translate::{translate_display_list, translate_to_quads, GpuQuad, PixelRect, QuadSink};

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
