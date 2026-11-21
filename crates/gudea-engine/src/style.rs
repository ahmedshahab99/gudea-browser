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
//! - `html`/`body` default to `display: Block` (and the rest of the UA
//!   element table applies) regardless of which sheets are registered;
//!   author declarations still cascade over UA defaults normally —
//!   **Implemented and tested**.
//! - Non-element nodes (text/comment/doctype/document/unknown ids) compute
//!   to [`ComputedStyle::default`] — **Implemented and tested**.
//! - Media-query condition evaluation, animations/transitions, style
//!   invalidation caching — **Planned**.

use gudea_css::Stylesheet;
use gudea_dom::{Document, NodeId};

/// CSS `display` values relevant to layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Block,
    Inline,
    InlineBlock,
    Flex,
    Grid,
    ListItem,
    None,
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
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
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
            padding: EdgeF32 { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 },
            border_width: EdgeF32 { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 },
            border_color: BorderColors::default(),
            box_sizing: BoxSizing::ContentBox,
            position: PositionMode::Static,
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
        }
    }
}

/// The style engine: registered stylesheets plus cascade/compute machinery.
pub struct StyleEngine {
    sheets: Vec<Stylesheet>,
}

impl StyleEngine {
    /// Creates a style engine with no author sheets (initial values only).
    pub fn new() -> Self {
        StyleEngine { sheets: Vec::new() }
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
        crate::compute::compute_for_node(&self.sheets, doc, id)
    }
}

impl Default for StyleEngine {
    fn default() -> Self {
        Self::new()
    }
}
