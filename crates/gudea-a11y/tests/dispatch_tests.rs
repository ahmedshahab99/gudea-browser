//! Integration tests for real dispatch ([`gudea_a11y::dispatch`]).
//!
//! These exercise the dispatcher's failure paths with hostile inputs:
//! unknown arena ids, detached nodes, trees that predate the document, and
//! listeners that remove the target mid-dispatch. The contract under test is
//! that every rejection is a typed [`AxDispatchError`], never a panic, and
//! that a successful dispatch really mutates the DOM.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gudea_a11y::{
    build_tree, control_value, dispatch, dispatch_simple, AxDispatch, AxDispatchError,
    AxDispatchOutcome, AxFocusState, NodeId,
};
use gudea_dom::{Document, EventRegistry, ListenerOptions};

fn el(doc: &mut Document, parent: NodeId, tag: &str) -> NodeId {
    let node = doc.create_element(tag);
    doc.append_child(parent, node).unwrap();
    node
}

fn disconnected_id() -> NodeId {
    NodeId::from_index(999_999)
}

#[test]
fn unknown_arena_id_is_stale_for_every_action() {
    let mut doc = Document::new();
    let tree = build_tree(&doc, None);
    let mut registry = EventRegistry::new();
    let mut focus = AxFocusState::new();
    for action in [
        AxDispatch::Click,
        AxDispatch::Focus,
        AxDispatch::SetValue("x".to_string()),
        AxDispatch::Increment,
        AxDispatch::Decrement,
    ] {
        assert_eq!(
            dispatch(
                &mut doc,
                &tree,
                &mut registry,
                &mut focus,
                disconnected_id(),
                action
            ),
            Err(AxDispatchError::StaleNode {
                node: disconnected_id()
            })
        );
    }
}

#[test]
fn detached_node_is_stale_even_when_absent_from_tree() {
    let mut doc = Document::new();
    let root = doc.root();
    let orphan = doc.create_element("button");
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, orphan, AxDispatch::Click),
        Err(AxDispatchError::StaleNode { node: orphan })
    );

    // Attach, build a tree containing it, then detach: the tree is stale
    // relative to the document, but the stale check runs first.
    doc.append_child(root, orphan).unwrap();
    let tree = build_tree(&doc, None);
    assert!(tree.find_by_node(orphan).is_some());
    doc.detach(orphan).unwrap();
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, orphan, AxDispatch::Focus),
        Err(AxDispatchError::StaleNode { node: orphan })
    );
}

#[test]
fn tree_predating_node_creation_yields_not_in_tree() {
    let mut doc = Document::new();
    let root = doc.root();
    let tree = build_tree(&doc, None);
    let late = el(&mut doc, root, "button");
    let mut focus = AxFocusState::new();
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, late, AxDispatch::Click),
        Err(AxDispatchError::NotInTree { node: late })
    );
}

#[test]
fn text_node_target_is_not_in_tree_not_a_panic() {
    let mut doc = Document::new();
    let root = doc.root();
    let text = doc.create_text("hello");
    doc.append_child(root, text).unwrap();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, text, AxDispatch::Click),
        Err(AxDispatchError::NotInTree { node: text })
    );
}

#[test]
fn document_root_is_connected_but_not_actionable() {
    let mut doc = Document::new();
    let root = doc.root();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();
    // The Document role is not activatable: a typed rejection, not a panic.
    assert!(matches!(
        dispatch_simple(&mut doc, &tree, &mut focus, root, AxDispatch::Click),
        Err(AxDispatchError::UnsupportedAction { .. })
    ));
}

#[test]
fn set_value_on_textarea_replaces_children_with_a_single_text_node() {
    let mut doc = Document::new();
    let root = doc.root();
    let area = el(&mut doc, root, "textarea");
    let first = doc.create_text("old ");
    doc.append_child(area, first).unwrap();
    let second = doc.create_text("content");
    doc.append_child(area, second).unwrap();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();

    let outcome = dispatch_simple(
        &mut doc,
        &tree,
        &mut focus,
        area,
        AxDispatch::SetValue("new value".to_string()),
    )
    .unwrap();
    assert_eq!(
        outcome,
        AxDispatchOutcome::SetValue {
            target: area,
            role: gudea_a11y::AxRole::TextBox,
            previous: "old content".to_string(),
            value: "new value".to_string(),
        }
    );
    assert_eq!(control_value(&doc, area), Some("new value".to_string()));
    // The old text nodes are gone entirely, not merely hidden.
    assert_eq!(doc.children(area).len(), 1);
    assert!(doc.parent(first).is_none());
    assert!(doc.parent(second).is_none());

    // Empty value leaves no children.
    let outcome = dispatch_simple(
        &mut doc,
        &tree,
        &mut focus,
        area,
        AxDispatch::SetValue(String::new()),
    )
    .unwrap();
    assert_eq!(
        outcome,
        AxDispatchOutcome::SetValue {
            target: area,
            role: gudea_a11y::AxRole::TextBox,
            previous: "new value".to_string(),
            value: String::new(),
        }
    );
    assert_eq!(control_value(&doc, area), Some(String::new()));
    assert!(doc.children(area).is_empty());
}

#[test]
fn set_value_on_input_writes_the_value_attribute() {
    let mut doc = Document::new();
    let root = doc.root();
    let input = el(&mut doc, root, "input");
    doc.set_attribute(input, "type", "text").unwrap();
    doc.set_attribute(input, "value", "before").unwrap();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();

    let outcome = dispatch_simple(
        &mut doc,
        &tree,
        &mut focus,
        input,
        AxDispatch::SetValue("after".to_string()),
    )
    .unwrap();
    assert_eq!(
        outcome,
        AxDispatchOutcome::SetValue {
            target: input,
            role: gudea_a11y::AxRole::TextBox,
            previous: "before".to_string(),
            value: "after".to_string(),
        }
    );
    assert_eq!(doc.attribute(input, "value"), Some("after"));
}

#[test]
fn set_value_on_button_is_unsupported_before_any_mutation() {
    let mut doc = Document::new();
    let root = doc.root();
    let button = el(&mut doc, root, "button");
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();
    let err = dispatch_simple(
        &mut doc,
        &tree,
        &mut focus,
        button,
        AxDispatch::SetValue("nope".to_string()),
    )
    .unwrap_err();
    assert!(matches!(err, AxDispatchError::UnsupportedAction { .. }));
    assert_eq!(err.node(), button);
    assert!(doc.attribute(button, "value").is_none());
}

#[test]
fn increment_decrement_step_and_clamp_numeric_inputs() {
    let mut doc = Document::new();
    let root = doc.root();
    let number = el(&mut doc, root, "input");
    doc.set_attribute(number, "type", "number").unwrap();
    doc.set_attribute(number, "value", "5").unwrap();
    doc.set_attribute(number, "min", "0").unwrap();
    doc.set_attribute(number, "max", "6").unwrap();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();

    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, number, AxDispatch::Increment),
        Ok(AxDispatchOutcome::SetValue {
            target: number,
            role: gudea_a11y::AxRole::TextBox,
            previous: "5".to_string(),
            value: "6".to_string(),
        })
    );
    // Clamped at max.
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, number, AxDispatch::Increment),
        Ok(AxDispatchOutcome::SetValue {
            target: number,
            role: gudea_a11y::AxRole::TextBox,
            previous: "6".to_string(),
            value: "6".to_string(),
        })
    );
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, number, AxDispatch::Decrement),
        Ok(AxDispatchOutcome::SetValue {
            target: number,
            role: gudea_a11y::AxRole::TextBox,
            previous: "6".to_string(),
            value: "5".to_string(),
        })
    );
    assert_eq!(doc.attribute(number, "value"), Some("5"));
}

#[test]
fn range_input_steps_through_the_generic_role_escape_hatch() {
    let mut doc = Document::new();
    let root = doc.root();
    let range = el(&mut doc, root, "input");
    doc.set_attribute(range, "type", "range").unwrap();
    doc.set_attribute(range, "value", "41").unwrap();
    let tree = build_tree(&doc, None);
    // Range inputs build to the Generic role; stepping must still work.
    assert_eq!(
        tree.find_node(range).unwrap().role,
        gudea_a11y::AxRole::Generic
    );
    let mut focus = AxFocusState::new();
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, range, AxDispatch::Increment),
        Ok(AxDispatchOutcome::SetValue {
            target: range,
            role: gudea_a11y::AxRole::Generic,
            previous: "41".to_string(),
            value: "42".to_string(),
        })
    );
    assert_eq!(doc.attribute(range, "value"), Some("42"));
}

#[test]
fn stepping_a_non_numeric_input_reports_previous_from_the_value_attribute() {
    let mut doc = Document::new();
    let root = doc.root();
    let text = el(&mut doc, root, "input");
    doc.set_attribute(text, "type", "text").unwrap();
    doc.set_attribute(text, "value", "abc").unwrap();
    let number = el(&mut doc, root, "input");
    doc.set_attribute(number, "type", "number").unwrap();
    doc.set_attribute(number, "value", "abc").unwrap();
    doc.set_attribute(number, "min", "10").unwrap();
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();

    // Non-numeric input type: unsupported, and the DOM is untouched.
    assert!(matches!(
        dispatch_simple(&mut doc, &tree, &mut focus, text, AxDispatch::Increment),
        Err(AxDispatchError::UnsupportedAction { .. })
    ));
    assert_eq!(doc.attribute(text, "value"), Some("abc"));

    // Numeric input with a non-numeric current value: treated as 0,
    // clamped up to min=10; the reported previous value is the raw
    // attribute text ("abc"), not the parsed fallback.
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, number, AxDispatch::Increment),
        Ok(AxDispatchOutcome::SetValue {
            target: number,
            role: gudea_a11y::AxRole::TextBox,
            previous: "abc".to_string(),
            value: "10".to_string(),
        })
    );
    assert_eq!(doc.attribute(number, "value"), Some("10"));
}

#[test]
fn click_fires_a_real_listener_and_reports_prevent_default() {
    let mut doc = Document::new();
    let root = doc.root();
    let button = el(&mut doc, root, "button");
    let tree = build_tree(&doc, None);

    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let mut registry = EventRegistry::new();
    registry.add_listener(button, "click", ListenerOptions::default(), move |ctx| {
        seen.fetch_add(1, Ordering::SeqCst);
        ctx.event_mut().prevent_default();
    });
    let mut focus = AxFocusState::new();
    let outcome = dispatch(
        &mut doc,
        &tree,
        &mut registry,
        &mut focus,
        button,
        AxDispatch::Click,
    )
    .unwrap();
    assert_eq!(
        outcome,
        AxDispatchOutcome::Click {
            target: button,
            role: gudea_a11y::AxRole::Button,
            event_type: "click",
            default_prevented: true,
        }
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn focus_records_previous_focus_across_dispatches() {
    let mut doc = Document::new();
    let root = doc.root();
    let first = el(&mut doc, root, "button");
    let second = el(&mut doc, root, "a");
    let tree = build_tree(&doc, None);
    let mut focus = AxFocusState::new();

    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, first, AxDispatch::Focus),
        Ok(AxDispatchOutcome::Focus {
            target: first,
            role: gudea_a11y::AxRole::Button,
            previous: None,
        })
    );
    assert_eq!(focus.focused(), Some(first));
    assert_eq!(
        dispatch_simple(&mut doc, &tree, &mut focus, second, AxDispatch::Focus),
        Ok(AxDispatchOutcome::Focus {
            target: second,
            role: gudea_a11y::AxRole::Link,
            previous: Some(first),
        })
    );
    assert_eq!(focus.focused(), Some(second));
}

#[test]
fn dispatch_never_panics_on_control_value_of_unknown_id() {
    let doc = Document::new();
    assert_eq!(control_value(&doc, disconnected_id()), None);
}
