//! Measuring segmented text by summing per-segment advances.
//!
//! Segmentation ([`crate::segment_runs`]) decides *which* font each run
//! belongs to; this module decides *how wide* each run is, via an
//! injected advance provider. Nothing here loads fonts: the provider is
//! a closure keyed by segment font index (`None` for a
//! [`SegmentFont::Missing`](crate::SegmentFont::Missing) segment), so callers
//! keep full control of the missing-glyph cost — a `.notdef` advance, a
//! placeholder ratio, or zero.
//!
//! [`measure_with_faces`] is the real-face adapter: it segments with
//! [`crate::segment_runs_with_faces`] and shapes each run with
//! [`FontBook::shape`], summing `x_advance`.
//! Each run is shaped independently, so no kerning or ligatures are
//! applied across a segment boundary (documented non-goal).

use crate::coverage::{segment_runs, segment_runs_with_faces, Segment};
use crate::{CoverageProvider, FontBook, FontCandidate, UsedFace};

/// Sums the advances of `segments` at `font_size` through `advance`.
///
/// `advance` receives `(font_index, segment_text, font_size)` where
/// `font_index` is `Some(index)` into the caller's candidate list or
/// `None` for a missing segment, and returns that segment's advance in
/// CSS pixels. Non-finite or negative returns count as `0.0`. A
/// non-finite or non-positive `font_size` yields `0.0` without calling
/// `advance`.
pub fn measure_segments_with(
    segments: &[Segment<'_>],
    font_size: f32,
    mut advance: impl FnMut(Option<usize>, &str, f32) -> f32,
) -> f32 {
    if !font_size.is_finite() || font_size <= 0.0 {
        return 0.0;
    }
    let mut total = 0.0f32;
    for segment in segments {
        let width = advance(segment.font_index(), segment.text, font_size);
        if width.is_finite() && width > 0.0 {
            total += width;
        }
    }
    total
}

/// Segments `text` with `fonts` and sums per-segment advances.
///
/// Convenience composition of [`crate::segment_runs`] and
/// [`measure_segments_with`]; see those functions for the semantics.
pub fn measure_text_segmented<Id, P>(
    text: &str,
    fonts: &[FontCandidate<Id, P>],
    font_size: f32,
    advance: impl FnMut(Option<usize>, &str, f32) -> f32,
) -> f32
where
    P: CoverageProvider,
{
    let segments = segment_runs(text, fonts);
    measure_segments_with(&segments, font_size, advance)
}

/// Measures `text` by segmenting over `faces` and shaping each run.
///
/// `faces` is in priority order and every face is shaped at the size it
/// was selected with (see [`FontBook::select`]);
/// callers should select all faces at the same size. A missing segment
/// (covered by no face) is shaped with `faces[0]`, i.e. measured at that
/// face's `.notdef` advance — the last-resort behaviour of leaving the
/// glyph to the first font. With no faces the width is `0.0`.
pub fn measure_with_faces(book: &FontBook, faces: &[UsedFace], text: &str) -> f32 {
    if faces.is_empty() || text.is_empty() {
        return 0.0;
    }
    let segments = segment_runs_with_faces(faces, text);
    let mut total = 0.0f32;
    for segment in &segments {
        // Missing segments fall back to faces[0] (.notdef advance).
        let face = &faces[segment.font_index().unwrap_or(0)];
        let width: f32 = book
            .shape(face, segment.text)
            .iter()
            .map(|glyph| glyph.x_advance)
            .sum();
        if width.is_finite() && width > 0.0 {
            total += width;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SegmentFont;

    /// Fake coverage table: inclusive char ranges, no host font needed.
    struct RangeCoverage(Vec<(char, char)>);

    impl CoverageProvider for RangeCoverage {
        fn covers(&self, ch: char) -> bool {
            self.0.iter().any(|&(lo, hi)| lo <= ch && ch <= hi)
        }
    }

    fn fonts() -> Vec<FontCandidate<u64, RangeCoverage>> {
        vec![
            FontCandidate::new(100, RangeCoverage(vec![(' ', '~')])),
            FontCandidate::new(200, RangeCoverage(vec![('\u{0370}', '\u{03FF}')])),
        ]
    }

    /// Per-font advances: font 0 costs `size`/char, font 1 `2*size`/char,
    /// missing chars `size/4` (the caller's chosen fallback).
    fn advance(index: Option<usize>, text: &str, size: f32) -> f32 {
        let ratio = match index {
            Some(0) => 1.0,
            Some(1) => 2.0,
            _ => 0.25,
        };
        text.chars().count() as f32 * size * ratio
    }

    #[test]
    fn mixed_runs_sum_per_segment_advances() {
        // "a" (font 0: 10) + "α" (font 1: 20) + "中" (missing: 2.5)
        // + "b" (font 0: 10) at size 10.
        let width = measure_text_segmented("aα中b", &fonts(), 10.0, advance);
        assert_eq!(width, 42.5);
    }

    #[test]
    fn missing_segments_reach_the_provider_as_none() {
        let segments = segment_runs("a中b", &fonts());
        let mut seen: Vec<Option<usize>> = Vec::new();
        let width = measure_segments_with(&segments, 10.0, |index, text, size| {
            seen.push(index);
            advance(index, text, size)
        });
        assert_eq!(seen, vec![Some(0), None, Some(0)]);
        assert_eq!(segments[1].font, SegmentFont::Missing);
        // 10 (a) + 2.5 (中) + 10 (b).
        assert_eq!(width, 22.5);
    }

    #[test]
    fn invalid_size_and_bad_advances_count_as_zero() {
        let segments = segment_runs("ab", &fonts());
        assert_eq!(measure_segments_with(&segments, 0.0, advance), 0.0);
        assert_eq!(measure_segments_with(&segments, -4.0, advance), 0.0);
        assert_eq!(measure_segments_with(&segments, f32::NAN, advance), 0.0);
        assert_eq!(
            measure_segments_with(&segments, 10.0, |_, _, _| f32::NAN),
            0.0
        );
        assert_eq!(measure_segments_with(&segments, 10.0, |_, _, _| -3.0), 0.0);
        assert_eq!(measure_text_segmented("", &fonts(), 10.0, advance), 0.0);
        assert_eq!(measure_segments_with(&[], 10.0, advance), 0.0);
    }

    #[test]
    fn no_faces_measure_zero_without_host_fonts() {
        let book = FontBook::new();
        assert_eq!(measure_with_faces(&book, &[], "hello"), 0.0);
        assert_eq!(measure_with_faces(&book, &[], ""), 0.0);
    }

    /// Requires real font data. Ignored by default, matching the existing
    /// ignored system-font tests in `book.rs`.
    #[test]
    #[ignore = "requires a system font file; not available in every test environment"]
    fn system_faces_measure_segmented_width() {
        let book = FontBook::discover_system();
        let face = match book.select("sans-serif", 24.0, 400, false) {
            Some(f) => f,
            None => return,
        };
        let width = measure_with_faces(&book, &[face], "Hello");
        assert!(width.is_finite() && width > 0.0, "width was {width}");
    }
}
