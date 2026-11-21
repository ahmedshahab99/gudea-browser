//! # gudea-renderer
//!
//! GUDEA's rendering pipeline: display-list construction from laid-out,
//! styled boxes ([`builder`]), a deterministic software rasterizer (the
//! reference back end, [`raster`]), an embedded placeholder micro-font
//! ([`font`]), and image output ([`image`]). The display-list model
//! ([`display_list`]) is the contract the future GPU (wgpu) back end will
//! consume unchanged.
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
//! 3. [`image`] writes the canvas to disk: PPM (P6) minimum and PNG with a
//!    hand-written stored-deflate zlib stream (CRC32 + Adler32, std only),
//!    plus [`image::render_to_file`] for the future CLI.
//!
//! ## Coordinate system
//!
//! Display-list geometry is in CSS pixels, `x` right / `y` down, matching
//! [`gudea_layout`]'s absolute output rects. Rasterization samples each
//! pixel at its centre: pixel `(px, py)` is covered by a rectangle when
//! `(px + 0.5, py + 0.5)` lies inside `[x, x + width) × [y, y + height)`.
//!
//! ## Micro-font (honest placeholder)
//!
//! Text is drawn from an embedded 5×7 ASCII bitmap ([`font`]) with
//! nearest-neighbour integer scaling. It is a **placeholder**, not font
//! rendering: there is no glyph outline rasterization, hinting, kerning,
//! shaping or fallback. It exists so text runs are visible and testable
//! until GUDEA's font stack lands.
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
//!   deterministic integer output, text via the micro-font, and image draws
//!   with nearest/bilinear sampling, opacity and clipping. Paint effects:
//!   linear/radial gradients sampled with sRGB-space stop interpolation, box
//!   shadows with a deterministic separable box blur, and affine transforms
//!   (translate/scale/rotate) applied by inverse-mapping pixel centres, with
//!   invertible device→local mapping for future hit-testing.
//! * Image decoding ([`image`]): format sniffing + PNG/JPEG/GIF/WebP decode
//!   to straight RGBA8 via the approved `image` crate (decode-only features),
//!   shared behind an `Arc`, plus a deterministic broken-image placeholder.
//! * Image output ([`image`]): PPM (P6), PNG (RGBA, stored-deflate zlib
//!   written by hand: CRC32 + Adler32), `render_to_file` dispatch by file
//!   extension.
//!
//! **Partially implemented**:
//! * `border-style` is unmodeled (the frozen style contract has no
//!   border-style field): borders always render as solid fills at the
//!   declared width in the declared per-side color — border-style
//!   rendering is width-only, **Documented**, never faked.
//! * Per-line inline border boxes are not painted (gudea-layout reports a
//!   union rect per inline box — its documented simplification).
//! * Text is bi-level (no antialiasing) and integer-scaled.
//!
//! **Planned** (unsupported — not faked):
//! * GPU (wgpu) back end — deferred per the dependencies policy (std only
//!   for now); the display list is designed so this back end can consume
//!   the same commands.
//! * Real font rasterization/shaping (micro-font is a placeholder), font
//!   fallback, bidirectional text, kerning, hinting, antialiasing.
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
pub mod image;
pub mod raster;

pub use builder::{build_display_list, DisplayListBuilder};
pub use display_list::{
    ColorStop, DisplayCommand, DisplayList, Gradient, ImageFilter, LinearGradient, RadialGradient,
    Transform,
};
pub use gudea_engine::style::{Color, EdgeF32};
pub use gudea_layout::Rect;
pub use image::{
    decode_image, placeholder_image, render_to_canvas, render_to_file, write_png, write_ppm,
    DecodedImage, ImageError, RgbaImage,
};
pub use raster::{Canvas, Rasterizer};

#[cfg(test)]
mod tests;
