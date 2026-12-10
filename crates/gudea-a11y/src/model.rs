//! The accessibility tree data model.
//!
//! All types are plain, owned, `std`-only data: no interior mutability, no
//! reference cycles, no unsafe. Node ids are stable arena indices into
//! [`AxTree::nodes`], which is always in pre-order DFS order.

use std::collections::HashMap;

use gudea_dom::NodeId;
use gudea_layout::Rect;

/// Stable identifier of one [`AxNode`] inside an [`AxTree`].
///
/// The `u32` is an index into `AxTree::nodes`; it is only meaningful for the
/// tree that produced it. [`AxNodeId::from_index`] exists to build
/// deliberately unknown ids in tests and host bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AxNodeId(pub(crate) u32);

impl AxNodeId {
    /// Builds an id from a raw node index.
    pub fn from_index(index: u32) -> Self {
        AxNodeId(index)
    }

    /// Numeric index of this id in `AxTree::nodes`.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl core::fmt::Display for AxNodeId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "a{}", self.0)
    }
}

/// The semantic role of an accessibility node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AxRole {
    /// The document itself (the DOM document node).
    Document,
    /// Heading with an explicit level (`h1`..`h6`, or `aria-level`).
    Heading(u8),
    Paragraph,
    Link,
    Button,
    /// Single-line or multi-line text entry (`input`, `textarea`, `textbox`).
    TextBox,
    CheckBox,
    Radio,
    List,
    ListItem,
    Table,
    TableRow,
    TableCell,
    Image,
    /// Any element with no more specific role.
    Generic,
}

impl AxRole {
    /// Whether an accessible name is normally taken from descendant text.
    ///
    /// Containers such as `Document`, `List` and `Table` return `false` so a
    /// parent does not accidentally absorb all of its descendants' text.
    pub fn name_from_content(self) -> bool {
        matches!(
            self,
            AxRole::Heading(_)
                | AxRole::Paragraph
                | AxRole::Link
                | AxRole::Button
                | AxRole::ListItem
                | AxRole::TableCell
        )
    }
}

/// Boolean accessibility state flags.
///
/// [`build_tree`](crate::build_tree) omits hidden subtrees entirely, so
/// `hidden` is always `false` for trees it produces; the flag is part of the
/// data model for callers that construct or update trees incrementally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AxState {
    pub focusable: bool,
    pub checked: bool,
    pub disabled: bool,
    pub expanded: bool,
    pub hidden: bool,
    pub required: bool,
    pub pressed: bool,
}

impl AxState {
    /// `true` when no flag is set.
    pub fn is_empty(self) -> bool {
        !self.focusable
            && !self.checked
            && !self.disabled
            && !self.expanded
            && !self.hidden
            && !self.required
            && !self.pressed
    }
}

/// One node of the accessibility tree.
#[derive(Debug, Clone, PartialEq)]
pub struct AxNode {
    pub id: AxNodeId,
    pub role: AxRole,
    pub name: String,
    pub description: String,
    pub state: AxState,
    /// Absolute border box in CSS pixels, when a layout was supplied.
    pub bounds: Option<Rect>,
    pub parent: Option<AxNodeId>,
    pub children: Vec<AxNodeId>,
}

/// An accessibility tree built from a DOM document.
///
/// `nodes` is always ordered by pre-order DFS traversal from `root`, which is
/// the same order returned by [`flatten`](crate::flatten). `by_node` is an
/// internal reverse index used by [`AxTree::find_by_node`].
#[derive(Debug, Clone, PartialEq)]
pub struct AxTree {
    nodes: Vec<AxNode>,
    by_node: HashMap<NodeId, AxNodeId>,
    root: AxNodeId,
}

impl AxTree {
    pub(crate) fn new(
        root: AxNodeId,
        nodes: Vec<AxNode>,
        by_node: HashMap<NodeId, AxNodeId>,
    ) -> Self {
        AxTree {
            nodes,
            by_node,
            root,
        }
    }

    /// Id of the document node, always the first node in the tree.
    pub fn root(&self) -> AxNodeId {
        self.root
    }

    /// Looks up a node by its accessibility id.
    pub fn get(&self, id: AxNodeId) -> Option<&AxNode> {
        self.nodes.get(id.index())
    }

    /// All nodes in deterministic pre-order DFS order.
    pub fn nodes(&self) -> &[AxNode] {
        &self.nodes
    }

    /// Number of nodes in the tree.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// `true` when the tree has no nodes. Trees built by
    /// [`build_tree`](crate::build_tree) always contain at least the document
    /// node.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Accessibility id of the node built from DOM node `node`, if any.
    ///
    /// Returns `None` for text/comment nodes, hidden nodes, unknown ids and
    /// nodes outside the laid-out subtree when a layout was supplied.
    pub fn find_by_node(&self, node: NodeId) -> Option<AxNodeId> {
        self.by_node.get(&node).copied()
    }

    /// Convenience wrapper returning the node itself instead of its id.
    pub fn find_node(&self, node: NodeId) -> Option<&AxNode> {
        self.get(self.find_by_node(node)?)
    }

    /// Crate-internal view of the DOM-to-accessibility reverse index.
    ///
    /// Used by the diff/action core to derive stable node keys; exposed only
    /// within the crate because the index is an implementation detail of the
    /// tree's current build (see [`AxTree::find_by_node`] for the public
    /// one-way lookup).
    pub(crate) fn dom_map(&self) -> &HashMap<NodeId, AxNodeId> {
        &self.by_node
    }

    /// Node ids in deterministic pre-order DFS order.
    pub fn flatten(&self) -> Vec<AxNodeId> {
        crate::query::flatten(self)
    }

    /// Compact indented text rendering of the whole tree.
    pub fn to_text_tree(&self) -> String {
        crate::query::to_text_tree(self)
    }
}
