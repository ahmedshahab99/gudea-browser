//! # gudea-dom
//!
//! The independent DOM implementation of the GUDEA browser engine.
//!
//! This crate provides an arena-based document tree (no `Rc`/`RefCell`, no
//! reference cycles, deterministic memory layout), DOM-style tree mutation,
//! attribute handling, traversal, and HTML serialization.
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

mod collections;
mod document;
mod error;
pub mod events;
mod mutation;
mod node;
pub mod range;
mod serialize;
mod walk;

pub use document::Document;
pub use error::DomError;
pub use events::{
    CustomEvent, DispatchError, Event, EventContext, EventDetail, EventInit, EventPhase,
    EventRegistry, ListenerCallback, ListenerId, ListenerOptions,
};
pub use mutation::{MutationObserverOptions, MutationRecord, MutationRecordType, ObserverId};
pub use node::{Attribute, Node, NodeData, NodeId};
pub use range::{compare_boundary_points, BoundaryPoint, Range};
pub use walk::DomWalk;
