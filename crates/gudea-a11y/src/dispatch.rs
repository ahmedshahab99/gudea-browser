//! Real, deterministic dispatch of accessibility actions onto a
//! [`gudea_dom::Document`].
//!
//! The pure core in [`crate::action`] only *validates* an action against an
//! [`AxTree`]. This module builds on it: a typed [`AxDispatch`] (targeted by
//! backend DOM [`NodeId`]) is resolved against a built tree, validated by the
//! existing [`apply`] core, and then applied to the DOM with the real
//! mutation/event APIs that [`gudea_dom`] exposes. No platform accessibility
//! binding is involved.
//!
//! ## Actions and effects
//!
//! * [`Click`](AxDispatch::Click) — dispatches a real bubbling, cancelable
//!   `click` [`Event`] through [`EventRegistry::dispatch`] at the target
//!   node. The returned [`AxDispatchOutcome`] records the dispatched event
//!   type and whether a listener called `preventDefault()`.
//! * [`Focus`](AxDispatch::Focus) — the DOM model exposes no
//!   `document.activeElement` / focus state, so focus is recorded in the
//!   caller-owned [`AxFocusState`] passed to [`dispatch`]; the outcome
//!   reports the previously focused node. Nothing is faked in the document.
//! * [`SetValue`](AxDispatch::SetValue) — writes the form-control value using
//!   the same representation [`gudea_dom::Document::form_control`] reads:
//!   the `value` attribute for `input` elements, and the text content for
//!   `textarea` elements (replacing its child text nodes deterministically).
//!   The outcome reports the previous value.
//! * [`Increment`](AxDispatch::Increment) /
//!   [`Decrement`](AxDispatch::Decrement) — step a numeric form control.
//!   The AX model has no slider/spinbutton role (verified: [`AxRole`] has no
//!   such variant), so these target `input[type=number]` /
//!   `input[type=range]` nodes whose AX role is currently
//!   [`TextBox`](AxRole::TextBox) / [`Generic`](AxRole::Generic), step the
//!   current numeric value by one (respecting `min`/`max` when present), and
//!   write it back as described for `SetValue`.
//!
//! ## Validation order (deterministic)
//!
//! 1. [`StaleNode`](AxDispatchError::StaleNode) — the backend id does not
//!    exist in the document arena, or exists but is detached from the
//!    document tree (no path to the root).
//! 2. [`NotInTree`](AxDispatchError::NotInTree) — the node exists in the
//!    document but has no accessibility node in the supplied tree (hidden
//!    subtrees are pruned by [`build_tree`](crate::build_tree), text/detached
//!    nodes never appear, or the tree predates the node).
//! 3. [`Hidden`](AxDispatchError::Hidden) /
//!    [`Disabled`](AxDispatchError::Disabled) — from the pure core.
//! 4. [`UnsupportedAction`](AxDispatchError::UnsupportedAction) — the action
//!    is not supported for the node's role/tag (from the pure core, or the
//!    value-stepping rule above).
//! 5. [`Dom`](AxDispatchError::Dom) — the underlying DOM mutation/event
//!    dispatch failed.
//!
//! After a successful dispatch, call [`build_tree`](crate::build_tree)
//! again on the mutated document to refresh the AX tree; the refreshed tree
//! reflects `SetValue`/`Increment`/`Decrement` writes (and any listener
//! mutations made during `Click`).

use std::fmt;

use gudea_dom::{DispatchError, DomError, Event, EventInit, EventRegistry, NodeId};

use crate::action::{apply, AxAction, AxActionError};
use crate::diff::AxKey;
use crate::model::{AxRole, AxTree};

/// A typed accessibility action addressed by backend DOM node id.
#[derive(Debug, Clone, PartialEq)]
pub enum AxDispatch {
    /// Dispatch a real `click` event at the target node.
    Click,
    /// Mark the target node as focused (recorded in [`AxFocusState`]; the
    /// DOM model has no active-element state).
    Focus,
    /// Set the form-control value of the target node.
    SetValue(String),
    /// Step a numeric control (`input[type=number|range]`) up by one,
    /// clamped to its `max` attribute when present.
    Increment,
    /// Step a numeric control down by one, clamped to its `min` attribute
    /// when present.
    Decrement,
}

impl AxDispatch {
    /// The corresponding pure-core [`AxAction`] used for validation.
    ///
    /// `Increment`/`Decrement` are validated as [`AxAction::SetValue`]
    /// against the pure core first (numeric inputs build to
    /// [`AxRole::TextBox`]); the tag/type check in [`dispatch`] then decides
    /// final support.
    pub fn action(&self) -> AxAction {
        match self {
            AxDispatch::Click => AxAction::Activate,
            AxDispatch::Focus => AxAction::Focus,
            AxDispatch::SetValue(_) | AxDispatch::Increment | AxDispatch::Decrement => {
                AxAction::SetValue
            }
        }
    }
}

impl fmt::Display for AxDispatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            AxDispatch::Click => "click",
            AxDispatch::Focus => "focus",
            AxDispatch::SetValue(_) => "set-value",
            AxDispatch::Increment => "increment",
            AxDispatch::Decrement => "decrement",
        };
        f.write_str(name)
    }
}

/// Caller-owned record of the focused backend node.
///
/// `gudea-dom` exposes no `document.activeElement`, so [`dispatch`] records
/// focus here instead of inventing DOM state. Pass the same state across
/// calls to observe focus moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AxFocusState {
    focused: Option<NodeId>,
}

impl AxFocusState {
    /// Creates an empty focus state (nothing focused).
    pub fn new() -> Self {
        AxFocusState { focused: None }
    }

    /// The currently focused backend node, if any.
    pub fn focused(&self) -> Option<NodeId> {
        self.focused
    }

    /// Clears the focus record.
    pub fn clear(&mut self) {
        self.focused = None;
    }
}

/// What a successful [`dispatch`] did, as typed data.
#[derive(Debug, Clone, PartialEq)]
pub enum AxDispatchOutcome {
    /// A real `click` event was dispatched through the DOM event registry.
    Click {
        /// Backend node the event was dispatched at.
        target: NodeId,
        /// Role of the target at dispatch time.
        role: AxRole,
        /// Event type dispatched (always `"click"`).
        event_type: &'static str,
        /// Whether a listener called `preventDefault()` on the
        /// (cancelable) event.
        default_prevented: bool,
    },
    /// Focus was recorded in the supplied [`AxFocusState`].
    Focus {
        /// Backend node now focused.
        target: NodeId,
        /// Role of the target at dispatch time.
        role: AxRole,
        /// Node focused before this dispatch, if any.
        previous: Option<NodeId>,
    },
    /// A form-control value was written to the DOM.
    SetValue {
        /// Backend node whose value was set.
        target: NodeId,
        /// Role of the target at dispatch time.
        role: AxRole,
        /// Value before the write, in the representation
        /// [`gudea_dom::Document::form_control`] reads.
        previous: String,
        /// Value written.
        value: String,
    },
}

/// Why a dispatch was rejected. Variants follow the validation order in the
/// module documentation. No variant ever panics the caller.
#[derive(Debug, Clone, PartialEq)]
pub enum AxDispatchError {
    /// The backend id is unknown to the document arena, or the node is
    /// detached from the document tree (a stale reference).
    StaleNode {
        /// The unresolved backend node id.
        node: NodeId,
    },
    /// The node exists in the document but not in the supplied AX tree
    /// (hidden/pruned, non-element, or the tree predates the node).
    NotInTree {
        /// The backend node id with no AX node.
        node: NodeId,
    },
    /// The node (or an ancestor) is hidden.
    Hidden {
        /// The backend node id.
        node: NodeId,
    },
    /// The node is disabled.
    Disabled {
        /// The backend node id.
        node: NodeId,
    },
    /// The action is not supported for the node's role/tag.
    UnsupportedAction {
        /// The backend node id.
        node: NodeId,
        /// The rejected dispatch.
        action: AxDispatch,
        /// Role of the target node.
        role: AxRole,
    },
    /// The underlying DOM operation failed.
    Dom {
        /// The backend node id the DOM operation targeted.
        node: NodeId,
        /// The DOM error.
        source: DomError,
    },
    /// The real event dispatch failed (e.g. the target vanished between
    /// validation and dispatch).
    EventDispatch {
        /// The backend node id the event was dispatched at.
        node: NodeId,
        /// The event dispatch error.
        source: DispatchError,
    },
}

impl AxDispatchError {
    /// Backend node id this error is about.
    pub fn node(&self) -> NodeId {
        match self {
            AxDispatchError::StaleNode { node }
            | AxDispatchError::NotInTree { node }
            | AxDispatchError::Hidden { node }
            | AxDispatchError::Disabled { node }
            | AxDispatchError::UnsupportedAction { node, .. }
            | AxDispatchError::Dom { node, .. }
            | AxDispatchError::EventDispatch { node, .. } => *node,
        }
    }
}

impl fmt::Display for AxDispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AxDispatchError::StaleNode { node } => {
                write!(f, "no connected node {node} in document (stale id)")
            }
            AxDispatchError::NotInTree { node } => {
                write!(f, "node {node} has no accessibility node in the tree")
            }
            AxDispatchError::Hidden { node } => write!(f, "node {node} is hidden"),
            AxDispatchError::Disabled { node } => write!(f, "node {node} is disabled"),
            AxDispatchError::UnsupportedAction { node, action, role } => write!(
                f,
                "action {action} is not supported by {role:?} node {node}"
            ),
            AxDispatchError::Dom { node, source } => {
                write!(f, "DOM operation on node {node} failed: {source}")
            }
            AxDispatchError::EventDispatch { node, source } => {
                write!(f, "event dispatch at node {node} failed: {source}")
            }
        }
    }
}

impl std::error::Error for AxDispatchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AxDispatchError::Dom { source, .. } => Some(source),
            AxDispatchError::EventDispatch { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Whether `id` is connected to the document root.
fn is_connected(doc: &gudea_dom::Document, id: NodeId) -> bool {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if current == doc.root() {
            return true;
        }
        cursor = doc.parent(current);
    }
    doc.contains(id) && id == doc.root()
}

/// Whether `id` is a numeric-steppable control: `input[type=number]` or
/// `input[type=range]`.
fn is_numeric_input(doc: &gudea_dom::Document, id: NodeId) -> bool {
    if !doc
        .tag_name(id)
        .is_some_and(|t| t.eq_ignore_ascii_case("input"))
    {
        return false;
    }
    doc.attribute(id, "type").is_some_and(|t| {
        t.trim().eq_ignore_ascii_case("number") || t.trim().eq_ignore_ascii_case("range")
    })
}

/// Current form-control value of `id` in the representation
/// [`gudea_dom::Document::form_control`] reads, if `id` is a settable
/// control (`input` text-like or `textarea`).
///
/// Returns `None` for non-controls and for `select` (selection is modelled
/// by `selected` attributes on `option` children, which this dispatch does
/// not rewrite; see module docs). `input[type=number|range]` and other
/// text-like input types read the `value` attribute.
fn current_value(doc: &gudea_dom::Document, id: NodeId) -> Option<String> {
    let tag = doc.tag_name(id)?;
    if tag.eq_ignore_ascii_case("textarea") {
        Some(doc.text_content(id))
    } else if tag.eq_ignore_ascii_case("input") {
        Some(doc.attribute(id, "value").unwrap_or("").to_string())
    } else {
        None
    }
}

/// Writes `value` to control `id`: the `value` attribute for `input`, the
/// text content for `textarea`.
fn write_value(
    doc: &mut gudea_dom::Document,
    id: NodeId,
    value: &str,
) -> Result<(), AxDispatchError> {
    let dom_err = |source: DomError| AxDispatchError::Dom { node: id, source };
    match doc.tag_name(id).map(str::to_ascii_lowercase) {
        Some(tag) if tag == "input" => doc.set_attribute(id, "value", value).map_err(dom_err),
        Some(tag) if tag == "textarea" => {
            // Replace all children with a single text node (empty value:
            // no children). Detach first so no stale text remains.
            let children: Vec<NodeId> = doc.children(id).to_vec();
            for child in children {
                doc.detach(child).map_err(dom_err)?;
            }
            if !value.is_empty() {
                let text = doc.create_text(value);
                doc.append_child(id, text).map_err(dom_err)?;
            }
            Ok(())
        }
        _ => Err(AxDispatchError::UnsupportedAction {
            node: id,
            action: AxDispatch::SetValue(value.to_string()),
            role: AxRole::Generic,
        }),
    }
}

/// Steps a numeric control by `delta` (+1/-1), clamped by its `min`/`max`
/// attributes when present and parseable. A non-numeric current value is
/// treated as 0. Formatting is deterministic: integral results render
/// without a decimal point.
fn stepped_value(doc: &gudea_dom::Document, id: NodeId, delta: f64) -> String {
    let current: f64 = doc
        .attribute(id, "value")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0.0);
    let mut next = current + delta;
    if let Some(min) = doc
        .attribute(id, "min")
        .and_then(|v| v.trim().parse::<f64>().ok())
    {
        if next < min {
            next = min;
        }
    }
    if let Some(max) = doc
        .attribute(id, "max")
        .and_then(|v| v.trim().parse::<f64>().ok())
    {
        if next > max {
            next = max;
        }
    }
    format_number(next)
}

fn format_number(value: f64) -> String {
    if value == value.trunc() && value.is_finite() && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        let mut text = format!("{value}");
        // `format!` for f64 never emits a trailing ".0" via Display except
        // for integral values handled above; keep this as a safety net.
        if text.ends_with(".0") {
            text.truncate(text.len() - 2);
        }
        text
    }
}

/// Dispatches `action` at backend node `target`.
///
/// `tree` must have been built from `doc` (via
/// [`build_tree`](crate::build_tree)) in its current state: node resolution
/// is by backend id against both. `registry` receives real `click` events
/// for [`Click`](AxDispatch::Click); `focus` records
/// [`Focus`](AxDispatch::Focus) (see [`AxFocusState`]).
///
/// Validation is deterministic (see module docs); on success the DOM
/// mutation/event has really happened and the [`AxDispatchOutcome`]
/// describes it. Rebuild the tree with
/// [`build_tree`](crate::build_tree) afterwards to observe the effect.
pub fn dispatch(
    doc: &mut gudea_dom::Document,
    tree: &AxTree,
    registry: &mut EventRegistry,
    focus: &mut AxFocusState,
    target: NodeId,
    action: AxDispatch,
) -> Result<AxDispatchOutcome, AxDispatchError> {
    // 1. Stale: unknown arena id, or detached from the document tree.
    if !doc.contains(target) || !is_connected(doc, target) {
        return Err(AxDispatchError::StaleNode { node: target });
    }
    // 2. Not in tree: pruned (hidden), non-element, or tree predates node.
    let Some(ax_id) = tree.find_by_node(target) else {
        return Err(AxDispatchError::NotInTree { node: target });
    };
    let Some(ax_node) = tree.get(ax_id) else {
        return Err(AxDispatchError::NotInTree { node: target });
    };
    let role = ax_node.role;
    let key = AxKey::Dom(target);

    // 3+4. Pure-core validation (hidden/disabled/unsupported), except that
    // Increment/Decrement on input[type=range] (AX Generic) is decided by
    // the tag check below rather than the role check.
    let step = matches!(action, AxDispatch::Increment | AxDispatch::Decrement);
    if step && is_numeric_input(doc, target) {
        // Validate hidden/disabled and TextBox-ness via the core when the
        // role allows it; range inputs (Generic) skip the role check here
        // and are accepted by the numeric-input rule below. Either way,
        // hidden/disabled must still reject: run the core with SetValue and
        // accept only its NonUnsupported outcomes for Generic nodes.
        match apply(tree, &key, AxAction::SetValue) {
            Ok(_) => {}
            Err(AxActionError::Hidden { .. }) => {
                return Err(AxDispatchError::Hidden { node: target });
            }
            Err(AxActionError::Disabled { .. }) => {
                return Err(AxDispatchError::Disabled { node: target });
            }
            Err(AxActionError::UnsupportedAction { .. }) => {
                if role != AxRole::Generic {
                    return Err(AxDispatchError::UnsupportedAction {
                        node: target,
                        action,
                        role,
                    });
                }
                // Generic + numeric input (type=range): supported below.
            }
            Err(AxActionError::NotFound { .. }) => {
                return Err(AxDispatchError::NotInTree { node: target });
            }
        }
    } else {
        match apply(tree, &key, action.action()) {
            Ok(_) => {}
            Err(AxActionError::NotFound { .. }) => {
                return Err(AxDispatchError::NotInTree { node: target });
            }
            Err(AxActionError::Hidden { .. }) => {
                return Err(AxDispatchError::Hidden { node: target });
            }
            Err(AxActionError::Disabled { .. }) => {
                return Err(AxDispatchError::Disabled { node: target });
            }
            Err(AxActionError::UnsupportedAction { .. }) => {
                return Err(AxDispatchError::UnsupportedAction {
                    node: target,
                    action,
                    role,
                });
            }
        }
    }

    // Apply.
    match action {
        AxDispatch::Click => {
            let mut event = Event::new(
                "click",
                EventInit {
                    bubbles: true,
                    cancelable: true,
                },
            );
            registry
                .dispatch(doc, &mut event, target)
                .map_err(|source| AxDispatchError::EventDispatch {
                    node: target,
                    source,
                })?;
            Ok(AxDispatchOutcome::Click {
                target,
                role,
                event_type: "click",
                default_prevented: event.default_prevented(),
            })
        }
        AxDispatch::Focus => {
            let previous = focus.focused;
            focus.focused = Some(target);
            Ok(AxDispatchOutcome::Focus {
                target,
                role,
                previous,
            })
        }
        AxDispatch::SetValue(value) => {
            let Some(previous) = current_value(doc, target) else {
                return Err(AxDispatchError::UnsupportedAction {
                    node: target,
                    action: AxDispatch::SetValue(value),
                    role,
                });
            };
            write_value(doc, target, &value)?;
            Ok(AxDispatchOutcome::SetValue {
                target,
                role,
                previous,
                value,
            })
        }
        AxDispatch::Increment | AxDispatch::Decrement => {
            if !is_numeric_input(doc, target) {
                return Err(AxDispatchError::UnsupportedAction {
                    node: target,
                    action,
                    role,
                });
            }
            let previous = current_value(doc, target).unwrap_or_default();
            let delta = if matches!(action, AxDispatch::Increment) {
                1.0
            } else {
                -1.0
            };
            let value = stepped_value(doc, target, delta);
            write_value(doc, target, &value)?;
            Ok(AxDispatchOutcome::SetValue {
                target,
                role,
                previous,
                value,
            })
        }
    }
}

/// Convenience wrapper: dispatch with a fresh empty [`EventRegistry`] (for
/// non-Click actions, or Clicks with no listeners to notify).
pub fn dispatch_simple(
    doc: &mut gudea_dom::Document,
    tree: &AxTree,
    focus: &mut AxFocusState,
    target: NodeId,
    action: AxDispatch,
) -> Result<AxDispatchOutcome, AxDispatchError> {
    let mut registry = EventRegistry::new();
    dispatch(doc, tree, &mut registry, focus, target, action)
}

/// Reads the current value of a form control in the representation
/// [`gudea_dom::Document::form_control`] uses, if `id` is an `input` or
/// `textarea`. Exposed so hosts can report the effect of a dispatch without
/// re-deriving the rule.
pub fn control_value(doc: &gudea_dom::Document, id: NodeId) -> Option<String> {
    current_value(doc, id)
}
