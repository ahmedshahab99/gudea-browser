//! Paged-media pagination: slice a laid-out box tree into [`PageBox`]es.
//!
//! This is a **post-layout pass**. It consumes the normal (screen) output of
//! [`crate::layout_document`] — one continuous box tree with absolute
//! coordinates — and cuts it into page bands along the block axis. The screen
//! layout path is never modified; [`crate::layout_document`] behaves exactly
//! as before.
//!
//! # Documented subset
//!
//! * Cuts are computed from the natural page height plus forced breaks.
//!   `break-before`/`break-after` values `always`, `page`, `left` and `right`
//!   force a cut at the box's top/bottom border edge. `left`/`right` also
//!   require the following page to be a left (even) / right (odd) page and
//!   insert a blank page when parity requires it. `auto` and `avoid` do not
//!   force a cut (`avoid` for `break-before`/`break-after` is a soft hint and
//!   is treated as `auto` here — see the non-goals below).
//! * `break-inside: avoid` keeps a block that fits on one page intact: when a
//!   natural cut would split it, the cut is moved to the block's top edge. A
//!   block taller than the content area cannot be kept intact and is split.
//! * Boxes, their `border_box`/`padding_box`/`content_box`/`clip_rect`, their
//!   line boxes and their text fragments are clipped to each band and
//!   translated into page-local coordinates (page origin is the top-left of
//!   the full page; margins inset the content area). A box spanning pages is
//!   therefore *repeated* on each page with the correct y offsets, and its
//!   line/text fragments are distributed across those fragments.
//! * Page margins come from [`PageMargins`] via [`paginate_with_margins`] or
//!   [`paginate_with_style`]. [`paginate`] uses zero margins. The
//!   `gudea_engine::page` bridge can derive a [`PageStyle`] from the
//!   structured `@page` data parsed by `gudea-css`.
//!
//! # Non-goals (never faked)
//!
//! * No re-layout for the page's content width: the caller is expected to
//!   lay the document out at the page content width. Horizontal overflow is
//!   left at the layout's x coordinates plus the left margin (no horizontal
//!   rewrapping or fragmentation).
//! * No CSS fragmentation of tables, floats, flex or grid internals beyond
//!   geometric slicing of their already-laid-out boxes; no table row
//!   repetition, no float reflow, no grid fragmentation.
//! * No running headers/footers, no page counters or `:first`/`:left` content
//!   substitution, no named strings, no page-based margin boxes.
//! * No widows/orphans control, no soft `break-before`/`break-after: avoid`,
//!   no `column-*` fragmentation, no `box-decoration-break`.
//! * Text is clipped per line/fragment, never split inside a glyph run.

use gudea_dom::NodeId;
use gudea_engine::style::{BreakValue, PageMargins, PageStyle};

use crate::geometry::Rect;
use crate::model::{LayoutBox, LayoutResult, LineFragment, TextFragment};

/// Geometry epsilon: cuts and intersections within this distance are treated
/// as coincident so floating-point layout noise cannot create empty pages.
const EPS: f32 = 1e-3;

/// Which side of the sheet a forced break asks the *following* page to be.
/// CSS numbers right-hand pages odd (page 1 is a right page) and left-hand
/// pages even.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageSide {
    /// No parity requirement.
    Any,
    /// The next page must be a left (even-numbered) page.
    Left,
    /// The next page must be a right (odd-numbered) page.
    Right,
}

/// One output page: its geometry, metadata and the sliced box-tree fragments.
#[derive(Debug, Clone)]
pub struct PageBox {
    /// Zero-based index in the returned page list (blank pages included).
    pub index: usize,
    /// One-based page number used for `left`/`right` parity.
    pub number: usize,
    /// `true` for a blank page inserted solely to satisfy left/right parity.
    pub blank: bool,
    /// Full page rectangle in page-local coordinates.
    pub rect: Rect,
    /// Content rectangle inside the margins, in page-local coordinates.
    pub content_rect: Rect,
    /// The page style used for this pagination run.
    pub style: PageStyle,
    /// The source document y-range `[start, end)` mapped to this page
    /// (empty for blank pages).
    pub band: (f32, f32),
    /// Sliced box-tree fragments for this page (empty for blank pages).
    pub boxes: Vec<LayoutBox>,
}

impl PageBox {
    /// `true` when no box fragment was placed on this page.
    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// All text fragments on this page, in tree order.
    ///
    /// A text box stores its placed fragments on itself while its block
    /// container stores the same fragments again inside its line boxes. The
    /// line view is authoritative; the box view is used only as a fallback
    /// for trees with no line boxes.
    pub fn text_fragments(&self) -> Vec<&TextFragment> {
        let mut out = Vec::new();
        for b in &self.boxes {
            collect_line_fragments(b, &mut out);
        }
        if !out.is_empty() {
            return out;
        }
        for b in &self.boxes {
            collect_own_fragments(b, &mut out);
        }
        out
    }

    /// The page's placed text, in tree order (whitespace already collapsed by
    /// the layout pass).
    pub fn text(&self) -> String {
        self.text_fragments()
            .into_iter()
            .map(|f| f.text.as_str())
            .collect()
    }

    /// Depth-first search for the fragment of the box built from DOM `node`.
    pub fn find_by_node(&self, node: NodeId) -> Option<&LayoutBox> {
        self.boxes.iter().find_map(|b| b.find_by_node(node))
    }
}

/// Slices `layout` into pages of `page_width` × `page_height` CSS pixels with
/// zero margins.
///
/// This is the simple entry point; use [`paginate_with_margins`] or
/// [`paginate_with_style`] to apply page margins.
pub fn paginate(layout: &LayoutResult, page_width: f32, page_height: f32) -> Vec<PageBox> {
    paginate_with_style(layout, &PageStyle::new(page_width, page_height))
}

/// Like [`paginate`], with explicit page margins.
pub fn paginate_with_margins(
    layout: &LayoutResult,
    page_width: f32,
    page_height: f32,
    margin: PageMargins,
) -> Vec<PageBox> {
    let mut style = PageStyle::new(page_width, page_height);
    style.margin = margin;
    paginate_with_style(layout, &style)
}

/// Slices `layout` using a full [`PageStyle`] (size plus margins).
///
/// Always returns at least one page, even for an empty document. A degenerate
/// page (non-positive content width or height) produces a single empty page.
pub fn paginate_with_style(layout: &LayoutResult, style: &PageStyle) -> Vec<PageBox> {
    let content_w = style.content_width();
    let content_h = style.content_height();
    let doc_top = 0.0f32;
    let doc_bottom = layout
        .content_height
        .max(subtree_bottom(&layout.root))
        .max(doc_top);

    let empty_page = |index: usize, number: usize, band: (f32, f32), blank: bool| PageBox {
        index,
        number,
        blank,
        rect: Rect::new(0.0, 0.0, style.width, style.height),
        content_rect: Rect::new(style.margin.left, style.margin.top, content_w, content_h),
        style: *style,
        band,
        boxes: Vec::new(),
    };

    if content_w <= EPS || content_h <= EPS {
        return vec![empty_page(0, 1, (doc_top, doc_bottom), false)];
    }

    // 1. Collect forced cuts and keep-intact extents from the box tree.
    let mut points: Vec<BreakPoint> = Vec::new();
    let mut avoid: Vec<(f32, f32)> = Vec::new();
    collect_breaks(&layout.root, content_h, &mut points, &mut avoid);
    points.retain(|p| p.pos > doc_top + EPS && p.pos < doc_bottom - EPS);
    points.sort_by(|a, b| {
        a.pos
            .partial_cmp(&b.pos)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut forced: Vec<BreakPoint> = Vec::new();
    for p in points {
        if let Some(last) = forced.last_mut() {
            if (last.pos - p.pos).abs() <= EPS {
                // A side requirement is stronger than a plain forced break.
                if last.side == PageSide::Any && p.side != PageSide::Any {
                    last.side = p.side;
                }
                continue;
            }
        }
        forced.push(p);
    }

    // 2. Walk page bands from the top of the document.
    let mut pages: Vec<PageBox> = Vec::new();
    let mut cursor = doc_top;
    let mut number = 1usize;
    // Defensive bound: every iteration advances `cursor` by > EPS, so this is
    // never reached for real documents; it protects against pathological NaN
    // geometry producing an infinite loop.
    let mut guard = 0usize;
    while guard < 1_000_000 {
        guard += 1;
        if cursor >= doc_bottom - EPS {
            if pages.is_empty() {
                pages.push(empty_page(0, 1, (doc_top, doc_top), false));
            }
            break;
        }

        // A forced side requirement at this boundary is applied before the
        // content page is emitted (covers both forced and natural cuts).
        if cursor > doc_top + EPS {
            if let Some(p) = forced.iter().find(|p| (p.pos - cursor).abs() <= EPS) {
                if p.side != PageSide::Any {
                    let want_odd = p.side == PageSide::Right;
                    if (number % 2 == 1) != want_odd {
                        pages.push(empty_page(pages.len(), number, (cursor, cursor), true));
                        number += 1;
                    }
                }
            }
        }

        let natural_end = (cursor + content_h).min(doc_bottom);
        let mut end = natural_end;
        let mut forced_cut = false;

        // Forced cuts strictly inside this page end it early.
        for p in &forced {
            if p.pos > cursor + EPS && p.pos <= natural_end + EPS && p.pos < end - EPS {
                end = p.pos;
                forced_cut = true;
            }
        }

        // `break-inside: avoid` moves a natural cut before a block that would
        // be split, provided the block starts after this page's cursor.
        if !forced_cut {
            let mut best: Option<f32> = None;
            for &(top, bottom) in &avoid {
                if top > cursor + EPS && top < end - EPS && bottom > end + EPS {
                    best = Some(best.map_or(top, |cur: f32| cur.min(top)));
                }
            }
            if let Some(top) = best {
                end = top;
            }
        }

        if end <= cursor + EPS {
            end = natural_end;
        }

        let boxes = slice_boxes(&layout.root, cursor, end, style);
        pages.push(PageBox {
            index: pages.len(),
            number,
            blank: false,
            rect: Rect::new(0.0, 0.0, style.width, style.height),
            content_rect: Rect::new(style.margin.left, style.margin.top, content_w, content_h),
            style: *style,
            band: (cursor, end),
            boxes,
        });
        number += 1;
        cursor = end;
    }
    pages
}

// ---------------------------------------------------------------------------
// Break collection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct BreakPoint {
    pos: f32,
    side: PageSide,
}

fn forced_side(value: BreakValue) -> Option<PageSide> {
    match value {
        BreakValue::Always | BreakValue::Page => Some(PageSide::Any),
        BreakValue::Left => Some(PageSide::Left),
        BreakValue::Right => Some(PageSide::Right),
        BreakValue::Auto | BreakValue::Avoid => None,
    }
}

fn collect_breaks(
    b: &LayoutBox,
    content_h: f32,
    points: &mut Vec<BreakPoint>,
    avoid: &mut Vec<(f32, f32)>,
) {
    // CSS fragmentation properties apply to block-level boxes; inline runs
    // and atomic inline content do not introduce page boundaries here.
    if b.is_block_level() {
        let top = b.border_box.y;
        let bottom = b.border_box.bottom();
        if let Some(side) = forced_side(b.style.break_before) {
            points.push(BreakPoint { pos: top, side });
        }
        if let Some(side) = forced_side(b.style.break_after) {
            points.push(BreakPoint { pos: bottom, side });
        }
        let height = bottom - top;
        if b.style.break_inside == BreakValue::Avoid && height > EPS && height <= content_h + EPS {
            avoid.push((top, bottom));
        }
    }
    for child in &b.children {
        collect_breaks(child, content_h, points, avoid);
    }
}

fn subtree_bottom(b: &LayoutBox) -> f32 {
    let mut bottom = b
        .border_box
        .bottom()
        .max(b.padding_box.bottom())
        .max(b.content_box.bottom());
    for line in &b.lines {
        bottom = bottom.max(line.y + line.height);
    }
    for fragment in &b.fragments {
        bottom = bottom.max(fragment.y + fragment.height);
    }
    for child in &b.children {
        bottom = bottom.max(subtree_bottom(child));
    }
    bottom
}

// ---------------------------------------------------------------------------
// Tree slicing
// ---------------------------------------------------------------------------

fn slice_boxes(root: &LayoutBox, top: f32, bottom: f32, style: &PageStyle) -> Vec<LayoutBox> {
    let dx = style.margin.left;
    let dy = style.margin.top - top;
    slice_box(root, top, bottom, dx, dy).into_iter().collect()
}

fn slice_box(b: &LayoutBox, top: f32, bottom: f32, dx: f32, dy: f32) -> Option<LayoutBox> {
    let mut out = b.clone();
    out.border_box = clip_rect(b.border_box, top, bottom, dx, dy);
    out.padding_box = clip_rect(b.padding_box, top, bottom, dx, dy);
    out.content_box = clip_rect(b.content_box, top, bottom, dx, dy);
    out.clip_rect = b.clip_rect.map(|r| clip_rect(r, top, bottom, dx, dy));
    out.lines = b
        .lines
        .iter()
        .filter_map(|line| clip_line(line, top, bottom, dx, dy))
        .collect();
    out.fragments = b
        .fragments
        .iter()
        .filter_map(|fragment| clip_fragment(fragment, top, bottom, dx, dy))
        .collect();
    out.children = b
        .children
        .iter()
        .filter_map(|child| slice_box(child, top, bottom, dx, dy))
        .collect();

    let intersects = b.border_box.bottom() > top + EPS && b.border_box.y < bottom - EPS;
    let has_content =
        !out.lines.is_empty() || !out.fragments.is_empty() || !out.children.is_empty();
    if intersects || has_content {
        Some(out)
    } else {
        None
    }
}

fn clip_rect(r: Rect, top: f32, bottom: f32, dx: f32, dy: f32) -> Rect {
    let y0 = r.y.max(top);
    let y1 = r.bottom().min(bottom);
    Rect::new(r.x + dx, y0 + dy, r.width, (y1 - y0).max(0.0))
}

fn clip_fragment(
    f: &TextFragment,
    top: f32,
    bottom: f32,
    dx: f32,
    dy: f32,
) -> Option<TextFragment> {
    let y0 = f.y.max(top);
    let y1 = (f.y + f.height).min(bottom);
    if y1 <= y0 + EPS {
        return None;
    }
    let mut out = f.clone();
    out.x += dx;
    out.y = y0 + dy;
    out.height = y1 - y0;
    Some(out)
}

fn clip_line(l: &LineFragment, top: f32, bottom: f32, dx: f32, dy: f32) -> Option<LineFragment> {
    let y0 = l.y.max(top);
    let y1 = (l.y + l.height).min(bottom);
    let fragments: Vec<TextFragment> = l
        .fragments
        .iter()
        .filter_map(|f| clip_fragment(f, top, bottom, dx, dy))
        .collect();
    if y1 <= y0 + EPS && fragments.is_empty() {
        return None;
    }
    let mut out = l.clone();
    out.x += dx;
    out.y = y0 + dy;
    out.height = (y1 - y0).max(0.0);
    out.fragments = fragments;
    Some(out)
}

fn collect_line_fragments<'a>(b: &'a LayoutBox, out: &mut Vec<&'a TextFragment>) {
    for line in &b.lines {
        out.extend(line.fragments.iter());
    }
    for child in &b.children {
        collect_line_fragments(child, out);
    }
}

fn collect_own_fragments<'a>(b: &'a LayoutBox, out: &mut Vec<&'a TextFragment>) {
    out.extend(b.fragments.iter());
    for child in &b.children {
        collect_own_fragments(child, out);
    }
}

// The end-to-end parity tests live in `src/tests/pagination_tests.rs`.
