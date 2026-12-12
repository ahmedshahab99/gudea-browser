//! The DOM document: node arena plus tree mutation.

use crate::error::DomError;
use crate::mutation::{
    MutationObserverOptions, MutationRecord, ObserverEntry, ObserverId, ObserverRegistry,
};
use crate::node::{Attribute, Namespace, Node, NodeData, NodeId};
use crate::walk::DomWalk;

/// An independent DOM document backed by a node arena.
///
/// Every node is allocated inside `nodes` and addressed by [`NodeId`]. The
/// document node ([`Document::root`]) is always node `#0`.
#[derive(Debug)]
pub struct Document {
    pub(crate) nodes: Vec<Node>,
    pub(crate) root: NodeId,
    /// Mutation observers and their shared, explicitly drained record queue.
    pub(crate) observers: ObserverRegistry,
}

impl Document {
    /// Creates a new, empty document.
    ///
    /// The document contains exactly one node — the document node — and no
    /// children.
    pub fn new() -> Self {
        let root_node = Node {
            data: NodeData::Document,
            parent: None,
            children: Vec::new(),
            template_contents: None,
        };
        Document {
            nodes: vec![root_node],
            root: NodeId(0),
            observers: ObserverRegistry::default(),
        }
    }

    /// Returns the document node id.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Returns the node with the given id, if it exists in this document.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.index())
    }

    /// Returns the payload of the given node.
    pub fn data(&self, id: NodeId) -> Option<&NodeData> {
        self.nodes.get(id.index()).map(|n| &n.data)
    }

    /// Returns the parent of the given node, if any.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(id.index()).and_then(|n| n.parent)
    }

    /// Returns the children of the given node.
    ///
    /// Returns an empty slice for unknown nodes and leaves.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.nodes
            .get(id.index())
            .map(|n| n.children.as_slice())
            .unwrap_or(&[])
    }

    /// Returns the number of children of the given node.
    pub fn child_count(&self, id: NodeId) -> usize {
        self.children(id).len()
    }

    /// Returns `true` if the node exists in this document.
    pub fn contains(&self, id: NodeId) -> bool {
        id.index() < self.nodes.len()
    }

    /// Creates a detached element node with the given tag name in the HTML
    /// namespace.
    ///
    /// The name is stored verbatim; HTML parsing is responsible for the
    /// ASCII lowercasing that HTML documents require. Use
    /// [`Document::create_element_ns`] for foreign (SVG/MathML) elements.
    pub fn create_element(&mut self, tag_name: &str) -> NodeId {
        self.create_element_ns(tag_name, Namespace::Html)
    }

    /// Creates a detached element node with the given tag name and namespace.
    ///
    /// Foreign tag names are stored exactly as adjusted by the HTML parser
    /// (for example `viewBox`-style camel case is already baked into the tag
    /// and attribute names), so this method stores `tag_name` verbatim.
    pub fn create_element_ns(&mut self, tag_name: &str, namespace: Namespace) -> NodeId {
        self.alloc(NodeData::Element {
            tag_name: tag_name.to_string(),
            attributes: Vec::new(),
            namespace,
        })
    }

    /// Returns the namespace of `id`, or [`Namespace::Html`] for non-elements
    /// and unknown nodes.
    pub fn namespace(&self, id: NodeId) -> Namespace {
        self.data(id)
            .and_then(NodeData::namespace)
            .unwrap_or(Namespace::Html)
    }

    /// Overwrites the namespace of an element node.
    ///
    /// Returns [`DomError::NotAnElement`] for non-elements and
    /// [`DomError::UnknownNode`] for unknown nodes.
    pub fn set_namespace(&mut self, id: NodeId, namespace: Namespace) -> Result<(), DomError> {
        match self.nodes.get_mut(id.index()) {
            None => Err(DomError::UnknownNode(id)),
            Some(node) => match &mut node.data {
                NodeData::Element {
                    namespace: slot, ..
                } => {
                    *slot = namespace;
                    Ok(())
                }
                _ => Err(DomError::NotAnElement(id)),
            },
        }
    }

    /// Creates a detached text node.
    pub fn create_text(&mut self, data: &str) -> NodeId {
        self.alloc(NodeData::Text(data.to_string()))
    }

    /// Creates a detached comment node.
    pub fn create_comment(&mut self, data: &str) -> NodeId {
        self.alloc(NodeData::Comment(data.to_string()))
    }

    /// Creates a detached doctype node.
    pub fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        self.alloc(NodeData::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    /// Creates a detached document-fragment container node.
    ///
    /// This is the node type used as a `<template>` element's content owner
    /// (see [`Document::template_contents`]).
    pub fn create_document_fragment(&mut self) -> NodeId {
        self.alloc(NodeData::DocumentFragment)
    }

    /// Returns the content fragment of a `<template>` element, creating it on
    /// first use.
    ///
    /// Following the HTML standard, a template element's children are stored
    /// in a separate document fragment (`HTMLTemplateElement.content`) rather
    /// than under the element itself. The fragment is a detached container
    /// node (no parent, never linked into the tree) remembered on the template
    /// node; the template element itself has no children.
    ///
    /// Returns `None` for non-elements and for elements whose tag name is not
    /// `template`.
    pub fn template_contents(&mut self, id: NodeId) -> Option<NodeId> {
        match self.data(id) {
            Some(NodeData::Element {
                tag_name,
                namespace,
                ..
            }) if tag_name == "template" && *namespace == Namespace::Html => {}
            _ => return None,
        }
        if let Some(existing) = self.nodes[id.index()].template_contents {
            return Some(existing);
        }
        let fragment = self.create_document_fragment();
        self.nodes[id.index()].template_contents = Some(fragment);
        Some(fragment)
    }

    /// Read-only variant of [`Document::template_contents`]: returns the
    /// template contents fragment if one was already created.
    pub fn template_contents_of(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(id.index()).and_then(|n| n.template_contents)
    }

    /// Appends `child` as the last child of `parent`.
    ///
    /// If `child` already has a parent it is moved. Fails with
    /// [`DomError::WouldCreateCycle`] if `child` is `parent` or an ancestor of
    /// `parent`.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), DomError> {
        self.insert_before(parent, child, None)
    }

    /// Inserts `child` before `reference` under `parent`.
    ///
    /// With `reference` equal to `None` this appends `child`. With `reference`
    /// equal to `Some(child)` this is a no-op. If `child` already has a parent
    /// it is moved first.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> Result<(), DomError> {
        if !self.contains(parent) {
            return Err(DomError::UnknownNode(parent));
        }
        if !self.contains(child) {
            return Err(DomError::UnknownNode(child));
        }
        if let Some(r) = reference {
            if !self.contains(r) {
                return Err(DomError::UnknownNode(r));
            }
            if self.parent(r) != Some(parent) {
                return Err(DomError::NotAChild { parent, child: r });
            }
        }
        if parent == child {
            return Err(DomError::WouldCreateCycle { parent, child });
        }
        // `child` must not be an ancestor of `parent`.
        let mut cursor = self.parent(parent);
        while let Some(id) = cursor {
            if id == child {
                return Err(DomError::WouldCreateCycle { parent, child });
            }
            cursor = self.parent(id);
        }
        if reference == Some(child) {
            return Ok(());
        }

        // Move `child` out of its current parent, then insert under `parent`.
        // (`child` was validated above, so detach cannot fail.)
        let _ = self.detach(child);
        let index = match reference {
            Some(r) => self.nodes[parent.index()]
                .children
                .iter()
                .position(|&c| c == r)
                .expect("reference validated as a child of parent"),
            None => self.nodes[parent.index()].children.len(),
        };
        self.nodes[parent.index()].children.insert(index, child);
        self.nodes[child.index()].parent = Some(parent);
        self.record_child_list(parent, &[child], &[]);
        Ok(())
    }

    /// Removes `child` from `parent`.
    ///
    /// The removed node keeps its own subtree and becomes detached.
    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), DomError> {
        if !self.contains(parent) {
            return Err(DomError::UnknownNode(parent));
        }
        if !self.contains(child) {
            return Err(DomError::UnknownNode(child));
        }
        if self.parent(child) != Some(parent) {
            return Err(DomError::NotAChild { parent, child });
        }
        // (`child` was validated above, so detach cannot fail.)
        let _ = self.detach(child);
        Ok(())
    }

    /// Detaches a node from its parent, if it has one.
    ///
    /// Idempotent: detaching an already-detached node is a no-op.
    pub fn detach(&mut self, id: NodeId) -> Result<(), DomError> {
        if !self.contains(id) {
            return Err(DomError::UnknownNode(id));
        }
        if let Some(parent) = self.nodes[id.index()].parent {
            let siblings = &mut self.nodes[parent.index()].children;
            if let Some(pos) = siblings.iter().position(|&c| c == id) {
                siblings.remove(pos);
            }
            self.nodes[id.index()].parent = None;
            self.record_child_list(parent, &[], &[id]);
        }
        Ok(())
    }

    /// Returns the tag name of an element node.
    pub fn tag_name(&self, id: NodeId) -> Option<&str> {
        match self.data(id) {
            Some(NodeData::Element { tag_name, .. }) => Some(tag_name.as_str()),
            _ => None,
        }
    }

    /// Returns the value of an attribute, matched ASCII case-insensitively.
    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&str> {
        match self.data(id) {
            Some(NodeData::Element { attributes, .. }) => attributes
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(name))
                .map(|a| a.value.as_str()),
            _ => None,
        }
    }

    /// Returns the attribute list of an element node.
    ///
    /// Returns an empty slice for non-elements.
    pub fn attributes(&self, id: NodeId) -> &[Attribute] {
        match self.data(id) {
            Some(NodeData::Element { attributes, .. }) => attributes.as_slice(),
            _ => &[],
        }
    }

    /// Sets an attribute, replacing any existing attribute with the same name
    /// (matched ASCII case-insensitively).
    pub fn set_attribute(&mut self, id: NodeId, name: &str, value: &str) -> Result<(), DomError> {
        validate_attribute_name(name)?;
        let old_value = match self.data(id) {
            Some(NodeData::Element { .. }) => self.attribute(id, name).map(str::to_string),
            Some(_) => return Err(DomError::NotAnElement(id)),
            None => return Err(DomError::UnknownNode(id)),
        };
        {
            let node = self
                .nodes
                .get_mut(id.index())
                .ok_or(DomError::UnknownNode(id))?;
            match &mut node.data {
                NodeData::Element { attributes, .. } => {
                    if let Some(existing) = attributes
                        .iter_mut()
                        .find(|a| a.name.eq_ignore_ascii_case(name))
                    {
                        existing.value = value.to_string();
                    } else {
                        attributes.push(Attribute {
                            name: name.to_string(),
                            value: value.to_string(),
                        });
                    }
                }
                _ => return Err(DomError::NotAnElement(id)),
            }
        }
        self.record_attribute(id, name, old_value);
        Ok(())
    }

    /// Removes an attribute (matched ASCII case-insensitively).
    pub fn remove_attribute(&mut self, id: NodeId, name: &str) -> Result<(), DomError> {
        let old_value = match self.data(id) {
            Some(NodeData::Element { .. }) => self.attribute(id, name).map(str::to_string),
            Some(_) => return Err(DomError::NotAnElement(id)),
            None => return Err(DomError::UnknownNode(id)),
        };
        {
            let node = self
                .nodes
                .get_mut(id.index())
                .ok_or(DomError::UnknownNode(id))?;
            match &mut node.data {
                NodeData::Element { attributes, .. } => {
                    attributes.retain(|a| !a.name.eq_ignore_ascii_case(name));
                }
                _ => return Err(DomError::NotAnElement(id)),
            }
        }
        // The DOM queues no record when the attribute did not exist.
        if let Some(old) = old_value {
            self.record_attribute(id, name, Some(old));
        }
        Ok(())
    }

    /// Returns `true` if the element's `class` attribute contains `class`.
    pub fn has_class(&self, id: NodeId, class: &str) -> bool {
        self.attribute(id, "class")
            .map(|v| v.split_whitespace().any(|c| c == class))
            .unwrap_or(false)
    }

    /// Appends text to `parent`, merging with an adjacent trailing text node.
    pub fn append_text(&mut self, parent: NodeId, text: &str) -> Result<(), DomError> {
        if text.is_empty() {
            return Ok(());
        }
        if !self.contains(parent) {
            return Err(DomError::UnknownNode(parent));
        }
        let last_child = self.nodes[parent.index()].children.last().copied();
        if let Some(last) = last_child {
            if let Some(NodeData::Text(existing)) = self.data(last) {
                let merged = format!("{existing}{text}");
                return self.set_text_data(last, &merged);
            }
        }
        let text_node = self.create_text(text);
        self.append_child(parent, text_node)
    }

    /// Returns the concatenated text of a node.
    ///
    /// For text and comment nodes this is the node's own data. For elements
    /// and the document node it is the concatenation of all descendant text
    /// nodes (comments do not contribute).
    pub fn text_content(&self, id: NodeId) -> String {
        match self.data(id) {
            Some(NodeData::Text(s)) | Some(NodeData::Comment(s)) => s.clone(),
            Some(_) => self
                .walk(id)
                .filter_map(|n| match self.data(n) {
                    Some(NodeData::Text(s)) => Some(s.as_str()),
                    _ => None,
                })
                .collect(),
            None => String::new(),
        }
    }

    /// Returns a pre-order iterator over the subtree rooted at `id`.
    pub fn walk(&self, id: NodeId) -> DomWalk<'_> {
        DomWalk::new(self, id)
    }

    /// Serializes the subtree rooted at `id` as HTML.
    pub fn serialize(&self, id: NodeId) -> String {
        let mut out = String::new();
        crate::serialize::serialize_node(self, id, &mut out, None, false, 0);
        out
    }

    /// Serializes the subtree rooted at `id` as indented HTML for debugging.
    ///
    /// This is a debug rendering: whitespace-only text nodes are omitted and
    /// line breaks are inserted. Use [`Document::serialize`] for canonical
    /// output.
    pub fn serialize_pretty(&self, id: NodeId) -> String {
        let mut out = String::new();
        crate::serialize::serialize_node(self, id, &mut out, None, true, 0);
        out
    }

    // --- Character data -------------------------------------------------

    /// Returns the character data of a text or comment node, if any.
    pub fn text_data(&self, id: NodeId) -> Option<&str> {
        match self.data(id) {
            Some(NodeData::Text(s)) | Some(NodeData::Comment(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Replaces the character data of a text or comment node.
    ///
    /// Queues a `CharacterData` mutation record for every observer that
    /// matches. The previous data is included when the observer requested
    /// `character_data_old_value`.
    pub fn set_text_data(&mut self, id: NodeId, data: &str) -> Result<(), DomError> {
        let old = match self.data(id) {
            Some(NodeData::Text(s)) | Some(NodeData::Comment(s)) => s.clone(),
            Some(_) => return Err(DomError::NotCharacterData(id)),
            None => return Err(DomError::UnknownNode(id)),
        };
        match &mut self.nodes[id.index()].data {
            NodeData::Text(s) | NodeData::Comment(s) => *s = data.to_string(),
            _ => return Err(DomError::NotCharacterData(id)),
        }
        self.record_character_data(id, old);
        Ok(())
    }

    // --- Mutation observers ---------------------------------------------

    /// Registers a mutation observer on `target`.
    ///
    /// Returns an [`ObserverId`] used by [`Document::disconnect_observer`]
    /// and carried by every queued [`MutationRecord`]. Fails if `target` does
    /// not exist.
    pub fn observe(
        &mut self,
        target: NodeId,
        options: MutationObserverOptions,
    ) -> Result<ObserverId, DomError> {
        if !self.contains(target) {
            return Err(DomError::UnknownNode(target));
        }
        let id = ObserverId(self.observers.next_id);
        self.observers.next_id += 1;
        self.observers.observers.push(ObserverEntry {
            id,
            target,
            options,
        });
        Ok(id)
    }

    /// Removes an observer registration. Returns `true` if it existed.
    ///
    /// Records already queued by that observer remain in the queue until the
    /// next [`Document::take_records`] / [`Document::deliver`]; this mirrors
    /// the DOM, where `disconnect()` does not retroactively drop records.
    pub fn disconnect_observer(&mut self, id: ObserverId) -> bool {
        match self.observers.observers.iter().position(|o| o.id == id) {
            Some(pos) => {
                self.observers.observers.remove(pos);
                true
            }
            None => false,
        }
    }

    /// Number of currently registered observers.
    pub fn observer_count(&self) -> usize {
        self.observers.observers.len()
    }

    /// Number of records currently waiting in the queue.
    pub fn pending_record_count(&self) -> usize {
        self.observers.queue.len()
    }

    /// Drains and returns all queued records in mutation order.
    ///
    /// This is the explicit "microtask checkpoint": nothing is delivered
    /// until the host calls this (or [`Document::deliver`]).
    pub fn take_records(&mut self) -> Vec<MutationRecord> {
        core::mem::take(&mut self.observers.queue)
    }

    /// Alias of [`Document::take_records`] with microtask-checkpoint wording.
    ///
    /// Both methods drain the queue; calling either yields the same records.
    pub fn deliver(&mut self) -> Vec<MutationRecord> {
        self.take_records()
    }

    /// Discards queued records without delivering them.
    pub fn clear_records(&mut self) {
        self.observers.queue.clear();
    }

    // --- Record production (internal) -----------------------------------

    /// Whether `node` is `ancestor` or lies below it in the tree.
    fn is_descendant_or_self(&self, ancestor: NodeId, node: NodeId) -> bool {
        let mut cursor = Some(node);
        while let Some(id) = cursor {
            if id == ancestor {
                return true;
            }
            cursor = self.parent(id);
        }
        false
    }

    /// Whether an observer targeting `observer_target` observes `node`.
    fn is_observed(&self, observer_target: NodeId, node: NodeId, subtree: bool) -> bool {
        if subtree {
            self.is_descendant_or_self(observer_target, node)
        } else {
            observer_target == node
        }
    }

    fn record_child_list(&mut self, target: NodeId, added: &[NodeId], removed: &[NodeId]) {
        let ids: Vec<ObserverId> = self
            .observers
            .observers
            .iter()
            .filter(|o| {
                o.options.child_list && self.is_observed(o.target, target, o.options.subtree)
            })
            .map(|o| o.id)
            .collect();
        for id in ids {
            self.observers
                .queue
                .push(MutationRecord::child_list(id, target, added, removed));
        }
    }

    fn record_attribute(&mut self, target: NodeId, name: &str, old_value: Option<String>) {
        let matches: Vec<(ObserverId, bool)> = self
            .observers
            .observers
            .iter()
            .filter(|o| {
                if !o.options.attributes {
                    return false;
                }
                if let Some(filter) = &o.options.attribute_filter {
                    if !filter.iter().any(|f| f.eq_ignore_ascii_case(name)) {
                        return false;
                    }
                }
                self.is_observed(o.target, target, o.options.subtree)
            })
            .map(|o| (o.id, o.options.attribute_old_value))
            .collect();
        for (id, include_old) in matches {
            self.observers.queue.push(MutationRecord::attributes(
                id,
                target,
                name,
                if include_old { old_value.clone() } else { None },
            ));
        }
    }

    fn record_character_data(&mut self, target: NodeId, old_value: String) {
        let matches: Vec<(ObserverId, bool)> = self
            .observers
            .observers
            .iter()
            .filter(|o| {
                o.options.character_data && self.is_observed(o.target, target, o.options.subtree)
            })
            .map(|o| (o.id, o.options.character_data_old_value))
            .collect();
        for (id, include_old) in matches {
            self.observers.queue.push(MutationRecord::character_data(
                id,
                target,
                if include_old {
                    Some(old_value.clone())
                } else {
                    None
                },
            ));
        }
    }

    fn alloc(&mut self, data: NodeData) -> NodeId {
        let id = u32::try_from(self.nodes.len()).expect("DOM node arena overflow");
        self.nodes.push(Node {
            data,
            parent: None,
            children: Vec::new(),
            template_contents: None,
        });
        NodeId(id)
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

fn validate_attribute_name(name: &str) -> Result<(), DomError> {
    if name.is_empty()
        || name
            .chars()
            .any(|c| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '='))
    {
        return Err(DomError::InvalidAttributeName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_document_has_single_document_node() {
        let doc = Document::new();
        assert_eq!(doc.root(), NodeId(0));
        assert!(matches!(doc.data(doc.root()), Some(NodeData::Document)));
        assert_eq!(doc.child_count(doc.root()), 0);
        assert_eq!(doc.parent(doc.root()), None);
    }

    #[test]
    fn append_child_builds_tree() {
        let mut doc = Document::new();
        let root = doc.root();
        let div = doc.create_element("div");
        doc.append_child(root, div).unwrap();
        assert_eq!(doc.parent(div), Some(root));
        assert_eq!(doc.children(root), &[div]);
        assert_eq!(doc.tag_name(div), Some("div"));
    }

    #[test]
    fn insert_before_orders_children() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = doc.create_element("a");
        let b = doc.create_element("b");
        let c = doc.create_element("c");
        doc.append_child(root, a).unwrap();
        doc.append_child(root, c).unwrap();
        doc.insert_before(root, b, Some(c)).unwrap();
        assert_eq!(doc.children(root), &[a, b, c]);
    }

    #[test]
    fn moving_node_detaches_from_old_parent() {
        let mut doc = Document::new();
        let root = doc.root();
        let p1 = doc.create_element("p1");
        let p2 = doc.create_element("p2");
        let child = doc.create_text("x");
        doc.append_child(root, p1).unwrap();
        doc.append_child(root, p2).unwrap();
        doc.append_child(p1, child).unwrap();
        doc.append_child(p2, child).unwrap();
        assert_eq!(doc.children(p1), &[] as &[NodeId]);
        assert_eq!(doc.children(p2), &[child]);
        assert_eq!(doc.parent(child), Some(p2));
    }

    #[test]
    fn cycle_rejection() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = doc.create_element("a");
        let b = doc.create_element("b");
        doc.append_child(root, a).unwrap();
        doc.append_child(a, b).unwrap();
        // Self-insertion and ancestor insertion must fail.
        assert!(matches!(
            doc.append_child(a, a),
            Err(DomError::WouldCreateCycle { .. })
        ));
        assert!(matches!(
            doc.append_child(b, a),
            Err(DomError::WouldCreateCycle { .. })
        ));
        assert!(matches!(
            doc.append_child(b, root),
            Err(DomError::WouldCreateCycle { .. })
        ));
    }

    #[test]
    fn remove_child_and_detach() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = doc.create_element("a");
        doc.append_child(root, a).unwrap();
        doc.remove_child(root, a).unwrap();
        assert_eq!(doc.parent(a), None);
        assert_eq!(doc.children(root), &[] as &[NodeId]);
        // Removing again fails; detaching again is a no-op.
        assert!(doc.remove_child(root, a).is_err());
        assert!(doc.detach(a).is_ok());
    }

    #[test]
    fn attribute_operations() {
        let mut doc = Document::new();
        let el = doc.create_element("input");
        doc.set_attribute(el, "type", "text").unwrap();
        doc.set_attribute(el, "value", "one").unwrap();
        assert_eq!(doc.attribute(el, "type"), Some("text"));
        assert_eq!(doc.attribute(el, "VALUE"), Some("one"));
        doc.set_attribute(el, "Value", "two").unwrap();
        assert_eq!(doc.attributes(el).len(), 2);
        assert_eq!(doc.attribute(el, "value"), Some("two"));
        doc.remove_attribute(el, "VALUE").unwrap();
        assert_eq!(doc.attribute(el, "value"), None);
        // Non-elements reject attribute operations.
        let text = doc.create_text("t");
        assert!(matches!(
            doc.set_attribute(text, "x", "y"),
            Err(DomError::NotAnElement(_))
        ));
    }

    #[test]
    fn invalid_attribute_names_rejected() {
        let mut doc = Document::new();
        let el = doc.create_element("div");
        assert!(matches!(
            doc.set_attribute(el, "has space", "v"),
            Err(DomError::InvalidAttributeName(_))
        ));
        assert!(doc.set_attribute(el, "", "v").is_err());
        assert!(doc.set_attribute(el, "a=b", "v").is_err());
    }

    #[test]
    fn has_class_matches_whitespace_separated_tokens() {
        let mut doc = Document::new();
        let el = doc.create_element("div");
        doc.set_attribute(el, "class", "  alpha beta\tgamma ")
            .unwrap();
        assert!(doc.has_class(el, "beta"));
        assert!(!doc.has_class(el, "alph"));
        assert!(!doc.has_class(el, "delta"));
    }

    #[test]
    fn append_text_merges_adjacent_text() {
        let mut doc = Document::new();
        let el = doc.create_element("p");
        doc.append_text(el, "Hello ").unwrap();
        doc.append_text(el, "world").unwrap();
        assert_eq!(doc.child_count(el), 1);
        assert_eq!(doc.text_content(el), "Hello world");
    }

    #[test]
    fn text_content_ignores_comments_under_elements() {
        let mut doc = Document::new();
        let root = doc.root();
        let el = doc.create_element("div");
        doc.append_child(root, el).unwrap();
        doc.append_text(el, "a").unwrap();
        let comment = doc.create_comment("hidden");
        doc.append_child(el, comment).unwrap();
        doc.append_text(el, "b").unwrap();
        assert_eq!(doc.text_content(el), "ab");
        // A comment queried directly yields its own data.
        assert_eq!(doc.text_content(comment), "hidden");
    }

    #[test]
    fn unknown_nodes_are_reported() {
        let mut doc = Document::new();
        let ghost = NodeId(42);
        assert!(matches!(
            doc.append_child(doc.root(), ghost),
            Err(DomError::UnknownNode(_))
        ));
        assert!(matches!(doc.detach(ghost), Err(DomError::UnknownNode(_))));
        assert_eq!(doc.text_content(ghost), "");
        assert!(doc.get(ghost).is_none());
    }
}
