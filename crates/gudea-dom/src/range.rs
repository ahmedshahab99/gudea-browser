//! DOM Ranges over the arena.
//!
//! A [`Range`] is a pair of boundary points `(NodeId, offset)`. It is
//! independent of the document (ids are only meaningful for the document
//! that produced them) but every operation that needs tree structure takes
//! a `&Document`.
//!
//! # Coverage
//!
//! - [`Range::new`], [`Range::collapsed`], [`Range::set_start`],
//!   [`Range::set_end`] with boundary normalization (a start after the end
//!   collapses the range, as in the DOM).
//! - [`Range::is_collapsed`], [`Range::common_ancestor`].
//! - [`Range::select_node`], [`Range::select_node_contents`],
//!   [`Range::collapse`].
//! - [`Range::clone_contents`] returns the **ids** of nodes inside the range
//!   in document order (see the simplification below).
//! - [`Range::delete_contents`] mutates the arena safely through the
//!   document's ordinary mutation methods, so mutation observers see the
//!   resulting `childList` / `characterData` records.
//! - [`compare_boundary_points`] exposes the document-order comparison used
//!   internally.
//!
//! # Documented simplifications
//!
//! - Offsets in element/document nodes are **child indices** (0..=child
//!   count). Offsets in text/comment nodes are **Unicode scalar (char)
//!   indices**, not UTF-16 code units. This is an engine-side simplification
//!   and keeps the arena free of surrogate arithmetic.
//! - `clone_contents` cannot produce copies in a fresh arena with the current
//!   allocation API, so it returns the ids of the source nodes that a DOM
//!   clone would cover: every fully contained node plus partially contained
//!   text/comment nodes (as a whole id). Partial character data is *not*
//!   represented in the returned list.
//! - `delete_contents` detaches fully contained nodes (their subtrees go with
//!   them) and removes the selected characters from partially contained
//!   text/comment nodes, detaching them if they become empty. The range value
//!   itself is not modified; construct a new range after a deletion if
//!   further edits are needed.
//! - Re-entrant / live range behavior (ranges updating in response to other
//!   mutations) is not implemented.
//!
//! All code in this module is `std`-only and contains no `unsafe`.

use core::cmp::Ordering;

use crate::error::DomError;
use crate::node::{NodeData, NodeId};
use crate::Document;

/// A single position: a node and an offset into it (child index for
/// containers, char index for text/comment nodes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundaryPoint {
    pub node: NodeId,
    pub offset: usize,
}

/// A DOM range: a start and end [`BoundaryPoint`]. Invariant: `start <= end`
/// in document order (enforced by the constructors and setters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    start: BoundaryPoint,
    end: BoundaryPoint,
}

/// Maximum valid offset for a boundary point in `node`.
fn max_offset(doc: &Document, node: NodeId) -> usize {
    match doc.data(node) {
        Some(NodeData::Document) | Some(NodeData::Element { .. }) => doc.child_count(node),
        Some(NodeData::DocumentFragment) => doc.child_count(node),
        Some(NodeData::Text(s)) | Some(NodeData::Comment(s)) => s.chars().count(),
        Some(NodeData::Doctype { .. }) | None => 0,
    }
}

fn validate_point(doc: &Document, node: NodeId, offset: usize) -> Result<BoundaryPoint, DomError> {
    if !doc.contains(node) {
        return Err(DomError::UnknownNode(node));
    }
    let max = max_offset(doc, node);
    if offset > max {
        return Err(DomError::InvalidOffset { node, offset, max });
    }
    Ok(BoundaryPoint { node, offset })
}

/// Whether `ancestor` is `node` or one of its ancestors.
fn is_ancestor(doc: &Document, ancestor: NodeId, node: NodeId) -> bool {
    let mut cursor = Some(node);
    while let Some(id) = cursor {
        if id == ancestor {
            return true;
        }
        cursor = doc.parent(id);
    }
    false
}

/// The direct child of `ancestor` on the path down to `node`, if `node` is a
/// strict descendant of `ancestor`.
fn child_on_path(doc: &Document, ancestor: NodeId, node: NodeId) -> Option<NodeId> {
    let mut cursor = node;
    while let Some(parent) = doc.parent(cursor) {
        if parent == ancestor {
            return Some(cursor);
        }
        cursor = parent;
    }
    None
}

/// Compares two boundary points in document order.
///
/// If either node does not exist in `doc`, `Equal` is returned (the function
/// never panics). This is the standard "position of boundary point" walk:
/// same node → offset order; one node an ancestor of the other → compare the
/// child index on the path; otherwise → compare child indices below the
/// deepest common ancestor.
pub fn compare_boundary_points(doc: &Document, a: BoundaryPoint, b: BoundaryPoint) -> Ordering {
    if !doc.contains(a.node) || !doc.contains(b.node) {
        return Ordering::Equal;
    }
    if a.node == b.node {
        return a.offset.cmp(&b.offset);
    }
    if is_ancestor(doc, a.node, b.node) {
        let child = match child_on_path(doc, a.node, b.node) {
            Some(c) => c,
            None => return Ordering::Equal,
        };
        let index = match doc.children(a.node).iter().position(|&c| c == child) {
            Some(i) => i,
            None => return Ordering::Equal,
        };
        return match a.offset.cmp(&index) {
            Ordering::Equal => compare_boundary_points(
                doc,
                BoundaryPoint {
                    node: child,
                    offset: 0,
                },
                b,
            ),
            other => other,
        };
    }
    if is_ancestor(doc, b.node, a.node) {
        let child = match child_on_path(doc, b.node, a.node) {
            Some(c) => c,
            None => return Ordering::Equal,
        };
        let index = match doc.children(b.node).iter().position(|&c| c == child) {
            Some(i) => i,
            None => return Ordering::Equal,
        };
        return match b.offset.cmp(&index) {
            Ordering::Equal => compare_boundary_points(
                doc,
                a,
                BoundaryPoint {
                    node: child,
                    offset: 0,
                },
            ),
            other => other.reverse(),
        };
    }

    // Neither is an ancestor of the other: find the deepest common ancestor
    // by walking up from `a` and testing `b`'s ancestor chain.
    let mut a_ancestors = Vec::new();
    let mut cursor = Some(a.node);
    while let Some(id) = cursor {
        a_ancestors.push(id);
        cursor = doc.parent(id);
    }
    let common = {
        let mut cursor = Some(b.node);
        let mut found = None;
        while let Some(id) = cursor {
            if a_ancestors.contains(&id) {
                found = Some(id);
                break;
            }
            cursor = doc.parent(id);
        }
        found
    };
    let common = match common {
        Some(c) => c,
        None => return Ordering::Equal,
    };
    let a_child = match child_on_path(doc, common, a.node) {
        Some(c) => c,
        None => return Ordering::Equal,
    };
    let b_child = match child_on_path(doc, common, b.node) {
        Some(c) => c,
        None => return Ordering::Equal,
    };
    let a_index = match doc.children(common).iter().position(|&c| c == a_child) {
        Some(i) => i,
        None => return Ordering::Equal,
    };
    let b_index = match doc.children(common).iter().position(|&c| c == b_child) {
        Some(i) => i,
        None => return Ordering::Equal,
    };
    a_index.cmp(&b_index)
}

impl Range {
    /// Creates a range between two boundary points, validating both against
    /// `doc`. If `start` follows `end`, the range collapses to the new start.
    pub fn new(
        doc: &Document,
        start_node: NodeId,
        start_offset: usize,
        end_node: NodeId,
        end_offset: usize,
    ) -> Result<Self, DomError> {
        let start = validate_point(doc, start_node, start_offset)?;
        let mut end = validate_point(doc, end_node, end_offset)?;
        if compare_boundary_points(doc, start, end) == Ordering::Greater {
            end = start;
        }
        Ok(Range { start, end })
    }

    /// Creates a collapsed range at one boundary point.
    pub fn collapsed(doc: &Document, node: NodeId, offset: usize) -> Result<Self, DomError> {
        let point = validate_point(doc, node, offset)?;
        Ok(Range {
            start: point,
            end: point,
        })
    }

    /// The start boundary point.
    pub fn start(&self) -> BoundaryPoint {
        self.start
    }

    /// The end boundary point.
    pub fn end(&self) -> BoundaryPoint {
        self.end
    }

    /// Moves the start, collapsing the range to it if it would pass the end.
    pub fn set_start(
        &mut self,
        doc: &Document,
        node: NodeId,
        offset: usize,
    ) -> Result<(), DomError> {
        let point = validate_point(doc, node, offset)?;
        self.start = point;
        if compare_boundary_points(doc, self.start, self.end) == Ordering::Greater {
            self.end = self.start;
        }
        Ok(())
    }

    /// Moves the end, collapsing the range to it if it would precede the
    /// start.
    pub fn set_end(&mut self, doc: &Document, node: NodeId, offset: usize) -> Result<(), DomError> {
        let point = validate_point(doc, node, offset)?;
        self.end = point;
        if compare_boundary_points(doc, self.start, self.end) == Ordering::Greater {
            self.start = self.end;
        }
        Ok(())
    }

    /// Collapses the range onto one of its boundary points:
    /// `to_start = true` keeps the start, `false` keeps the end.
    pub fn collapse(&mut self, to_start: bool) {
        if to_start {
            self.end = self.start;
        } else {
            self.start = self.end;
        }
    }

    /// Selects `node` and its whole subtree: the range spans the slot the
    /// node occupies in its parent. The root has no parent and is rejected.
    pub fn select_node(&mut self, doc: &Document, node: NodeId) -> Result<(), DomError> {
        let parent = match doc.parent(node) {
            Some(p) => p,
            None => return Err(DomError::UnknownNode(node)),
        };
        let index = doc
            .children(parent)
            .iter()
            .position(|&c| c == node)
            .ok_or(DomError::UnknownNode(node))?;
        self.start = validate_point(doc, parent, index)?;
        self.end = validate_point(doc, parent, index + 1)?;
        Ok(())
    }

    /// Selects the contents of `node`: `(node, 0)`..`(node, max offset)`.
    pub fn select_node_contents(&mut self, doc: &Document, node: NodeId) -> Result<(), DomError> {
        self.start = validate_point(doc, node, 0)?;
        self.end = validate_point(doc, node, max_offset(doc, node))?;
        Ok(())
    }

    /// Whether the two boundary points are identical.
    pub fn is_collapsed(&self) -> bool {
        self.start == self.end
    }

    /// The deepest node that is an ancestor of (or equal to) both boundary
    /// nodes, or `None` if either id is unknown or the two nodes live in
    /// different trees.
    pub fn common_ancestor(&self, doc: &Document) -> Option<NodeId> {
        if !doc.contains(self.start.node) || !doc.contains(self.end.node) {
            return None;
        }
        if self.start.node == self.end.node {
            return Some(self.start.node);
        }
        let mut a_ancestors = Vec::new();
        let mut cursor = Some(self.start.node);
        while let Some(id) = cursor {
            a_ancestors.push(id);
            cursor = doc.parent(id);
        }
        let mut cursor = Some(self.end.node);
        while let Some(id) = cursor {
            if a_ancestors.contains(&id) {
                return Some(id);
            }
            cursor = doc.parent(id);
        }
        None
    }

    /// Returns `(ordered, fully_contained)` node id lists for the range.
    /// `ordered` is in document order and includes partially contained
    /// text/comment nodes; `fully_contained` is a subset used by deletion.
    fn nodes_in_range(&self, doc: &Document) -> (Vec<NodeId>, Vec<NodeId>) {
        let mut ordered = Vec::new();
        let mut fully = Vec::new();
        if self.is_collapsed() {
            return (ordered, fully);
        }
        let common = match self.common_ancestor(doc) {
            Some(c) => c,
            None => return (ordered, fully),
        };
        for node in doc.walk(common) {
            // Skip the common ancestor when it is a container: its children
            // are visited individually. A text/comment common ancestor (both
            // boundaries inside the same data node) must be considered.
            let is_character = matches!(
                doc.data(node),
                Some(NodeData::Text(_)) | Some(NodeData::Comment(_))
            );
            if node == common && !is_character {
                continue;
            }
            let max = max_offset(doc, node);
            let at_start = BoundaryPoint { node, offset: 0 };
            let at_end = BoundaryPoint { node, offset: max };
            let starts_before_or_at =
                compare_boundary_points(doc, self.start, at_start) != Ordering::Greater;
            let ends_after_or_at =
                compare_boundary_points(doc, at_end, self.end) != Ordering::Greater;
            if starts_before_or_at && ends_after_or_at {
                ordered.push(node);
                fully.push(node);
                continue;
            }
            if is_character {
                let overlaps_start =
                    compare_boundary_points(doc, self.start, at_end) == Ordering::Less;
                let overlaps_end =
                    compare_boundary_points(doc, at_start, self.end) == Ordering::Less;
                if overlaps_start && overlaps_end {
                    ordered.push(node);
                }
            }
        }
        (ordered, fully)
    }

    /// Ids of nodes a DOM `cloneContents()` would cover, in document order.
    ///
    /// See the module docs: partially contained text/comment nodes are
    /// included as whole ids, and no actual arena copies are produced.
    pub fn clone_contents(&self, doc: &Document) -> Vec<NodeId> {
        self.nodes_in_range(doc).0
    }

    /// True when `node` has an ancestor (strictly below `common`) that is
    /// itself fully contained; such a node is deleted with that ancestor.
    fn under_fully_contained(
        doc: &Document,
        node: NodeId,
        common: NodeId,
        fully: &[NodeId],
    ) -> bool {
        let mut cursor = doc.parent(node);
        while let Some(parent) = cursor {
            if parent == common {
                break;
            }
            if fully.contains(&parent) {
                return true;
            }
            cursor = doc.parent(parent);
        }
        false
    }

    /// Deletes the range's contents from `doc` using ordinary mutation
    /// methods, so mutation observers receive the corresponding records.
    ///
    /// Fully contained nodes are detached (at the highest level, so a
    /// subtree is removed once); partially contained text/comment nodes have
    /// the selected characters removed. The `Range` value is unchanged.
    pub fn delete_contents(&self, doc: &mut Document) -> Result<(), DomError> {
        if self.is_collapsed() {
            return Ok(());
        }
        let common = match self.common_ancestor(doc) {
            Some(c) => c,
            None => return Ok(()),
        };
        let (ordered, fully) = self.nodes_in_range(doc);

        // First handle partially contained character data while the text
        // nodes are still attached and offsets are still meaningful.
        for &node in &ordered {
            if fully.contains(&node)
                || !matches!(
                    doc.data(node),
                    Some(NodeData::Text(_)) | Some(NodeData::Comment(_))
                )
                || Self::under_fully_contained(doc, node, common, &fully)
            {
                continue;
            }
            let max = max_offset(doc, node);
            // When a boundary lies in this very node, use its offset; when
            // the boundary is in an ancestor on the other side, the whole
            // remaining portion of this node is covered (0 or `max`).
            let from = if self.start.node == node {
                self.start.offset.min(max)
            } else {
                0
            };
            let to = if self.end.node == node {
                self.end.offset.min(max)
            } else {
                max
            };
            if from >= to {
                continue;
            }
            let chars: Vec<char> = doc.text_data(node).unwrap_or("").chars().collect();
            if from > chars.len() || to > chars.len() {
                continue;
            }
            let mut new_data = String::new();
            new_data.extend(chars[..from].iter());
            new_data.extend(chars[to..].iter());
            if new_data.is_empty() {
                doc.detach(node)?;
            } else {
                doc.set_text_data(node, &new_data)?;
            }
        }

        // Then detach the maximal fully contained nodes (pre-order from
        // `nodes_in_range` means ancestors are visited first).
        for &node in &fully {
            if Self::under_fully_contained(doc, node, common, &fully) {
                continue;
            }
            doc.detach(node)?;
        }
        Ok(())
    }
}
