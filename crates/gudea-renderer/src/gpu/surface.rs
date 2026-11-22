//! Offscreen GPU surface with RGBA readback for tests.
//!
//! [`GpuSurface::render`] is the readback entry point. It never creates a
//! window or probes for adapters: construct a surface from injected handles
//! ([`GpuSurface::new`]) or call [`GpuSurface::with_default_adapter`]
//! explicitly to request one. The software rasterizer remains the default
//! rendering path in this crate.

use crate::display_list::DisplayList;

use super::backend::{request_headless_device, GpuRasterizer};
use super::GpuError;

/// The default readback format: 8-bit straight RGBA, top-left origin.
pub const DEFAULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// An offscreen GPU surface that renders a display list into RGBA8 bytes.
pub struct GpuSurface {
    rasterizer: GpuRasterizer,
}

impl GpuSurface {
    /// Wraps injected GPU handles. No adapter request or window creation.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Self {
            rasterizer: GpuRasterizer::new(device, queue, format),
        }
    }

    /// Explicitly requests a deterministic headless adapter/device and builds
    /// a surface with [`DEFAULT_FORMAT`]. This is the only constructor that
    /// probes hardware; the default software path never calls it.
    pub fn with_default_adapter() -> Result<Self, GpuError> {
        let (device, queue) = request_headless_device()?;
        Ok(Self::new(device, queue, DEFAULT_FORMAT))
    }

    /// The injected target format.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.rasterizer.format()
    }

    /// Renders `list` into a `width` × `height` offscreen target and returns
    /// straight RGBA8 pixels (row-major, top-left origin, `width * height * 4`
    /// bytes). On GPU failure this returns an empty vector; use
    /// [`Self::try_render`] to inspect the error instead.
    pub fn render(&self, list: &DisplayList, width: u32, height: u32) -> Vec<u8> {
        self.try_render(list, width, height).unwrap_or_default()
    }

    /// Fallible counterpart to [`Self::render`].
    pub fn try_render(
        &self,
        list: &DisplayList,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        self.rasterizer.render(list, width, height)
    }
}
