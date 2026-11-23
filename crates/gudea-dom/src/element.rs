//! A borrowed, document-bound view of an element node.
//!
//! The arena in [`crate::Document`] stores plain [`NodeId`] handles. An
//! [`Element`] bundles such a handle with a reference to its document so that
//! element-level queries which need tree context (form association, textarea
//! content, select options, ancestor disabled state) can be expressed as
//! methods without interior mutability or `unsafe`.

use crate::form::{FormControl, OptionState, ValidationViolation, ValidityConstraints};
use crate::node::NodeData;
use crate::{Attribute, Document, NodeId};

/// A read-only view of one element in a [`Document`].
///
/// The borrow is immutable: all derived data is recomputed on each call, so an
/// [`Element`] never becomes stale with respect to its document (although a
/// mutation that removes the node from the tree changes what the queries
/// return).
#[derive(Debug, Clone, Copy)]
pub struct Element<'a> {
    doc: &'a Document,
    id: NodeId,
}

impl<'a> Element<'a> {
    /// Returns a view when `id` refers to an element node in `doc`.
    pub fn new(doc: &'a Document, id: NodeId) -> Option<Self> {
        match doc.data(id) {
            Some(NodeData::Element { .. }) => Some(Element { doc, id }),
            _ => None,
        }
    }

    /// The arena id of this element.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// The document this view is bound to.
    pub fn document(&self) -> &'a Document {
        self.doc
    }

    /// The element's tag name, stored verbatim by [`Document::create_element`].
    pub fn tag_name(&self) -> &'a str {
        match self.doc.data(self.id) {
            Some(NodeData::Element { tag_name, .. }) => tag_name.as_str(),
            _ => unreachable!("Element only wraps element nodes"),
        }
    }

    /// Returns `true` when the tag name matches ASCII case-insensitively.
    pub fn is(&self, tag_name: &str) -> bool {
        self.tag_name().eq_ignore_ascii_case(tag_name)
    }

    /// Attribute lookup, matched ASCII case-insensitively.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        self.doc.attribute(self.id, name)
    }

    /// Returns `true` when the attribute is present, regardless of its value.
    pub fn has_attribute(&self, name: &str) -> bool {
        self.attribute(name).is_some()
    }

    /// The full ordered attribute list.
    pub fn attributes(&self) -> &'a [Attribute] {
        self.doc.attributes(self.id)
    }

    /// The namespace this element was created in.
    pub fn namespace(&self) -> crate::Namespace {
        self.doc.namespace(self.id)
    }

    /// Parent node, if any.
    pub fn parent(&self) -> Option<NodeId> {
        self.doc.parent(self.id)
    }

    /// Concatenated descendant text (comments excluded), with HTML newline
    /// preprocessing applied: CRLF and lone CR become LF.
    pub fn normalized_text_content(&self) -> String {
        normalize_newlines(&self.doc.text_content(self.id))
    }

    /// Nearest ancestor element with the given tag name, in tree order.
    pub fn nearest_ancestor(&self, tag_name: &str) -> Option<NodeId> {
        let mut cursor = self.doc.parent(self.id);
        while let Some(id) = cursor {
            if self
                .doc
                .tag_name(id)
                .map_or(false, |t| t.eq_ignore_ascii_case(tag_name))
            {
                return Some(id);
            }
            cursor = self.doc.parent(id);
        }
        None
    }

    /// Interprets this element as a form control, if it is one.
    pub fn as_form_control(&self) -> Option<FormControl> {
        crate::form::form_control_from_view(*self)
    }

    /// Interprets this element as an `option` in a `select`/`datalist`.
    pub fn as_option(&self) -> Option<OptionState> {
        if !self.is("option") {
            return None;
        }
        Some(crate::form::option_state(self.doc, self.id))
    }

    /// The parsed constraint-validation attributes of this element.
    pub fn constraints(&self) -> ValidityConstraints {
        ValidityConstraints::from_element(*self)
    }

    /// All data-level constraint violations for this control's current value.
    ///
    /// Returns an empty vector when the element is not a form control or has
    /// no violated constraints. No messages are produced or localized.
    pub fn validate(&self) -> Vec<ValidationViolation> {
        match self.as_form_control() {
            Some(control) => self.constraints().validate(&control.value),
            None => Vec::new(),
        }
    }
}

impl Document {
    /// Returns a document-bound view of `id` when it is an element node.
    pub fn element(&self, id: NodeId) -> Option<Element<'_>> {
        Element::new(self, id)
    }
}

/// HTML input preprocessing for textarea values: CRLF -> LF, lone CR -> LF.
pub(crate) fn normalize_newlines(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}
