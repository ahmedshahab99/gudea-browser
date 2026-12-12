//! # gudea-renderer
//!
//! GUDEA's rendering pipeline: display-list construction from laid-out,
//! styled boxes ([`builder`]), a deterministic software rasterizer (the
//! reference back end, [`raster`]), real font rendering via [`gudea_font`]
//! with the embedded 5×7 bitmap font ([`font`]) as an explicit fallback, and
//! image output ([`image`]) and an **optional** wgpu GPU back end ([`gpu`])
//! which consumes the same display list. The software rasterizer remains the
//! default path; nothing in it probes or initializes a GPU.
//!
//! ## Pipeline
//!
//! 1. [`builder::DisplayListBuilder::build`] walks a laid-out
//!    [`gudea_layout::LayoutBox`] tree in paint order — background, border,
//!    text runs, then child boxes (later siblings paint above) — honouring
//!    overflow clip rects, and emits a [`display_list::DisplayList`].
//! 2. [`raster::Rasterizer::execute`] replays the list onto an RGBA32
//!    [`raster::Canvas`] with straight-alpha src-over blending, a clip stack
//!    and group-opacity layers (offscreen compositing, so overlapping
//!    content inside one layer is not double-blended).
//! 3. [`image`] writes the canvas to disk: PPM (P6) minimum and PNG (RGBA,
//!    filter 0) with deterministic zlib compression via `flate2` and a
//!    std-only stored-deflate fallback (hand-written CRC32 + Adler32), plus
//!    [`image::render_to_file`] for the future CLI.
//!
//! ## Coordinate system
//!
//! Display-list geometry is in CSS pixels, `x` right / `y` down, matching
//! [`gudea_layout`]'s absolute output rects. Rasterization samples each
//! pixel at its centre: pixel `(px, py)` is covered by a rectangle when
//! `(px + 0.5, py + 0.5)` lies inside `[x, x + width) × [y, y + height)`.
//!
//! ## Text rendering and fallback
//!
//! A [`Rasterizer`] created with [`Rasterizer::new`] or
//! [`Rasterizer::with_background`] uses the embedded 5×7 ASCII bitmap
//! ([`font`]) with nearest-neighbour integer scaling. This keeps existing
//! deterministic pixel tests and headless environments working and is the
//! **explicit fallback**, not a claim about real font rendering.
//!
//! To render with real fonts, construct a [`FontBook`] (for example
//! [`FontBook::discover_system`]) and pass it with a [`TextStyle`] to
//! [`Rasterizer::with_fonts`] or [`Rasterizer::set_fonts`]. The book shapes
//! each run with rustybuzz and rasterizes outlines with skrifa into cached
//! 8-bit coverage masks, composited through the same src-over primitive as
//! every other draw command. Display-list command semantics do not change:
//! [`DisplayCommand::DrawText`] still carries only position, text, size and
//! colour; the family/weight/italic come from the rasterizer's configured
//! [`TextStyle`], while the command's `font_size` remains authoritative.
//!
//! Fallback behaviour: if no font file is discoverable, if selection fails,
//! or if an individual glyph has no rasterizable outline, the bitmap font
//! (and its tofu box for unmapped characters) is used for that run or glyph.
//! System-font raster tests are `#[ignore]`d with an explicit reason so a
//! machine without fonts never silently skips or fakes a result.
//!
//! ## Status coverage
//!
//! **Implemented and tested** (see `src/tests/`, real `cargo test` output):
//! * Display list ([`display_list`]): `FillRect`, `DrawBorder`, `DrawText`,
//!   `DrawImage`, `FillGradient` (linear/radial, sRGB-space stops),
//!   `DrawShadow` (separable box-blur approximation),
//!   `PushTransform`/`PopTransform` (translate/scale/rotate),
//!   `PushClip`/`PopClip`, `PushLayer`/`PopLayer`.
//! * Builder ([`builder`]): paint order (background → border → text →
//!   children), tree order z (later siblings paint above), overflow clip
//!   push/pop around content and descendants, exactly-once text emission
//!   from `Text`/`Marker` box fragments, `background-color` fill over the
//!   border box, borders painted per side in
//!   [`ComputedStyle::border_color`](gudea_engine::style::ComputedStyle)
//!   (see limitations), transparent backgrounds and zero-width or
//!   fully-transparent borders skipped.
//! * Software rasterizer ([`raster`]): RGBA32 canvas, src-over alpha
//!   blending (straight alpha), pixel-centre rect coverage, clip stack with
//!   intersection, group-opacity layers via offscreen compositing,
//!   deterministic integer output, text via the configured font engine (or
//!   the bitmap fallback), and image draws with nearest/bilinear sampling,
//!   opacity and clipping. Paint effects:
//!   linear/radial gradients sampled with sRGB-space stop interpolation, box
//!   shadows with a deterministic separable box blur, and affine transforms
//!   (translate/scale/rotate) applied by inverse-mapping pixel centres, with
//!   invertible device→local mapping for future hit-testing.
//! * Image decoding ([`image`]): format sniffing + PNG/JPEG/GIF/WebP decode
//!   to straight RGBA8 via the approved `image` crate (decode-only features),
//!   shared behind an `Arc`, plus a deterministic broken-image placeholder.
//! * Image output ([`image`]): PPM (P6), PNG (RGBA, filter 0; deterministic
//!   `flate2` compression with a std-only stored-deflate fallback, CRC32 +
//!   Adler32), `render_to_file` dispatch by file extension, and a test-side
//!   real PNG decoder that verifies round-trip pixel equality.
//!
//! **Partially implemented**:
//! * `border-style` is unmodeled (the frozen style contract has no
//!   border-style field): borders always render as solid fills at the
//!   declared width in the declared per-side color — border-style
//!   rendering is width-only, **Documented**, never faked.
//! * Per-line inline border boxes are not painted (gudea-layout reports a
//!   union rect per inline box — its documented simplification).
//! * With the bitmap fallback, text is bi-level and integer-scaled. System-font
//!   text uses 4×4 supersampled grayscale coverage, but is unhinted and does
//!   not implement fractional/subpixel LCD positioning.
//!
//! **Optional GPU back end** ([`gpu`], wgpu 0.19.4, native features only,
//! no `webgpu`): opt-in via [`GpuSurface`] with injected device/queue/format or
//! an explicit [`GpuSurface::with_default_adapter`]. The wgpu-free translation
//! layer lowers every command to testable quads; the wgpu emitter reads back
//! RGBA8. Text uses CPU coverage masks from `gudea-font` uploaded as a bounded
//! glyph atlas ([`GpuSurface::with_fonts`]), gradients use a small sRGB WGSL
//! shader, shadows upload the CPU box-blurred coverage mask, and group opacity
//! is a real offscreen pass composited once at pop. **Documented non-goals**:
//! no GPU text shaping/rasterization or GPU blur, no linear-light gradients or
//! color management, no perspective transforms (bounding-box approximation
//! only), and no window/surface/swap-chain integration. See [`gpu`] for details.
//!
//! **Planned** (unsupported — not faked):
//! * Variable-font instances beyond the default, color fonts, hinting,
//!   bidirectional reordering validation and complex-script conformance
//!   suites. Real font shaping/rasterization and basic family/weight/italic
//!   fallback are implemented in [`gudea_font`] (see its non-goals).
//! * Animated GIF/WebP (first frame only), colour management.
//! * Gamma-correct (linear-light) gradient interpolation and true Gaussian
//!   shadows — the current sRGB-space stops and box blur are documented
//!   deterministic approximations, not CSS-exact.
//! * Hit-testing (the inverse transform mapping is in place as groundwork),
//!   text shadows, animation, scrolling and compositing of scroll layers,
//!   `z-index`/stacking contexts (painting is tree order), border radius,
//!   blend modes, filters.
//!
//! **Blocked**: none.

#![forbid(unsafe_code)]

pub mod builder;
pub mod display_list;
pub mod font;
pub mod gpu;
pub mod image;
pub mod raster;

pub use builder::{build_display_list, DisplayListBuilder};
// Real font stack re-exported so callers can configure a Rasterizer without
// depending on gudea-font directly.
pub use display_list::{
    ColorStop, DisplayCommand, DisplayList, Gradient, ImageFilter, LinearGradient, RadialGradient,
    Transform,
};
pub use gpu::{
    build_gpu_passes, group_quads, lower_glyphs, translate_display_list,
    translate_display_list_with_fonts, translate_to_quads, translate_to_quads_with_fonts,
    FontContext, GlyphAtlas, GlyphKey, GpuDraw, GpuError, GpuFrame, GpuNode, GpuPass, GpuQuad,
    GpuQuadKind, GpuRasterizer, GpuSurface, PixelRect, PlacedGlyph, QuadSink, GLYPH_ATLAS_HEIGHT,
    GLYPH_ATLAS_WIDTH, MAX_GRADIENT_STOPS,
};
pub use gudea_engine::style::{Color, EdgeF32};
pub use gudea_font::{CoverageMask, FontBook, FontError, ShapedGlyph, TextStyle, UsedFace};
pub use gudea_layout::Rect;
pub use image::{
    decode_image, placeholder_image, render_to_canvas, render_to_file, write_png, write_ppm,
    DecodedImage, ImageError, RgbaImage,
};
pub use raster::{shadow_mask, Canvas, Rasterizer, ShadowMask, ShadowSpec, TransformContext};

#[cfg(test)]
mod tests;
