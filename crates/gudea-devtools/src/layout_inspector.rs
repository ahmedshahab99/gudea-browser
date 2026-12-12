//! Bounded walk over a [`gudea_layout::LayoutResult`] box tree.
//!
//! Reports box kind, originating node, border/padding/content rects and text
//! fragment counts. Like the DOM inspector, it reports the real child count
//! separately from the children actually expanded and never walks deeper or
//! wider than the supplied limits.

use gudea_benchmarks::json::Json;
use gudea_layout::{BoxKind, LayoutBox, LayoutResult, Rect};

use crate::format::fmt_f32;

/// Default traversal limits.
pub const DEFAULT_MAX_DEPTH: usize = 32;
pub const DEFAULT_MAX_NODES: usize = 4096;
pub const DEFAULT_MAX_CHILDREN: usize = 256;

/// Bounds applied while walking a layout box tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutInspectOptions {
    /// Maximum box-tree depth expanded below the root.
    pub max_depth: usize,
    /// Maximum number of boxes visited in total (always at least one).
    pub max_nodes: usize,
    /// Maximum children expanded per box.
    pub max_children: usize,
}

impl Default for LayoutInspectOptions {
    fn default() -> Self {
        LayoutInspectOptions {
            max_depth: DEFAULT_MAX_DEPTH,
            max_nodes: DEFAULT_MAX_NODES,
            max_children: DEFAULT_MAX_CHILDREN,
        }
    }
}

/// Plain-data rectangle (CSS pixels, `x` right / `y` down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectView {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl From<Rect> for RectView {
    fn from(rect: Rect) -> Self {
        RectView {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl RectView {
    /// JSON representation of this rectangle.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("x", Json::string(fmt_f32(self.x))),
            ("y", Json::string(fmt_f32(self.y))),
            ("width", Json::string(fmt_f32(self.width))),
            ("height", Json::string(fmt_f32(self.height))),
        ])
    }
}

/// Stable name of a [`BoxKind`] for the panel and JSON output.
///
/// The wildcard keeps this inspector compiling if layout adds a box kind;
/// such a box is reported as `Other`, never mislabelled.
#[allow(unreachable_patterns)]
pub fn box_kind_name(kind: BoxKind) -> &'static str {
    match kind {
        BoxKind::Block => "Block",
        BoxKind::Flex => "Flex",
        BoxKind::InlineFlex => "InlineFlex",
        BoxKind::Grid => "Grid",
        BoxKind::InlineGrid => "InlineGrid",
        BoxKind::AnonymousBlock => "AnonymousBlock",
        BoxKind::ListItem => "ListItem",
        BoxKind::Inline => "Inline",
        BoxKind::InlineBlock => "InlineBlock",
        BoxKind::Float => "Float",
        BoxKind::Text => "Text",
        BoxKind::Marker => "Marker",
        BoxKind::Image => "Image",
        // Additive future variants are reported honestly instead of being
        // mislabelled as one of the kinds above.
        _ => "Other",
    }
}

/// A plain-data view of one layout box.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutBoxView {
    pub kind: &'static str,
    /// `NodeId::index()` of the DOM node this box came from, if any.
    pub node_id: Option<u32>,
    pub border_box: RectView,
    pub padding_box: RectView,
    pub content_box: RectView,
    /// Fragments attached directly to this box (inline/text boxes).
    pub fragment_count: usize,
    /// Number of line boxes (inline formatting contexts).
    pub line_count: usize,
    /// Total text fragments across all line boxes.
    pub line_fragment_count: usize,
    /// Overflow clip rect recorded by layout, if any.
    pub clip_rect: Option<RectView>,
    pub child_count: usize,
    pub children: Vec<LayoutBoxView>,
    pub children_truncated: bool,
    /// `true` when this subtree hit any traversal limit.
    pub subtree_truncated: bool,
}

impl LayoutBoxView {
    /// JSON representation of this box and its expanded descendants.
    pub fn to_json_value(&self) -> Json {
        let clip = match self.clip_rect {
            Some(rect) => rect.to_json_value(),
            None => Json::Null,
        };
        Json::object(vec![
            ("kind", Json::string(self.kind)),
            (
                "node_id",
                self.node_id
                    .map(|id| Json::Num(u64::from(id)))
                    .unwrap_or(Json::Null),
            ),
            ("border_box", self.border_box.to_json_value()),
            ("padding_box", self.padding_box.to_json_value()),
            ("content_box", self.content_box.to_json_value()),
            ("fragment_count", Json::Num(self.fragment_count as u64)),
            ("line_count", Json::Num(self.line_count as u64)),
            (
                "line_fragment_count",
                Json::Num(self.line_fragment_count as u64),
            ),
            ("clip_rect", clip),
            ("child_count", Json::Num(self.child_count as u64)),
            (
                "children",
                Json::Arr(
                    self.children
                        .iter()
                        .map(LayoutBoxView::to_json_value)
                        .collect(),
                ),
            ),
            ("children_truncated", Json::Bool(self.children_truncated)),
            ("subtree_truncated", Json::Bool(self.subtree_truncated)),
        ])
    }
}

/// The bounded inspection of a whole layout result.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutInspection {
    pub root: LayoutBoxView,
    pub viewport: RectView,
    pub content_height: f32,
    /// Number of boxes actually visited (bounded by `max_nodes`).
    pub visited_boxes: usize,
    /// `true` when any traversal limit was hit.
    pub truncated: bool,
}

impl LayoutInspection {
    /// JSON representation of the whole inspection.
    pub fn to_json_value(&self) -> Json {
        Json::object(vec![
            ("root", self.root.to_json_value()),
            ("viewport", self.viewport.to_json_value()),
            ("content_height", Json::string(fmt_f32(self.content_height))),
            ("visited_boxes", Json::Num(self.visited_boxes as u64)),
            ("truncated", Json::Bool(self.truncated)),
        ])
    }

    /// Compact JSON string for the whole inspection.
    pub fn to_json(&self) -> String {
        self.to_json_value().to_json()
    }
}

/// Walks `result` with the given bounds.
pub fn inspect_layout(result: &LayoutResult, options: &LayoutInspectOptions) -> LayoutInspection {
    // A zero budget is meaningless for a root-only view; clamp to one.
    let mut budget = options.max_nodes.max(1);
    let root = build_view(&result.root, 0, options, &mut budget);
    LayoutInspection {
        root: root.clone(),
        viewport: RectView::from(result.viewport),
        content_height: result.content_height,
        visited_boxes: options.max_nodes.max(1) - budget,
        truncated: root.subtree_truncated,
    }
}

fn build_view(
    b: &LayoutBox,
    depth: usize,
    options: &LayoutInspectOptions,
    budget: &mut usize,
) -> LayoutBoxView {
    *budget = budget.saturating_sub(1);

    let allowed = if depth >= options.max_depth {
        0
    } else {
        b.children.len().min(options.max_children)
    };
    let mut children_truncated = b.children.len() > allowed;
    let mut children = Vec::with_capacity(allowed);
    for child in b.children.iter().take(allowed) {
        if *budget == 0 {
            children_truncated = true;
            break;
        }
        children.push(build_view(child, depth + 1, options, budget));
    }

    let subtree_truncated = children_truncated || children.iter().any(|c| c.subtree_truncated);
    LayoutBoxView {
        kind: box_kind_name(b.kind),
        node_id: b.node.map(|id| id.index() as u32),
        border_box: RectView::from(b.border_box),
        padding_box: RectView::from(b.padding_box),
        content_box: RectView::from(b.content_box),
        fragment_count: b.fragments.len(),
        line_count: b.lines.len(),
        line_fragment_count: b.lines.iter().map(|line| line.fragments.len()).sum(),
        clip_rect: b.clip_rect.map(RectView::from),
        child_count: b.children.len(),
        children,
        children_truncated,
        subtree_truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_dom::{Document, NodeId};
    use gudea_engine::style::{Color, ComputedStyle, DisplayMode, OverflowMode, SizeValue};
    use gudea_layout::{layout_document, FixedWidthMeasurer, StyleMap};

    /// Real DOM + real layout run (no hand-made boxes or rects).
    fn sample_layout() -> (Document, LayoutResult, NodeId, NodeId) {
        let mut doc = Document::new();
        let root = doc.root();
        let div = doc.create_element("div");
        let text = doc.create_text("Hello world");
        doc.append_child(root, div).unwrap();
        doc.append_child(div, text).unwrap();

        let mut styles = StyleMap::new();
        let div_style = ComputedStyle {
            display: DisplayMode::Block,
            width: SizeValue::Px(200.0),
            background_color: Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            overflow_x: OverflowMode::Hidden,
            ..ComputedStyle::default()
        };
        styles.insert(div, div_style);

        let layout = layout_document(
            &doc,
            root,
            &styles,
            &FixedWidthMeasurer::new(),
            800.0,
            600.0,
        )
        .expect("layout must succeed");
        (doc, layout, div, text)
    }

    #[test]
    fn root_view_is_a_block_with_real_geometry() {
        let (_doc, layout, _, _) = sample_layout();
        let view = inspect_layout(&layout, &LayoutInspectOptions::default());
        assert_eq!(view.root.kind, "Block");
        assert_eq!(view.viewport.width, 800.0);
        assert_eq!(view.viewport.height, 600.0);
        assert!(view.content_height > 0.0);
        assert_eq!(view.root.border_box.width, 800.0);
        assert!(!view.truncated);
    }

    #[test]
    fn box_kinds_and_node_ids_come_from_the_box_tree() {
        let (_doc, layout, div, text) = sample_layout();
        let view = inspect_layout(&layout, &LayoutInspectOptions::default());
        let div_view = view
            .root
            .children
            .iter()
            .find(|c| c.node_id == Some(div.index() as u32))
            .expect("div box");
        assert_eq!(div_view.kind, "Block");
        assert_eq!(div_view.child_count, 1);
        assert_eq!(div_view.children[0].node_id, Some(text.index() as u32));
        assert_eq!(div_view.children[0].kind, "Text");
    }

    #[test]
    fn rects_are_nested_border_padding_content() {
        let (_doc, layout, div, _) = sample_layout();
        let view = inspect_layout(&layout, &LayoutInspectOptions::default());
        let div_view = view
            .root
            .children
            .iter()
            .find(|c| c.node_id == Some(div.index() as u32))
            .unwrap();
        assert_eq!(div_view.border_box.width, 200.0);
        assert!(div_view.padding_box.width <= div_view.border_box.width);
        assert!(div_view.content_box.width <= div_view.padding_box.width);
    }

    #[test]
    fn fragment_counts_are_real() {
        let (_doc, layout, _, text) = sample_layout();
        let view = inspect_layout(&layout, &LayoutInspectOptions::default());
        let div_view = &view.root.children[0];
        let text_view = div_view
            .children
            .iter()
            .find(|c| c.node_id == Some(text.index() as u32))
            .unwrap();
        assert_eq!(text_view.fragment_count, 1);
        assert_eq!(div_view.line_fragment_count, 1);
        assert_eq!(div_view.line_count, 1);
    }

    #[test]
    fn clip_rect_is_reported_when_overflow_is_not_visible() {
        let (_doc, layout, div, _) = sample_layout();
        let view = inspect_layout(&layout, &LayoutInspectOptions::default());
        let div_view = view
            .root
            .children
            .iter()
            .find(|c| c.node_id == Some(div.index() as u32))
            .unwrap();
        assert!(div_view.clip_rect.is_some());
        assert!(view.root.clip_rect.is_none());
    }

    #[test]
    fn depth_limit_cuts_descendants() {
        let (_doc, layout, _, _) = sample_layout();
        let opts = LayoutInspectOptions {
            max_depth: 0,
            ..LayoutInspectOptions::default()
        };
        let view = inspect_layout(&layout, &opts);
        assert_eq!(view.root.kind, "Block");
        assert!(view.root.children.is_empty());
        assert!(view.root.children_truncated);
        assert!(view.truncated);
        assert_eq!(view.visited_boxes, 1);
    }

    #[test]
    fn node_budget_bounds_visited_boxes() {
        let (_doc, layout, _, _) = sample_layout();
        let opts = LayoutInspectOptions {
            max_nodes: 2,
            ..LayoutInspectOptions::default()
        };
        let view = inspect_layout(&layout, &opts);
        assert_eq!(view.visited_boxes, 2);
        assert!(view.truncated);
    }

    #[test]
    fn child_limit_marks_truncation() {
        let (_doc, layout, _, _) = sample_layout();
        let opts = LayoutInspectOptions {
            max_children: 0,
            ..LayoutInspectOptions::default()
        };
        let view = inspect_layout(&layout, &opts);
        assert!(view.root.children_truncated);
        assert!(view.root.children.is_empty());
    }

    #[test]
    fn json_view_contains_boxes_and_metrics() {
        let (_doc, layout, _, _) = sample_layout();
        let json = inspect_layout(&layout, &LayoutInspectOptions::default()).to_json();
        for needle in [
            "\"kind\":\"Block\"",
            "\"kind\":\"Text\"",
            "\"border_box\"",
            "\"content_box\"",
            "\"fragment_count\":1",
            "\"visited_boxes\"",
        ] {
            assert!(json.contains(needle), "JSON missing {needle:?}");
        }
    }
}
