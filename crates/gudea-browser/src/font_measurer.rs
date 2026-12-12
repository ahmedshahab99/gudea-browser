//! Opt-in font-backed text measurement for layout.
//!
//! [`FontMeasurer`] implements `gudea_layout::TextMeasurer` by segmenting
//! text over a priority-ordered list of font candidates and summing each
//! run's advance from that font's injected advance provider. Both
//! providers are plain closures in layout-visible terms — coverage answers
//! `covers(char)`, advance answers `advance(&str, font_size) -> f32` in
//! CSS pixels — so no font file or font-stack type is needed to use or
//! test this measurer.
//!
//! Segmentation semantics mirror `gudea-font`'s `segment_runs`: greedy
//! longest runs, each character assigned to the first candidate that
//! covers it, consecutive equal assignments coalesced, and characters no
//! candidate covers forming an explicit missing segment
//! ([`SegmentFont::Missing`]). The logic is duplicated here because
//! `gudea-browser` does not depend on `gudea-font`; wiring the browser
//! crate to the font crate and delegating to its segmentation core is a
//! follow-up (see the crate-level docs). Until then this module is the
//! layout-visible adapter, and its unit tests pin the semantics.
//!
//! This measurer is **opt-in only**. The default render path keeps using
//! `gudea_layout::FixedWidthMeasurer`; callers select this measurer
//! explicitly via `crate::render_html_source_with_measurer`.
//!
//! Status: *Implemented but not fully tested* — provider-based measuring
//! is unit-tested with fake coverage/advance tables; no real font face
//! is consulted here.

use std::fmt;
use std::ops::Range;

use gudea_layout::TextMeasurer;

/// Advance-width provider of one font candidate: the run's advance
/// width in CSS pixels at a font size.
pub type AdvanceFn = dyn Fn(&str, f32) -> f32;

/// One font candidate for [`FontMeasurer`]: a coverage test and an
/// advance provider, both boxed so a candidate list can mix closures
/// with different captures.
pub struct FontCandidate {
    /// `true` when this font covers a character.
    pub coverage: Box<dyn Fn(char) -> bool>,
    /// Advance width in CSS pixels of a run of text at a font size.
    ///
    /// Contract: return a finite, non-negative width. Non-finite or
    /// negative returns are counted as `0.0` by the measurer.
    pub advance: Box<AdvanceFn>,
}

impl FontCandidate {
    /// Creates a candidate from a coverage closure and an advance
    /// closure, each boxed for storage in a [`FontMeasurer`].
    pub fn new<C, A>(coverage: C, advance: A) -> FontCandidate
    where
        C: Fn(char) -> bool + 'static,
        A: Fn(&str, f32) -> f32 + 'static,
    {
        FontCandidate {
            coverage: Box::new(coverage),
            advance: Box::new(advance),
        }
    }
}

impl fmt::Debug for FontCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontCandidate").finish_non_exhaustive()
    }
}

/// Which font a [`Segment`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentFont {
    /// Index into [`FontMeasurer::fonts`].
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
    /// Index into [`FontMeasurer::fonts`], or `None` when missing.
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

/// Font-backed [`TextMeasurer`] over injected per-font providers.
///
/// Measuring segments the text (see [`Self::segment_runs`]), asks each
/// segment's font provider for its advance, and sums the runs. Missing
/// segments (covered by no candidate) cost
/// `missing_advance_ratio × font_size` per character; the default ratio
/// is the same `0.5` as `FixedWidthMeasurer::DEFAULT_RATIO`, so missing
/// glyphs occupy placeholder width unless the caller chooses otherwise.
///
/// A non-finite or non-positive `font_size` measures `0.0`; provider
/// advances that are non-finite or negative count as `0.0`; a
/// non-finite or negative `missing_advance_ratio` makes missing
/// segments free. Each run is measured independently — no kerning,
/// ligatures or shaping across segment boundaries (documented
/// non-goal, matching the segmentation core this mirrors).
pub struct FontMeasurer {
    /// Font candidates in priority order (first covering font wins).
    pub fonts: Vec<FontCandidate>,
    /// Advance of a missing-glyph character, as a fraction of font size.
    pub missing_advance_ratio: f32,
}

impl FontMeasurer {
    /// Default missing-glyph advance ratio (`0.5`, the
    /// `FixedWidthMeasurer` default).
    pub const DEFAULT_MISSING_RATIO: f32 = 0.5;

    /// Creates a measurer over `fonts` with the default missing ratio.
    pub fn new(fonts: Vec<FontCandidate>) -> FontMeasurer {
        FontMeasurer {
            fonts,
            missing_advance_ratio: Self::DEFAULT_MISSING_RATIO,
        }
    }

    /// Creates a measurer over `fonts` with a custom missing ratio.
    pub fn with_missing_ratio(
        fonts: Vec<FontCandidate>,
        missing_advance_ratio: f32,
    ) -> FontMeasurer {
        FontMeasurer {
            fonts,
            missing_advance_ratio,
        }
    }

    /// Splits `text` into greedy longest runs by first covering font.
    ///
    /// Segments partition `text` (contiguous byte ranges); empty text
    /// yields no segments, and an empty font list yields one missing
    /// segment for any non-empty text.
    pub fn segment_runs<'a>(&self, text: &'a str) -> Vec<Segment<'a>> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut segments: Vec<Segment<'a>> = Vec::new();
        let mut run_font = SegmentFont::Missing;
        let mut run_start = 0usize;
        let mut started = false;
        for (byte_index, ch) in text.char_indices() {
            let font = (0..self.fonts.len())
                .find(|&index| (self.fonts[index].coverage)(ch))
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

    /// Advance width of one `segment` at `font_size`, CSS pixels.
    ///
    /// A face segment whose index has no provider (only possible for a
    /// hand-built segment) measures `0.0`.
    pub fn segment_width(&self, segment: &Segment<'_>, font_size: f32) -> f32 {
        if !font_size.is_finite() || font_size <= 0.0 {
            return 0.0;
        }
        match segment.font {
            SegmentFont::Face(index) => self.fonts.get(index).map_or(0.0, |font| {
                sanitized((font.advance)(segment.text, font_size))
            }),
            SegmentFont::Missing => self.missing_width(segment.text, font_size),
        }
    }

    /// Total advance width of `text` at `font_size`, CSS pixels.
    ///
    /// This is the segment-aware measuring entry point; the
    /// [`TextMeasurer`] implementation delegates to it.
    pub fn measure_segmented(&self, text: &str, font_size: f32) -> f32 {
        self.segment_runs(text)
            .iter()
            .map(|segment| self.segment_width(segment, font_size))
            .sum()
    }

    /// Advance of a missing segment: ratio × font size per character.
    fn missing_width(&self, text: &str, font_size: f32) -> f32 {
        let ratio = self.missing_advance_ratio;
        if !ratio.is_finite() || ratio < 0.0 {
            return 0.0;
        }
        text.chars().count() as f32 * ratio * font_size
    }
}

impl fmt::Debug for FontMeasurer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontMeasurer")
            .field("fonts", &self.fonts.len())
            .field("missing_advance_ratio", &self.missing_advance_ratio)
            .finish()
    }
}

impl TextMeasurer for FontMeasurer {
    fn measure(&self, text: &str, font_size: f32) -> f32 {
        self.measure_segmented(text, font_size)
    }
}

/// Provider advances must be finite and non-negative to count.
fn sanitized(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_layout::TextMeasurer;

    /// Fake font 0: ASCII, advancing `1.0 × font_size` per character.
    fn ascii_font() -> FontCandidate {
        FontCandidate::new(
            |c: char| c.is_ascii(),
            |text: &str, size: f32| text.chars().count() as f32 * size,
        )
    }

    /// Fake font 1: Greek block, advancing `2.0 × font_size` per char.
    fn greek_font() -> FontCandidate {
        FontCandidate::new(
            |c: char| ('\u{0370}'..='\u{03FF}').contains(&c),
            |text: &str, size: f32| text.chars().count() as f32 * size * 2.0,
        )
    }

    fn measurer() -> FontMeasurer {
        FontMeasurer::with_missing_ratio(vec![ascii_font(), greek_font()], 0.25)
    }

    #[test]
    fn trait_measure_sums_mixed_run_advances() {
        let m = measurer();
        // "a" (font 0: 10) + "α" (font 1: 20) + "中" (missing: 2.5)
        // + "b" (font 0: 10) at size 10.
        assert_eq!(m.measure("aα中b", 10.0), 42.5);
        assert_eq!(m.measure_segmented("aα中b", 10.0), 42.5);
        let as_dyn: &dyn TextMeasurer = &m;
        assert_eq!(as_dyn.measure("aα中b", 10.0), 42.5);
    }

    #[test]
    fn segment_runs_coalesce_and_report_byte_ranges() {
        let m = measurer();
        let segments = m.segment_runs("aaαα");
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].font, SegmentFont::Face(0));
        assert_eq!(segments[0].font_index(), Some(0));
        assert_eq!(segments[0].range, 0..2);
        assert_eq!(segments[0].text, "aa");
        assert_eq!(segments[1].font, SegmentFont::Face(1));
        // Greek alpha is 2 UTF-8 bytes each.
        assert_eq!(segments[1].range, 2..6);
        assert_eq!(segments[1].text, "αα");
    }

    #[test]
    fn missing_policy_is_explicit_and_priced_by_ratio() {
        let m = measurer();
        let segments = m.segment_runs("a中b");
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[1].font, SegmentFont::Missing);
        assert_eq!(segments[1].font_index(), None);
        assert!(segments[1].is_missing());
        // Ratio 0.25 at size 10: one missing char costs 2.5px.
        assert_eq!(m.segment_width(&segments[1], 10.0), 2.5);

        // Default ratio matches the fixed-width placeholder (0.5), and an
        // empty font list makes everything missing.
        let empty = FontMeasurer::new(Vec::new());
        assert_eq!(
            empty.missing_advance_ratio,
            FontMeasurer::DEFAULT_MISSING_RATIO
        );
        assert_eq!(empty.measure("ab", 10.0), 10.0);
        let segments = empty.segment_runs("ab");
        assert_eq!(segments.len(), 1);
        assert!(segments[0].is_missing());

        // A hand-built missing segment prices the same way.
        let manual = Segment {
            font: SegmentFont::Missing,
            range: 0..3,
            text: "中",
        };
        assert_eq!(empty.segment_width(&manual, 10.0), 5.0);
    }

    #[test]
    fn degenerate_inputs_measure_zero() {
        let m = measurer();
        assert_eq!(m.measure("", 10.0), 0.0);
        assert!(m.segment_runs("").is_empty());
        assert_eq!(m.measure("abc", 0.0), 0.0);
        assert_eq!(m.measure("abc", -4.0), 0.0);
        assert_eq!(m.measure("abc", f32::NAN), 0.0);
        assert_eq!(m.measure("abc", f32::INFINITY), 0.0);

        // Providers returning NaN / negative advances count as zero.
        let nan = FontMeasurer::new(vec![FontCandidate::new(
            |_: char| true,
            |_: &str, _: f32| f32::NAN,
        )]);
        assert_eq!(nan.measure("abc", 10.0), 0.0);
        let negative = FontMeasurer::new(vec![FontCandidate::new(
            |_: char| true,
            |_: &str, _: f32| -3.0,
        )]);
        assert_eq!(negative.measure("abc", 10.0), 0.0);

        // A segment naming a font index that does not exist is free.
        let bogus = Segment {
            font: SegmentFont::Face(99),
            range: 0..1,
            text: "a",
        };
        assert_eq!(m.segment_width(&bogus, 10.0), 0.0);
    }

    #[test]
    fn render_with_measurer_is_opt_in_and_changes_layout() {
        // Default path (FixedWidthMeasurer, 0.5 ratio): several words
        // per line at width 200. Opt-in FontMeasurer at ratio 1.0: half
        // as many words per line, so the content grows taller. The
        // default render is untouched by the opt-in API's existence.
        let html = "<html><body><p>aaaa bbbb cccc dddd eeee ffff \
                    gggg hhhh iiii jjjj kkkk llll</p></body></html>";
        let default = crate::render_html_source(html, 200).expect("default render");
        let measurer = FontMeasurer::new(vec![FontCandidate::new(
            |c: char| c.is_ascii(),
            |text: &str, size: f32| text.chars().count() as f32 * size,
        )]);
        let custom =
            crate::render_html_source_with_measurer(html, 200, &measurer).expect("custom render");
        assert!(
            custom.content_height > default.content_height,
            "opt-in height {} should exceed default {}",
            custom.content_height,
            default.content_height
        );
        assert_eq!(custom.canvas.height() as u32, custom.content_height.max(1));
    }
}
