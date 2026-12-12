//! Integration tests for the pure accessibility diff/action core.
//!
//! Every tree is built by [`build_tree`] from a real [`Document`] (and, for
//! bounds, a real layout), so stable keys are real DOM [`NodeId`]s.

use gudea_a11y::{
    apply, apply_action, build_tree, diff, AxAction, AxActionError, AxChange, AxKey, AxRole,
    AxUpdateFlags, NodeId,
};
use gudea_dom::Document;
use gudea_engine::style::{ComputedStyle, DisplayMode};
use gudea_layout::{layout_document, FixedWidthMeasurer, LayoutResult, StyleMap};

const NO_CHANGE: AxUpdateFlags = AxUpdateFlags {
    role: false,
    name: false,
    description: false,
    state: false,
    bounds: false,
    children: false,
};

fn updated(key: AxKey, changed: AxUpdateFlags) -> AxChange {
    AxChange::Updated { key, changed }
}

fn block_style() -> ComputedStyle {
    ComputedStyle {
        display: DisplayMode::Block,
        ..ComputedStyle::default()
    }
}

fn layout_of(doc: &Document, styles: &StyleMap) -> LayoutResult {
    layout_document(
        doc,
        doc.root(),
        styles,
        &FixedWidthMeasurer::new(),
        200.0,
        1000.0,
    )
    .expect("root is not display:none")
}

fn with_text(doc: &mut Document, tag: &str, text: &str) -> NodeId {
    let element = doc.create_element(tag);
    let text_node = doc.create_text(text);
    doc.append_child(element, text_node).unwrap();
    element
}

/// Document with a single `<button>` (containing `text`) under the root.
fn button_doc(text: &str) -> (Document, NodeId) {
    let mut doc = Document::new();
    let button = with_text(&mut doc, "button", text);
    let root = doc.root();
    doc.append_child(root, button).unwrap();
    (doc, button)
}

#[test]
fn identical_builds_have_empty_diff() {
    let (doc, _button) = button_doc("Press");
    let old = build_tree(&doc, None);
    let new = build_tree(&doc, None);
    assert_eq!(diff(&old, &new), Vec::<AxChange>::new());
}

#[test]
fn added_node_reports_dom_key_and_parent_children_flag() {
    let (mut doc, _button) = button_doc("Press");
    let old = build_tree(&doc, None);

    let paragraph = with_text(&mut doc, "p", "Later");
    let root = doc.root();
    doc.append_child(root, paragraph).unwrap();
    let new = build_tree(&doc, None);

    // New-tree pre-order first: root children changed, then the addition.
    // The pre-existing button is untouched.
    assert_eq!(
        diff(&old, &new),
        vec![
            updated(
                AxKey::Dom(doc.root()),
                AxUpdateFlags {
                    children: true,
                    ..NO_CHANGE
                },
            ),
            AxChange::Added {
                key: AxKey::Dom(paragraph),
            },
        ]
    );
}

#[test]
fn removed_node_reports_dom_key_after_detach() {
    let (mut doc, button) = button_doc("Press");
    let old = build_tree(&doc, None);

    let root = doc.root();
    doc.remove_child(root, button).unwrap();
    let new = build_tree(&doc, None);

    assert_eq!(
        diff(&old, &new),
        vec![
            updated(
                AxKey::Dom(root),
                AxUpdateFlags {
                    children: true,
                    ..NO_CHANGE
                },
            ),
            AxChange::Removed {
                key: AxKey::Dom(button),
            },
        ]
    );
}

#[test]
fn text_change_reports_name_only() {
    let (mut doc, button) = button_doc("Before");
    let old = build_tree(&doc, None);

    let text = doc.children(button)[0];
    doc.set_text_data(text, "After").unwrap();
    let new = build_tree(&doc, None);

    assert_eq!(
        diff(&old, &new),
        vec![updated(
            AxKey::Dom(button),
            AxUpdateFlags {
                name: true,
                ..NO_CHANGE
            },
        )]
    );
}

#[test]
fn disabling_reports_state_only() {
    let (mut doc, button) = button_doc("Press");
    let old = build_tree(&doc, None);

    doc.set_attribute(button, "disabled", "").unwrap();
    let new = build_tree(&doc, None);

    assert_eq!(
        diff(&old, &new),
        vec![updated(
            AxKey::Dom(button),
            AxUpdateFlags {
                state: true,
                ..NO_CHANGE
            },
        )]
    );
}

#[test]
fn laying_out_reports_bounds_only() {
    let (doc, button) = button_doc("Press");
    let plain = build_tree(&doc, None);

    let mut styles = StyleMap::new();
    styles.insert(button, block_style());
    let layout = layout_of(&doc, &styles);
    let laid_out = build_tree(&doc, Some(&layout));

    let changes = diff(&plain, &laid_out);
    // Same node set, roles, names and states: every entry is a bounds-only
    // update (the document root gains a border box too).
    assert!(!changes.is_empty());
    for change in &changes {
        assert_eq!(
            *change,
            updated(
                change.key().clone(),
                AxUpdateFlags {
                    bounds: true,
                    ..NO_CHANGE
                },
            )
        );
    }
    assert!(changes
        .iter()
        .any(|change| change.key() == &AxKey::Dom(button)));
}

#[test]
fn focus_and_activate_succeed_on_enabled_button() {
    let (doc, button) = button_doc("Press");
    let tree = build_tree(&doc, None);
    let key = AxKey::Dom(button);

    let outcome = apply_action(&tree, &key, AxAction::Focus).unwrap();
    assert_eq!(outcome.key, key);
    assert_eq!(outcome.action, AxAction::Focus);
    assert_eq!(outcome.role, AxRole::Button);

    // The `apply` alias is the same entry point.
    let outcome = apply(&tree, &key, AxAction::Activate).unwrap();
    assert_eq!(outcome.action, AxAction::Activate);
    assert_eq!(outcome.role, AxRole::Button);
}

#[test]
fn expand_and_collapse_follow_aria_expanded() {
    let mut doc = Document::new();
    let button = doc.create_element("button");
    doc.set_attribute(button, "aria-expanded", "false").unwrap();
    let root = doc.root();
    doc.append_child(root, button).unwrap();
    let tree = build_tree(&doc, None);
    let key = AxKey::Dom(button);

    assert!(apply(&tree, &key, AxAction::Expand).is_ok());
    assert_eq!(
        apply(&tree, &key, AxAction::Collapse),
        Err(AxActionError::UnsupportedAction {
            key: key.clone(),
            action: AxAction::Collapse,
            role: AxRole::Button,
        })
    );

    doc.set_attribute(button, "aria-expanded", "true").unwrap();
    let tree = build_tree(&doc, None);
    assert!(apply(&tree, &key, AxAction::Collapse).is_ok());
    assert!(matches!(
        apply(&tree, &key, AxAction::Expand),
        Err(AxActionError::UnsupportedAction { .. })
    ));
}

#[test]
fn action_errors_for_missing_disabled_and_unsupported() {
    let (mut doc, button) = button_doc("Press");
    let paragraph = with_text(&mut doc, "p", "Body");
    let root = doc.root();
    doc.append_child(root, paragraph).unwrap();
    let tree = build_tree(&doc, None);

    // Missing: a DOM id that belongs to no node in this tree.
    let missing = AxKey::Dom(NodeId::from_index(9999));
    assert_eq!(
        apply(&tree, &missing, AxAction::Activate),
        Err(AxActionError::NotFound {
            key: missing.clone(),
        })
    );

    // Unsupported: a paragraph is neither activatable nor focusable.
    let paragraph_key = AxKey::Dom(paragraph);
    assert_eq!(
        apply(&tree, &paragraph_key, AxAction::Activate),
        Err(AxActionError::UnsupportedAction {
            key: paragraph_key.clone(),
            action: AxAction::Activate,
            role: AxRole::Paragraph,
        })
    );
    assert_eq!(
        apply(&tree, &paragraph_key, AxAction::Focus),
        Err(AxActionError::UnsupportedAction {
            key: paragraph_key,
            action: AxAction::Focus,
            role: AxRole::Paragraph,
        })
    );

    // Disabled: the same button stops validating once disabled.
    doc.set_attribute(button, "disabled", "").unwrap();
    let tree = build_tree(&doc, None);
    let button_key = AxKey::Dom(button);
    assert_eq!(
        apply(&tree, &button_key, AxAction::Activate),
        Err(AxActionError::Disabled {
            key: button_key.clone(),
        })
    );
    assert_eq!(
        apply(&tree, &button_key, AxAction::Focus),
        Err(AxActionError::Disabled { key: button_key })
    );
}
