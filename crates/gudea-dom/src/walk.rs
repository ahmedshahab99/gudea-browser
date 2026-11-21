//! Tree traversal.

use crate::{Document, NodeId};

/// A pre-order (depth-first) iterator over the subtree rooted at a node.
///
/// Yields the root first, then each descendant in document order. The
/// iterator is read-only: it borrows the document immutably.
#[derive(Debug, Clone)]
pub struct DomWalk<'a> {
    doc: &'a Document,
    stack: Vec<NodeId>,
}

impl<'a> DomWalk<'a> {
    pub(crate) fn new(doc: &'a Document, root: NodeId) -> Self {
        let stack = if doc.get(root).is_some() {
            vec![root]
        } else {
            Vec::new()
        };
        DomWalk { doc, stack }
    }
}

impl Iterator for DomWalk<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let id = self.stack.pop()?;
        // Push children in reverse so they pop in document order.
        for &child in self.doc.children(id).iter().rev() {
            self.stack.push(child);
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;

    #[test]
    fn walk_is_preorder() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = doc.create_element("a");
        let b = doc.create_element("b");
        let t = doc.create_text("x");
        doc.append_child(root, a).unwrap();
        doc.append_child(a, b).unwrap();
        doc.append_child(b, t).unwrap();
        let c = doc.create_element("c");
        doc.append_child(root, c).unwrap();

        let visited: Vec<_> = doc.walk(root).collect();
        assert_eq!(visited, vec![root, a, b, t, c]);
    }

    #[test]
    fn walk_of_unknown_id_is_empty() {
        let doc = Document::new();
        assert_eq!(doc.walk(crate::NodeId(999)).count(), 0);
    }
}
