//! Style: selector matching, cascade, inheritance, computed styles.
//!
//! **Frozen contract**: the public types in this file (especially
//! [`ComputedStyle`]) are the interface consumed by `gudea-layout`. Their
//! public shape may be extended additively but not changed.
//!
//! # Coverage and status
//!
//! - [`StyleEngine::compute`] (matching + cascade + inheritance + value
//!   computation for the frozen property set) — **Implemented and tested**
//!   (see [`crate::matching`], [`crate::cascade`], [`crate::values`],
//!   [`crate::compute`] for the exact semantics and documented
//!   limitations).
//! - Author origin with `!important`, specificity and source order
//!   (registration order) — **Implemented and tested**. User/UA stylesheet
//!   origins beyond the UA `display` default table — **Planned**
//!   ([`crate::cascade`]).
//! - Inherited properties: `color`, `font-size`, `font-weight`,
//!   `line-height`, `text-align`, `white-space`; everything else resets to
//!   its initial value; `inherit`/`initial`/`unset` supported —
//!   **Implemented and tested**.
//! - Per-side border colors ([`ComputedStyle::border_color`], an additive
//!   extension of the frozen contract): `border-color` (1–4 values),
//!   `border-top-color`/`border-right-color`/`border-bottom-color`/
//!   `border-left-color`, and the color component of the `border`
//!   shorthand — **Implemented and tested**. The CSS initial value
//!   `currentColor` resolves at compute time to the element's computed
//!   `color`, so default behavior (borders painting in `color`) is
//!   unchanged. `border-color` is **not** inherited. `border-style` stays
//!   unmodeled: borders render as solid fills at the declared width
//!   regardless of any declared style (**Documented**, never faked).
//! - Flexbox properties (`display: flex`/`inline-flex`, `flex-direction`,
//!   `flex-wrap` (`nowrap`/`wrap`/`wrap-reverse`), `justify-content`
//!   (including `space-evenly`), `align-items`,
//!   `align-self`, `flex-grow`/`flex-shrink`/`flex-basis`, `order`, `row-gap`/
//!   `column-gap` and the `gap` shorthand) — **Implemented and tested**.
//!   `baseline` alignment remains an invalid declaration (documented, never
//!   faked).
//! - Grid properties (`display: grid`/`inline-grid`, `grid-template-columns`/
//!   `grid-template-rows`, `grid-column-gap`/`grid-row-gap` aliases, and
//!   `grid-{column,row}-{start,end}`) — **Implemented and tested**. Values are
//!   parsed by [`gudea_css::grid`] into fixed-capacity, `Copy` fields of
//!   [`ComputedStyle`]; unsupported values are invalid declarations. Layout
//!   consumes them in `gudea-layout` (see its documented grid subset).
//! - `float: left|right|none` and `clear: none|left|right|both`
//!   ([`Float`], [`Clear`]) — **Implemented and tested**. Both are
//!   non-inherited with CSS initial value `none`; `inline-start`/`inline-end`
//!   and other `clear` keywords are invalid declarations (documented, never
//!   faked). Layout consumes these in `gudea-layout` (see its documented
//!   float subset).
//! - Fragmentation properties `break-before` / `break-after` / `break-inside`
//!   ([`BreakValue`]) — **Implemented and tested** as non-inherited computed
//!   data with the six shared `auto|always|avoid|page|left|right` keywords
//!   (initial `auto`); other values are invalid declarations. `gudea-layout`
//!   consumes them in its documented paged-media subset. [`PageStyle`] and
//!   [`PageMargins`] carry page geometry; [`crate::page`] derives them from
//!   the structured `@page` data parsed by `gudea-css`.
//! - Table properties: the `display` values `table`, `table-row`,
//!   `table-cell`, `table-header-group`, `table-row-group`,
//!   `table-footer-group` and `inline-table`, plus `border-collapse`
//!   (`separate`/`collapse`, initial `separate`), `border-spacing` (1–2
//!   lengths, initial `0 0`), `table-layout` (`auto`/`fixed`, initial `auto`)
//!   and `vertical-align` (`top`/`middle`/`bottom` plus the `baseline` initial
//!   value) — **Implemented and tested** (see [`crate::values`],
//!   [`crate::compute`]). All four new properties are non-inherited;
//!   `table-caption`, `contents` and other display values remain invalid.
//!   Layout consumes them in `gudea-layout` (see its documented table
//!   subset).
//! - `html`/`body` default to `display: Block` (and the rest of the UA
//!   element table applies) regardless of which sheets are registered;
//!   author declarations still cascade over UA defaults normally —
//!   **Implemented and tested**.
//! - Non-element nodes (text/comment/doctype/document/unknown ids) compute
//!   to [`ComputedStyle::default`] — **Implemented and tested**.
//! - Media-query condition evaluation against a caller-supplied viewport
//!   ([`crate::media`], with [`StyleEngine::set_viewport`] and
//!   [`StyleEngine::compute_with_viewport`]) — **Implemented and tested**.
//! - Custom properties (`--x`) with `var()` substitution, fallbacks, cycle
//!   detection and inheritance ([`crate::variables`]) — **Implemented and
//!   tested**.
//! - Transition/animation **property data model** (`transition-*`,
//!   `animation-*`, `transition`/`animation` shorthands) parsed into fixed,
//!   `Copy` structured lists ([`TransitionList`], [`AnimationList`]) and
//!   pure cubic-bezier timing math ([`crate::animation`]) — **Implemented and
//!   tested**. Deterministic interpolation of animated styles from an
//!   injected clock ([`crate::interpolation`], [`crate::interpolate`],
//!   [`crate::TransitionDriver`]) is **Implemented and tested**; change
//!   detection, rAF integration, compositing, frame rendering and keyframes
//!   beyond from/to remain non-goals. Style invalidation caching — **Planned**.

use gudea_css::{GridLine, Stylesheet, TrackList};
use gudea_dom::{Document, NodeId};

use crate::animation::{AnimationList, TransitionList};
use crate::container::ContainerSize;
use crate::media::Viewport;

pub use crate::animation::{
    Fixed, NameList, TimeList, TimingList, MAX_ANIMATIONS, MAX_LAYERS, MAX_TRANSITIONS, NAME_LEN,
};

/// CSS `display` values relevant to layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    ListItem,
    // --- CSS table display values (documented subset) ---
    /// A block-level table (`display: table`).
    Table,
    /// An atomic inline-level table (`display: inline-table`).
    InlineTable,
    /// A table row (`display: table-row`).
    TableRow,
    /// A table cell (`display: table-cell`).
    TableCell,
    /// A row group: `table-header-group`, `table-row-group` or
    /// `table-footer-group` (all three share one layout box kind).
    TableHeaderGroup,
    TableRowGroup,
    TableFooterGroup,
    None,
}

/// Computed `flex-direction` (CSS Display Overflow / Flexbox §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// Computed `flex-wrap`. Only `nowrap`, `wrap` and `wrap-reverse` are
/// supported (Wave 19 — layout reverses the cross axis for `wrap-reverse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

/// Computed `justify-content` (main-axis distribution).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Computed `align-items` (cross-axis alignment of flex items).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    Center,
    FlexStart,
    FlexEnd,
}

/// Computed `align-self` (per-item override of `align-items`).
///
/// `Auto` defers to the container's `align-items` at layout time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignSelf {
    Auto,
    Stretch,
    Center,
    FlexStart,
    FlexEnd,
}

/// A CSS length-ish value: `<length>`, `<percentage>`, or `auto`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeValue {
    Auto,
    Px(f32),
    Percent(f32),
}

/// Per-edge `auto`-able sizes (margins, insets).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSizes {
    pub top: SizeValue,
    pub right: SizeValue,
    pub bottom: SizeValue,
    pub left: SizeValue,
}

/// Per-edge resolved pixel sizes (padding, borders).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeF32 {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for EdgeSizes {
    /// All-zero margins/insets (the [`ComputedStyle::default`] values).
    fn default() -> Self {
        EdgeSizes {
            top: SizeValue::Px(0.0),
            right: SizeValue::Px(0.0),
            bottom: SizeValue::Px(0.0),
            left: SizeValue::Px(0.0),
        }
    }
}

impl Default for EdgeF32 {
    /// All-zero padding/border widths (the [`ComputedStyle::default`]
    /// values).
    fn default() -> Self {
        EdgeF32 {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }
    }
}

/// CSS `box-sizing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

/// CSS `position`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionMode {
    Static,
    Relative,
    Absolute,
    Fixed,
}

/// Computed `float`. The documented subset is `left`/`right`/`none`;
/// `inline-start`/`inline-end` are invalid declarations (never faked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

/// Computed `clear`. `none`/`left`/`right`/`both` are supported; other
/// keywords are invalid declarations (never faked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

/// Computed `break-before` / `break-after` / `break-inside`
/// ([CSS Fragmentation](/dev/?spec=CSS-FRAG-1)). The documented subset is the
/// six `auto|always|avoid|page|left|right` keywords shared by the three
/// properties (CSS also allows `column-*` and other values; those are
/// invalid declarations here, never faked).
///
/// - `always` and `page` force a page break at the boundary.
/// - `left` / `right` force a break and additionally require the following
///   page to be a left (even) or right (odd) page; the paginator may insert a
///   blank page to satisfy that parity.
/// - `avoid` is stored as computed data. For `break-inside` it keeps a block
///   intact in the documented subset; for `break-before` / `break-after` it
///   is a soft hint treated as `auto` by the paginator (documented non-goal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakValue {
    Auto,
    Always,
    Avoid,
    Page,
    Left,
    Right,
}

/// Page geometry (absolute CSS pixels) used by the pagination pass.
///
/// Additive data type; the screen layout path never reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageMargins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for PageMargins {
    fn default() -> Self {
        PageMargins {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }
    }
}

/// A page rectangle: full size plus the margins that inset the content area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageStyle {
    pub width: f32,
    pub height: f32,
    pub margin: PageMargins,
}

impl PageStyle {
    /// A page of the given full size with zero margins.
    pub fn new(width: f32, height: f32) -> Self {
        PageStyle {
            width,
            height,
            margin: PageMargins::default(),
        }
    }

    /// Width of the content area inside the margins (never negative).
    pub fn content_width(&self) -> f32 {
        (self.width - self.margin.left - self.margin.right).max(0.0)
    }

    /// Height of the content area inside the margins (never negative).
    pub fn content_height(&self) -> f32 {
        (self.height - self.margin.top - self.margin.bottom).max(0.0)
    }
}

/// Computed `border-collapse` (CSS 2.1 §17.6.2). The initial value is
/// `separate`; `collapse` suppresses table border spacing. Borders are still
/// painted per cell (they are not merged with neighbours — documented).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderCollapse {
    Separate,
    Collapse,
}

/// Resolved `border-spacing` (CSS 2.1 §17.6.2.1): horizontal then vertical
/// spacing between cell borders. Both components are resolved pixels; the
/// initial value is `0px 0px`. Used only in the `separate` border model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderSpacing {
    pub horizontal: f32,
    pub vertical: f32,
}

impl Default for BorderSpacing {
    fn default() -> Self {
        BorderSpacing {
            horizontal: 0.0,
            vertical: 0.0,
        }
    }
}

/// Computed `table-layout` (CSS 2.1 §17.5). `fixed` sizes columns from the
/// first row's explicit widths and distributes the rest; `auto` sizes columns
/// from cell content. Initial value: `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableLayout {
    Auto,
    Fixed,
}

/// Computed `vertical-align` for table cell content (the documented subset is
/// `top`/`middle`/`bottom`; `baseline`, the CSS initial value, top-aligns
/// content in this engine — other keywords are invalid declarations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
}

/// Computed `text-align` (`start`/`end` map to `Left`/`Right`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Computed `white-space`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpaceMode {
    Normal,
    Pre,
    Nowrap,
}

/// Computed `overflow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowMode {
    Visible,
    Hidden,
    Auto,
    Scroll,
}

/// An sRGB color with alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
}

/// Per-side computed border colors (the `border-*-color` longhands).
///
/// The CSS initial value of every side is `currentColor`, resolved at
/// compute time to the element's computed [`ComputedStyle::color`].
/// [`BorderColors::default`] is that resolution for the default `color`
/// ([`Color::BLACK`]), so a default-built style paints borders in black —
/// exactly the pre-extension behavior (borders painted in `color`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BorderColors {
    pub top: Color,
    pub right: Color,
    pub bottom: Color,
    pub left: Color,
}

impl Default for BorderColors {
    fn default() -> Self {
        BorderColors {
            top: Color::BLACK,
            right: Color::BLACK,
            bottom: Color::BLACK,
            left: Color::BLACK,
        }
    }
}

/// The fully computed style of one element — the frozen input to layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedStyle {
    pub display: DisplayMode,
    pub width: SizeValue,
    pub height: SizeValue,
    pub margin: EdgeSizes,
    /// Resolved pixels (percentages resolved; `auto` treated as zero).
    pub padding: EdgeF32,
    /// Resolved pixels (only `px`/`em`/percent widths supported).
    pub border_width: EdgeF32,
    /// Per-side border colors. The CSS initial value (`currentColor`) is
    /// resolved at compute time to the element's computed [`Self::color`].
    pub border_color: BorderColors,
    pub box_sizing: BoxSizing,
    pub position: PositionMode,
    /// `float` (initial `none`, non-inherited).
    pub float: Float,
    /// `clear` (initial `none`, non-inherited).
    pub clear: Clear,
    // --- Fragmentation properties (additive, all non-inherited) ---
    /// `break-before` (initial `auto`, non-inherited). Consumed by
    /// `gudea-layout`'s paged-media paginator; screen layout ignores it.
    pub break_before: BreakValue,
    /// `break-after` (initial `auto`, non-inherited).
    pub break_after: BreakValue,
    /// `break-inside` (initial `auto`, non-inherited).
    pub break_inside: BreakValue,
    // --- CSS table properties (additive extension of the frozen contract) ---
    /// `border-collapse` (initial `separate`, non-inherited).
    pub border_collapse: BorderCollapse,
    /// `border-spacing` (initial `0px 0px`, non-inherited; resolved pixels).
    pub border_spacing: BorderSpacing,
    /// `table-layout` (initial `auto`, non-inherited).
    pub table_layout: TableLayout,
    /// `vertical-align` (initial `baseline`, non-inherited). Only the
    /// `top`/`middle`/`bottom` subset affects table cell content.
    pub vertical_align: VerticalAlign,
    pub top: SizeValue,
    pub right: SizeValue,
    pub bottom: SizeValue,
    pub left: SizeValue,
    /// Used font size in pixels (em resolved at compute time).
    pub font_size: f32,
    pub font_weight: u16,
    /// Used line height in pixels (`normal` computed as 1.2 × font-size).
    pub line_height: f32,
    pub text_align: TextAlign,
    pub white_space: WhiteSpaceMode,
    pub overflow_x: OverflowMode,
    pub overflow_y: OverflowMode,
    pub color: Color,
    pub background_color: Color,
    /// CSS `opacity` (`0.0`–`1.0`, initial `1`). Additive extension of the
    /// frozen contract; consumed by animated-style interpolation. Layout and
    /// painting do not otherwise use it in this milestone.
    pub opacity: f32,
    // --- Flexbox (additive extension of the frozen contract) ---
    /// `flex-direction` (initial `row`).
    pub flex_direction: FlexDirection,
    /// `flex-wrap` (initial `nowrap`).
    pub flex_wrap: FlexWrap,
    /// `justify-content` (initial `flex-start`).
    pub justify_content: JustifyContent,
    /// `align-items` (initial `stretch`).
    pub align_items: AlignItems,
    /// `align-self` (initial `auto`).
    pub align_self: AlignSelf,
    /// `flex-grow` (initial `0`). Non-negative.
    pub flex_grow: f32,
    /// `flex-shrink` (initial `1`). Non-negative.
    pub flex_shrink: f32,
    /// `flex-basis` (initial `auto`); percentages stay in [`SizeValue`].
    pub flex_basis: SizeValue,
    /// `order` (initial `0`, non-inherited): flex items are laid out in
    /// ascending order, stable for ties (document order wins).
    pub order: i32,
    /// `row-gap`: resolved against the content-box height (0 when indefinite).
    pub row_gap: SizeValue,
    /// `column-gap`: resolved against the content-box width.
    pub column_gap: SizeValue,
    // --- CSS Grid (additive extension of the frozen contract) ---
    /// `grid-template-columns`: explicit column breadths (`none` = empty).
    pub grid_template_columns: TrackList,
    /// `grid-template-rows`: explicit row breadths (`none` = empty).
    pub grid_template_rows: TrackList,
    /// `grid-column-start` (initial `auto`).
    pub grid_column_start: GridLine,
    /// `grid-column-end` (initial `auto`).
    pub grid_column_end: GridLine,
    /// `grid-row-start` (initial `auto`).
    pub grid_row_start: GridLine,
    /// `grid-row-end` (initial `auto`).
    pub grid_row_end: GridLine,
    // --- Transitions / animations (additive extension) ---
    ///
    /// Computed `transition-*` layers. The timing data model lives in
    /// [`crate::animation`]; an interpolated style is produced by
    /// [`crate::interpolate`] / [`crate::TransitionDriver`].
    pub transitions: TransitionList,
    /// Computed `animation-*` layers. The timing data model lives in
    /// [`crate::animation`]; interpolation is driven from from/to styles
    /// (no keyframe source is modeled — see [`crate::interpolation`]).
    pub animations: AnimationList,
}

impl Default for ComputedStyle {
    /// CSS initial values for the properties in this contract.
    fn default() -> Self {
        ComputedStyle {
            display: DisplayMode::Inline,
            width: SizeValue::Auto,
            height: SizeValue::Auto,
            margin: EdgeSizes {
                top: SizeValue::Px(0.0),
                right: SizeValue::Px(0.0),
                bottom: SizeValue::Px(0.0),
                left: SizeValue::Px(0.0),
            },
            padding: EdgeF32 {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            border_width: EdgeF32 {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            border_color: BorderColors::default(),
            box_sizing: BoxSizing::ContentBox,
            position: PositionMode::Static,
            float: Float::None,
            clear: Clear::None,
            break_before: BreakValue::Auto,
            break_after: BreakValue::Auto,
            break_inside: BreakValue::Auto,
            border_collapse: BorderCollapse::Separate,
            border_spacing: BorderSpacing::default(),
            table_layout: TableLayout::Auto,
            vertical_align: VerticalAlign::Baseline,
            top: SizeValue::Auto,
            right: SizeValue::Auto,
            bottom: SizeValue::Auto,
            left: SizeValue::Auto,
            font_size: 16.0,
            font_weight: 400,
            line_height: 19.2,
            text_align: TextAlign::Left,
            white_space: WhiteSpaceMode::Normal,
            overflow_x: OverflowMode::Visible,
            overflow_y: OverflowMode::Visible,
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            opacity: 1.0,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: SizeValue::Auto,
            order: 0,
            row_gap: SizeValue::Px(0.0),
            column_gap: SizeValue::Px(0.0),
            grid_template_columns: TrackList::empty(),
            grid_template_rows: TrackList::empty(),
            grid_column_start: GridLine::Auto,
            grid_column_end: GridLine::Auto,
            grid_row_start: GridLine::Auto,
            grid_row_end: GridLine::Auto,
            transitions: TransitionList::default(),
            animations: AnimationList::default(),
        }
    }
}

/// The style engine: registered stylesheets, viewport, optional single query
/// container, and cascade/compute machinery. A container size is opt-in
/// ([`StyleEngine::with_container_size`]); without one, `@container` rules
/// are skipped and [`StyleEngine::compute`] behaves as before.
pub struct StyleEngine {
    sheets: Vec<Stylesheet>,
    viewport: Viewport,
    container: Option<ContainerSize>,
}

impl StyleEngine {
    /// Creates a style engine with no author sheets (initial values only)
    /// and the default [`Viewport`] (800×600 CSS px at DPR 1). No query
    /// container is present, so `@container` rules do not apply.
    pub fn new() -> Self {
        StyleEngine {
            sheets: Vec::new(),
            viewport: Viewport::default(),
            container: None,
        }
    }

    /// Creates a style engine with a caller-supplied viewport context.
    pub fn with_viewport(viewport: Viewport) -> Self {
        StyleEngine {
            sheets: Vec::new(),
            viewport,
            container: None,
        }
    }

    /// Creates a style engine with a single query container of the given
    /// content-box size. Additive: [`Self::new`] and [`Self::compute`] keep
    /// their previous behavior (no container context, `@container` skipped).
    pub fn with_container_size(size: ContainerSize) -> Self {
        StyleEngine {
            sheets: Vec::new(),
            viewport: Viewport::default(),
            container: Some(size),
        }
    }

    /// Replaces the viewport used by subsequent [`Self::compute`] calls.
    /// Existing computed styles are not invalidated or recomputed.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.viewport = viewport;
    }

    /// The viewport currently used for media-query evaluation.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Supplies (or clears, with `None`) the single query container used by
    /// subsequent [`Self::compute`] calls.
    pub fn set_container_size(&mut self, size: Option<ContainerSize>) {
        self.container = size;
    }

    /// The query container size currently in effect, if any.
    pub fn container_size(&self) -> Option<ContainerSize> {
        self.container
    }

    /// Registers an author stylesheet (cascade order = registration order).
    pub fn add_stylesheet(&mut self, sheet: Stylesheet) {
        self.sheets.push(sheet);
    }

    /// Returns the registered sheets in cascade order.
    pub fn stylesheets(&self) -> &[Stylesheet] {
        &self.sheets
    }

    /// Computes the style of one element: selector matching, cascade
    /// (origin/importance/specificity/source order), inheritance, and value
    /// computation for the frozen property set.
    ///
    /// Non-element nodes (text, comments, doctype, the document node) and
    /// unknown node ids return [`ComputedStyle::default`]. Elements get
    /// their computed style regardless of any registered sheets (UA
    /// defaults + inheritance always apply; `html`/`body` default to
    /// `display: Block` from the UA table).
    ///
    /// **Implemented and tested** — see [`crate::compute`] for the exact
    /// value-computation semantics and documented limitations.
    pub fn compute(&self, doc: &Document, id: NodeId) -> ComputedStyle {
        self.compute_with_viewport(doc, id, self.viewport)
    }

    /// Computes a style with an explicit viewport, overriding the engine's
    /// stored viewport for this call (useful for one-off layout probes).
    pub fn compute_with_viewport(
        &self,
        doc: &Document,
        id: NodeId,
        viewport: Viewport,
    ) -> ComputedStyle {
        crate::compute::compute_for_node(&self.sheets, doc, id, viewport, self.container)
    }

    /// Computes a style with an explicit query container size, overriding the
    /// engine's stored container for this call (useful for one-off probes).
    /// The stored viewport is still used.
    pub fn compute_with_container_size(
        &self,
        doc: &Document,
        id: NodeId,
        size: ContainerSize,
    ) -> ComputedStyle {
        crate::compute::compute_for_node(&self.sheets, doc, id, self.viewport, Some(size))
    }
}

impl Default for StyleEngine {
    fn default() -> Self {
        Self::new()
    }
}
