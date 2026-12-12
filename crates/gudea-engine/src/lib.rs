//! # gudea-engine
//!
//! The GUDEA engine integration layer. Today this crate hosts the **style
//! subsystem**: selector matching against [`gudea_dom`] trees, the CSS
//! cascade, inheritance, and computed-style resolution from
//! [`gudea_css`] stylesheets. Media queries are evaluated against a caller-
//! supplied [`media::Viewport`], and CSS custom properties are resolved with
//! `var()` substitution, fallbacks, cycle detection and inheritance.
//!
//! `gudea-layout` consumes [`style::ComputedStyle`]; that struct is a
//! **frozen contract** between the style layer and the layout engine.
//!
//! ## Status
//!
//! See `documentation/status.md`. The style subsystem of this crate is
//! **Implemented and tested**: selector matching against `gudea-dom`
//! trees ([`matching`]), the author-origin cascade with `!important`,
//! cascade layers (with the documented `!important` reversal), specificity
//! and source order ([`cascade`]), container size queries against a
//! caller-supplied single container ([`container`]) and CSS Nesting selector
//! expansion (`gudea_css::expand_selector_list`), inheritance and computed
//! values for the frozen property set ([`values`], [`compute`]), including
//! the documented CSS Flexbox subset (flex container/item properties and
//! `display: inline-flex`) and the documented CSS Grid subset (`display:
//! grid`/`inline-grid`, track lists, gaps and numeric line/span placement,
//! parsed by `gudea_css::grid` and consumed by `gudea-layout`). Media query
//! evaluation ([`media`], used by the
//! cascade), `@supports` evaluation against the frozen property registry
//! ([`supports`]), `@property` registration (initial values, `inherits`,
//! `"<length>"`/`"<color>"`/`"<number>"`/`"*"` syntax validation) and the
//! `env(safe-area-inset-*)` subset against the viewport, and custom
//! properties with `var()` ([`variables`]) are **Implemented and tested** —
//! see each module's documented subset.
//! Math functions `calc()`/`min()`/`max()`/`clamp()` are evaluated into
//! computed [`style::SizeValue`]s with unit checks and deterministic errors
//! ([`math`]). Transition/animation **property lists** and pure cubic-bezier
//! timing math ([`animation`]) now drive real, deterministic **style
//! interpolation** from a caller-injected clock ([`interpolation`]):
//! [`interpolate`] blends animatable properties, [`AnimationClock`] carries
//! time, and [`TransitionDriver`] samples from/to styles. Keyframes beyond a
//! single from/to pair, rAF integration and compositing remain non-goals.
//! User/UA stylesheet origins beyond the UA display table and the display-list
//! builder that
//! will connect style + layout to the renderer are also **Planned**.
//! Unsupported areas are documented in each module and never faked.

#![forbid(unsafe_code)]

pub mod animation;
pub mod container;
pub mod interpolation;
pub mod matching;
pub mod math;
pub mod media;
pub mod page;
pub mod style;
pub mod supports;
pub mod values;

pub(crate) mod cascade;
pub(crate) mod compute;
pub(crate) mod variables;

pub use animation::{
    AnimationList, AnimationSpec, CssName, Fixed, NameList, TimeList, TimingFunction, TimingList,
    TransitionList, TransitionSpec, MAX_ANIMATIONS, MAX_LAYERS, MAX_TRANSITIONS, NAME_LEN,
};
pub use container::{matches_container_condition, ContainerSize};
pub use gudea_css::{GridLine, TrackBound, TrackBreadth, TrackList};
pub use interpolation::{
    interpolate, interpolate_timed, is_animatable_property, lerp_color, lerp_size, AnimationClock,
    TransitionDriver,
};
pub use math::{eval_math, MathAxis, MathBasis, MathError, MathExpr, MathUnit, MAX_MATH_NODES};
pub use media::Viewport;
pub use page::{page_style, page_style_from_rule, resolve_length};
pub use style::{BreakValue, ComputedStyle, DisplayMode, PageMargins, PageStyle, StyleEngine};
pub use supports::matches_supports_condition;
