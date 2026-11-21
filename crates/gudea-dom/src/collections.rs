//! Element collection queries (non-live).
//!
//! These methods return `Vec<NodeId>` snapshots computed from the arena on
//! **each call**, in document (pre-)order. Detached nodes are never included
//! because the walk starts at [`Document::root`].
//!
//! # Documented tradeoff: non-live results
//!
//! The DOM specifies `HTMLCollection` / `NodeList` objects that stay live as
//! the tree mutates. GUDEA's arena has no object identity for a collection and
//! no observation hooks on arbitrary `Vec`s; making a live view would require
//! interior mutability or retaining weak references into the document, both
//! of which conflict with the crate's "no `Rc`/`RefCell`, no `unsafe`"
//! design. The honest, deterministic tradeoff is to recompute on every call:
//! callers hold plain ids, so a collection reflects the document *at query
//! time* and must be queried again after mutations. This is a deliberate,
//! documented simplification, not a live collection.
//!
//! Matching rules (documented subset):
//!
//! - Tag names are matched ASCII case-insensitively (HTML behaviour); the
//!   special name `"*"` matches every element. No namespace awareness.
//! - Class queries split both the query and the `class` attribute on
//!   whitespace; every query token must be present in the element's class
//!   list. An empty query matches nothing.
//! - `name` queries compare the `name` attribute case-sensitively, as in the
//!   DOM.

use crate::node::NodeData;
use crate::{Document, NodeId};

impl Document {
    /// Returns ids of all elements whose tag name matches `name` in document
    /// order. `"*"` matches every element; matching is ASCII case-insensitive.
    pub fn get_elements_by_tag_name(&self, name: &str) -> Vec<NodeId> {
        let all = name == "*";
        self.walk(self.root)
            .filter(|&id| match self.data(id) {
                Some(NodeData::Element { tag_name, .. }) => {
                    all || tag_name.eq_ignore_ascii_case(name)
                }
                _ => false,
            })
            .collect()
    }

    /// Returns ids of all elements carrying every whitespace-separated class
    /// token in `name`, in document order. An empty query returns nothing.
    pub fn get_elements_by_class_name(&self, name: &str) -> Vec<NodeId> {
        let wanted: Vec<&str> = name.split_whitespace().collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        self.walk(self.root)
            .filter(|&id| match self.attribute(id, "class") {
                Some(value) => {
                    let classes: Vec<&str> = value.split_whitespace().collect();
                    wanted
                        .iter()
                        .all(|token| classes.iter().any(|c| c == token))
                }
                None => false,
            })
            .collect()
    }

    /// Returns ids of all elements whose `name` attribute equals `name`
    /// exactly (case-sensitive), in document order.
    pub fn get_elements_by_name(&self, name: &str) -> Vec<NodeId> {
        self.walk(self.root)
            .filter(|&id| self.attribute(id, "name") == Some(name))
            .collect()
    }
}
