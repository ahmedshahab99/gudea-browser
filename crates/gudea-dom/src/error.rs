//! DOM errors.

use crate::NodeId;

/// Errors produced by DOM tree operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomError {
    /// The referenced node does not exist in the document arena.
    UnknownNode(NodeId),
    /// The operation requires an element node.
    NotAnElement(NodeId),
    /// `child` is not a child of `parent`.
    NotAChild { parent: NodeId, child: NodeId },
    /// The insertion would create a cycle in the tree.
    WouldCreateCycle { parent: NodeId, child: NodeId },
    /// The attribute name is not a valid attribute name.
    InvalidAttributeName(String),
    /// The node is neither a text nor a comment node, so it has no character
    /// data to read or replace.
    NotCharacterData(NodeId),
    /// A range boundary offset is beyond the node's valid offset range.
    InvalidOffset {
        node: NodeId,
        offset: usize,
        max: usize,
    },
}

impl core::fmt::Display for DomError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DomError::UnknownNode(id) => write!(f, "unknown node {id}"),
            DomError::NotAnElement(id) => write!(f, "node {id} is not an element"),
            DomError::NotAChild { parent, child } => {
                write!(f, "node {child} is not a child of node {parent}")
            }
            DomError::WouldCreateCycle { parent, child } => {
                write!(
                    f,
                    "inserting node {child} under node {parent} would create a cycle"
                )
            }
            DomError::InvalidAttributeName(name) => {
                write!(f, "invalid attribute name {name:?}")
            }
            DomError::NotCharacterData(id) => {
                write!(f, "node {id} has no character data")
            }
            DomError::InvalidOffset { node, offset, max } => {
                write!(
                    f,
                    "offset {offset} is out of range for node {node} (max {max})"
                )
            }
        }
    }
}

impl std::error::Error for DomError {}
