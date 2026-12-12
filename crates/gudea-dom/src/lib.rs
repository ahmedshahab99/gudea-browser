//! # gudea-dom
//!
//! The independent DOM implementation of the GUDEA browser engine.
//!
//! This crate provides an arena-based document tree (no `Rc`/`RefCell`, no
//! reference cycles, deterministic memory layout), DOM-style tree mutation,
//! attribute handling, traversal, HTML serialization, and a parsed form data
//! model ([`FormControl`], [`FormData`], [`FormData::from_form`]) with
//! constraint-validation data ([`ValidityConstraints`],
//! [`ValidationViolation`]).
//!
//! ## Status
//!
//! See `documentation/status.md` for the authoritative feature status list.
//! This crate intentionally implements a well-defined subset of the DOM
//! standard; unsupported areas are documented and never faked.
//!
//! ## Design
//!
//! Nodes live in a flat arena ([`Document::nodes`]) addressed by [`NodeId`].
//! Parent/child links are indices, so the tree is cheap to traverse, free of
//! borrow-checker hazards that plague `Rc<RefCell<Node>>` designs, and safe to
//! serialize while iterating.
//!
//! Every element node also records a [`Namespace`] (HTML by default; SVG and
//! MathML when the HTML parser enters foreign content). The field is additive:
//! existing code that reads only the tag name and attributes is unaffected.
//! Foreign elements with no children serialize with a self-closing solidus.

#![forbid(unsafe_code)]

mod collections;
mod document;
mod element;
mod error;
pub mod events;
mod form;
mod mutation;
mod node;
pub mod pattern;
pub mod range;
mod serialize;
mod walk;

pub use document::Document;
pub use element::Element;
pub use error::DomError;
pub use events::{
    CustomEvent, DispatchError, Event, EventContext, EventDetail, EventInit, EventPhase,
    EventRegistry, ListenerCallback, ListenerId, ListenerOptions,
};
pub use form::{
    ButtonType, FormControl, FormControlKind, FormData, InputType, OptionState,
    ValidationViolation, ValidityConstraints,
};
pub use mutation::{MutationObserverOptions, MutationRecord, MutationRecordType, ObserverId};
pub use node::{Attribute, Namespace, Node, NodeData, NodeId};
pub use pattern::pattern_matches;
pub use range::{compare_boundary_points, BoundaryPoint, Range};
pub use walk::DomWalk;
