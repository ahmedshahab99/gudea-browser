//! DOM node data model.

/// Stable identifier for a node inside a [`crate::Document`].
///
/// Ids are indices into the document's node arena. An id is only meaningful
/// for the document that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) u32);

impl NodeId {
    /// Builds an id from a raw arena index.
    ///
    /// The id is only meaningful for a document whose arena is at least
    /// `index + 1` nodes long; this is mainly useful for constructing
    /// deliberately unknown ids in tests and host bindings.
    pub fn from_index(index: u32) -> Self {
        NodeId(index)
    }

    /// Numeric index of this id in the document's node arena.
    ///
    /// Useful for debugging and deterministic test output.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl core::fmt::Display for NodeId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// An element attribute (name/value pair).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

/// The payload of a DOM node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    /// The document node itself (one per [`crate::Document`]).
    Document,
    /// A document type declaration: `<!DOCTYPE name PUBLIC "pub" "sys">`.
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    /// An element with a tag name and an ordered attribute list.
    Element {
        tag_name: String,
        attributes: Vec<Attribute>,
    },
    /// A text node.
    Text(String),
    /// A comment node.
    Comment(String),
}

impl NodeData {
    /// Returns `true` for element nodes.
    pub fn is_element(&self) -> bool {
        matches!(self, NodeData::Element { .. })
    }

    /// Returns `true` for text nodes.
    pub fn is_text(&self) -> bool {
        matches!(self, NodeData::Text(_))
    }

    /// Returns `true` for comment nodes.
    pub fn is_comment(&self) -> bool {
        matches!(self, NodeData::Comment(_))
    }
}

/// A single DOM node: its payload plus tree links.
///
/// Nodes are stored in the [`crate::Document`] arena; `parent` and `children`
/// are [`NodeId`] indices into that arena.
#[derive(Debug, Clone)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
}
