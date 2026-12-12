//! Integration tests for the accessibility tree. All fixtures are real
//! [`Document`] / [`LayoutResult`] objects built with the first-party DOM,
//! engine and layout crates; no mocks.

use gudea_a11y::{
    build_tree, flatten, to_text_tree, AxNode, AxNodeId, AxRole, AxState, AxTree, NodeId,
};
use gudea_dom::Document;
use gudea_engine::style::{ComputedStyle, DisplayMode};
use gudea_layout::{layout_document, FixedWidthMeasurer, LayoutResult, StyleMap};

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

fn by_role(tree: &AxTree, role: AxRole) -> &AxNode {
    tree.nodes()
        .iter()
        .find(|node| node.role == role)
        .unwrap_or_else(|| panic!("no node with role {:?}", role))
}

fn with_text(doc: &mut Document, tag: &str, text: &str) -> NodeId {
    let element = doc.create_element(tag);
    let text_node = doc.create_text(text);
    doc.append_child(element, text_node).unwrap();
    element
}

fn attach(doc: &mut Document, parent: NodeId, child: NodeId) {
    doc.append_child(parent, child).unwrap();
}

fn attach_to_root(doc: &mut Document, child: NodeId) {
    let root = doc.root();
    doc.append_child(root, child).unwrap();
}

// --- Roles from tag names -------------------------------------------------

#[test]
fn empty_document_has_single_document_node() {
    let doc = Document::new();
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 1);
    assert_eq!(tree.root(), AxNodeId::from_index(0));
    let root = tree.get(tree.root()).unwrap();
    assert_eq!(root.role, AxRole::Document);
    assert_eq!(root.parent, None);
    assert!(root.children.is_empty());
    assert!(root.name.is_empty());
    assert!(root.state.is_empty());
    assert_eq!(root.bounds, None);
}

#[test]
fn headings_h1_through_h6_carry_levels_and_text_names() {
    let mut doc = Document::new();
    let root = doc.root();
    for level in 1..=6 {
        let heading = with_text(&mut doc, &format!("h{level}"), &format!("Title {level}"));
        attach(&mut doc, root, heading);
    }
    let tree = build_tree(&doc, None);
    let headings: Vec<&AxNode> = tree
        .nodes()
        .iter()
        .filter(|node| matches!(node.role, AxRole::Heading(_)))
        .collect();
    assert_eq!(headings.len(), 6);
    for (index, node) in headings.iter().enumerate() {
        let level = (index + 1) as u8;
        assert_eq!(node.role, AxRole::Heading(level));
        assert_eq!(node.name, format!("Title {level}"));
    }
}

#[test]
fn paragraph_and_generic_roles_from_tags() {
    let mut doc = Document::new();
    let root = doc.root();
    let paragraph = with_text(&mut doc, "p", "Body copy");
    let container = doc.create_element("section");
    attach(&mut doc, root, paragraph);
    attach(&mut doc, root, container);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Paragraph).name, "Body copy");
    assert_eq!(by_role(&tree, AxRole::Generic).children.len(), 0);
}

#[test]
fn anchor_is_link_and_focusable() {
    let mut doc = Document::new();
    let link = with_text(&mut doc, "a", "Read more");
    doc.set_attribute(link, "href", "/more").unwrap();
    attach_to_root(&mut doc, link);
    let tree = build_tree(&doc, None);
    let node = by_role(&tree, AxRole::Link);
    assert_eq!(node.name, "Read more");
    assert!(node.state.focusable);
}

#[test]
fn button_roles_from_button_and_input_types() {
    let mut doc = Document::new();
    let root = doc.root();
    let button = with_text(&mut doc, "button", "Press");
    attach(&mut doc, root, button);
    for kind in ["button", "submit", "reset"] {
        let input = doc.create_element("input");
        doc.set_attribute(input, "type", kind).unwrap();
        attach(&mut doc, root, input);
    }
    let tree = build_tree(&doc, None);
    let buttons: Vec<&AxNode> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::Button)
        .collect();
    assert_eq!(buttons.len(), 4);
    assert_eq!(buttons[0].name, "Press");
}

#[test]
fn textbox_roles_from_input_and_textarea() {
    let mut doc = Document::new();
    let root = doc.root();
    let plain_input = doc.create_element("input");
    attach(&mut doc, root, plain_input);
    for kind in [
        "text", "search", "tel", "url", "email", "password", "number",
    ] {
        let input = doc.create_element("input");
        doc.set_attribute(input, "type", kind).unwrap();
        attach(&mut doc, root, input);
    }
    let textarea = doc.create_element("textarea");
    attach(&mut doc, root, textarea);
    let tree = build_tree(&doc, None);
    let textboxes = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::TextBox)
        .count();
    assert_eq!(textboxes, 9);
}

#[test]
fn checkbox_and_radio_roles() {
    let mut doc = Document::new();
    let root = doc.root();
    let checkbox = doc.create_element("input");
    doc.set_attribute(checkbox, "type", "checkbox").unwrap();
    let radio = doc.create_element("input");
    doc.set_attribute(radio, "type", "radio").unwrap();
    attach(&mut doc, root, checkbox);
    attach(&mut doc, root, radio);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::CheckBox).role, AxRole::CheckBox);
    assert_eq!(by_role(&tree, AxRole::Radio).role, AxRole::Radio);
}

#[test]
fn list_and_list_item_roles() {
    let mut doc = Document::new();
    let root = doc.root();
    let list = doc.create_element("ul");
    attach(&mut doc, root, list);
    for text in ["One", "Two"] {
        let item = with_text(&mut doc, "li", text);
        attach(&mut doc, list, item);
    }
    let tree = build_tree(&doc, None);
    let list_node = by_role(&tree, AxRole::List);
    assert_eq!(list_node.children.len(), 2);
    let items: Vec<&str> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::ListItem)
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(items, ["One", "Two"]);
}

#[test]
fn table_structure_roles() {
    let mut doc = Document::new();
    let root = doc.root();
    let table = doc.create_element("table");
    let row = doc.create_element("tr");
    let cell = with_text(&mut doc, "td", "42");
    let header = with_text(&mut doc, "th", "Answer");
    attach(&mut doc, root, table);
    attach(&mut doc, table, row);
    attach(&mut doc, row, cell);
    attach(&mut doc, row, header);
    let tree = build_tree(&doc, None);
    let table_node = by_role(&tree, AxRole::Table);
    assert_eq!(table_node.children.len(), 1);
    assert_eq!(
        tree.get(table_node.children[0]).unwrap().role,
        AxRole::TableRow
    );
    let cells: Vec<&str> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::TableCell)
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(cells, ["42", "Answer"]);
}

#[test]
fn image_role_from_img() {
    let mut doc = Document::new();
    let image = doc.create_element("img");
    doc.set_attribute(image, "alt", "Company logo").unwrap();
    attach_to_root(&mut doc, image);
    let tree = build_tree(&doc, None);
    let node = by_role(&tree, AxRole::Image);
    assert_eq!(node.name, "Company logo");
    assert!(!node.state.focusable);
}

// --- ARIA roles -----------------------------------------------------------

#[test]
fn explicit_aria_role_overrides_tag() {
    let mut doc = Document::new();
    let element = with_text(&mut doc, "div", "Press");
    doc.set_attribute(element, "role", "button").unwrap();
    attach_to_root(&mut doc, element);
    let tree = build_tree(&doc, None);
    let node = by_role(&tree, AxRole::Button);
    assert_eq!(node.name, "Press");
    assert!(node.state.focusable);
}

#[test]
fn aria_heading_level_overrides_tag_level() {
    let mut doc = Document::new();
    let heading = with_text(&mut doc, "h2", "Section");
    doc.set_attribute(heading, "role", "heading").unwrap();
    doc.set_attribute(heading, "aria-level", "4").unwrap();
    attach_to_root(&mut doc, heading);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Heading(4)).name, "Section");
}

#[test]
fn aria_role_fallback_tokens_and_unknown_role() {
    let mut doc = Document::new();
    let first = with_text(&mut doc, "div", "One");
    doc.set_attribute(first, "role", "bogus button").unwrap();
    let second = with_text(&mut doc, "button", "Two");
    doc.set_attribute(second, "role", "totally-unknown")
        .unwrap();
    attach_to_root(&mut doc, first);
    attach_to_root(&mut doc, second);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Button).name, "One");
    assert_eq!(
        tree.nodes()
            .iter()
            .filter(|node| node.role == AxRole::Button)
            .count(),
        2
    );
}

#[test]
fn tag_and_attribute_matching_is_ascii_case_insensitive() {
    let mut doc = Document::new();
    let heading = doc.create_element("H1");
    doc.set_attribute(heading, "ROLE", "BUTTON").unwrap();
    doc.set_attribute(heading, "ARIA-LABEL", "  Click me  ")
        .unwrap();
    attach_to_root(&mut doc, heading);
    let tree = build_tree(&doc, None);
    let node = by_role(&tree, AxRole::Button);
    assert_eq!(node.name, "Click me");
}

#[test]
fn aria_table_role_tokens_map_to_table_roles() {
    let mut doc = Document::new();
    let root = doc.root();
    let grid = doc.create_element("div");
    doc.set_attribute(grid, "role", "grid").unwrap();
    let row = doc.create_element("div");
    doc.set_attribute(row, "role", "row").unwrap();
    let cell = with_text(&mut doc, "div", "A1");
    doc.set_attribute(cell, "role", "cell").unwrap();
    let header = with_text(&mut doc, "div", "Col");
    doc.set_attribute(header, "role", "columnheader").unwrap();
    attach(&mut doc, root, grid);
    attach(&mut doc, grid, row);
    attach(&mut doc, row, cell);
    attach(&mut doc, row, header);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Table).role, AxRole::Table);
    assert_eq!(by_role(&tree, AxRole::TableRow).role, AxRole::TableRow);
    assert_eq!(
        tree.nodes()
            .iter()
            .filter(|node| node.role == AxRole::TableCell)
            .count(),
        2
    );
}

// --- Names and descriptions ----------------------------------------------

#[test]
fn name_from_aria_label() {
    let mut doc = Document::new();
    let button = with_text(&mut doc, "button", "Ignored");
    doc.set_attribute(button, "aria-label", "  Save  ").unwrap();
    attach_to_root(&mut doc, button);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Button).name, "Save");
}

#[test]
fn name_from_alt_attribute() {
    let mut doc = Document::new();
    let image = doc.create_element("img");
    doc.set_attribute(image, "alt", "  Company logo  ").unwrap();
    attach_to_root(&mut doc, image);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Image).name, "Company logo");
}

#[test]
fn name_from_title_attribute() {
    let mut doc = Document::new();
    let link = doc.create_element("a");
    doc.set_attribute(link, "title", "  Home page  ").unwrap();
    attach_to_root(&mut doc, link);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Link).name, "Home page");
}

#[test]
fn name_from_descendant_text_is_whitespace_collapsed() {
    let mut doc = Document::new();
    let paragraph = with_text(&mut doc, "p", "  Hello \n  brave   world  ");
    attach_to_root(&mut doc, paragraph);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Paragraph).name, "Hello brave world");
}

#[test]
fn aria_label_beats_alt_and_content_text() {
    let mut doc = Document::new();
    let image = doc.create_element("img");
    doc.set_attribute(image, "alt", "Alt text").unwrap();
    doc.set_attribute(image, "aria-label", "Aria text").unwrap();
    attach_to_root(&mut doc, image);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Image).name, "Aria text");
}

#[test]
fn hidden_descendant_text_excluded_from_name() {
    let mut doc = Document::new();
    let button = doc.create_element("button");
    let shown = doc.create_text("Save ");
    let hidden = doc.create_element("span");
    doc.set_attribute(hidden, "aria-hidden", "true").unwrap();
    let hidden_text = doc.create_text(" icon");
    doc.append_child(button, shown).unwrap();
    doc.append_child(button, hidden).unwrap();
    doc.append_child(hidden, hidden_text).unwrap();
    attach_to_root(&mut doc, button);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Button).name, "Save");
    assert_eq!(tree.find_by_node(hidden), None);
}

#[test]
fn description_from_aria_description() {
    let mut doc = Document::new();
    let field = doc.create_element("div");
    doc.set_attribute(field, "role", "textbox").unwrap();
    doc.set_attribute(field, "aria-label", "Email").unwrap();
    doc.set_attribute(field, "aria-description", "We never share it")
        .unwrap();
    attach_to_root(&mut doc, field);
    let tree = build_tree(&doc, None);
    let node = by_role(&tree, AxRole::TextBox);
    assert_eq!(node.name, "Email");
    assert_eq!(node.description, "We never share it");
}

#[test]
fn description_from_aria_describedby() {
    let mut doc = Document::new();
    let root = doc.root();
    let first = with_text(&mut doc, "p", "First detail");
    let second = with_text(&mut doc, "p", "Second detail");
    doc.set_attribute(first, "id", "d1").unwrap();
    doc.set_attribute(second, "id", "d2").unwrap();
    let button = with_text(&mut doc, "button", "Go");
    doc.set_attribute(button, "aria-describedby", "d1 d2")
        .unwrap();
    attach(&mut doc, root, first);
    attach(&mut doc, root, second);
    attach(&mut doc, root, button);
    let tree = build_tree(&doc, None);
    assert_eq!(
        by_role(&tree, AxRole::Button).description,
        "First detail Second detail"
    );
}

#[test]
fn title_becomes_description_when_name_is_aria_label_or_alt() {
    let mut doc = Document::new();
    let root = doc.root();
    let link = doc.create_element("a");
    doc.set_attribute(link, "aria-label", "Open").unwrap();
    doc.set_attribute(link, "title", "Opens docs").unwrap();
    let image = doc.create_element("img");
    doc.set_attribute(image, "alt", "Logo").unwrap();
    doc.set_attribute(image, "title", "Company logo").unwrap();
    attach(&mut doc, root, link);
    attach(&mut doc, root, image);
    let tree = build_tree(&doc, None);
    assert_eq!(by_role(&tree, AxRole::Link).description, "Opens docs");
    assert_eq!(by_role(&tree, AxRole::Image).description, "Company logo");
}

// --- State ----------------------------------------------------------------

#[test]
fn checked_from_attribute_and_aria() {
    let mut doc = Document::new();
    let root = doc.root();
    let native = doc.create_element("input");
    doc.set_attribute(native, "type", "checkbox").unwrap();
    doc.set_attribute(native, "checked", "").unwrap();
    let plain = doc.create_element("input");
    doc.set_attribute(plain, "type", "checkbox").unwrap();
    let aria = doc.create_element("div");
    doc.set_attribute(aria, "role", "checkbox").unwrap();
    doc.set_attribute(aria, "aria-checked", "TRUE").unwrap();
    attach(&mut doc, root, native);
    attach(&mut doc, root, plain);
    attach(&mut doc, root, aria);
    let tree = build_tree(&doc, None);
    let checked: Vec<bool> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::CheckBox)
        .map(|node| node.state.checked)
        .collect();
    assert_eq!(checked, [true, false, true]);
}

#[test]
fn aria_checked_mixed_is_not_checked() {
    let mut doc = Document::new();
    let box_node = doc.create_element("div");
    doc.set_attribute(box_node, "role", "checkbox").unwrap();
    doc.set_attribute(box_node, "aria-checked", "mixed")
        .unwrap();
    attach_to_root(&mut doc, box_node);
    let tree = build_tree(&doc, None);
    assert!(!by_role(&tree, AxRole::CheckBox).state.checked);
}

#[test]
fn disabled_from_attribute_and_aria() {
    let mut doc = Document::new();
    let root = doc.root();
    let native = doc.create_element("button");
    doc.set_attribute(native, "disabled", "").unwrap();
    let aria = doc.create_element("button");
    doc.set_attribute(aria, "aria-disabled", "true").unwrap();
    let enabled = doc.create_element("button");
    attach(&mut doc, root, native);
    attach(&mut doc, root, aria);
    attach(&mut doc, root, enabled);
    let tree = build_tree(&doc, None);
    let buttons: Vec<&AxNode> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::Button)
        .collect();
    assert!(buttons[0].state.disabled);
    assert!(!buttons[0].state.focusable);
    assert!(buttons[1].state.disabled);
    assert!(!buttons[2].state.disabled);
    assert!(buttons[2].state.focusable);
}

#[test]
fn expanded_from_aria() {
    let mut doc = Document::new();
    let root = doc.root();
    let open = doc.create_element("button");
    doc.set_attribute(open, "aria-expanded", "true").unwrap();
    let closed = doc.create_element("button");
    doc.set_attribute(closed, "aria-expanded", "false").unwrap();
    attach(&mut doc, root, open);
    attach(&mut doc, root, closed);
    let tree = build_tree(&doc, None);
    let expanded: Vec<bool> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::Button)
        .map(|node| node.state.expanded)
        .collect();
    assert_eq!(expanded, [true, false]);
}

#[test]
fn pressed_from_aria() {
    let mut doc = Document::new();
    let root = doc.root();
    let on = doc.create_element("button");
    doc.set_attribute(on, "aria-pressed", "true").unwrap();
    let off = doc.create_element("button");
    doc.set_attribute(off, "aria-pressed", "false").unwrap();
    let plain = doc.create_element("button");
    attach(&mut doc, root, on);
    attach(&mut doc, root, off);
    attach(&mut doc, root, plain);
    let tree = build_tree(&doc, None);
    let pressed: Vec<bool> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::Button)
        .map(|node| node.state.pressed)
        .collect();
    assert_eq!(pressed, [true, false, false]);
}

#[test]
fn required_from_attribute_and_aria() {
    let mut doc = Document::new();
    let root = doc.root();
    let native = doc.create_element("input");
    doc.set_attribute(native, "required", "").unwrap();
    let aria = doc.create_element("div");
    doc.set_attribute(aria, "role", "textbox").unwrap();
    doc.set_attribute(aria, "aria-required", "true").unwrap();
    attach(&mut doc, root, native);
    attach(&mut doc, root, aria);
    let tree = build_tree(&doc, None);
    let required: Vec<bool> = tree
        .nodes()
        .iter()
        .filter(|node| node.role == AxRole::TextBox)
        .map(|node| node.state.required)
        .collect();
    assert_eq!(required, [true, true]);
}

#[test]
fn focusable_from_tabindex_and_disabled() {
    let mut doc = Document::new();
    let root = doc.root();
    let positive = doc.create_element("div");
    doc.set_attribute(positive, "tabindex", "0").unwrap();
    let negative = doc.create_element("div");
    doc.set_attribute(negative, "tabindex", "-1").unwrap();
    let invalid = doc.create_element("div");
    doc.set_attribute(invalid, "tabindex", "maybe").unwrap();
    attach(&mut doc, root, positive);
    attach(&mut doc, root, negative);
    attach(&mut doc, root, invalid);
    let tree = build_tree(&doc, None);
    let focusable: Vec<bool> = tree
        .nodes()
        .iter()
        .skip(1)
        .map(|node| node.state.focusable)
        .collect();
    assert_eq!(focusable, [true, false, false]);
}

#[test]
fn default_state_has_no_flags() {
    let state = AxState::default();
    assert!(state.is_empty());
    assert!(!state.focusable && !state.checked && !state.disabled);
    assert!(!state.expanded && !state.hidden && !state.required && !state.pressed);
}

// --- Hidden subtrees ------------------------------------------------------

#[test]
fn aria_hidden_subtree_omitted() {
    let mut doc = Document::new();
    let root = doc.root();
    let shown = with_text(&mut doc, "div", "visible");
    let hidden = doc.create_element("div");
    doc.set_attribute(hidden, "aria-hidden", "TRUE").unwrap();
    let child = with_text(&mut doc, "button", "invisible");
    attach(&mut doc, hidden, child);
    attach(&mut doc, root, shown);
    attach(&mut doc, root, hidden);
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 2);
    assert_eq!(tree.find_by_node(hidden), None);
    assert_eq!(tree.find_by_node(child), None);
    assert_eq!(tree.find_by_node(shown).unwrap().index(), 1);
}

#[test]
fn html_hidden_attribute_subtree_omitted() {
    let mut doc = Document::new();
    let hidden = doc.create_element("div");
    doc.set_attribute(hidden, "hidden", "").unwrap();
    let child = with_text(&mut doc, "p", "secret");
    doc.append_child(hidden, child).unwrap();
    attach_to_root(&mut doc, hidden);
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 1);
    assert_eq!(tree.find_by_node(child), None);
}

#[test]
fn inline_display_none_subtree_omitted() {
    let mut doc = Document::new();
    let root = doc.root();
    let shown = with_text(&mut doc, "p", "visible");
    let hidden = with_text(&mut doc, "p", "gone");
    doc.set_attribute(hidden, "style", "color: red; DISPLAY : NONE")
        .unwrap();
    attach(&mut doc, root, shown);
    attach(&mut doc, root, hidden);
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 2);
    assert_eq!(tree.find_by_node(hidden), None);
}

#[test]
fn hidden_input_type_omitted() {
    let mut doc = Document::new();
    let root = doc.root();
    let visible = doc.create_element("input");
    let hidden = doc.create_element("input");
    doc.set_attribute(hidden, "type", "HIDDEN").unwrap();
    attach(&mut doc, root, visible);
    attach(&mut doc, root, hidden);
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 2);
    assert_eq!(tree.find_by_node(hidden), None);
    assert_eq!(by_role(&tree, AxRole::TextBox).role, AxRole::TextBox);
}

#[test]
fn display_none_from_layout_omitted() {
    let mut doc = Document::new();
    let root = doc.root();
    let shown = with_text(&mut doc, "div", "visible");
    let hidden = with_text(&mut doc, "div", "secret");
    attach(&mut doc, root, shown);
    attach(&mut doc, root, hidden);
    let mut styles = StyleMap::new();
    styles.insert(shown, block_style());
    let hidden_style = ComputedStyle {
        display: DisplayMode::None,
        ..ComputedStyle::default()
    };
    styles.insert(hidden, hidden_style);
    let layout = layout_of(&doc, &styles);
    let tree = build_tree(&doc, Some(&layout));
    assert_eq!(tree.len(), 2);
    assert_eq!(tree.find_by_node(hidden), None);
    assert!(tree.find_by_node(shown).is_some());
}

// --- Layout interaction ---------------------------------------------------

#[test]
fn bounds_come_from_layout_boxes() {
    let mut doc = Document::new();
    let root = doc.root();
    let heading = with_text(&mut doc, "h1", "Title");
    let link = with_text(&mut doc, "a", "Link");
    attach(&mut doc, root, heading);
    attach(&mut doc, root, link);
    let mut styles = StyleMap::new();
    styles.insert(heading, block_style());
    styles.insert(link, block_style());
    let layout = layout_of(&doc, &styles);
    let tree = build_tree(&doc, Some(&layout));
    let expected_heading = layout.root.find_by_node(heading).unwrap().border_box;
    let expected_link = layout.root.find_by_node(link).unwrap().border_box;
    assert_ne!(expected_heading, expected_link);
    assert_eq!(
        tree.find_node(heading).unwrap().bounds,
        Some(expected_heading)
    );
    assert_eq!(tree.find_node(link).unwrap().bounds, Some(expected_link));
}

#[test]
fn document_bounds_from_layout_root() {
    let doc = Document::new();
    let layout = layout_of(&doc, &StyleMap::new());
    let tree = build_tree(&doc, Some(&layout));
    assert_eq!(
        tree.get(tree.root()).unwrap().bounds,
        Some(layout.root.border_box)
    );
}

#[test]
fn no_layout_yields_no_bounds() {
    let mut doc = Document::new();
    let heading = with_text(&mut doc, "h1", "Title");
    attach_to_root(&mut doc, heading);
    let tree = build_tree(&doc, None);
    assert!(tree.nodes().iter().all(|node| node.bounds.is_none()));
}

#[test]
fn layout_does_not_change_roles_or_names() {
    let mut doc = Document::new();
    let root = doc.root();
    let heading = with_text(&mut doc, "h1", "Title");
    let button = with_text(&mut doc, "button", "Go");
    attach(&mut doc, root, heading);
    attach(&mut doc, root, button);
    let mut styles = StyleMap::new();
    styles.insert(heading, block_style());
    styles.insert(button, block_style());
    let layout = layout_of(&doc, &styles);
    let plain = build_tree(&doc, None);
    let laid_out = build_tree(&doc, Some(&layout));
    let signature = |tree: &AxTree| {
        tree.nodes()
            .iter()
            .map(|node| (node.role, node.name.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(signature(&plain), signature(&laid_out));
}

// --- Queries and text view ------------------------------------------------

#[test]
fn flatten_is_deterministic_preorder() {
    let mut doc = Document::new();
    let root = doc.root();
    let heading = with_text(&mut doc, "h1", "A");
    let container = doc.create_element("div");
    let paragraph = with_text(&mut doc, "p", "B");
    let link = with_text(&mut doc, "a", "C");
    attach(&mut doc, root, heading);
    attach(&mut doc, root, container);
    attach(&mut doc, container, paragraph);
    attach(&mut doc, root, link);
    let tree = build_tree(&doc, None);
    assert_eq!(
        flatten(&tree),
        vec![
            tree.root(),
            tree.find_by_node(heading).unwrap(),
            tree.find_by_node(container).unwrap(),
            tree.find_by_node(paragraph).unwrap(),
            tree.find_by_node(link).unwrap(),
        ]
    );
    assert_eq!(flatten(&tree), tree.flatten());
}

#[test]
fn find_by_node_maps_dom_to_ax_ids() {
    let mut doc = Document::new();
    let heading = with_text(&mut doc, "h2", "Heading");
    attach_to_root(&mut doc, heading);
    let tree = build_tree(&doc, None);
    assert_eq!(tree.find_by_node(doc.root()), Some(tree.root()));
    let id = tree.find_by_node(heading).unwrap();
    assert_eq!(tree.get(id).unwrap().name, "Heading");
    assert_eq!(tree.find_node(heading).unwrap().id, id);
}

#[test]
fn find_by_node_unknown_returns_none() {
    let mut doc = Document::new();
    let text = doc.create_text("orphan");
    doc.append_child(doc.root(), text).unwrap();
    let tree = build_tree(&doc, None);
    assert_eq!(tree.find_by_node(NodeId::from_index(9999)), None);
    assert_eq!(tree.find_by_node(text), None);
}

#[test]
fn parent_and_child_links_are_consistent() {
    let mut doc = Document::new();
    let root = doc.root();
    let list = doc.create_element("ul");
    attach(&mut doc, root, list);
    for text in ["a", "b"] {
        let item = with_text(&mut doc, "li", text);
        attach(&mut doc, list, item);
    }
    let tree = build_tree(&doc, None);
    for node in tree.nodes() {
        if let Some(parent) = node.parent {
            assert!(tree.get(parent).unwrap().children.contains(&node.id));
        }
        for &child in &node.children {
            assert_eq!(tree.get(child).unwrap().parent, Some(node.id));
        }
    }
    assert_eq!(tree.get(tree.root()).unwrap().parent, None);
}

#[test]
fn to_text_tree_matches_snapshot() {
    let mut doc = Document::new();
    let root = doc.root();
    let heading = with_text(&mut doc, "h1", "Hello");
    let paragraph = with_text(&mut doc, "p", "World");
    attach(&mut doc, root, heading);
    attach(&mut doc, root, paragraph);
    let tree = build_tree(&doc, None);
    let expected = "Document\n  Heading(1) \"Hello\"\n  Paragraph \"World\"\n";
    assert_eq!(to_text_tree(&tree), expected);
    assert_eq!(tree.to_text_tree(), expected);
}

#[test]
fn comments_and_text_nodes_are_not_ax_nodes() {
    let mut doc = Document::new();
    let text = doc.create_text("orphan");
    let comment = doc.create_comment("note");
    doc.append_child(doc.root(), text).unwrap();
    doc.append_child(doc.root(), comment).unwrap();
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 1);
    assert_eq!(tree.nodes()[0].role, AxRole::Document);
    assert!(tree.nodes()[0].name.is_empty());
    assert_eq!(tree.find_by_node(text), None);
}

#[test]
fn deep_tree_builds_and_flattens() {
    let mut doc = Document::new();
    let mut parent = doc.root();
    for _ in 0..300 {
        let div = doc.create_element("div");
        doc.append_child(parent, div).unwrap();
        parent = div;
    }
    let tree = build_tree(&doc, None);
    assert_eq!(tree.len(), 301);
    let flat = flatten(&tree);
    assert_eq!(flat.len(), 301);
    assert_eq!(flat[0], tree.root());
    assert_eq!(flat[300], AxNodeId::from_index(300));
    let mut depth = 0;
    let mut cursor = tree.get(flat[300]).unwrap().parent;
    while let Some(id) = cursor {
        depth += 1;
        cursor = tree.get(id).unwrap().parent;
    }
    assert_eq!(depth, 300);
}

#[test]
fn building_same_dom_twice_is_deterministic() {
    let mut doc = Document::new();
    let root = doc.root();
    let heading = with_text(&mut doc, "h1", "Title");
    let list = doc.create_element("ul");
    let item = with_text(&mut doc, "li", "Item");
    attach(&mut doc, root, heading);
    attach(&mut doc, root, list);
    attach(&mut doc, list, item);
    let first = build_tree(&doc, None);
    let second = build_tree(&doc, None);
    assert_eq!(first, second);
    assert_eq!(first.flatten(), second.flatten());
}

#[test]
fn ax_node_id_exposes_index_and_display() {
    let id = AxNodeId::from_index(7);
    assert_eq!(id.index(), 7);
    assert_eq!(id.to_string(), "a7");
}
