//! Glyph outline → 8-bit coverage mask.
//!
//! `skrifa` supplies the scaled outline through the safe [`PathSink`]
//! interface; this module flattens quadratic/cubic segments into polylines
//! and fills them with a nonzero-winding test at 4×4 subsamples per pixel.
//! The result is grayscale coverage (`0` = empty, `255` = fully covered) in
//! row-major order, with row 0 at the top. No unsafe code is used.

use std::sync::Arc;

use skrifa::{DrawMemory, GlyphId, PathSink, ScalerFont};

/// Subsamples per axis for area coverage (16 total per pixel).
pub const SUPERSAMPLE: usize = 4;

/// Upper bound on mask dimensions; larger glyphs are rejected (callers fall
/// back to the bitmap font) so a malformed font cannot allocate unbounded
/// memory.
const MAX_MASK_DIMENSION: usize = 512;

/// An 8-bit grayscale coverage mask.
///
/// `left` and `top` are the (integer) pixel coordinates of the mask's top-left
/// corner relative to the glyph's baseline origin, in CSS pixels with `y`
/// increasing downward. Positive `top` is below the baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct CoverageMask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    pub left: f32,
    pub top: f32,
}

impl CoverageMask {
    /// A zero-sized, empty mask (space glyph or empty outline).
    pub fn empty() -> CoverageMask {
        CoverageMask {
            width: 0,
            height: 0,
            data: Vec::new(),
            left: 0.0,
            top: 0.0,
        }
    }

    /// `true` when the mask has no pixels.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.data.is_empty()
    }

    /// Coverage at `(x, y)`, or `0` out of bounds.
    pub fn coverage(&self, x: usize, y: usize) -> u8 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        self.data[y * self.width + x]
    }
}

/// Collects outline commands as contours of flattened points (in the
/// scaler's pixel coordinates, `y` up).
#[derive(Default)]
struct PathBuilder {
    contours: Vec<Vec<(f32, f32)>>,
    current: Vec<(f32, f32)>,
    start: (f32, f32),
    active: bool,
}

impl PathBuilder {
    fn finish_contour(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let mut contour = std::mem::take(&mut self.current);
        if contour.len() >= 3 {
            if contour[0] != contour[contour.len() - 1] {
                contour.push(self.start);
            }
            self.contours.push(contour);
        }
    }

    fn finish(mut self) -> Vec<Vec<(f32, f32)>> {
        self.finish_contour();
        self.contours
    }

    fn push_beziers<F>(&mut self, steps: usize, point: F)
    where
        F: Fn(usize) -> (f32, f32),
    {
        for i in 1..=steps {
            let (x, y) = point(i);
            self.current.push((x, y));
        }
    }
}

impl PathSink for PathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish_contour();
        self.start = (x, y);
        self.current.clear();
        self.current.push((x, y));
        self.active = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if !self.active {
            self.move_to(x, y);
            return;
        }
        self.current.push((x, y));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if !self.active {
            self.move_to(x, y);
            return;
        }
        let (x0, y0) = *self.current.last().unwrap();
        self.push_beziers(8, |i| {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            (
                u * u * x0 + 2.0 * u * t * cx0 + t * t * x,
                u * u * y0 + 2.0 * u * t * cy0 + t * t * y,
            )
        });
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if !self.active {
            self.move_to(x, y);
            return;
        }
        let (x0, y0) = *self.current.last().unwrap();
        self.push_beziers(12, |i| {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            (
                u * u * u * x0 + 3.0 * u * u * t * cx0 + 3.0 * u * t * t * cx1 + t * t * t * x,
                u * u * u * y0 + 3.0 * u * u * t * cy0 + 3.0 * u * t * t * cy1 + t * t * t * y,
            )
        });
    }

    fn close(&mut self) {
        self.finish_contour();
    }
}

/// Nonzero-winding containment of `(x, y)` in the flattened contours.
/// Points lying exactly on an edge are resolved consistently by the strict
/// comparisons below, which is sufficient for deterministic coverage.
fn contains(contours: &[Vec<(f32, f32)>], x: f32, y: f32) -> bool {
    let mut winding = 0i32;
    for contour in contours {
        let n = contour.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let (x0, y0) = contour[i];
            let (x1, y1) = contour[(i + 1) % n];
            if y0 <= y {
                if y1 > y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) > 0.0 {
                    winding += 1;
                }
            } else if y1 <= y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// Rasterizes glyph `gid` from `font` at `ppem` pixels per em into an 8-bit
/// coverage mask. Returns `None` when the font has no such outline or the
/// glyph is too large to rasterize safely.
pub fn rasterize_glyph(font: &skrifa::Font, gid: u32, ppem: f32) -> Option<Arc<CoverageMask>> {
    if !ppem.is_finite() || ppem <= 0.0 {
        return None;
    }
    let scaler = ScalerFont::force_unhinted(font.clone(), Some(ppem));
    let outline = scaler.outline(GlyphId::new(gid))?;
    let mut builder = PathBuilder::default();
    outline.draw(DrawMemory::Scratch, &mut builder).ok()?;
    let contours = builder.finish();
    if contours.is_empty() {
        return Some(Arc::new(CoverageMask::empty()));
    }

    // Flip y from the scaler's upward convention to screen-down. Both the
    // containment test and the bounds use the same flipped coordinates.
    let contours: Vec<Vec<(f32, f32)>> = contours
        .iter()
        .map(|c| c.iter().map(|&(x, y)| (x, -y)).collect())
        .collect();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for contour in &contours {
        for &(x, y) in contour {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    let left = min_x.floor();
    let top = min_y.floor();
    let width = (max_x.ceil() - left).max(0.0) as usize;
    let height = (max_y.ceil() - top).max(0.0) as usize;
    if width == 0 || height == 0 || width > MAX_MASK_DIMENSION || height > MAX_MASK_DIMENSION {
        return None;
    }

    let mut data = vec![0u8; width * height];
    let samples = SUPERSAMPLE * SUPERSAMPLE;
    let step = 1.0 / SUPERSAMPLE as f32;
    for py in 0..height {
        for px in 0..width {
            let mut inside = 0usize;
            for sy in 0..SUPERSAMPLE {
                let y = top + py as f32 + (sy as f32 + 0.5) * step;
                for sx in 0..SUPERSAMPLE {
                    let x = left + px as f32 + (sx as f32 + 0.5) * step;
                    if contains(&contours, x, y) {
                        inside += 1;
                    }
                }
            }
            data[py * width + px] = ((inside * 255 + samples / 2) / samples) as u8;
        }
    }
    Some(Arc::new(CoverageMask {
        width,
        height,
        data,
        left,
        top,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mask_is_safe_to_index() {
        let m = CoverageMask::empty();
        assert!(m.is_empty());
        assert_eq!(m.coverage(0, 0), 0);
        assert_eq!(m.coverage(100, 100), 0);
    }

    #[test]
    fn nonzero_winding_fill_handles_a_square_and_a_hole() {
        // Outer square wound clockwise in screen coordinates.
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        // Counter-wound inner square punches a hole.
        let inner = vec![(3.0, 3.0), (3.0, 7.0), (7.0, 7.0), (7.0, 3.0)];
        let contours = vec![outer, inner];
        assert!(contains(&contours, 1.0, 1.0));
        assert!(!contains(&contours, 5.0, 5.0), "inner contour is a hole");
        assert!(!contains(&contours, 20.0, 5.0));
    }

    #[test]
    fn path_builder_flattens_and_closes() {
        let mut p = PathBuilder::default();
        p.move_to(0.0, 0.0);
        p.line_to(4.0, 0.0);
        p.quad_to(4.0, 4.0, 0.0, 4.0);
        p.close();
        let contours = p.finish();
        assert_eq!(contours.len(), 1);
        assert!(contours[0].len() > 4, "curve was subdivided");
        assert_eq!(contours[0].first(), contours[0].last());
    }
}
