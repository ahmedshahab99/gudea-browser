//! Box-tree construction from a DOM subtree plus computed styles.
//!
//! Rules implemented:
//! * `display: none` drops the element subtree entirely.
//! * `display: block` builds a [`BoxKind::Block`] box; `display: flex` builds
//!   [`BoxKind::Flex`] and `display: inline-flex` builds
//!   [`BoxKind::InlineFlex`] (the documented Flexbox subset is laid out by
//!   `crate::flex`).
//! * `display: grid` builds [`BoxKind::Grid`] and `display: inline-grid`
//!   builds [`BoxKind::InlineGrid`] (the documented Grid subset is laid out by
//!   `crate::grid`; grid children are blockified grid items with no anonymous
//!   block wrapping).
//! * In a flex container every in-flow child is blockified into a flex item;
//!   contiguous inline children (text runs) become one anonymous flex item.
//! * `display: list-item` builds a block-level [`BoxKind::ListItem`] with a
//!   [`BoxKind::Marker`] child (simplified: a fixed `"• "` string; counters
//!   and `marker-position` are **Planned**).
//! * `display: inline` builds [`BoxKind::Inline`] boxes; `display:
//!   inline-block` builds atomic [`BoxKind::InlineBlock`] boxes.
//! * The CSS table display values build [`BoxKind::Table`],
//!   [`BoxKind::InlineTable`], [`BoxKind::TableRowGroup`],
//!   [`BoxKind::TableRow`] and [`BoxKind::TableCell`] boxes (laid out by
//!   `crate::table`). Table internals are not wrapped in anonymous blocks;
//!   cell content is a block container.
//! * Block containers with mixed block-level and inline-level children wrap
//!   maximal runs of inline-level children in anonymous block boxes.
//! * Absolutely/fixed positioned elements are blockified and kept as children
//!   of their DOM parent; layout skips them in normal flow and positions them
//!   in the positioning pass.

use gudea_dom::{Document, NodeData, NodeId};
use gudea_engine::style::{
    ComputedStyle, DisplayMode, EdgeF32, EdgeSizes, Float, PositionMode, SizeValue,
};

use crate::image::{parse_length_attr, CachedImage, ImageBox, ImageCache, ImageSize};
use crate::model::{BoxKind, LayoutBox};
use crate::style_source::StyleSource;

/// The simplified list-item marker text (bullet + space).
pub const MARKER_TEXT: &str = "\u{2022} ";

/// Synthetic [`ImageCache`] key prefix for `<canvas>` bitmaps. The leading
/// NUL makes collisions with real `src` strings impossible in practice
/// (a `src` attribute value containing NUL is not a resolvable URL anyway),
/// and the renderer recognizes the prefix to skip painting handle-less
/// canvas boxes (transparent) instead of the broken-image placeholder.
pub const CANVAS_CACHE_KEY_PREFIX: &str = "\u{0}canvas:";

/// The synthetic cache key under which the embedder supplies one canvas
/// element's rasterized bitmap. Keyed by arena index: stable within a
/// single layout pass over one document, which is the only lifetime a
/// cache entry needs.
pub fn canvas_cache_key(id: NodeId) -> String {
    format!("{CANVAS_CACHE_KEY_PREFIX}{}", id.index())
}

/// Parses a `<canvas>` dimension attribute: a non-negative decimal integer
/// (0 allowed — a zero-sized canvas is legal), falling back to `default`
/// (300 for width, 150 for height) when missing or unparsable, mirroring
/// the HTML spec's "rules for parsing non-negative integers" fallback.
fn parse_canvas_dimension(value: Option<&str>, default: u32) -> u32 {
    let Some(v) = value else { return default };
    let v = v.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return default;
    }
    v.parse::<u32>().unwrap_or(default)
}

/// How a box participates in its parent's content model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Block,
    Inline,
    OutOfFlow,
}

/// Builds the box tree for the subtree rooted at `root`.
///
/// Returns `None` when the root itself is `display: none`. Text nodes take
/// the style of their parent element; elements take their computed style from
/// `styles` (missing entries are initial values).
pub fn build_box_tree(doc: &Document, root: NodeId, styles: &dyn StyleSource) -> Option<LayoutBox> {
    let empty = ImageCache::new();
    build_box_tree_with_images(doc, root, styles, &empty)
}

/// Like [`build_box_tree`], but resolves `<img>` elements against a decoded
/// [`ImageCache`]. Missing sources become documented broken-image boxes.
pub fn build_box_tree_with_images(
    doc: &Document,
    root: NodeId,
    styles: &dyn StyleSource,
    images: &ImageCache,
) -> Option<LayoutBox> {
    let initial = ComputedStyle::default();
    build_node(doc, root, styles, &initial, images).map(|(b, _level)| b)
}

fn is_out_of_flow(style: &ComputedStyle) -> bool {
    matches!(style.position, PositionMode::Absolute | PositionMode::Fixed)
}

fn build_node(
    doc: &Document,
    id: NodeId,
    styles: &dyn StyleSource,
    inherited: &ComputedStyle,
    images: &ImageCache,
) -> Option<(LayoutBox, Level)> {
    match doc.data(id)? {
        NodeData::Comment(_) | NodeData::Doctype { .. } => None,
        NodeData::Text(text) => {
            let mut b = LayoutBox::new(BoxKind::Text, *inherited, Some(id));
            b.text = Some(text.clone());
            Some((b, Level::Inline))
        }
        NodeData::Document | NodeData::DocumentFragment => {
            // The document node acts as a block container with initial style
            // (a template contents fragment is likewise a transparent block
            // container when laid out directly).
            let style = ComputedStyle {
                display: DisplayMode::Block,
                ..ComputedStyle::default()
            };
            let mut b = LayoutBox::new(BoxKind::Block, style, Some(id));
            b.children = build_children(doc, id, styles, &style, BoxKind::Block, images);
            Some((b, Level::Block))
        }
        NodeData::Element { tag_name, .. } => {
            let style = styles.style(doc, id);
            if style.display == DisplayMode::None {
                return None;
            }
            let out_of_flow = is_out_of_flow(&style);
            let is_img = tag_name.eq_ignore_ascii_case("img");
            let is_canvas = tag_name.eq_ignore_ascii_case("canvas");
            let kind = if out_of_flow {
                // Absolutely/fixed positioned boxes are blockified
                // (documented simplification). Out-of-flow wins over float:
                // `float` is ignored on absolutely positioned boxes.
                BoxKind::Block
            } else if style.float != Float::None {
                // Floats are blockified by CSS, but this engine models them
                // as atomic inline-level boxes so surrounding line boxes can
                // wrap around them (documented float subset).
                BoxKind::Float
            } else if is_img || is_canvas {
                // A replaced element: atomic inline by default, block-like
                // when CSS says so (see `LayoutBox::is_block_level`).
                // `<canvas>` shares the image box machinery: its bitmap
                // arrives through the same cache under a synthetic key
                // (see `canvas_cache_key`).
                BoxKind::Image
            } else {
                match style.display {
                    DisplayMode::Block => BoxKind::Block,
                    DisplayMode::Flex => BoxKind::Flex,
                    DisplayMode::InlineFlex => BoxKind::InlineFlex,
                    DisplayMode::Grid => BoxKind::Grid,
                    DisplayMode::InlineGrid => BoxKind::InlineGrid,
                    DisplayMode::ListItem => BoxKind::ListItem,
                    DisplayMode::Inline => BoxKind::Inline,
                    DisplayMode::InlineBlock => BoxKind::InlineBlock,
                    DisplayMode::Table => BoxKind::Table,
                    DisplayMode::InlineTable => BoxKind::InlineTable,
                    DisplayMode::TableRow => BoxKind::TableRow,
                    DisplayMode::TableCell => BoxKind::TableCell,
                    DisplayMode::TableHeaderGroup
                    | DisplayMode::TableRowGroup
                    | DisplayMode::TableFooterGroup => BoxKind::TableRowGroup,
                    DisplayMode::None => return None,
                }
            };
            let mut b = LayoutBox::new(kind, style, Some(id));
            // Min/max sizes, `order` and `align-content` are not inherited;
            // only the element itself carries them. Anonymous blocks, markers
            // and text runs keep `LayoutExtras::default()` (no constraints).
            b.extras = styles.layout_extras(doc, id);
            if is_img {
                let src = doc.attribute(id, "src").unwrap_or("").to_string();
                let cached = images
                    .get(&src)
                    .cloned()
                    .unwrap_or_else(CachedImage::broken);
                let aw = parse_length_attr(doc.attribute(id, "width"));
                let ah = parse_length_attr(doc.attribute(id, "height"));
                b.image = Some(ImageBox::from_cached(&src, &cached, aw, ah));
            } else if is_canvas {
                // `<canvas>` is a replaced element whose intrinsic size is
                // its content attributes (defaults 300×150) and whose
                // bitmap is supplied by the embedder through the image
                // cache under a synthetic per-node key. On a cache miss
                // (plain `layout_document` without a browser pipeline) the
                // box still gets the spec intrinsic size with no handle;
                // the renderer paints nothing for handle-less canvas boxes
                // (transparent), never the broken-image placeholder.
                let key = canvas_cache_key(id);
                let aw = parse_canvas_dimension(doc.attribute(id, "width"), 300);
                let ah = parse_canvas_dimension(doc.attribute(id, "height"), 150);
                let cached = images.get(&key).cloned().unwrap_or_else(|| CachedImage {
                    size: ImageSize::new(aw, ah),
                    handle: None,
                    broken: false,
                });
                b.image = Some(ImageBox::from_cached(&key, &cached, Some(aw), Some(ah)));
            }
            let level = if out_of_flow {
                Level::OutOfFlow
            } else if b.is_block_level() {
                Level::Block
            } else {
                Level::Inline
            };
            b.children = build_children(doc, id, styles, &style, kind, images);
            Some((b, level))
        }
    }
}

fn build_children(
    doc: &Document,
    parent: NodeId,
    styles: &dyn StyleSource,
    parent_style: &ComputedStyle,
    parent_kind: BoxKind,
    images: &ImageCache,
) -> Vec<LayoutBox> {
    let mut raw: Vec<(LayoutBox, Level)> = Vec::new();
    if parent_kind == BoxKind::ListItem {
        let mut marker = LayoutBox::new(BoxKind::Marker, *parent_style, None);
        marker.text = Some(MARKER_TEXT.to_string());
        raw.push((marker, Level::Inline));
    }
    for &child in doc.children(parent) {
        if let Some((b, level)) = build_node(doc, child, styles, parent_style, images) {
            // A block-level child inside an inline box becomes an atomic
            // inline (documented simplification of the CSS "split the inline
            // box" algorithm).
            let level = if level == Level::Block && parent_kind == BoxKind::Inline {
                Level::Inline
            } else {
                level
            };
            raw.push((b, level));
        }
    }

    let flex_container = matches!(parent_kind, BoxKind::Flex | BoxKind::InlineFlex);
    let block_container = matches!(
        parent_kind,
        BoxKind::Block
            | BoxKind::AnonymousBlock
            | BoxKind::ListItem
            | BoxKind::InlineBlock
            | BoxKind::TableCell
    );
    let has_block = raw.iter().any(|(_, l)| *l == Level::Block);
    if !flex_container && (!block_container || !has_block) {
        // Inline context (or block container with only inline-level content):
        // children stay as they are; out-of-flow boxes are skipped by layout.
        return raw.into_iter().map(|(b, _)| b).collect();
    }

    // Mixed content: wrap runs of inline-level boxes in anonymous blocks.
    let mut out: Vec<LayoutBox> = Vec::new();
    let mut run: Vec<LayoutBox> = Vec::new();
    for (b, level) in raw {
        match level {
            Level::Block => {
                flush_anonymous_run(&mut run, &mut out, parent_style);
                out.push(b);
            }
            Level::Inline => run.push(b),
            Level::OutOfFlow => out.push(b),
        }
    }
    flush_anonymous_run(&mut run, &mut out, parent_style);
    out
}

fn flush_anonymous_run(
    run: &mut Vec<LayoutBox>,
    out: &mut Vec<LayoutBox>,
    parent_style: &ComputedStyle,
) {
    if run.is_empty() {
        return;
    }
    let mut anon = LayoutBox::new(BoxKind::AnonymousBlock, anonymous_style(parent_style), None);
    anon.children = std::mem::take(run);
    out.push(anon);
}

/// Style of an anonymous block box: inherits from the parent but has block
/// display and zero margin/padding/border, and is always statically
/// positioned.
fn anonymous_style(parent: &ComputedStyle) -> ComputedStyle {
    let mut s = *parent;
    s.display = DisplayMode::Block;
    s.margin = EdgeSizes {
        top: SizeValue::Px(0.0),
        right: SizeValue::Px(0.0),
        bottom: SizeValue::Px(0.0),
        left: SizeValue::Px(0.0),
    };
    s.padding = EdgeF32 {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    s.border_width = EdgeF32 {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    s.position = PositionMode::Static;
    s.top = SizeValue::Auto;
    s.right = SizeValue::Auto;
    s.bottom = SizeValue::Auto;
    s.left = SizeValue::Auto;
    s
}
