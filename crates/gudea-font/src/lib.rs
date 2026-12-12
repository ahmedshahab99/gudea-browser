//! # gudea-font
//!
//! GUDEA's font stack: system font discovery, OpenType parsing, text shaping
//! and glyph-outline rasterization. This is the real font backend used by
//! `gudea-renderer` when a font file is available; the renderer's embedded
//! 5×7 bitmap font remains the explicit fallback when no font can be found.
//!
//! ## Pipeline
//!
//! 1. [`FontBook::discover_system`] walks the platform font directories and
//!    parses each TTF/OTF/TTC/OTC file with `read-fonts` and `skrifa`.
//!    [`FontBook::select`] picks a used face from a [`TextStyle`]-like
//!    `(family, size, weight, italic)` request.
//! 2. [`FontBook::shape`] uses `rustybuzz` to produce glyph ids, offsets and
//!    advances (GPOS kerning is included in the advance). [`segment_runs`]
//!    splits mixed-script text into per-font runs by first-covering-font
//!    priority over an injected [`CoverageProvider`]; characters no font
//!    covers become explicit missing segments. [`measure_with_faces`] sums
//!    per-run shaped advances over real faces (opt-in measuring aid).
//! 3. [`FontBook::glyph_mask`] scales glyph outlines with `skrifa`, flattens
//!    curves, and fills them into an 8-bit coverage mask with 4×4 supersampling.
//!    Masks are cached in a bounded LRU keyed by `(face, size, glyph id)`.
//!
//! ## Scope / non-goals
//!
//! * **No variable-font instances beyond the default** — `fvar` axes are
//!   read for metadata but the face is always used at its default location.
//! * **No color fonts** — only monochrome outlines are rasterized.
//! * **No full bidi/shaping validation** — rustybuzz supplies shaping;
//!   Unicode bidirectional reordering and complex-script conformance suites
//!   are not implemented here.
//! * No hinting (outlines are scaled unhinted) and no subpixel/LCD rendering.
//!
//! All first-party code is `#![forbid(unsafe_code)]`.

#![forbid(unsafe_code)]

mod book;
mod cache;
mod coverage;
mod mask;
mod measure;
mod shape;
mod style;

pub use book::{
    generic_preferences, system_font_directories, FaceInfo, FontBook, FontError, UsedFace,
};
pub use cache::{CacheKey, GlyphCache};
pub use coverage::{
    face_covers, segment_runs, segment_runs_with_faces, CoverageProvider, FontCandidate, Segment,
    SegmentFont,
};
pub use mask::{CoverageMask, SUPERSAMPLE};
pub use measure::{measure_segments_with, measure_text_segmented, measure_with_faces};
pub use shape::ShapedGlyph;
pub use style::TextStyle;

/// Generic family name that resolves through the book's preferred-face list.
pub const GENERIC_SANS: &str = "sans-serif";
/// Generic serif family name.
pub const GENERIC_SERIF: &str = "serif";
/// Generic monospace family name.
pub const GENERIC_MONO: &str = "monospace";
