//! # gudea-layout
//!
//! GUDEA's layout engine: box-tree construction from a styled DOM and the
//! layout algorithms (block formatting, inline formatting and line breaking,
//! floats, positioning, overflow clipping).
//!
//! The engine consumes fully computed styles
//! ([`gudea_engine::style::ComputedStyle`], a frozen contract) through a
//! [`style_source::StyleSource`], so tests build styles directly and never
//! run the cascade. Text measurement goes through the [`text::TextMeasurer`]
//! trait; the built-in [`text::FixedWidthMeasurer`] is a clearly-labelled
//! placeholder until the font stack lands.
//!
//! ## Pipeline
//!
//! 1. [`build_box_tree`] — DOM subtree + computed styles to a box tree
//!    (anonymous blocks, `display: none` pruning, list-item markers).
//! 2. Block/inline layout — width/height resolution (auto margins,
//!    percentages, `box-sizing`), margin collapsing, line building and word
//!    wrapping. Floats are placed from the available line and shorten the
//!    line boxes beside them; `clear` pushes the next block below floats.
//!    Flex containers use [`flex`] instead (main-axis sizing and
//!    distribution, cross-axis alignment, wrapping, item `order`,
//!    `align-content` and `justify-content: space-evenly`); grid containers
//!    use [`grid`] (explicit tracks incl. layout-owned `minmax()`, gaps,
//!    sparse auto-placement, numeric line/span placement, block-axis
//!    alignment). The four min/max size
//!    constraints are clamped in every path with exact
//!    [`BoxSizing`](gudea_engine::style::BoxSizing) interaction (see
//!    [`constraints`]). Table containers use [`table`] (rows/cells, fixed and
//!    auto column sizing, border spacing, cell heights and cell vertical
//!    alignment). In-tree coordinates:
//!    absolute `x`, `y` relative to the box's own border top; the parent then
//!    places the box.
//! 3. [`positioning_pass`]-style positioning — relative offsets shift
//!    subtrees after layout; absolute/fixed boxes are laid out against the
//!    nearest positioned ancestor's padding box (or the viewport for
//!    `fixed`). Out-of-flow boxes are skipped by normal flow.
//! 4. Overflow — boxes with `overflow != visible` record a clip rect
//!    (their padding box).
//!
//! ## Coordinate system
//!
//! All output rects ([`model::LayoutBox`]) are absolute CSS pixels from the
//! viewport top-left. Each box exposes `border_box`, `padding_box`,
//! `content_box`; containers of inline content expose `lines` (line boxes
//! with per-line text fragments); inline-level boxes expose their
//! `fragments`.
//!
//! ## Documented simplifications
//!
//! * List markers are a fixed `"• "` string (counters/`marker-position`
//!   **Planned**).
//! * Absolutely positioned boxes are blockified. Flexbox supports the
//!   documented subset in [`flex`] (including `wrap-reverse`; no `baseline`). Grid
//!   supports the documented subset in [`grid`] (no named lines/areas,
//!   `auto-fit`/`auto-fill`, dense packing, subgrid, full alignment or
//!   fragmentation). Min/max constraints are layout-owned inputs supplied via
//!   [`StyleSource`] because the engine's `ComputedStyle` is a frozen contract;
//!   see [`constraints`].
//! * The static position of an absolute box is the containing block's
//!   padding-box top-left; `position: fixed` is absolute against the viewport.
//! * Line breaking happens at collapsed whitespace and around atomic inline
//!   boxes only (UAX #14 **Planned**); `vertical-align` is **Planned** —
//!   items are top-aligned in their line box; inline boxes report a union
//!   rect across their line fragments (per-line inline border boxes
//!   **Planned**); `calc()` is a non-goal in the CSS/engine crates, so
//!   constraints carry only `px`/`%`/`auto` (already-resolved `calc()` results
//!   would arrive as `px`); percentage heights against an auto-height
//!   containing block compute to `auto` (CSS-conformant).
//!
//! ## Coverage
//!
//! **Implemented and tested** (see `src/tests/`, real `cargo test` output):
//! * Box tree: block boxes, inline boxes, anonymous block boxes around stray
//!   inline content, `display: none` subtree pruning, list items with the
//!   simplified marker, inline-block atomic boxes.
//! * Block formatting: containing-block width resolution (`width: auto`
//!   fill, explicit `px`/percentage widths against the containing block),
//!   auto margins (absorb and center), horizontal margin over-constraint
//!   resolution (LTR right margin), padding/border arithmetic for both
//!   `box-sizing: content-box` and `border-box`, height resolution
//!   (auto = content height, `px`, percentage against a definite height).
//! * Margin collapsing: adjacent siblings, parent/first-child,
//!   parent/last-child (auto height, no padding/border separator), no
//!   collapse when padding/border separates, zero-height collapsible boxes.
//! * Hit-testing: [`hit_test`] maps a CSS-pixel point to the box chain under
//!   it (reverse paint order, ancestor clips, fragment-rect inline hits).
//! * Inline formatting: word wrapping at collapsed whitespace at a given
//!   viewport width, `white-space: normal`/`pre`/`nowrap`, `text-align:
//!   left`/`center`/`right`, line-height-driven multi-line heights (n lines
//!   → n × line-height), line fragments with x/width per line.
//! * Flexbox: `flex-direction` (incl. reverse), `nowrap`/`wrap`,
//!   `flex-grow`/`flex-shrink`/`flex-basis`, `justify-content` (incl.
//!   `space-evenly`), `align-items`/`align-self`, item `order`, gap, nested
//!   flex containers, and `align-content` (`stretch`/`flex-start`/`center`/
//!   `flex-end`/`space-between`/`space-around`) for wrapped lines.
//! * Grid: `px`/`%`/`fr` tracks with `repeat()`, row/column gaps, sparse
//!   row-major auto-placement, explicit line numbers (incl. negative) and
//!   `span N`, mixed explicit/auto items, `align-items`/`align-self`,
//!   nested grids and `inline-grid`. `minmax()` track *sizing* is
//!   implemented against the layout-owned track model supplied via
//!   [`LayoutExtras`] (authored-CSS parsing is blocked in
//!   `gudea-css`/`gudea-engine`; see [`grid`]).
//! * Size constraints: `min-width`/`max-width`/`min-height`/`max-height` on
//!   block, flex and grid items with `px`/percentage values, `min` winning
//!   over `max`, and exact `content-box`/`border-box` interaction.
//! * Floats (documented subset): `float: left|right` boxes stack from the
//!   available line, their width/margins form the footprint, line boxes wrap
//!   on the space left between left and right floats, the footprint is
//!   clamped inside the containing block, and `clear: left|right|both` moves
//!   the next block below it. Floats are out of flow (they do not stretch
//!   their parent) and interact with relative/absolute positioning.
//! * Positioning: absolute boxes resolved from `top`/`right`/`bottom`/`left`
//!   with explicit sizes, absolute boxes filling both insets, absolute boxes
//!   against the nearest positioned ancestor's padding box, `position:
//!   fixed` against the viewport, relative offsets (percentages against the
//!   containing block) without affecting siblings.
//! * Overflow: clip rects recorded on boxes with `overflow != visible`.
//! * Replaced `<img>` boxes ([`image`]): intrinsic sizing from decoded
//!   dimensions, HTML `width`/`height` presentational hints, aspect-ratio
//!   preservation when only one axis is given, block/inline participation,
//!   a documented placeholder box for broken sources, and a 64-entry LRU
//!   decode cache keyed by source string.
//! * Tables ([`table`], documented subset): `display: table`/`inline-table`
//!   with `table-row`/`table-cell` and the three row-group displays;
//!   `table-layout: fixed` (explicit first-row widths, leftover distributed)
//!   and `auto` (content-sized columns, leftover distributed); row heights
//!   from cell content; `border-collapse: collapse|separate` with
//!   `border-spacing`; cell padding/border; `vertical-align:
//!   top|middle|bottom`; nested tables and `inline-table` shrink-to-fit.
//! * Paged media ([`pagination`], documented subset): [`paginate`] slices the
//!   screen layout into [`PageBox`]es with page margins, repeats spanning
//!   boxes/lines/fragments with page-local y offsets, honors forced
//!   `break-before`/`break-after` (`always|page|left|right`, including blank
//!   pages for left/right parity) and `break-inside: avoid` at block
//!   boundaries. The screen layout path is unchanged. `@page` data is parsed
//!   in `gudea-css` and bridged to [`gudea_engine::style::PageStyle`] in
//!   `gudea_engine::page`.
//!
//! **Implemented but not fully tested**:
//! * Shrink-to-fit widths (inline-block `width: auto`, absolute boxes with a
//!   single inset) — measured via the placeholder
//!   [`text::FixedWidthMeasurer`]; approximate min/max-content widths.
//! * [`style_source::StyleEngine`] as a [`style_source::StyleSource`]
//!   (integration wiring awaiting the style crate's `compute`).
//!
//! **Partially implemented**:
//! * Inline boxes: horizontal margin/padding/border affect inline spacing;
//!   the box rect is the union of its fragments across lines (per-line inline
//!   border boxes are not produced).
//! * Preformatted text: `\n` breaks and preserved whitespace; trailing
//!   newline emits an empty final line.
//!
//! **Planned** (unsupported — not faked):
//! * Full CSS 2.1 table layout (see [`table`] for the supported subset and
//!   non-goals: no row/col spans without span data, no table caption,
//!   no border merging in `collapse` mode, no vertical border-spacing
//!   collapsing, no table fragmentation). Baseline alignment,
//!   intrinsic flex sizing and column fragmentation. Grid
//!   non-goals (all unsupported,
//!   never faked): implicit named lines/areas, `auto-fit`/`auto-fill`,
//!   dense packing, subgrid, `justify-items`/`justify-self`/`align-content`,
//!   `fit-content()`, grid item `order`, grid fragmentation, and `minmax()`
//!   in authored CSS (parser-owned by `gudea-css`/`gudea-engine`; layout-side
//!   `minmax()` sizing via [`LayoutExtras`] is implemented, see [`grid`]).
//!   `calc()`-based constraints are unsupported: the CSS/engine crates reject
//!   `calc()` and [`SizeValue`](gudea_engine::style::SizeValue) has no variant
//!   for it; a pre-resolved `px` result is of course accepted.
//! * Full CSS 2.1 float rules beyond the documented subset: float
//!   fragmentation/line wrapping onto a new row, `shape-outside`, floats in
//!   table formatting contexts, BFC-root float containment via `overflow`,
//!   float placement against block-level (non-line) boxes, and exact
//!   margin-collapsing interactions with `clear`.
//! * `vertical-align`, baseline alignment, font shaping/fallback, real font
//!   metrics (the fixed-width measurer is a placeholder).
//! * Line breaking at arbitrary script boundaries (UAX #14), `text-align:
//!   justify`, bidirectional text.
//! * Column fragmentation, running headers/footers, page counters, widows/
//!   orphans, table/float/flex/grid fragmentation beyond geometric slicing
//!   (see [`pagination`] for the documented paged-media subset), scrollbars,
//!   `overflow: auto/scroll` behavior (clip rects are recorded; scrolling is
//!   not implemented).
//! * `z-index` and painting order.
//!
//! **Blocked**: none.

#![forbid(unsafe_code)]

pub mod constraints;
pub mod geometry;
pub mod hit;
pub mod image;
pub mod model;
pub mod pagination;
pub mod style_source;
pub mod text;

mod block;
mod flex;
mod grid;
mod inline;
mod position;
mod table;
mod tree;

pub use constraints::{
    AlignContent, LayoutConstraints, LayoutExtras, LayoutJustifyContent, LayoutTrackBreadth,
    LayoutTrackList, MAX_LAYOUT_TRACKS,
};
pub use geometry::Rect;
pub use hit::{hit_test, HitPath};
pub use image::{
    parse_length_attr, CachedImage, ImageBox, ImageCache, ImageHandle, ImageSize,
    BROKEN_IMAGE_SIZE, DEFAULT_IMAGE_CACHE_CAP,
};
pub use model::{BoxKind, LayoutBox, LayoutResult, LineFragment, TextFragment};
pub use pagination::{paginate, paginate_with_margins, paginate_with_style, PageBox};
pub use style_source::{StyleMap, StyleSource};
pub use text::{FixedWidthMeasurer, TextMeasurer};
pub use tree::{
    build_box_tree, build_box_tree_with_images, canvas_cache_key, CANVAS_CACHE_KEY_PREFIX,
    MARKER_TEXT,
};

use gudea_dom::{Document, NodeId};

/// Lays out the subtree rooted at `root` for a viewport of
/// `viewport_width` × `viewport_height` CSS pixels.
///
/// `styles` supplies computed styles (see [`style_source::StyleSource`]);
/// `measurer` supplies text metrics (see [`text::TextMeasurer`]). Returns
/// `None` when the root is `display: none`.
///
/// The returned [`LayoutResult`] holds the box tree with absolute geometry,
/// the viewport rect and the total content height (root margin box height).
pub fn layout_document(
    doc: &Document,
    root: NodeId,
    styles: &dyn StyleSource,
    measurer: &dyn TextMeasurer,
    viewport_width: f32,
    viewport_height: f32,
) -> Option<LayoutResult> {
    let empty = ImageCache::new();
    layout_document_with_images(
        doc,
        root,
        styles,
        measurer,
        viewport_width,
        viewport_height,
        &empty,
    )
}

/// Lays out a document with decoded images available for `<img>` elements.
///
/// `images` is a cache keyed by the exact `src` string (see [`ImageCache`]).
/// Each `<img>` is built as a replaced [`BoxKind::Image`] with intrinsic
/// sizing from the cached dimensions and its HTML `width`/`height`
/// attributes; missing or broken entries produce the documented placeholder
/// box. All other stages are identical to [`layout_document`].
pub fn layout_document_with_images(
    doc: &Document,
    root: NodeId,
    styles: &dyn StyleSource,
    measurer: &dyn TextMeasurer,
    viewport_width: f32,
    viewport_height: f32,
    images: &ImageCache,
) -> Option<LayoutResult> {
    let mut root_box = tree::build_box_tree_with_images(doc, root, styles, images)?;
    let viewport = Rect::new(0.0, 0.0, viewport_width, viewport_height);
    let cb = block::ContainingBlock {
        x: 0.0,
        width: viewport_width,
        height: Some(viewport_height),
    };
    let m = block::layout_block(
        &mut root_box,
        &cb,
        block::WidthMode::Fill,
        None,
        true,
        measurer,
    );
    // Normal flow leaves the root at the viewport origin already; the
    // positioning pass makes everything final absolute.
    let ctx = position::PosCtx {
        relative_w: viewport_width,
        relative_h: viewport_height,
        abs_cb: viewport,
    };
    position::positioning_pass(&mut root_box, &ctx, measurer, &viewport);
    position::apply_clip_rects(&mut root_box);
    let content_height = m.margin_top + m.border_box_height + m.margin_bottom;
    Some(LayoutResult {
        root: root_box,
        viewport,
        content_height,
    })
}

#[cfg(test)]
mod tests;
