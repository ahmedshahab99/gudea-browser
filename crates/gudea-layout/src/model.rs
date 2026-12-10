//! The layout output model: the [`LayoutBox`] tree with absolute geometry.
//!
//! After [`crate::layout_document`] returns, every box carries absolute
//! coordinates in CSS pixels relative to the viewport top-left corner.
//! Each box records its border, padding and content rects; containers of
//! inline content additionally record per-line fragment info; boxes with
//! `overflow != visible` record a clip rect.

use gudea_dom::NodeId;
use gudea_engine::style::{ComputedStyle, DisplayMode};

use crate::constraints::LayoutExtras;
use crate::geometry::Rect;
use crate::image::ImageBox;

/// The role a box plays in the box tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    /// A principal block-level box (`display: block`, also used for
    /// out-of-flow boxes).
    Block,
    /// A block-level flex container (`display: flex`).
    Flex,
    /// An atomic inline-level flex container (`display: inline-flex`).
    InlineFlex,
    /// A block-level grid container (`display: grid`).
    Grid,
    /// An atomic inline-level grid container (`display: inline-grid`).
    InlineGrid,
    /// An anonymous block box wrapping stray inline content in a block
    /// container.
    AnonymousBlock,
    /// A list item: block-level, with a [`BoxKind::Marker`] child.
    ListItem,
    /// An inline box (`display: inline`).
    Inline,
    /// An atomic inline box (`display: inline-block`).
    InlineBlock,
    /// A floated box (`float: left|right`). It is an atomic, out-of-normal-flow
    /// inline-level box: line boxes wrap around it and it stacks with other
    /// floats on the same side (see `crate::inline`).
    Float,
    /// A text run (one DOM text node).
    Text,
    /// A list-item marker (simplified: a fixed `"• "` string).
    Marker,
    /// A replaced `<img>` element. It is an atomic inline-level box by
    /// default (normal HTML participation); when its computed `display` is
    /// block-like, [`LayoutBox::is_block_level`] reports it as block-level so
    /// it participates in block formatting normally too.
    Image,
    /// A block-level table (`display: table`). Its children are rows and/or
    /// row groups; laid out by [`crate::table`].
    Table,
    /// An atomic inline-level table (`display: inline-table`), laid out by
    /// [`crate::table`] as a shrink-to-fit atomic inline box.
    InlineTable,
    /// A table row group (`table-header-group`/`table-row-group`/
    /// `table-footer-group`). Internal box laid out by [`crate::table`].
    TableRowGroup,
    /// A table row (`display: table-row`). Internal box laid out by
    /// [`crate::table`].
    TableRow,
    /// A table cell (`display: table-cell`). Its content is laid out by
    /// [`crate::block`] at the column width from [`crate::table`].
    TableCell,
}

impl BoxKind {
    /// `true` for block-level boxes (they occupy whole lines in their
    /// containing block).
    pub fn is_block_level(self) -> bool {
        matches!(
            self,
            BoxKind::Block
                | BoxKind::Flex
                | BoxKind::Grid
                | BoxKind::AnonymousBlock
                | BoxKind::ListItem
                | BoxKind::Table
                | BoxKind::TableRowGroup
        )
    }

    /// `true` for inline-level boxes (text runs, inline boxes, atomic boxes).
    pub fn is_inline_level(self) -> bool {
        !self.is_block_level()
    }
}

/// One piece of laid-out text within a line box.
#[derive(Debug, Clone, PartialEq)]
pub struct TextFragment {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The used font size of the fragment.
    pub font_size: f32,
    /// The placed text (whitespace already collapsed per `white-space`).
    pub text: String,
    /// The DOM text node this fragment came from, if any.
    pub node: Option<NodeId>,
}

/// One line box of an inline formatting context.
#[derive(Debug, Clone, PartialEq)]
pub struct LineFragment {
    /// Zero-based index of the line within its container.
    pub line_index: usize,
    /// Left edge of the line content after `text-align`.
    pub x: f32,
    /// Top edge of the line box.
    pub y: f32,
    /// Width of the line content (sum of fragment widths).
    pub width: f32,
    /// Height of the line box (max line-height of its items).
    pub height: f32,
    /// The placed text fragments of this line, left to right.
    pub fragments: Vec<TextFragment>,
}

/// A laid-out box with absolute geometry.
#[derive(Debug, Clone)]
pub struct LayoutBox {
    /// The role of this box in the tree.
    pub kind: BoxKind,
    /// The DOM element/text node this box was built from, if any.
    pub node: Option<NodeId>,
    /// The computed style driving this box (inherited for text boxes).
    pub style: ComputedStyle,
    /// Layout-only style inputs not carried by the frozen [`ComputedStyle`]:
    /// min/max size constraints, flex `order`, `align-content`, the
    /// `space-evenly` `justify-content` value and grid `minmax()` track
    /// overrides (see [`crate::constraints`]).
    /// Supplied by the style source; defaults to "no constraints".
    pub extras: LayoutExtras,
    /// The text of [`BoxKind::Text`] / [`BoxKind::Marker`] boxes.
    pub text: Option<String>,
    /// Absolute border-box rectangle.
    pub border_box: Rect,
    /// Absolute padding-box rectangle (inside the border).
    pub padding_box: Rect,
    /// Absolute content-box rectangle (inside the padding).
    pub content_box: Rect,
    /// Line boxes for containers of inline content (empty otherwise).
    pub lines: Vec<LineFragment>,
    /// Per-line fragments of this box when it is an inline-level box
    /// ([`BoxKind::Text`], [`BoxKind::Inline`], [`BoxKind::Marker`]).
    pub fragments: Vec<TextFragment>,
    /// Clip rectangle for boxes with `overflow != visible`.
    pub clip_rect: Option<Rect>,
    /// Replaced-image data, present only for [`BoxKind::Image`] boxes. The
    /// renderer uses it to emit a `DrawImage` command (or a placeholder).
    pub image: Option<ImageBox>,
    /// Child boxes in document order.
    pub children: Vec<LayoutBox>,
}

impl LayoutBox {
    /// Creates a box with zeroed geometry and no children.
    pub fn new(kind: BoxKind, style: ComputedStyle, node: Option<NodeId>) -> Self {
        LayoutBox {
            kind,
            node,
            style,
            extras: LayoutExtras::default(),
            text: None,
            border_box: Rect::ZERO,
            padding_box: Rect::ZERO,
            content_box: Rect::ZERO,
            lines: Vec::new(),
            fragments: Vec::new(),
            clip_rect: None,
            image: None,
            children: Vec::new(),
        }
    }

    /// `true` when this box occupies whole lines in its containing block.
    ///
    /// This is [`BoxKind::is_block_level`] plus the replaced-image rule: an
    /// `<img>` whose computed `display` is block-like participates as a block
    /// (normal block/inline participation), while the default inline image is
    /// an atomic inline box.
    pub fn is_block_level(&self) -> bool {
        self.kind.is_block_level()
            || (self.kind == BoxKind::Image
                && matches!(
                    self.style.display,
                    DisplayMode::Block
                        | DisplayMode::Flex
                        | DisplayMode::Grid
                        | DisplayMode::ListItem
                ))
    }

    /// `true` when this box participates as an inline-level box.
    pub fn is_inline_level(&self) -> bool {
        !self.is_block_level()
    }

    /// Moves this box and its entire subtree by `(dx, dy)`.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.border_box.translate(dx, dy);
        self.padding_box.translate(dx, dy);
        self.content_box.translate(dx, dy);
        if let Some(clip) = self.clip_rect.as_mut() {
            clip.translate(dx, dy);
        }
        for fragment in self.fragments.iter_mut() {
            fragment.x += dx;
            fragment.y += dy;
        }
        for line in self.lines.iter_mut() {
            line.x += dx;
            line.y += dy;
            for fragment in line.fragments.iter_mut() {
                fragment.x += dx;
                fragment.y += dy;
            }
        }
        for child in self.children.iter_mut() {
            child.translate(dx, dy);
        }
    }

    /// Moves this box and its subtree so its border-box top-left is `(x, y)`.
    pub fn place_at(&mut self, x: f32, y: f32) {
        let dx = x - self.border_box.x;
        let dy = y - self.border_box.y;
        self.translate(dx, dy);
    }

    /// `true` when the box is taken out of normal flow (`position: absolute`
    /// or `position: fixed`).
    pub fn is_out_of_flow(&self) -> bool {
        matches!(
            self.style.position,
            gudea_engine::style::PositionMode::Absolute | gudea_engine::style::PositionMode::Fixed
        )
    }

    /// Depth-first search for the box built from DOM node `node`.
    pub fn find_by_node(&self, node: NodeId) -> Option<&LayoutBox> {
        if self.node == Some(node) {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find_by_node(node))
    }

    /// Mutable depth-first search for the box built from DOM node `node`.
    pub fn find_by_node_mut(&mut self, node: NodeId) -> Option<&mut LayoutBox> {
        if self.node == Some(node) {
            return Some(self);
        }
        self.children
            .iter_mut()
            .find_map(|c| c.find_by_node_mut(node))
    }
}

/// The result of laying out a document subtree.
#[derive(Debug, Clone)]
pub struct LayoutResult {
    /// The laid-out box tree, absolute coordinates.
    pub root: LayoutBox,
    /// The viewport rectangle the layout was performed in.
    pub viewport: Rect,
    /// Total height occupied by the root box including its margins.
    pub content_height: f32,
}
