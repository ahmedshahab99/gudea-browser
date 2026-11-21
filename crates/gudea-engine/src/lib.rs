//! # gudea-engine
//!
//! The GUDEA engine integration layer. Today this crate hosts the **style
//! subsystem**: selector matching against [`gudea_dom`] trees, the CSS
//! cascade, inheritance, and computed-style resolution from
//! [`gudea_css`] stylesheets.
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
//! values for the frozen property set ([`values`], [`compute`]).
//! **Planned**: media query evaluation, animations/transitions, user/UA
//! stylesheet origins, and the display-list builder that will connect
//! style + layout to the renderer. Unsupported areas are documented in
//! each module and never faked.

#![forbid(unsafe_code)]

pub mod matching;
pub mod style;
pub mod values;

pub(crate) mod cascade;
pub(crate) mod compute;

pub use style::{StyleEngine, ComputedStyle};
