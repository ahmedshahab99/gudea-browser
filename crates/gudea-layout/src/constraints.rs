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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignContent {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
}

impl Default for AlignContent {
    fn default() -> Self {
        AlignContent::Stretch
    }
}

/// Main-axis distribution including the layout-only `SpaceEvenly` value.
///
/// The engine's frozen [`gudea_engine::style::JustifyContent`] enum deliberately
/// omits `space-evenly`; this type extends it purely inside layout. Every
/// engine variant converts losslessly via [`From`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutJustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl Default for LayoutJustifyContent {
    fn default() -> Self {
        LayoutJustifyContent::FlexStart
    }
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
        }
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
        SizeValue::Percent(p) => match basis {
            Some(b) => p * b / 100.0,
            None => return None,
        },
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
}
