//! Integration tests for mutation observers: options filtering, batching,
//! explicit delivery, and record contents. All assertions use the public API.

use gudea_dom::{
    Document, MutationObserverOptions, MutationRecordType, NodeData, NodeId, ObserverId,
};

/// Builds `root -> a(text "abc")` plus a detached `b`, returns (doc, root, a, text, b).
fn fixture() -> (Document, NodeId, NodeId, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.root();
    let a = doc.create_element("a");
    let text = doc.create_text("abc");
    let b = doc.create_element("b");
    doc.append_child(root, a).unwrap();
    doc.append_child(a, text).unwrap();
    (doc, root, a, text, b)
}

#[test]
fn observe_requires_existing_target() {
    let mut doc = Document::new();
    let ghost = NodeId::from_index(99);
    assert_eq!(
        doc.observe(ghost, MutationObserverOptions::new()),
        Err(gudea_dom::DomError::UnknownNode(ghost))
    );
    assert_eq!(doc.observer_count(), 0);
}

#[test]
fn child_list_append_records_added_node() {
    let (mut doc, root, _a, _text, b) = fixture();
    let id = doc
        .observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    doc.append_child(root, b).unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].observer, id);
    assert_eq!(records[0].record_type, MutationRecordType::ChildList);
    assert_eq!(records[0].target, root);
    assert_eq!(records[0].added_nodes, vec![b]);
    assert!(records[0].removed_nodes.is_empty());
    assert_eq!(records[0].old_value, None);
    assert_eq!(records[0].attribute_name, None);
}

#[test]
fn child_list_remove_records_removed_node() {
    let (mut doc, root, a, _text, _b) = fixture();
    doc.observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    doc.remove_child(root, a).unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record_type, MutationRecordType::ChildList);
    assert_eq!(records[0].target, root);
    assert!(records[0].added_nodes.is_empty());
    assert_eq!(records[0].removed_nodes, vec![a]);
}

#[test]
fn records_are_batched_until_explicit_delivery() {
    let (mut doc, root, _a, _text, b) = fixture();
    doc.observe(root, MutationObserverOptions::new().child_list())
        .unwrap();

    doc.append_child(root, b).unwrap();
    doc.detach(b).unwrap();
    doc.append_child(root, b).unwrap();
    assert_eq!(doc.pending_record_count(), 3);

    let first = doc.take_records();
    assert_eq!(first.len(), 3);
    assert_eq!(doc.pending_record_count(), 0);
    assert!(doc.take_records().is_empty());

    doc.detach(b).unwrap();
    assert_eq!(doc.pending_record_count(), 1);
    // `deliver` is the microtask-checkpoint alias of `take_records`.
    let second = doc.deliver();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].removed_nodes, vec![b]);
    assert_eq!(doc.pending_record_count(), 0);
}

#[test]
fn clear_records_discards_without_delivering() {
    let (mut doc, root, a, _text, _b) = fixture();
    doc.observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    doc.remove_child(root, a).unwrap();
    assert_eq!(doc.pending_record_count(), 1);
    doc.clear_records();
    assert_eq!(doc.pending_record_count(), 0);
    assert!(doc.deliver().is_empty());
}

#[test]
fn subtree_false_only_observes_the_target_node() {
    let (mut doc, root, a, text, b) = fixture();
    doc.observe(a, MutationObserverOptions::new().child_list())
        .unwrap();

    // Mutation on `root` (ancestor) and on `text` (descendant) are ignored.
    doc.append_child(root, b).unwrap();
    doc.set_text_data(text, "xyz").unwrap();
    assert_eq!(doc.pending_record_count(), 0);

    // Only a direct child-list mutation on `a` is observed.
    let c = doc.create_element("c");
    doc.append_child(a, c).unwrap();
    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].target, a);
    assert_eq!(records[0].added_nodes, vec![c]);
}

#[test]
fn subtree_true_observes_descendant_mutations() {
    let (mut doc, root, a, text, _b) = fixture();
    doc.observe(root, MutationObserverOptions::new().child_list().subtree())
        .unwrap();
    doc.observe(
        root,
        MutationObserverOptions::new().character_data().subtree(),
    )
    .unwrap();

    let c = doc.create_element("c");
    doc.append_child(a, c).unwrap();
    doc.set_text_data(text, "abc!").unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].record_type, MutationRecordType::ChildList);
    assert_eq!(records[0].target, a);
    assert_eq!(records[1].record_type, MutationRecordType::CharacterData);
    assert_eq!(records[1].target, text);
}

#[test]
fn attributes_records_name_and_old_values() {
    let (mut doc, _root, a, _text, _b) = fixture();
    doc.observe(a, MutationObserverOptions::new().attribute_old_value())
        .unwrap();

    // New attribute: no old value.
    doc.set_attribute(a, "id", "one").unwrap();
    // Replace: old value is "one".
    doc.set_attribute(a, "ID", "two").unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].record_type, MutationRecordType::Attributes);
    assert_eq!(records[0].attribute_name.as_deref(), Some("id"));
    assert_eq!(records[0].old_value, None);
    assert_eq!(records[1].attribute_name.as_deref(), Some("ID"));
    assert_eq!(records[1].old_value.as_deref(), Some("one"));
}

#[test]
fn attribute_filter_limits_records() {
    let (mut doc, _root, a, _text, _b) = fixture();
    doc.observe(a, MutationObserverOptions::new().attribute_filter(&["id"]))
        .unwrap();

    doc.set_attribute(a, "class", "x").unwrap();
    assert_eq!(doc.pending_record_count(), 0);
    doc.set_attribute(a, "ID", "kept").unwrap();
    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].attribute_name.as_deref(), Some("ID"));
}

#[test]
fn removing_an_attribute_records_its_old_value() {
    let (mut doc, _root, a, _text, _b) = fixture();
    doc.set_attribute(a, "title", "hello").unwrap();
    doc.clear_records(); // ignore the set that predates the observer
    doc.observe(a, MutationObserverOptions::new().attribute_old_value())
        .unwrap();

    doc.remove_attribute(a, "TITLE").unwrap();
    // Removing a non-existent attribute queues no record (DOM behaviour).
    doc.remove_attribute(a, "title").unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record_type, MutationRecordType::Attributes);
    assert_eq!(records[0].attribute_name.as_deref(), Some("TITLE"));
    assert_eq!(records[0].old_value.as_deref(), Some("hello"));
}

#[test]
fn character_data_old_value_is_recorded() {
    let (mut doc, _root, _a, text, _b) = fixture();
    let first = doc
        .observe(text, MutationObserverOptions::new().character_data())
        .unwrap();
    doc.set_text_data(text, "abcd").unwrap();
    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record_type, MutationRecordType::CharacterData);
    assert_eq!(records[0].target, text);
    assert_eq!(records[0].old_value, None);

    // Remove the first observer so only the old-value observer remains.
    assert!(doc.disconnect_observer(first));
    doc.observe(
        text,
        MutationObserverOptions::new().character_data_old_value(),
    )
    .unwrap();
    doc.set_text_data(text, "abcde").unwrap();
    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].old_value.as_deref(), Some("abcd"));
}

#[test]
fn append_text_merge_records_character_data() {
    let (mut doc, root, _a, _text, _b) = fixture();
    let empty = doc.create_element("p");
    doc.append_child(root, empty).unwrap();
    doc.clear_records();

    doc.observe(
        empty,
        MutationObserverOptions::new()
            .child_list()
            .character_data()
            .subtree(),
    )
    .unwrap();

    // First append creates a new text node -> childList on `empty`.
    doc.append_text(empty, "hello ").unwrap();
    // Second append merges into the trailing text node -> characterData.
    doc.append_text(empty, "world").unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].record_type, MutationRecordType::ChildList);
    assert_eq!(records[1].record_type, MutationRecordType::CharacterData);
    assert_eq!(records[1].old_value, None);
    assert_eq!(doc.text_content(empty), "hello world");
}

#[test]
fn moving_node_records_detach_then_attach() {
    let mut doc = Document::new();
    let root = doc.root();
    let p1 = doc.create_element("p1");
    let p2 = doc.create_element("p2");
    let child = doc.create_element("child");
    doc.append_child(root, p1).unwrap();
    doc.append_child(root, p2).unwrap();
    doc.append_child(p1, child).unwrap();
    doc.clear_records();

    doc.observe(root, MutationObserverOptions::new().child_list().subtree())
        .unwrap();
    doc.append_child(p2, child).unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].target, p1);
    assert_eq!(records[0].removed_nodes, vec![child]);
    assert_eq!(records[1].target, p2);
    assert_eq!(records[1].added_nodes, vec![child]);
}

#[test]
fn disconnect_stops_future_records_but_keeps_past_ones() {
    let (mut doc, root, a, _text, _b) = fixture();
    let id = doc
        .observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    doc.remove_child(root, a).unwrap();
    assert_eq!(doc.pending_record_count(), 1);

    assert!(doc.disconnect_observer(id));
    assert!(!doc.disconnect_observer(id));
    assert_eq!(doc.observer_count(), 0);

    let c = doc.create_element("c");
    doc.append_child(root, c).unwrap();
    // Queued record from before disconnect is still delivered.
    let records = doc.take_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].observer, id);
    assert_eq!(records[0].removed_nodes, vec![a]);
}

#[test]
fn two_observers_get_distinct_records() {
    let (mut doc, root, a, _text, _b) = fixture();
    let child_only = doc
        .observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    let attr_only = doc
        .observe(
            root,
            MutationObserverOptions::new()
                .attributes()
                .subtree()
                .attribute_old_value(),
        )
        .unwrap();
    assert_ne!(child_only, attr_only);
    assert!(child_only.index() < attr_only.index());

    doc.set_attribute(a, "id", "x").unwrap();
    doc.remove_child(root, a).unwrap();

    let records = doc.take_records();
    assert_eq!(records.len(), 2);
    // Attribute record from the second observer was queued first.
    assert_eq!(records[0].observer, attr_only);
    assert_eq!(records[0].record_type, MutationRecordType::Attributes);
    assert_eq!(records[1].observer, child_only);
    assert_eq!(records[1].record_type, MutationRecordType::ChildList);
}

#[test]
fn observer_ids_display_deterministically() {
    let (mut doc, root, _a, _text, _b) = fixture();
    let id: ObserverId = doc
        .observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    assert_eq!(format!("{id}"), "observer#0");
    assert_eq!(id.index(), 0);
}

#[test]
fn record_debug_is_stable_and_node_data_still_valid() {
    let (mut doc, root, _a, _text, b) = fixture();
    doc.observe(root, MutationObserverOptions::new().child_list())
        .unwrap();
    doc.append_child(root, b).unwrap();
    let records = doc.take_records();
    let text = format!("{:?}", records[0]);
    assert!(text.contains("ChildList"));
    assert!(matches!(doc.data(b), Some(NodeData::Element { .. })));
}
