//! Pure display-list → quad lowering. **No wgpu types appear in this file.**
//!
//! This is the testable seam of the GPU back end: [`translate_display_list`]
//! replays a display list into a [`QuadSink`], which may be a recording fake in
//! tests or the real wgpu command emitter in [`super::backend`]. Translation
//! is deterministic and needs no adapter, so its tests always run.

use std::sync::Arc;

use gudea_engine::style::Color;
use gudea_layout::Rect;

use crate::display_list::{DisplayCommand, DisplayList, ImageFilter, Transform};
use crate::image::RgbaImage;

/// An integer device-space pixel rectangle with a top-left origin.
///
/// Scissor rectangles use the same pixel-centre coverage rule as the software
/// rasterizer: pixel `p` is inside when `p + 0.5` is inside the float rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    /// Constructs a pixel rectangle.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// The exclusive right edge (saturating on overflow).
    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// The exclusive bottom edge (saturating on overflow).
    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// Intersects two pixel rectangles, returning `None` when they are disjoint
    /// or either is empty.
    pub fn intersect(self, other: PixelRect) -> Option<PixelRect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= x || bottom <= y {
            return None;
        }
        Some(PixelRect::new(x, y, right - x, bottom - y))
    }

    /// Clamps this rectangle to a surface of `width` × `height` pixels.
    pub fn clamp_to(self, width: u32, height: u32) -> Option<PixelRect> {
        self.intersect(PixelRect::new(0, 0, width, height))
    }
}

/// Maps a float device-space rect to integer pixel bounds under pixel-centre
/// sampling (identical to the software rasterizer's `pixel_bounds`).
fn pixel_bounds(rect: Rect, width: u32, height: u32) -> Option<PixelRect> {
    if !rect.width.is_finite() || !rect.height.is_finite() {
        return None;
    }
    let x0 = (rect.x - 0.5).ceil().max(0.0) as u32;
    let y0 = (rect.y - 0.5).ceil().max(0.0) as u32;
    let x1 = (rect.right() - 0.5).ceil().clamp(0.0, width as f32) as u32;
    let y1 = (rect.bottom() - 0.5).ceil().clamp(0.0, height as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(PixelRect::new(x0, y0, x1 - x0, y1 - y0))
}

/// One GPU draw primitive: an axis-aligned quad in device pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuQuad {
    /// Device-space geometry (CSS pixels from the display list, mapped through
    /// the current transform).
    pub rect: Rect,
    /// Straight (non-premultiplied) source colour.
    pub color: Color,
    /// `Some` for a textured quad; `None` for a solid-colour quad.
    pub image: Option<Arc<RgbaImage>>,
    /// Source sampling filter for a textured quad.
    pub filter: ImageFilter,
    /// Combined source alpha: command opacity × all enclosing layer opacities,
    /// clamped to `[0, 1]`.
    pub alpha: f32,
    /// Active scissor in device pixels (all clips intersected, clamped to the
    /// surface), or `None` when there is no clip.
    pub scissor: Option<PixelRect>,
}

impl GpuQuad {
    /// A solid-colour quad helper, useful when implementing a custom sink.
    pub fn solid(rect: Rect, color: Color, alpha: f32, scissor: Option<PixelRect>) -> Self {
        Self {
            rect,
            color,
            image: None,
            filter: ImageFilter::Nearest,
            alpha: alpha.clamp(0.0, 1.0),
            scissor,
        }
    }

    /// Whether this quad is textured.
    pub fn is_textured(&self) -> bool {
        self.image.is_some()
    }
}

/// Receives lowered quads in paint order.
///
/// Implemented for [`Vec<GpuQuad>`] (recording) and, in `super::backend`, for
/// the wgpu command emitter. Closures implementing `FnMut(&GpuQuad)` also work,
/// which keeps ad-hoc fake backends tiny in tests.
pub trait QuadSink {
    /// Consumes one quad. Later calls paint above earlier ones.
    fn draw_quad(&mut self, quad: &GpuQuad);
}

impl QuadSink for Vec<GpuQuad> {
    fn draw_quad(&mut self, quad: &GpuQuad) {
        self.push(quad.clone());
    }
}

/// Adapts a closure into a [`QuadSink`] for lightweight fake backends.
pub struct FnSink<F>(pub F);

impl<F: FnMut(&GpuQuad)> QuadSink for FnSink<F> {
    fn draw_quad(&mut self, quad: &GpuQuad) {
        (self.0)(quad);
    }
}

/// True when a rect has positive, finite size.
fn usable(rect: Rect) -> bool {
    rect.width.is_finite()
        && rect.height.is_finite()
        && rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0
}

/// Replays `list` into `sink` for a surface of `width` × `height` pixels.
///
/// The output is a flat paint-ordered quad stream. See [`super`] for the
/// supported commands and the documented approximations (per-draw layer
/// alpha, bounding-box transforms, no text/gradient/shadow on GPU).
pub fn translate_display_list<S: QuadSink + ?Sized>(
    list: &DisplayList,
    width: u32,
    height: u32,
    sink: &mut S,
) {
    let mut state = Translator {
        sink,
        width,
        height,
        clips: Vec::new(),
        layers: Vec::new(),
        transforms: Vec::new(),
        ctm: Transform::IDENTITY,
    };
    for command in list.commands() {
        state.apply(command);
    }
}

/// Convenience wrapper that records the lowered quads into a vector.
pub fn translate_to_quads(list: &DisplayList, width: u32, height: u32) -> Vec<GpuQuad> {
    let mut quads = Vec::new();
    translate_display_list(list, width, height, &mut quads);
    quads
}

struct Translator<'a, S: QuadSink + ?Sized> {
    sink: &'a mut S,
    width: u32,
    height: u32,
    clips: Vec<Rect>,
    layers: Vec<f32>,
    transforms: Vec<Transform>,
    ctm: Transform,
}

impl<S: QuadSink + ?Sized> Translator<'_, S> {
    /// Product of all enclosing layer opacities (group opacity approximation).
    fn layer_alpha(&self) -> f32 {
        self.layers.iter().fold(1.0f32, |acc, o| acc * o)
    }

    /// Current clip, intersected and clamped to the surface. `None` means no
    /// clip at all; an empty `Some` means "clip everything" (a degenerate clip
    /// rect), which callers must not confuse with the unclipped case.
    fn scissor(&self) -> Option<PixelRect> {
        if self.clips.is_empty() {
            return None;
        }
        let empty = PixelRect::new(0, 0, 0, 0);
        let mut bounds = PixelRect::new(0, 0, self.width, self.height)
            .clamp_to(self.width, self.height)
            .unwrap_or(empty);
        for clip in &self.clips {
            let pb = match pixel_bounds(*clip, self.width, self.height) {
                Some(pb) => pb,
                None => return Some(empty),
            };
            bounds = match bounds.intersect(pb) {
                Some(b) => b,
                None => return Some(empty),
            };
        }
        Some(bounds)
    }

    /// Emits a solid quad, skipping degenerate geometry.
    fn solid(&mut self, rect: Rect, color: Color, extra_alpha: f32) {
        let rect = if self.ctm.is_identity() {
            rect
        } else {
            // Documented approximation: axis-aligned bounding box of the
            // transformed corners; see module docs.
            self.ctm.map_rect(rect)
        };
        if !usable(rect) {
            return;
        }
        let scissor = self.scissor();
        if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
            return;
        }
        let quad = GpuQuad::solid(rect, color, self.layer_alpha() * extra_alpha, scissor);
        self.sink.draw_quad(&quad);
    }

    fn apply(&mut self, command: &DisplayCommand) {
        match command {
            DisplayCommand::FillRect { rect, color } => {
                self.solid(*rect, *color, 1.0);
            }
            DisplayCommand::DrawBorder {
                rect,
                widths,
                colors,
            } => {
                // Mirror the software rasterizer's non-overlapping split:
                // top/bottom full width, left/right between them.
                let w = rect.width;
                let h = rect.height;
                let t = widths.top.max(0.0).min(h);
                let b = widths.bottom.max(0.0).min(h);
                let l = widths.left.max(0.0).min(w);
                let r = widths.right.max(0.0).min(w);
                let middle_h = (h - t - b).max(0.0);
                let top = Rect::new(rect.x, rect.y, w, t);
                let bottom = Rect::new(rect.x, rect.bottom() - b, w, b);
                let left = Rect::new(rect.x, rect.y + t, l, middle_h);
                let right = Rect::new(rect.right() - r, rect.y + t, r, middle_h);
                if colors.top.a > 0 {
                    self.solid(top, colors.top, 1.0);
                }
                if colors.bottom.a > 0 {
                    self.solid(bottom, colors.bottom, 1.0);
                }
                if colors.left.a > 0 {
                    self.solid(left, colors.left, 1.0);
                }
                if colors.right.a > 0 {
                    self.solid(right, colors.right, 1.0);
                }
            }
            DisplayCommand::DrawImage {
                rect,
                image,
                opacity,
                filter,
            } => {
                let rect = if self.ctm.is_identity() {
                    *rect
                } else {
                    self.ctm.map_rect(*rect)
                };
                if !usable(rect) {
                    return;
                }
                let scissor = self.scissor();
                if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
                    return;
                }
                let quad = GpuQuad {
                    rect,
                    color: Color {
                        r: 255,
                        g: 255,
                        b: 255,
                        a: 255,
                    },
                    image: Some(Arc::clone(image)),
                    filter: *filter,
                    alpha: self.layer_alpha() * opacity.clamp(0.0, 1.0),
                    scissor,
                };
                self.sink.draw_quad(&quad);
            }
            // Non-goals on the GPU path; documented in `super`. These are
            // skipped, never approximated with a fake texture or colour.
            DisplayCommand::DrawText { .. }
            | DisplayCommand::FillGradient { .. }
            | DisplayCommand::DrawShadow { .. } => {}
            DisplayCommand::PushTransform { transform } => {
                self.transforms.push(self.ctm);
                self.ctm = self.ctm.concat(*transform);
            }
            DisplayCommand::PopTransform => {
                if let Some(prev) = self.transforms.pop() {
                    self.ctm = prev;
                }
            }
            DisplayCommand::PushClip { rect } => self.clips.push(*rect),
            DisplayCommand::PopClip => {
                self.clips.pop();
            }
            DisplayCommand::PushLayer { opacity } => {
                self.layers.push(opacity.clamp(0.0, 1.0));
            }
            DisplayCommand::PopLayer => {
                self.layers.pop();
            }
        }
    }
}
