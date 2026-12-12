//! Value model, property mapping and value parsing for the frozen property
//! set of [`crate::style::ComputedStyle`].
//!
//! Declaration values are parsed from the verbatim raw value text stored by
//! `gudea-css` (re-tokenized with the real `gudea-css` tokenizer, so CSS
//! escapes and numeric syntax are handled by the same code the parser uses).
//!
//! # Coverage and status
//!
//! - Property name mapping (ASCII case-insensitive) for the frozen property
//!   set — **Implemented and tested**.
//! - Shorthands `margin`, `padding`, `border-width`, `border-color`,
//!   `border` (width and color components), `overflow` — **Implemented and
//!   tested**. The style components of `border` and the `border-style`
//!   shorthand are validated and ignored (border-style rendering is
//!   width-only: borders paint as solid fills at the declared width —
//!   **Documented**).
//! - Lengths `px` / `em` / `rem`, unitless `0`, percentages —
//!   **Implemented and tested**.
//! - Colors: all 147 CSS Color 3 named colors plus `rebeccapurple`
//!   (CSS Color 4), `transparent`, `currentcolor`, `#RGB`, `#RGBA`,
//!   `#RRGGBB`, `#RRGGBBAA`, `rgb()`/`rgba()` with integer and percentage
//!   components (comma syntax and Color 4 space syntax with `/` alpha) —
//!   **Implemented and tested** (see [`parse_color`]).
//! - CSS-wide keywords `inherit` / `initial` / `unset` on every property —
//!   **Implemented and tested**.
//! - `font-size` keywords `xx-small … xx-large`, `larger`, `smaller` —
//!   **Implemented and tested**.
//! - `font-weight` numbers 1–1000 plus `normal` / `bold` / `bolder` /
//!   `lighter` (bolder/lighter resolved with the CSS Fonts 4 threshold
//!   table) — **Implemented and tested**.
//! - `line-height`: `normal` (= 1.2 × font-size per the frozen contract),
//!   `<number>`, `<length>`, `<percentage>` — **Implemented and tested**.
//! - `text-align` `left center right start end` — **Implemented and tested**
//!   (`start`/`end` map to `Left`/`Right` per the frozen contract).
//! - `white-space` `normal pre nowrap` — **Implemented and tested**.
//! - `overflow` `visible hidden auto scroll` — **Implemented and tested**.
//! - `display` `block inline inline-block flex inline-flex grid inline-grid
//!   list-item table inline-table table-row table-cell table-header-group
//!   table-row-group table-footer-group none` — **Implemented and tested**.
//! - `float` `left right none` and `clear` `none left right both` —
//!   **Implemented and tested**. Both are non-inherited; unsupported keywords
//!   (`inline-start`, `inline-end`, etc.) are invalid declarations that fall
//!   through the cascade (never faked).
//! - Table properties: `border-collapse` (`separate`/`collapse`),
//!   `border-spacing` (1–2 non-negative `px`/`em`/`rem` lengths, unitless zero;
//!   percentages and `calc()` are non-goals), `table-layout` (`auto`/`fixed`)
//!   and `vertical-align` (`baseline`/`top`/`middle`/`bottom`) —
//!   **Implemented and tested**. All four are non-inherited; unsupported
//!   keywords are invalid declarations (never faked).
//! - Flexbox: `flex-direction` (`row`, `row-reverse`, `column`,
//!   `column-reverse`), `flex-wrap` (`nowrap`, `wrap`, `wrap-reverse`),
//!   `justify-content`
//!   (`flex-start`, `center`, `flex-end`, `space-between`, `space-around`,
//!   `space-evenly`), `order` (any `<integer>`, initial `0`),
//!   `align-items`/`align-self` (`stretch`, `center`, `flex-start`,
//!   `flex-end`, plus `auto` for `align-self`), `flex-grow`/`flex-shrink`
//!   (non-negative numbers), `flex-basis` (`auto`, `content`, lengths and
//!   percentages), `row-gap`/`column-gap` and the `gap` shorthand (1–2
//!   values) — **Implemented and tested**.
//! - Grid: `grid-template-columns`/`grid-template-rows` track breadths
//!   (`px`, `%`, `fr`, `minmax(<inflexible>, <breadth>)` — an `fr` minimum is
//!   invalid and bounds must be plain, non-math values — `repeat(n, …)`),
//!   `grid-column-gap`/`grid-row-gap`
//!   (aliases of `column-gap`/`row-gap`), and
//!   `grid-{column,row}-{start,end}` (`auto`, integer line, `span N`) —
//!   **Implemented and tested** using [`gudea_css::grid`]. Track lists are
//!   capped at `gudea_css::grid::MAX_TRACKS` because the frozen computed
//!   style is `Copy`; longer lists are invalid declarations (documented).
//!
//! - `calc()` / `min()` / `max()` / `clamp()` on box sizes (width, height,
//!   margins, insets, padding, border widths, flex-basis, gaps and grid track
//!   breadths) — **Implemented and tested** via [`crate::math`]. Expressions
//!   are parsed into a `Copy` AST and evaluated at compute time against the
//!   available unit basis. `font-size: calc(...)` is a documented non-goal.
//! - `transition` / `animation` properties (shorthands and duration,
//!   timing-function, delay, property/name longhands) parsed into fixed,
//!   `Copy` structured lists — **Implemented and tested** (see
//!   [`crate::animation`]). No clock/interpolation: documented non-goal.
//!
//! NOT supported in this milestone (documented, never faked; such
//! declarations are *invalid* and fall through the cascade):
//! - Length units other than `px`/`em`/`rem` (`pt`, `in`, `vw`, `ch`, …) —
//!   **Planned**.
//! - `hsl()`/`hwb()`/`lab()`/color functions beyond `rgb()`/`rgba()` —
//!   **Planned**.
//! - `text-align: justify` (the frozen [`TextAlign`] enum cannot represent
//!   it) — **Planned**.
//! - `white-space: pre-wrap` / `pre-line` (the frozen [`WhiteSpaceMode`]
//!   enum cannot represent them) — **Planned**.
//! - `display` values `table-caption`, `contents`, `flow-root` (the frozen
//!   [`DisplayMode`] enum cannot represent them) — **Planned**. The table
//!   display values above are supported; the UA table now maps `table`/`tr`/
//!   `td`/`th`/`thead`/`tbody`/`tfoot` to them (see [`crate::cascade`]).
//! - `position: sticky` (the frozen [`PositionMode`] enum cannot represent
//!   it) — **Planned**.
//! - `overflow: clip` — **Planned**.
//! - Flexbox keywords `baseline`/
//!   `first baseline`/`last baseline`, `stretch` for `justify-content`,
//!   `safe`/`unsafe` and `normal` variants (the frozen enums cannot
//!   represent them) — **Planned**; such declarations are invalid and fall
//!   through the cascade.
//! - `font` and `background` shorthands are unsupported declarations —
//!   **Planned**.
//! - `border-style`, in the `border` shorthand, the `border-style`
//!   shorthand and `border-*-style` longhands: parsed/validated where they
//!   occur inside supported declarations but never stored — the frozen
//!   [`crate::style::ComputedStyle`] has no border-style field and borders
//!   render as solid fills at the declared width (width-only) —
//!   **Documented**. `border-*-style` longhands are unknown properties
//!   (ignored, normal CSS behavior).
//! - Custom properties (`--x`) and `var()` are resolved *before* value
//!   parsing by [`crate::variables`] — **Implemented and tested**. A value
//!   that still cannot be parsed (e.g. an unresolvable `var()`) is invalid
//!   and falls through the cascade, as documented there.

use gudea_css::{GridLine, Token, Tokenizer, TrackBound, TrackBreadth, TrackList};

use crate::animation::{
    AnimationList, AnimationSpec, CssName, NameList, TimeList, TimingFunction, TimingList,
    TransitionList, TransitionSpec, MAX_LAYERS, NAME_LEN,
};
use crate::math::MathExpr;
use crate::style::{
    AlignItems, AlignSelf, BorderCollapse, BoxSizing, BreakValue, Clear, Color, DisplayMode,
    FlexDirection, FlexWrap, Float, JustifyContent, OverflowMode, PositionMode, TableLayout,
    TextAlign, VerticalAlign, WhiteSpaceMode,
};

/// Initial (and root fallback) font size: CSS `medium` = 16px in GUDEA.
pub(crate) const INITIAL_FONT_SIZE: f32 = 16.0;

/// A longhand property of the frozen computed-style contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Property {
    Display,
    Width,
    Height,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BoxSizing,
    Position,
    Top,
    Right,
    Bottom,
    Left,
    FontSize,
    FontWeight,
    LineHeight,
    TextAlign,
    WhiteSpace,
    OverflowX,
    OverflowY,
    Color,
    BackgroundColor,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    FlexDirection,
    FlexWrap,
    JustifyContent,
    AlignItems,
    AlignSelf,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    RowGap,
    ColumnGap,
    GridTemplateColumns,
    GridTemplateRows,
    GridColumnStart,
    GridColumnEnd,
    GridRowStart,
    GridRowEnd,
    Float,
    Clear,
    // --- Fragmentation properties (additive, all non-inherited) ---
    BreakBefore,
    BreakAfter,
    BreakInside,
    // --- CSS table properties (additive, all non-inherited) ---
    BorderCollapse,
    BorderSpacing,
    TableLayout,
    VerticalAlign,
    // --- Transition / animation data model (additive, non-inherited) ---
    /// The `transition` shorthand (resolved directly; see module docs).
    Transition,
    /// `transition-property` (named `TransitionProp` so the variant does not
    /// end with the enum's own name).
    TransitionProp,
    TransitionDuration,
    TransitionTimingFunction,
    TransitionDelay,
    /// The `animation` shorthand (resolved directly; see module docs).
    Animation,
    AnimationName,
    AnimationDuration,
    AnimationTimingFunction,
    AnimationDelay,
    // --- Flexbox item ordering (additive, non-inherited) ---
    /// `order` (initial `0`). Appended so existing property indices stay
    /// stable (Wave 19).
    Order,
}

impl Property {
    /// Number of longhand properties (for array indexing).
    pub(crate) const COUNT: usize = 70;

    /// Index of this property in cascade candidate arrays.
    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// `true` for the inherited properties of the frozen contract:
    /// `color`, `font-size`, `font-weight`, `line-height`, `text-align`,
    /// `white-space`. Everything else resets to its initial value.
    pub(crate) fn is_inherited(self) -> bool {
        matches!(
            self,
            Property::Color
                | Property::FontSize
                | Property::FontWeight
                | Property::LineHeight
                | Property::TextAlign
                | Property::WhiteSpace
        )
    }
}

/// Where a (possibly shorthand) declaration name maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// A single longhand property.
    Long(Property),
    /// `margin` → the four margin longhands.
    ShMargin,
    /// `padding` → the four padding longhands.
    ShPadding,
    /// `border-width` → the four border-width longhands.
    ShBorderWidth,
    /// `border-color` → the four border-color longhands.
    ShBorderColor,
    /// `border-style` → accepted and ignored (the frozen contract has no
    /// border-style field; borders render as solid fills — width-only).
    ShBorderStyle,
    /// `border` → the four border-width longhands (its width component)
    /// plus the four border-color longhands (its color component); the
    /// style component is accepted and ignored.
    ShBorder,
    /// `overflow` → `overflow-x` + `overflow-y`.
    ShOverflow,
    /// `gap` → `row-gap` + `column-gap`.
    ShGap,
}

/// Maps a lower-cased property name to its longhand target, if supported.
pub(crate) fn target_for(name: &str) -> Option<Target> {
    use Property::*;
    use Target::*;
    Some(match name {
        "display" => Long(Display),
        "width" => Long(Width),
        "height" => Long(Height),
        "margin-top" => Long(MarginTop),
        "margin-right" => Long(MarginRight),
        "margin-bottom" => Long(MarginBottom),
        "margin-left" => Long(MarginLeft),
        "margin" => ShMargin,
        "padding-top" => Long(PaddingTop),
        "padding-right" => Long(PaddingRight),
        "padding-bottom" => Long(PaddingBottom),
        "padding-left" => Long(PaddingLeft),
        "padding" => ShPadding,
        "border-top-width" => Long(BorderTopWidth),
        "border-right-width" => Long(BorderRightWidth),
        "border-bottom-width" => Long(BorderBottomWidth),
        "border-left-width" => Long(BorderLeftWidth),
        "border-width" => ShBorderWidth,
        "border-top-color" => Long(BorderTopColor),
        "border-right-color" => Long(BorderRightColor),
        "border-bottom-color" => Long(BorderBottomColor),
        "border-left-color" => Long(BorderLeftColor),
        "border-color" => ShBorderColor,
        "border-style" => ShBorderStyle,
        "border" => ShBorder,
        "box-sizing" => Long(BoxSizing),
        "position" => Long(Position),
        "float" => Long(Float),
        "clear" => Long(Clear),
        "break-before" => Long(BreakBefore),
        "break-after" => Long(BreakAfter),
        "break-inside" => Long(BreakInside),
        "border-collapse" => Long(BorderCollapse),
        "border-spacing" => Long(BorderSpacing),
        "table-layout" => Long(TableLayout),
        "vertical-align" => Long(VerticalAlign),
        "top" => Long(Top),
        "right" => Long(Right),
        "bottom" => Long(Bottom),
        "left" => Long(Left),
        "font-size" => Long(FontSize),
        "font-weight" => Long(FontWeight),
        "line-height" => Long(LineHeight),
        "text-align" => Long(TextAlign),
        "white-space" => Long(WhiteSpace),
        "overflow-x" => Long(OverflowX),
        "overflow-y" => Long(OverflowY),
        "overflow" => ShOverflow,
        "color" => Long(Color),
        "background-color" => Long(BackgroundColor),
        "flex-direction" => Long(FlexDirection),
        "flex-wrap" => Long(FlexWrap),
        "justify-content" => Long(JustifyContent),
        "align-items" => Long(AlignItems),
        "align-self" => Long(AlignSelf),
        "flex-grow" => Long(FlexGrow),
        "flex-shrink" => Long(FlexShrink),
        "flex-basis" => Long(FlexBasis),
        "order" => Long(Order),
        "row-gap" | "grid-row-gap" => Long(RowGap),
        "column-gap" | "grid-column-gap" => Long(ColumnGap),
        "gap" | "grid-gap" => ShGap,
        "grid-template-columns" => Long(GridTemplateColumns),
        "grid-template-rows" => Long(GridTemplateRows),
        "grid-column-start" => Long(GridColumnStart),
        "grid-column-end" => Long(GridColumnEnd),
        "grid-row-start" => Long(GridRowStart),
        "grid-row-end" => Long(GridRowEnd),
        // `transition` / `animation` are stored as whole structured lists;
        // longhands feed per-component lists that compute() zips into layers.
        "transition" => Long(Transition),
        "transition-property" => Long(TransitionProp),
        "transition-duration" => Long(TransitionDuration),
        "transition-timing-function" => Long(TransitionTimingFunction),
        "transition-delay" => Long(TransitionDelay),
        "animation" => Long(Animation),
        "animation-name" => Long(AnimationName),
        "animation-duration" => Long(AnimationDuration),
        "animation-timing-function" => Long(AnimationTimingFunction),
        "animation-delay" => Long(AnimationDelay),
        _ => return None,
    })
}

/// A CSS-wide keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalKeyword {
    Inherit,
    Initial,
    Unset,
}

/// A parsed `<length>`-ish specified value for box sizes.
///
/// `#[allow(clippy::large_enum_variant)]`: boxing `Math` would drop the
/// `Copy` fixed-capacity contract these specified-value enums are built on
/// (see [`crate::math`]); the 388-byte math payload is deliberate.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SizeSpec {
    Auto,
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
    /// A `calc()` / `min()` / `max()` / `clamp()` expression, evaluated at
    /// compute time when the unit-resolution basis is known.
    Math(MathExpr),
}

/// One grid track breadth prior to basis resolution: a plain breadth, a
/// `minmax(min, max)` with plain bounds, or a math expression to evaluate
/// against the container axis at compute time.
///
/// `#[allow(clippy::large_enum_variant)]`: same `Copy` contract as
/// [`SizeSpec`]; the math payload is deliberate.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SpecTrack {
    Breadth(TrackBreadth),
    /// `minmax(min, max)` with plain (non-math) bounds; kept distinct so a
    /// list mixing `calc()` breadths and `minmax()` breadths resolves each
    /// track on its own path (see `compute::resolve_tracks`).
    MinMax {
        /// The minimum bound (inflexible: never `Fr` from the parser).
        min: TrackBound,
        /// The maximum bound.
        max: TrackBound,
    },
    Math(MathExpr),
}

/// A fixed-capacity list of track breadths with optional math expressions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SpecTrackList {
    items: [SpecTrack; gudea_css::grid::MAX_TRACKS],
    len: usize,
}

impl SpecTrackList {
    fn empty() -> Self {
        SpecTrackList {
            items: [SpecTrack::Breadth(TrackBreadth::Auto); gudea_css::grid::MAX_TRACKS],
            len: 0,
        }
    }

    fn push(&mut self, t: SpecTrack) -> bool {
        if self.len >= self.items.len() {
            return false;
        }
        self.items[self.len] = t;
        self.len += 1;
        true
    }

    pub(crate) fn as_slice(&self) -> &[SpecTrack] {
        &self.items[..self.len]
    }
}

/// Absolute `font-size` keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbsFontSize {
    XxSmall,
    XSmall,
    Small,
    Medium,
    Large,
    XLarge,
    XxLarge,
}

/// A parsed `font-size` specified value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FontSizeSpec {
    Abs(AbsFontSize),
    Larger,
    Smaller,
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
}

/// A parsed `font-weight` specified value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FontWeightSpec {
    Number(u16),
    Normal,
    Bold,
    Bolder,
    Lighter,
}

/// A parsed `line-height` specified value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineHeightSpec {
    /// `normal` — computed as 1.2 × font-size per the frozen contract.
    Normal,
    /// `<number>` — multiplied by the element's own font-size; inherited as
    /// a factor (recomputed against the inheritor's font-size).
    Number(f32),
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
}

/// A parsed `color` / `background-color` specified value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ColorSpec {
    Rgba(Color),
    /// `currentcolor` — resolved to the element's computed `color`.
    CurrentColor,
}

/// A parsed specified value of one longhand property.
///
/// `#[allow(clippy::large_enum_variant)]`: same `Copy` contract as
/// [`SizeSpec`]; `SpecTracks` holds a fixed-capacity [`SpecTrackList`] by
/// design so candidates stay `Copy` end-to-end.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SpecValue {
    Global(GlobalKeyword),
    Display(DisplayMode),
    Size(SizeSpec),
    BoxSizing(BoxSizing),
    Position(PositionMode),
    Float(Float),
    Clear(Clear),
    BreakValue(BreakValue),
    BorderCollapse(BorderCollapse),
    /// `border-spacing`: one length (both axes) or two (horizontal, vertical).
    BorderSpacing {
        horizontal: SizeSpec,
        vertical: SizeSpec,
    },
    TableLayout(TableLayout),
    VerticalAlign(VerticalAlign),
    FontSize(FontSizeSpec),
    FontWeight(FontWeightSpec),
    LineHeight(LineHeightSpec),
    TextAlign(TextAlign),
    WhiteSpace(WhiteSpaceMode),
    Overflow(OverflowMode),
    Color(ColorSpec),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    JustifyContent(JustifyContent),
    AlignItems(AlignItems),
    AlignSelf(AlignSelf),
    /// `flex-grow` / `flex-shrink`: a non-negative number.
    Number(f32),
    /// `order`: any integer (negative allowed).
    Integer(i32),
    /// `grid-template-columns` / `grid-template-rows`: expanded track list.
    Tracks(TrackList),
    /// Track list whose breadths may contain math expressions.
    SpecTracks(SpecTrackList),
    /// `grid-{column,row}-{start,end}`.
    GridLine(GridLine),
    /// The `transition` / `animation` shorthands.
    TransitionList(TransitionList),
    AnimationList(AnimationList),
    /// `transition-property` / `animation-name` lists.
    NameList(NameList),
    /// `transition-duration` / `transition-delay` / their animation counterparts.
    TimeList(TimeList),
    /// `transition-timing-function` / `animation-timing-function` lists.
    TimingList(TimingList),
}

// ---------------------------------------------------------------------------
// Token-level helpers
// ---------------------------------------------------------------------------

/// Tokenizes `raw` and returns the significant (non-whitespace) tokens.
/// Returns `None` when tokenization produced errors (invalid value).
fn significant_tokens(raw: &str) -> Option<Vec<Token>> {
    let r = Tokenizer::tokenize(raw);
    if !r.errors.is_empty() {
        return None;
    }
    Some(
        r.tokens
            .into_iter()
            .map(|t| t.token)
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect(),
    )
}

/// Parses a `<length>` / `<percentage>` / `auto` for box sizes.
///
/// A single top-level math function (`calc`/`min`/`max`/`clamp`, possibly
/// nested) is parsed into a `Copy` [`MathExpr`] and evaluated later at compute
/// time, when the unit-resolution basis is available.
fn parse_size(toks: &[Token], allow_auto: bool) -> Option<SizeSpec> {
    if let Some(Token::Function(name)) = toks.first() {
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "calc" | "min" | "max" | "clamp"
        ) {
            return MathExpr::parse_all(toks).ok().map(SizeSpec::Math);
        }
    }
    if toks.len() != 1 {
        return None;
    }
    match &toks[0] {
        Token::Number { value, .. } => {
            if *value == 0.0 {
                Some(SizeSpec::Px(0.0))
            } else {
                None // unitless non-zero lengths are invalid
            }
        }
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "px" => Some(SizeSpec::Px(*value as f32)),
            "em" => Some(SizeSpec::Em(*value as f32)),
            "rem" => Some(SizeSpec::Rem(*value as f32)),
            _ => None,
        },
        Token::Percentage { value, .. } => Some(SizeSpec::Percent(*value as f32)),
        Token::Ident(name) if allow_auto && name.eq_ignore_ascii_case("auto") => {
            Some(SizeSpec::Auto)
        }
        _ => None,
    }
}

/// Parses a non-negative `<length>` / `<percentage>` for padding/border
/// widths (no `auto`).
fn parse_edge(toks: &[Token]) -> Option<SizeSpec> {
    non_negative(parse_size(toks, false)?)
}

/// Rejects negative lengths/percentages (`width`, `height`, `padding` and
/// `border-width` do not accept them).
fn non_negative(s: SizeSpec) -> Option<SizeSpec> {
    let v = match s {
        SizeSpec::Px(v) | SizeSpec::Em(v) | SizeSpec::Rem(v) | SizeSpec::Percent(v) => v,
        // Math is evaluated (and clamped where required) at compute time.
        SizeSpec::Auto | SizeSpec::Math(_) => return Some(s),
    };
    if v >= 0.0 {
        Some(s)
    } else {
        None
    }
}

/// Parses a `border-width` value: `<length>`, `<percentage>`, or
/// `thin`/`medium`/`thick` (1px/3px/4px, per the CSS 2.1 suggested
/// reference pixel mapping).
fn parse_border_width(toks: &[Token]) -> Option<SizeSpec> {
    if toks.len() == 1 {
        if let Token::Ident(name) = &toks[0] {
            return match name.to_ascii_lowercase().as_str() {
                "thin" => Some(SizeSpec::Px(1.0)),
                "medium" => Some(SizeSpec::Px(3.0)),
                "thick" => Some(SizeSpec::Px(4.0)),
                _ => None,
            };
        }
    }
    parse_edge(toks)
}

/// Parses `font-size`: `<length>`, `<percentage>`, or an absolute/relative
/// keyword.
fn parse_font_size(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() == 1 {
        if let Token::Ident(name) = &toks[0] {
            let spec = match name.to_ascii_lowercase().as_str() {
                "xx-small" => FontSizeSpec::Abs(AbsFontSize::XxSmall),
                "x-small" => FontSizeSpec::Abs(AbsFontSize::XSmall),
                "small" => FontSizeSpec::Abs(AbsFontSize::Small),
                "medium" => FontSizeSpec::Abs(AbsFontSize::Medium),
                "large" => FontSizeSpec::Abs(AbsFontSize::Large),
                "x-large" => FontSizeSpec::Abs(AbsFontSize::XLarge),
                "xx-large" => FontSizeSpec::Abs(AbsFontSize::XxLarge),
                "larger" => FontSizeSpec::Larger,
                "smaller" => FontSizeSpec::Smaller,
                _ => return None,
            };
            return Some(SpecValue::FontSize(spec));
        }
    }
    let size = parse_size(toks, false)?;
    Some(SpecValue::FontSize(match size {
        SizeSpec::Px(v) => FontSizeSpec::Px(v),
        SizeSpec::Em(v) => FontSizeSpec::Em(v),
        SizeSpec::Rem(v) => FontSizeSpec::Rem(v),
        SizeSpec::Percent(v) => FontSizeSpec::Percent(v),
        // `font-size: calc(...)` needs an evaluated basis before em/rem can
        // be resolved; it is a documented non-goal in this milestone.
        SizeSpec::Auto | SizeSpec::Math(_) => return None,
    }))
}

/// Parses `font-weight`: number 1–1000 or `normal`/`bold`/`bolder`/`lighter`.
fn parse_font_weight(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() != 1 {
        return None;
    }
    let spec = match &toks[0] {
        Token::Number { value, .. } => {
            if (1.0..=1000.0).contains(value) {
                FontWeightSpec::Number(value.round() as u16)
            } else {
                return None;
            }
        }
        Token::Ident(name) => match name.to_ascii_lowercase().as_str() {
            "normal" => FontWeightSpec::Normal,
            "bold" => FontWeightSpec::Bold,
            "bolder" => FontWeightSpec::Bolder,
            "lighter" => FontWeightSpec::Lighter,
            _ => return None,
        },
        _ => return None,
    };
    Some(SpecValue::FontWeight(spec))
}

/// Parses `line-height`: `normal`, `<number>`, `<length>` or `<percentage>`.
fn parse_line_height(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() != 1 {
        return None;
    }
    let spec = match &toks[0] {
        Token::Ident(name) if name.eq_ignore_ascii_case("normal") => LineHeightSpec::Normal,
        Token::Number { value, .. } => {
            if *value >= 0.0 {
                LineHeightSpec::Number(*value as f32)
            } else {
                return None;
            }
        }
        Token::Dimension { value, unit, .. } if *value >= 0.0 => {
            match unit.to_ascii_lowercase().as_str() {
                "px" => LineHeightSpec::Px(*value as f32),
                "em" => LineHeightSpec::Em(*value as f32),
                "rem" => LineHeightSpec::Rem(*value as f32),
                _ => return None,
            }
        }
        Token::Percentage { value, .. } if *value >= 0.0 => LineHeightSpec::Percent(*value as f32),
        _ => return None,
    };
    Some(SpecValue::LineHeight(spec))
}

/// Parses a single-ident keyword value into `f`.
fn parse_ident<T>(toks: &[Token], f: impl Fn(&str) -> Option<T>) -> Option<T> {
    if toks.len() != 1 {
        return None;
    }
    match &toks[0] {
        Token::Ident(name) => f(&name.to_ascii_lowercase()),
        _ => None,
    }
}

fn parse_display(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::Display(match n {
            "block" => DisplayMode::Block,
            "inline" => DisplayMode::Inline,
            "inline-block" => DisplayMode::InlineBlock,
            "flex" => DisplayMode::Flex,
            "inline-flex" => DisplayMode::InlineFlex,
            "grid" => DisplayMode::Grid,
            "inline-grid" => DisplayMode::InlineGrid,
            "list-item" => DisplayMode::ListItem,
            "table" => DisplayMode::Table,
            "inline-table" => DisplayMode::InlineTable,
            "table-row" => DisplayMode::TableRow,
            "table-cell" => DisplayMode::TableCell,
            "table-header-group" => DisplayMode::TableHeaderGroup,
            "table-row-group" => DisplayMode::TableRowGroup,
            "table-footer-group" => DisplayMode::TableFooterGroup,
            "none" => DisplayMode::None,
            // `table-caption`, `contents`, `flow-root` are unsupported values
            // (documented, never faked): they are invalid declarations.
            _ => return None,
        }))
    })
}

fn parse_box_sizing(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::BoxSizing(match n {
            "content-box" => BoxSizing::ContentBox,
            "border-box" => BoxSizing::BorderBox,
            _ => return None,
        }))
    })
}

fn parse_position(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::Position(match n {
            "static" => PositionMode::Static,
            "relative" => PositionMode::Relative,
            "absolute" => PositionMode::Absolute,
            "fixed" => PositionMode::Fixed,
            _ => return None,
        }))
    })
}

fn parse_float(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::Float(match n {
            "none" => Float::None,
            "left" => Float::Left,
            "right" => Float::Right,
            // `inline-start`/`inline-end` are Planned (logical sides need a
            // writing-mode model) — invalid, never faked.
            _ => return None,
        }))
    })
}

fn parse_clear(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::Clear(match n {
            "none" => Clear::None,
            "left" => Clear::Left,
            "right" => Clear::Right,
            "both" => Clear::Both,
            _ => return None,
        }))
    })
}

/// `break-before` / `break-after` / `break-inside`. Only the six keywords
/// shared by all three properties are accepted; the `column-*` values and
/// `break-inside: page` etc. are invalid declarations (documented, never
/// faked).
fn parse_break_value(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::BreakValue(match n {
            "auto" => BreakValue::Auto,
            "always" => BreakValue::Always,
            "avoid" => BreakValue::Avoid,
            "page" => BreakValue::Page,
            "left" => BreakValue::Left,
            "right" => BreakValue::Right,
            _ => return None,
        }))
    })
}

fn parse_border_collapse(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::BorderCollapse(match n {
            "separate" => BorderCollapse::Separate,
            "collapse" => BorderCollapse::Collapse,
            _ => return None,
        }))
    })
}

fn parse_table_layout(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::TableLayout(match n {
            "auto" => TableLayout::Auto,
            "fixed" => TableLayout::Fixed,
            _ => return None,
        }))
    })
}

fn parse_vertical_align(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::VerticalAlign(match n {
            "baseline" => VerticalAlign::Baseline,
            "top" => VerticalAlign::Top,
            "middle" => VerticalAlign::Middle,
            "bottom" => VerticalAlign::Bottom,
            // Other keywords (`sub`, `super`, lengths, percentages, ...) are
            // Planned: invalid declarations, never faked.
            _ => return None,
        }))
    })
}

/// `border-spacing`: one or two non-negative lengths (horizontal, vertical).
/// Percentages and `calc()` are documented non-goals for this property.
fn parse_border_spacing(toks: &[Token]) -> Option<SpecValue> {
    fn length(t: &Token) -> Option<SizeSpec> {
        match t {
            Token::Number { value, .. } if *value == 0.0 => Some(SizeSpec::Px(0.0)),
            Token::Dimension { value, unit, .. } if *value >= 0.0 => {
                match unit.to_ascii_lowercase().as_str() {
                    "px" => Some(SizeSpec::Px(*value as f32)),
                    "em" => Some(SizeSpec::Em(*value as f32)),
                    "rem" => Some(SizeSpec::Rem(*value as f32)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
    let horizontal = length(toks.first()?)?;
    let vertical = match toks.get(1) {
        Some(t) => length(t)?,
        None => horizontal,
    };
    if toks.len() > 2 {
        return None;
    }
    Some(SpecValue::BorderSpacing {
        horizontal,
        vertical,
    })
}

fn parse_text_align(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::TextAlign(match n {
            // `start`/`end` map to `Left`/`Right` (frozen contract comment).
            "left" | "start" => TextAlign::Left,
            "center" => TextAlign::Center,
            "right" | "end" => TextAlign::Right,
            _ => return None,
        }))
    })
}

fn parse_white_space(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::WhiteSpace(match n {
            "normal" => WhiteSpaceMode::Normal,
            "pre" => WhiteSpaceMode::Pre,
            "nowrap" => WhiteSpaceMode::Nowrap,
            _ => return None,
        }))
    })
}

fn parse_overflow(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::Overflow(match n {
            "visible" => OverflowMode::Visible,
            "hidden" => OverflowMode::Hidden,
            "auto" => OverflowMode::Auto,
            "scroll" => OverflowMode::Scroll,
            _ => return None,
        }))
    })
}

fn parse_flex_direction(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::FlexDirection(match n {
            "row" => FlexDirection::Row,
            "row-reverse" => FlexDirection::RowReverse,
            "column" => FlexDirection::Column,
            "column-reverse" => FlexDirection::ColumnReverse,
            _ => return None,
        }))
    })
}

fn parse_flex_wrap(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::FlexWrap(match n {
            "nowrap" => FlexWrap::NoWrap,
            "wrap" => FlexWrap::Wrap,
            "wrap-reverse" => FlexWrap::WrapReverse,
            _ => return None,
        }))
    })
}

fn parse_justify_content(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::JustifyContent(match n {
            "flex-start" => JustifyContent::FlexStart,
            "center" => JustifyContent::Center,
            "flex-end" => JustifyContent::FlexEnd,
            "space-between" => JustifyContent::SpaceBetween,
            "space-around" => JustifyContent::SpaceAround,
            "space-evenly" => JustifyContent::SpaceEvenly,
            _ => return None,
        }))
    })
}

fn parse_align_items(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::AlignItems(match n {
            "stretch" => AlignItems::Stretch,
            "center" => AlignItems::Center,
            "flex-start" => AlignItems::FlexStart,
            "flex-end" => AlignItems::FlexEnd,
            // `baseline` is Planned (no baseline model in the frozen contract).
            _ => return None,
        }))
    })
}

fn parse_align_self(toks: &[Token]) -> Option<SpecValue> {
    parse_ident(toks, |n| {
        Some(SpecValue::AlignSelf(match n {
            "auto" => AlignSelf::Auto,
            "stretch" => AlignSelf::Stretch,
            "center" => AlignSelf::Center,
            "flex-start" => AlignSelf::FlexStart,
            "flex-end" => AlignSelf::FlexEnd,
            _ => return None,
        }))
    })
}

/// `flex-grow` / `flex-shrink`: a single non-negative `<number>`.
fn parse_flex_factor(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() != 1 {
        return None;
    }
    match &toks[0] {
        Token::Number { value, .. } if *value >= 0.0 => Some(SpecValue::Number(*value as f32)),
        _ => None,
    }
}

/// `order`: a single `<integer>` (negatives allowed; out-of-range values
/// saturate to `i32` bounds).
fn parse_order(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() != 1 {
        return None;
    }
    match &toks[0] {
        Token::Number { value, integer, .. } if *integer => {
            let v = *value;
            if !v.is_finite() {
                return None;
            }
            Some(SpecValue::Integer(
                v.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
            ))
        }
        _ => None,
    }
}

/// `flex-basis`: `auto`, `content` (treated as `auto` — intrinsic sizing is
/// approximated by layout), or a non-negative `<length>`/`<percentage>`.
fn parse_flex_basis(toks: &[Token]) -> Option<SpecValue> {
    if toks.len() == 1 {
        if let Token::Ident(name) = &toks[0] {
            return match name.to_ascii_lowercase().as_str() {
                "auto" | "content" => Some(SpecValue::Size(SizeSpec::Auto)),
                _ => None,
            };
        }
    }
    Some(SpecValue::Size(non_negative(parse_size(toks, false)?)?))
}

/// `row-gap` / `column-gap`: a non-negative `<length>`/`<percentage>`
/// (no `auto`).
fn parse_gap(toks: &[Token]) -> Option<SpecValue> {
    Some(SpecValue::Size(parse_edge(toks)?))
}

/// `grid-template-columns` / `grid-template-rows`: the documented subset of
/// track breadths, including `repeat(n, …)`, parsed by `gudea_css::grid`.
/// When a breadth is a math function it is kept for basis-aware evaluation.
fn parse_tracks(toks: &[Token]) -> Option<SpecValue> {
    let has_math = toks.iter().any(|t| {
        matches!(t, Token::Function(n) if matches!(
            n.to_ascii_lowercase().as_str(),
            "calc" | "min" | "max" | "clamp"
        ))
    });
    if has_math {
        parse_spec_tracks(toks)
    } else {
        gudea_css::parse_track_list_tokens(toks).map(SpecValue::Tracks)
    }
}

/// Parses one plain `minmax()` bound from the front of `toks` on the math
/// path, mirroring `gudea_css::grid`'s bound grammar (single `px`/`%`/`fr`
/// dimension, percentage, unitless `0`, or `auto`; math functions and nested
/// `minmax()` are not bounds). Returns the bound and tokens consumed.
fn parse_track_bound(toks: &[Token]) -> Option<(TrackBound, usize)> {
    match toks.first()? {
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "px" if *value >= 0.0 => Some((TrackBound::Px(*value as f32), 1)),
            "fr" if *value > 0.0 => Some((TrackBound::Fr(*value as f32), 1)),
            _ => None,
        },
        Token::Percentage { value, .. } if *value >= 0.0 => {
            Some((TrackBound::Percent(*value as f32), 1))
        }
        // Unitless zero is a valid length; `0fr` is explicitly not.
        Token::Number { value, .. } if *value == 0.0 => Some((TrackBound::Px(0.0), 1)),
        Token::Ident(name) if name.eq_ignore_ascii_case("auto") => Some((TrackBound::Auto, 1)),
        _ => None,
    }
}

fn parse_one_track(toks: &[Token]) -> Option<(SpecTrack, usize)> {
    match toks.first()? {
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "px" if *value >= 0.0 => Some((SpecTrack::Breadth(TrackBreadth::Px(*value as f32)), 1)),
            "fr" if *value > 0.0 => Some((SpecTrack::Breadth(TrackBreadth::Fr(*value as f32)), 1)),
            _ => None,
        },
        Token::Percentage { value, .. } if *value >= 0.0 => {
            Some((SpecTrack::Breadth(TrackBreadth::Percent(*value as f32)), 1))
        }
        // Unitless zero is a valid length; `0fr` is explicitly not.
        Token::Number { value, .. } if *value == 0.0 => {
            Some((SpecTrack::Breadth(TrackBreadth::Px(0.0)), 1))
        }
        Token::Function(name)
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "calc" | "min" | "max" | "clamp"
            ) =>
        {
            let (expr, used) = MathExpr::parse_tokens(toks).ok()?;
            Some((SpecTrack::Math(expr), used))
        }
        // minmax(<inflexible>, <breadth>) with plain bounds, so a list mixing
        // `calc()` tracks and `minmax()` tracks parses on this path. An `fr`
        // minimum is invalid (same validation as `gudea-css`); math inside
        // the bounds is not supported here.
        Token::Function(name) if name.eq_ignore_ascii_case("minmax") => {
            let (min, min_used) = parse_track_bound(toks.get(1..)?)?;
            if matches!(min, TrackBound::Fr(_)) {
                return None;
            }
            let comma_at = 1 + min_used;
            if !matches!(toks.get(comma_at), Some(Token::Comma)) {
                return None;
            }
            let (max, max_used) = parse_track_bound(toks.get(comma_at + 1..)?)?;
            let rparen_at = comma_at + 1 + max_used;
            if !matches!(toks.get(rparen_at), Some(Token::RParen)) {
                return None;
            }
            Some((SpecTrack::MinMax { min, max }, rparen_at + 1))
        }
        _ => None,
    }
}

/// Track list with per-breadth math, including `repeat(n, <breadth>)` where
/// the repeated breadth may be plain, math, or `minmax()` (via
/// `parse_one_track`).
fn parse_spec_tracks(toks: &[Token]) -> Option<SpecValue> {
    if toks.is_empty() {
        return None;
    }
    let mut out = SpecTrackList::empty();
    let mut i = 0usize;
    while i < toks.len() {
        if let Token::Function(name) = &toks[i] {
            if name.eq_ignore_ascii_case("repeat") {
                let count = match toks.get(i + 1) {
                    Some(Token::Number {
                        value,
                        integer: true,
                        ..
                    }) if *value >= 1.0 && *value <= gudea_css::grid::MAX_TRACKS as f64 => {
                        *value as usize
                    }
                    _ => return None,
                };
                if !matches!(toks.get(i + 2), Some(Token::Comma)) {
                    return None;
                }
                let start = i + 3;
                let (track, used) = parse_one_track(&toks[start..])?;
                if !matches!(toks.get(start + used), Some(Token::RParen)) {
                    return None;
                }
                for _ in 0..count {
                    if !out.push(track) {
                        return None;
                    }
                }
                i = start + used + 1;
                continue;
            }
        }
        let (track, used) = parse_one_track(&toks[i..])?;
        if !out.push(track) {
            return None;
        }
        i += used;
    }
    Some(SpecValue::SpecTracks(out))
}

/// `grid-{column,row}-{start,end}`: `auto`, an integer line, or `span N`.
fn parse_grid_line_value(toks: &[Token]) -> Option<SpecValue> {
    gudea_css::parse_grid_line_tokens(toks).map(SpecValue::GridLine)
}

// ---------------------------------------------------------------------------
// Transition / animation structured lists
// ---------------------------------------------------------------------------

/// Splits a token slice on top-level commas. Function parentheses (including
/// the `(` of a `Function` token) are tracked so commas nested inside
/// `min()`/`cubic-bezier()` do not split layers.
fn split_commas(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen => depth += 1,
            Token::RParen => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            Token::Comma if depth == 0 => {
                out.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    out.push(&toks[start..]);
    if out.iter().any(|g| g.is_empty()) {
        return None;
    }
    Some(out)
}

/// One time component in seconds (`s` / `ms` / unitless zero).
fn time_seconds(t: &Token, allow_negative: bool) -> Option<f32> {
    match t {
        Token::Dimension { value, unit, .. } => {
            let v = *value as f32;
            if !allow_negative && v < 0.0 {
                return None;
            }
            match unit.to_ascii_lowercase().as_str() {
                "s" => Some(v),
                "ms" => Some(v / 1000.0),
                _ => None,
            }
        }
        Token::Number { value, .. } if *value == 0.0 => Some(0.0),
        _ => None,
    }
}

/// `transition-duration`/`-delay` and their animation counterparts:
/// a comma-separated list of times.
fn parse_time_list(toks: &[Token], allow_negative: bool) -> Option<SpecValue> {
    let mut out = TimeList::default();
    for group in split_commas(toks)? {
        if group.len() != 1 {
            return None;
        }
        if !out.push(time_seconds(&group[0], allow_negative)?) {
            return None;
        }
    }
    Some(SpecValue::TimeList(out))
}

/// `transition-timing-function` / `animation-timing-function`.
fn parse_timing_list(toks: &[Token]) -> Option<SpecValue> {
    let mut out = TimingList::default();
    for group in split_commas(toks)? {
        match group {
            [Token::Ident(name)] => out.push(TimingFunction::parse(name)?),
            _ => return None,
        };
    }
    Some(SpecValue::TimingList(out))
}

/// `transition-property` / `animation-name`: a comma-separated identifier
/// list (the CSS keyword `none` is stored as the name `"none"`).
fn parse_name_list(toks: &[Token]) -> Option<SpecValue> {
    let mut out = NameList::default();
    for group in split_commas(toks)? {
        match group {
            [Token::Ident(name)] => {
                if name.len() > NAME_LEN {
                    return None;
                }
                out.push(CssName::from_str(name)?)
            }
            _ => return None,
        };
    }
    Some(SpecValue::NameList(out))
}

/// The `transition` shorthand: a comma-separated list of layers, each with
/// an optional property name, up to two times (duration then delay), and a
/// timing keyword. Missing components use CSS initial values.
fn parse_transition_shorthand(toks: &[Token]) -> Option<SpecValue> {
    let mut out = TransitionList::default();
    for group in split_commas(toks)? {
        let mut prop: Option<&str> = None;
        let mut timing = TimingFunction::Ease;
        let mut times: [Option<f32>; 2] = [None, None];
        for t in group {
            match t {
                Token::Ident(name) => {
                    if let Some(tf) = TimingFunction::parse(name) {
                        timing = tf;
                    } else if prop.is_none() {
                        prop = Some(name.as_str());
                    } else {
                        return None;
                    }
                }
                Token::Dimension { .. } | Token::Number { .. } => {
                    let v = time_seconds(t, true)?;
                    let slot = if times[0].is_none() {
                        &mut times[0]
                    } else if times[1].is_none() {
                        &mut times[1]
                    } else {
                        return None;
                    };
                    *slot = Some(v);
                }
                _ => return None,
            }
        }
        let duration = times[0].unwrap_or(0.0);
        if duration < 0.0 {
            return None;
        }
        let property = match prop {
            Some(s) => CssName::from_str(s)?,
            None => CssName::empty(), // the initial value `all`
        };
        if !out.push(TransitionSpec::with_property(
            property,
            duration,
            timing,
            times[1].unwrap_or(0.0),
        )) {
            return None;
        }
    }
    if out.len() > MAX_LAYERS {
        return None;
    }
    Some(SpecValue::TransitionList(out))
}

/// The `animation` shorthand: like `transition` but the leading identifier
/// is the animation name. `steps()` / `cubic-bezier()` are invalid here.
fn parse_animation_shorthand(toks: &[Token]) -> Option<SpecValue> {
    let mut out = AnimationList::default();
    for group in split_commas(toks)? {
        let mut name = CssName::empty();
        let mut has_name = false;
        let mut timing = TimingFunction::Ease;
        let mut times: [Option<f32>; 2] = [None, None];
        for t in group {
            match t {
                Token::Ident(s) => {
                    if let Some(tf) = TimingFunction::parse(s) {
                        timing = tf;
                    } else if !has_name {
                        name = CssName::from_str(s)?;
                        has_name = true;
                    } else {
                        return None;
                    }
                }
                Token::Dimension { .. } | Token::Number { .. } => {
                    let v = time_seconds(t, true)?;
                    let slot = if times[0].is_none() {
                        &mut times[0]
                    } else if times[1].is_none() {
                        &mut times[1]
                    } else {
                        return None;
                    };
                    *slot = Some(v);
                }
                _ => return None,
            }
        }
        let duration = times[0].unwrap_or(0.0);
        if duration < 0.0 {
            return None;
        }
        if !out.push(AnimationSpec::new(
            name,
            duration,
            timing,
            times[1].unwrap_or(0.0),
        )) {
            return None;
        }
    }
    if out.len() > MAX_LAYERS {
        return None;
    }
    Some(SpecValue::AnimationList(out))
}

/// Parses one longhand declaration value for `prop` from raw value text.
///
/// Returns `None` for values that are invalid for the property; the cascade
/// then falls through to the next candidate (per CSS declaration semantics).
pub(crate) fn parse_value(prop: Property, raw: &str) -> Option<SpecValue> {
    let toks = significant_tokens(raw)?;
    if toks.is_empty() {
        return None;
    }
    // CSS-wide keywords are valid on every property.
    if toks.len() == 1 {
        if let Token::Ident(name) = &toks[0] {
            match name.to_ascii_lowercase().as_str() {
                "inherit" => return Some(SpecValue::Global(GlobalKeyword::Inherit)),
                "initial" => return Some(SpecValue::Global(GlobalKeyword::Initial)),
                "unset" => return Some(SpecValue::Global(GlobalKeyword::Unset)),
                _ => {}
            }
        }
    }
    parse_value_inner(prop, &toks)
}

fn parse_value_inner(prop: Property, toks: &[Token]) -> Option<SpecValue> {
    use Property::*;
    match prop {
        Display => parse_display(toks),
        BoxSizing => parse_box_sizing(toks),
        Position => parse_position(toks),
        Float => parse_float(toks),
        Clear => parse_clear(toks),
        BreakBefore | BreakAfter | BreakInside => parse_break_value(toks),
        BorderCollapse => parse_border_collapse(toks),
        BorderSpacing => parse_border_spacing(toks),
        TableLayout => parse_table_layout(toks),
        VerticalAlign => parse_vertical_align(toks),
        TextAlign => parse_text_align(toks),
        WhiteSpace => parse_white_space(toks),
        OverflowX | OverflowY => parse_overflow(toks),
        FontSize => parse_font_size(toks),
        FontWeight => parse_font_weight(toks),
        LineHeight => parse_line_height(toks),
        Color | BackgroundColor | BorderTopColor | BorderRightColor | BorderBottomColor
        | BorderLeftColor => Some(SpecValue::Color(parse_color_spec(toks)?)),
        Width | Height | MarginTop | MarginRight | MarginBottom | MarginLeft | Top | Right
        | Bottom | Left => {
            let s = parse_size(toks, true)?;
            if matches!(prop, Width | Height) {
                non_negative(s)?;
            }
            Some(SpecValue::Size(s))
        }
        PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => {
            Some(SpecValue::Size(parse_edge(toks)?))
        }
        BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth => {
            Some(SpecValue::Size(parse_border_width(toks)?))
        }
        FlexDirection => parse_flex_direction(toks),
        FlexWrap => parse_flex_wrap(toks),
        JustifyContent => parse_justify_content(toks),
        AlignItems => parse_align_items(toks),
        AlignSelf => parse_align_self(toks),
        FlexGrow | FlexShrink => parse_flex_factor(toks),
        Order => parse_order(toks),
        FlexBasis => parse_flex_basis(toks),
        RowGap | ColumnGap => parse_gap(toks),
        GridTemplateColumns | GridTemplateRows => parse_tracks(toks),
        GridColumnStart | GridColumnEnd | GridRowStart | GridRowEnd => parse_grid_line_value(toks),
        Transition => parse_transition_shorthand(toks),
        TransitionProp => parse_name_list(toks),
        TransitionDuration => parse_time_list(toks, false),
        TransitionTimingFunction => parse_timing_list(toks),
        TransitionDelay => parse_time_list(toks, true),
        Animation => parse_animation_shorthand(toks),
        AnimationName => parse_name_list(toks),
        AnimationDuration => parse_time_list(toks, false),
        AnimationTimingFunction => parse_timing_list(toks),
        AnimationDelay => parse_time_list(toks, true),
    }
}

// ---------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------

/// Parses a color declaration value into a `ColorSpec` (which may be
/// `currentcolor`).
fn parse_color_spec(toks: &[Token]) -> Option<ColorSpec> {
    if toks.len() == 1 {
        if let Token::Ident(name) = &toks[0] {
            if name.eq_ignore_ascii_case("currentcolor") {
                return Some(ColorSpec::CurrentColor);
            }
        }
    }
    parse_color_tokens(toks).map(ColorSpec::Rgba)
}

/// Parses a color value from raw text: named colors, hex notations and
/// `rgb()`/`rgba()`.
///
/// `currentcolor` is **not** resolved here (it needs a computed style); this
/// function returns `None` for it.
///
/// # Coverage and status
///
/// **Implemented and tested**: all 147 CSS Color 3 named colors,
/// `rebeccapurple`, `transparent`, `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`,
/// `rgb()`/`rgba()` in comma syntax and CSS Color 4 space syntax
/// (`rgb(r g b / a)`) with integer or percentage components.
///
/// **Planned**: `hsl()`, `hwb()`, `lab()`, `color()`, `system-color`
/// keywords.
pub fn parse_color(input: &str) -> Option<Color> {
    let toks = significant_tokens(input)?;
    parse_color_tokens(&toks)
}

/// Parses concrete color tokens (no `currentcolor`).
fn parse_color_tokens(toks: &[Token]) -> Option<Color> {
    if toks.len() == 1 {
        return match &toks[0] {
            Token::Ident(name) => named_color(&name.to_ascii_lowercase()),
            Token::Hash { value, .. } => parse_hex(value),
            _ => None,
        };
    }
    // Function form: `rgb(` args `)`.
    match toks.first() {
        Some(Token::Function(name)) if name.eq_ignore_ascii_case("rgb") => {
            parse_rgb_args(&toks[1..])
        }
        Some(Token::Function(name)) if name.eq_ignore_ascii_case("rgba") => {
            parse_rgb_args(&toks[1..])
        }
        _ => None,
    }
}

/// Parses `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA` (ASCII case-insensitive).
fn parse_hex(value: &str) -> Option<Color> {
    fn hex8(b: u8) -> Option<u8> {
        let d = (b as char).to_digit(16)? as u8;
        Some(d)
    }
    let bytes = value.as_bytes();
    let expand = |b: u8| -> Option<u8> {
        let d = hex8(b)?;
        Some(d * 16 + d)
    };
    let pair = |i: usize| -> Option<u8> {
        let hi = hex8(bytes[i])?;
        let lo = hex8(bytes[i + 1])?;
        Some(hi * 16 + lo)
    };
    match bytes.len() {
        3 => Some(Color {
            r: expand(bytes[0])?,
            g: expand(bytes[1])?,
            b: expand(bytes[2])?,
            a: 255,
        }),
        4 => Some(Color {
            r: expand(bytes[0])?,
            g: expand(bytes[1])?,
            b: expand(bytes[2])?,
            a: expand(bytes[3])?,
        }),
        6 => Some(Color {
            r: pair(0)?,
            g: pair(2)?,
            b: pair(4)?,
            a: 255,
        }),
        8 => Some(Color {
            r: pair(0)?,
            g: pair(2)?,
            b: pair(4)?,
            a: pair(6)?,
        }),
        _ => None,
    }
}

/// Parses the arguments of `rgb()`/`rgba()`: comma syntax
/// (`r, g, b[, a]`) or CSS Color 4 space syntax (`r g b[/ a]`), with
/// integer or percentage components. Alpha is a number in 0..=1 or a
/// percentage. `rgb()` and `rgba()` accept the same forms (CSS Color 4).
fn parse_rgb_args(toks: &[Token]) -> Option<Color> {
    if toks.last().map(|t| matches!(t, Token::RParen)) != Some(true) {
        return None;
    }
    let inner = &toks[..toks.len() - 1];
    let mut vals: Vec<&Token> = Vec::new();
    let mut seps: Vec<char> = Vec::new();
    for t in inner {
        match t {
            Token::Comma => seps.push(','),
            Token::Delim('/') => seps.push('/'),
            Token::Number { .. } | Token::Percentage { .. } => vals.push(t),
            _ => return None,
        }
    }
    let (alpha, components): (Option<&Token>, &[&Token]) = if seps.contains(&',') {
        // Comma syntax: `r, g, b` or `r, g, b, a`.
        if seps.contains(&'/') {
            return None;
        }
        match (seps.len(), vals.len()) {
            (2, 3) => (None, &vals[..3]),
            (3, 4) => (Some(vals[3]), &vals[..3]),
            _ => return None,
        }
    } else {
        // Space syntax: `r g b` or `r g b / a`.
        match (seps.len(), vals.len()) {
            (0, 3) => (None, &vals[..3]),
            (1, 4) if seps[0] == '/' => (Some(vals[3]), &vals[..3]),
            _ => return None,
        }
    };
    let mut rgb = [0u8; 3];
    for (i, t) in components.iter().enumerate() {
        rgb[i] = match t {
            Token::Number { value, .. } => value.round().clamp(0.0, 255.0) as u8,
            Token::Percentage { value, .. } => {
                (value / 100.0 * 255.0).round().clamp(0.0, 255.0) as u8
            }
            _ => return None,
        };
    }
    let a = match alpha {
        None => 255u8,
        Some(Token::Number { value, .. }) => (value * 255.0).round().clamp(0.0, 255.0) as u8,
        Some(Token::Percentage { value, .. }) => {
            (value / 100.0 * 255.0).round().clamp(0.0, 255.0) as u8
        }
        Some(_) => return None,
    };
    Some(Color {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    })
}

/// Looks up a lower-cased CSS color keyword.
///
/// The table is the complete CSS Color 3 named-color list (147 names),
/// plus `rebeccapurple` (CSS Color 4) and `transparent`. Grey/gray spellings
/// are both present exactly as in CSS Color 3.
pub(crate) fn named_color(name: &str) -> Option<Color> {
    let (r, g, b) = match name {
        "aliceblue" => (240, 248, 255),
        "antiquewhite" => (250, 235, 215),
        "aqua" => (0, 255, 255),
        "aquamarine" => (127, 255, 212),
        "azure" => (240, 255, 255),
        "beige" => (245, 245, 220),
        "bisque" => (255, 228, 196),
        "black" => (0, 0, 0),
        "blanchedalmond" => (255, 235, 205),
        "blue" => (0, 0, 255),
        "blueviolet" => (138, 43, 226),
        "brown" => (165, 42, 42),
        "burlywood" => (222, 184, 135),
        "cadetblue" => (95, 158, 160),
        "chartreuse" => (127, 255, 0),
        "chocolate" => (210, 105, 30),
        "coral" => (255, 127, 80),
        "cornflowerblue" => (100, 149, 237),
        "cornsilk" => (255, 248, 220),
        "crimson" => (220, 20, 60),
        "cyan" => (0, 255, 255),
        "darkblue" => (0, 0, 139),
        "darkcyan" => (0, 139, 139),
        "darkgoldenrod" => (184, 134, 11),
        "darkgray" => (169, 169, 169),
        "darkgreen" => (0, 100, 0),
        "darkgrey" => (169, 169, 169),
        "darkkhaki" => (189, 183, 107),
        "darkmagenta" => (139, 0, 139),
        "darkolivegreen" => (85, 107, 47),
        "darkorange" => (255, 140, 0),
        "darkorchid" => (153, 50, 204),
        "darkred" => (139, 0, 0),
        "darksalmon" => (233, 150, 122),
        "darkseagreen" => (143, 188, 143),
        "darkslateblue" => (72, 61, 139),
        "darkslategray" => (47, 79, 79),
        "darkslategrey" => (47, 79, 79),
        "darkturquoise" => (0, 206, 209),
        "darkviolet" => (148, 0, 211),
        "deeppink" => (255, 20, 147),
        "deepskyblue" => (0, 191, 255),
        "dimgray" => (105, 105, 105),
        "dimgrey" => (105, 105, 105),
        "dodgerblue" => (30, 144, 255),
        "firebrick" => (178, 34, 34),
        "floralwhite" => (255, 250, 240),
        "forestgreen" => (34, 139, 34),
        "fuchsia" => (255, 0, 255),
        "gainsboro" => (220, 220, 220),
        "ghostwhite" => (248, 248, 255),
        "gold" => (255, 215, 0),
        "goldenrod" => (218, 165, 32),
        "gray" => (128, 128, 128),
        "green" => (0, 128, 0),
        "greenyellow" => (173, 255, 47),
        "grey" => (128, 128, 128),
        "honeydew" => (240, 255, 240),
        "hotpink" => (255, 105, 180),
        "indianred" => (205, 92, 92),
        "indigo" => (75, 0, 130),
        "ivory" => (255, 255, 240),
        "khaki" => (240, 230, 140),
        "lavender" => (230, 230, 250),
        "lavenderblush" => (255, 240, 245),
        "lawngreen" => (124, 252, 0),
        "lemonchiffon" => (255, 250, 205),
        "lightblue" => (173, 216, 230),
        "lightcoral" => (240, 128, 128),
        "lightcyan" => (224, 255, 255),
        "lightgoldenrodyellow" => (250, 250, 210),
        "lightgray" => (211, 211, 211),
        "lightgreen" => (144, 238, 144),
        "lightgrey" => (211, 211, 211),
        "lightpink" => (255, 182, 193),
        "lightsalmon" => (255, 160, 122),
        "lightseagreen" => (32, 178, 170),
        "lightskyblue" => (135, 206, 250),
        "lightslategray" => (119, 136, 153),
        "lightslategrey" => (119, 136, 153),
        "lightsteelblue" => (176, 196, 222),
        "lightyellow" => (255, 255, 224),
        "lime" => (0, 255, 0),
        "limegreen" => (50, 205, 50),
        "linen" => (250, 240, 230),
        "magenta" => (255, 0, 255),
        "maroon" => (128, 0, 0),
        "mediumaquamarine" => (102, 205, 170),
        "mediumblue" => (0, 0, 205),
        "mediumorchid" => (186, 85, 211),
        "mediumpurple" => (147, 112, 219),
        "mediumseagreen" => (60, 179, 113),
        "mediumslateblue" => (123, 104, 238),
        "mediumspringgreen" => (0, 250, 154),
        "mediumturquoise" => (72, 209, 204),
        "mediumvioletred" => (199, 21, 133),
        "midnightblue" => (25, 25, 112),
        "mintcream" => (245, 255, 250),
        "mistyrose" => (255, 228, 225),
        "moccasin" => (255, 228, 181),
        "navajowhite" => (255, 222, 173),
        "navy" => (0, 0, 128),
        "oldlace" => (253, 245, 230),
        "olive" => (128, 128, 0),
        "olivedrab" => (107, 142, 35),
        "orange" => (255, 165, 0),
        "orangered" => (255, 69, 0),
        "orchid" => (218, 112, 214),
        "palegoldenrod" => (238, 232, 170),
        "palegreen" => (152, 251, 152),
        "paleturquoise" => (175, 238, 238),
        "palevioletred" => (219, 112, 147),
        "papayawhip" => (255, 239, 213),
        "peachpuff" => (255, 218, 185),
        "peru" => (205, 133, 63),
        "pink" => (255, 192, 203),
        "plum" => (221, 160, 221),
        "powderblue" => (176, 224, 230),
        "purple" => (128, 0, 128),
        "rebeccapurple" => (102, 51, 153),
        "red" => (255, 0, 0),
        "rosybrown" => (188, 143, 143),
        "royalblue" => (65, 105, 225),
        "saddlebrown" => (139, 69, 19),
        "salmon" => (250, 128, 114),
        "sandybrown" => (244, 164, 96),
        "seagreen" => (46, 139, 87),
        "seashell" => (255, 245, 238),
        "sienna" => (160, 82, 45),
        "silver" => (192, 192, 192),
        "skyblue" => (135, 206, 235),
        "slateblue" => (106, 90, 205),
        "slategray" => (112, 128, 144),
        "slategrey" => (112, 128, 144),
        "snow" => (255, 250, 250),
        "springgreen" => (0, 255, 127),
        "steelblue" => (70, 130, 180),
        "tan" => (210, 180, 140),
        "teal" => (0, 128, 128),
        "thistle" => (216, 191, 216),
        "tomato" => (255, 99, 71),
        "transparent" => return Some(Color::TRANSPARENT),
        "turquoise" => (64, 224, 208),
        "violet" => (238, 130, 238),
        "wheat" => (245, 222, 179),
        "white" => (255, 255, 255),
        "whitesmoke" => (245, 245, 245),
        "yellow" => (255, 255, 0),
        "yellowgreen" => (154, 205, 50),
        _ => return None,
    };
    Some(Color { r, g, b, a: 255 })
}

// ---------------------------------------------------------------------------
// Shorthand expansion
// ---------------------------------------------------------------------------

/// True for the CSS-wide keywords `inherit` / `initial` / `unset`.
fn is_css_wide(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l == "inherit" || l == "initial" || l == "unset"
}

/// Splits a raw shorthand value into its whitespace-separated components at
/// paren/bracket depth 0 (quotes respected). Returns `None` when unbalanced.
pub(crate) fn split_components(raw: &str) -> Option<Vec<&str>> {
    let mut comps = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start: Option<usize> = None;
    for (i, c) in raw.char_indices() {
        let at_boundary = if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            false
        } else {
            match c {
                '"' | '\'' => {
                    quote = Some(c);
                    false
                }
                '(' | '[' => {
                    depth += 1;
                    false
                }
                ')' | ']' => {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                    false
                }
                c if c.is_whitespace() => depth == 0,
                _ => false,
            }
        };
        if at_boundary {
            if let Some(s) = start.take() {
                comps.push(&raw[s..i]);
            }
        } else if !c.is_whitespace() && start.is_none() {
            start = Some(i);
        }
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    if let Some(s) = start {
        comps.push(&raw[s..]);
    }
    if comps.is_empty() {
        None
    } else {
        Some(comps)
    }
}

/// CSS 1–4 value edge shorthand mapping: returns `[top, right, bottom, left]`.
fn edge_values<'a>(comps: &[&'a str]) -> Option<[&'a str; 4]> {
    match comps.len() {
        1 => Some([comps[0]; 4]),
        2 => Some([comps[0], comps[1], comps[0], comps[1]]),
        3 => Some([comps[0], comps[1], comps[2], comps[1]]),
        4 => Some([comps[0], comps[1], comps[2], comps[3]]),
        _ => None,
    }
}

/// True for the `border-style` keywords (parsed and ignored: the frozen
/// contract has no border-style field).
fn is_border_style(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "none"
            | "hidden"
            | "dotted"
            | "dashed"
            | "solid"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}

/// Finds the width and color components of a `border` shorthand. Every
/// component must be a width (`<length>`/`<percentage>`/`thin`/`medium`/
/// `thick`), a `border-style` keyword (accepted and ignored: borders
/// render as solid fills — width-only), or a color (`currentcolor`
/// included). At most one width and at most one color component may appear
/// (CSS `border` grammar); omitted components fall back to their initial
/// values: `medium` and `currentcolor`.
fn border_components<'a>(comps: &[&'a str]) -> Option<(&'a str, &'a str)> {
    let mut width: Option<&str> = None;
    let mut color: Option<&str> = None;
    for c in comps {
        let toks = significant_tokens(c)?;
        if parse_border_width(&toks).is_some() {
            if width.is_some() {
                return None;
            }
            width = Some(*c);
        } else if is_border_style(c) {
            continue;
        } else if parse_color_spec(&toks).is_some() {
            if color.is_some() {
                return None;
            }
            color = Some(*c);
        } else {
            return None;
        }
    }
    Some((width.unwrap_or("medium"), color.unwrap_or("currentcolor")))
}

/// Expands a declaration into the longhand (property, raw value) pairs it
/// contributes to the cascade. Returns `None` when the shorthand value is
/// invalid (the declaration then does not participate at all).
pub(crate) fn expand_shorthand(target: Target, raw: &str) -> Option<Vec<(Property, &str)>> {
    use Property::*;
    let comps = split_components(raw)?;
    // A CSS-wide keyword is only valid as the entire shorthand value.
    if comps.len() == 1 && is_css_wide(comps[0]) {
        let v = comps[0];
        return Some(match target {
            Target::Long(p) => vec![(p, v)],
            Target::ShMargin => edge_props(MarginTop).map(|p| (p, v)).to_vec(),
            Target::ShPadding => edge_props(PaddingTop).map(|p| (p, v)).to_vec(),
            Target::ShBorderWidth => edge_props(BorderTopWidth).map(|p| (p, v)).to_vec(),
            Target::ShBorderColor => edge_props(BorderTopColor).map(|p| (p, v)).to_vec(),
            Target::ShBorder => {
                let mut pairs = edge_props(BorderTopWidth).map(|p| (p, v)).to_vec();
                pairs.extend(edge_props(BorderTopColor).map(|p| (p, v)));
                pairs
            }
            Target::ShBorderStyle => Vec::new(),
            Target::ShOverflow => vec![(OverflowX, v), (OverflowY, v)],
            Target::ShGap => vec![(RowGap, v), (ColumnGap, v)],
        });
    }
    if comps.iter().any(|c| is_css_wide(c)) {
        return None;
    }
    match target {
        Target::Long(p) => Some(vec![(p, raw.trim())]),
        Target::ShMargin => {
            let e = edge_values(&comps)?;
            Some(
                edge_props(MarginTop)
                    .iter()
                    .zip(e.iter())
                    .map(|(p, v)| (*p, *v))
                    .collect(),
            )
        }
        Target::ShPadding => {
            let e = edge_values(&comps)?;
            Some(
                edge_props(PaddingTop)
                    .iter()
                    .zip(e.iter())
                    .map(|(p, v)| (*p, *v))
                    .collect(),
            )
        }
        Target::ShBorderWidth => {
            let e = edge_values(&comps)?;
            Some(
                edge_props(BorderTopWidth)
                    .iter()
                    .zip(e.iter())
                    .map(|(p, v)| (*p, *v))
                    .collect(),
            )
        }
        Target::ShBorderColor => {
            let e = edge_values(&comps)?;
            Some(
                edge_props(BorderTopColor)
                    .iter()
                    .zip(e.iter())
                    .map(|(p, v)| (*p, *v))
                    .collect(),
            )
        }
        Target::ShBorder => {
            let (w, c) = border_components(&comps)?;
            let mut pairs = edge_props(BorderTopWidth).map(|p| (p, w)).to_vec();
            pairs.extend(edge_props(BorderTopColor).map(|p| (p, c)));
            Some(pairs)
        }
        Target::ShBorderStyle => {
            // Accepted and ignored: the frozen contract has no border-style
            // field and borders render as solid fills at the declared width
            // (width-only). Invalid values drop the declaration, matching
            // normal shorthand validation.
            if comps.len() <= 4 && comps.iter().all(|c| is_border_style(c)) {
                Some(Vec::new())
            } else {
                None
            }
        }
        Target::ShOverflow => match comps.len() {
            1 => Some(vec![(OverflowX, comps[0]), (OverflowY, comps[0])]),
            2 => Some(vec![(OverflowX, comps[0]), (OverflowY, comps[1])]),
            _ => None,
        },
        Target::ShGap => match comps.len() {
            1 => Some(vec![(RowGap, comps[0]), (ColumnGap, comps[0])]),
            2 => Some(vec![(RowGap, comps[0]), (ColumnGap, comps[1])]),
            _ => None,
        },
    }
}

/// The four edge properties starting at `first` (top, right, bottom, left).
fn edge_props(first: Property) -> [Property; 4] {
    let b = first.index();
    [
        Property::from_index(b),
        Property::from_index(b + 1),
        Property::from_index(b + 2),
        Property::from_index(b + 3),
    ]
}

impl Property {
    /// Inverse of [`Property::index`] (index must be `< COUNT`).
    pub(crate) fn from_index(i: usize) -> Property {
        use Property::*;
        match i {
            0 => Display,
            1 => Width,
            2 => Height,
            3 => MarginTop,
            4 => MarginRight,
            5 => MarginBottom,
            6 => MarginLeft,
            7 => PaddingTop,
            8 => PaddingRight,
            9 => PaddingBottom,
            10 => PaddingLeft,
            11 => BorderTopWidth,
            12 => BorderRightWidth,
            13 => BorderBottomWidth,
            14 => BorderLeftWidth,
            15 => BoxSizing,
            16 => Position,
            17 => Top,
            18 => Right,
            19 => Bottom,
            20 => Left,
            21 => FontSize,
            22 => FontWeight,
            23 => LineHeight,
            24 => TextAlign,
            25 => WhiteSpace,
            26 => OverflowX,
            27 => OverflowY,
            28 => Color,
            29 => BackgroundColor,
            30 => BorderTopColor,
            31 => BorderRightColor,
            32 => BorderBottomColor,
            33 => BorderLeftColor,
            34 => FlexDirection,
            35 => FlexWrap,
            36 => JustifyContent,
            37 => AlignItems,
            38 => AlignSelf,
            39 => FlexGrow,
            40 => FlexShrink,
            41 => FlexBasis,
            42 => RowGap,
            43 => ColumnGap,
            44 => GridTemplateColumns,
            45 => GridTemplateRows,
            46 => GridColumnStart,
            47 => GridColumnEnd,
            48 => GridRowStart,
            49 => GridRowEnd,
            50 => Float,
            51 => Clear,
            52 => BreakBefore,
            53 => BreakAfter,
            54 => BreakInside,
            55 => BorderCollapse,
            56 => BorderSpacing,
            57 => TableLayout,
            58 => VerticalAlign,
            59 => Transition,
            60 => TransitionProp,
            61 => TransitionDuration,
            62 => TransitionTimingFunction,
            63 => TransitionDelay,
            64 => Animation,
            65 => AnimationName,
            66 => AnimationDuration,
            67 => AnimationTimingFunction,
            68 => AnimationDelay,
            69 => Order,
            _ => panic!("property index out of range"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_index_round_trips_for_every_property() {
        // Guards the fixed-capacity cascade arrays after additive extensions.
        for i in 0..Property::COUNT {
            assert_eq!(Property::from_index(i).index(), i, "index {}", i);
        }
    }

    #[test]
    fn named_colors() {
        assert_eq!(
            parse_color("red"),
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            parse_color("Rebeccapurple"),
            Some(Color {
                r: 102,
                g: 51,
                b: 153,
                a: 255
            })
        );
        assert_eq!(parse_color("transparent"), Some(Color::TRANSPARENT));
        assert_eq!(parse_color("gray"), parse_color("grey"));
        assert_eq!(
            parse_color("darkslategray"),
            Some(Color {
                r: 47,
                g: 79,
                b: 79,
                a: 255
            })
        );
        assert_eq!(
            parse_color("YELLOW"),
            Some(Color {
                r: 255,
                g: 255,
                b: 0,
                a: 255
            })
        );
        assert_eq!(parse_color("notacolor"), None);
    }

    #[test]
    fn hex_colors() {
        assert_eq!(
            parse_color("#fff"),
            Some(Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255
            })
        );
        assert_eq!(
            parse_color("#F00"),
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            parse_color("#00ff00"),
            Some(Color {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            parse_color("#1234"),
            Some(Color {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0x44
            })
        );
        assert_eq!(
            parse_color("#11223344"),
            Some(Color {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0x44
            })
        );
        assert_eq!(parse_color("#12"), None);
    }

    #[test]
    fn rgb_and_rgba() {
        assert_eq!(
            parse_color("rgb(255, 0, 0)"),
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            parse_color("rgba(255, 0, 0, 0.5)"),
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 128
            })
        );
        assert_eq!(
            parse_color("rgb(100% 0% 50% / 25%)"),
            Some(Color {
                r: 255,
                g: 0,
                b: 128,
                a: 64
            })
        );
        assert_eq!(parse_color("rgb(1, 2)"), None);
        assert_eq!(parse_color("rgb(1, 2, 3, 4, 5)"), None);
    }

    #[test]
    fn size_values() {
        assert_eq!(
            parse_value(Property::Width, "auto"),
            Some(SpecValue::Size(SizeSpec::Auto))
        );
        assert_eq!(
            parse_value(Property::Width, "10px"),
            Some(SpecValue::Size(SizeSpec::Px(10.0)))
        );
        assert_eq!(
            parse_value(Property::Width, "2em"),
            Some(SpecValue::Size(SizeSpec::Em(2.0)))
        );
        assert_eq!(
            parse_value(Property::Width, "3rem"),
            Some(SpecValue::Size(SizeSpec::Rem(3.0)))
        );
        assert_eq!(
            parse_value(Property::Width, "50%"),
            Some(SpecValue::Size(SizeSpec::Percent(50.0)))
        );
        assert_eq!(
            parse_value(Property::Width, "0"),
            Some(SpecValue::Size(SizeSpec::Px(0.0)))
        );
        // Unitless non-zero and negative widths are invalid.
        assert_eq!(parse_value(Property::Width, "10"), None);
        assert_eq!(parse_value(Property::Width, "-5px"), None);
        // Margins accept negatives; padding does not accept `auto`.
        assert_eq!(
            parse_value(Property::MarginTop, "-5px"),
            Some(SpecValue::Size(SizeSpec::Px(-5.0)))
        );
        assert_eq!(parse_value(Property::PaddingTop, "auto"), None);
    }

    #[test]
    fn global_keywords_and_font_values() {
        assert_eq!(
            parse_value(Property::Color, "inherit"),
            Some(SpecValue::Global(GlobalKeyword::Inherit))
        );
        assert_eq!(
            parse_value(Property::Width, "initial"),
            Some(SpecValue::Global(GlobalKeyword::Initial))
        );
        assert_eq!(
            parse_value(Property::Display, "unset"),
            Some(SpecValue::Global(GlobalKeyword::Unset))
        );
        assert_eq!(
            parse_value(Property::FontSize, "xx-large"),
            Some(SpecValue::FontSize(FontSizeSpec::Abs(AbsFontSize::XxLarge)))
        );
        assert_eq!(
            parse_value(Property::FontWeight, "bold"),
            Some(SpecValue::FontWeight(FontWeightSpec::Bold))
        );
        assert_eq!(
            parse_value(Property::FontWeight, "350"),
            Some(SpecValue::FontWeight(FontWeightSpec::Number(350)))
        );
        assert_eq!(
            parse_value(Property::LineHeight, "1.5"),
            Some(SpecValue::LineHeight(LineHeightSpec::Number(1.5)))
        );
        assert_eq!(
            parse_value(Property::LineHeight, "normal"),
            Some(SpecValue::LineHeight(LineHeightSpec::Normal))
        );
    }

    #[test]
    fn unsupported_values_are_invalid() {
        // Documented unsupported values must NOT parse (never faked).
        // Table display values are now supported (see `tests/table_style.rs`).
        assert_eq!(parse_value(Property::Display, "table-caption"), None);
        assert_eq!(parse_value(Property::Display, "contents"), None);
        assert_eq!(parse_value(Property::TextAlign, "justify"), None);
        assert_eq!(parse_value(Property::WhiteSpace, "pre-wrap"), None);
        assert_eq!(parse_value(Property::Position, "sticky"), None);
        assert_eq!(parse_value(Property::OverflowY, "clip"), None);
        assert_eq!(parse_value(Property::Width, "10pt"), None);
        assert_eq!(parse_value(Property::Color, "hsl(0, 100%, 50%)"), None);
    }

    #[test]
    fn shorthand_expansion() {
        let margin = expand_shorthand(Target::ShMargin, "1px 2px 3px 4px").unwrap();
        assert_eq!(
            margin,
            vec![
                (Property::MarginTop, "1px"),
                (Property::MarginRight, "2px"),
                (Property::MarginBottom, "3px"),
                (Property::MarginLeft, "4px"),
            ]
        );
        let two = expand_shorthand(Target::ShPadding, "1px 2px").unwrap();
        assert_eq!(two[0], (Property::PaddingTop, "1px"));
        assert_eq!(two[1], (Property::PaddingRight, "2px"));
        assert_eq!(two[2], (Property::PaddingBottom, "1px"));
        assert_eq!(two[3], (Property::PaddingLeft, "2px"));
        // CSS-wide keyword applies to all edges.
        let inh = expand_shorthand(Target::ShMargin, "inherit").unwrap();
        assert_eq!(inh.len(), 4);
        assert_eq!(inh[0].1, "inherit");
        // Invalid: keyword in a multi-value shorthand.
        assert!(expand_shorthand(Target::ShMargin, "inherit 2px").is_none());
        // overflow: 1 or 2 components.
        let ov = expand_shorthand(Target::ShOverflow, "hidden").unwrap();
        assert_eq!(
            ov,
            vec![
                (Property::OverflowX, "hidden"),
                (Property::OverflowY, "hidden")
            ]
        );
        assert!(expand_shorthand(Target::ShOverflow, "a b c").is_none());
    }

    #[test]
    fn border_shorthand_width_and_color_extraction() {
        // Widths first (top/right/bottom/left), then colors, same order.
        let b = expand_shorthand(Target::ShBorder, "1px solid red").unwrap();
        assert_eq!(b.len(), 8);
        assert!(b[..4].iter().all(|(_, v)| *v == "1px"));
        assert!(b[4..].iter().all(|(_, v)| *v == "red"));
        // Omitted components fall back to their CSS initial values.
        let medium = expand_shorthand(Target::ShBorder, "solid").unwrap();
        assert!(medium[..4].iter().all(|(_, v)| *v == "medium"));
        assert!(medium[4..].iter().all(|(_, v)| *v == "currentcolor"));
        assert!(expand_shorthand(Target::ShBorder, "bogus-component").is_none());
        assert!(expand_shorthand(Target::ShBorder, "1px 2px").is_none());
        // At most one width and one color component (CSS `border` grammar).
        assert!(expand_shorthand(Target::ShBorder, "1px solid red blue").is_none());
        assert!(expand_shorthand(Target::ShBorder, "red 1px 2px").is_none());
        // `currentcolor` is a valid color component.
        let cc = expand_shorthand(Target::ShBorder, "2px solid currentcolor").unwrap();
        assert!(cc[..4].iter().all(|(_, v)| *v == "2px"));
        assert!(cc[4..].iter().all(|(_, v)| *v == "currentcolor"));
        // CSS-wide keyword reaches both width and color longhands.
        let inh = expand_shorthand(Target::ShBorder, "inherit").unwrap();
        assert_eq!(inh.len(), 8);
        assert!(inh.iter().all(|(_, v)| *v == "inherit"));
    }

    #[test]
    fn border_color_shorthand_expansion() {
        let two = expand_shorthand(Target::ShBorderColor, "red blue").unwrap();
        assert_eq!(
            two,
            vec![
                (Property::BorderTopColor, "red"),
                (Property::BorderRightColor, "blue"),
                (Property::BorderBottomColor, "red"),
                (Property::BorderLeftColor, "blue"),
            ]
        );
        let one = expand_shorthand(Target::ShBorderColor, "currentcolor").unwrap();
        assert!(one.iter().all(|(_, v)| *v == "currentcolor"));
        // The `border-style` shorthand validates but contributes nothing.
        assert_eq!(
            expand_shorthand(Target::ShBorderStyle, "solid dotted"),
            Some(Vec::new())
        );
        assert!(expand_shorthand(Target::ShBorderStyle, "solid bogus").is_none());
    }

    #[test]
    fn split_components_handles_functions() {
        let comps = split_components("1px rgb(1, 2, 3) 2px").unwrap();
        assert_eq!(comps, vec!["1px", "rgb(1, 2, 3)", "2px"]);
        assert!(split_components("rgb(1, 2").is_none());
    }

    #[test]
    fn property_name_mapping() {
        assert_eq!(target_for("color"), Some(Target::Long(Property::Color)));
        assert_eq!(
            target_for("background-color"),
            Some(Target::Long(Property::BackgroundColor))
        );
        assert_eq!(target_for("margin"), Some(Target::ShMargin));
        assert_eq!(
            target_for("border-top-color"),
            Some(Target::Long(Property::BorderTopColor))
        );
        assert_eq!(target_for("border-color"), Some(Target::ShBorderColor));
        assert_eq!(target_for("border-style"), Some(Target::ShBorderStyle));
        assert_eq!(target_for("font"), None);
        assert_eq!(target_for("--custom"), None);
        assert!(Property::FontSize.is_inherited());
        assert!(!Property::Width.is_inherited());
        // `border-color` is not inherited.
        assert!(!Property::BorderTopColor.is_inherited());
    }
}
