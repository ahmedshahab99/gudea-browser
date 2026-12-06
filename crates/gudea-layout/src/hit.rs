//! Deterministic hit-testing over the laid-out box tree.
//!
//! [`hit_test`] maps a point in CSS pixels to the chain of boxes under it,
//! outermost first. Children are tested in reverse document order (later
//! siblings paint on top in the current builder), ancestor `clip_rect`s
//! constrain the whole subtree, and inline boxes hit by their text fragment
//! rectangles rather than their (multi-line union) border box. There is no
//! z-index/stacking, scrolling, or transform handling yet — none exist in the
//! layout model today.

use gudea_dom::NodeId;

use crate::model::LayoutBox;
use crate::Rect;

/// The chain of boxes under a point, outermost first, deepest last.
#[derive(Debug, Clone)]
pub struct HitPath<'a> {
    pub boxes: Vec<&'a LayoutBox>,
}

impl<'a> HitPath<'a> {
    /// The deepest box under the point.
    pub fn deepest(&self) -> &'a LayoutBox {
        self.boxes[self.boxes.len() - 1]
    }

    /// DOM node ids on the path, deepest first (anonymous boxes skipped).
    pub fn nodes_rev(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.boxes.iter().rev().filter_map(|b| b.node)
    }
}

fn rect_contains(rect: &Rect, x: f32, y: f32) -> bool {
    rect.width > 0.0
        && rect.height > 0.0
        && x >= rect.x
        && x < rect.right()
        && y >= rect.y
        && y < rect.bottom()
}

fn intersect(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (None, None) => None,
        (Some(r), None) | (None, Some(r)) => Some(r),
        (Some(a), Some(b)) => {
            let x = a.x.max(b.x);
            let y = a.y.max(b.y);
            let right = a.right().min(b.right());
            let bottom = a.bottom().min(b.bottom());
            Some(Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0)))
        }
    }
}

fn self_hit(b: &LayoutBox, x: f32, y: f32) -> bool {
    if !b.fragments.is_empty() {
        return b.fragments.iter().any(|f| {
            f.width > 0.0
                && f.height > 0.0
                && rect_contains(&Rect::new(f.x, f.y, f.width, f.height), x, y)
        });
    }
    let has_line_fragments = b.lines.iter().any(|l| !l.fragments.is_empty());
    if has_line_fragments {
        return b.lines.iter().flat_map(|l| l.fragments.iter()).any(|f| {
            f.width > 0.0
                && f.height > 0.0
                && rect_contains(&Rect::new(f.x, f.y, f.width, f.height), x, y)
        });
    }
    rect_contains(&b.border_box, x, y)
}

fn visit<'a>(
    b: &'a LayoutBox,
    x: f32,
    y: f32,
    inherited_clip: Option<Rect>,
) -> Option<Vec<&'a LayoutBox>> {
    let clip = intersect(inherited_clip, b.clip_rect);
    if let Some(c) = clip {
        if !rect_contains(&c, x, y) {
            return None;
        }
    }
    for child in b.children.iter().rev() {
        if let Some(mut path) = visit(child, x, y, clip) {
            path.push(b);
            return Some(path);
        }
    }
    if self_hit(b, x, y) {
        Some(vec![b])
    } else {
        None
    }
}

/// Find the boxes under (`x`, `y`) in CSS pixels, outermost first.
///
/// Returns `None` for non-finite or negative coordinates and when nothing is
/// hit. Zero-area boxes and fragments never hit.
pub fn hit_test<'a>(root: &'a LayoutBox, x: f32, y: f32) -> Option<HitPath<'a>> {
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return None;
    }
    let mut path = visit(root, x, y, None)?;
    path.reverse();
    Some(HitPath { boxes: path })
}
