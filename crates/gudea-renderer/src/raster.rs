//! The software rasterizer: the deterministic reference back end.
//!
//! * [`Canvas`] — an RGBA32 pixel surface (`Vec<u8>`, straight
//!   non-premultiplied alpha, row-major).
//! * [`Rasterizer`] — replays a [`DisplayList`](crate::DisplayList) with
//!   src-over alpha blending ([`src_over`]), a clip stack (intersection
//!   semantics) and group-opacity layers (offscreen compositing).
//! * Text drawing: real fonts via [`gudea_font`] when a [`FontBook`] is
//!   configured ([`Rasterizer::with_fonts`]), otherwise the explicit 5×7
//!   bitmap fallback ([`crate::font`]). Both paths composite through the same
//!   src-over blend.
//!
//! Sampling: pixel `(px, py)` is covered when its centre
//! `(px + 0.5, py + 0.5)` lies inside the half-open rect
//! `[x, x + width) × [y, y + height)`; clips use the same rule.
//!
//! Blending arithmetic is `f64` and rounded to the nearest `u8` at the
//! pixel boundary, so output is bit-identical everywhere. Bitmap-fallback
//! text is bi-level; system-font text has 8-bit grayscale coverage from 4×4
//! supersampling. Rendering is a simple reference implementation —
//! performance work is **Planned** alongside the GPU (wgpu) back end.
//!
//! Image draws sample the source with either nearest-neighbour or bilinear
//! filtering, then use the same straight-alpha src-over arithmetic as rects
//! (with `opacity`), clipped by the current clip stack and confined to layers.
//!
//! ## Paint effects
//! * **Gradients** ([`Canvas::fill_gradient`]): linear/radial parameter is
//!   computed from each pixel's centre and the stop list is sampled with
//!   **sRGB-space (gamma-encoded) channel interpolation**. This is a
//!   documented limitation: it is neither linear-light nor premultiplied-sRGB
//!   interpolation as CSS specifies, but it is deterministic.
//! * **Box shadows** ([`Canvas::draw_shadow`]): the shadow rect (expanded by
//!   `spread`, moved by `offset`) is rasterized to an alpha mask, blurred with
//!   a **separable box blur** (one horizontal and one vertical integer
//!   sliding-window average, half-up rounding, clamped edges), then
//!   composited in the shadow colour. Box blur is a deterministic
//!   approximation of a Gaussian, not a true Gaussian.
//! * **Transforms** ([`crate::Transform`], [`Rasterizer::execute`]): a
//!   depth-bounded [`MAX_TRANSFORM_STACK`] of affine transforms maps local
//!   geometry to device space. Drawing inverse-maps each device pixel centre
//!   to local coordinates (via [`Transform::map_point_inverse`]) so rotation
//!   and scale need no polygon fill. The same inverse is the groundwork for
//!   future hit-testing; no hit-testing exists yet. Clip rects are
//!   device-space and are not transformed.
//!
//! **Implemented and tested** (see `src/tests/`): everything above.
//! **Planned**: antialiasing, gamma-correct blending/interpolation, subpixel
//! text, true Gaussian shadows, GPU back end.

use std::sync::Arc;

use gudea_engine::style::Color;
use gudea_layout::Rect;

use crate::display_list::{
    ColorStop, DisplayList, Gradient, ImageFilter, LinearGradient, RadialGradient, Transform,
};
use crate::font;
use crate::image::RgbaImage;
use gudea_font::{CoverageMask, FontBook, TextStyle};

/// Straight-alpha src-over blend of `src` onto `dst`.
///
/// `out_a = sa + da·(1 − sa)`; `out_c = (src_c·sa + dst_c·da·(1 − sa)) /
/// out_a`, with `sa = src.a / 255`, `da = dst.a / 255`. Results round to
/// the nearest `u8` (`f64::round`, halves away from zero) — deterministic
/// across platforms.
pub fn src_over(dst: Color, src: Color) -> Color {
    blend(dst, src, 1.0)
}

/// [`src_over`] with the source alpha multiplied by `opacity`
/// (`0.0`–`1.0`) — the primitive used for layer compositing.
fn blend(dst: Color, src: Color, opacity: f64) -> Color {
    let sa = src.a as f64 / 255.0 * opacity;
    let da = dst.a as f64 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let ch = |s: u8, d: u8| -> u8 {
        let v = (s as f64 * sa + d as f64 * da * (1.0 - sa)) / out_a;
        v.round().clamp(0.0, 255.0) as u8
    };
    Color {
        r: ch(src.r, dst.r),
        g: ch(src.g, dst.g),
        b: ch(src.b, dst.b),
        a: (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

/// Maps a float rect to pixel index bounds under pixel-centre sampling:
/// pixel `p` is covered iff `p + 0.5 ∈ [lo, hi)`, i.e. `p` ranges over
/// `[ceil(lo − 0.5), ceil(hi − 0.5))`, clamped to the canvas.
fn pixel_bounds(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    let idx = |lo: f32, hi: f32, n: usize| -> (usize, usize) {
        let a = (lo - 0.5).ceil().max(0.0) as usize;
        let b = (hi - 0.5).ceil().clamp(0.0, n as f32) as usize;
        (a, b)
    };
    let (xa, xb) = idx(x0, x1, width);
    let (ya, yb) = idx(y0, y1, height);
    (xa, ya, xb, yb)
}

/// Intersects a pixel-index rectangle with an optional device-space clip,
/// both already clamped to the canvas by [`pixel_bounds`].
fn intersect_pixel_bounds(
    base: (usize, usize, usize, usize),
    clip: Option<Rect>,
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    match clip {
        None => base,
        Some(c) => {
            let cb = pixel_bounds(c.x, c.y, c.right(), c.bottom(), width, height);
            (
                base.0.max(cb.0),
                base.1.max(cb.1),
                base.2.min(cb.2),
                base.3.min(cb.3),
            )
        }
    }
}

/// Sorts gradient stops by offset (stable) and clamps each offset into
/// `[0, 1]`. Computed once per draw command, not per pixel.
fn normalized_stops(stops: &[ColorStop]) -> Vec<ColorStop> {
    let mut v: Vec<ColorStop> = stops
        .iter()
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
    v
}

/// Samples a *normalized* stop list at parameter `t`.
///
/// Channels (including alpha) are interpolated in gamma-encoded **sRGB**
/// space as plain `u8`-scale floats and rounded half away from zero. This is
/// intentionally not linear-light / premultiplied-sRGB interpolation (the
/// documented gamma limitation); it keeps output deterministic and easy to
/// reason about.
fn sample_stops(stops: &[ColorStop], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let t = (t as f64).clamp(0.0, 1.0);
    let first = stops[0];
    if t <= first.offset as f64 {
        return first.color;
    }
    let last_idx = stops.len() - 1;
    let last = stops[last_idx];
    if t >= last.offset as f64 {
        return last.color;
    }
    for i in 0..last_idx {
        let a = stops[i];
        let b = stops[i + 1];
        let o0 = a.offset as f64;
        let o1 = b.offset as f64;
        if t <= o1 {
            let f = if o1 <= o0 { 0.0 } else { (t - o0) / (o1 - o0) };
            let lerp = |x: u8, y: u8| -> u8 {
                (x as f64 + (y as f64 - x as f64) * f)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            return Color {
                r: lerp(a.color.r, b.color.r),
                g: lerp(a.color.g, b.color.g),
                b: lerp(a.color.b, b.color.b),
                a: lerp(a.color.a, b.color.a),
            };
        }
    }
    last.color
}

/// Gradient parameter for a linear gradient at local point `(x, y)`: the
/// projection onto the `start → end` line. A degenerate line yields `0.0`
/// (the first stop's colour).
fn linear_t(g: &LinearGradient, x: f32, y: f32) -> f32 {
    let dx = g.end.0 - g.start.0;
    let dy = g.end.1 - g.start.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return 0.0;
    }
    ((x - g.start.0) * dx + (y - g.start.1) * dy) / len2
}

/// Gradient parameter for a radial gradient: distance from the centre over
/// `radius`. A non-positive radius yields `0.0` (the first stop's colour).
fn radial_t(g: &RadialGradient, x: f32, y: f32) -> f32 {
    if g.radius <= 0.0 {
        return 0.0;
    }
    let dx = x - g.center.0;
    let dy = y - g.center.1;
    (((dx * dx + dy * dy) as f64).sqrt() as f32) / g.radius
}

/// Deterministic separable box blur of the alpha channel: one horizontal
/// pass and one vertical pass. Each output pixel is the integer average of
/// the clamped `[p − radius, p + radius]` window, rounded half up. Two
/// box passes are a cheap, deterministic approximation of a Gaussian blur.
fn box_blur_alpha(src: &Canvas, radius: usize) -> Canvas {
    let (w, h) = (src.width, src.height);
    let mut tmp = Canvas::new(w, h);
    for y in 0..h {
        let mut prefix = Vec::with_capacity(w + 1);
        prefix.push(0u64);
        for x in 0..w {
            prefix.push(prefix[x] + src.pixels[(y * w + x) * 4 + 3] as u64);
        }
        for x in 0..w {
            let lo = x.saturating_sub(radius);
            let hi = (x + radius + 1).min(w);
            let sum = prefix[hi] - prefix[lo];
            let count = (hi - lo) as u64;
            tmp.pixels[(y * w + x) * 4 + 3] = ((sum + count / 2) / count) as u8;
        }
    }
    let mut out = Canvas::new(w, h);
    for x in 0..w {
        let mut prefix = Vec::with_capacity(h + 1);
        prefix.push(0u64);
        for y in 0..h {
            prefix.push(prefix[y] + tmp.pixels[(y * w + x) * 4 + 3] as u64);
        }
        for y in 0..h {
            let lo = y.saturating_sub(radius);
            let hi = (y + radius + 1).min(h);
            let sum = prefix[hi] - prefix[lo];
            let count = (hi - lo) as u64;
            out.pixels[(y * w + x) * 4 + 3] = ((sum + count / 2) / count) as u8;
        }
    }
    out
}

/// A CPU-generated box-shadow coverage mask, cropped to the device pixels it
/// can affect. `image` is straight RGBA8 with RGB = 255 and A = the blurred
/// coverage. The GPU back end uploads this as an alpha-mask texture; the blur
/// itself is still the deterministic CPU box blur above, never a GPU blur.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowMask {
    /// Device-space, pixel-aligned rectangle that `image` maps to.
    pub rect: Rect,
    /// Coverage image with white RGB and box-blurred alpha.
    pub image: Arc<RgbaImage>,
}

/// The active transform + clip a draw is performed under: the forward CTM,
/// its inverse (for inverse-mapping device pixels back to local space), and
/// the device-space clip rect (`None` = unclipped). The three always travel
/// together, so they are bundled rather than passed as separate arguments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformContext {
    /// Forward current transform (local → device).
    pub ctm: Transform,
    /// Inverse of `ctm` (device → local); must satisfy `ctm.concat(inv)` ≈ I.
    pub inv: Transform,
    /// Device-space clip rect, or `None` for no clipping.
    pub clip: Option<Rect>,
}

/// Box-shadow geometry shared by [`Canvas::draw_shadow`] and [`shadow_mask`]:
/// the source rect, its offset/spread, and the blur radius (CSS px, before
/// the internal halving).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowSpec {
    /// The box the shadow is cast from (local coordinates).
    pub rect: Rect,
    /// Shadow offset (`offset-x`, `offset-y`).
    pub offset: (f32, f32),
    /// Blur radius; `0` or negative means a hard-edged shadow.
    pub blur: f32,
    /// Spread radius expanding the shadow rect on every side.
    pub spread: f32,
}

/// Shared mask + box-blur step for [`Canvas::draw_shadow`] and [`shadow_mask`].
/// Returns the blurred full-surface canvas plus the pixel bounds that can be
/// covered by the blur (already intersected with `clip`).
fn shadow_blur_canvas(
    spec: ShadowSpec,
    ctx: TransformContext,
    width: usize,
    height: usize,
) -> Option<(Canvas, (usize, usize, usize, usize))> {
    let ShadowSpec {
        rect,
        offset,
        blur,
        spread,
    } = spec;
    let TransformContext { ctm, inv, clip } = ctx;
    let shadow_rect = Rect::new(
        rect.x - spread + offset.0,
        rect.y - spread + offset.1,
        rect.width + 2.0 * spread,
        rect.height + 2.0 * spread,
    );
    if !shadow_rect.width.is_finite()
        || !shadow_rect.height.is_finite()
        || shadow_rect.width <= 0.0
        || shadow_rect.height <= 0.0
    {
        return None;
    }

    let dev = ctm.map_rect(shadow_rect);
    let core = pixel_bounds(dev.x, dev.y, dev.right(), dev.bottom(), width, height);
    let mut mask = Canvas::new(width, height);
    let (mxa, mya, mxb, myb) = intersect_pixel_bounds(core, clip, width, height);
    for y in mya..myb {
        for x in mxa..mxb {
            let (lx, ly) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
            if lx >= shadow_rect.x
                && lx < shadow_rect.right()
                && ly >= shadow_rect.y
                && ly < shadow_rect.bottom()
            {
                mask.pixels[(y * width + x) * 4 + 3] = 255;
            }
        }
    }

    let radius = if blur.is_finite() && blur > 0.0 {
        (blur * 0.5).round().max(0.0) as usize
    } else {
        0
    };
    let blurred = if radius == 0 {
        mask
    } else {
        box_blur_alpha(&mask, radius)
    };

    let extent = radius as f32 + 1.0;
    let spread_bounds = pixel_bounds(
        dev.x - extent,
        dev.y - extent,
        dev.right() + extent,
        dev.bottom() + extent,
        width,
        height,
    );
    Some((
        blurred,
        intersect_pixel_bounds(spread_bounds, clip, width, height),
    ))
}

/// Builds the CPU box-blurred shadow coverage as a small RGBA8 mask image.
/// Returns `None` when the shadow is empty or fully clipped. This is the exact
/// same mask the software rasterizer composites, exposed so the GPU back end
/// can upload it as a texture (documented: blur remains CPU-side).
pub fn shadow_mask(
    spec: ShadowSpec,
    ctx: TransformContext,
    width: usize,
    height: usize,
) -> Option<ShadowMask> {
    let (blurred, (xa, ya, xb, yb)) = shadow_blur_canvas(spec, ctx, width, height)?;
    if xa >= xb || ya >= yb {
        return None;
    }
    let (w, h) = (xb - xa, yb - ya);
    let mut image = RgbaImage::new(w as u32, h as u32);
    let mut any = false;
    for y in ya..yb {
        for x in xa..xb {
            let a = blurred.pixels[(y * width + x) * 4 + 3];
            if a != 0 {
                any = true;
            }
            image.put_pixel(
                (x - xa) as u32,
                (y - ya) as u32,
                image::Rgba([255, 255, 255, a]),
            );
        }
    }
    if !any {
        return None;
    }
    Some(ShadowMask {
        rect: Rect::new(xa as f32, ya as f32, w as f32, h as f32),
        image: Arc::new(image),
    })
}

/// An RGBA32 pixel surface (straight alpha, row-major, 4 bytes/pixel).
pub struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    /// A transparent `width` × `height` canvas.
    pub fn new(width: usize, height: usize) -> Canvas {
        Canvas {
            width,
            height,
            pixels: vec![0; width * height * 4],
        }
    }

    /// Canvas width in pixels.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Canvas height in pixels.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Raw RGBA bytes, `width * height * 4` long.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixel at (`x`, `y`), or `None` when out of bounds.
    pub fn pixel(&self, x: usize, y: usize) -> Option<Color> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) * 4;
        Some(Color {
            r: self.pixels[i],
            g: self.pixels[i + 1],
            b: self.pixels[i + 2],
            a: self.pixels[i + 3],
        })
    }

    /// Sets one pixel to `color` without blending (bounds-checked).
    pub fn set_pixel(&mut self, x: usize, y: usize, color: Color) {
        if x < self.width && y < self.height {
            let i = (y * self.width + x) * 4;
            self.pixels[i] = color.r;
            self.pixels[i + 1] = color.g;
            self.pixels[i + 2] = color.b;
            self.pixels[i + 3] = color.a;
        }
    }

    /// Clears the whole canvas to `color` (no clipping).
    pub fn clear(&mut self, color: Color) {
        for px in self.pixels.as_chunks_mut::<4>().0 {
            px[0] = color.r;
            px[1] = color.g;
            px[2] = color.b;
            px[3] = color.a;
        }
    }

    /// Src-over fills `rect`, clipped to `clip` (`None` = no clip).
    pub fn fill_rect(&mut self, rect: Rect, color: Color, clip: Option<Rect>) {
        self.fill_rect_opacity(rect, color, 1.0, clip);
    }

    /// Src-over fill with the source alpha multiplied by `opacity`.
    pub fn fill_rect_opacity(
        &mut self,
        rect: Rect,
        color: Color,
        opacity: f64,
        clip: Option<Rect>,
    ) {
        if rect.width <= 0.0 || rect.height <= 0.0 || color.a == 0 || opacity <= 0.0 {
            return;
        }
        let mut x0 = rect.x;
        let mut y0 = rect.y;
        let mut x1 = rect.right();
        let mut y1 = rect.bottom();
        if let Some(c) = clip {
            x0 = x0.max(c.x);
            y0 = y0.max(c.y);
            x1 = x1.min(c.right());
            y1 = y1.min(c.bottom());
        }
        let (x0, y0, x1, y1) = pixel_bounds(x0, y0, x1, y1, self.width, self.height);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * self.width + x) * 4;
                let dst = Color {
                    r: self.pixels[i],
                    g: self.pixels[i + 1],
                    b: self.pixels[i + 2],
                    a: self.pixels[i + 3],
                };
                let out = blend(dst, color, opacity);
                self.pixels[i] = out.r;
                self.pixels[i + 1] = out.g;
                self.pixels[i + 2] = out.b;
                self.pixels[i + 3] = out.a;
            }
        }
    }

    /// Composites `src` over `self` with uniform `opacity` (layer pop).
    pub fn composite_from(&mut self, src: &Canvas, opacity: f64, clip: Option<Rect>) {
        debug_assert!(src.width == self.width && src.height == self.height);
        let mut x0 = 0usize;
        let mut y0 = 0usize;
        let mut x1 = self.width;
        let mut y1 = self.height;
        if let Some(c) = clip {
            let b = pixel_bounds(c.x, c.y, c.right(), c.bottom(), self.width, self.height);
            x0 = b.0;
            y0 = b.1;
            x1 = b.2;
            y1 = b.3;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let si = (y * src.width + x) * 4;
                let a = src.pixels[si + 3];
                if a == 0 {
                    continue;
                }
                let dst_i = (y * self.width + x) * 4;
                let dst = Color {
                    r: self.pixels[dst_i],
                    g: self.pixels[dst_i + 1],
                    b: self.pixels[dst_i + 2],
                    a: self.pixels[dst_i + 3],
                };
                let src_c = Color {
                    r: src.pixels[si],
                    g: src.pixels[si + 1],
                    b: src.pixels[si + 2],
                    a,
                };
                let out = blend(dst, src_c, opacity);
                self.pixels[dst_i] = out.r;
                self.pixels[dst_i + 1] = out.g;
                self.pixels[dst_i + 2] = out.b;
                self.pixels[dst_i + 3] = out.a;
            }
        }
    }

    /// Src-over composites `image` stretched to `rect`, with uniform
    /// `opacity` and an optional clip rect. `filter` selects nearest or
    /// bilinear source sampling. Out-of-range samples are clamped to the
    /// image edge; zero-sized inputs are a no-op.
    pub fn draw_image(
        &mut self,
        rect: Rect,
        image: &RgbaImage,
        opacity: f64,
        filter: ImageFilter,
        clip: Option<Rect>,
    ) {
        let (iw, ih) = image.dimensions();
        if iw == 0 || ih == 0 || rect.width <= 0.0 || rect.height <= 0.0 || opacity <= 0.0 {
            return;
        }
        let mut x0 = rect.x;
        let mut y0 = rect.y;
        let mut x1 = rect.right();
        let mut y1 = rect.bottom();
        if let Some(c) = clip {
            x0 = x0.max(c.x);
            y0 = y0.max(c.y);
            x1 = x1.min(c.right());
            y1 = y1.min(c.bottom());
        }
        let (x0, y0, x1, y1) = pixel_bounds(x0, y0, x1, y1, self.width, self.height);
        let (iwf, ihf) = (iw as f64, ih as f64);
        for y in y0..y1 {
            let v = (y as f64 + 0.5 - rect.y as f64) / rect.height as f64 * ihf;
            for x in x0..x1 {
                let u = (x as f64 + 0.5 - rect.x as f64) / rect.width as f64 * iwf;
                let src = match filter {
                    ImageFilter::Nearest => sample_nearest(image, u, v),
                    ImageFilter::Bilinear => sample_bilinear(image, u, v),
                };
                if src.a == 0 {
                    continue;
                }
                let i = (y * self.width + x) * 4;
                let dst = Color {
                    r: self.pixels[i],
                    g: self.pixels[i + 1],
                    b: self.pixels[i + 2],
                    a: self.pixels[i + 3],
                };
                let out = blend(dst, src, opacity);
                self.pixels[i] = out.r;
                self.pixels[i + 1] = out.g;
                self.pixels[i + 2] = out.b;
                self.pixels[i + 3] = out.a;
            }
        }
    }

    /// Fills the device pixels whose centre inverse-maps inside `local_rect`
    /// (pixel-centre coverage, half-open rect). `ctm` maps local → device;
    /// `inv` is its inverse. `clip` is device-space. When `ctm` is identity
    /// this coincides with [`Self::fill_rect_opacity`].
    pub fn fill_rect_transformed(
        &mut self,
        local_rect: Rect,
        color: Color,
        opacity: f64,
        ctm: Transform,
        inv: Transform,
        clip: Option<Rect>,
    ) {
        if color.a == 0 || opacity <= 0.0 || local_rect.width <= 0.0 || local_rect.height <= 0.0 {
            return;
        }
        let dev = ctm.map_rect(local_rect);
        let bounds = pixel_bounds(
            dev.x,
            dev.y,
            dev.right(),
            dev.bottom(),
            self.width,
            self.height,
        );
        let (xa, ya, xb, yb) = intersect_pixel_bounds(bounds, clip, self.width, self.height);
        for y in ya..yb {
            for x in xa..xb {
                let (lx, ly) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
                if lx >= local_rect.x
                    && lx < local_rect.right()
                    && ly >= local_rect.y
                    && ly < local_rect.bottom()
                {
                    self.blend_at(x, y, color, opacity);
                }
            }
        }
    }

    /// Fills `rect` with a gradient, inverse-mapping pixel centres to local
    /// space so the gradient geometry follows the active transform. Stops are
    /// sorted once; interpolation is in sRGB space (documented limitation).
    pub fn fill_gradient(
        &mut self,
        rect: Rect,
        gradient: &Gradient,
        opacity: f64,
        ctm: Transform,
        inv: Transform,
        clip: Option<Rect>,
    ) {
        if opacity <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let stops = match gradient {
            Gradient::Linear(g) => normalized_stops(&g.stops),
            Gradient::Radial(g) => normalized_stops(&g.stops),
        };
        if stops.is_empty() {
            return;
        }
        let dev = ctm.map_rect(rect);
        let bounds = pixel_bounds(
            dev.x,
            dev.y,
            dev.right(),
            dev.bottom(),
            self.width,
            self.height,
        );
        let (xa, ya, xb, yb) = intersect_pixel_bounds(bounds, clip, self.width, self.height);
        for y in ya..yb {
            for x in xa..xb {
                let (lx, ly) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
                if lx < rect.x || lx >= rect.right() || ly < rect.y || ly >= rect.bottom() {
                    continue;
                }
                let t = match gradient {
                    Gradient::Linear(g) => linear_t(g, lx, ly),
                    Gradient::Radial(g) => radial_t(g, lx, ly),
                };
                let c = sample_stops(&stops, t);
                if c.a > 0 {
                    self.blend_at(x, y, c, opacity);
                }
            }
        }
    }

    /// Draws a box shadow: builds an alpha mask of the spread/offset rect
    /// (inverse-mapped through `ctm`/`inv`), applies the separable box blur,
    /// then src-over composites `color` (scaled by its own alpha). `clip` is
    /// device-space and confines the result.
    ///
    /// The mask/blur step is shared with [`shadow_mask`], which the GPU back
    /// end uses to upload the same CPU result as an alpha-mask texture.
    pub fn draw_shadow(&mut self, spec: ShadowSpec, color: Color, ctx: TransformContext) {
        if color.a == 0 {
            return;
        }
        let Some((blurred, (xa, ya, xb, yb))) =
            shadow_blur_canvas(spec, ctx, self.width, self.height)
        else {
            return;
        };
        for y in ya..yb {
            for x in xa..xb {
                let a = blurred.pixels[(y * self.width + x) * 4 + 3];
                if a == 0 {
                    continue;
                }
                let src_a = (a as f64 * color.a as f64 / 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let src = Color {
                    r: color.r,
                    g: color.g,
                    b: color.b,
                    a: src_a,
                };
                self.blend_at(x, y, src, 1.0);
            }
        }
    }

    /// Src-over composites an image stretched to `rect`, sampling local
    /// coordinates obtained by inverse-mapping each device pixel centre.
    /// Used only while a non-identity transform is active; the identity path
    /// uses [`Self::draw_image`].
    pub fn draw_image_transformed(
        &mut self,
        rect: Rect,
        image: &RgbaImage,
        opacity: f64,
        filter: ImageFilter,
        ctx: TransformContext,
    ) {
        let TransformContext { ctm, inv, clip } = ctx;
        let (iw, ih) = image.dimensions();
        if iw == 0 || ih == 0 || rect.width <= 0.0 || rect.height <= 0.0 || opacity <= 0.0 {
            return;
        }
        let dev = ctm.map_rect(rect);
        let bounds = pixel_bounds(
            dev.x,
            dev.y,
            dev.right(),
            dev.bottom(),
            self.width,
            self.height,
        );
        let (xa, ya, xb, yb) = intersect_pixel_bounds(bounds, clip, self.width, self.height);
        let (iwf, ihf) = (iw as f64, ih as f64);
        for y in ya..yb {
            for x in xa..xb {
                let (lx, ly) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
                if lx < rect.x || lx >= rect.right() || ly < rect.y || ly >= rect.bottom() {
                    continue;
                }
                let u = (lx as f64 - rect.x as f64) / rect.width as f64 * iwf;
                let v = (ly as f64 - rect.y as f64) / rect.height as f64 * ihf;
                let src = match filter {
                    ImageFilter::Nearest => sample_nearest(image, u, v),
                    ImageFilter::Bilinear => sample_bilinear(image, u, v),
                };
                if src.a > 0 {
                    self.blend_at(x, y, src, opacity);
                }
            }
        }
    }

    /// Blends one source color at a device pixel without allocating a
    /// temporary [`Color`] in the hot loops above.
    fn blend_at(&mut self, x: usize, y: usize, src: Color, opacity: f64) {
        let i = (y * self.width + x) * 4;
        let dst = Color {
            r: self.pixels[i],
            g: self.pixels[i + 1],
            b: self.pixels[i + 2],
            a: self.pixels[i + 3],
        };
        let out = blend(dst, src, opacity);
        self.pixels[i] = out.r;
        self.pixels[i + 1] = out.g;
        self.pixels[i + 2] = out.b;
        self.pixels[i + 3] = out.a;
    }
}

/// Nearest-neighbour sample at continuous coordinates `(u, v)` in source
/// pixel space (texel centres at integer coordinates), clamped to the edge.
fn sample_nearest(image: &RgbaImage, u: f64, v: f64) -> Color {
    let (w, h) = image.dimensions();
    let sx = u.floor() as i64;
    let sy = v.floor() as i64;
    let sx = sx.clamp(0, w as i64 - 1) as u32;
    let sy = sy.clamp(0, h as i64 - 1) as u32;
    let p = image.get_pixel(sx, sy).0;
    Color {
        r: p[0],
        g: p[1],
        b: p[2],
        a: p[3],
    }
}

/// Bilinear sample at continuous `(u, v)` in "texel centre" coordinates:
/// `u = dest_centre_in_source_pixels - 0.5`. Four taps are clamped to the
/// edge and interpolated in straight RGBA space.
fn sample_bilinear(image: &RgbaImage, u: f64, v: f64) -> Color {
    let (w, h) = image.dimensions();
    let fu = u - 0.5;
    let fv = v - 0.5;
    let x0 = fu.floor();
    let y0 = fv.floor();
    let tx = fu - x0;
    let ty = fv - y0;
    let clamp_x = |v: i64| v.clamp(0, w as i64 - 1) as u32;
    let clamp_y = |v: i64| v.clamp(0, h as i64 - 1) as u32;
    let p00 = image.get_pixel(clamp_x(x0 as i64), clamp_y(y0 as i64)).0;
    let p10 = image
        .get_pixel(clamp_x(x0 as i64 + 1), clamp_y(y0 as i64))
        .0;
    let p01 = image
        .get_pixel(clamp_x(x0 as i64), clamp_y(y0 as i64 + 1))
        .0;
    let p11 = image
        .get_pixel(clamp_x(x0 as i64 + 1), clamp_y(y0 as i64 + 1))
        .0;
    let ch = |i: usize| -> u8 {
        let top = p00[i] as f64 * (1.0 - tx) + p10[i] as f64 * tx;
        let bot = p01[i] as f64 * (1.0 - tx) + p11[i] as f64 * tx;
        (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8
    };
    Color {
        r: ch(0),
        g: ch(1),
        b: ch(2),
        a: ch(3),
    }
}

/// Replays display lists onto a [`Canvas`].
///
/// State during [`Self::execute`]:
/// * **clip stack** — `PushClip` intersects, `PopClip` pops. Drawing is
///   confined to the intersection of all active clips.
/// * **layer stack** — `PushLayer` swaps in a fresh transparent offscreen
///   canvas; `PopLayer` composites it back with the layer opacity applied
///   uniformly to the whole group (CSS group-opacity semantics: overlapping
///   content inside one layer does not double-blend). Nested layers
///   multiply their opacities.
///
/// * **transform stack** — `PushTransform` composes onto the current
///   transform; `PopTransform` restores it. Drawing inverse-maps pixel centres
///   through the composed transform. To bound work and recursion, pushes past
///   [`MAX_TRANSFORM_STACK`] are ignored (the stack simply stops growing).
///   A singular composed transform has no inverse; draw commands issued while
///   one is active are skipped (documented, never a panic).
///
/// Commands are expected to be balanced; unbalanced clip/layer/transform
/// scopes are unwound silently at the end of `execute`.
pub struct Rasterizer {
    canvas: Canvas,
    clip_stack: Vec<Rect>,
    layers: Vec<(Canvas, f64)>,
    transforms: Vec<Transform>,
    /// `None` selects the deterministic bitmap fallback. `Some` carries the
    /// discovered faces and the family/weight/italic request; the `font_size`
    /// of each `DrawText` command still overrides the style's size.
    font_engine: Option<(FontBook, TextStyle)>,
}

/// Maximum depth of the transform state stack. Extra `PushTransform` commands
/// beyond this depth are ignored, bounding both composition work and the
/// effective recursion of nested transforms.
pub const MAX_TRANSFORM_STACK: usize = 16;

impl Rasterizer {
    /// A rasterizer over a transparent `width` × `height` canvas.
    pub fn new(width: usize, height: usize) -> Rasterizer {
        Rasterizer {
            canvas: Canvas::new(width, height),
            clip_stack: Vec::new(),
            layers: Vec::new(),
            transforms: Vec::new(),
            font_engine: None,
        }
    }

    /// A rasterizer over a canvas cleared to `background`.
    pub fn with_background(width: usize, height: usize, background: Color) -> Rasterizer {
        let mut r = Rasterizer::new(width, height);
        r.canvas.clear(background);
        r
    }

    /// A rasterizer that renders text with real fonts from `book` using
    /// `style` (the command's `font_size` overrides `style.size`).
    ///
    /// When `book` has no faces, text transparently falls back to the bitmap
    /// font. Display-list commands are unchanged by this choice.
    pub fn with_fonts(width: usize, height: usize, book: FontBook, style: TextStyle) -> Rasterizer {
        let mut r = Rasterizer::new(width, height);
        r.font_engine = Some((book, style));
        r
    }

    /// Like [`Self::with_background`], but with a configured font engine.
    pub fn with_background_and_fonts(
        width: usize,
        height: usize,
        background: Color,
        book: FontBook,
        style: TextStyle,
    ) -> Rasterizer {
        let mut r = Rasterizer::with_fonts(width, height, book, style);
        r.canvas.clear(background);
        r
    }

    /// Installs (or replaces) the font engine.
    pub fn set_fonts(&mut self, book: FontBook, style: TextStyle) {
        self.font_engine = Some((book, style));
    }

    /// Removes the font engine, restoring the explicit bitmap fallback.
    pub fn clear_fonts(&mut self) {
        self.font_engine = None;
    }

    /// Updates only the family/weight/italic request, keeping the book.
    pub fn set_text_style(&mut self, style: TextStyle) {
        if let Some((_, existing)) = self.font_engine.as_mut() {
            *existing = style;
        }
    }

    /// `true` when a font engine is configured (a configured but empty book
    /// still falls back at draw time).
    pub fn uses_system_fonts(&self) -> bool {
        self.font_engine.is_some()
    }

    /// The configured text style, if any.
    pub fn text_style(&self) -> Option<&TextStyle> {
        self.font_engine.as_ref().map(|(_, s)| s)
    }

    /// The configured font book, if any.
    pub fn font_book(&self) -> Option<&FontBook> {
        self.font_engine.as_ref().map(|(b, _)| b)
    }

    /// Mutable access to the configured font book (for adding faces after
    /// construction), if any.
    pub fn font_book_mut(&mut self) -> Option<&mut FontBook> {
        self.font_engine.as_mut().map(|(b, _)| b)
    }

    /// The current canvas.
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Consumes the rasterizer, returning the finished canvas.
    pub fn into_canvas(self) -> Canvas {
        self.canvas
    }

    /// The intersection of the active clip rects, or `None` when no clip
    /// is active. An empty intersection means nothing draws.
    fn current_clip(&self) -> Option<Rect> {
        let mut clip: Option<Rect> = None;
        for c in &self.clip_stack {
            clip = Some(match clip {
                None => *c,
                Some(cur) => {
                    let x0 = cur.x.max(c.x);
                    let y0 = cur.y.max(c.y);
                    let x1 = cur.right().min(c.right());
                    let y1 = cur.bottom().min(c.bottom());
                    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
                }
            });
        }
        clip
    }

    /// The composed transform mapping local → device coordinates: the
    /// concatenation of every active transform in push order.
    fn current_transform(&self) -> Transform {
        let mut ctm = Transform::IDENTITY;
        for t in &self.transforms {
            ctm = ctm.concat(*t);
        }
        ctm
    }

    /// Fills a rect respecting the current transform. The identity fast path
    /// keeps the original integer-exact behaviour for untransformed lists.
    fn fill_rect_current(&mut self, rect: Rect, color: Color, opacity: f64, clip: Option<Rect>) {
        let ctm = self.current_transform();
        if ctm.is_identity() {
            self.canvas.fill_rect_opacity(rect, color, opacity, clip);
        } else if let Some(inv) = ctm.inverse() {
            self.canvas
                .fill_rect_transformed(rect, color, opacity, ctm, inv, clip);
        }
    }

    /// Replays `list` in order onto the canvas.
    pub fn execute(&mut self, list: &DisplayList) {
        for command in list.commands() {
            match command {
                crate::display_list::DisplayCommand::FillRect { rect, color } => {
                    let clip = self.current_clip();
                    self.fill_rect_current(*rect, *color, 1.0, clip);
                }
                crate::display_list::DisplayCommand::DrawBorder {
                    rect,
                    widths,
                    colors,
                } => {
                    let clip = self.current_clip();
                    self.draw_border(*rect, *widths, *colors, clip);
                }
                crate::display_list::DisplayCommand::DrawText {
                    x,
                    y,
                    text,
                    font_size,
                    color,
                } => {
                    let clip = self.current_clip();
                    self.draw_text(*x, *y, text, *font_size, *color, clip);
                }
                crate::display_list::DisplayCommand::DrawImage {
                    rect,
                    image,
                    opacity,
                    filter,
                } => {
                    let clip = self.current_clip();
                    let opacity = (*opacity as f64).clamp(0.0, 1.0);
                    let ctm = self.current_transform();
                    if ctm.is_identity() {
                        self.canvas.draw_image(*rect, image, opacity, *filter, clip);
                    } else if let Some(inv) = ctm.inverse() {
                        self.canvas.draw_image_transformed(
                            *rect,
                            image,
                            opacity,
                            *filter,
                            TransformContext { ctm, inv, clip },
                        );
                    }
                }
                crate::display_list::DisplayCommand::FillGradient {
                    rect,
                    gradient,
                    opacity,
                } => {
                    let clip = self.current_clip();
                    let ctm = self.current_transform();
                    if let Some(inv) = ctm.inverse() {
                        self.canvas.fill_gradient(
                            *rect,
                            gradient,
                            (*opacity as f64).clamp(0.0, 1.0),
                            ctm,
                            inv,
                            clip,
                        );
                    }
                }
                crate::display_list::DisplayCommand::DrawShadow {
                    rect,
                    offset,
                    blur,
                    spread,
                    color,
                } => {
                    let clip = self.current_clip();
                    let ctm = self.current_transform();
                    if let Some(inv) = ctm.inverse() {
                        self.canvas.draw_shadow(
                            ShadowSpec {
                                rect: *rect,
                                offset: *offset,
                                blur: *blur,
                                spread: *spread,
                            },
                            *color,
                            TransformContext { ctm, inv, clip },
                        );
                    }
                }
                crate::display_list::DisplayCommand::PushTransform { transform } => {
                    if self.transforms.len() < MAX_TRANSFORM_STACK {
                        self.transforms.push(*transform);
                    }
                }
                crate::display_list::DisplayCommand::PopTransform => {
                    self.transforms.pop();
                }
                crate::display_list::DisplayCommand::PushClip { rect } => {
                    self.clip_stack.push(*rect);
                }
                crate::display_list::DisplayCommand::PopClip => {
                    self.clip_stack.pop();
                }
                crate::display_list::DisplayCommand::PushLayer { opacity } => {
                    let opacity = (*opacity as f64).clamp(0.0, 1.0);
                    let (w, h) = (self.canvas.width, self.canvas.height);
                    let parent = std::mem::replace(&mut self.canvas, Canvas::new(w, h));
                    self.layers.push((parent, opacity));
                }
                crate::display_list::DisplayCommand::PopLayer => {
                    if let Some((parent, opacity)) = self.layers.pop() {
                        let mut parent = parent;
                        let clip = self.current_clip();
                        parent.composite_from(&self.canvas, opacity, clip);
                        self.canvas = parent;
                    }
                }
            }
        }
    }

    /// Fills the four border edges of `rect` (top/bottom span the full
    /// width; left/right run between them), each in its own color, clipped
    /// to `clip`. Fully transparent edges are skipped.
    fn draw_border(
        &mut self,
        rect: Rect,
        widths: gudea_engine::style::EdgeF32,
        colors: gudea_engine::style::BorderColors,
        clip: Option<Rect>,
    ) {
        let w = rect.width;
        let h = rect.height;
        let t = widths.top.max(0.0);
        let r = widths.right.max(0.0);
        let b = widths.bottom.max(0.0);
        let l = widths.left.max(0.0);
        let top = Rect::new(rect.x, rect.y, w, t.min(h));
        let bottom = Rect::new(rect.x, rect.bottom() - b.min(h), w, b.min(h));
        let left = Rect::new(
            rect.x,
            rect.y + t.min(h),
            l.min(w),
            (h - t.min(h) - b.min(h)).max(0.0),
        );
        let right = Rect::new(
            rect.right() - r.min(w),
            rect.y + t.min(h),
            r.min(w),
            (h - t.min(h) - b.min(h)).max(0.0),
        );
        if colors.top.a > 0 {
            self.fill_rect_current(top, colors.top, 1.0, clip);
        }
        if colors.bottom.a > 0 {
            self.fill_rect_current(bottom, colors.bottom, 1.0, clip);
        }
        if colors.left.a > 0 {
            self.fill_rect_current(left, colors.left, 1.0, clip);
        }
        if colors.right.a > 0 {
            self.fill_rect_current(right, colors.right, 1.0, clip);
        }
    }

    /// Dispatches a `DrawText` command. Without a configured font engine, or
    /// when the engine cannot serve the run, the bitmap font is the explicit
    /// fallback. Command semantics are identical on both paths.
    fn draw_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        if color.a == 0 {
            return;
        }
        if self.font_engine.is_some() && self.draw_text_system(x, y, text, font_size, color, clip) {
            return;
        }
        self.draw_text_bitmap(x, y, text, font_size, color, clip);
    }

    /// Bitmap fallback: 5×7 glyphs at integer scale `round(font_size / 7)`
    /// (≥ 1), advance 6 × scale, unmapped characters drawn as the tofu box.
    fn draw_text_bitmap(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        let s = font::scale_for(font_size) as f32;
        let mut pen_x = x;
        for c in text.chars() {
            self.draw_bitmap_glyph(c, pen_x, y, s, color, clip);
            pen_x += font::ADVANCE as f32 * s;
        }
    }

    fn draw_bitmap_glyph(
        &mut self,
        c: char,
        x: f32,
        y: f32,
        s: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        let glyph = font::glyph(c);
        for row in 0..font::GLYPH_HEIGHT {
            for col in 0..font::GLYPH_WIDTH {
                if font::pixel(&glyph, col, row) {
                    let px = x + col as f32 * s;
                    let py = y + row as f32 * s;
                    self.fill_rect_current(Rect::new(px, py, s, s), color, 1.0, clip);
                }
            }
        }
    }

    /// Real-font path. Returns `false` when no usable face exists so the
    /// caller falls back to the bitmap font. Individual glyphs without an
    /// outline fall back one character at a time while keeping shaped advances.
    fn draw_text_system(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        font_size: f32,
        color: Color,
        clip: Option<Rect>,
    ) -> bool {
        if !font_size.is_finite() || font_size <= 0.0 {
            return false;
        }
        let mut placed: Vec<(f32, f32, std::sync::Arc<CoverageMask>, Color)> = Vec::new();
        let mut fallback_glyphs: Vec<(f32, f32, char)> = Vec::new();
        {
            // Scope the immutable borrow of the font engine so painting below
            // can mutably borrow the whole rasterizer.
            let (book, style) = self.font_engine.as_ref().expect("checked by caller");
            let family = style.family.clone();
            let face = match book.select(&family, font_size, style.weight, style.italic) {
                Some(face) => face,
                None => return false,
            };
            let shaped = book.shape(&face, text);
            // Display-list `y` is the top of the line box; the baseline is the
            // ascender below it. Shaped y offsets are upward-positive.
            let baseline = y + face.info().ascender_px(font_size);
            let mut pen = x;
            for glyph in shaped {
                let glyph_x = pen + glyph.x_offset;
                let glyph_y = baseline - glyph.y_offset;
                match book.glyph_mask(&face, glyph.glyph_id, font_size) {
                    Some(mask) if !mask.is_empty() => {
                        placed.push((glyph_x + mask.left, glyph_y + mask.top, mask, color));
                    }
                    Some(_) => {} // empty outline (e.g. space): advance only
                    None => {
                        if let Some(c) = text.get(glyph.cluster..).and_then(|s| s.chars().next()) {
                            fallback_glyphs.push((pen, y, c));
                        }
                    }
                }
                pen += glyph.x_advance;
            }
        }
        for (px, py, mask, src) in placed {
            self.draw_coverage(&mask, px, py, src, clip);
        }
        if !fallback_glyphs.is_empty() {
            let s = font::scale_for(font_size) as f32;
            for (px, py, c) in fallback_glyphs {
                self.draw_bitmap_glyph(c, px, py, s, color, clip);
            }
        }
        true
    }

    /// Src-over composites one coverage mask texel at a time, reusing the
    /// existing rect coverage/clip/transform path so behaviour is consistent
    /// with every other draw command.
    fn draw_coverage(
        &mut self,
        mask: &CoverageMask,
        origin_x: f32,
        origin_y: f32,
        color: Color,
        clip: Option<Rect>,
    ) {
        let mut py = 0usize;
        while py < mask.height {
            let mut px = 0usize;
            while px < mask.width {
                let coverage = mask.data[py * mask.width + px];
                if coverage > 0 {
                    let a = ((color.a as u32 * coverage as u32 + 127) / 255) as u8;
                    if a > 0 {
                        let src = Color {
                            r: color.r,
                            g: color.g,
                            b: color.b,
                            a,
                        };
                        self.fill_rect_current(
                            Rect::new(origin_x + px as f32, origin_y + py as f32, 1.0, 1.0),
                            src,
                            1.0,
                            clip,
                        );
                    }
                }
                px += 1;
            }
            py += 1;
        }
    }
}
