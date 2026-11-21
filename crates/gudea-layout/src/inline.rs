//! Inline formatting context: line building, word wrapping, text alignment.
//!
//! Line-breaking rules (documented simplifications; UAX #14 is **Planned**):
//! * `white-space: normal` — whitespace runs collapse to one space; words
//!   wrap at collapsed whitespace; whitespace dropped at line start/end.
//! * `white-space: nowrap` — like normal but no wrapping.
//! * `white-space: pre` — whitespace preserved; breaks only at `\n`; long
//!   lines overflow (no wrapping).
//! * A break opportunity exists at collapsed whitespace and around atomic
//!   inline boxes; words never break mid-word (arbitrary script boundaries
//!   are **Planned**).
//! * `vertical-align` is **Planned**: items are top-aligned in the line box.

use gudea_dom::NodeId;
use gudea_engine::style::{TextAlign, WhiteSpaceMode};

use crate::block::{self, ContainingBlock, WidthMode};
use crate::geometry::{resolve_or_zero, Rect};
use crate::model::{BoxKind, LayoutBox, LineFragment, TextFragment};
use crate::text::TextMeasurer;

/// One flattened inline item: a text run or an atomic box.
struct Item {
    path: Vec<usize>,
    text: Option<String>,
    atomic: bool,
    before: f32,
    after: f32,
    line_height: f32,
    font_size: f32,
    white_space: WhiteSpaceMode,
    node: Option<NodeId>,
}

/// One piece of an item placed on a line (offsets relative to the line's
/// content start).
struct Placed {
    item: usize,
    text: String,
    width: f32,
    x: f32,
    atomic: bool,
}

#[derive(Default)]
struct LineBuild {
    pieces: Vec<Placed>,
    width: f32,
    line_height: f32,
}

/// A pre-measured segment of a text item: a word or a collapsed space.
struct Seg {
    text: String,
    width: f32,
    space: bool,
}

/// Flattens the inline-level children of a block container into items.
fn flatten(boxes: &[LayoutBox], containing_width: f32) -> Vec<Item> {
    let mut out = Vec::new();
    let mut prefix = Vec::new();
    flatten_list(boxes, &mut prefix, 0.0, 0.0, containing_width, &mut out);
    out
}

/// Recursive flattener. `before`/`after` accumulate the horizontal
/// margin+padding+border spacing of enclosing inline boxes.
fn flatten_list(
    boxes: &[LayoutBox],
    prefix: &mut Vec<usize>,
    before: f32,
    after: f32,
    cw: f32,
    out: &mut Vec<Item>,
) {
    for (i, child) in boxes.iter().enumerate() {
        if child.is_out_of_flow() {
            continue;
        }
        prefix.push(i);
        match child.kind {
            BoxKind::Text | BoxKind::Marker => {
                out.push(Item {
                    path: prefix.clone(),
                    text: Some(child.text.clone().unwrap_or_default()),
                    atomic: false,
                    before,
                    after,
                    line_height: child.style.line_height,
                    font_size: child.style.font_size,
                    white_space: child.style.white_space,
                    node: child.node,
                });
            }
            BoxKind::Inline => {
                let s = child.style;
                let l = resolve_or_zero(s.margin.left, cw) + s.padding.left + s.border_width.left;
                let r = resolve_or_zero(s.margin.right, cw) + s.padding.right + s.border_width.right;
                flatten_list(&child.children, prefix, before + l, after + r, cw, out);
            }
            _ => {
                // Atomic inline: inline-block or block-in-inline.
                out.push(Item {
                    path: prefix.clone(),
                    text: None,
                    atomic: true,
                    before,
                    after,
                    line_height: child.style.line_height,
                    font_size: child.style.font_size,
                    white_space: child.style.white_space,
                    node: child.node,
                });
            }
        }
        prefix.pop();
    }
}

/// Lays out the inline content of block container `b`.
///
/// `content_width` is the available line width; `content_top` is the y of the
/// content-box top in border-top coordinates of `b`. Writes `b.lines` and the
/// fragments/rects of inline-level children. Returns the content height.
pub(crate) fn layout_inline(
    b: &mut LayoutBox,
    content_width: f32,
    content_top: f32,
    measurer: &dyn TextMeasurer,
) -> f32 {
    let content_x = b.content_box.x;
    let container_line_height = b.style.line_height;
    let text_align = b.style.text_align;
    let items = flatten(&b.children, content_width);
    if items.is_empty() {
        return 0.0;
    }

    // ---- phase 1: greedy line assembly ----
    let mut lines: Vec<LineBuild> = Vec::new();
    let mut cur = LineBuild::default();
    let mut pending_space: Option<(f32, usize)> = None;
    let mut forced_open = false;
    let mut atomics: Vec<(usize, usize, f32, f32)> = Vec::new(); // (item, line, x_rel, margin_top)

    for (idx, item) in items.iter().enumerate() {
        if item.atomic {
            let width_avail = content_width;
            let child = box_at_mut(&mut b.children, &item.path)
                .expect("inline item path must resolve");
            let cb = ContainingBlock {
                x: 0.0,
                width: width_avail,
                height: None,
            };
            let m = block::layout_block(child, &cb, WidthMode::ShrinkToFit, None, true, measurer);
            let border_offset = item.before + child.border_box.x;
            let outer_w = m.margin_box_width + item.before + item.after;
            let outer_h = (m.margin_top + m.border_box_height + m.margin_bottom)
                .max(item.line_height);
            if !cur.pieces.is_empty() && cur.width + outer_w > content_width {
                finish_line(&mut lines, &mut cur, false);
                pending_space = None;
            }
            if let Some((sw, _)) = pending_space.take() {
                if !cur.pieces.is_empty() {
                    push_text(&mut cur, idx, String::from(" "), sw);
                }
            }
            let x = cur.width;
            cur.pieces.push(Placed {
                item: idx,
                text: String::new(),
                width: outer_w,
                x,
                atomic: true,
            });
            cur.width += outer_w;
            cur.line_height = cur.line_height.max(outer_h);
            atomics.push((idx, lines.len(), x + border_offset, m.margin_top));
            forced_open = false;
            continue;
        }

        let text = item.text.clone().unwrap_or_default();
        match item.white_space {
            WhiteSpaceMode::Pre => {
                let segments: Vec<&str> = text.split('\n').collect();
                let last = segments.len() - 1;
                for (si, segment) in segments.iter().enumerate() {
                    if si > 0 {
                        finish_line(&mut lines, &mut cur, true);
                        pending_space = None;
                        forced_open = true;
                    }
                    if !segment.is_empty() {
                        let mut w = measurer.measure(segment, item.font_size);
                        if si == 0 {
                            w += item.before;
                        }
                        if si == last {
                            w += item.after;
                        }
                        push_text(&mut cur, idx, (*segment).to_string(), w);
                        cur.line_height = cur.line_height.max(item.line_height);
                        forced_open = false;
                    }
                }
            }
            WhiteSpaceMode::Normal | WhiteSpaceMode::Nowrap => {
                let breakable = item.white_space == WhiteSpaceMode::Normal;
                let segs = tokenize(&text, item.font_size, measurer);
                let n = segs.len();
                for (si, seg) in segs.iter().enumerate() {
                    let mut w = seg.width;
                    if si == 0 {
                        w += item.before;
                    }
                    if si == n - 1 {
                        w += item.after;
                    }
                    if seg.space {
                        if breakable {
                            pending_space = Some((w, idx));
                        } else {
                            if !cur.pieces.is_empty() {
                                push_text(&mut cur, idx, String::from(" "), w);
                                cur.line_height = cur.line_height.max(item.line_height);
                            }
                            forced_open = false;
                        }
                        continue;
                    }
                    let pending_w = pending_space.map(|(w, _)| w).unwrap_or(0.0);
                    let can_wrap = breakable && pending_space.is_some();
                    if can_wrap && !cur.pieces.is_empty() && cur.width + pending_w + w > content_width
                    {
                        finish_line(&mut lines, &mut cur, false);
                        pending_space = None;
                    } else if let Some((sw, _)) = pending_space.take() {
                        if !cur.pieces.is_empty() {
                            push_text(&mut cur, idx, String::from(" "), sw);
                        }
                    }
                    push_text(&mut cur, idx, seg.text.clone(), w);
                    cur.line_height = cur.line_height.max(item.line_height);
                    forced_open = false;
                }
            }
        }
    }
    finish_line(&mut lines, &mut cur, forced_open);

    // ---- phase 2: line geometry, alignment, fragments ----
    finalize(b, &items, &lines, &atomics, content_x, content_top, content_width, text_align, container_line_height)
}

fn push_text(cur: &mut LineBuild, item: usize, text: String, width: f32) {
    cur.pieces.push(Placed {
        item,
        text,
        width,
        x: cur.width,
        atomic: false,
    });
    cur.width += width;
}

fn finish_line(lines: &mut Vec<LineBuild>, cur: &mut LineBuild, keep_empty: bool) {
    if cur.pieces.is_empty() && !keep_empty {
        return;
    }
    lines.push(std::mem::take(cur));
}

/// Collapses whitespace and splits `text` into word/space segments.
fn tokenize(text: &str, font_size: f32, measurer: &dyn TextMeasurer) -> Vec<Seg> {
    let mut segs: Vec<Seg> = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !word.is_empty() {
                let width = measurer.measure(&word, font_size);
                segs.push(Seg {
                    text: std::mem::take(&mut word),
                    width,
                    space: false,
                });
            }
            if !matches!(segs.last(), Some(Seg { space: true, .. })) {
                segs.push(Seg {
                    text: String::from(" "),
                    width: measurer.measure(" ", font_size),
                    space: true,
                });
            }
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        let width = measurer.measure(&word, font_size);
        segs.push(Seg {
            text: word,
            width,
            space: false,
        });
    }
    segs
}

fn box_at_mut<'a>(boxes: &'a mut [LayoutBox], path: &[usize]) -> Option<&'a mut LayoutBox> {
    let (&first, rest) = path.split_first()?;
    let child = boxes.get_mut(first)?;
    if rest.is_empty() {
        Some(child)
    } else {
        box_at_mut(&mut child.children, rest)
    }
}

/// Writes line geometry, fragments and atomic placements into the tree.
/// Returns the content height (sum of line heights).
#[allow(clippy::too_many_arguments)]
fn finalize(
    b: &mut LayoutBox,
    items: &[Item],
    lines: &[LineBuild],
    atomics: &[(usize, usize, f32, f32)],
    content_x: f32,
    content_top: f32,
    content_width: f32,
    text_align: TextAlign,
    container_line_height: f32,
) -> f32 {
    let mut y = content_top;
    let mut line_geometry: Vec<(f32, f32)> = Vec::new(); // (y, align_dx)
    let mut line_fragments: Vec<LineFragment> = Vec::new();
    let mut item_frags: Vec<Vec<TextFragment>> = vec![Vec::new(); items.len()];

    for (li, line) in lines.iter().enumerate() {
        // The block container's own line-height acts as the CSS "strut":
        // every line box is at least that tall.
        let height = line.line_height.max(container_line_height);
        let align_dx = match text_align {
            TextAlign::Left => 0.0,
            TextAlign::Center => (content_width - line.width) / 2.0,
            TextAlign::Right => content_width - line.width,
        };
        // Merge adjacent pieces of the same item into one fragment.
        let mut frags: Vec<TextFragment> = Vec::new();
        let mut i = 0;
        while i < line.pieces.len() {
            let p = &line.pieces[i];
            if p.atomic {
                i += 1;
                continue;
            }
            let item = &items[p.item];
            let mut text = p.text.clone();
            let mut width = p.width;
            let mut j = i + 1;
            while j < line.pieces.len() && !line.pieces[j].atomic && line.pieces[j].item == p.item {
                text.push_str(&line.pieces[j].text);
                width += line.pieces[j].width;
                j += 1;
            }
            let frag = TextFragment {
                x: content_x + align_dx + p.x,
                y,
                width,
                height,
                font_size: item.font_size,
                text,
                node: item.node,
            };
            item_frags[p.item].push(frag.clone());
            frags.push(frag);
            i = j;
        }
        line_fragments.push(LineFragment {
            line_index: li,
            x: content_x + align_dx,
            y,
            width: line.width,
            height,
            fragments: frags,
        });
        line_geometry.push((y, align_dx));
        y += height;
    }

    // Place atomic inline boxes (top-aligned in their line box; the exact
    // `vertical-align` model is Planned).
    for (item_idx, line_idx, x_rel, margin_top) in atomics {
        let (line_y, align_dx) = line_geometry[*line_idx];
        let target_x = content_x + align_dx + *x_rel;
        let target_y = line_y + *margin_top;
        let item = &items[*item_idx];
        let child = box_at_mut(&mut b.children, &item.path).expect("atomic item path");
        child.place_at(target_x, target_y);
    }

    // Text boxes carry their fragments; their rect is the fragment union.
    for (idx, item) in items.iter().enumerate() {
        if item.atomic || item_frags[idx].is_empty() {
            continue;
        }
        let mut r = Rect::ZERO;
        for f in &item_frags[idx] {
            r = r.union(&Rect::new(f.x, f.y, f.width, f.height));
        }
        let child = box_at_mut(&mut b.children, &item.path).expect("text item path");
        child.fragments = std::mem::take(&mut item_frags[idx]);
        child.border_box = r;
        child.padding_box = r;
        child.content_box = r;
    }

    // Inline boxes span the union of their descendants (documented
    // simplification: per-line inline border boxes are Planned).
    for child in b.children.iter_mut() {
        if !child.is_out_of_flow() {
            finalize_inline_rects(child);
        }
    }

    b.lines = line_fragments;
    y - content_top
}

fn finalize_inline_rects(b: &mut LayoutBox) -> Rect {
    if b.kind == BoxKind::Inline {
        let mut r = Rect::ZERO;
        for child in b.children.iter_mut() {
            let cr = finalize_inline_rects(child);
            r = r.union(&cr);
        }
        if !r.is_empty() {
            b.border_box = r;
            b.padding_box = r;
            b.content_box = r;
        }
        // An inline box exposes the fragments of its descendant text runs
        // (per-line inline border boxes are Planned).
        let mut frags: Vec<TextFragment> = Vec::new();
        collect_text_fragments(b, &mut frags);
        b.fragments = frags;
        r
    } else {
        b.border_box
    }
}

fn collect_text_fragments(b: &LayoutBox, out: &mut Vec<TextFragment>) {
    match b.kind {
        BoxKind::Text | BoxKind::Marker => out.extend(b.fragments.iter().cloned()),
        BoxKind::Inline => {
            for child in &b.children {
                collect_text_fragments(child, out);
            }
        }
        _ => {}
    }
}

/// Preferred (min-content, max-content) widths of `b`'s *content*.
///
/// Used for shrink-to-fit (atomic inline boxes, absolute boxes). The
/// min-content width of a text run is its longest unbreakable word; the
/// max-content width is the whole run. These are approximations consistent
/// with the simplified line-breaking rules above.
pub(crate) fn preferred_widths(
    b: &LayoutBox,
    measurer: &dyn TextMeasurer,
    containing_width: f32,
) -> (f32, f32) {
    let kids: Vec<&LayoutBox> = b.children.iter().filter(|c| !c.is_out_of_flow()).collect();
    let block_level = kids.iter().any(|c| c.kind.is_block_level());
    let mut min = 0.0f32;
    let mut max = 0.0f32;
    for c in &kids {
        let (cmin, cmax) = pref_box(c, measurer, containing_width);
        if block_level {
            min = min.max(cmin);
            max = max.max(cmax);
        } else {
            min = min.max(cmin);
            max += cmax;
        }
    }
    (min, max)
}

fn pref_box(b: &LayoutBox, measurer: &dyn TextMeasurer, cw: f32) -> (f32, f32) {
    let s = b.style;
    let margins = resolve_or_zero(s.margin.left, cw) + resolve_or_zero(s.margin.right, cw);
    let pad_h = s.padding.left + s.padding.right + s.border_width.left + s.border_width.right;
    match b.kind {
        BoxKind::Text | BoxKind::Marker => {
            let text = b.text.clone().unwrap_or_default();
            match s.white_space {
                WhiteSpaceMode::Pre | WhiteSpaceMode::Nowrap => {
                    let w = measurer.measure(&text, s.font_size);
                    (w, w)
                }
                WhiteSpaceMode::Normal => {
                    let max = measurer.measure(&text, s.font_size);
                    let min = text
                        .split_whitespace()
                        .map(|word| measurer.measure(word, s.font_size))
                        .fold(0.0f32, f32::max);
                    (min, max)
                }
            }
        }
        _ => {
            let (mut mn, mut mx) = preferred_widths(b, measurer, cw);
            mn += margins + pad_h;
            mx += margins + pad_h;
            (mn, mx)
        }
    }
}
