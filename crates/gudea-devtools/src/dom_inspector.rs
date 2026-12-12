//! Serializable, depth-bounded tree view of a [`gudea_dom::Document`].
//!
//! The inspector never mutates the document and never follows anything but
//! `children` links returned by the Document API. Every expansion limit is
//! explicit: the returned view reports the *real* child count separately from
//! the children that were actually expanded, so a truncated view cannot be
//! mistaken for a smaller tree.

use gudea_benchmarks::json::Json;
use gudea_dom::{Document, NodeData, NodeId};

use crate::format::truncate_preview;

/// Default expansion limits (chosen to keep a panel responsive on deep docs).
pub const DEFAULT_MAX_DEPTH: usize = 32;
pub const DEFAULT_MAX_CHILDREN: usize = 256;
pub const DEFAULT_MAX_ATTRIBUTES: usize = 64;
pub const DEFAULT_PREVIEW_CHARS: usize = 80;

/// Bounds applied while walking a DOM tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomInspectOptions {
    /// Maximum number of edges expanded below the inspected root.
    pub max_depth: usize,
    /// Maximum children expanded per node (the real count is still reported).
    pub max_children: usize,
    /// Maximum attributes copied per element.
    pub max_attributes: usize,
    /// Maximum Unicode scalar values kept in a text/comment preview.
    pub preview_chars: usize,
}

impl Default for DomInspectOptions {
    fn default() -> Self {
        DomInspectOptions {
            max_depth: DEFAULT_MAX_DEPTH,
            max_children: DEFAULT_MAX_CHILDREN,
            max_attributes: DEFAULT_MAX_ATTRIBUTES,
            preview_chars: DEFAULT_PREVIEW_CHARS,
        }
    }
}

/// The kind of a DOM node, flattened for serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTypeView {
    Document,
    Doctype,
    Element,
    Text,
    Comment,
    /// A detached document-fragment container (template contents).
    Fragment,
}

impl NodeTypeView {
    /// Stable lowercase name used in the JSON view.
    pub fn as_str(self) -> &'static str {
        match self {
            NodeTypeView::Document => "document",
            NodeTypeView::Doctype => "doctype",
            NodeTypeView::Element => "element",
            NodeTypeView::Text => "text",
            NodeTypeView::Comment => "comment",
            NodeTypeView::Fragment => "fragment",
        }
    }
}

/// One attribute of an element view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeView {
    pub name: String,
    pub value: String,
}

impl AttributeView {
    /// JSON representation of this attribute.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("name", Json::string(self.name.clone())),
            ("value", Json::string(self.value.clone())),
        ])
    }
}

/// A plain-data view of one DOM node and (up to the limits) its descendants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomNodeView {
    /// `NodeId::index()` of the engine node this view was built from.
    pub id: u32,
    pub node_type: NodeTypeView,
    /// Element tag name, when `node_type` is [`NodeTypeView::Element`].
    pub tag_name: Option<String>,
    /// Doctype name, when `node_type` is [`NodeTypeView::Doctype`].
    pub name: Option<String>,
    pub attributes: Vec<AttributeView>,
    /// Truncated text (text nodes) or comment data (comment nodes).
    pub text_preview: Option<String>,
    /// Real number of children in the DOM, independent of expansion limits.
    pub child_count: usize,
    pub children: Vec<DomNodeView>,
    /// `true` when the attribute list was cut by `max_attributes`.
    pub attributes_truncated: bool,
    /// `true` when children were cut by depth or `max_children`.
    pub children_truncated: bool,
}

impl DomNodeView {
    /// JSON representation of this node and its expanded subtree.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("id", Json::Num(u64::from(self.id))),
            ("type", Json::string(self.node_type.as_str())),
            (
                "tag",
                self.tag_name
                    .as_ref()
                    .map(|s| Json::string(s.clone()))
                    .unwrap_or(Json::Null),
            ),
            (
                "name",
                self.name
                    .as_ref()
                    .map(|s| Json::string(s.clone()))
                    .unwrap_or(Json::Null),
            ),
            (
                "attributes",
                Json::Arr(
                    self.attributes
                        .iter()
                        .map(AttributeView::to_json_value)
                        .collect(),
                ),
            ),
            (
                "text_preview",
                self.text_preview
                    .as_ref()
                    .map(|s| Json::string(s.clone()))
                    .unwrap_or(Json::Null),
            ),
            ("child_count", Json::Num(self.child_count as u64)),
            (
                "children",
                Json::Arr(
                    self.children
                        .iter()
                        .map(DomNodeView::to_json_value)
                        .collect(),
                ),
            ),
            (
                "attributes_truncated",
                Json::Bool(self.attributes_truncated),
            ),
            ("children_truncated", Json::Bool(self.children_truncated)),
        ])
    }

    /// Compact JSON string for this view.
    pub fn to_json(&self) -> String {
        self.to_json_value().to_json()
    }
}

/// Builds the view of the whole document (rooted at [`Document::root`]).
pub fn inspect_document(doc: &Document, options: &DomInspectOptions) -> DomNodeView {
    // The document always contains its root node, so this cannot fail.
    build_view(doc, doc.root(), 0, options).expect("document root must exist")
}

/// Builds the view of one subtree, or `None` for an unknown `id`.
pub fn inspect_subtree(
    doc: &Document,
    id: NodeId,
    options: &DomInspectOptions,
) -> Option<DomNodeView> {
    build_view(doc, id, 0, options)
}

fn build_view(
    doc: &Document,
    id: NodeId,
    depth: usize,
    options: &DomInspectOptions,
) -> Option<DomNodeView> {
    let data = doc.data(id)?;

    let node_type;
    let tag_name;
    let name;
    let text_preview;
    let attributes;
    let mut attributes_truncated = false;
    match data {
        NodeData::Document => {
            node_type = NodeTypeView::Document;
            tag_name = None;
            name = None;
            text_preview = None;
            attributes = Vec::new();
        }
        NodeData::Doctype {
            name: doctype_name, ..
        } => {
            node_type = NodeTypeView::Doctype;
            tag_name = None;
            name = Some(doctype_name.clone());
            text_preview = None;
            attributes = Vec::new();
        }
        NodeData::Element {
            tag_name: tag,
            attributes: attrs,
            ..
        } => {
            node_type = NodeTypeView::Element;
            tag_name = Some(tag.clone());
            name = None;
            text_preview = None;
            attributes_truncated = attrs.len() > options.max_attributes;
            attributes = attrs
                .iter()
                .take(options.max_attributes)
                .map(|a| AttributeView {
                    name: a.name.clone(),
                    value: a.value.clone(),
                })
                .collect();
        }
        NodeData::Text(text) => {
            node_type = NodeTypeView::Text;
            tag_name = None;
            name = None;
            text_preview = Some(truncate_preview(text, options.preview_chars));
            attributes = Vec::new();
        }
        NodeData::Comment(text) => {
            node_type = NodeTypeView::Comment;
            tag_name = None;
            name = None;
            text_preview = Some(truncate_preview(text, options.preview_chars));
            attributes = Vec::new();
        }
        NodeData::DocumentFragment => {
            node_type = NodeTypeView::Fragment;
            tag_name = None;
            name = None;
            text_preview = None;
            attributes = Vec::new();
        }
    }

    let child_ids = doc.children(id);
    let child_count = child_ids.len();
    let allowed = if depth >= options.max_depth {
        0
    } else {
        child_count.min(options.max_children)
    };
    let mut children_truncated = child_count > allowed;
    let mut children = Vec::with_capacity(allowed);
    for &child in child_ids.iter().take(allowed) {
        match build_view(doc, child, depth + 1, options) {
            Some(view) => children.push(view),
            // A corrupt arena link must not silently shrink the reported tree.
            None => children_truncated = true,
        }
    }

    Some(DomNodeView {
        id: id.index() as u32,
        node_type,
        tag_name,
        name,
        attributes,
        text_preview,
        child_count,
        children,
        attributes_truncated,
        children_truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_doc() -> Document {
        let mut doc = Document::new();
        let root = doc.root();
        let doctype = doc.create_doctype("html", "", "");
        let html = doc.create_element("html");
        let body = doc.create_element("body");
        let text = doc.create_text("Hello, world!");
        let comment = doc.create_comment("a note");
        doc.append_child(root, doctype).unwrap();
        doc.append_child(root, html).unwrap();
        doc.append_child(html, body).unwrap();
        doc.append_child(body, text).unwrap();
        doc.append_child(body, comment).unwrap();
        doc
    }

    #[test]
    fn root_is_the_document_node() {
        let doc = sample_doc();
        let view = inspect_document(&doc, &DomInspectOptions::default());
        assert_eq!(view.id, doc.root().index() as u32);
        assert_eq!(view.node_type, NodeTypeView::Document);
        assert_eq!(view.child_count, 2);
        assert_eq!(view.children.len(), 2);
        assert!(!view.children_truncated);
    }

    #[test]
    fn element_tag_and_attributes_are_copied() {
        let mut doc = Document::new();
        let id = doc.create_element("input");
        doc.set_attribute(id, "type", "text").unwrap();
        doc.set_attribute(id, "id", "field").unwrap();
        doc.append_child(doc.root(), id).unwrap();
        let view = inspect_document(&doc, &DomInspectOptions::default());
        let input = &view.children[0];
        assert_eq!(input.node_type, NodeTypeView::Element);
        assert_eq!(input.tag_name.as_deref(), Some("input"));
        assert_eq!(
            input.attributes,
            vec![
                AttributeView {
                    name: "type".into(),
                    value: "text".into()
                },
                AttributeView {
                    name: "id".into(),
                    value: "field".into()
                },
            ]
        );
    }

    #[test]
    fn text_and_comment_get_previews() {
        let doc = sample_doc();
        let view = inspect_document(&doc, &DomInspectOptions::default());
        let body = &view.children[1].children[0];
        assert_eq!(
            body.children[0].text_preview.as_deref(),
            Some("Hello, world!")
        );
        assert_eq!(body.children[1].node_type, NodeTypeView::Comment);
        assert_eq!(body.children[1].text_preview.as_deref(), Some("a note"));
    }

    #[test]
    fn doctype_name_is_reported() {
        let doc = sample_doc();
        let view = inspect_document(&doc, &DomInspectOptions::default());
        assert_eq!(view.children[0].node_type, NodeTypeView::Doctype);
        assert_eq!(view.children[0].name.as_deref(), Some("html"));
    }

    #[test]
    fn preview_is_utf8_safe_and_ellipsized() {
        let mut doc = Document::new();
        let text = doc.create_text("aé日z");
        doc.append_child(doc.root(), text).unwrap();
        let opts = DomInspectOptions {
            preview_chars: 3,
            ..DomInspectOptions::default()
        };
        let view = inspect_document(&doc, &opts);
        assert_eq!(view.children[0].text_preview.as_deref(), Some("aé日…"));
    }

    #[test]
    fn depth_limit_reports_real_child_count() {
        let doc = sample_doc();
        let opts = DomInspectOptions {
            max_depth: 1,
            ..DomInspectOptions::default()
        };
        let view = inspect_document(&doc, &opts);
        // Root expanded one level; html node has its child cut off.
        let html = &view.children[1];
        assert_eq!(html.child_count, 1);
        assert!(html.children.is_empty());
        assert!(html.children_truncated);
    }

    #[test]
    fn child_limit_keeps_only_the_first_children() {
        let mut doc = Document::new();
        for i in 0..5 {
            let child = doc.create_element(&format!("c{i}"));
            doc.append_child(doc.root(), child).unwrap();
        }
        let opts = DomInspectOptions {
            max_children: 2,
            ..DomInspectOptions::default()
        };
        let view = inspect_document(&doc, &opts);
        assert_eq!(view.child_count, 5);
        assert_eq!(view.children.len(), 2);
        assert!(view.children_truncated);
    }

    #[test]
    fn attribute_limit_sets_flag() {
        let mut doc = Document::new();
        let el = doc.create_element("div");
        for i in 0..4 {
            doc.set_attribute(el, &format!("a{i}"), "v").unwrap();
        }
        doc.append_child(doc.root(), el).unwrap();
        let opts = DomInspectOptions {
            max_attributes: 2,
            ..DomInspectOptions::default()
        };
        let view = inspect_document(&doc, &opts);
        assert_eq!(view.children[0].attributes.len(), 2);
        assert!(view.children[0].attributes_truncated);
    }

    #[test]
    fn subtree_lookup_works_for_detached_and_attached_nodes() {
        let mut doc = Document::new();
        let detached = doc.create_text("orphan");
        let opts = DomInspectOptions::default();
        assert_eq!(
            inspect_subtree(&doc, detached, &opts).unwrap().node_type,
            NodeTypeView::Text
        );
        assert!(inspect_subtree(&doc, doc.root(), &opts).is_some());
    }

    #[test]
    fn json_view_round_trips_the_tree_shape() {
        let doc = sample_doc();
        let json = inspect_document(&doc, &DomInspectOptions::default()).to_json();
        for needle in [
            "\"type\":\"document\"",
            "\"type\":\"doctype\"",
            "\"name\":\"html\"",
            "\"type\":\"element\"",
            "\"tag\":\"body\"",
            "\"text_preview\":\"Hello, world!\"",
            "\"child_count\":2",
        ] {
            assert!(json.contains(needle), "JSON missing {needle:?}");
        }
    }
}
