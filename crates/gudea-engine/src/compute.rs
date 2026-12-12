//! Computed-style resolution: cascade winners → computed values, with
//! inheritance and unit computation.
//!
//! The element's computed style is built from, in order:
//! 1. the UA `display` default table ([`crate::cascade::ua_display`]) and
//!    the CSS initial values of the frozen contract
//!    ([`crate::style::ComputedStyle::default`]),
//! 2. overridden by cascade winners per property (invalid values fall
//!    through to the next candidate, per CSS), with `@media` conditions
//!    evaluated against the caller's viewport ([`crate::media`]) and
//!    `var()`/`env()` substituted from the inherited custom-property
//!    environment ([`crate::variables`], including `@property`
//!    registration), with `@supports` blocks gated by
//!    [`crate::supports`],
//! 3. with inherited properties falling back to the parent's computed
//!    value and everything else to its initial value.
//!
//! # Value computation
//!
//! - `font-size` is computed first: `em` against the *parent* font-size,
//!   `rem` against the root element's computed font-size (the initial 16px
//!   for the root itself), `%` against the parent font-size; absolute
//!   keywords `xx-small … xx-large` are 9/10/13/16/18/24/32px and
//!   `larger`/`smaller` scale by 1.2.
//! - Every other length: `em` against the element's *own* computed
//!   font-size, `rem` against the root font-size.
//! - `width`/`height`/margins/insets keep `Percent` in
//!   [`SizeValue`] for layout to resolve against the containing block
//!   (`compute()` has no containing-block context).
//! - Padding and border widths are resolved pixels ([`EdgeF32`]): a
//!   percentage resolves against the *parent's* computed width when that is
//!   a definite `Px` value, and against `0` otherwise — without a
//!   containing block this is the best determinable base. **Documented
//!   limitation.**
//! - `line-height`: `normal` = 1.2 × font-size (frozen contract),
//!   `<number>` × font-size, `<length>` absolute. A `line-height` declared
//!   as a `<number>` is inherited as a *factor* and recomputed against the
//!   inheritor's own font-size (CSS semantics); lengths inherit as pixels.
//! - `font-weight` `bolder`/`lighter` resolve with the CSS Fonts 4
//!   threshold table (bolder: <350→400, 350–549→700, ≥550→900;
//!   lighter: ≤550→100, 551–749→400, ≥750→700).
//! - Flexbox properties are non-inherited (explicit `inherit` works);
//!   `flex-basis` and `row-gap`/`column-gap` keep percentages in
//!   [`SizeValue`] so layout resolves them against the flex container's
//!   content box — **Implemented and tested**.
//! - `float` and `clear` are non-inherited enum properties (initial `none`
//!   each); explicit `inherit` reaches the parent's computed value —
//!   **Implemented and tested**.
//! - CSS table properties (`border-collapse`, `table-layout`,
//!   `vertical-align`, `border-spacing`) are non-inherited; explicit
//!   `inherit` works. `border-spacing` lengths resolve to pixels against the
//!   element's font-size (`em`/`rem`) — percentages are rejected by the
//!   parser — **Implemented and tested**.
//! - Grid properties (track lists and line placements) are non-inherited;
//!   explicit `inherit` works. Track percentages stay in
//!   [`gudea_css::TrackBreadth`] for layout to resolve against the grid
//!   container's content box — **Implemented and tested**.
//! - Math functions (`calc`/`min`/`max`/`clamp`) are evaluated with the
//!   basis built from the element's font-size, the root font-size and (where
//!   definite) the parent's width. Pure percentages stay in [`SizeValue`];
//!   mixed length-percentage expressions without a definite container basis
//!   fail deterministically and fall through the cascade — **Documented**.
//!   For padding/border the parent width is the percentage base (existing
//!   documented limitation). Grid track math resolves against the inline
//!   axis for columns and the block axis for rows.
//! - Transition/animation lists are zipped from their shorthand and longhand
//!   components with CSS list repetition; more than 8 layers are truncated
//!   deterministically (the `Copy` contract). No animation clock exists.
//! - Colors: see [`crate::values::parse_color`]; `currentcolor` resolves to
//!   the element's computed `color` (for `color` itself: the inherited
//!   color). Per-side border colors (`border-color`, `border-*-color`, the
//!   `border` shorthand's color component) are **not** inherited and have
//!   `currentcolor` as their CSS initial value, so each side resolves to
//!   the element's own computed `color` when undeclared — **Implemented
//!   and tested**.
//!
//! # Coverage and status
//!
//! The whole resolution pipeline is **Implemented and tested**. Containing
//! block–relative percentage resolution for padding/border is
//! **Partially implemented** (parent-width fallback above). `rem` for the
//! root element resolves against the initial font-size (there is no
//! separate root font-size setting yet) — **Planned**.

use gudea_css::{Stylesheet, TrackBreadth, TrackList};
use gudea_dom::{Document, NodeData, NodeId};

use crate::animation::{
    AnimationList, AnimationSpec, NameList, TimeList, TimingList, TransitionList, TransitionSpec,
    MAX_ANIMATIONS, MAX_TRANSITIONS,
};
use crate::cascade::{self, Candidates, Collected};
use crate::container::ContainerSize;
use crate::matching;
use crate::math::{MathAxis, MathBasis};
use crate::media::Viewport;
use crate::style::{
    BorderColors, BorderSpacing, Color, ComputedStyle, DisplayMode, EdgeF32, EdgeSizes, SizeValue,
};
use crate::values::{
    self, AbsFontSize, ColorSpec, FontSizeSpec, FontWeightSpec, GlobalKeyword, LineHeightSpec,
    Property, SizeSpec, SpecTrack, SpecValue, INITIAL_FONT_SIZE,
};
use crate::variables::{self, CustomEnv};

/// How an inherited `line-height` travels down the tree.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LineHeightComputed {
    /// A `<number>` factor (also used for `normal` = 1.2).
    Number(f32),
    /// An absolute length in pixels.
    Px(f32),
}

/// The parent's computed information needed by [`compute_element`].
///
/// Not `Copy` because it carries the inherited custom-property environment.
#[derive(Debug, Clone)]
struct ParentInfo {
    style: ComputedStyle,
    line_height: LineHeightComputed,
    custom: CustomEnv,
}

/// Cascade candidate values after `var()` substitution.
///
/// Each entry is the resolved text of one declaration candidate; a
/// declaration whose `var()` could not be resolved is dropped here (it
/// contributes no candidate, so resolution falls through per CSS).
struct ExpandedCandidates {
    lists: Vec<Vec<String>>,
}

impl ExpandedCandidates {
    fn from_candidates(candidates: Candidates<'_>, env: &CustomEnv, viewport: Viewport) -> Self {
        let lists = candidates
            .into_lists()
            .into_iter()
            .map(|list| {
                list.into_iter()
                    .filter_map(|raw| variables::expand(raw, env, viewport))
                    .collect()
            })
            .collect();
        ExpandedCandidates { lists }
    }

    fn get(&self, prop: Property) -> &[String] {
        &self.lists[prop.index()]
    }
}

/// Unit-resolution context for one element.
struct Ctx {
    /// The element's own computed font-size.
    font_size: f32,
    /// The root element's computed font-size.
    root_font: f32,
    /// The parent's computed width (for `%` padding/border resolution).
    parent_width: Option<SizeValue>,
}

impl Ctx {
    /// The basis supplied to the math evaluator. `em`/`rem` always resolve;
    /// percentages resolve only where a definite parent width is known —
    /// otherwise a pure percentage stays a percentage and a mixed
    /// length-percentage expression fails deterministically (falls through
    /// the cascade). **Documented.**
    fn math_basis(&self) -> MathBasis {
        let w = self.parent_width.and_then(|s| match s {
            SizeValue::Px(v) => Some(v),
            _ => None,
        });
        MathBasis::new(self.font_size, self.root_font, w, w)
    }

    /// Resolves a length spec to pixels for non-font-size properties.
    fn length_px(&self, s: SizeSpec) -> Option<f32> {
        Some(match s {
            SizeSpec::Auto => 0.0,
            SizeSpec::Px(v) => v,
            SizeSpec::Em(v) => v * self.font_size,
            SizeSpec::Rem(v) => v * self.root_font,
            SizeSpec::Percent(v) => v / 100.0 * self.parent_width_px(),
            SizeSpec::Math(e) => match e.evaluate(self.math_basis(), MathAxis::Inline).ok()? {
                SizeValue::Px(v) => v,
                SizeValue::Percent(p) => p / 100.0 * self.parent_width_px(),
                SizeValue::Auto => 0.0,
            },
        })
    }

    /// Resolves a length spec to a [`SizeValue`] (percentages preserved).
    /// `None` means a math expression failed its unit/basis checks.
    fn size_value(&self, s: SizeSpec, axis: MathAxis) -> Option<SizeValue> {
        Some(match s {
            SizeSpec::Auto => SizeValue::Auto,
            SizeSpec::Px(v) => SizeValue::Px(v),
            SizeSpec::Em(v) => SizeValue::Px(v * self.font_size),
            SizeSpec::Rem(v) => SizeValue::Px(v * self.root_font),
            SizeSpec::Percent(v) => SizeValue::Percent(v),
            SizeSpec::Math(e) => e.evaluate(self.math_basis(), axis).ok()?,
        })
    }

    /// The definite parent width used as percentage base for padding and
    /// border widths (0 when indeterminate — documented limitation).
    fn parent_width_px(&self) -> f32 {
        match self.parent_width {
            Some(SizeValue::Px(w)) => w,
            _ => 0.0,
        }
    }
}

/// The value a CSS-wide keyword resolves to.
fn global_value<T: Copy>(kw: GlobalKeyword, inherited: bool, parent_val: T, initial: T) -> T {
    match kw {
        GlobalKeyword::Inherit => parent_val,
        GlobalKeyword::Initial => initial,
        GlobalKeyword::Unset => {
            if inherited {
                parent_val
            } else {
                initial
            }
        }
    }
}

/// Picks the first cascade candidate whose value parses and applies;
/// falls back to the parent's value (inherited properties) or the initial
/// value.
fn resolve_with<T: Copy>(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: T,
    initial: T,
    apply: impl Fn(SpecValue) -> Option<T>,
) -> T {
    for raw in cands.get(prop) {
        let spec = match values::parse_value(prop, raw) {
            Some(s) => s,
            None => continue,
        };
        let v = match spec {
            SpecValue::Global(kw) => {
                Some(global_value(kw, prop.is_inherited(), parent_val, initial))
            }
            other => apply(other),
        };
        if let Some(v) = v {
            return v;
        }
    }
    if prop.is_inherited() {
        parent_val
    } else {
        initial
    }
}

/// Parent's field value, or `initial` at the top of the tree.
fn pv<T: Copy>(parent: Option<&ParentInfo>, f: impl FnOnce(&ComputedStyle) -> T, initial: T) -> T {
    match parent {
        Some(p) => f(&p.style),
        None => initial,
    }
}

/// Computes the style of any node: elements get their computed style;
/// non-elements return [`ComputedStyle::default`] (frozen contract).
///
/// Works for elements at any depth and for detached element subtrees (a
/// detached top element is treated as a root).
pub(crate) fn compute_for_node(
    sheets: &[Stylesheet],
    doc: &Document,
    id: NodeId,
    viewport: Viewport,
    container: Option<ContainerSize>,
) -> ComputedStyle {
    let elem = match doc.data(id) {
        Some(NodeData::Element { .. }) => id,
        _ => return ComputedStyle::default(),
    };
    // Chain from the topmost element ancestor down to `elem`.
    let mut chain = vec![elem];
    let mut cur = elem;
    while let Some(p) = doc.parent(cur) {
        if matching::is_element(doc, p) {
            chain.push(p);
            cur = p;
        } else {
            break;
        }
    }
    chain.reverse();

    let mut parent: Option<ParentInfo> = None;
    let mut root_font = INITIAL_FONT_SIZE;
    let mut style = ComputedStyle::default();
    for (i, &e) in chain.iter().enumerate() {
        let info = compute_element(
            sheets,
            doc,
            e,
            parent.as_ref(),
            root_font,
            viewport,
            container,
        );
        if i == 0 {
            // The root element's font-size is the `rem` base for the tree;
            // its own `rem` values resolve against the initial font-size.
            root_font = info.style.font_size;
        }
        style = info.style;
        parent = Some(info);
    }
    style
}

/// Computes one element's style given its parent's computed info.
fn compute_element(
    sheets: &[Stylesheet],
    doc: &Document,
    id: NodeId,
    parent: Option<&ParentInfo>,
    root_font: f32,
    viewport: Viewport,
    container: Option<ContainerSize>,
) -> ParentInfo {
    let Collected { candidates, custom } = cascade::collect(sheets, doc, id, viewport, container);
    // Custom properties inherit from the parent's resolved environment; own
    // declarations override inherited ones at the same name. `@property`
    // registrations (initial values, inheritance flag, syntax validation)
    // and the viewport's env() insets are applied by `build_env`.
    let empty: CustomEnv = Vec::new();
    let inherited = parent.map(|p| &p.custom).unwrap_or(&empty);
    let registry = variables::build_registry(sheets);
    let env = variables::build_env(inherited, custom, &registry, viewport);
    // Substitute var()/env() once, before any property value parsing.
    let cands = ExpandedCandidates::from_candidates(candidates, &env, viewport);
    let tag = doc.tag_name(id).unwrap_or("").to_ascii_lowercase();
    let init = ComputedStyle::default();

    // Font-size first: `em` of every other property depends on it.
    let font_size = resolve_font_size(
        &cands,
        pv(parent, |s| s.font_size, INITIAL_FONT_SIZE),
        root_font,
    );
    let ctx = Ctx {
        font_size,
        root_font,
        parent_width: parent.map(|p| p.style.width),
    };
    let (line_height_px, line_height) = resolve_line_height(&cands, parent, font_size, root_font);
    let parent_color = pv(parent, |s| s.color, init.color);
    let color = resolve_color(
        &cands,
        Property::Color,
        parent_color,
        init.color,
        parent_color,
    );
    let out = ComputedStyle {
        font_size,

        // display: UA default table when nothing cascades.
        display: resolve_display(&cands, &tag, parent, init.display),

        // Sizes kept with percentages for layout (width/height/margins/insets).
        width: resolve_nonneg_size(
            &cands,
            Property::Width,
            pv(parent, |s| s.width, init.width),
            init.width,
            &ctx,
            MathAxis::Inline,
        ),
        height: resolve_nonneg_size(
            &cands,
            Property::Height,
            pv(parent, |s| s.height, init.height),
            init.height,
            &ctx,
            MathAxis::Block,
        ),
        margin: EdgeSizes {
            top: resolve_size(
                &cands,
                Property::MarginTop,
                pv(parent, |s| s.margin.top, init.margin.top),
                init.margin.top,
                &ctx,
                MathAxis::Block,
            ),
            right: resolve_size(
                &cands,
                Property::MarginRight,
                pv(parent, |s| s.margin.right, init.margin.right),
                init.margin.right,
                &ctx,
                MathAxis::Inline,
            ),
            bottom: resolve_size(
                &cands,
                Property::MarginBottom,
                pv(parent, |s| s.margin.bottom, init.margin.bottom),
                init.margin.bottom,
                &ctx,
                MathAxis::Block,
            ),
            left: resolve_size(
                &cands,
                Property::MarginLeft,
                pv(parent, |s| s.margin.left, init.margin.left),
                init.margin.left,
                &ctx,
                MathAxis::Inline,
            ),
        },
        top: resolve_size(
            &cands,
            Property::Top,
            pv(parent, |s| s.top, init.top),
            init.top,
            &ctx,
            MathAxis::Block,
        ),
        right: resolve_size(
            &cands,
            Property::Right,
            pv(parent, |s| s.right, init.right),
            init.right,
            &ctx,
            MathAxis::Inline,
        ),
        bottom: resolve_size(
            &cands,
            Property::Bottom,
            pv(parent, |s| s.bottom, init.bottom),
            init.bottom,
            &ctx,
            MathAxis::Block,
        ),
        left: resolve_size(
            &cands,
            Property::Left,
            pv(parent, |s| s.left, init.left),
            init.left,
            &ctx,
            MathAxis::Inline,
        ),

        // Resolved-pixel edges: padding and borders.
        padding: EdgeF32 {
            top: resolve_edge(
                &cands,
                Property::PaddingTop,
                pv(parent, |s| s.padding.top, init.padding.top),
                init.padding.top,
                &ctx,
            ),
            right: resolve_edge(
                &cands,
                Property::PaddingRight,
                pv(parent, |s| s.padding.right, init.padding.right),
                init.padding.right,
                &ctx,
            ),
            bottom: resolve_edge(
                &cands,
                Property::PaddingBottom,
                pv(parent, |s| s.padding.bottom, init.padding.bottom),
                init.padding.bottom,
                &ctx,
            ),
            left: resolve_edge(
                &cands,
                Property::PaddingLeft,
                pv(parent, |s| s.padding.left, init.padding.left),
                init.padding.left,
                &ctx,
            ),
        },
        border_width: EdgeF32 {
            top: resolve_edge(
                &cands,
                Property::BorderTopWidth,
                pv(parent, |s| s.border_width.top, init.border_width.top),
                init.border_width.top,
                &ctx,
            ),
            right: resolve_edge(
                &cands,
                Property::BorderRightWidth,
                pv(parent, |s| s.border_width.right, init.border_width.right),
                init.border_width.right,
                &ctx,
            ),
            bottom: resolve_edge(
                &cands,
                Property::BorderBottomWidth,
                pv(parent, |s| s.border_width.bottom, init.border_width.bottom),
                init.border_width.bottom,
                &ctx,
            ),
            left: resolve_edge(
                &cands,
                Property::BorderLeftWidth,
                pv(parent, |s| s.border_width.left, init.border_width.left),
                init.border_width.left,
                &ctx,
            ),
        },

        // Enum-valued properties.
        box_sizing: resolve_with(
            &cands,
            Property::BoxSizing,
            pv(parent, |s| s.box_sizing, init.box_sizing),
            init.box_sizing,
            |spec| match spec {
                SpecValue::BoxSizing(v) => Some(v),
                _ => None,
            },
        ),
        position: resolve_with(
            &cands,
            Property::Position,
            pv(parent, |s| s.position, init.position),
            init.position,
            |spec| match spec {
                SpecValue::Position(v) => Some(v),
                _ => None,
            },
        ),
        // `float` / `clear` are non-inherited (explicit `inherit` works).
        float: resolve_with(
            &cands,
            Property::Float,
            pv(parent, |s| s.float, init.float),
            init.float,
            |spec| match spec {
                SpecValue::Float(v) => Some(v),
                _ => None,
            },
        ),
        clear: resolve_with(
            &cands,
            Property::Clear,
            pv(parent, |s| s.clear, init.clear),
            init.clear,
            |spec| match spec {
                SpecValue::Clear(v) => Some(v),
                _ => None,
            },
        ),
        // Fragmentation properties: non-inherited enum values (explicit
        // `inherit` works). See `crate::style::BreakValue` for the subset.
        break_before: resolve_with(
            &cands,
            Property::BreakBefore,
            pv(parent, |s| s.break_before, init.break_before),
            init.break_before,
            |spec| match spec {
                SpecValue::BreakValue(v) => Some(v),
                _ => None,
            },
        ),
        break_after: resolve_with(
            &cands,
            Property::BreakAfter,
            pv(parent, |s| s.break_after, init.break_after),
            init.break_after,
            |spec| match spec {
                SpecValue::BreakValue(v) => Some(v),
                _ => None,
            },
        ),
        break_inside: resolve_with(
            &cands,
            Property::BreakInside,
            pv(parent, |s| s.break_inside, init.break_inside),
            init.break_inside,
            |spec| match spec {
                SpecValue::BreakValue(v) => Some(v),
                _ => None,
            },
        ),
        // CSS table properties: all non-inherited (explicit `inherit` works) and
        // the `border-spacing` lengths resolve to pixels at compute time.
        border_collapse: resolve_with(
            &cands,
            Property::BorderCollapse,
            pv(parent, |s| s.border_collapse, init.border_collapse),
            init.border_collapse,
            |spec| match spec {
                SpecValue::BorderCollapse(v) => Some(v),
                _ => None,
            },
        ),
        table_layout: resolve_with(
            &cands,
            Property::TableLayout,
            pv(parent, |s| s.table_layout, init.table_layout),
            init.table_layout,
            |spec| match spec {
                SpecValue::TableLayout(v) => Some(v),
                _ => None,
            },
        ),
        vertical_align: resolve_with(
            &cands,
            Property::VerticalAlign,
            pv(parent, |s| s.vertical_align, init.vertical_align),
            init.vertical_align,
            |spec| match spec {
                SpecValue::VerticalAlign(v) => Some(v),
                _ => None,
            },
        ),
        border_spacing: resolve_with(
            &cands,
            Property::BorderSpacing,
            pv(parent, |s| s.border_spacing, init.border_spacing),
            init.border_spacing,
            |spec| match spec {
                SpecValue::BorderSpacing {
                    horizontal,
                    vertical,
                } => Some(BorderSpacing {
                    horizontal: ctx.length_px(horizontal)?.max(0.0),
                    vertical: ctx.length_px(vertical)?.max(0.0),
                }),
                _ => None,
            },
        ),
        text_align: resolve_with(
            &cands,
            Property::TextAlign,
            pv(parent, |s| s.text_align, init.text_align),
            init.text_align,
            |spec| match spec {
                SpecValue::TextAlign(v) => Some(v),
                _ => None,
            },
        ),
        white_space: resolve_with(
            &cands,
            Property::WhiteSpace,
            pv(parent, |s| s.white_space, init.white_space),
            init.white_space,
            |spec| match spec {
                SpecValue::WhiteSpace(v) => Some(v),
                _ => None,
            },
        ),
        overflow_x: resolve_with(
            &cands,
            Property::OverflowX,
            pv(parent, |s| s.overflow_x, init.overflow_x),
            init.overflow_x,
            |spec| match spec {
                SpecValue::Overflow(v) => Some(v),
                _ => None,
            },
        ),
        overflow_y: resolve_with(
            &cands,
            Property::OverflowY,
            pv(parent, |s| s.overflow_y, init.overflow_y),
            init.overflow_y,
            |spec| match spec {
                SpecValue::Overflow(v) => Some(v),
                _ => None,
            },
        ),

        // Flexbox properties (all non-inherited; percentages on flex-basis and
        // gaps stay in SizeValue for layout to resolve against the content box).
        flex_direction: resolve_with(
            &cands,
            Property::FlexDirection,
            pv(parent, |s| s.flex_direction, init.flex_direction),
            init.flex_direction,
            |spec| match spec {
                SpecValue::FlexDirection(v) => Some(v),
                _ => None,
            },
        ),
        flex_wrap: resolve_with(
            &cands,
            Property::FlexWrap,
            pv(parent, |s| s.flex_wrap, init.flex_wrap),
            init.flex_wrap,
            |spec| match spec {
                SpecValue::FlexWrap(v) => Some(v),
                _ => None,
            },
        ),
        justify_content: resolve_with(
            &cands,
            Property::JustifyContent,
            pv(parent, |s| s.justify_content, init.justify_content),
            init.justify_content,
            |spec| match spec {
                SpecValue::JustifyContent(v) => Some(v),
                _ => None,
            },
        ),
        align_items: resolve_with(
            &cands,
            Property::AlignItems,
            pv(parent, |s| s.align_items, init.align_items),
            init.align_items,
            |spec| match spec {
                SpecValue::AlignItems(v) => Some(v),
                _ => None,
            },
        ),
        align_self: resolve_with(
            &cands,
            Property::AlignSelf,
            pv(parent, |s| s.align_self, init.align_self),
            init.align_self,
            |spec| match spec {
                SpecValue::AlignSelf(v) => Some(v),
                _ => None,
            },
        ),
        flex_grow: resolve_with(
            &cands,
            Property::FlexGrow,
            pv(parent, |s| s.flex_grow, init.flex_grow),
            init.flex_grow,
            |spec| match spec {
                SpecValue::Number(v) => Some(v),
                _ => None,
            },
        ),
        flex_shrink: resolve_with(
            &cands,
            Property::FlexShrink,
            pv(parent, |s| s.flex_shrink, init.flex_shrink),
            init.flex_shrink,
            |spec| match spec {
                SpecValue::Number(v) => Some(v),
                _ => None,
            },
        ),
        order: resolve_with(
            &cands,
            Property::Order,
            pv(parent, |s| s.order, init.order),
            init.order,
            |spec| match spec {
                SpecValue::Integer(v) => Some(v),
                _ => None,
            },
        ),
        flex_basis: resolve_nonneg_size(
            &cands,
            Property::FlexBasis,
            pv(parent, |s| s.flex_basis, init.flex_basis),
            init.flex_basis,
            &ctx,
            MathAxis::Inline,
        ),
        row_gap: resolve_nonneg_size(
            &cands,
            Property::RowGap,
            pv(parent, |s| s.row_gap, init.row_gap),
            init.row_gap,
            &ctx,
            MathAxis::Block,
        ),
        column_gap: resolve_nonneg_size(
            &cands,
            Property::ColumnGap,
            pv(parent, |s| s.column_gap, init.column_gap),
            init.column_gap,
            &ctx,
            MathAxis::Inline,
        ),

        // Grid properties (all non-inherited; percentages stay in TrackBreadth
        // for layout to resolve against the grid container's content box).
        grid_template_columns: resolve_tracks(
            &cands,
            Property::GridTemplateColumns,
            pv(
                parent,
                |s| s.grid_template_columns,
                init.grid_template_columns,
            ),
            init.grid_template_columns,
            &ctx,
            MathAxis::Inline,
        ),
        grid_template_rows: resolve_tracks(
            &cands,
            Property::GridTemplateRows,
            pv(parent, |s| s.grid_template_rows, init.grid_template_rows),
            init.grid_template_rows,
            &ctx,
            MathAxis::Block,
        ),
        grid_column_start: resolve_with(
            &cands,
            Property::GridColumnStart,
            pv(parent, |s| s.grid_column_start, init.grid_column_start),
            init.grid_column_start,
            |spec| match spec {
                SpecValue::GridLine(v) => Some(v),
                _ => None,
            },
        ),
        grid_column_end: resolve_with(
            &cands,
            Property::GridColumnEnd,
            pv(parent, |s| s.grid_column_end, init.grid_column_end),
            init.grid_column_end,
            |spec| match spec {
                SpecValue::GridLine(v) => Some(v),
                _ => None,
            },
        ),
        grid_row_start: resolve_with(
            &cands,
            Property::GridRowStart,
            pv(parent, |s| s.grid_row_start, init.grid_row_start),
            init.grid_row_start,
            |spec| match spec {
                SpecValue::GridLine(v) => Some(v),
                _ => None,
            },
        ),
        grid_row_end: resolve_with(
            &cands,
            Property::GridRowEnd,
            pv(parent, |s| s.grid_row_end, init.grid_row_end),
            init.grid_row_end,
            |spec| match spec {
                SpecValue::GridLine(v) => Some(v),
                _ => None,
            },
        ),

        // Transitions / animations (data model only; no clock or interpolation).
        transitions: resolve_transitions(
            &cands,
            pv(parent, |s| s.transitions, TransitionList::default()),
        ),
        animations: resolve_animations(
            &cands,
            pv(parent, |s| s.animations, AnimationList::default()),
        ),

        // Fonts.
        font_weight: resolve_font_weight(&cands, pv(parent, |s| s.font_weight, init.font_weight)),
        line_height: line_height_px,

        // Colors (`currentcolor` resolves to the element's computed color).
        color,
        background_color: resolve_color(
            &cands,
            Property::BackgroundColor,
            pv(parent, |s| s.background_color, init.background_color),
            init.background_color,
            color,
        ),

        // Border colors: `border-color` is NOT inherited, and `currentcolor` —
        // including the CSS initial value of each side — resolves to this
        // element's own computed `color` (matching the pre-extension behavior
        // of borders painting in `color`).
        border_color: BorderColors {
            top: resolve_border_color(
                &cands,
                Property::BorderTopColor,
                pv(parent, |s| s.border_color.top, init.border_color.top),
                color,
            ),
            right: resolve_border_color(
                &cands,
                Property::BorderRightColor,
                pv(parent, |s| s.border_color.right, init.border_color.right),
                color,
            ),
            bottom: resolve_border_color(
                &cands,
                Property::BorderBottomColor,
                pv(parent, |s| s.border_color.bottom, init.border_color.bottom),
                color,
            ),
            left: resolve_border_color(
                &cands,
                Property::BorderLeftColor,
                pv(parent, |s| s.border_color.left, init.border_color.left),
                color,
            ),
        },
        ..Default::default()
    };

    ParentInfo {
        style: out,
        line_height,
        custom: env,
    }
}

// ---------------------------------------------------------------------------
// Property-specific resolution
// ---------------------------------------------------------------------------

/// Negative sizes are clamped to zero for properties that cannot be
/// negative (CSS behavior; relevant for math results).
fn clamp_nonneg(v: SizeValue) -> SizeValue {
    match v {
        SizeValue::Px(x) if x < 0.0 => SizeValue::Px(0.0),
        SizeValue::Percent(x) if x < 0.0 => SizeValue::Percent(0.0),
        other => other,
    }
}

/// Margins/insets: percentages stay in [`SizeValue`]; negatives allowed.
fn resolve_size(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: SizeValue,
    initial: SizeValue,
    ctx: &Ctx,
    axis: MathAxis,
) -> SizeValue {
    resolve_size_impl(cands, prop, parent_val, initial, ctx, axis, false)
}

/// `width`/`height`/`flex-basis`/gaps: non-negative sizes.
fn resolve_nonneg_size(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: SizeValue,
    initial: SizeValue,
    ctx: &Ctx,
    axis: MathAxis,
) -> SizeValue {
    resolve_size_impl(cands, prop, parent_val, initial, ctx, axis, true)
}

fn resolve_size_impl(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: SizeValue,
    initial: SizeValue,
    ctx: &Ctx,
    axis: MathAxis,
    nonneg: bool,
) -> SizeValue {
    resolve_with(cands, prop, parent_val, initial, |spec| match spec {
        SpecValue::Size(s) => ctx
            .size_value(s, axis)
            .map(|v| if nonneg { clamp_nonneg(v) } else { v }),
        _ => None,
    })
}

/// Padding/border widths: resolved pixels (`auto` → 0 per the contract).
fn resolve_edge(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: f32,
    initial: f32,
    ctx: &Ctx,
) -> f32 {
    resolve_with(cands, prop, parent_val, initial, |spec| match spec {
        SpecValue::Size(s) => ctx.length_px(s).map(|v| v.max(0.0)),
        _ => None,
    })
}

/// Grid track lists, evaluating any math breadths against `axis`.
fn resolve_tracks(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: TrackList,
    initial: TrackList,
    ctx: &Ctx,
    axis: MathAxis,
) -> TrackList {
    resolve_with(cands, prop, parent_val, initial, |spec| match spec {
        SpecValue::Tracks(t) => Some(t),
        SpecValue::SpecTracks(t) => {
            let mut out = Vec::new();
            for track in t.as_slice() {
                let breadth = match *track {
                    SpecTrack::Breadth(b) => b,
                    SpecTrack::MinMax { min, max } => TrackBreadth::MinMax { min, max },
                    SpecTrack::Math(e) => match e.evaluate(ctx.math_basis(), axis).ok()? {
                        SizeValue::Px(v) => TrackBreadth::Px(v.max(0.0)),
                        SizeValue::Percent(v) => TrackBreadth::Percent(v.max(0.0)),
                        SizeValue::Auto => TrackBreadth::Auto,
                    },
                };
                out.push(breadth);
            }
            TrackList::from_slice(&out)
        }
        _ => None,
    })
}

/// Zips the `transition` shorthand and its longhands into computed layers.
///
/// CSS list repetition applies to each component list (`get_repeated`); a
/// shorthand supplies defaults that the corresponding longhand overrides.
/// A sole `transition-property: none` disables all transitions. When more
/// than [`MAX_TRANSITIONS`] layers are requested the list is truncated
/// deterministically (documented limitation of the `Copy` contract).
fn resolve_transitions(cands: &ExpandedCandidates, parent_val: TransitionList) -> TransitionList {
    let empty = TransitionList::default();
    let short = resolve_with(
        cands,
        Property::Transition,
        parent_val,
        empty,
        |s| match s {
            SpecValue::TransitionList(v) => Some(v),
            _ => None,
        },
    );
    let no_name = NameList::default();
    let props = resolve_with(
        cands,
        Property::TransitionProp,
        no_name,
        no_name,
        |s| match s {
            SpecValue::NameList(v) => Some(v),
            _ => None,
        },
    );
    if props.len() == 1 && props.get(0).map(|n| n.is_none()) == Some(true) {
        return empty;
    }
    let no_time = TimeList::default();
    let durs = resolve_with(
        cands,
        Property::TransitionDuration,
        no_time,
        no_time,
        |s| match s {
            SpecValue::TimeList(v) => Some(v),
            _ => None,
        },
    );
    let delays = resolve_with(
        cands,
        Property::TransitionDelay,
        no_time,
        no_time,
        |s| match s {
            SpecValue::TimeList(v) => Some(v),
            _ => None,
        },
    );
    let no_timing = TimingList::default();
    let timings = resolve_with(
        cands,
        Property::TransitionTimingFunction,
        no_timing,
        no_timing,
        |s| match s {
            SpecValue::TimingList(v) => Some(v),
            _ => None,
        },
    );
    let n = [
        short.len(),
        props.len(),
        durs.len(),
        delays.len(),
        timings.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    let mut out = TransitionList::default();
    for i in 0..n.min(MAX_TRANSITIONS) {
        let base = short.get_repeated(i);
        out.push(TransitionSpec::with_property(
            props
                .get_repeated(i)
                .or_else(|| base.map(|b| b.property))
                .unwrap_or_default(),
            durs.get_repeated(i)
                .or_else(|| base.map(|b| b.duration))
                .unwrap_or(0.0),
            timings
                .get_repeated(i)
                .or_else(|| base.map(|b| b.timing))
                .unwrap_or_default(),
            delays
                .get_repeated(i)
                .or_else(|| base.map(|b| b.delay))
                .unwrap_or(0.0),
        ));
    }
    out
}

/// Zips the `animation` shorthand and its longhands into computed layers.
/// `animation-name: none` disables all animations; lists are repeated and
/// truncated exactly as for transitions.
fn resolve_animations(cands: &ExpandedCandidates, parent_val: AnimationList) -> AnimationList {
    let empty = AnimationList::default();
    let short = resolve_with(cands, Property::Animation, parent_val, empty, |s| match s {
        SpecValue::AnimationList(v) => Some(v),
        _ => None,
    });
    let no_name = NameList::default();
    let names = resolve_with(
        cands,
        Property::AnimationName,
        no_name,
        no_name,
        |s| match s {
            SpecValue::NameList(v) => Some(v),
            _ => None,
        },
    );
    if names.len() == 1 && names.get(0).map(|n| n.is_none()) == Some(true) {
        return empty;
    }
    let no_time = TimeList::default();
    let durs = resolve_with(
        cands,
        Property::AnimationDuration,
        no_time,
        no_time,
        |s| match s {
            SpecValue::TimeList(v) => Some(v),
            _ => None,
        },
    );
    let delays = resolve_with(
        cands,
        Property::AnimationDelay,
        no_time,
        no_time,
        |s| match s {
            SpecValue::TimeList(v) => Some(v),
            _ => None,
        },
    );
    let no_timing = TimingList::default();
    let timings = resolve_with(
        cands,
        Property::AnimationTimingFunction,
        no_timing,
        no_timing,
        |s| match s {
            SpecValue::TimingList(v) => Some(v),
            _ => None,
        },
    );
    let n = [
        short.len(),
        names.len(),
        durs.len(),
        delays.len(),
        timings.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    let mut out = AnimationList::default();
    for i in 0..n.min(MAX_ANIMATIONS) {
        let base = short.get_repeated(i);
        out.push(AnimationSpec::new(
            names
                .get_repeated(i)
                .or_else(|| base.map(|b| b.name))
                .unwrap_or_default(),
            durs.get_repeated(i)
                .or_else(|| base.map(|b| b.duration))
                .unwrap_or(0.0),
            timings
                .get_repeated(i)
                .or_else(|| base.map(|b| b.timing))
                .unwrap_or_default(),
            delays
                .get_repeated(i)
                .or_else(|| base.map(|b| b.delay))
                .unwrap_or(0.0),
        ));
    }
    out
}

/// `color`/`background-color`, with `currentcolor` resolution.
fn resolve_color(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: Color,
    initial: Color,
    current: Color,
) -> Color {
    resolve_with(cands, prop, parent_val, initial, |spec| match spec {
        SpecValue::Color(ColorSpec::Rgba(c)) => Some(c),
        SpecValue::Color(ColorSpec::CurrentColor) => Some(current),
        _ => None,
    })
}

/// One border side's color. Border colors are not inherited (the parent
/// value is only reachable through an explicit `inherit`); the CSS initial
/// value of each side is `currentcolor`, resolved to the element's own
/// computed `color` — so with no declaration borders keep painting in
/// `color`, exactly as before the contract extension.
fn resolve_border_color(
    cands: &ExpandedCandidates,
    prop: Property,
    parent_val: Color,
    computed_color: Color,
) -> Color {
    resolve_color(cands, prop, parent_val, computed_color, computed_color)
}

/// `display`: no declaration → the UA default table entry.
fn resolve_display(
    cands: &ExpandedCandidates,
    tag: &str,
    parent: Option<&ParentInfo>,
    initial: DisplayMode,
) -> DisplayMode {
    let parent_val = pv(parent, |s| s.display, initial);
    for raw in cands.get(Property::Display) {
        let spec = match values::parse_value(Property::Display, raw) {
            Some(s) => s,
            None => continue,
        };
        return match spec {
            SpecValue::Global(kw) => global_value(kw, false, parent_val, initial),
            SpecValue::Display(d) => d,
            _ => continue,
        };
    }
    cascade::ua_display(tag)
}

/// `font-size` is computed before everything else (inherited).
fn resolve_font_size(cands: &ExpandedCandidates, parent_font: f32, root_font: f32) -> f32 {
    for raw in cands.get(Property::FontSize) {
        let spec = match values::parse_value(Property::FontSize, raw) {
            Some(s) => s,
            None => continue,
        };
        return match spec {
            SpecValue::Global(kw) => global_value(kw, true, parent_font, INITIAL_FONT_SIZE),
            SpecValue::FontSize(s) => compute_font_size(s, parent_font, root_font),
            _ => continue,
        };
    }
    parent_font
}

fn compute_font_size(spec: FontSizeSpec, parent_font: f32, root_font: f32) -> f32 {
    match spec {
        FontSizeSpec::Abs(a) => match a {
            AbsFontSize::XxSmall => 9.0,
            AbsFontSize::XSmall => 10.0,
            AbsFontSize::Small => 13.0,
            AbsFontSize::Medium => 16.0,
            AbsFontSize::Large => 18.0,
            AbsFontSize::XLarge => 24.0,
            AbsFontSize::XxLarge => 32.0,
        },
        FontSizeSpec::Larger => parent_font * 1.2,
        FontSizeSpec::Smaller => parent_font / 1.2,
        FontSizeSpec::Px(v) => v,
        FontSizeSpec::Em(v) => parent_font * v,
        FontSizeSpec::Rem(v) => root_font * v,
        FontSizeSpec::Percent(p) => parent_font * p / 100.0,
    }
}

/// `font-weight` (inherited), with the CSS Fonts 4 bolder/lighter table.
fn resolve_font_weight(cands: &ExpandedCandidates, parent_weight: u16) -> u16 {
    for raw in cands.get(Property::FontWeight) {
        let spec = match values::parse_value(Property::FontWeight, raw) {
            Some(s) => s,
            None => continue,
        };
        return match spec {
            SpecValue::Global(kw) => global_value(kw, true, parent_weight, 400),
            SpecValue::FontWeight(s) => match s {
                FontWeightSpec::Number(n) => n,
                FontWeightSpec::Normal => 400,
                FontWeightSpec::Bold => 700,
                FontWeightSpec::Bolder => bolder_than(parent_weight),
                FontWeightSpec::Lighter => lighter_than(parent_weight),
            },
            _ => continue,
        };
    }
    parent_weight
}

/// CSS Fonts 4 `bolder` thresholds.
fn bolder_than(w: u16) -> u16 {
    if w < 350 {
        400
    } else if w < 550 {
        700
    } else {
        900
    }
}

/// CSS Fonts 4 `lighter` thresholds.
fn lighter_than(w: u16) -> u16 {
    if w <= 550 {
        100
    } else if w < 750 {
        400
    } else {
        700
    }
}

/// `line-height` with factor-vs-length inheritance; returns the used
/// pixels and the abstract value passed to children.
fn resolve_line_height(
    cands: &ExpandedCandidates,
    parent: Option<&ParentInfo>,
    font_size: f32,
    root_font: f32,
) -> (f32, LineHeightComputed) {
    let parent_lh = parent
        .map(|p| p.line_height)
        .unwrap_or(LineHeightComputed::Number(1.2));
    let inherited = |lh: LineHeightComputed| match lh {
        LineHeightComputed::Number(n) => (n * font_size, LineHeightComputed::Number(n)),
        LineHeightComputed::Px(v) => (v, LineHeightComputed::Px(v)),
    };
    for raw in cands.get(Property::LineHeight) {
        let spec = match values::parse_value(Property::LineHeight, raw) {
            Some(s) => s,
            None => continue,
        };
        let v = match spec {
            SpecValue::Global(GlobalKeyword::Inherit) | SpecValue::Global(GlobalKeyword::Unset) => {
                inherited(parent_lh)
            }
            SpecValue::Global(GlobalKeyword::Initial) => {
                (1.2 * font_size, LineHeightComputed::Number(1.2))
            }
            SpecValue::LineHeight(LineHeightSpec::Normal) => {
                (1.2 * font_size, LineHeightComputed::Number(1.2))
            }
            SpecValue::LineHeight(LineHeightSpec::Number(n)) => {
                (n * font_size, LineHeightComputed::Number(n))
            }
            SpecValue::LineHeight(LineHeightSpec::Px(v)) => (v, LineHeightComputed::Px(v)),
            SpecValue::LineHeight(LineHeightSpec::Em(v)) => {
                let px = v * font_size;
                (px, LineHeightComputed::Px(px))
            }
            SpecValue::LineHeight(LineHeightSpec::Rem(v)) => {
                let px = v * root_font;
                (px, LineHeightComputed::Px(px))
            }
            SpecValue::LineHeight(LineHeightSpec::Percent(p)) => {
                let px = p / 100.0 * font_size;
                (px, LineHeightComputed::Px(px))
            }
            _ => continue,
        };
        return v;
    }
    inherited(parent_lh)
}
