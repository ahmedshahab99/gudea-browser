//! Layout-owned sizing constraints and cross-axis alignment inputs.
//!
//! The engine's [`ComputedStyle`] is a *frozen contract*: `min-width`,
//! `max-width`, `min-height`, `max-height`, `order` and `align-content` are not
//! carried by it (and `calc()` is an explicit non-goal of the CSS/engine
//! crates, so [`SizeValue`] has no `Calc` variant). Rather than change another
//! crate, layout models these as an **additive extension** supplied by the
//! [`StyleSource`](crate::style_source::StyleSource) alongside each computed
//! style and stored on each [`LayoutBox`](crate::model::LayoutBox).
//!
//! Every value uses the engine's [`SizeValue`], so percentages are resolved
//! here at use time against the containing block's definite dimension. A
//! percentage against an indefinite axis (e.g. `min-height: 50%` in an
//! auto-height containing block) computes to `auto` and is ignored, matching
//! the documented percentage-height rule elsewhere in this crate.
//!
//! Grid track lists follow the same pattern for `minmax()`: the engine's
//! `TrackBreadth` (owned by `gudea-css`, re-exported by `gudea-engine`) now
//! carries a `MinMax { min: TrackBound, max: TrackBound }` variant parsed
//! from authored CSS, and layout mirrors it here
//! ([`LayoutTrackBreadth`]) via the `From<TrackBreadth>` conversion below
//! (each `TrackBound` maps to the matching plain `TrackBreadth`, which is
//! layout's bound representation). Authored `minmax()` therefore reaches
//! sizing through the computed style; a grid container's
//! [`LayoutExtras::grid_template_columns`] /
//! [`LayoutExtras::grid_template_rows`] override, when `Some`, still
//! replaces the computed-style list during grid sizing for programmatically
//! built lists.
//!
//! # `box-sizing` interaction
//!
//! Per CSS Sizing 3, min/max sizes are subject to `box-sizing`:
//! * `content-box` — the constraint applies to the **content box**: the
//!   border+padding sum is *added on top* of the minimum and is not part of
//!   the maximum.
//! * `border-box` — the constraint applies to the **border box**: the
//!   border+padding sum is *subtracted* from the specified size to obtain the
//!   content-box constraint (floored at zero).
//!
//! Margins are never part of a min/max constraint. When `max` is smaller than
//! `min`, `min` wins (CSS clamps to `max` first, then to `min`).

use gudea_engine::style::{BoxSizing, ComputedStyle, SizeValue};
use gudea_engine::{TrackBreadth, TrackList};

/// The four CSS min/max size constraints of one box.
///
/// `Auto` means "no constraint" and is the initial value for all four. This
/// type is [`Copy`] and is supplied by a style source per element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutConstraints {
    pub min_width: SizeValue,
    pub max_width: SizeValue,
    pub min_height: SizeValue,
    pub max_height: SizeValue,
}

impl Default for LayoutConstraints {
    fn default() -> Self {
        LayoutConstraints {
            min_width: SizeValue::Auto,
            max_width: SizeValue::Auto,
            min_height: SizeValue::Auto,
            max_height: SizeValue::Auto,
        }
    }
}

impl LayoutConstraints {
    /// `true` when none of the four constraints is set (the common case).
    pub fn is_empty(self) -> bool {
        self == LayoutConstraints::default()
    }
}

/// Cross-axis alignment of wrapped flex lines (CSS `align-content`).
///
/// The values mirror the supported subset of content distribution: no
/// `space-evenly` here (that value is only modeled for main-axis
/// `justify-content`) and no `baseline`. `Stretch` is the CSS initial value;
/// [`LayoutExtras::default`] deliberately selects `FlexStart` instead so that
/// callers that never supplied `align-content` keep their legacy packing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignContent {
    #[default]
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
}

/// Main-axis distribution including the layout-only `SpaceEvenly` value.
///
/// The engine's frozen [`gudea_engine::style::JustifyContent`] enum deliberately
/// omits `space-evenly`; this type extends it purely inside layout. Every
/// engine variant converts losslessly via [`From`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutJustifyContent {
    #[default]
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl From<gudea_engine::style::JustifyContent> for LayoutJustifyContent {
    fn from(value: gudea_engine::style::JustifyContent) -> Self {
        use gudea_engine::style::JustifyContent as J;
        match value {
            J::FlexStart => LayoutJustifyContent::FlexStart,
            J::Center => LayoutJustifyContent::Center,
            J::FlexEnd => LayoutJustifyContent::FlexEnd,
            J::SpaceBetween => LayoutJustifyContent::SpaceBetween,
            J::SpaceAround => LayoutJustifyContent::SpaceAround,
            J::SpaceEvenly => LayoutJustifyContent::SpaceEvenly,
        }
    }
}

/// Maximum number of tracks per axis in a [`LayoutTrackList`].
///
/// Mirrors the engine track list's capacity of 16 (that constant is not
/// re-exported by `gudea-engine`), so an override list and a computed-style
/// list are interchangeable in length.
pub const MAX_LAYOUT_TRACKS: usize = 16;

/// One grid track breadth in the layout-owned track model.
///
/// This mirrors the engine's [`TrackBreadth`], including its `MinMax`
/// variant. `minmax()` *sizing* semantics (fixed max, flexible max, bound
/// resolution and documented simplifications) live in the `grid` module's
/// sizing passes; this type is only the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutTrackBreadth {
    /// An absolute `px` length (non-negative when produced by a parser).
    Px(f32),
    /// A percentage of the grid container's content-box size in that axis.
    Percent(f32),
    /// A flexible fraction of the leftover definite space (strictly positive
    /// when produced by a parser).
    Fr(f32),
    /// Content-sized track (implicit tracks synthesized by layout).
    Auto,
    /// `minmax(min, max)`. Both bounds use the existing engine
    /// representation (`TrackBreadth`), so a bound produced by conversion
    /// from authored CSS is `Px`/`Percent`/`Fr`/`Auto` (the engine's
    /// `TrackBound` maps to the matching plain variant). Nested `minmax()`
    /// is not produced by the parser or the conversion, though the type
    /// allows a caller to construct it by hand; the sizing passes tolerate
    /// such a bound as a non-fixed/content bound.
    MinMax {
        /// The minimum breadth constraint.
        min: TrackBreadth,
        /// The maximum breadth constraint.
        max: TrackBreadth,
    },
}

impl LayoutTrackBreadth {
    /// Convenience constructor for [`LayoutTrackBreadth::MinMax`].
    pub const fn minmax(min: TrackBreadth, max: TrackBreadth) -> Self {
        LayoutTrackBreadth::MinMax { min, max }
    }
}

impl From<TrackBreadth> for LayoutTrackBreadth {
    fn from(value: TrackBreadth) -> Self {
        match value {
            TrackBreadth::Px(v) => LayoutTrackBreadth::Px(v),
            TrackBreadth::Percent(v) => LayoutTrackBreadth::Percent(v),
            TrackBreadth::Fr(v) => LayoutTrackBreadth::Fr(v),
            TrackBreadth::Auto => LayoutTrackBreadth::Auto,
            // Each engine `TrackBound` maps to its matching plain breadth,
            // which is layout's bound representation for `MinMax`.
            TrackBreadth::MinMax { min, max } => LayoutTrackBreadth::MinMax {
                min: TrackBreadth::from(min),
                max: TrackBreadth::from(max),
            },
        }
    }
}

/// A fixed-capacity, [`Copy`] list of [`LayoutTrackBreadth`] (the layout
/// counterpart of the engine's `TrackList`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutTrackList {
    items: [LayoutTrackBreadth; MAX_LAYOUT_TRACKS],
    len: usize,
}

impl LayoutTrackList {
    /// The empty track list.
    pub const fn empty() -> Self {
        LayoutTrackList {
            items: [LayoutTrackBreadth::Auto; MAX_LAYOUT_TRACKS],
            len: 0,
        }
    }

    /// Builds a list from a slice. Returns `None` when
    /// `s.len() > MAX_LAYOUT_TRACKS`.
    pub fn from_slice(s: &[LayoutTrackBreadth]) -> Option<Self> {
        if s.len() > MAX_LAYOUT_TRACKS {
            return None;
        }
        let mut out = Self::empty();
        out.items[..s.len()].copy_from_slice(s);
        out.len = s.len();
        Some(out)
    }

    /// Number of tracks in the list.
    pub fn len(&self) -> usize {
        self.len
    }

    /// `true` when the list is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The breadths in declaration order.
    pub fn as_slice(&self) -> &[LayoutTrackBreadth] {
        &self.items[..self.len]
    }

    /// Breadth at index `i`, if present.
    pub fn get(&self, i: usize) -> Option<LayoutTrackBreadth> {
        if i < self.len {
            Some(self.items[i])
        } else {
            None
        }
    }
}

impl Default for LayoutTrackList {
    fn default() -> Self {
        Self::empty()
    }
}

impl From<TrackList> for LayoutTrackList {
    /// Converts a computed-style track list. Always succeeds: the engine list
    /// is itself capped at the same capacity. Engine `MinMax` breadths
    /// convert through `LayoutTrackBreadth::from` (bounds via
    /// `TrackBreadth::from(TrackBound)`).
    fn from(list: TrackList) -> Self {
        let mut out = Self::empty();
        for &b in list.as_slice() {
            out.items[out.len] = LayoutTrackBreadth::from(b);
            out.len += 1;
        }
        out
    }
}

/// All layout-only style inputs attached to a box.
///
/// This is the additive extension carried by `StyleSource` and stored on
/// `LayoutBox`; it never mutates the engine's frozen computed style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutExtras {
    /// `min-width`/`max-width`/`min-height`/`max-height`.
    pub constraints: LayoutConstraints,
    /// Flex (item) `order`: items are laid out in ascending order; ties keep
    /// DOM order (stable sort). Initial value `0`.
    pub order: i32,
    /// Flex container `align-content` for wrapped lines. Initial `stretch`.
    pub align_content: AlignContent,
    /// When set, overrides the container's `justify-content`, allowing the
    /// layout-only `space-evenly` value. `None` falls back to the engine enum.
    pub justify_content: Option<LayoutJustifyContent>,
    /// Layout-owned `grid-template-columns` override for programmatically
    /// built track lists (authored `minmax()` normally arrives via the
    /// computed style). When `Some`, it replaces the computed-style column
    /// list during grid sizing; an empty list behaves like CSS `none` (no
    /// declared tracks). `None` falls back to the computed style. Only read
    /// on grid containers.
    pub grid_template_columns: Option<LayoutTrackList>,
    /// Row-axis counterpart of [`LayoutExtras::grid_template_columns`].
    pub grid_template_rows: Option<LayoutTrackList>,
}

impl Default for LayoutExtras {
    fn default() -> Self {
        LayoutExtras {
            constraints: LayoutConstraints::default(),
            order: 0,
            // Legacy cross-axis packing: lines start at the cross origin.
            // CSS's initial `stretch` is available but must be requested
            // explicitly, so callers that never supplied `align-content`
            // keep their existing geometry.
            align_content: AlignContent::FlexStart,
            justify_content: None,
            grid_template_columns: None,
            grid_template_rows: None,
        }
    }
}

/// Resolves a single min/max constraint to a **content-box** size.
///
/// `basis` is the containing-block dimension for percentages; `None` means an
/// indefinite axis, in which case a percentage constraint computes to `auto`
/// and is ignored. `border_pad` is this axis' border + padding sum and
/// `sizing` selects whether the constraint is on the content or border box.
fn resolve_bound(
    v: SizeValue,
    basis: Option<f32>,
    border_pad: f32,
    sizing: BoxSizing,
) -> Option<f32> {
    let raw = match v {
        SizeValue::Auto => return None,
        SizeValue::Px(px) => px,
        SizeValue::Percent(p) => {
            let b = basis?;
            p * b / 100.0
        }
    };
    Some(match sizing {
        BoxSizing::ContentBox => raw.max(0.0),
        BoxSizing::BorderBox => (raw - border_pad).max(0.0),
    })
}

/// Clamps a computed **content-box** size to the min/max constraints.
///
/// Applies `max` first, then `min`, so `min` wins when the two conflict.
/// Percentages resolve against `basis` (`Some` only for a definite axis).
pub(crate) fn clamp_content_size(
    value: f32,
    min: SizeValue,
    max: SizeValue,
    basis: Option<f32>,
    border_pad: f32,
    sizing: BoxSizing,
) -> f32 {
    let mut out = value;
    if let Some(mx) = resolve_bound(max, basis, border_pad, sizing) {
        out = out.min(mx);
    }
    if let Some(mn) = resolve_bound(min, basis, border_pad, sizing) {
        out = out.max(mn);
    }
    out
}

/// Convenience: clamps an axis using a style and its constraints.
pub(crate) fn clamp_axis(
    style: &ComputedStyle,
    constraints: LayoutConstraints,
    value: f32,
    basis: Option<f32>,
    border_pad: f32,
    horizontal: bool,
) -> f32 {
    let (min, max) = if horizontal {
        (constraints.min_width, constraints.max_width)
    } else {
        (constraints.min_height, constraints.max_height)
    };
    clamp_content_size(value, min, max, basis, border_pad, style.box_sizing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_no_constraints_is_identity() {
        let c = LayoutConstraints::default();
        assert!(c.is_empty());
        assert_eq!(
            clamp_content_size(
                37.0,
                c.min_width,
                c.max_width,
                Some(200.0),
                0.0,
                BoxSizing::ContentBox
            ),
            37.0
        );
    }

    #[test]
    fn clamp_min_wins_over_max() {
        let c = LayoutConstraints {
            min_width: SizeValue::Px(50.0),
            max_width: SizeValue::Px(20.0),
            ..LayoutConstraints::default()
        };
        assert_eq!(
            clamp_content_size(
                30.0,
                c.min_width,
                c.max_width,
                Some(200.0),
                0.0,
                BoxSizing::ContentBox
            ),
            50.0
        );
    }

    #[test]
    fn clamp_border_box_subtracts_padding() {
        let c = LayoutConstraints {
            min_width: SizeValue::Px(100.0),
            ..LayoutConstraints::default()
        };
        // 12px of border+padding; border-box min 100 => content min 88.
        assert_eq!(
            clamp_content_size(
                30.0,
                c.min_width,
                c.max_width,
                Some(200.0),
                12.0,
                BoxSizing::BorderBox
            ),
            88.0
        );
        // content-box min 100 leaves padding outside: content min 100.
        assert_eq!(
            clamp_content_size(
                30.0,
                c.min_width,
                c.max_width,
                Some(200.0),
                12.0,
                BoxSizing::ContentBox
            ),
            100.0
        );
    }

    #[test]
    fn clamp_percentage_against_indefinite_axis_is_ignored() {
        let c = LayoutConstraints {
            min_height: SizeValue::Percent(50.0),
            ..LayoutConstraints::default()
        };
        assert_eq!(
            clamp_content_size(
                30.0,
                c.min_height,
                c.max_height,
                None,
                0.0,
                BoxSizing::ContentBox
            ),
            30.0
        );
    }

    #[test]
    fn justify_conversion_is_lossless() {
        use gudea_engine::style::JustifyContent as J;
        assert_eq!(
            LayoutJustifyContent::from(J::FlexStart),
            LayoutJustifyContent::FlexStart
        );
        assert_eq!(
            LayoutJustifyContent::from(J::Center),
            LayoutJustifyContent::Center
        );
        assert_eq!(
            LayoutJustifyContent::from(J::FlexEnd),
            LayoutJustifyContent::FlexEnd
        );
        assert_eq!(
            LayoutJustifyContent::from(J::SpaceBetween),
            LayoutJustifyContent::SpaceBetween
        );
        assert_eq!(
            LayoutJustifyContent::from(J::SpaceAround),
            LayoutJustifyContent::SpaceAround
        );
    }

    #[test]
    fn layout_track_list_capacity_and_engine_conversion() {
        let engine = TrackList::from_slice(&[
            TrackBreadth::Px(10.0),
            TrackBreadth::Percent(25.0),
            TrackBreadth::Fr(2.0),
            TrackBreadth::Auto,
        ])
        .expect("engine list within capacity");
        let layout = LayoutTrackList::from(engine);
        assert_eq!(layout.len(), 4);
        assert_eq!(
            layout.as_slice(),
            &[
                LayoutTrackBreadth::Px(10.0),
                LayoutTrackBreadth::Percent(25.0),
                LayoutTrackBreadth::Fr(2.0),
                LayoutTrackBreadth::Auto,
            ]
        );
        assert_eq!(layout.get(4), None);
        let mm = LayoutTrackBreadth::minmax(TrackBreadth::Px(10.0), TrackBreadth::Fr(1.0));
        assert_eq!(
            mm,
            LayoutTrackBreadth::MinMax {
                min: TrackBreadth::Px(10.0),
                max: TrackBreadth::Fr(1.0),
            }
        );
        // An engine `MinMax` (as parsed from authored CSS) converts with its
        // `TrackBound`s mapped to the matching plain layout bounds.
        use gudea_engine::TrackBound;
        let engine_mm = TrackList::from_slice(&[
            TrackBreadth::MinMax {
                min: TrackBound::Px(100.0),
                max: TrackBound::Fr(1.0),
            },
            TrackBreadth::Px(200.0),
        ])
        .expect("engine minmax list within capacity");
        let layout_mm = LayoutTrackList::from(engine_mm);
        assert_eq!(
            layout_mm.as_slice(),
            &[
                LayoutTrackBreadth::MinMax {
                    min: TrackBreadth::Px(100.0),
                    max: TrackBreadth::Fr(1.0),
                },
                LayoutTrackBreadth::Px(200.0),
            ]
        );
        assert_eq!(
            LayoutTrackBreadth::from(TrackBreadth::MinMax {
                min: TrackBound::Percent(10.0),
                max: TrackBound::Auto,
            }),
            LayoutTrackBreadth::MinMax {
                min: TrackBreadth::Percent(10.0),
                max: TrackBreadth::Auto,
            }
        );
        assert_eq!(LayoutTrackList::default(), LayoutTrackList::empty());
        assert!(LayoutTrackList::empty().is_empty());
        let full = [LayoutTrackBreadth::Fr(1.0); MAX_LAYOUT_TRACKS];
        assert!(LayoutTrackList::from_slice(&full).is_some());
        let over = [LayoutTrackBreadth::Fr(1.0); MAX_LAYOUT_TRACKS + 1];
        assert_eq!(LayoutTrackList::from_slice(&over), None);
    }

    #[test]
    fn layout_extras_default_has_no_track_override() {
        let e = LayoutExtras::default();
        assert_eq!(e.grid_template_columns, None);
        assert_eq!(e.grid_template_rows, None);
    }
}
