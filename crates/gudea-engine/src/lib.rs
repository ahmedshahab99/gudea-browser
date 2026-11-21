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
//! specificity and source order ([`cascade`]), inheritance and computed
//! values for the frozen property set ([`values`], [`compute`]), including
//! the documented CSS Flexbox subset (flex container/item properties and
//! `display: inline-flex`) and the documented CSS Grid subset (`display:
//! grid`/`inline-grid`, track lists, gaps and numeric line/span placement,
//! parsed by `gudea_css::grid` and consumed by `gudea-layout`). Media query
//! evaluation ([`media`], used by the
//! cascade) and custom properties with `var()` ([`variables`]) are
//! **Implemented and tested** — see each module's documented subset.
//! **Planned**: animations/transitions, user/UA stylesheet origins, and the
//! display-list builder that will connect style + layout to the renderer.
//! Unsupported areas are documented in each module and never faked.

#![forbid(unsafe_code)]

pub mod matching;
pub mod media;
pub mod style;
pub mod values;

pub(crate) mod cascade;
pub(crate) mod compute;
pub(crate) mod variables;

pub use gudea_css::{GridLine, TrackBreadth, TrackList};
pub use media::Viewport;
pub use style::{ComputedStyle, DisplayMode, StyleEngine};
