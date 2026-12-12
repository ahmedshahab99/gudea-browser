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

/// The namespace an element belongs to.
///
/// HTML documents create elements in the HTML namespace by default. The HTML
/// parser switches to the SVG or MathML namespace for foreign content
/// (`<svg>`, `<math>` and their descendants) and records that choice here as
/// data on the element node. This is a deliberately small model: only the
/// three namespaces the parser can actually produce are represented. There is
/// no attribute-namespace model; adjusted foreign attribute names (such as
/// `xlink:href`) are stored verbatim in the element's attribute list.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Namespace {
    /// The HTML namespace (`http://www.w3.org/1999/xhtml`).
    #[default]
    Html,
    /// The SVG namespace (`http://www.w3.org/2000/svg`).
    Svg,
    /// The MathML namespace (`http://www.w3.org/1998/Math/MathML`).
    MathMl,
}

impl Namespace {
    /// The canonical namespace URI for this namespace.
    pub fn uri(self) -> &'static str {
        match self {
            Namespace::Html => "http://www.w3.org/1999/xhtml",
            Namespace::Svg => "http://www.w3.org/2000/svg",
            Namespace::MathMl => "http://www.w3.org/1998/Math/MathML",
        }
    }

    /// Whether this is one of the two foreign namespaces.
    pub fn is_foreign(self) -> bool {
        !matches!(self, Namespace::Html)
    }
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
    /// An element with a tag name, an ordered attribute list and the namespace
    /// it was created in. `namespace` is additive: HTML-created elements carry
    /// [`Namespace::Html`], so existing code that only reads the tag name and
    /// attributes is unaffected.
    Element {
        tag_name: String,
        attributes: Vec<Attribute>,
        namespace: Namespace,
    },
    /// A text node.
    Text(String),
    /// A comment node.
    Comment(String),
    /// A detached document-fragment container. Used as the owner of a
    /// `<template>` element's contents: the template's children live under
    /// this node instead of under the template element itself, exactly like
    /// the `HTMLTemplateElement.content` document fragment. It is never
    /// inserted into the main tree.
    DocumentFragment,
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

    /// Returns `true` for document-fragment container nodes (the owner of a
    /// `<template>` element's contents).
    pub fn is_document_fragment(&self) -> bool {
        matches!(self, NodeData::DocumentFragment)
    }

    /// Returns the namespace of an element node, or `None` for other nodes.
    pub fn namespace(&self) -> Option<Namespace> {
        match self {
            NodeData::Element { namespace, .. } => Some(*namespace),
            _ => None,
        }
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
    /// The template contents of a `<template>` element (its
    /// `HTMLTemplateElement.content` document fragment), if it has one. The
    /// fragment is deliberately *not* linked into the tree: it has no parent
    /// and the template element has no children, exactly like the DOM where
    /// `template.content` is a separate node.
    pub template_contents: Option<NodeId>,
}
