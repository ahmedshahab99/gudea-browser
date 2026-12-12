//! Deterministic interpolation of computed styles, plus an injected-time
//! clock and a transition driver.
//!
//! # Scope
//!
//! This module turns the transition/animation **data model** in
//! [`crate::animation`] into real interpolated values:
//!
//! * [`AnimationClock`] is a caller-injected timestamp (milliseconds). It
//!   never reads the wall clock, the OS, or any ambient time source.
//! * [`interpolate`] blends two [`ComputedStyle`]s at a normalized progress
//!   value (`0..=1`) for the animatable property set, and leaves discrete
//!   properties unblended.
//! * [`interpolate_timed`] combines the existing cubic-bezier timing math
//!   ([`crate::animation::TransitionSpec::progress_at`] /
//!   [`crate::animation::TimingFunction::ease`]) with [`interpolate`].
//! * [`TransitionDriver`] remembers a pair of target styles and samples the
//!   interpolated style at caller-supplied times.
//!
//! # What is animatable
//!
//! Colors (per-channel sRGB lerp), lengths/sizes (`px`/`em`/`rem` are already
//! resolved to `Px`, `Percent` stays `Percent`), `opacity`, transform-like
//! continuous numeric fields (`font-size`, `font-weight`, `line-height`,
//! `flex-grow`, `flex-shrink`, `border-spacing` components), border widths,
//! margins, padding, per-side insets, `flex-basis`, and flex/grid gaps.
//!
//! # What is deliberately discrete
//!
//! `display`, `box-sizing`, `position`, `float`, `clear`, `border-collapse`,
//! `table-layout`, `vertical-align`, `overflow`, `text-align`,
//! `white-space`, grid track/line lists, and the transition/animation lists
//! themselves are **not** interpolated. They take the target value at every
//! progress. Mixed-unit sizes (`Px` ↔ `Percent`) and `auto` ↔ length are also
//! discrete: the frozen contract has no `calc()` representation, so blending
//! them would be fabricated rather than computed.
//!
//! # Non-goals
//!
//! No `requestAnimationFrame` integration, no compositor, no frame rendering,
//! and no keyframes beyond the single from/to pair supplied by the caller.
//! CSS `@keyframes` names in [`crate::AnimationSpec`] remain data only.

use crate::animation::{TransitionSpec, MAX_TRANSITIONS};
use crate::style::{
    BorderColors, BorderSpacing, Color, ComputedStyle, EdgeF32, EdgeSizes, SizeValue,
};

/// Clamp a progress value into `0..=1`, mapping `NaN` deterministically to 0.
fn clamp01(t: f32) -> f32 {
    if t.is_nan() {
        0.0
    } else {
        t.clamp(0.0, 1.0)
    }
}

/// Linear interpolation of two finite scalars. Non-finite endpoints fall back
/// to a deterministic discrete choice so results stay well-defined.
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    let t = clamp01(t);
    if !a.is_finite() || !b.is_finite() {
        return if t < 0.5 { a } else { b };
    }
    a + (b - a) * t
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = clamp01(t);
    (a as f32 + (b as f32 - a as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Per-channel sRGB color interpolation (including alpha). Channels are
/// rounded to the nearest `u8`; endpoints are exact.
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = clamp01(t);
    Color {
        r: lerp_u8(a.r, b.r, t),
        g: lerp_u8(a.g, b.g, t),
        b: lerp_u8(a.b, b.b, t),
        a: lerp_u8(a.a, b.a, t),
    }
}

/// Interpolate a length-ish value. Same-unit numeric values blend; mixed
/// units and `auto` switch discretely (there is no `calc()` in the contract).
pub fn lerp_size(a: SizeValue, b: SizeValue, t: f32) -> SizeValue {
    let t = clamp01(t);
    match (a, b) {
        (SizeValue::Auto, SizeValue::Auto) => SizeValue::Auto,
        (SizeValue::Px(x), SizeValue::Px(y)) => SizeValue::Px(lerp_f32(x, y, t)),
        (SizeValue::Percent(x), SizeValue::Percent(y)) => SizeValue::Percent(lerp_f32(x, y, t)),
        _ => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

fn lerp_edge_f32(a: EdgeF32, b: EdgeF32, t: f32) -> EdgeF32 {
    EdgeF32 {
        top: lerp_f32(a.top, b.top, t),
        right: lerp_f32(a.right, b.right, t),
        bottom: lerp_f32(a.bottom, b.bottom, t),
        left: lerp_f32(a.left, b.left, t),
    }
}

fn lerp_edge_sizes(a: EdgeSizes, b: EdgeSizes, t: f32) -> EdgeSizes {
    EdgeSizes {
        top: lerp_size(a.top, b.top, t),
        right: lerp_size(a.right, b.right, t),
        bottom: lerp_size(a.bottom, b.bottom, t),
        left: lerp_size(a.left, b.left, t),
    }
}

fn lerp_border_colors(a: BorderColors, b: BorderColors, t: f32) -> BorderColors {
    BorderColors {
        top: lerp_color(a.top, b.top, t),
        right: lerp_color(a.right, b.right, t),
        bottom: lerp_color(a.bottom, b.bottom, t),
        left: lerp_color(a.left, b.left, t),
    }
}

fn lerp_border_spacing(a: BorderSpacing, b: BorderSpacing, t: f32) -> BorderSpacing {
    BorderSpacing {
        horizontal: lerp_f32(a.horizontal, b.horizontal, t),
        vertical: lerp_f32(a.vertical, b.vertical, t),
    }
}

/// Blend every animatable field into `out`. Discrete fields are not touched:
/// callers seed `out` with the style whose discrete values they want to keep.
fn lerp_animatable(out: &mut ComputedStyle, from: &ComputedStyle, to: &ComputedStyle, t: f32) {
    out.width = lerp_size(from.width, to.width, t);
    out.height = lerp_size(from.height, to.height, t);
    out.margin = lerp_edge_sizes(from.margin, to.margin, t);
    out.padding = lerp_edge_f32(from.padding, to.padding, t);
    out.border_width = lerp_edge_f32(from.border_width, to.border_width, t);
    out.color = lerp_color(from.color, to.color, t);
    out.background_color = lerp_color(from.background_color, to.background_color, t);
    out.border_color = lerp_border_colors(from.border_color, to.border_color, t);
    out.opacity = lerp_f32(from.opacity, to.opacity, t);
    out.top = lerp_size(from.top, to.top, t);
    out.right = lerp_size(from.right, to.right, t);
    out.bottom = lerp_size(from.bottom, to.bottom, t);
    out.left = lerp_size(from.left, to.left, t);
    out.font_size = lerp_f32(from.font_size, to.font_size, t);
    out.font_weight =
        (lerp_f32(from.font_weight as f32, to.font_weight as f32, t).round() as u16).max(1);
    out.line_height = lerp_f32(from.line_height, to.line_height, t);
    out.flex_grow = lerp_f32(from.flex_grow, to.flex_grow, t);
    out.flex_shrink = lerp_f32(from.flex_shrink, to.flex_shrink, t);
    out.flex_basis = lerp_size(from.flex_basis, to.flex_basis, t);
    out.row_gap = lerp_size(from.row_gap, to.row_gap, t);
    out.column_gap = lerp_size(from.column_gap, to.column_gap, t);
    out.border_spacing = lerp_border_spacing(from.border_spacing, to.border_spacing, t);
}

/// Interpolate two computed styles at a normalized progress `0..=1`.
///
/// Animatable properties blend from `from` to `to`; discrete properties take
/// the **target** (`to`) value at every progress (they switch, never blend).
/// `progress` is clamped and `NaN` maps to 0, so `interpolate(a, b, 0.0)`
/// equals `a` for all animatable properties and `interpolate(a, b, 1.0)`
/// equals `b` for every property.
pub fn interpolate(from: &ComputedStyle, to: &ComputedStyle, progress: f32) -> ComputedStyle {
    let t = clamp01(progress);
    let mut out = *to;
    lerp_animatable(&mut out, from, to, t);
    out
}

/// Apply a transition spec's deterministic easing, then interpolate.
///
/// This is the direct bridge from [`crate::animation`]'s existing cubic-bezier
/// timing math to real interpolated values: the spec's delay, duration and
/// timing function are honored by
/// [`crate::animation::TransitionSpec::progress_at`].
pub fn interpolate_timed(
    from: &ComputedStyle,
    to: &ComputedStyle,
    spec: TransitionSpec,
    elapsed_s: f32,
) -> ComputedStyle {
    interpolate(from, to, spec.progress_at(elapsed_s))
}

/// `true` when `name` identifies a property this module can interpolate.
/// Unknown names (including `display`, grid track lists, and transform
/// keywords whose data the frozen contract does not carry) are discrete.
pub fn is_animatable_property(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() || n == "all" {
        return true;
    }
    const NAMES: &[&str] = &[
        "opacity",
        "color",
        "background-color",
        "border-color",
        "border-top-color",
        "border-right-color",
        "border-bottom-color",
        "border-left-color",
        "border-width",
        "border-top-width",
        "border-right-width",
        "border-bottom-width",
        "border-left-width",
        "padding",
        "padding-top",
        "padding-right",
        "padding-bottom",
        "padding-left",
        "margin",
        "margin-top",
        "margin-right",
        "margin-bottom",
        "margin-left",
        "width",
        "height",
        "top",
        "right",
        "bottom",
        "left",
        "inset",
        "font-size",
        "font-weight",
        "line-height",
        "flex-grow",
        "flex-shrink",
        "flex-basis",
        "row-gap",
        "column-gap",
        "gap",
        "border-spacing",
    ];
    NAMES.contains(&n.as_str())
}

/// Blend one named property into `out`. Returns `true` when `name` matched an
/// animatable property (or `all`); discrete/unknown names leave `out` as-is.
fn apply_property(
    out: &mut ComputedStyle,
    from: &ComputedStyle,
    to: &ComputedStyle,
    name: &str,
    t: f32,
) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let t = clamp01(t);
    if n.is_empty() || n == "all" {
        lerp_animatable(out, from, to, t);
        return true;
    }
    macro_rules! lerp {
        ($field:ident, $f:ident) => {
            out.$field = $f(from.$field, to.$field, t)
        };
    }
    match n.as_str() {
        "opacity" => out.opacity = lerp_f32(from.opacity, to.opacity, t),
        "color" => out.color = lerp_color(from.color, to.color, t),
        "background-color" => {
            out.background_color = lerp_color(from.background_color, to.background_color, t)
        }
        "border-color" => {
            out.border_color = lerp_border_colors(from.border_color, to.border_color, t)
        }
        "border-top-color" => {
            out.border_color.top = lerp_color(from.border_color.top, to.border_color.top, t)
        }
        "border-right-color" => {
            out.border_color.right = lerp_color(from.border_color.right, to.border_color.right, t)
        }
        "border-bottom-color" => {
            out.border_color.bottom =
                lerp_color(from.border_color.bottom, to.border_color.bottom, t)
        }
        "border-left-color" => {
            out.border_color.left = lerp_color(from.border_color.left, to.border_color.left, t)
        }
        "border-width" => out.border_width = lerp_edge_f32(from.border_width, to.border_width, t),
        "border-top-width" => {
            out.border_width.top = lerp_f32(from.border_width.top, to.border_width.top, t)
        }
        "border-right-width" => {
            out.border_width.right = lerp_f32(from.border_width.right, to.border_width.right, t)
        }
        "border-bottom-width" => {
            out.border_width.bottom = lerp_f32(from.border_width.bottom, to.border_width.bottom, t)
        }
        "border-left-width" => {
            out.border_width.left = lerp_f32(from.border_width.left, to.border_width.left, t)
        }
        "padding" => out.padding = lerp_edge_f32(from.padding, to.padding, t),
        "padding-top" => out.padding.top = lerp_f32(from.padding.top, to.padding.top, t),
        "padding-right" => out.padding.right = lerp_f32(from.padding.right, to.padding.right, t),
        "padding-bottom" => {
            out.padding.bottom = lerp_f32(from.padding.bottom, to.padding.bottom, t)
        }
        "padding-left" => out.padding.left = lerp_f32(from.padding.left, to.padding.left, t),
        "margin" => out.margin = lerp_edge_sizes(from.margin, to.margin, t),
        "margin-top" => out.margin.top = lerp_size(from.margin.top, to.margin.top, t),
        "margin-right" => out.margin.right = lerp_size(from.margin.right, to.margin.right, t),
        "margin-bottom" => out.margin.bottom = lerp_size(from.margin.bottom, to.margin.bottom, t),
        "margin-left" => out.margin.left = lerp_size(from.margin.left, to.margin.left, t),
        "width" => lerp!(width, lerp_size),
        "height" => lerp!(height, lerp_size),
        "top" => lerp!(top, lerp_size),
        "right" => lerp!(right, lerp_size),
        "bottom" => lerp!(bottom, lerp_size),
        "left" => lerp!(left, lerp_size),
        "inset" => {
            out.top = lerp_size(from.top, to.top, t);
            out.right = lerp_size(from.right, to.right, t);
            out.bottom = lerp_size(from.bottom, to.bottom, t);
            out.left = lerp_size(from.left, to.left, t);
        }
        "font-size" => out.font_size = lerp_f32(from.font_size, to.font_size, t),
        "font-weight" => {
            out.font_weight =
                (lerp_f32(from.font_weight as f32, to.font_weight as f32, t).round() as u16).max(1)
        }
        "line-height" => out.line_height = lerp_f32(from.line_height, to.line_height, t),
        "flex-grow" => out.flex_grow = lerp_f32(from.flex_grow, to.flex_grow, t),
        "flex-shrink" => out.flex_shrink = lerp_f32(from.flex_shrink, to.flex_shrink, t),
        "flex-basis" => lerp!(flex_basis, lerp_size),
        "row-gap" => lerp!(row_gap, lerp_size),
        "column-gap" => lerp!(column_gap, lerp_size),
        "gap" => {
            out.row_gap = lerp_size(from.row_gap, to.row_gap, t);
            out.column_gap = lerp_size(from.column_gap, to.column_gap, t);
        }
        "border-spacing" => {
            out.border_spacing = lerp_border_spacing(from.border_spacing, to.border_spacing, t)
        }
        _ => return false,
    }
    true
}

/// A caller-injected point in time. There is deliberately no `now()` method:
/// all time enters through [`AnimationClock::new`] / [`AnimationClock::set`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationClock {
    now_ms: f64,
}

impl AnimationClock {
    /// Creates a clock at an injected timestamp in milliseconds.
    pub const fn new(now_ms: f64) -> Self {
        AnimationClock { now_ms }
    }

    /// Convenience constructor from seconds.
    pub const fn from_seconds(seconds: f64) -> Self {
        AnimationClock {
            now_ms: seconds * 1000.0,
        }
    }

    /// The injected timestamp in milliseconds.
    pub const fn now_ms(&self) -> f64 {
        self.now_ms
    }

    /// Elapsed **seconds** from an earlier (injected) timestamp. Negative or
    /// `NaN` differences map deterministically to `0`.
    pub fn elapsed_since(&self, earlier_ms: f64) -> f32 {
        let delta = self.now_ms - earlier_ms;
        if !delta.is_finite() || delta <= 0.0 {
            0.0
        } else {
            (delta / 1000.0) as f32
        }
    }

    /// A new clock shifted forward by `delta_ms` (no side effects).
    pub const fn advanced(&self, delta_ms: f64) -> Self {
        AnimationClock {
            now_ms: self.now_ms + delta_ms,
        }
    }

    /// Replace the injected timestamp. This still never reads ambient time.
    pub fn set(&mut self, now_ms: f64) {
        self.now_ms = now_ms;
    }
}

impl Default for AnimationClock {
    fn default() -> Self {
        AnimationClock::new(0.0)
    }
}

/// Samples interpolated styles between two target styles over caller-supplied
/// time. Deterministic: identical `set_targets`/`sample` inputs always yield
/// identical styles. The number of active transitions is bounded by
/// [`MAX_TRANSITIONS`].
#[derive(Debug, Clone, Default)]
pub struct TransitionDriver {
    old: ComputedStyle,
    new: ComputedStyle,
    active: crate::animation::Fixed<TransitionSpec, MAX_TRANSITIONS>,
    /// Start timestamp captured on the first `sample` after `set_targets`.
    start_ms: Option<f64>,
}

impl TransitionDriver {
    /// An idle driver with no targets.
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs a from/to pair. Transition layers are taken from `new`
    /// (CSS uses the *after-change* style's transition properties). The
    /// start time is unset and is captured by the first [`Self::sample`].
    /// At most [`MAX_TRANSITIONS`] layers are retained.
    pub fn set_targets(&mut self, old: ComputedStyle, new: ComputedStyle) {
        let layers = new.transitions; // Copy, taken before `new` is moved
        self.old = old;
        self.new = new;
        self.active = crate::animation::Fixed::default();
        self.start_ms = None;
        for spec in layers.as_slice() {
            if !self.active.push(*spec) {
                break;
            }
        }
    }

    /// Number of retained transition layers (always `<= MAX_TRANSITIONS`).
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// `true` when the driver has at least one transition layer.
    pub fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    /// The start timestamp, if sampling has begun.
    pub fn start_ms(&self) -> Option<f64> {
        self.start_ms
    }

    /// Clears all transition layers and the recorded start time without
    /// changing the installed from/to styles.
    pub fn reset(&mut self) {
        self.active = crate::animation::Fixed::default();
        self.start_ms = None;
    }

    /// Returns the interpolated style at `now_ms` (caller-supplied). The
    /// first call after [`Self::set_targets`] establishes the start time, so
    /// it reports the from-style (subject to each spec's delay).
    pub fn sample(&mut self, now_ms: f64) -> ComputedStyle {
        if self.active.is_empty() {
            return self.new;
        }
        let start = *self.start_ms.get_or_insert(now_ms);
        let clock = AnimationClock::new(now_ms);
        let elapsed = clock.elapsed_since(start);
        let mut out = self.new;
        for spec in self.active.as_slice() {
            let progress = spec.progress_at(elapsed);
            let name: &str = if spec.property.is_all() {
                "all"
            } else {
                spec.property.as_str()
            };
            apply_property(&mut out, &self.old, &self.new, name, progress);
        }
        out
    }

    /// Convenience wrapper that samples from an [`AnimationClock`].
    pub fn sample_clock(&mut self, clock: &AnimationClock) -> ComputedStyle {
        self.sample(clock.now_ms())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{CssName, TimingFunction, TransitionList, MAX_TRANSITIONS as MAX};
    use crate::style::{DisplayMode, PositionMode};

    fn white() -> Color {
        Color {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        }
    }
    fn red() -> Color {
        Color {
            r: 200,
            g: 0,
            b: 0,
            a: 100,
        }
    }

    fn property_style(name: &str, duration: f32, timing: TimingFunction) -> ComputedStyle {
        let mut s = ComputedStyle::default();
        let spec =
            TransitionSpec::with_property(CssName::from_str(name).unwrap(), duration, timing, 0.0);
        s.transitions = TransitionList::from_slice(&[spec]).unwrap();
        s
    }

    // --- clamp / easing ----------------------------------------------------

    #[test]
    fn clamp01_handles_nan_and_bounds() {
        assert_eq!(clamp01(f32::NAN), 0.0);
        assert_eq!(clamp01(-3.0), 0.0);
        assert_eq!(clamp01(0.25), 0.25);
        assert_eq!(clamp01(9.0), 1.0);
    }

    #[test]
    fn easing_endpoints_exact_for_all_curves() {
        for tf in [
            TimingFunction::Linear,
            TimingFunction::Ease,
            TimingFunction::EaseIn,
            TimingFunction::EaseOut,
            TimingFunction::EaseInOut,
        ] {
            assert_eq!(tf.ease(0.0), 0.0);
            assert_eq!(tf.ease(1.0), 1.0);
        }
    }

    #[test]
    fn easing_direction_and_midpoint() {
        assert!(TimingFunction::EaseIn.ease(0.5) < 0.5);
        assert!(TimingFunction::EaseOut.ease(0.5) > 0.5);
        assert!((TimingFunction::EaseInOut.ease(0.5) - 0.5).abs() < 1e-3);
    }

    // --- color / size interpolation ---------------------------------------

    #[test]
    fn color_lerp_channels_and_endpoints() {
        assert_eq!(lerp_color(red(), white(), 0.0), red());
        assert_eq!(lerp_color(red(), white(), 1.0), white());
        assert_eq!(
            lerp_color(red(), white(), 0.5),
            Color {
                r: 228,
                g: 128,
                b: 128,
                a: 178,
            }
        );
    }

    #[test]
    fn color_lerp_is_clamped() {
        assert_eq!(lerp_color(red(), white(), -1.0), red());
        assert_eq!(lerp_color(red(), white(), 2.0), white());
        assert_eq!(lerp_color(red(), white(), f32::NAN), red());
    }

    #[test]
    fn size_lerp_same_units() {
        assert_eq!(
            lerp_size(SizeValue::Px(10.0), SizeValue::Px(30.0), 0.5),
            SizeValue::Px(20.0)
        );
        assert_eq!(
            lerp_size(SizeValue::Percent(0.0), SizeValue::Percent(40.0), 0.25),
            SizeValue::Percent(10.0)
        );
    }

    #[test]
    fn size_lerp_mixed_units_and_auto_are_discrete() {
        assert_eq!(
            lerp_size(SizeValue::Px(10.0), SizeValue::Percent(50.0), 0.25),
            SizeValue::Px(10.0)
        );
        assert_eq!(
            lerp_size(SizeValue::Px(10.0), SizeValue::Percent(50.0), 0.75),
            SizeValue::Percent(50.0)
        );
        assert_eq!(
            lerp_size(SizeValue::Auto, SizeValue::Auto, 0.5),
            SizeValue::Auto
        );
        assert_eq!(
            lerp_size(SizeValue::Auto, SizeValue::Px(8.0), 0.49),
            SizeValue::Auto
        );
        assert_eq!(
            lerp_size(SizeValue::Auto, SizeValue::Px(8.0), 0.51),
            SizeValue::Px(8.0)
        );
        assert_eq!(
            lerp_size(SizeValue::Auto, SizeValue::Px(8.0), 0.0),
            SizeValue::Auto
        );
        assert_eq!(
            lerp_size(SizeValue::Auto, SizeValue::Px(8.0), 1.0),
            SizeValue::Px(8.0)
        );
    }

    // --- whole-style interpolation ----------------------------------------

    #[test]
    fn interpolate_endpoints_round_trip() {
        let from = ComputedStyle {
            width: SizeValue::Px(100.0),
            opacity: 0.2,
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(300.0),
            opacity: 0.8,
            ..Default::default()
        };
        assert_eq!(interpolate(&from, &to, 0.0).width, SizeValue::Px(100.0));
        assert_eq!(interpolate(&from, &to, 1.0).opacity, 0.8);
        let mid = interpolate(&from, &to, 0.5);
        assert_eq!(mid.width, SizeValue::Px(200.0));
        assert!((mid.opacity - 0.5).abs() < 1e-6);
    }

    #[test]
    fn interpolate_clamps_progress() {
        let from = ComputedStyle {
            width: SizeValue::Px(0.0),
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(100.0),
            ..Default::default()
        };
        assert_eq!(interpolate(&from, &to, -5.0).width, SizeValue::Px(0.0));
        assert_eq!(interpolate(&from, &to, 5.0).width, SizeValue::Px(100.0));
        assert_eq!(interpolate(&from, &to, f32::NAN).width, SizeValue::Px(0.0));
    }

    #[test]
    fn discrete_display_and_position_are_never_blended() {
        let from = ComputedStyle {
            display: DisplayMode::Block,
            position: PositionMode::Relative,
            ..Default::default()
        };
        let to = ComputedStyle {
            display: DisplayMode::None,
            position: PositionMode::Absolute,
            ..Default::default()
        };
        for p in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let s = interpolate(&from, &to, p);
            assert_eq!(s.display, DisplayMode::None);
            assert_eq!(s.position, PositionMode::Absolute);
        }
    }

    #[test]
    fn colors_lengths_edges_and_gaps_interpolate() {
        let from = ComputedStyle {
            color: red(),
            background_color: Color::TRANSPARENT,
            margin: EdgeSizes {
                left: SizeValue::Px(0.0),
                ..Default::default()
            },
            padding: EdgeF32 {
                top: 0.0,
                ..Default::default()
            },
            border_width: EdgeF32 {
                right: 0.0,
                ..Default::default()
            },
            row_gap: SizeValue::Px(0.0),
            font_size: 10.0,
            ..Default::default()
        };
        let to = ComputedStyle {
            color: white(),
            background_color: white(),
            margin: EdgeSizes {
                left: SizeValue::Px(40.0),
                ..Default::default()
            },
            padding: EdgeF32 {
                top: 10.0,
                ..Default::default()
            },
            border_width: EdgeF32 {
                right: 8.0,
                ..Default::default()
            },
            row_gap: SizeValue::Px(20.0),
            font_size: 20.0,
            ..Default::default()
        };
        let mid = interpolate(&from, &to, 0.5);
        assert_eq!(mid.color, lerp_color(red(), white(), 0.5));
        assert_eq!(mid.background_color.a, 128);
        assert_eq!(mid.margin.left, SizeValue::Px(20.0));
        assert!((mid.padding.top - 5.0).abs() < 1e-6);
        assert!((mid.border_width.right - 4.0).abs() < 1e-6);
        assert_eq!(mid.row_gap, SizeValue::Px(10.0));
        assert!((mid.font_size - 15.0).abs() < 1e-6);
    }

    #[test]
    fn border_colors_and_spacing_interpolate() {
        let from = ComputedStyle {
            border_color: BorderColors {
                top: red(),
                ..Default::default()
            },
            border_spacing: BorderSpacing {
                horizontal: 0.0,
                vertical: 4.0,
            },
            ..Default::default()
        };
        let to = ComputedStyle {
            border_color: BorderColors {
                top: white(),
                ..Default::default()
            },
            border_spacing: BorderSpacing {
                horizontal: 10.0,
                vertical: 4.0,
            },
            ..Default::default()
        };
        let mid = interpolate(&from, &to, 0.5);
        assert_eq!(mid.border_color.top, lerp_color(red(), white(), 0.5));
        assert!((mid.border_spacing.horizontal - 5.0).abs() < 1e-6);
        assert!((mid.border_spacing.vertical - 4.0).abs() < 1e-6);
    }

    #[test]
    fn font_weight_and_numeric_fields_interpolate() {
        let from = ComputedStyle {
            font_weight: 400,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            line_height: 10.0,
            ..Default::default()
        };
        let to = ComputedStyle {
            font_weight: 700,
            flex_grow: 2.0,
            flex_shrink: 0.0,
            line_height: 20.0,
            ..Default::default()
        };
        let mid = interpolate(&from, &to, 0.5);
        assert_eq!(mid.font_weight, 550);
        assert!((mid.flex_grow - 1.0).abs() < 1e-6);
        assert!((mid.flex_shrink - 0.5).abs() < 1e-6);
        assert!((mid.line_height - 15.0).abs() < 1e-6);
    }

    #[test]
    fn transitions_and_animations_lists_are_not_interpolated() {
        let from = property_style("opacity", 1.0, TimingFunction::Linear);
        let to = ComputedStyle::default();
        let mid = interpolate(&from, &to, 0.5);
        assert_eq!(mid.transitions.len(), 0, "target list wins, no blending");
        assert_eq!(mid.animations.len(), 0);
    }

    // --- property-name dispatch -------------------------------------------

    #[test]
    fn named_property_only_touches_that_property() {
        let from = ComputedStyle {
            width: SizeValue::Px(0.0),
            height: SizeValue::Px(0.0),
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(100.0),
            height: SizeValue::Px(100.0),
            ..Default::default()
        };
        let mut out = to;
        assert!(apply_property(&mut out, &from, &to, "width", 0.5));
        assert_eq!(out.width, SizeValue::Px(50.0));
        assert_eq!(out.height, SizeValue::Px(100.0), "height not touched");
    }

    #[test]
    fn animatable_property_names_recognized() {
        assert!(is_animatable_property("opacity"));
        assert!(is_animatable_property("border-top-color"));
        assert!(is_animatable_property("all"));
        assert!(!is_animatable_property("display"));
        assert!(!is_animatable_property("grid-template-columns"));
        assert!(!is_animatable_property("transform"));
    }

    #[test]
    fn unknown_property_is_discrete() {
        let mut out = ComputedStyle::default();
        let from = ComputedStyle::default();
        let to = ComputedStyle::default();
        assert!(!apply_property(&mut out, &from, &to, "display", 0.5));
        assert_eq!(out.display, to.display);
    }

    // --- timed interpolation ----------------------------------------------

    #[test]
    fn interpolate_timed_honors_delay_duration_easing() {
        let from = ComputedStyle {
            width: SizeValue::Px(0.0),
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(100.0),
            ..Default::default()
        };
        let spec = TransitionSpec::new(1.0, TimingFunction::Linear, 0.5);
        assert_eq!(
            interpolate_timed(&from, &to, spec, 0.4).width,
            SizeValue::Px(0.0)
        );
        assert_eq!(
            interpolate_timed(&from, &to, spec, 1.0).width,
            SizeValue::Px(50.0)
        );
        assert_eq!(
            interpolate_timed(&from, &to, spec, 1.5).width,
            SizeValue::Px(100.0)
        );
    }

    // --- clock -------------------------------------------------------------

    #[test]
    fn clock_is_purely_injected() {
        let c = AnimationClock::new(1_500.0);
        assert_eq!(c.now_ms(), 1_500.0);
        assert_eq!(AnimationClock::from_seconds(1.5), c);
        assert_eq!(c.advanced(500.0).now_ms(), 2_000.0);
        assert_eq!(c.now_ms(), 1_500.0, "advanced() is non-mutating");
        let mut d = c;
        d.set(42.0);
        assert_eq!(d.now_ms(), 42.0);
        assert_eq!(c.now_ms(), 1_500.0);
    }

    #[test]
    fn clock_elapsed_seconds_clamps_negative_nan_and_infinite() {
        let c = AnimationClock::new(2_000.0);
        assert!((c.elapsed_since(1_000.0) - 1.0).abs() < 1e-9);
        assert_eq!(c.elapsed_since(2_000.0), 0.0);
        assert_eq!(c.elapsed_since(3_000.0), 0.0);
        assert_eq!(c.elapsed_since(f64::NAN), 0.0);
        assert_eq!(c.elapsed_since(f64::NEG_INFINITY), 0.0);
    }

    // --- driver lifecycle --------------------------------------------------

    fn width_pair(from_px: f32, to_px: f32, name: &str) -> (ComputedStyle, ComputedStyle) {
        let from = ComputedStyle {
            width: SizeValue::Px(from_px),
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(to_px),
            ..property_style(name, 1.0, TimingFunction::Linear)
        };
        (from, to)
    }

    #[test]
    fn driver_idle_returns_target_immediately() {
        let mut d = TransitionDriver::new();
        let target = ComputedStyle::default();
        d.set_targets(ComputedStyle::default(), target);
        assert!(!d.is_active());
        assert_eq!(d.active_count(), 0);
        assert_eq!(d.sample(0.0).width, target.width);
        assert_eq!(d.sample(10_000.0).width, target.width);
    }

    #[test]
    fn driver_samples_start_mid_and_end() {
        let (from, to) = width_pair(100.0, 300.0, "width");
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        assert!(d.is_active());
        assert_eq!(d.active_count(), 1);
        assert_eq!(d.start_ms(), None);
        assert_eq!(
            d.sample(0.0).width,
            SizeValue::Px(100.0),
            "start captured at 0"
        );
        assert_eq!(d.start_ms(), Some(0.0));
        assert_eq!(d.sample(500.0).width, SizeValue::Px(200.0));
        assert_eq!(d.sample(1_000.0).width, SizeValue::Px(300.0));
        assert_eq!(
            d.sample(5_000.0).width,
            SizeValue::Px(300.0),
            "clamped at end"
        );
    }

    #[test]
    fn driver_start_is_relative_to_first_sample() {
        let (from, to) = width_pair(0.0, 100.0, "width");
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        assert_eq!(d.sample(10_000.0).width, SizeValue::Px(0.0));
        assert_eq!(d.sample(10_250.0).width, SizeValue::Px(25.0));
        assert_eq!(d.start_ms(), Some(10_000.0));
    }

    #[test]
    fn driver_is_deterministic_and_restartable() {
        let (from, to) = width_pair(0.0, 100.0, "width");
        let mut a = TransitionDriver::new();
        a.set_targets(from, to);
        let mut b = TransitionDriver::new();
        b.set_targets(from, to);
        for t in [0.0, 100.0, 250.0, 1_000.0] {
            assert_eq!(a.sample(t), b.sample(t));
        }
        // Re-setting targets restarts the clock.
        a.set_targets(from, to);
        assert_eq!(a.start_ms(), None);
        assert_eq!(a.sample(50_000.0).width, SizeValue::Px(0.0));
    }

    #[test]
    fn driver_delay_respected() {
        let from = ComputedStyle {
            opacity: 0.0,
            ..Default::default()
        };
        let to = ComputedStyle {
            opacity: 1.0,
            transitions: TransitionList::from_slice(&[TransitionSpec::with_property(
                CssName::from_str("opacity").unwrap(),
                1.0,
                TimingFunction::Linear,
                0.25,
            )])
            .unwrap(),
            ..property_style("opacity", 1.0, TimingFunction::Linear)
        };
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        let s = d.sample_clock(&AnimationClock::new(0.0));
        assert!((s.opacity - 0.0).abs() < 1e-6);
        let s = d.sample(250.0);
        assert!((s.opacity - 0.0).abs() < 1e-6, "still in delay");
        let s = d.sample(750.0);
        assert!((s.opacity - 0.5).abs() < 1e-6);
    }

    #[test]
    fn driver_all_property_blends_every_animatable_field() {
        let from = ComputedStyle {
            width: SizeValue::Px(0.0),
            opacity: 0.0,
            display: DisplayMode::Block,
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(100.0),
            opacity: 1.0,
            display: DisplayMode::None,
            transitions: TransitionList::from_slice(&[TransitionSpec::new(
                1.0,
                TimingFunction::Linear,
                0.0,
            )])
            .unwrap(),
            ..Default::default()
        };
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        let _ = d.sample(0.0); // establish the start time
        let s = d.sample(500.0);
        assert_eq!(s.width, SizeValue::Px(50.0));
        assert!((s.opacity - 0.5).abs() < 1e-6);
        assert_eq!(
            s.display,
            DisplayMode::None,
            "display switched, not blended"
        );
    }

    #[test]
    fn driver_non_animatable_layer_is_a_noop() {
        let from = ComputedStyle {
            width: SizeValue::Px(0.0),
            ..Default::default()
        };
        let to = ComputedStyle {
            width: SizeValue::Px(100.0),
            display: DisplayMode::None,
            ..property_style("display", 1.0, TimingFunction::Linear)
        };
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        let _ = d.sample(0.0);
        let s = d.sample(500.0);
        assert_eq!(
            s.width,
            SizeValue::Px(100.0),
            "width not named → target value"
        );
        assert_eq!(s.display, DisplayMode::None);
    }

    #[test]
    fn driver_active_count_is_bounded() {
        let mut layers = Vec::new();
        for i in 0..MAX + 4 {
            layers.push(TransitionSpec::with_property(
                CssName::from_str(if i % 2 == 0 { "width" } else { "opacity" }).unwrap(),
                1.0,
                TimingFunction::Linear,
                0.0,
            ));
        }
        let mut to = ComputedStyle::default();
        // Fixed::from_slice rejects overflow, so build via repeated push.
        for spec in layers {
            if to.transitions.len() < MAX {
                to.transitions.push(spec);
            }
        }
        let mut d = TransitionDriver::new();
        d.set_targets(ComputedStyle::default(), to);
        assert_eq!(d.active_count(), MAX);
        assert!(d.active_count() <= MAX);
    }

    #[test]
    fn driver_reset_stops_transitioning() {
        let (from, to) = width_pair(0.0, 100.0, "width");
        let mut d = TransitionDriver::new();
        d.set_targets(from, to);
        let _ = d.sample(0.0); // establish the start time
        assert_eq!(d.sample(500.0).width, SizeValue::Px(50.0));
        d.reset();
        assert!(!d.is_active());
        assert_eq!(d.start_ms(), None);
        assert_eq!(d.sample(2_000.0).width, SizeValue::Px(100.0));
    }
}
