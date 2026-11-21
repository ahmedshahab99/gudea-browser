//! Mutation observers: batched, explicitly delivered mutation records.
//!
//! This module implements the data model for DOM mutation observation over
//! the arena. Mutation methods on [`crate::Document`] push
//! [`MutationRecord`]s into a per-document queue; no record is ever delivered
//! implicitly and no wall-clock timer is involved. The host calls
//! [`Document::take_records`] / [`Document::deliver`] at its own microtask
//! checkpoint to drain the queue.
//!
//! # Coverage
//!
//! - [`Document::observe`] registers an observer on a target node with
//!   [`MutationObserverOptions`] covering `childList`, `attributes`,
//!   `characterData`, `subtree`, `attributeOldValue`,
//!   `characterDataOldValue` and `attributeFilter`.
//! - Records carry the observer id, record type, target, added/removed node
//!   ids, old value and attribute name (see [`MutationRecord`]).
//! - Batching is deterministic: mutation order is record order. Moving a node
//!   produces a `childList` removal on the old parent followed by a
//!   `childList` addition on the new parent.
//!
//! # Documented simplifications / non-goals
//!
//! - Delivery is **explicit** (`take_records`/`deliver`); there is no
//!   event-loop integration, no `MutationObserver` callback closure and no
//!   hidden timing source. The engine/host owns the microtask checkpoint.
//! - All observers share one queue on the document; each record stores its
//!   [`ObserverId`] so callers can demultiplex. (The DOM keeps a separate
//!   record queue per observer; the observable behaviour here is equivalent
//!   for a single consumer.)
//! - `attributeFilter` and old-value flags are honoured only when their
//!   corresponding `attributes` / `characterData` flags are also set. The
//!   builder methods [`MutationObserverOptions::attribute_old_value`],
//!   [`MutationObserverOptions::character_data_old_value`] and
//!   [`MutationObserverOptions::attribute_filter`] enable the parent flag for
//!   convenience, but a struct literal must set it explicitly.
//! - No shadow DOM, no attribute namespace/prefix tracking, no record
//!   coalescing across deliveries.
//!
//! All code in this module is `std`-only and contains no `unsafe`.

use crate::node::NodeId;

/// Stable identifier of a mutation observer registered on a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObserverId(pub(crate) u64);

impl ObserverId {
    /// Monotonic numeric id (useful for deterministic test output).
    pub fn index(self) -> u64 {
        self.0
    }
}

impl core::fmt::Display for ObserverId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "observer#{}", self.0)
    }
}

/// Options passed to [`crate::Document::observe`].
///
/// Field names mirror the DOM `MutationObserverInit` dictionary in
/// `snake_case`. All fields default to `false` / `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MutationObserverOptions {
    /// Observe additions/removals of child nodes.
    pub child_list: bool,
    /// Observe attribute additions, changes and removals on elements.
    pub attributes: bool,
    /// Observe character-data changes on text and comment nodes.
    pub character_data: bool,
    /// Also observe mutations on descendants of the observed target.
    pub subtree: bool,
    /// Include the previous attribute value in `Attributes` records.
    pub attribute_old_value: bool,
    /// Include the previous data in `CharacterData` records.
    pub character_data_old_value: bool,
    /// When set, only these attribute names produce `Attributes` records
    /// (matched ASCII case-insensitively, as with all attributes here).
    pub attribute_filter: Option<Vec<String>>,
}

impl MutationObserverOptions {
    /// Creates options with every flag disabled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enables `childList` observation.
    pub fn child_list(mut self) -> Self {
        self.child_list = true;
        self
    }

    /// Enables attribute observation.
    pub fn attributes(mut self) -> Self {
        self.attributes = true;
        self
    }

    /// Enables character-data observation.
    pub fn character_data(mut self) -> Self {
        self.character_data = true;
        self
    }

    /// Enables observation of the whole subtree (not just the target node).
    pub fn subtree(mut self) -> Self {
        self.subtree = true;
        self
    }

    /// Enables old-attribute-value recording (and attribute observation).
    pub fn attribute_old_value(mut self) -> Self {
        self.attributes = true;
        self.attribute_old_value = true;
        self
    }

    /// Enables old-character-data recording (and character-data observation).
    pub fn character_data_old_value(mut self) -> Self {
        self.character_data = true;
        self.character_data_old_value = true;
        self
    }

    /// Restricts attribute observation to `names` (and enables it).
    pub fn attribute_filter(mut self, names: &[&str]) -> Self {
        self.attributes = true;
        self.attribute_filter = Some(names.iter().map(|s| (*s).to_string()).collect());
        self
    }
}

/// The kind of a [`MutationRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationRecordType {
    /// A child was added to or removed from the target's child list.
    ChildList,
    /// An attribute was added, changed or removed on the target element.
    Attributes,
    /// The character data of the target text/comment node changed.
    CharacterData,
}

/// One batched mutation record.
///
/// Unused fields are empty / `None` for a given [`MutationRecordType`]:
/// `added_nodes`/`removed_nodes` are populated only for `ChildList`,
/// `attribute_name` only for `Attributes`, and `old_value` for `Attributes`
/// or `CharacterData` when the corresponding old-value option was enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationRecord {
    /// The observer that received this record (records from all observers
    /// share the document's queue).
    pub observer: ObserverId,
    /// What kind of mutation occurred.
    pub record_type: MutationRecordType,
    /// The node whose child list / attributes / data changed.
    pub target: NodeId,
    /// Node ids added to `target`'s child list (`ChildList` only).
    pub added_nodes: Vec<NodeId>,
    /// Node ids removed from `target`'s child list (`ChildList` only).
    pub removed_nodes: Vec<NodeId>,
    /// Previous value/data, when requested and available.
    pub old_value: Option<String>,
    /// Name of the changed attribute (`Attributes` only).
    pub attribute_name: Option<String>,
}

impl MutationRecord {
    pub(crate) fn child_list(
        observer: ObserverId,
        target: NodeId,
        added: &[NodeId],
        removed: &[NodeId],
    ) -> Self {
        MutationRecord {
            observer,
            record_type: MutationRecordType::ChildList,
            target,
            added_nodes: added.to_vec(),
            removed_nodes: removed.to_vec(),
            old_value: None,
            attribute_name: None,
        }
    }

    pub(crate) fn attributes(
        observer: ObserverId,
        target: NodeId,
        name: &str,
        old_value: Option<String>,
    ) -> Self {
        MutationRecord {
            observer,
            record_type: MutationRecordType::Attributes,
            target,
            added_nodes: Vec::new(),
            removed_nodes: Vec::new(),
            old_value,
            attribute_name: Some(name.to_string()),
        }
    }

    pub(crate) fn character_data(
        observer: ObserverId,
        target: NodeId,
        old_value: Option<String>,
    ) -> Self {
        MutationRecord {
            observer,
            record_type: MutationRecordType::CharacterData,
            target,
            added_nodes: Vec::new(),
            removed_nodes: Vec::new(),
            old_value,
            attribute_name: None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct ObserverEntry {
    pub(crate) id: ObserverId,
    pub(crate) target: NodeId,
    pub(crate) options: MutationObserverOptions,
}

/// All observer registrations and the shared pending-record queue.
#[derive(Debug, Default)]
pub(crate) struct ObserverRegistry {
    pub(crate) observers: Vec<ObserverEntry>,
    pub(crate) queue: Vec<MutationRecord>,
    pub(crate) next_id: u64,
}
