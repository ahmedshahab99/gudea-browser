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
        }
    }
}

impl std::error::Error for DomError {}
