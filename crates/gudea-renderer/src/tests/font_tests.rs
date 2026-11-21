//! Micro-font table tests (placeholder font — see `crate::font` docs).

use crate::font::{self, pixel, scale_for, Glyph, ADVANCE, GLYPH_HEIGHT, GLYPH_WIDTH, TOFU};

/// Every printable ASCII code point maps to a glyph.
#[test]
fn ascii_table_is_complete() {
    for code in 0x20u32..=0x7E {
        let c = char::from_u32(code).unwrap();
        assert!(font::glyph_opt(c).is_some(), "missing glyph for {:?}", c);
    }
    assert!(font::glyph_opt('é').is_none());
    assert!(font::glyph_opt('Ж').is_none());
    assert_eq!(font::glyph('é'), TOFU);
    assert_eq!(font::glyph('Ж'), TOFU);
}

/// Uppercase letters are pairwise distinct bitmaps.
#[test]
fn uppercase_glyphs_are_distinct() {
    let glyphs: Vec<(char, Glyph)> = ('A'..='Z').map(|c| (c, font::glyph(c))).collect();
    for i in 0..glyphs.len() {
        for j in (i + 1)..glyphs.len() {
            assert_ne!(
                glyphs[i].1, glyphs[j].1,
                "glyphs {:?} and {:?} collide",
                glyphs[i].0, glyphs[j].0
            );
        }
    }
}

/// Digits are pairwise distinct bitmaps too.
#[test]
fn digit_glyphs_are_distinct() {
    let glyphs: Vec<Glyph> = ('0'..='9').map(font::glyph).collect();
    for i in 0..glyphs.len() {
        for j in (i + 1)..glyphs.len() {
            assert_ne!(glyphs[i], glyphs[j], "digits {} and {} collide", i, j);
        }
    }
}

/// The 'L' shape: a vertical stroke on the left and a bottom bar.
#[test]
fn glyph_pixel_layout() {
    let l = font::glyph('L');
    assert!(pixel(&l, 0, 0));
    assert!(pixel(&l, 0, 6));
    assert!(pixel(&l, 4, 6));
    assert!(!pixel(&l, 4, 0));
    assert!(!pixel(&l, 1, 3));
    assert!(!pixel(&l, 5, 0), "col out of range is never set");
    assert!(!pixel(&l, 0, 7), "row out of range is never set");

    // Space is a blank glyph.
    let space = font::glyph(' ');
    for row in 0..GLYPH_HEIGHT {
        for col in 0..GLYPH_WIDTH {
            assert!(!pixel(&space, col, row), "space has a set pixel");
        }
    }
}

/// Nearest-neighbour scale: round(font_size / 7), at least 1.
#[test]
fn scaling_is_integer_and_clamped() {
    assert_eq!(scale_for(7.0), 1);
    assert_eq!(scale_for(14.0), 2);
    assert_eq!(scale_for(16.0), 2, "16/7 = 2.29 rounds to 2");
    assert_eq!(scale_for(21.0), 3);
    assert_eq!(scale_for(3.0), 1, "clamped to at least 1");
    assert_eq!(GLYPH_HEIGHT, 7);
    assert_eq!(ADVANCE, 6);
}
