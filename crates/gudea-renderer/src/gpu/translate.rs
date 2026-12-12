//! Pure display-list → quad lowering. **No wgpu types appear in this file.**
//!
//! This is the testable seam of the GPU back end: [`translate_display_list`]
//! replays a display list into a [`QuadSink`], which may be a recording fake in
//! tests or the real wgpu command emitter in [`super::backend`]. Translation
//! is deterministic and needs no adapter, so its tests always run.
//!
//! Text coverage masks, shadow masks and gradient stops are prepared on the
//! **CPU** here (using `gudea-font` and the software rasterizer's box blur);
//! the GPU work is only texture upload, sampling and stop interpolation.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gudea_engine::style::Color;
use gudea_font::{CoverageMask, FontBook, TextStyle};
use gudea_layout::Rect;

use crate::display_list::{
    ColorStop, DisplayCommand, DisplayList, Gradient, ImageFilter, LinearGradient, RadialGradient,
    Transform,
};
use crate::image::RgbaImage;
use crate::raster::{shadow_mask, ShadowSpec, TransformContext};

/// Opaque white: the multiply identity for textured/image/gradient quads.
const WHITE: Color = Color {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};

/// `(face id, quantized size, glyph id)` — the same identity `gudea-font`
/// uses in its own bounded glyph-mask cache.
pub type GlyphKey = (u64, u32, u32);

/// Quantizes pixels-per-em the same way `gudea-font`'s cache does, so repeated
/// sizes share atlas entries.
pub fn quantize_glyph_size(ppem: f32) -> u32 {
    if !ppem.is_finite() || ppem <= 0.0 {
        0
    } else {
        (ppem * 64.0).round().clamp(1.0, u32::MAX as f32) as u32
    }
}

/// Maximum number of gradient stops understood by the WGSL sampler. Stops
/// beyond this bound are discarded after sorting/clamping (documented).
pub const MAX_GRADIENT_STOPS: usize = 8;
/// Atlas dimensions in pixels. The atlas is bounded: when it fills up,
/// additional distinct glyphs are skipped, never allocated unboundedly.
pub const GLYPH_ATLAS_WIDTH: u32 = 512;
pub const GLYPH_ATLAS_HEIGHT: u32 = 512;
const GLYPH_PADDING: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AtlasEntry {
    rect: PixelRect,
}

#[derive(Debug, PartialEq)]
struct AtlasInner {
    image: RgbaImage,
    entries: Vec<AtlasEntry>,
    index: HashMap<GlyphKey, usize>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    overflow: usize,
}

/// A bounded, CPU-side glyph coverage atlas shared by every text quad of one
/// frame. Repeated `(face, size, glyph)` keys reuse a single entry. The
/// backend uploads [`Self::image_snapshot`] once as an Rgba8Unorm texture.
///
/// `#![forbid(unsafe_code)]`: the mutex only protects ordinary safe data.
pub struct GlyphAtlas {
    inner: Mutex<AtlasInner>,
}

impl std::fmt::Debug for GlyphAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("GlyphAtlas")
            .field("entries", &inner.entries.len())
            .field("overflow", &inner.overflow)
            .finish_non_exhaustive()
    }
}

impl PartialEq for GlyphAtlas {
    fn eq(&self, other: &Self) -> bool {
        self.image_snapshot().as_raw() == other.image_snapshot().as_raw()
            && self.overflow() == other.overflow()
    }
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphAtlas {
    /// An empty atlas with the fixed, bounded dimensions.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(AtlasInner {
                image: RgbaImage::new(GLYPH_ATLAS_WIDTH, GLYPH_ATLAS_HEIGHT),
                entries: Vec::new(),
                index: HashMap::new(),
                shelf_x: 0,
                shelf_y: 0,
                shelf_h: 0,
                overflow: 0,
            }),
        }
    }

    /// Atlas width in texels.
    pub fn width(&self) -> u32 {
        GLYPH_ATLAS_WIDTH
    }

    /// Atlas height in texels.
    pub fn height(&self) -> u32 {
        GLYPH_ATLAS_HEIGHT
    }

    /// Inserts a coverage mask under `key`, returning its entry index. An
    /// already-present key returns the existing index. `None` means the mask
    /// was empty or the bounded atlas is full (counted in [`Self::overflow`]).
    pub fn insert(&self, key: GlyphKey, mask: &CoverageMask) -> Option<usize> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&idx) = inner.index.get(&key) {
            return Some(idx);
        }
        if mask.is_empty() {
            return None;
        }
        let w = mask.width as u32;
        let h = mask.height as u32;
        if w + 2 * GLYPH_PADDING > GLYPH_ATLAS_WIDTH || h + 2 * GLYPH_PADDING > GLYPH_ATLAS_HEIGHT {
            inner.overflow += 1;
            return None;
        }
        if inner.shelf_x + w + 2 * GLYPH_PADDING > GLYPH_ATLAS_WIDTH {
            inner.shelf_x = 0;
            inner.shelf_y += inner.shelf_h + GLYPH_PADDING;
            inner.shelf_h = 0;
        }
        if inner.shelf_y + h + 2 * GLYPH_PADDING > GLYPH_ATLAS_HEIGHT {
            inner.overflow += 1;
            return None;
        }
        let (x, y) = (inner.shelf_x + GLYPH_PADDING, inner.shelf_y + GLYPH_PADDING);
        for py in 0..h {
            for px in 0..w {
                inner.image.put_pixel(
                    x + px,
                    y + py,
                    image::Rgba([255, 255, 255, mask.coverage(px as usize, py as usize)]),
                );
            }
        }
        let idx = inner.entries.len();
        inner.entries.push(AtlasEntry {
            rect: PixelRect::new(x, y, w, h),
        });
        inner.index.insert(key, idx);
        inner.shelf_x += w + GLYPH_PADDING;
        inner.shelf_h = inner.shelf_h.max(h);
        Some(idx)
    }

    /// Number of distinct cached glyphs.
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    /// `true` when no glyph has been inserted.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of distinct glyphs rejected because the bounded atlas was full
    /// or the mask exceeded its dimensions.
    pub fn overflow(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .overflow
    }

    /// The texel rectangle of an entry in atlas pixel coordinates.
    pub fn rect_of(&self, index: usize) -> Option<PixelRect> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .get(index)
            .map(|e| e.rect)
    }

    /// Normalized `(u0, v0, u1, v1)` coordinates for an entry.
    pub fn uv_of(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        let r = self.rect_of(index)?;
        let w = self.width() as f32;
        let h = self.height() as f32;
        Some((
            r.x as f32 / w,
            r.y as f32 / h,
            r.right() as f32 / w,
            r.bottom() as f32 / h,
        ))
    }

    /// A snapshot of the atlas pixels for texture upload. Cheap enough for a
    /// bounded 512×512 atlas, and keeps the interior mutable without `unsafe`.
    pub fn image_snapshot(&self) -> Arc<RgbaImage> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Arc::new(inner.image.clone())
    }
}

/// One placed glyph: a CPU coverage mask, its atlas key and its device-space
/// quad. Kept separate from font selection so lowering is testable without a
/// font file.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedGlyph {
    pub key: GlyphKey,
    pub mask: Arc<CoverageMask>,
    pub rect: Rect,
}

/// Lowers placed glyphs into textured text quads that all share one atlas.
/// Distinct glyphs are cached by `(face, size, glyph)`; repeats reuse an entry.
pub fn lower_glyphs<S: QuadSink + ?Sized>(
    glyphs: &[PlacedGlyph],
    atlas: &Arc<GlyphAtlas>,
    color: Color,
    alpha: f32,
    scissor: Option<PixelRect>,
    sink: &mut S,
) {
    if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
        return;
    }
    for glyph in glyphs {
        let Some(idx) = atlas.insert(glyph.key, &glyph.mask) else {
            continue;
        };
        if !usable(glyph.rect) {
            continue;
        }
        let Some(uv) = atlas.uv_of(idx) else {
            continue;
        };
        let quad = GpuQuad {
            rect: glyph.rect,
            color: Color { a: 255, ..color },
            image: None,
            filter: ImageFilter::Nearest,
            alpha: (alpha * color.a as f32 / 255.0).clamp(0.0, 1.0),
            scissor,
            uv: Some(uv),
            kind: GpuQuadKind::Text {
                atlas: Arc::clone(atlas),
                glyph: idx,
            },
        };
        sink.draw_quad(&quad);
    }
}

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

/// What one GPU quad actually samples / computes.
#[derive(Debug, Clone, PartialEq)]
pub enum GpuQuadKind {
    /// Solid colour fill.
    Solid,
    /// Decoded image, sampled with `filter`.
    Image,
    /// One glyph of a run: an entry in the shared bounded glyph atlas.
    Text {
        atlas: Arc<GlyphAtlas>,
        glyph: usize,
    },
    /// Gradient fill. Stops are already sorted/clamped/truncated on the CPU;
    /// the WGSL shader interpolates them in sRGB space.
    Gradient {
        gradient: Arc<Gradient>,
        /// Local-space rect the UVs map back to for gradient geometry.
        local_rect: Rect,
    },
    /// CPU-blurred box-shadow coverage uploaded as an alpha-mask texture.
    Shadow { mask: Arc<RgbaImage> },
    /// Marks the start of a group (offscreen pass). Consumed by
    /// [`build_gpu_passes`]; never emitted as a draw.
    GroupBegin { opacity: f32 },
    /// Marks the end of a group and carries the clip active at pop time.
    /// Consumed by [`build_gpu_passes`]; never emitted as a draw.
    GroupEnd { opacity: f32 },
    /// Synthetic full-surface quad that composites a finished group texture
    /// into its parent with group opacity.
    GroupComposite { group: usize },
}

/// One GPU draw primitive: an axis-aligned quad in device pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuQuad {
    /// Device-space geometry (CSS pixels from the display list, mapped through
    /// the current transform).
    pub rect: Rect,
    /// Straight (non-premultiplied) source colour.
    pub color: Color,
    /// Source image for an [`GpuQuadKind::Image`] or [`GpuQuadKind::Shadow`]
    /// quad. Text uses the atlas in its kind instead; `None` for solids.
    pub image: Option<Arc<RgbaImage>>,
    /// Source sampling filter for a textured quad.
    pub filter: ImageFilter,
    /// Source alpha of this command only (command opacity). Group opacity is
    /// applied at composite time, never multiplied into individual draws.
    pub alpha: f32,
    /// Active scissor in device pixels (all clips intersected, clamped to the
    /// surface), or `None` when there is no clip.
    pub scissor: Option<PixelRect>,
    /// Normalized `(u0, v0, u1, v1)` sub-rect of the source texture, or `None`
    /// to use the whole texture.
    pub uv: Option<(f32, f32, f32, f32)>,
    /// What this quad draws.
    pub kind: GpuQuadKind,
}

impl GpuQuad {
    /// A solid-colour quad helper, useful when implementing a custom sink.
    pub fn solid(rect: Rect, color: Color, alpha: f32, scissor: Option<PixelRect>) -> Self {
        Self {
            rect,
            // Source alpha is carried in `alpha` (the shader reads the
            // vertex alpha), so fold the colour's own alpha into it.
            color: Color { a: 255, ..color },
            image: None,
            filter: ImageFilter::Nearest,
            alpha: (alpha * color.a as f32 / 255.0).clamp(0.0, 1.0),
            scissor,
            uv: None,
            kind: GpuQuadKind::Solid,
        }
    }

    /// Whether this quad samples a texture.
    pub fn is_textured(&self) -> bool {
        matches!(
            self.kind,
            GpuQuadKind::Image
                | GpuQuadKind::Text { .. }
                | GpuQuadKind::Shadow { .. }
                | GpuQuadKind::GroupComposite { .. }
        )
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

/// Font context for the GPU text path. `None` means no text shaping/rasterizing
/// is configured, so `DrawText` is skipped (never faked with blank pixels).
#[derive(Clone, Copy)]
pub struct FontContext<'a> {
    pub book: &'a FontBook,
    pub style: &'a TextStyle,
}

/// Replays `list` into `sink` for a surface of `width` × `height` pixels, with
/// no font engine configured.
pub fn translate_display_list<S: QuadSink + ?Sized>(
    list: &DisplayList,
    width: u32,
    height: u32,
    sink: &mut S,
) {
    translate_display_list_with_fonts(list, width, height, None, sink);
}

/// Font-aware lowering. Text uses CPU coverage masks from `gudea-font`
/// uploaded as a bounded glyph atlas; gradients/shadows are prepared on the
/// CPU and sampled on the GPU.
pub fn translate_display_list_with_fonts<'f, S: QuadSink + ?Sized>(
    list: &DisplayList,
    width: u32,
    height: u32,
    fonts: Option<FontContext<'f>>,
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
        atlas: Arc::new(GlyphAtlas::new()),
        fonts,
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

/// Font-aware convenience wrapper.
pub fn translate_to_quads_with_fonts<'f>(
    list: &DisplayList,
    width: u32,
    height: u32,
    fonts: Option<FontContext<'f>>,
) -> Vec<GpuQuad> {
    let mut quads = Vec::new();
    translate_display_list_with_fonts(list, width, height, fonts, &mut quads);
    quads
}

struct Translator<'a, 'f, S: QuadSink + ?Sized> {
    sink: &'a mut S,
    width: u32,
    height: u32,
    clips: Vec<Rect>,
    layers: Vec<f32>,
    transforms: Vec<Transform>,
    ctm: Transform,
    atlas: Arc<GlyphAtlas>,
    fonts: Option<FontContext<'f>>,
}

impl<S: QuadSink + ?Sized> Translator<'_, '_, S> {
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

    fn map_rect(&self, rect: Rect) -> Rect {
        if self.ctm.is_identity() {
            rect
        } else {
            // Documented approximation: axis-aligned bounding box of the
            // transformed corners; no perspective transforms are supported.
            self.ctm.map_rect(rect)
        }
    }

    /// Emits a solid quad, skipping degenerate geometry.
    fn solid(&mut self, rect: Rect, color: Color, extra_alpha: f32) {
        let rect = self.map_rect(rect);
        if !usable(rect) {
            return;
        }
        let scissor = self.scissor();
        if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
            return;
        }
        let quad = GpuQuad::solid(rect, color, extra_alpha, scissor);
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
                let rect = self.map_rect(*rect);
                if !usable(rect) {
                    return;
                }
                let scissor = self.scissor();
                if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
                    return;
                }
                let quad = GpuQuad {
                    rect,
                    color: WHITE,
                    image: Some(Arc::clone(image)),
                    filter: *filter,
                    alpha: opacity.clamp(0.0, 1.0),
                    scissor,
                    uv: None,
                    kind: GpuQuadKind::Image,
                };
                self.sink.draw_quad(&quad);
            }
            DisplayCommand::DrawText {
                x,
                y,
                text,
                font_size,
                color,
            } => self.draw_text(*x, *y, text, *font_size, *color),
            DisplayCommand::FillGradient {
                rect,
                gradient,
                opacity,
            } => {
                let local_rect = *rect;
                let rect = self.map_rect(local_rect);
                if !usable(rect) || opacity <= &0.0 {
                    return;
                }
                let scissor = self.scissor();
                if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
                    return;
                }
                let quad = GpuQuad {
                    rect,
                    color: WHITE,
                    image: None,
                    filter: ImageFilter::Nearest,
                    alpha: opacity.clamp(0.0, 1.0),
                    scissor,
                    uv: None,
                    kind: GpuQuadKind::Gradient {
                        gradient: Arc::new(normalized_gradient(gradient)),
                        local_rect,
                    },
                };
                self.sink.draw_quad(&quad);
            }
            DisplayCommand::DrawShadow {
                rect,
                offset,
                blur,
                spread,
                color,
            } => {
                if color.a == 0 {
                    return;
                }
                let Some(inv) = self.ctm.inverse() else {
                    return;
                };
                let Some(mask) = shadow_mask(
                    ShadowSpec {
                        rect: *rect,
                        offset: *offset,
                        blur: *blur,
                        spread: *spread,
                    },
                    TransformContext {
                        ctm: self.ctm,
                        inv,
                        clip: None,
                    },
                    self.width as usize,
                    self.height as usize,
                ) else {
                    return;
                };
                // The mask is already in device space and clipped to the
                // surface by the CPU helper; apply the active clip as a
                // scissor so nested clips still stack correctly.
                let scissor = self.scissor();
                if matches!(scissor, Some(s) if s.width == 0 || s.height == 0) {
                    return;
                }
                let quad = GpuQuad {
                    rect: mask.rect,
                    // The shadow colour's own alpha is applied as the source
                    // alpha; the mask texture supplies the blurred coverage.
                    color: Color {
                        r: color.r,
                        g: color.g,
                        b: color.b,
                        a: 255,
                    },
                    image: Some(Arc::clone(&mask.image)),
                    filter: ImageFilter::Nearest,
                    alpha: color.a as f32 / 255.0,
                    scissor,
                    uv: None,
                    kind: GpuQuadKind::Shadow {
                        mask: Arc::clone(&mask.image),
                    },
                };
                self.sink.draw_quad(&quad);
            }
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
                let opacity = opacity.clamp(0.0, 1.0);
                self.layers.push(opacity);
                let quad = GpuQuad {
                    rect: Rect::new(0.0, 0.0, self.width as f32, self.height as f32),
                    color: Color::TRANSPARENT,
                    image: None,
                    filter: ImageFilter::Nearest,
                    alpha: opacity,
                    scissor: self.scissor(),
                    uv: None,
                    kind: GpuQuadKind::GroupBegin { opacity },
                };
                self.sink.draw_quad(&quad);
            }
            DisplayCommand::PopLayer => {
                if let Some(opacity) = self.layers.pop() {
                    let quad = GpuQuad {
                        rect: Rect::new(0.0, 0.0, self.width as f32, self.height as f32),
                        color: Color::TRANSPARENT,
                        image: None,
                        filter: ImageFilter::Nearest,
                        alpha: opacity,
                        // Software composites the layer with the clip active
                        // at pop time, so the composite quad carries it.
                        scissor: self.scissor(),
                        uv: None,
                        kind: GpuQuadKind::GroupEnd { opacity },
                    };
                    self.sink.draw_quad(&quad);
                }
            }
        }
    }

    /// CPU text path: shape with rustybuzz, rasterize coverage masks with
    /// skrifa (via `gudea-font`), then pack them into the bounded atlas.
    fn draw_text(&mut self, x: f32, y: f32, text: &str, font_size: f32, color: Color) {
        if color.a == 0 || !font_size.is_finite() || font_size <= 0.0 {
            return;
        }
        let Some(fonts) = self.fonts else {
            return;
        };
        let Some(face) = fonts.book.select(
            &fonts.style.family,
            font_size,
            fonts.style.weight,
            fonts.style.italic,
        ) else {
            return;
        };
        let shaped = fonts.book.shape(&face, text);
        let baseline = y + face.info().ascender_px(font_size);
        let face_id = face.info().face_id;
        let qsize = quantize_glyph_size(font_size);
        let mut pen = x;
        let mut placed = Vec::new();
        for glyph in &shaped {
            let gx = pen + glyph.x_offset;
            let gy = baseline - glyph.y_offset;
            if let Some(mask) = fonts.book.glyph_mask(&face, glyph.glyph_id, font_size) {
                if !mask.is_empty() {
                    let local = Rect::new(
                        gx + mask.left,
                        gy + mask.top,
                        mask.width as f32,
                        mask.height as f32,
                    );
                    placed.push(PlacedGlyph {
                        key: (face_id, qsize, glyph.glyph_id),
                        mask,
                        rect: self.map_rect(local),
                    });
                }
            }
            pen += glyph.x_advance;
        }
        let scissor = self.scissor();
        lower_glyphs(&placed, &self.atlas, color, 1.0, scissor, self.sink);
    }
}

/// Sorts stops by offset, clamps offsets to `[0, 1]` and truncates to the
/// shader's bounded stop count. Degenerate/NaN offsets compare as equal.
fn normalized_gradient(gradient: &Gradient) -> Gradient {
    let normalize = |stops: &[ColorStop]| -> Vec<ColorStop> {
        let mut v: Vec<ColorStop> = stops
            .iter()
            .filter(|s| s.offset.is_finite())
            .map(|s| ColorStop {
                offset: s.offset.clamp(0.0, 1.0),
                color: s.color,
            })
            .collect();
        v.sort_by(|a, b| {
            a.offset
                .partial_cmp(&b.offset)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v.truncate(MAX_GRADIENT_STOPS);
        v
    };
    match gradient {
        Gradient::Linear(g) => Gradient::Linear(LinearGradient {
            start: g.start,
            end: g.end,
            stops: normalize(&g.stops),
        }),
        Gradient::Radial(g) => Gradient::Radial(RadialGradient {
            center: g.center,
            radius: g.radius,
            stops: normalize(&g.stops),
        }),
    }
}

/// A node in the group tree. Groups own their children because they render to
/// a separate offscreen target before being composited with group opacity.
#[derive(Debug, Clone, PartialEq)]
pub enum GpuNode {
    Draw(GpuQuad),
    Group {
        opacity: f32,
        end_scissor: Option<PixelRect>,
        children: Vec<GpuNode>,
    },
}

/// Pairs [`GpuQuadKind::GroupBegin`] / `GroupEnd` markers into a tree.
/// Unbalanced markers are flattened into their parent rather than faked.
pub fn group_quads(quads: &[GpuQuad]) -> Vec<GpuNode> {
    let mut stack: Vec<(f32, Vec<GpuNode>)> = Vec::new();
    let mut root = Vec::new();
    for quad in quads {
        match &quad.kind {
            GpuQuadKind::GroupBegin { opacity } => stack.push((*opacity, Vec::new())),
            GpuQuadKind::GroupEnd { opacity } => {
                let Some((_, children)) = stack.pop() else {
                    continue;
                };
                let node = GpuNode::Group {
                    opacity: *opacity,
                    end_scissor: quad.scissor,
                    children,
                };
                if let Some((_, parent)) = stack.last_mut() {
                    parent.push(node);
                } else {
                    root.push(node);
                }
            }
            _ => {
                let node = GpuNode::Draw(quad.clone());
                if let Some((_, children)) = stack.last_mut() {
                    children.push(node);
                } else {
                    root.push(node);
                }
            }
        }
    }
    while let Some((_, children)) = stack.pop() {
        root.extend(children);
    }
    root
}

/// One draw inside a pass, with its fixed slice of the shared vertex buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuDraw {
    pub quad: GpuQuad,
    pub vertex_start: u32,
}

/// One render pass: a target (0 = main, `1..` = group offscreen textures),
/// whether it clears on load, and the ordered draws inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuPass {
    pub target: usize,
    pub clear: bool,
    pub draws: Vec<GpuDraw>,
}

/// A fully planned frame: passes in submission order and the number of
/// offscreen group textures the backend must allocate.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuFrame {
    pub passes: Vec<GpuPass>,
    pub group_count: usize,
}

/// Lowers group markers into an explicit, testable pass plan.
pub fn build_gpu_passes(quads: &[GpuQuad], width: u32, height: u32) -> GpuFrame {
    let nodes = group_quads(quads);
    let mut builder = PassBuilder {
        passes: Vec::new(),
        initialized: vec![false],
        next_group: 1,
        vertex_cursor: 0,
        width,
        height,
    };
    builder.emit(&nodes, 0);
    GpuFrame {
        passes: builder.passes,
        group_count: builder.next_group - 1,
    }
}

struct PassBuilder {
    passes: Vec<GpuPass>,
    initialized: Vec<bool>,
    next_group: usize,
    vertex_cursor: u32,
    width: u32,
    height: u32,
}

impl PassBuilder {
    fn new_pass(&mut self, target: usize) -> usize {
        let clear = !self.initialized[target];
        self.initialized[target] = true;
        self.passes.push(GpuPass {
            target,
            clear,
            draws: Vec::new(),
        });
        self.passes.len() - 1
    }

    fn emit(&mut self, nodes: &[GpuNode], target: usize) {
        let mut current = self.new_pass(target);
        for node in nodes {
            match node {
                GpuNode::Draw(quad) => {
                    self.passes[current].draws.push(GpuDraw {
                        quad: quad.clone(),
                        vertex_start: self.vertex_cursor,
                    });
                    self.vertex_cursor += 6;
                }
                GpuNode::Group {
                    opacity,
                    end_scissor,
                    children,
                } => {
                    let group = self.next_group;
                    self.next_group += 1;
                    self.initialized.push(false);
                    self.emit(children, group);

                    let composite_pass = self.new_pass(target);
                    let quad = GpuQuad {
                        rect: Rect::new(0.0, 0.0, self.width as f32, self.height as f32),
                        color: Color {
                            r: 255,
                            g: 255,
                            b: 255,
                            a: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                        },
                        image: None,
                        filter: ImageFilter::Nearest,
                        alpha: opacity.clamp(0.0, 1.0),
                        scissor: *end_scissor,
                        uv: None,
                        kind: GpuQuadKind::GroupComposite { group },
                    };
                    self.passes[composite_pass].draws.push(GpuDraw {
                        quad,
                        vertex_start: self.vertex_cursor,
                    });
                    self.vertex_cursor += 6;
                    current = self.new_pass(target);
                }
            }
        }
    }
}
