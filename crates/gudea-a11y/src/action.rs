//! Pure validation of accessibility actions against an [`AxTree`].
//!
//! [`apply`] checks whether `action` may be performed on the node named by
//! a stable [`AxKey`] and, on success, returns an [`AxActionOutcome`]
//! recording what *would* be dispatched (target key, action, and the node's
//! role at validation time). **This core performs no OS or platform
//! accessibility call**: it never moves focus, clicks, or mutates the tree
//! (it takes `&AxTree`). A host binding would consume the outcome and
//! perform the real platform operation.
//!
//! ## Supported actions
//!
//! Only actions the [`AxNode`] model can justify are included:
//!
//! * [`Focus`](AxAction::Focus) — any role, when
//!   [`AxState::focusable`](crate::AxState::focusable) is set.
//! * [`Activate`](AxAction::Activate) — click/press semantics for
//!   [`Button`](crate::AxRole::Button), [`Link`](crate::AxRole::Link),
//!   [`CheckBox`](crate::AxRole::CheckBox), and [`Radio`](crate::AxRole::Radio)
//!   nodes. Activating a checkable node would toggle it in a host binding;
//!   this core records the dispatch only and does not change `checked`.
//! * [`Expand`](AxAction::Expand) / [`Collapse`](AxAction::Collapse) —
//!   disclosure semantics for `Button`/`Link` nodes, gated on the current
//!   [`AxState::expanded`](crate::AxState::expanded) flag: `Expand` requires
//!   `expanded == false`, `Collapse` requires `expanded == true`. The model
//!   has no separate "can expand" flag (`aria-expanded` absent and `"false"`
//!   both build to `expanded == false`), so `Expand` on a collapsed
//!   button/link is an intentional over-approximation; a host that knows
//!   better can simply not offer the action.
//! * [`SetValue`](AxAction::SetValue) — set the value of a
//!   [`TextBox`](crate::AxRole::TextBox) node. The pure core only validates
//!   (the [`AxActionOutcome`] carries no payload); the actual value is
//!   applied by [`dispatch`](crate::dispatch), which pairs this validation
//!   with a real DOM mutation.
//!
//! ## Validation order
//!
//! Checks run in a fixed order so the error is deterministic:
//!
//! 1. [`NotFound`](AxActionError::NotFound) — the key resolves to no node.
//! 2. [`Hidden`](AxActionError::Hidden) — the node, or any ancestor, has
//!    `hidden` set. (Trees from [`build_tree`](crate::build_tree) omit
//!    hidden subtrees entirely, so this applies to hand-built or
//!    incrementally updated trees.)
//! 3. [`Disabled`](AxActionError::Disabled) — the node itself has
//!    `disabled` set.
//! 4. [`UnsupportedAction`](AxActionError::UnsupportedAction) — the action
//!    is not supported by the node's role/state (see above).

use std::fmt;

use crate::diff::{resolve_key, AxKey};
use crate::model::{AxNodeId, AxRole, AxTree};

/// An accessibility action that a host binding could dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AxAction {
    /// Move focus to the node.
    Focus,
    /// Click/press/activate the node (toggle, for checkable nodes).
    Activate,
    /// Expand a collapsed disclosure node.
    Expand,
    /// Collapse an expanded disclosure node.
    Collapse,
    /// Set the value of a text-entry node (validation only in this core;
    /// [`crate::dispatch`] applies the value to the DOM).
    SetValue,
}

impl fmt::Display for AxAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            AxAction::Focus => "focus",
            AxAction::Activate => "activate",
            AxAction::Expand => "expand",
            AxAction::Collapse => "collapse",
            AxAction::SetValue => "set-value",
        };
        f.write_str(name)
    }
}

/// What a successful [`apply`] would dispatch, recorded as pure data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxActionOutcome {
    /// Stable key of the target node, as passed to [`apply`].
    pub key: AxKey,
    /// The validated action.
    pub action: AxAction,
    /// Role of the target node at validation time.
    pub role: AxRole,
}

/// Why an action was rejected. Variants are listed in validation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxActionError {
    /// No node in the tree matches the key.
    NotFound {
        /// The unresolved key.
        key: AxKey,
    },
    /// The node (or an ancestor) is hidden.
    Hidden {
        /// Stable key of the hidden node.
        key: AxKey,
    },
    /// The node is disabled.
    Disabled {
        /// Stable key of the disabled node.
        key: AxKey,
    },
    /// The node's role/state does not support the action.
    UnsupportedAction {
        /// Stable key of the target node.
        key: AxKey,
        /// The rejected action.
        action: AxAction,
        /// Role of the target node.
        role: AxRole,
    },
}

impl AxActionError {
    /// Stable key of the node the error is about.
    pub fn key(&self) -> &AxKey {
        match self {
            AxActionError::NotFound { key }
            | AxActionError::Hidden { key }
            | AxActionError::Disabled { key } => key,
            AxActionError::UnsupportedAction { key, .. } => key,
        }
    }
}

impl fmt::Display for AxActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AxActionError::NotFound { key } => {
                write!(f, "no accessibility node for key {key}")
            }
            AxActionError::Hidden { key } => {
                write!(f, "accessibility node {key} is hidden")
            }
            AxActionError::Disabled { key } => {
                write!(f, "accessibility node {key} is disabled")
            }
            AxActionError::UnsupportedAction { key, action, role } => {
                write!(f, "action {action} is not supported by {role:?} node {key}")
            }
        }
    }
}

impl std::error::Error for AxActionError {}

/// Whether `node`'s role/state supports `action` (validation step 4).
fn is_supported(action: AxAction, role: AxRole, state: crate::model::AxState) -> bool {
    match action {
        AxAction::Focus => state.focusable,
        AxAction::Activate => matches!(
            role,
            AxRole::Button | AxRole::Link | AxRole::CheckBox | AxRole::Radio
        ),
        // The model carries no "supports expansion" flag, so disclosure
        // actions are offered only on the roles that commonly trigger them
        // (button/link) and only in the direction the current `expanded`
        // state allows. See the module documentation for the caveat.
        AxAction::Expand => !state.expanded && matches!(role, AxRole::Button | AxRole::Link),
        AxAction::Collapse => state.expanded && matches!(role, AxRole::Button | AxRole::Link),
        AxAction::SetValue => matches!(role, AxRole::TextBox),
    }
}

/// `true` when `id` or any ancestor has `hidden` set. The walk is bounded
/// by the node count so a malformed cyclic parent chain still terminates.
fn has_hidden_self_or_ancestor(tree: &AxTree, id: AxNodeId) -> bool {
    let limit = tree.len() + 1;
    let mut steps = 0;
    let mut current = Some(id);
    while let Some(current_id) = current {
        if steps >= limit {
            break;
        }
        steps += 1;
        let Some(node) = tree.get(current_id) else {
            break;
        };
        if node.state.hidden {
            return true;
        }
        current = node.parent;
    }
    false
}

/// Validates `action` on the node named by `key` in `tree`.
///
/// On success the returned [`AxActionOutcome`] records what would be
/// dispatched; nothing is mutated and no platform call is made. On failure
/// the returned [`AxActionError`] follows the validation order documented
/// at module level: NotFound, then Hidden, then Disabled, then
/// UnsupportedAction.
pub fn apply(
    tree: &AxTree,
    key: &AxKey,
    action: AxAction,
) -> Result<AxActionOutcome, AxActionError> {
    let Some(id) = resolve_key(tree, key) else {
        return Err(AxActionError::NotFound { key: key.clone() });
    };
    // `resolve_key` only returns ids present in the tree.
    let Some(node) = tree.get(id) else {
        return Err(AxActionError::NotFound { key: key.clone() });
    };
    if has_hidden_self_or_ancestor(tree, id) {
        return Err(AxActionError::Hidden { key: key.clone() });
    }
    if node.state.disabled {
        return Err(AxActionError::Disabled { key: key.clone() });
    }
    if !is_supported(action, node.role, node.state) {
        return Err(AxActionError::UnsupportedAction {
            key: key.clone(),
            action,
            role: node.role,
        });
    }
    Ok(AxActionOutcome {
        key: key.clone(),
        action,
        role: node.role,
    })
}

/// Alias of [`apply`] following the crate's `verb_noun` free-function
/// naming (`build_tree`, `to_text_tree`, ...).
pub fn apply_action(
    tree: &AxTree,
    key: &AxKey,
    action: AxAction,
) -> Result<AxActionOutcome, AxActionError> {
    apply(tree, key, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{test_node, test_tree};
    use crate::model::AxState;
    use gudea_dom::NodeId;

    fn ax(index: u32) -> AxNodeId {
        AxNodeId::from_index(index)
    }

    fn state(focusable: bool, disabled: bool, expanded: bool, hidden: bool) -> AxState {
        AxState {
            focusable,
            disabled,
            expanded,
            hidden,
            ..AxState::default()
        }
    }

    /// Root (0) -> one button (1), keyed positionally by `Path([0])` unless a
    /// DOM mapping is supplied by the caller.
    fn button_tree(button_state: AxState, dom_map: &[(NodeId, AxNodeId)]) -> AxTree {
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
                    AxRole::Button,
                    "Press",
                    "",
                    button_state,
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            dom_map,
        )
    }

    fn button_key() -> AxKey {
        AxKey::Path(vec![0])
    }

    #[test]
    fn focus_and_activate_succeed_on_enabled_button() {
        let tree = button_tree(state(true, false, false, false), &[]);

        let outcome = apply(&tree, &button_key(), AxAction::Focus).unwrap();
        assert_eq!(
            outcome,
            AxActionOutcome {
                key: button_key(),
                action: AxAction::Focus,
                role: AxRole::Button,
            }
        );

        // The `_action` alias behaves identically.
        let outcome = apply_action(&tree, &button_key(), AxAction::Activate).unwrap();
        assert_eq!(outcome.action, AxAction::Activate);
        assert_eq!(outcome.role, AxRole::Button);
    }

    #[test]
    fn activate_succeeds_on_link_checkbox_and_radio() {
        for role in [AxRole::Link, AxRole::CheckBox, AxRole::Radio] {
            let tree = test_tree(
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
                        role,
                        "Target",
                        "",
                        state(true, false, false, false),
                        None,
                        Some(ax(0)),
                        vec![],
                    ),
                ],
                &[],
            );
            let outcome = apply(&tree, &button_key(), AxAction::Activate).unwrap();
            assert_eq!(outcome.role, role);
        }
    }

    #[test]
    fn expand_and_collapse_follow_current_expanded_state() {
        let collapsed = button_tree(state(true, false, false, false), &[]);
        assert!(apply(&collapsed, &button_key(), AxAction::Expand).is_ok());
        assert_eq!(
            apply(&collapsed, &button_key(), AxAction::Collapse),
            Err(AxActionError::UnsupportedAction {
                key: button_key(),
                action: AxAction::Collapse,
                role: AxRole::Button,
            })
        );

        let expanded = button_tree(state(true, false, true, false), &[]);
        assert!(apply(&expanded, &button_key(), AxAction::Collapse).is_ok());
        assert_eq!(
            apply(&expanded, &button_key(), AxAction::Expand),
            Err(AxActionError::UnsupportedAction {
                key: button_key(),
                action: AxAction::Expand,
                role: AxRole::Button,
            })
        );
    }

    #[test]
    fn set_value_succeeds_only_on_textbox() {
        let tree = test_tree(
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
                    AxRole::TextBox,
                    "Name",
                    "",
                    state(true, false, false, false),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        assert_eq!(
            apply(&tree, &button_key(), AxAction::SetValue),
            Ok(AxActionOutcome {
                key: button_key(),
                action: AxAction::SetValue,
                role: AxRole::TextBox,
            })
        );
        // A button cannot take a value.
        let tree = button_tree(state(true, false, false, false), &[]);
        assert_eq!(
            apply(&tree, &button_key(), AxAction::SetValue),
            Err(AxActionError::UnsupportedAction {
                key: button_key(),
                action: AxAction::SetValue,
                role: AxRole::Button,
            })
        );
        assert_eq!(AxAction::SetValue.to_string(), "set-value");
    }

    #[test]
    fn missing_keys_are_not_found() {
        let tree = button_tree(state(true, false, false, false), &[]);
        let missing_path = AxKey::Path(vec![5]);
        assert_eq!(
            apply(&tree, &missing_path, AxAction::Focus),
            Err(AxActionError::NotFound { key: missing_path })
        );
        // A DOM key against a tree without that DOM mapping is also missing.
        let missing_dom = AxKey::Dom(NodeId::from_index(9999));
        assert_eq!(
            apply(&tree, &missing_dom, AxAction::Activate),
            Err(AxActionError::NotFound { key: missing_dom })
        );
    }

    #[test]
    fn disabled_node_rejects_focus_and_activate() {
        let tree = button_tree(state(true, true, false, false), &[]);
        for action in [AxAction::Focus, AxAction::Activate, AxAction::Expand] {
            assert_eq!(
                apply(&tree, &button_key(), action),
                Err(AxActionError::Disabled { key: button_key() }),
                "action {action} on a disabled button"
            );
        }
    }

    #[test]
    fn hidden_node_and_child_of_hidden_ancestor_are_rejected() {
        // The node itself is hidden.
        let tree = button_tree(state(true, false, false, true), &[]);
        assert_eq!(
            apply(&tree, &button_key(), AxAction::Activate),
            Err(AxActionError::Hidden { key: button_key() })
        );

        // The button is visible, but its `Generic` parent is hidden.
        let tree = test_tree(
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
                    AxRole::Generic,
                    "",
                    "",
                    state(false, false, false, true),
                    None,
                    Some(ax(0)),
                    vec![ax(2)],
                ),
                test_node(
                    2,
                    AxRole::Button,
                    "Press",
                    "",
                    state(true, false, false, false),
                    None,
                    Some(ax(1)),
                    vec![],
                ),
            ],
            &[],
        );
        let key = AxKey::Path(vec![0, 0]);
        assert_eq!(
            apply(&tree, &key, AxAction::Activate),
            Err(AxActionError::Hidden { key })
        );
    }

    #[test]
    fn unsupported_actions_are_rejected_by_role_and_state() {
        // Paragraph: neither activatable nor focusable.
        let tree = test_tree(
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
                    "Text",
                    "",
                    AxState::default(),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        for action in [AxAction::Focus, AxAction::Activate, AxAction::Expand] {
            assert_eq!(
                apply(&tree, &button_key(), action),
                Err(AxActionError::UnsupportedAction {
                    key: button_key(),
                    action,
                    role: AxRole::Paragraph,
                }),
                "action {action} on a paragraph"
            );
        }

        // Generic with tabindex-style focusability: Focus is supported for
        // any role, but Activate/Expand are not.
        let tree = test_tree(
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
                    AxRole::Generic,
                    "",
                    "",
                    state(true, false, false, false),
                    None,
                    Some(ax(0)),
                    vec![],
                ),
            ],
            &[],
        );
        assert!(apply(&tree, &button_key(), AxAction::Focus).is_ok());
        assert!(matches!(
            apply(&tree, &button_key(), AxAction::Activate),
            Err(AxActionError::UnsupportedAction { .. })
        ));
    }

    #[test]
    fn dom_keys_resolve_through_the_tree_index() {
        let tree = button_tree(
            state(true, false, false, false),
            &[
                (NodeId::from_index(0), ax(0)),
                (NodeId::from_index(4), ax(1)),
            ],
        );
        let key = AxKey::Dom(NodeId::from_index(4));
        let outcome = apply(&tree, &key, AxAction::Activate).unwrap();
        assert_eq!(outcome.key, key);
        assert_eq!(outcome.role, AxRole::Button);
    }

    #[test]
    fn apply_never_mutates_the_tree() {
        let tree = button_tree(state(true, false, false, false), &[]);
        let before = tree.clone();
        let _ = apply(&tree, &button_key(), AxAction::Activate);
        let _ = apply(&tree, &AxKey::Path(vec![9]), AxAction::Focus);
        assert_eq!(tree, before);
    }

    #[test]
    fn error_key_and_display_are_stable() {
        let error = AxActionError::Disabled {
            key: AxKey::Dom(NodeId::from_index(3)),
        };
        assert_eq!(error.key(), &AxKey::Dom(NodeId::from_index(3)));
        assert_eq!(error.to_string(), "accessibility node dom#3 is disabled");

        let error = AxActionError::UnsupportedAction {
            key: AxKey::Path(vec![0]),
            action: AxAction::Activate,
            role: AxRole::Paragraph,
        };
        assert_eq!(
            error.to_string(),
            "action activate is not supported by Paragraph node path[0]"
        );
        assert_eq!(AxAction::Focus.to_string(), "focus");
    }
}
