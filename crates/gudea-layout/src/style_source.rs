//! Style lookup for box-tree construction.
//!
//! Layout consumes fully computed styles ([`ComputedStyle`], the frozen
//! contract in `gudea_engine::style`). It does **not** compute styles itself;
//! the caller supplies a [`StyleSource`]. Tests construct styles directly via
//! [`StyleMap`] and never touch the style engine at runtime.

use std::collections::HashMap;

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{ComputedStyle, StyleEngine};

use crate::constraints::LayoutExtras;

/// Supplies the computed style of an element node.
///
/// Non-element nodes (text, comments) do not carry styles; layout gives them
/// the style of their parent element (inheritance for the layout-relevant
/// properties is already folded into the computed style).
pub trait StyleSource {
    /// Returns the computed style of the element `id`.
    ///
    /// For nodes without registered style the source should return
    /// [`ComputedStyle::default`] (CSS initial values).
    fn style(&self, doc: &Document, id: NodeId) -> ComputedStyle;

    /// Supplies the layout-only extension inputs for element `id`
    /// (min/max constraints, flex `order`, `align-content` and the
    /// `space-evenly` `justify-content` value).
    ///
    /// This has a default so existing implementors keep compiling: sources
    /// that do not model these properties get "no constraints". See
    /// [`crate::constraints`] for why they live here rather than in the
    /// engine's frozen `ComputedStyle`.
    fn layout_extras(&self, _doc: &Document, _id: NodeId) -> LayoutExtras {
        LayoutExtras::default()
    }
}

/// A direct, explicit style table keyed by [`NodeId`].
///
/// This is the intended way to feed layout in tests and in tooling: build
/// `ComputedStyle` values directly (`Default::default()` + field overrides)
/// and insert them. Nodes missing from the table get
/// [`ComputedStyle::default`] (initial values, `display: inline`).
#[derive(Debug, Clone, Default)]
pub struct StyleMap {
    map: HashMap<NodeId, ComputedStyle>,
    extras: HashMap<NodeId, LayoutExtras>,
}

impl StyleMap {
    /// Creates an empty style table.
    pub fn new() -> Self {
        StyleMap {
            map: HashMap::new(),
            extras: HashMap::new(),
        }
    }

    /// Registers the computed style of one element, returning any previous
    /// entry for it.
    pub fn insert(&mut self, id: NodeId, style: ComputedStyle) -> Option<ComputedStyle> {
        self.map.insert(id, style)
    }

    /// Registers the layout-only extension inputs of one element, returning
    /// any previous entry for it.
    pub fn insert_extras(&mut self, id: NodeId, extras: LayoutExtras) -> Option<LayoutExtras> {
        self.extras.insert(id, extras)
    }

    /// Returns the registered style of `id`, if any.
    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.map.get(&id)
    }

    /// Returns the registered layout extension inputs of `id`, if any.
    pub fn get_extras(&self, id: NodeId) -> Option<&LayoutExtras> {
        self.extras.get(&id)
    }

    /// The number of registered elements.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `true` when no element has a registered style.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

impl StyleSource for StyleMap {
    fn style(&self, _doc: &Document, id: NodeId) -> ComputedStyle {
        self.map.get(&id).copied().unwrap_or_default()
    }

    fn layout_extras(&self, _doc: &Document, id: NodeId) -> LayoutExtras {
        self.extras.get(&id).copied().unwrap_or_default()
    }
}

/// Integration wiring: the style engine as a [`StyleSource`].
///
/// Status: *Implemented but not fully tested* — this delegates to
/// `StyleEngine::compute`, which is implemented by the style crate. Until
/// that implementation lands this entry point compiles but its callee may
/// panic (`unimplemented!`). Layout itself never calls it; tests use
/// [`StyleMap`] and are independent of the style engine at runtime.
impl StyleSource for StyleEngine {
    fn style(&self, doc: &Document, id: NodeId) -> ComputedStyle {
        self.compute(doc, id)
    }
}
