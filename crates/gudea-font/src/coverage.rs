//! Font-coverage segmentation: split mixed-script text into per-font runs.
//!
//! This module is a pure core over an injected coverage abstraction. It
//! loads no fonts and touches no filesystem: the caller supplies one
//! [`FontCandidate`] per font in priority order, each answering whether
//! that font covers a given `char`. [`segment_runs`] assigns every
//! character to the **first** candidate (lowest index) that covers it and
//! coalesces consecutive characters with the same assignment into one
//! [`Segment`]. The result is deterministic for a given candidate order.
//!
//! ## Missing-glyph policy
//!
//! A character covered by no candidate is assigned to
//! [`SegmentFont::Missing`] — an explicit last-resort segment, never
//! silently attributed to a real font. Consecutive missing characters
//! coalesce into one missing segment. Empty input yields no segments;
//! an empty candidate list yields a single missing segment for any
//! non-empty input. Callers decide what a missing segment costs (a
//! `.notdef` advance, a placeholder advance, or zero); see
//! [`crate::measure_with_faces`] for the real-face version.
//!
//! Shaping is deliberately not done here: segments are byte ranges of the
//! input, so a caller can shape each run independently with the font it
//! names. Kerning/ligatures across a segment boundary are therefore not
//! modelled by segmentation alone (documented non-goal).

use std::ops::Range;

use crate::UsedFace;

/// Whether one font covers a character.
///
/// Implement this for a real face (or use a closure — every
/// `Fn(char) -> bool` already implements this trait via the blanket impl
/// below, and `Box<dyn CoverageProvider>` forwards to its contents).
pub trait CoverageProvider {
    /// `true` when this font has a glyph for `ch`.
    fn covers(&self, ch: char) -> bool;
}

impl<F> CoverageProvider for F
where
    F: Fn(char) -> bool,
{
    fn covers(&self, ch: char) -> bool {
        self(ch)
    }
}

impl CoverageProvider for Box<dyn CoverageProvider> {
    fn covers(&self, ch: char) -> bool {
        (**self).covers(ch)
    }
}

/// One font in a priority-ordered candidate list.
///
/// `font_id` is the caller's own identity for the font (for example a
/// [`UsedFace`] `face_id`); segmentation reports the
/// candidate's *index* in the slice, and the caller maps that index back
/// to `font_id`. `coverage` answers the per-character coverage question.
#[derive(Debug)]
pub struct FontCandidate<Id, P> {
    /// Caller-defined identity of this font candidate.
    pub font_id: Id,
    /// Coverage provider for this candidate.
    pub coverage: P,
}

impl<Id, P> FontCandidate<Id, P> {
    /// Creates a candidate from a font identity and a coverage provider.
    pub fn new(font_id: Id, coverage: P) -> FontCandidate<Id, P> {
        FontCandidate { font_id, coverage }
    }
}

impl<Id> FontCandidate<Id, Box<dyn CoverageProvider>> {
    /// Creates a candidate from a `covers(char) -> bool` closure.
    ///
    /// Boxing lets one candidate list mix closures with different
    /// captures (each closure has its own unnamed type, which a plain
    /// `Vec<FontCandidate<_, P>>` cannot hold uniformly).
    pub fn from_coverage_fn(
        font_id: Id,
        coverage: impl Fn(char) -> bool + 'static,
    ) -> FontCandidate<Id, Box<dyn CoverageProvider>> {
        FontCandidate {
            font_id,
            coverage: Box::new(coverage),
        }
    }
}

/// Which font a [`Segment`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentFont {
    /// Index into the caller's priority-ordered candidate slice.
    Face(usize),
    /// No candidate covers these characters (last-resort segment).
    Missing,
}

/// A maximal run of consecutive characters assigned to the same font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment<'a> {
    /// The assigned font, or [`SegmentFont::Missing`] when none covers it.
    pub font: SegmentFont,
    /// Byte range of `text` inside the segmented input string.
    pub range: Range<usize>,
    /// The run's text (a slice of the segmented input).
    pub text: &'a str,
}

impl Segment<'_> {
    /// Index into the candidate slice, or `None` for a missing segment.
    pub fn font_index(&self) -> Option<usize> {
        match self.font {
            SegmentFont::Face(index) => Some(index),
            SegmentFont::Missing => None,
        }
    }

    /// `true` when no candidate covers this segment's characters.
    pub fn is_missing(&self) -> bool {
        matches!(self.font, SegmentFont::Missing)
    }
}

/// Whether `face` has a glyph for `ch`.
///
/// A character resolves through the face's `cmap`; glyph `0` is
/// `.notdef`, which `UsedFace::glyph_id` also returns for unmapped
/// characters, so "covers" means a non-zero glyph id.
pub fn face_covers(face: &UsedFace, ch: char) -> bool {
    face.glyph_id(ch) != 0
}

/// Splits `text` into greedy longest runs by first covering font.
///
/// `fonts` is in priority order: each character goes to the first
/// candidate whose provider covers it. Characters no candidate covers
/// form [`SegmentFont::Missing`] segments. Empty `text` yields an empty
/// vector. The segments' ranges are contiguous and partition `text`.
pub fn segment_runs<'a, Id, P>(text: &'a str, fonts: &[FontCandidate<Id, P>]) -> Vec<Segment<'a>>
where
    P: CoverageProvider,
{
    segment_runs_core(text, fonts.len(), |index, ch| {
        fonts[index].coverage.covers(ch)
    })
}

/// Splits `text` by coverage of real faces, in caller priority order.
///
/// Equivalent to [`segment_runs`] with one [`face_covers`] candidate per
/// face; the returned indices refer to positions in `faces`.
pub fn segment_runs_with_faces<'a>(faces: &[UsedFace], text: &'a str) -> Vec<Segment<'a>> {
    segment_runs_core(text, faces.len(), |index, ch| {
        face_covers(&faces[index], ch)
    })
}

/// Shared greedy first-covering-font loop behind the public entry points.
fn segment_runs_core<'a>(
    text: &'a str,
    font_count: usize,
    mut covers: impl FnMut(usize, char) -> bool,
) -> Vec<Segment<'a>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut segments: Vec<Segment<'a>> = Vec::new();
    let mut run_font = SegmentFont::Missing;
    let mut run_start = 0usize;
    let mut started = false;
    for (byte_index, ch) in text.char_indices() {
        let font = (0..font_count)
            .find(|&index| covers(index, ch))
            .map_or(SegmentFont::Missing, SegmentFont::Face);
        if !started {
            run_font = font;
            run_start = byte_index;
            started = true;
            continue;
        }
        if font != run_font {
            segments.push(Segment {
                font: run_font,
                range: run_start..byte_index,
                text: &text[run_start..byte_index],
            });
            run_font = font;
            run_start = byte_index;
        }
    }
    segments.push(Segment {
        font: run_font,
        range: run_start..text.len(),
        text: &text[run_start..],
    });
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake coverage table: inclusive char ranges, no host font needed.
    struct RangeCoverage(Vec<(char, char)>);

    impl CoverageProvider for RangeCoverage {
        fn covers(&self, ch: char) -> bool {
            self.0.iter().any(|&(lo, hi)| lo <= ch && ch <= hi)
        }
    }

    fn ascii() -> RangeCoverage {
        RangeCoverage(vec![(' ', '~')])
    }

    fn greek() -> RangeCoverage {
        RangeCoverage(vec![('\u{0370}', '\u{03FF}')])
    }

    fn two_fonts() -> Vec<FontCandidate<u64, RangeCoverage>> {
        vec![
            FontCandidate::new(100, ascii()),
            FontCandidate::new(200, greek()),
        ]
    }

    #[test]
    fn single_run_when_one_font_covers_all() {
        let fonts = two_fonts();
        let segments = segment_runs("hello", &fonts);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        assert_eq!(segments[0].font_index(), Some(0));
        assert!(!segments[0].is_missing());
        assert_eq!(segments[0].range, 0..5);
        assert_eq!(segments[0].text, "hello");
        // The index maps back to the caller's font identity.
        assert_eq!(fonts[segments[0].font_index().unwrap()].font_id, 100);
    }

    #[test]
    fn first_covering_font_wins_and_runs_coalesce() {
        // Greek-capable font second: ASCII still goes to font 0 even
        // though font 1 could not cover it anyway; Greek goes to font 1.
        let fonts = vec![
            FontCandidate::new(100, ascii()),
            FontCandidate::new(
                200,
                RangeCoverage(vec![(' ', '~'), ('\u{0370}', '\u{03FF}')]),
            ),
        ];
        let segments = segment_runs("aaαα", &fonts);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        assert_eq!(segments[0].text, "aa");
        assert_eq!(segments[0].range, 0..2);
        assert_eq!(segments[1].font, SegmentFont::Face(1));
        assert_eq!(segments[1].text, "αα");
        // Greek alpha is 2 UTF-8 bytes each.
        assert_eq!(segments[1].range, 2..6);
    }

    #[test]
    fn priority_order_is_the_slice_order() {
        // Same providers, reversed priority: the Greek-capable font now
        // also claims the ASCII text because it comes first.
        let both = RangeCoverage(vec![(' ', '~'), ('\u{0370}', '\u{03FF}')]);
        let fonts = vec![
            FontCandidate::new(200, both),
            FontCandidate::new(100, ascii()),
        ];
        let segments = segment_runs("aα", &fonts);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        assert_eq!(fonts[segments[0].font_index().unwrap()].font_id, 200);
    }

    #[test]
    fn uncovered_chars_form_missing_segments() {
        let fonts = two_fonts();
        // U+4E2D (CJK) is covered by neither fake table.
        let segments = segment_runs("a中中b", &fonts);
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[1].font, SegmentFont::Missing);
        assert_eq!(segments[1].font_index(), None);
        assert!(segments[1].is_missing());
        assert_eq!(segments[1].text, "中中");
        assert_eq!(segments[1].range, 1..7);
        assert_eq!(segments[2].font, SegmentFont::Face(0));
        assert_eq!(segments[2].text, "b");
    }

    #[test]
    fn segments_partition_the_input_text() {
        let fonts = two_fonts();
        let text = "abα中cd";
        let segments = segment_runs(text, &fonts);
        let joined: String = segments.iter().map(|s| s.text).collect();
        assert_eq!(joined, text);
        let mut expected_start = 0usize;
        for segment in &segments {
            assert_eq!(segment.range.start, expected_start);
            assert_eq!(&text[segment.range.clone()], segment.text);
            expected_start = segment.range.end;
        }
        assert_eq!(expected_start, text.len());
    }

    #[test]
    fn empty_text_and_empty_font_list() {
        let fonts = two_fonts();
        assert!(segment_runs("", &fonts).is_empty());
        let no_fonts: Vec<FontCandidate<u64, RangeCoverage>> = Vec::new();
        assert!(segment_runs("", &no_fonts).is_empty());
        let segments = segment_runs("ab", &no_fonts);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].font, SegmentFont::Missing);
        assert_eq!(segments[0].text, "ab");
    }

    #[test]
    fn closure_providers_via_blanket_impl_and_boxed_constructor() {
        // A single closure candidate through the blanket Fn impl.
        let fonts = vec![FontCandidate::new(1u64, |c: char| c.is_ascii())];
        let segments = segment_runs("aα", &fonts);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        assert!(segments[1].is_missing());

        // Heterogeneous closures boxed into one candidate list.
        let fonts = vec![
            FontCandidate::from_coverage_fn(10u64, |c: char| c.is_ascii()),
            FontCandidate::from_coverage_fn(20u64, |c: char| {
                ('\u{0370}'..='\u{03FF}').contains(&c)
            }),
        ];
        let segments = segment_runs("aαb", &fonts);
        assert_eq!(
            segments.iter().map(|s| s.font).collect::<Vec<_>>(),
            vec![
                SegmentFont::Face(0),
                SegmentFont::Face(1),
                SegmentFont::Face(0)
            ]
        );
        assert_eq!(fonts[segments[1].font_index().unwrap()].font_id, 20);
    }

    /// Requires real font data. Ignored by default, matching the existing
    /// ignored system-font tests in `book.rs`.
    #[test]
    #[ignore = "requires a system font file; not available in every test environment"]
    fn system_faces_segment_runs() {
        use crate::FontBook;

        let book = FontBook::discover_system();
        let face = match book.select("sans-serif", 16.0, 400, false) {
            Some(f) => f,
            None => return,
        };
        assert!(face_covers(&face, 'H'));
        let segments = segment_runs_with_faces(&[face], "Hello");
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        let joined: String = segments.iter().map(|s| s.text).collect();
        assert_eq!(joined, "Hello");
    }
}
