//! Data model and pure timing math for CSS transitions/animations.
//!
//! # Scope (data model + timing math)
//!
//! This module stores the *specified/computed* transition and animation
//! property lists in [`crate::style::ComputedStyle`]. It parses
//! `transition-duration`, `transition-timing-function`, `transition-delay`,
//! `transition-property`, `animation-name`, `animation-duration`,
//! `animation-timing-function`, `animation-delay`, and the `transition` /
//! `animation` shorthands into fixed-capacity, `Copy` structured values.
//!
//! The real timing math lives here: [`TransitionSpec::progress_at`] and
//! [`AnimationSpec::progress_at`] deterministically map elapsed time to an
//! eased progress value in `0..=1`. That progress now drives actual style
//! interpolation in [`crate::interpolation`] (clock, [`crate::interpolate`],
//! [`crate::TransitionDriver`]). Style-change detection, rAF integration, a
//! compositor and keyframes beyond a single from/to pair remain non-goals.
//!
//! # Supported timing functions
//!
//! `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out` — the five CSS
//! keywords, implemented as their standard cubic-bezier curves. `steps()`,
//! `cubic-bezier()` and custom curves are **not** modeled: such declarations
//! are invalid and fall through the cascade (never faked).

use std::fmt;

/// Maximum number of transition layers held in a computed style.
pub const MAX_TRANSITIONS: usize = 8;
/// Maximum number of animation layers held in a computed style.
pub const MAX_ANIMATIONS: usize = 8;
/// Maximum number of entries in one longhand list.
pub const MAX_LAYERS: usize = 8;
/// Maximum byte length of a stored name (`transition-property`, `animation-name`).
pub const NAME_LEN: usize = 32;

/// A CSS identifier stored inline (fixed capacity, `Copy`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CssName {
    bytes: [u8; NAME_LEN],
    len: u8,
}

impl fmt::Debug for CssName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CssName").field(&self.as_str()).finish()
    }
}

impl Default for CssName {
    fn default() -> Self {
        Self::empty()
    }
}

impl CssName {
    /// The empty name (used as the `Copy` filler for fixed lists).
    pub const fn empty() -> Self {
        CssName {
            bytes: [0u8; NAME_LEN],
            len: 0,
        }
    }

    /// Builds a name from a string. Returns `None` when it is not a plain
    /// ASCII CSS identifier or does not fit in [`NAME_LEN`] bytes.
    ///
    /// Kept alongside the [`std::str::FromStr`] implementation below because
    /// `Option`-returning call sites are the common case across the
    /// workspace; the trait is provided for generic `str::parse` users.
    /// (`#[allow]` because clippy flags the inherent name even though the
    /// trait is implemented; renaming would break existing callers.)
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        let bytes = s.as_bytes();
        if bytes.is_empty() || bytes.len() > NAME_LEN {
            return None;
        }
        let ident_start = |b: u8| b.is_ascii_alphabetic() || b == b'_';
        let ident_continue = |b: u8| ident_start(b) || b.is_ascii_digit() || b == b'-';
        if !ident_start(bytes[0]) || !bytes.iter().all(|&b| ident_continue(b)) {
            return None;
        }
        let mut out = Self::empty();
        out.bytes[..bytes.len()].copy_from_slice(bytes);
        out.len = bytes.len() as u8;
        Some(out)
    }

    /// The stored name as a string slice.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    /// `true` for the CSS keyword `all` (transition-property). The empty
    /// name is the shorthand's initial value and also means `all`.
    pub fn is_all(&self) -> bool {
        self.len == 0 || self.as_str().eq_ignore_ascii_case("all")
    }

    /// `true` for the CSS keyword `none`.
    pub fn is_none(&self) -> bool {
        self.as_str().eq_ignore_ascii_case("none")
    }
}

impl std::str::FromStr for CssName {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        CssName::from_str(s).ok_or(())
    }
}

/// A fixed-capacity, `Copy` list of `T` (mirrors `TrackList`'s design).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fixed<T: Copy, const N: usize> {
    items: [T; N],
    len: usize,
}

impl<T: Copy + Default, const N: usize> Default for Fixed<T, N> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: Copy, const N: usize> Fixed<T, N> {
    /// An empty list filled with `fill` (the `Copy` placeholder).
    pub const fn new(fill: T) -> Self {
        Fixed {
            items: [fill; N],
            len: 0,
        }
    }

    /// Builds a list from a slice. `None` when it has more than `N` items.
    pub fn from_slice(s: &[T]) -> Option<Self>
    where
        T: Default,
    {
        if s.len() > N {
            return None;
        }
        let mut out = Self::default();
        out.items[..s.len()].copy_from_slice(s);
        out.len = s.len();
        Some(out)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[T] {
        &self.items[..self.len]
    }

    pub fn get(&self, i: usize) -> Option<T> {
        if i < self.len {
            Some(self.items[i])
        } else {
            None
        }
    }

    /// Appends an item; `false` when the list is full.
    pub fn push(&mut self, v: T) -> bool {
        if self.len >= N {
            return false;
        }
        self.items[self.len] = v;
        self.len += 1;
        true
    }

    /// CSS list repetition: value at index `i`, wrapping when the list is
    /// shorter. Returns `None` for an empty list.
    pub fn get_repeated(&self, i: usize) -> Option<T> {
        if self.len == 0 {
            None
        } else {
            Some(self.items[i % self.len])
        }
    }
}

/// The five supported CSS timing keywords.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimingFunction {
    Linear,
    /// The initial value (`ease`).
    #[default]
    Ease,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl TimingFunction {
    /// Parse a timing-function keyword (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "linear" => TimingFunction::Linear,
            "ease" => TimingFunction::Ease,
            "ease-in" => TimingFunction::EaseIn,
            "ease-out" => TimingFunction::EaseOut,
            "ease-in-out" => TimingFunction::EaseInOut,
            _ => return None, // steps()/cubic-bezier() are Planned, never faked
        })
    }

    /// The CSS cubic-bezier control points `(x1, y1, x2, y2)`.
    pub const fn control_points(self) -> (f32, f32, f32, f32) {
        match self {
            TimingFunction::Linear => (0.0, 0.0, 1.0, 1.0),
            TimingFunction::Ease => (0.25, 0.1, 0.25, 1.0),
            TimingFunction::EaseIn => (0.42, 0.0, 1.0, 1.0),
            TimingFunction::EaseOut => (0.0, 0.0, 0.58, 1.0),
            TimingFunction::EaseInOut => (0.42, 0.0, 0.58, 1.0),
        }
    }

    /// Apply the easing curve to a normalized time `t` (expected in `0..=1`).
    ///
    /// Solves `bezier_x(u) = t` by deterministic bisection, then evaluates
    /// `bezier_y(u)`. Endpoints are exact; results are clamped to `0..=1`.
    pub fn ease(self, t: f32) -> f32 {
        if t.is_nan() {
            return 0.0;
        }
        let t = t.clamp(0.0, 1.0);
        if t == 0.0 || t == 1.0 {
            return t;
        }
        let (x1, y1, x2, y2) = self.control_points();
        if x1 == y1 && x2 == y2 {
            return t; // linear fast path
        }
        let mut lo = 0.0f32;
        let mut hi = 1.0f32;
        for _ in 0..32 {
            let mid = (lo + hi) * 0.5;
            if bezier(mid, x1, x2) < t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let u = (lo + hi) * 0.5;
        bezier(u, y1, y2).clamp(0.0, 1.0)
    }
}

/// Cubic-bezier polynomial with control points `(p1, p2)` and endpoints 0/1.
fn bezier(t: f32, p1: f32, p2: f32) -> f32 {
    let mt = 1.0 - t;
    3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t
}

/// One computed transition layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionSpec {
    pub property: CssName,
    /// Transition duration in seconds (non-negative).
    pub duration: f32,
    pub timing: TimingFunction,
    /// Transition delay in seconds (may be negative).
    pub delay: f32,
}

impl Default for TransitionSpec {
    fn default() -> Self {
        Self::new(0.0, TimingFunction::Ease, 0.0)
    }
}

impl TransitionSpec {
    /// Builds a layer targeting `all` (the CSS initial `transition-property`).
    pub const fn new(duration: f32, timing: TimingFunction, delay: f32) -> Self {
        TransitionSpec {
            property: CssName::empty(),
            duration,
            timing,
            delay,
        }
    }

    /// Builds a layer targeting a named property.
    pub fn with_property(
        property: CssName,
        duration: f32,
        timing: TimingFunction,
        delay: f32,
    ) -> Self {
        TransitionSpec {
            property,
            duration,
            timing,
            delay,
        }
    }

    /// Deterministic eased progress for `elapsed` time (seconds) since the
    /// transition was triggered.
    ///
    /// - `elapsed <= delay` → `0`
    /// - `elapsed >= delay + duration` → `1`
    /// - otherwise `timing.ease((elapsed - delay) / duration)`
    ///
    /// A non-positive `duration` jumps from `0` to `1` at `delay`. Negative
    /// elapsed time and `NaN` are treated deterministically as `0`.
    pub fn progress_at(self, elapsed: f32) -> f32 {
        progress(elapsed, self.delay, self.duration, self.timing)
    }
}

/// One computed animation layer (name list; iteration/direction/fill are
/// intentionally not modeled yet — see module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationSpec {
    pub name: CssName,
    pub duration: f32,
    pub timing: TimingFunction,
    pub delay: f32,
}

impl Default for AnimationSpec {
    fn default() -> Self {
        Self::new(CssName::empty(), 0.0, TimingFunction::Ease, 0.0)
    }
}

impl AnimationSpec {
    pub const fn new(name: CssName, duration: f32, timing: TimingFunction, delay: f32) -> Self {
        AnimationSpec {
            name,
            duration,
            timing,
            delay,
        }
    }

    /// Same deterministic timing math as [`TransitionSpec::progress_at`].
    pub fn progress_at(self, elapsed: f32) -> f32 {
        progress(elapsed, self.delay, self.duration, self.timing)
    }
}

fn progress(elapsed: f32, delay: f32, duration: f32, timing: TimingFunction) -> f32 {
    // NaN is treated deterministically as "before the transition".
    if elapsed.is_nan() {
        return 0.0;
    }
    if elapsed <= delay {
        return 0.0;
    }
    if duration <= 0.0 {
        return 1.0;
    }
    let t = ((elapsed - delay) / duration).clamp(0.0, 1.0);
    timing.ease(t)
}

pub type TransitionList = Fixed<TransitionSpec, MAX_TRANSITIONS>;
pub type AnimationList = Fixed<AnimationSpec, MAX_ANIMATIONS>;
pub type NameList = Fixed<CssName, MAX_LAYERS>;
pub type TimeList = Fixed<f32, MAX_LAYERS>;
pub type TimingList = Fixed<TimingFunction, MAX_LAYERS>;

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> CssName {
        CssName::from_str(s).unwrap()
    }

    #[test]
    fn css_name_round_trip_and_validation() {
        let n = name("fade-in_2");
        assert_eq!(n.as_str(), "fade-in_2");
        assert!(!n.is_all());
        assert!(name("all").is_all());
        assert!(name("none").is_none());
        assert_eq!(CssName::from_str(""), None);
        assert_eq!(CssName::from_str("2bad"), None);
        assert_eq!(CssName::from_str("has space"), None);
        assert_eq!(CssName::from_str(&"x".repeat(NAME_LEN + 1)), None);
    }

    #[test]
    fn fixed_list_basics() {
        let mut l = TimeList::default();
        assert!(l.is_empty());
        assert!(l.push(0.5));
        assert!(l.push(1.5));
        assert_eq!(l.as_slice(), &[0.5, 1.5]);
        assert_eq!(l.get_repeated(2), Some(0.5));
        assert_eq!(TimeList::from_slice(&[1.0; MAX_LAYERS + 1]), None);
    }

    #[test]
    fn timing_function_keywords() {
        assert_eq!(
            TimingFunction::parse("LINEAR"),
            Some(TimingFunction::Linear)
        );
        assert_eq!(
            TimingFunction::parse("ease-in-out"),
            Some(TimingFunction::EaseInOut)
        );
        assert_eq!(TimingFunction::parse("steps(2)"), None);
        assert_eq!(TimingFunction::parse("cubic-bezier(0,0,1,1)"), None);
    }

    #[test]
    fn linear_easing_is_identity() {
        for t in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0] {
            assert!((TimingFunction::Linear.ease(t) - t).abs() < 1e-6);
        }
    }

    #[test]
    fn easing_endpoints_and_direction() {
        for tf in [
            TimingFunction::Ease,
            TimingFunction::EaseIn,
            TimingFunction::EaseOut,
            TimingFunction::EaseInOut,
        ] {
            assert_eq!(tf.ease(0.0), 0.0);
            assert_eq!(tf.ease(1.0), 1.0);
        }
        let mid = 0.5;
        assert!(TimingFunction::EaseIn.ease(mid) < mid);
        assert!(TimingFunction::EaseOut.ease(mid) > mid);
        assert!((TimingFunction::EaseInOut.ease(mid) - mid).abs() < 1e-3);
        assert!(TimingFunction::Ease.ease(mid) > mid);
    }

    #[test]
    fn easing_is_monotonic_and_clamped() {
        let mut last = -1.0;
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let v = TimingFunction::EaseInOut.ease(t);
            assert!(v >= last, "must be monotonic at {}", t);
            assert!((0.0..=1.0).contains(&v));
            last = v;
        }
        assert_eq!(TimingFunction::EaseIn.ease(-5.0), 0.0);
        assert_eq!(TimingFunction::EaseIn.ease(5.0), 1.0);
        assert_eq!(TimingFunction::EaseIn.ease(f32::NAN), 0.0);
    }

    #[test]
    fn progress_respects_delay_and_duration() {
        let t = TransitionSpec::new(2.0, TimingFunction::Linear, 1.0);
        assert_eq!(t.progress_at(0.0), 0.0);
        assert_eq!(t.progress_at(1.0), 0.0);
        assert_eq!(t.progress_at(2.0), 0.5);
        assert_eq!(t.progress_at(3.0), 1.0);
        assert_eq!(t.progress_at(10.0), 1.0);
    }

    #[test]
    fn progress_negative_delay_and_zero_duration() {
        let early = TransitionSpec::new(2.0, TimingFunction::Linear, -1.0);
        assert_eq!(early.progress_at(0.0), 0.5);
        let instant = TransitionSpec::new(0.0, TimingFunction::Ease, 0.0);
        assert_eq!(instant.progress_at(0.0), 0.0);
        assert_eq!(instant.progress_at(0.0001), 1.0);
    }

    #[test]
    fn animation_uses_same_timing_math() {
        let a = AnimationSpec::new(name("fade"), 1.0, TimingFunction::EaseIn, 0.0);
        let t = TransitionSpec::with_property(name("opacity"), 1.0, TimingFunction::EaseIn, 0.0);
        assert_eq!(a.progress_at(0.25), t.progress_at(0.25));
        assert!(a.progress_at(0.25) < 0.25);
    }

    #[test]
    fn defaults_are_identity() {
        let t = TransitionSpec::default();
        assert!(t.property.as_str().is_empty());
        assert_eq!(t.duration, 0.0);
        assert_eq!(t.timing, TimingFunction::Ease);
        assert_eq!(TransitionList::default().len(), 0);
        assert_eq!(AnimationList::default().len(), 0);
    }
}
