//! The software rasterizer: the deterministic reference back end.
//!
//! * [`Canvas`] — an RGBA32 pixel surface (`Vec<u8>`, straight
//!   non-premultiplied alpha, row-major).
//! * [`Rasterizer`] — replays a [`DisplayList`](crate::DisplayList) with
//!   src-over alpha blending ([`src_over`]), a clip stack (intersection
//!   semantics) and group-opacity layers (offscreen compositing).
//! * [`font`](crate::font) text drawing: placeholder 5×7 micro-font,
//!   nearest-neighbour integer scaling.
//!
//! Sampling: pixel `(px, py)` is covered when its centre
//! `(px + 0.5, py + 0.5)` lies inside the half-open rect
//! `[x, x + width) × [y, y + height)`; clips use the same rule.
//!
//! Blending arithmetic is `f64` and rounded to the nearest `u8` at the
//! pixel boundary, so output is bit-identical everywhere. Text is bi-level
//! (no antialiasing). Rendering is a simple reference implementation —
//! performance work is **Planned** alongside the GPU (wgpu) back end.
//!
//! Image draws sample the source with either nearest-neighbour or bilinear
//! filtering, then use the same straight-alpha src-over arithmetic as rects
//! (with `opacity`), clipped by the current clip stack and confined to layers.
//!
//! **Implemented and tested** (see `src/tests/`): everything above.
//! **Planned**: antialiasing, gamma-correct blending, subpixel text,
//! transforms, gradients, GPU back end.

use gudea_engine::style::Color;
use gudea_layout::Rect;

use crate::display_list::{DisplayList, ImageFilter};
use crate::font;
use crate::image::RgbaImage;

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
        for px in self.pixels.chunks_exact_mut(4) {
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
/// Commands are expected to be balanced; unbalanced clip/layer scopes are
/// unwound silently at the end of `execute`.
pub struct Rasterizer {
    canvas: Canvas,
    clip_stack: Vec<Rect>,
    layers: Vec<(Canvas, f64)>,
}

impl Rasterizer {
    /// A rasterizer over a transparent `width` × `height` canvas.
    pub fn new(width: usize, height: usize) -> Rasterizer {
        Rasterizer {
            canvas: Canvas::new(width, height),
            clip_stack: Vec::new(),
            layers: Vec::new(),
        }
    }

    /// A rasterizer over a canvas cleared to `background`.
    pub fn with_background(width: usize, height: usize, background: Color) -> Rasterizer {
        let mut r = Rasterizer::new(width, height);
        r.canvas.clear(background);
        r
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

    /// Replays `list` in order onto the canvas.
    pub fn execute(&mut self, list: &DisplayList) {
        for command in list.commands() {
            match command {
                crate::display_list::DisplayCommand::FillRect { rect, color } => {
                    let clip = self.current_clip();
                    self.canvas.fill_rect(*rect, *color, clip);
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
                    self.canvas.draw_image(
                        *rect,
                        image,
                        (*opacity as f64).clamp(0.0, 1.0),
                        *filter,
                        clip,
                    );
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
            self.canvas.fill_rect(top, colors.top, clip);
        }
        if colors.bottom.a > 0 {
            self.canvas.fill_rect(bottom, colors.bottom, clip);
        }
        if colors.left.a > 0 {
            self.canvas.fill_rect(left, colors.left, clip);
        }
        if colors.right.a > 0 {
            self.canvas.fill_rect(right, colors.right, clip);
        }
    }

    /// Draws `text` at (`x`, `y`) with the placeholder micro-font (see
    /// [`crate::font`]): 5×7 glyphs at integer scale
    /// `round(font_size / 7)` (≥ 1), advance 6 × scale, unmapped
    /// characters drawn as the tofu box.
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
        let scale = font::scale_for(font_size);
        let s = scale as f32;
        let mut pen_x = x;
        for c in text.chars() {
            let glyph = font::glyph(c);
            for row in 0..font::GLYPH_HEIGHT {
                for col in 0..font::GLYPH_WIDTH {
                    if font::pixel(&glyph, col, row) {
                        let px = pen_x + col as f32 * s;
                        let py = y + row as f32 * s;
                        self.canvas.fill_rect(Rect::new(px, py, s, s), color, clip);
                    }
                }
            }
            pen_x += font::ADVANCE as f32 * s;
        }
    }
}
