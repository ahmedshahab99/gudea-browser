//! Comparison of two [`AxTree`] snapshots: a pure, deterministic diff.
//!
//! [`diff`] compares two already-built trees (typically successive
//! [`build_tree`](crate::build_tree) results from the same document) and
//! reports which nodes were added, removed, or had one or more aspects
//! changed. It performs no platform accessibility call and does not rebuild
//! trees incrementally; it is a data-only comparison core.
//!
//! ## Stable node identity
//!
//! Every change carries an [`AxKey`]:
//!
//! * [`AxKey::Dom`] when the node has a DOM [`NodeId`] in the tree's reverse
//!   index (every node produced by [`build_tree`](crate::build_tree) does).
//!   A DOM id is an arena index inside one [`gudea_dom::Document`], so it is
//!   only comparable between trees built from the same document (lineage):
//!   it survives insertions that shift tree-local [`AxNodeId`]s, but two
//!   unrelated documents reuse the same arena indices.
//! * [`AxKey::Path`] otherwise: the sequence of child indices from the root
//!   (the root itself is the empty path). This fallback exists for trees
//!   constructed without a DOM mapping; identity is then purely positional,
//!   so moving a node looks like a removal plus an addition.
//!
//! ## Ordering
//!
//! The returned vector is deterministic and combined-ordered as follows:
//! first, one pass in pre-order of the **new** tree emitting [`Added`](AxChange::Added)
//! and [`Updated`](AxChange::Updated) entries interleaved in that visit order;
//! then, one pass in pre-order of the **old** tree emitting
//! [`Removed`](AxChange::Removed) entries. Identical trees yield an empty
//! diff.
//!
//! ## What counts as changed
//!
//! For a node present in both trees, [`AxUpdateFlags`] records which aspects
//! differ: role, name, description, state, bounds, and children. Bounds use
//! exact [`Rect`](crate::Rect) equality (no epsilon). Children are compared
//! as an order-sensitive sequence of stable child keys, not tree-local
//! [`AxNodeId`]s, so an insertion elsewhere that merely renumbers ids does
//! not flag the parent. A node's own parent change is not a separate flag;
//! it is reflected in the old and new parents' `children` flags.

use std::collections::{HashMap, HashSet};
use std::fmt;

use gudea_dom::NodeId;

use crate::model::{AxNode, AxNodeId, AxTree};

/// Stable identity of one accessibility node, comparable across two trees.
///
/// See the module documentation for how the two variants are chosen and
/// when each is meaningful.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AxKey {
    /// DOM arena id of the source node (see [`AxTree::find_by_node`]).
    Dom(NodeId),
    /// Child-index path from the root; the root is `Path(vec![])`.
    Path(Vec<usize>),
}

impl AxKey {
    /// The DOM node id, when this key carries one.
    pub fn dom_id(&self) -> Option<NodeId> {
        match self {
            AxKey::Dom(id) => Some(*id),
            AxKey::Path(_) => None,
        }
    }

    /// The child-index path, when this key is positional.
    pub fn path(&self) -> Option<&[usize]> {
        match self {
            AxKey::Dom(_) => None,
            AxKey::Path(path) => Some(path),
        }
    }
}

impl fmt::Display for AxKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AxKey::Dom(id) => write!(f, "dom{id}"),
            AxKey::Path(path) => {
                write!(f, "path[")?;
                for (index, step) in path.iter().enumerate() {
                    if index > 0 {
                        write!(f, "/")?;
                    }
                    write!(f, "{step}")?;
                }
                write!(f, "]")
            }
        }
    }
}

/// Resolves a stable key to the tree-local id of its node in `tree`.
///
/// [`AxKey::Dom`] keys resolve through the tree's DOM reverse index and
/// [`AxKey::Path`] keys by walking child indices from the root. Returns
/// `None` when the key names no node in `tree`.
pub(crate) fn resolve_key(tree: &AxTree, key: &AxKey) -> Option<AxNodeId> {
    match key {
        AxKey::Dom(id) => tree.find_by_node(*id),
        AxKey::Path(path) => {
            let mut current = tree.root();
            tree.get(current)?;
            for &child_index in path {
                let node = tree.get(current)?;
                current = *node.children.get(child_index)?;
            }
            tree.get(current)?;
            Some(current)
        }
    }
}

/// Which aspects of a node changed between the old and new tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AxUpdateFlags {
    /// [`AxNode::role`](crate::AxNode::role) differs.
    pub role: bool,
    /// [`AxNode::name`](crate::AxNode::name) differs.
    pub name: bool,
    /// [`AxNode::description`](crate::AxNode::description) differs.
    pub description: bool,
    /// [`AxNode::state`](crate::AxNode::state) differs.
    pub state: bool,
    /// [`AxNode::bounds`](crate::AxNode::bounds) differs (exact equality).
    pub bounds: bool,
    /// The ordered sequence of stable child keys differs.
    pub children: bool,
}

impl AxUpdateFlags {
    /// `true` when no aspect changed.
    pub fn is_empty(self) -> bool {
        !self.role
            && !self.name
            && !self.description
            && !self.state
            && !self.bounds
            && !self.children
    }
}

/// One entry of the diff between an old and a new [`AxTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxChange {
    /// The key exists only in the new tree.
    Added {
        /// Stable identity of the added node.
        key: AxKey,
    },
    /// The key exists only in the old tree.
    Removed {
        /// Stable identity of the removed node.
        key: AxKey,
    },
    /// The key exists in both trees, but at least one aspect changed.
    Updated {
        /// Stable identity of the updated node.
        key: AxKey,
        /// Which aspects changed.
        changed: AxUpdateFlags,
    },
}

impl AxChange {
    /// Stable identity of the node this change is about.
    pub fn key(&self) -> &AxKey {
        match self {
            AxChange::Added { key } | AxChange::Removed { key } => key,
            AxChange::Updated { key, .. } => key,
        }
    }
}

/// Indexes one tree by stable key for diffing.
struct IndexedTree {
    /// Node ids in pre-order (unreachable nodes, which `build_tree` never
    /// produces, are appended afterwards in `nodes()` order).
    order: Vec<AxNodeId>,
    /// Stable key of each indexed node.
    key_by_node: HashMap<AxNodeId, AxKey>,
    /// First node (in pre-order) holding each stable key.
    node_by_key: HashMap<AxKey, AxNodeId>,
}

fn index_tree(tree: &AxTree) -> IndexedTree {
    // Invert the DOM reverse index once. `build_tree` maps each DOM id to a
    // distinct node, but keep the smallest DOM id per node so the result is
    // deterministic even for a hand-built index with duplicate values
    // (HashMap iteration order is unspecified).
    let mut dom_by_node: HashMap<AxNodeId, NodeId> = HashMap::new();
    for (dom_id, node_id) in tree.dom_map() {
        match dom_by_node.get(node_id) {
            Some(existing) if *existing <= *dom_id => {}
            _ => {
                dom_by_node.insert(*node_id, *dom_id);
            }
        }
    }

    let key_for = |id: AxNodeId, path: &[usize]| match dom_by_node.get(&id) {
        Some(dom_id) => AxKey::Dom(*dom_id),
        None => AxKey::Path(path.to_vec()),
    };

    let mut order = Vec::with_capacity(tree.len());
    let mut key_by_node: HashMap<AxNodeId, AxKey> = HashMap::new();
    let mut node_by_key: HashMap<AxKey, AxNodeId> = HashMap::new();
    let mut visited: HashSet<AxNodeId> = HashSet::new();

    // Iterative pre-order DFS from the root, tracking each node's path.
    // Children are pushed in reverse so they pop in document order. The
    // visited set makes malformed cyclic child lists terminate.
    let mut stack: Vec<(AxNodeId, Vec<usize>)> = Vec::new();
    if tree.get(tree.root()).is_some() {
        stack.push((tree.root(), Vec::new()));
    }
    while let Some((id, path)) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(node) = tree.get(id) else {
            continue;
        };
        let key = key_for(id, &path);
        node_by_key.entry(key.clone()).or_insert(id);
        key_by_node.insert(id, key);
        order.push(id);
        for (child_index, child) in node.children.iter().enumerate().rev() {
            let mut child_path = path.clone();
            child_path.push(child_index);
            stack.push((*child, child_path));
        }
    }

    // Nodes unreachable from the root cannot occur in `build_tree` output.
    // Index them last (in `nodes()` order) rather than dropping them
    // silently; positional keys for such nodes are their own node index.
    for node in tree.nodes() {
        if visited.insert(node.id) {
            let key = key_for(node.id, &[node.id.index()]);
            node_by_key.entry(key.clone()).or_insert(node.id);
            key_by_node.insert(node.id, key);
            order.push(node.id);
        }
    }

    IndexedTree {
        order,
        key_by_node,
        node_by_key,
    }
}

/// Ordered stable keys of `id`'s children, or `None` if any child id does
/// not resolve to an indexed node (only possible in a malformed tree).
fn child_keys(indexed: &IndexedTree, tree: &AxTree, id: AxNodeId) -> Option<Vec<AxKey>> {
    let node = tree.get(id)?;
    let mut out = Vec::with_capacity(node.children.len());
    for child in &node.children {
        out.push(indexed.key_by_node.get(child)?.clone());
    }
    Some(out)
}

fn changed_flags(
    old_tree: &AxTree,
    old_indexed: &IndexedTree,
    old_node: &AxNode,
    new_tree: &AxTree,
    new_indexed: &IndexedTree,
    new_node: &AxNode,
) -> AxUpdateFlags {
    // Children compare as stable-key sequences (order-sensitive). If a
    // child id cannot be keyed (malformed tree), fall back to comparing the
    // raw tree-local child ids.
    let children = match (
        child_keys(old_indexed, old_tree, old_node.id),
        child_keys(new_indexed, new_tree, new_node.id),
    ) {
        (Some(old_children), Some(new_children)) => old_children != new_children,
        _ => old_node.children != new_node.children,
    };
    AxUpdateFlags {
        role: old_node.role != new_node.role,
        name: old_node.name != new_node.name,
        description: old_node.description != new_node.description,
        state: old_node.state != new_node.state,
        bounds: old_node.bounds != new_node.bounds,
        children,
    }
}

/// Computes the deterministic diff from `old` to `new`.
///
/// Ordering: [`Added`](AxChange::Added)/[`Updated`](AxChange::Updated)
/// entries in pre-order of `new`, followed by [`Removed`](AxChange::Removed)
/// entries in pre-order of `old`. Identical trees produce an empty vector.
pub fn diff(old: &AxTree, new: &AxTree) -> Vec<AxChange> {
    let old_indexed = index_tree(old);
    let new_indexed = index_tree(new);

    let mut changes = Vec::new();

    // Pass 1: pre-order of the new tree (Added and Updated interleaved).
    for id in &new_indexed.order {
        let Some(new_node) = new.get(*id) else {
            continue;
        };
        let Some(key) = new_indexed.key_by_node.get(id) else {
            continue;
        };
        match old_indexed.node_by_key.get(key) {
            None => changes.push(AxChange::Added { key: key.clone() }),
            Some(old_id) => {
                let Some(old_node) = old.get(*old_id) else {
                    changes.push(AxChange::Added { key: key.clone() });
                    continue;
                };
                let changed =
                    changed_flags(old, &old_indexed, old_node, new, &new_indexed, new_node);
                if !changed.is_empty() {
                    changes.push(AxChange::Updated {
                        key: key.clone(),
                        changed,
                    });
                }
            }
        }
    }

    // Pass 2: pre-order of the old tree (Removed).
    for id in &old_indexed.order {
        let Some(key) = old_indexed.key_by_node.get(id) else {
            continue;
        };
        if !new_indexed.node_by_key.contains_key(key) {
            changes.push(AxChange::Removed { key: key.clone() });
        }
    }

    changes
}

/// Builds one node for the unit tests below and in the action module.
///
/// The eight parameters bundle what a node literal needs; an options struct
/// would obscure these fixed-shape test fixtures.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn test_node(
    id: u32,
    role: crate::model::AxRole,
    name: &str,
    description: &str,
    state: crate::model::AxState,
    bounds: Option<crate::Rect>,
    parent: Option<AxNodeId>,
    children: Vec<AxNodeId>,
) -> AxNode {
    AxNode {
        id: AxNodeId::from_index(id),
        role,
        name: name.to_string(),
        description: description.to_string(),
        state,
        bounds,
        parent,
        children,
    }
}

/// Assembles a hand-built tree (with an optional DOM index) for unit tests.
#[cfg(test)]
pub(crate) fn test_tree(
    root: AxNodeId,
    nodes: Vec<AxNode>,
    dom_map: &[(NodeId, AxNodeId)],
) -> AxTree {
    AxTree::new(root, nodes, dom_map.iter().copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AxRole, AxState};
    use crate::Rect;

    fn ax(index: u32) -> AxNodeId {
        AxNodeId::from_index(index)
    }

    fn dom(index: u32) -> AxKey {
        AxKey::Dom(NodeId::from_index(index))
    }

    fn updated(key: AxKey, changed: AxUpdateFlags) -> AxChange {
        AxChange::Updated { key, changed }
    }

    const NO_CHANGE: AxUpdateFlags = AxUpdateFlags {
        role: false,
        name: false,
        description: false,
        state: false,
        bounds: false,
        children: false,
    };

    /// Root (index 0) with one paragraph child (index 1), no DOM mapping.
    fn positional_tree(child_name: &str) -> AxTree {
        test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1)],
                ),
                test_node(
                    1,
                    AxRole::Paragraph,
                    child_name,
                    "",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        )
    }

    #[test]
    fn identical_positional_trees_have_empty_diff() {
        let old = positional_tree("Hello");
        let new = positional_tree("Hello");
        assert_eq!(diff(&old, &new), Vec::<AxChange>::new());
        assert!(NO_CHANGE.is_empty());
    }

    #[test]
    fn added_node_flags_parent_children() {
        let old = test_tree(
            ax(0),
            vec![test_node(
                0,
                AxRole::Document,
                "",
                "",
                AxState::default(),
                None,
                None,
                vec![],
            )],
            &[],
        );
        let new = positional_tree("New");
        assert_eq!(
            diff(&old, &new),
            vec![
                updated(
                    AxKey::Path(vec![]),
                    AxUpdateFlags {
                        children: true,
                        ..NO_CHANGE
                    },
                ),
                AxChange::Added {
                    key: AxKey::Path(vec![0]),
                },
            ]
        );
    }

    #[test]
    fn removed_node_comes_after_new_tree_pass() {
        let old = positional_tree("Gone");
        let new = test_tree(
            ax(0),
            vec![test_node(
                0,
                AxRole::Document,
                "",
                "",
                AxState::default(),
                None,
                None,
                vec![],
            )],
            &[],
        );
        assert_eq!(
            diff(&old, &new),
            vec![
                updated(
                    AxKey::Path(vec![]),
                    AxUpdateFlags {
                        children: true,
                        ..NO_CHANGE
                    },
                ),
                AxChange::Removed {
                    key: AxKey::Path(vec![0]),
                },
            ]
        );
    }

    #[test]
    fn name_change_only_flags_name() {
        let old = positional_tree("Before");
        let new = positional_tree("After");
        assert_eq!(
            diff(&old, &new),
            vec![updated(
                AxKey::Path(vec![0]),
                AxUpdateFlags {
                    name: true,
                    ..NO_CHANGE
                },
            )]
        );
    }

    #[test]
    fn description_and_role_changes_flag_their_aspects() {
        let old = positional_tree("Same");
        let new = test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1)],
                ),
                test_node(
                    1,
                    AxRole::Heading(2),
                    "Same",
                    "Now described",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        assert_eq!(
            diff(&old, &new),
            vec![updated(
                AxKey::Path(vec![0]),
                AxUpdateFlags {
                    role: true,
                    description: true,
                    ..NO_CHANGE
                },
            )]
        );
    }

    #[test]
    fn state_change_only_flags_state() {
        let old = positional_tree("Field");
        let disabled = AxState {
            disabled: true,
            ..AxState::default()
        };
        let new = test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1)],
                ),
                test_node(
                    1,
                    AxRole::Paragraph,
                    "Field",
                    "",
                    disabled,
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        assert_eq!(
            diff(&old, &new),
            vec![updated(
                AxKey::Path(vec![0]),
                AxUpdateFlags {
                    state: true,
                    ..NO_CHANGE
                },
            )]
        );
    }

    #[test]
    fn bounds_change_only_flags_bounds() {
        let old = positional_tree("Boxed");
        let new = test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1)],
                ),
                test_node(
                    1,
                    AxRole::Paragraph,
                    "Boxed",
                    "",
                    AxState::default(),
                    Some(Rect::new(10.0, 20.0, 30.0, 40.0)),
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        assert_eq!(
            diff(&old, &new),
            vec![updated(
                AxKey::Path(vec![0]),
                AxUpdateFlags {
                    bounds: true,
                    ..NO_CHANGE
                },
            )]
        );
    }

    #[test]
    fn dom_keys_survive_ax_id_shifts_from_earlier_insertion() {
        // Old: root (DOM 0) -> A (DOM 1) at AxNodeId 1.
        let old = test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1)],
                ),
                test_node(
                    1,
                    AxRole::Paragraph,
                    "A",
                    "",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[
                (NodeId::from_index(0), ax(0)),
                (NodeId::from_index(1), ax(1)),
            ],
        );
        // New: B (DOM 2) inserted before A; A shifts to AxNodeId 2.
        let new = test_tree(
            ax(0),
            vec![
                test_node(
                    0,
                    AxRole::Document,
                    "",
                    "",
                    AxState::default(),
                    None,
                    None,
                    vec![ax(1), ax(2)],
                ),
                test_node(
                    1,
                    AxRole::Paragraph,
                    "B",
                    "",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
                test_node(
                    2,
                    AxRole::Paragraph,
                    "A",
                    "",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[
                (NodeId::from_index(0), ax(0)),
                (NodeId::from_index(2), ax(1)),
                (NodeId::from_index(1), ax(2)),
            ],
        );
        // Only the root's children changed and B was added; A itself is
        // untouched even though its AxNodeId moved from 1 to 2.
        assert_eq!(
            diff(&old, &new),
            vec![
                updated(
                    dom(0),
                    AxUpdateFlags {
                        children: true,
                        ..NO_CHANGE
                    },
                ),
                AxChange::Added { key: dom(2) },
            ]
        );
    }

    #[test]
    fn child_reorder_flags_parent_children_only_in_dom_mode() {
        let make = |root_children: Vec<AxNodeId>| {
            test_tree(
                ax(0),
                vec![
                    test_node(
                        0,
                        AxRole::Document,
                        "",
                        "",
                        AxState::default(),
                        None,
                        None,
                        root_children,
                    ),
                    test_node(
                        1,
                        AxRole::Paragraph,
                        "A",
                        "",
                        AxState::default(),
                        None,
                        Some(ax(0)),
                        vec![],
                    ),
                    test_node(
                        2,
                        AxRole::Paragraph,
                        "B",
                        "",
                        AxState::default(),
                        None,
                        Some(ax(0)),
                        vec![],
                    ),
                ],
                &[
                    (NodeId::from_index(0), ax(0)),
                    (NodeId::from_index(1), ax(1)),
                    (NodeId::from_index(2), ax(2)),
                ],
            )
        };
        let old = make(vec![ax(1), ax(2)]);
        let new = make(vec![ax(2), ax(1)]);
        assert_eq!(
            diff(&old, &new),
            vec![updated(
                dom(0),
                AxUpdateFlags {
                    children: true,
                    ..NO_CHANGE
                },
            )]
        );
    }

    #[test]
    fn key_accessors_and_display_are_stable() {
        assert_eq!(dom(7).dom_id(), Some(NodeId::from_index(7)));
        assert_eq!(dom(7).path(), None);
        let path = AxKey::Path(vec![1, 2]);
        assert_eq!(path.dom_id(), None);
        assert_eq!(path.path(), Some([1usize, 2].as_slice()));
        assert_eq!(dom(7).to_string(), "dom#7");
        assert_eq!(AxKey::Path(vec![]).to_string(), "path[]");
        assert_eq!(path.to_string(), "path[1/2]");

        let added = AxChange::Added { key: dom(7) };
        assert_eq!(added.key(), &dom(7));
    }
}
