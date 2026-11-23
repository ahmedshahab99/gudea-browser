//! Queries and text rendering over an [`AxTree`].

use crate::model::{AxNodeId, AxTree};

/// Returns all node ids in deterministic pre-order DFS order.
pub fn flatten(tree: &AxTree) -> Vec<AxNodeId> {
    let mut out = Vec::with_capacity(tree.len());
    collect(tree, tree.root(), &mut out);
    out
}

fn collect(tree: &AxTree, id: AxNodeId, out: &mut Vec<AxNodeId>) {
    out.push(id);
    if let Some(node) = tree.get(id) {
        for &child in &node.children {
            collect(tree, child, out);
        }
    }
}

/// Renders the tree as indented text, one node per line.
///
/// Each line is `role`, followed by the accessible name in quotes when
/// non-empty, then the description as ` - "..."`. Indentation is two spaces
/// per level. The output ends with a newline. This is intended for tests and
/// debugging, not as a platform accessibility format.
pub fn to_text_tree(tree: &AxTree) -> String {
    let mut out = String::new();
    write_node(tree, tree.root(), 0, &mut out);
    out
}

fn write_node(tree: &AxTree, id: AxNodeId, depth: usize, out: &mut String) {
    let Some(node) = tree.get(id) else {
        return;
    };
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str(&format!("{:?}", node.role));
    if !node.name.is_empty() {
        out.push_str(" \"");
        out.push_str(&node.name);
        out.push('"');
    }
    if !node.description.is_empty() {
        out.push_str(" - \"");
        out.push_str(&node.description);
        out.push('"');
    }
    out.push('\n');
    for &child in &node.children {
        write_node(tree, child, depth + 1, out);
    }
}
