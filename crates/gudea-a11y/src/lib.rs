//! # gudea-a11y
//!
//! GUDEA's accessibility tree: a small, deterministic data model derived from
//! a real [`gudea_dom::Document`] and, optionally, a real
//! [`gudea_layout::LayoutResult`].
//!
//! ## API
//!
//! * [`build_tree`] walks the DOM in document order and produces an [`AxTree`].
//!   Roles come from tag names or an explicit `role` attribute; names come from
//!   `aria-label`, `alt`, `title`, or (for content-named roles) visible
//!   descendant text; descriptions come from `aria-description` /
//!   `aria-describedby` (or from `title` when the name came from `aria-label`
//!   or `alt`). Bounds are the laid-out **border boxes** when a layout is
//!   supplied, and `None` otherwise.
//! * [`flatten`] / [`AxTree::flatten`] return node ids in deterministic
//!   pre-order DFS order.
//! * [`AxTree::find_by_node`] maps a DOM [`NodeId`] to its accessibility id.
//! * [`to_text_tree`] / [`AxTree::to_text_tree`] render a compact, indented
//!   text-only view intended for snapshots and tests.
//!
//! ## Hidden subtrees
//!
//! A subtree is omitted when its root has `aria-hidden="true"`, an HTML
//! `hidden` attribute, `type="hidden"`, an inline `style` whose `display` is
//! `none`, or — when a layout is supplied — no corresponding layout box
//! (the box builder prunes `display: none` from stylesheets). Text and comment
//! nodes never become [`AxNode`]s; they only contribute to names.
//!
//! ## Non-goals
//!
//! No platform accessibility API bindings, no focus navigation, no live
//! events. `<label>` association, tri-state `checked` (`aria-checked="mixed"`
//! is reported as `checked == false`) and incremental tree updates are not
//! implemented.

#![forbid(unsafe_code)]

mod build;
mod model;
mod query;

pub use build::build_tree;
pub use gudea_dom::NodeId;
pub use gudea_layout::Rect;
pub use model::{AxNode, AxNodeId, AxRole, AxState, AxTree};
pub use query::{flatten, to_text_tree};
