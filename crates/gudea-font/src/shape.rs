//! Text shaping with `rustybuzz`.

use rustybuzz::UnicodeBuffer;

/// One positioned glyph produced by shaping.
///
/// Advances and offsets are converted from font units to CSS pixels at the
/// requested size. GPOS kerning and other positioning adjustments are already
/// included in `x_advance` by rustybuzz.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    /// UTF-8 byte offset into the input string of the source character.
    pub cluster: usize,
    pub x_advance: f32,
    pub y_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

/// Shapes `text` with `face` at `ppem` pixels per em.
///
/// An empty string yields an empty vector. No bidi reordering is applied:
/// rustybuzz's directional analysis is used as-is and no conformance claims
/// are made for complex scripts (see crate-level non-goals).
pub fn shape(face: &rustybuzz::Face<'_>, text: &str, ppem: f32) -> Vec<ShapedGlyph> {
    if text.is_empty() || !ppem.is_finite() || ppem <= 0.0 {
        return Vec::new();
    }
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let output = rustybuzz::shape(face, &[], buffer);
    let upem = face.units_per_em().max(1) as f32;
    let scale = ppem / upem;
    output
        .glyph_infos()
        .iter()
        .zip(output.glyph_positions().iter())
        .map(|(info, pos)| positioned(info, pos, scale))
        .collect()
}

/// Pure conversion from rustybuzz's font-unit positions to pixel positions.
/// Kept separate so the arithmetic can be tested without a font file.
fn positioned(
    info: &rustybuzz::GlyphInfo,
    pos: &rustybuzz::GlyphPosition,
    scale: f32,
) -> ShapedGlyph {
    ShapedGlyph {
        glyph_id: info.glyph_id,
        cluster: info.cluster as usize,
        x_advance: pos.x_advance as f32 * scale,
        y_advance: pos.y_advance as f32 * scale,
        x_offset: pos.x_offset as f32 * scale,
        y_offset: pos.y_offset as f32 * scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustybuzz::{GlyphInfo, GlyphPosition};

    #[test]
    fn positioned_scales_font_units_to_pixels() {
        let mut info = GlyphInfo::default();
        info.glyph_id = 42;
        info.cluster = 3;
        let mut pos = GlyphPosition::default();
        pos.x_advance = 1000;
        pos.y_advance = -20;
        pos.x_offset = 50;
        pos.y_offset = -100;
        let glyph = positioned(&info, &pos, 0.024);
        assert_eq!(glyph.glyph_id, 42);
        assert_eq!(glyph.cluster, 3);
        assert!((glyph.x_advance - 24.0).abs() < 1e-4);
        assert!((glyph.x_offset - 1.2).abs() < 1e-4);
        assert!((glyph.y_offset + 2.4).abs() < 1e-4);
        assert!(glyph.y_advance < 0.0);
    }
}
