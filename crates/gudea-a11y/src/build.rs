//! Construction of an [`AxTree`] from DOM and layout data.

use std::collections::HashMap;

use gudea_dom::{Document, NodeData, NodeId};
use gudea_layout::{LayoutResult, Rect};

use crate::model::{AxNode, AxNodeId, AxRole, AxState, AxTree};

/// Builds an accessibility tree for `doc`, optionally using `layout` for
/// bounds and for detecting stylesheet-driven `display: none` subtrees.
///
/// Traversal is document-order DFS. Hidden subtrees are omitted in full.
/// Text and comment nodes do not become [`AxNode`]s; their text contributes to
/// the accessible name of content-named ancestors.
pub fn build_tree(doc: &Document, layout: Option<&LayoutResult>) -> AxTree {
    let ctx = Ctx::new(doc, layout);
    let mut nodes = Vec::new();
    let mut by_node = HashMap::new();
    let root = build_subtree(doc, doc.root(), None, &ctx, &mut nodes, &mut by_node)
        .expect("the DOM document node always produces the Document ax node");
    AxTree::new(root, nodes, by_node)
}

/// Shared, immutable inputs used while naming and pruning.
struct Ctx<'a> {
    doc: &'a Document,
    /// Border box of every laid-out DOM node.
    boxes: HashMap<NodeId, Rect>,
    has_layout: bool,
}

impl<'a> Ctx<'a> {
    fn new(doc: &'a Document, layout: Option<&LayoutResult>) -> Self {
        let mut boxes = HashMap::new();
        if let Some(result) = layout {
            collect_boxes(&result.root, &mut boxes);
        }
        Ctx {
            doc,
            boxes,
            has_layout: layout.is_some(),
        }
    }

    /// Whether `id` starts a subtree that must be omitted.
    fn is_hidden(&self, id: NodeId) -> bool {
        match self.doc.data(id) {
            Some(NodeData::Document) => return false,
            Some(NodeData::Element { .. }) => {}
            // Text, comments and doctypes are not accessibility nodes.
            _ => return true,
        }
        if attr_is_true(self.doc, id, "aria-hidden") {
            return true;
        }
        if self.doc.attribute(id, "hidden").is_some() {
            return true;
        }
        if self
            .doc
            .attribute(id, "type")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("hidden"))
        {
            return true;
        }
        if is_display_none_inline(self.doc.attribute(id, "style")) {
            return true;
        }
        // The box builder prunes `display: none` from stylesheets; absence of
        // a box therefore means the element is not rendered. This also means
        // a layout built for a subtree prunes nodes outside that subtree.
        self.has_layout && !self.boxes.contains_key(&id)
    }
}

fn collect_boxes(box_tree: &gudea_layout::LayoutBox, out: &mut HashMap<NodeId, Rect>) {
    if let Some(id) = box_tree.node {
        out.entry(id).or_insert(box_tree.border_box);
    }
    for child in &box_tree.children {
        collect_boxes(child, out);
    }
}

fn build_subtree(
    doc: &Document,
    dom_id: NodeId,
    parent: Option<AxNodeId>,
    ctx: &Ctx<'_>,
    nodes: &mut Vec<AxNode>,
    by_node: &mut HashMap<NodeId, AxNodeId>,
) -> Option<AxNodeId> {
    if ctx.is_hidden(dom_id) {
        return None;
    }
    let is_document = matches!(doc.data(dom_id), Some(NodeData::Document));
    let role = if is_document {
        AxRole::Document
    } else {
        role_from_aria(doc, dom_id, role_from_tag(doc, dom_id))
    };

    let title = attr_trimmed(doc, dom_id, "title");
    let (name, name_source) = compute_name(doc, dom_id, role, title.as_deref(), ctx);
    let description = if is_document {
        String::new()
    } else {
        compute_description(doc, dom_id, name_source, title.as_deref(), ctx)
    };
    let state = if is_document {
        AxState::default()
    } else {
        compute_state(doc, dom_id, role)
    };
    let bounds = ctx.boxes.get(&dom_id).copied();

    let id = AxNodeId(nodes.len() as u32);
    nodes.push(AxNode {
        id,
        role,
        name,
        description,
        state,
        bounds,
        parent,
        children: Vec::new(),
    });
    by_node.insert(dom_id, id);

    let mut children = Vec::new();
    for &child in doc.children(dom_id) {
        if !matches!(doc.data(child), Some(NodeData::Element { .. })) {
            continue;
        }
        if let Some(child_id) = build_subtree(doc, child, Some(id), ctx, nodes, by_node) {
            children.push(child_id);
        }
    }
    nodes[id.index()].children = children;
    Some(id)
}

/// Where an accessible name came from; `title` is a fallback name and becomes
/// the description when a stronger source supplied the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameSource {
    AriaLabel,
    Alt,
    Title,
    Content,
    None,
}

fn compute_name(
    doc: &Document,
    id: NodeId,
    role: AxRole,
    title: Option<&str>,
    ctx: &Ctx<'_>,
) -> (String, NameSource) {
    if let Some(label) = attr_trimmed(doc, id, "aria-label") {
        return (label, NameSource::AriaLabel);
    }
    if role == AxRole::Image {
        if let Some(alt) = attr_trimmed(doc, id, "alt") {
            return (alt, NameSource::Alt);
        }
    }
    if let Some(title) = title.filter(|s| !s.is_empty()) {
        return (title.to_string(), NameSource::Title);
    }
    if role.name_from_content() {
        let text = collapse_whitespace(&visible_text(doc, id, ctx));
        if !text.is_empty() {
            return (text, NameSource::Content);
        }
    }
    (String::new(), NameSource::None)
}

fn compute_description(
    doc: &Document,
    id: NodeId,
    name_source: NameSource,
    title: Option<&str>,
    ctx: &Ctx<'_>,
) -> String {
    if let Some(description) = attr_trimmed(doc, id, "aria-description") {
        return description;
    }
    if let Some(ids) = attr_trimmed(doc, id, "aria-describedby") {
        let parts: Vec<String> = ids
            .split_whitespace()
            .filter_map(|ref_id| element_by_id(doc, ref_id))
            .map(|node| collapse_whitespace(&visible_text(doc, node, ctx)))
            .filter(|text| !text.is_empty())
            .collect();
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    if matches!(name_source, NameSource::AriaLabel | NameSource::Alt) {
        if let Some(title) = title.filter(|s| !s.is_empty()) {
            return title.to_string();
        }
    }
    String::new()
}

fn compute_state(doc: &Document, id: NodeId, role: AxRole) -> AxState {
    let disabled =
        doc.attribute(id, "disabled").is_some() || attr_is_true(doc, id, "aria-disabled");
    let checked = attr_is_true(doc, id, "aria-checked") || doc.attribute(id, "checked").is_some();
    let expanded = attr_is_true(doc, id, "aria-expanded");
    let pressed = attr_is_true(doc, id, "aria-pressed");
    let required =
        doc.attribute(id, "required").is_some() || attr_is_true(doc, id, "aria-required");
    let tabindex_focusable = doc
        .attribute(id, "tabindex")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .is_some_and(|n| n >= 0);
    let focusable = !disabled
        && (tabindex_focusable
            || matches!(
                role,
                AxRole::Link | AxRole::Button | AxRole::TextBox | AxRole::CheckBox | AxRole::Radio
            ));
    AxState {
        focusable,
        checked,
        disabled,
        expanded,
        // Hidden subtrees are omitted by `build_tree`.
        hidden: false,
        required,
        pressed,
    }
}

fn role_from_tag(doc: &Document, id: NodeId) -> AxRole {
    let tag = doc.tag_name(id).unwrap_or("").to_ascii_lowercase();
    match tag.as_str() {
        "h1" => AxRole::Heading(1),
        "h2" => AxRole::Heading(2),
        "h3" => AxRole::Heading(3),
        "h4" => AxRole::Heading(4),
        "h5" => AxRole::Heading(5),
        "h6" => AxRole::Heading(6),
        "p" => AxRole::Paragraph,
        "a" => AxRole::Link,
        "button" => AxRole::Button,
        "input" => input_role(doc, id),
        "textarea" => AxRole::TextBox,
        "ul" | "ol" | "menu" => AxRole::List,
        "li" => AxRole::ListItem,
        "table" => AxRole::Table,
        "tr" => AxRole::TableRow,
        "td" | "th" => AxRole::TableCell,
        "img" => AxRole::Image,
        _ => AxRole::Generic,
    }
}

fn input_role(doc: &Document, id: NodeId) -> AxRole {
    let kind = doc
        .attribute(id, "type")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match kind.as_str() {
        "" | "text" | "search" | "tel" | "url" | "email" | "password" | "number" => AxRole::TextBox,
        "checkbox" => AxRole::CheckBox,
        "radio" => AxRole::Radio,
        "button" | "submit" | "reset" => AxRole::Button,
        _ => AxRole::Generic,
    }
}

fn role_from_aria(doc: &Document, id: NodeId, tag_role: AxRole) -> AxRole {
    let Some(roles) = attr_trimmed(doc, id, "role") else {
        return tag_role;
    };
    for token in roles.split_whitespace() {
        match token.to_ascii_lowercase().as_str() {
            "document" => return AxRole::Document,
            "heading" => {
                let level = doc
                    .attribute(id, "aria-level")
                    .and_then(|v| v.trim().parse::<u8>().ok())
                    .unwrap_or(2);
                return AxRole::Heading(level);
            }
            "paragraph" => return AxRole::Paragraph,
            "link" => return AxRole::Link,
            "button" => return AxRole::Button,
            "textbox" | "searchbox" => return AxRole::TextBox,
            "checkbox" => return AxRole::CheckBox,
            "radio" => return AxRole::Radio,
            "list" => return AxRole::List,
            "listitem" => return AxRole::ListItem,
            "table" | "grid" => return AxRole::Table,
            "row" => return AxRole::TableRow,
            "cell" | "gridcell" | "columnheader" | "rowheader" => return AxRole::TableCell,
            "img" => return AxRole::Image,
            "generic" | "presentation" | "none" => return AxRole::Generic,
            _ => {}
        }
    }
    tag_role
}

/// Concatenates text from the visible part of a DOM subtree. `<img>` elements
/// contribute their `alt` text.
fn visible_text(doc: &Document, id: NodeId, ctx: &Ctx<'_>) -> String {
    match doc.data(id) {
        Some(NodeData::Text(text)) => text.clone(),
        Some(NodeData::Comment(_)) | Some(NodeData::Doctype { .. }) | None => String::new(),
        Some(NodeData::Document)
        | Some(NodeData::DocumentFragment)
        | Some(NodeData::Element { .. }) => {
            if ctx.is_hidden(id) {
                return String::new();
            }
            let mut out = String::new();
            if doc
                .tag_name(id)
                .is_some_and(|t| t.eq_ignore_ascii_case("img"))
            {
                if let Some(alt) = attr_trimmed(doc, id, "alt") {
                    out.push_str(&alt);
                }
            }
            for &child in doc.children(id) {
                out.push_str(&visible_text(doc, child, ctx));
            }
            out
        }
    }
}

fn element_by_id(doc: &Document, target: &str) -> Option<NodeId> {
    fn walk(doc: &Document, id: NodeId, target: &str) -> Option<NodeId> {
        for &child in doc.children(id) {
            if doc
                .attribute(child, "id")
                .is_some_and(|value| value == target)
            {
                return Some(child);
            }
            if let Some(found) = walk(doc, child, target) {
                return Some(found);
            }
        }
        None
    }
    walk(doc, doc.root(), target)
}

fn attr_trimmed(doc: &Document, id: NodeId, name: &str) -> Option<String> {
    doc.attribute(id, name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn attr_is_true(doc: &Document, id: NodeId, name: &str) -> bool {
    doc.attribute(id, name)
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}

fn is_display_none_inline(style: Option<&str>) -> bool {
    let Some(style) = style else {
        return false;
    };
    for declaration in style.split(';') {
        let mut parts = declaration.splitn(2, ':');
        let property = parts.next().unwrap_or("").trim();
        let value = parts.next().unwrap_or("").trim();
        if property.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none") {
            return true;
        }
    }
    false
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_whitespace = false;
    for c in input.chars() {
        if c.is_whitespace() {
            if !in_whitespace && !out.is_empty() {
                out.push(' ');
            }
            in_whitespace = true;
        } else {
            out.push(c);
            in_whitespace = false;
        }
    }
    // A run of trailing whitespace already emitted its single separator.
    if out.ends_with(' ') {
        out.pop();
    }
    out
}
