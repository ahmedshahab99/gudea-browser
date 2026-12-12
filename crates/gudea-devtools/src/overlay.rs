//! Keyboard-toggled DevTools overlay: state machine and standalone HTML.
//!
//! This module turns the read-only inspectors into the data an engine-rendered
//! overlay needs. It stays std-only and `#![forbid(unsafe_code)]` by virtue of
//! the crate root.
//!
//! Two honesty rules are enforced here:
//!
//! * [`data_from_source`] deliberately **does not run page scripts**. The
//!   native window caches the original HTML source; when DevTools opens, this
//!   function builds a fresh parse → style → layout → display-list pass from
//!   that cached source. No script is evaluated and the already-painted page
//!   texture is untouched. Consequently the DOM shown here is the *source*
//!   DOM, not any post-script mutation (a documented limitation).
//! * The bundled report in [`BUNDLED_BENCHMARK_JSON`] is a **synthetic UI
//!   fixture**, labelled as such in the rendered dashboard. It is not a
//!   benchmark measurement and makes no performance claim.

use std::fmt::Write as _;
use std::time::Duration;

use gudea_benchmarks::fmt_duration;
use gudea_css::parse_stylesheet;
use gudea_dom::{Document, NodeId};
use gudea_engine::style::StyleEngine;
use gudea_engine::Viewport;
use gudea_layout::{layout_document, FixedWidthMeasurer, StyleSource};
use gudea_renderer::{DisplayList, DisplayListBuilder};

use crate::dom_inspector::{DomNodeView, NodeTypeView};
use crate::style_inspector::{inspect_style, StyleRow};
use crate::{build_snapshot, DevToolsSnapshot, SnapshotOptions};

/// A synthetic report bundled solely so the dashboard panel can be rendered
/// and tested. Its timings are placeholder values, **not** measurements.
pub const BUNDLED_BENCHMARK_JSON: &str = include_str!("../fixtures/benchmark-sample.json");

/// Returns the bundled synthetic report string.
pub fn bundled_benchmark_json() -> &'static str {
    BUNDLED_BENCHMARK_JSON
}

/// The four panels of the overlay, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevToolsPanel {
    Dom,
    Style,
    DisplayList,
    Performance,
}

impl DevToolsPanel {
    /// All panels in Tab order.
    pub const ALL: [DevToolsPanel; 4] = [
        DevToolsPanel::Dom,
        DevToolsPanel::Style,
        DevToolsPanel::DisplayList,
        DevToolsPanel::Performance,
    ];

    /// Stable lowercase name used in the generated HTML.
    pub fn as_str(self) -> &'static str {
        match self {
            DevToolsPanel::Dom => "dom",
            DevToolsPanel::Style => "style",
            DevToolsPanel::DisplayList => "display-list",
            DevToolsPanel::Performance => "performance",
        }
    }

    /// Human-readable tab label.
    pub fn label(self) -> &'static str {
        match self {
            DevToolsPanel::Dom => "DOM",
            DevToolsPanel::Style => "Styles",
            DevToolsPanel::DisplayList => "Display list",
            DevToolsPanel::Performance => "Benchmark",
        }
    }

    /// Tab: advance to the next panel, wrapping at the end.
    pub fn next(self) -> DevToolsPanel {
        let index = match self {
            DevToolsPanel::Dom => 0,
            DevToolsPanel::Style => 1,
            DevToolsPanel::DisplayList => 2,
            DevToolsPanel::Performance => 3,
        };
        DevToolsPanel::ALL[(index + 1) % DevToolsPanel::ALL.len()]
    }
}

/// Toolkit-independent keys understood by the DevTools overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevToolsKey {
    /// F12: toggle the overlay.
    Toggle,
    /// Escape: close the overlay.
    Escape,
    /// Tab: cycle panels.
    Tab,
    /// Arrow Up: select the previous DOM node.
    Up,
    /// Arrow Down: select the next DOM node.
    Down,
    /// Any other key: ignored while the overlay owns input.
    Other,
}

/// Result of applying a key to the overlay state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevToolsAction {
    None,
    Open,
    Close,
}

/// Pure, deterministic overlay state. Kept free of window/GPU types so every
/// binding is unit-testable without a display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevToolsState {
    open: bool,
    panel: DevToolsPanel,
    selected: usize,
    node_count: usize,
}

impl Default for DevToolsState {
    fn default() -> Self {
        Self::new()
    }
}

impl DevToolsState {
    /// A closed overlay showing the DOM panel with no node selected.
    pub fn new() -> Self {
        DevToolsState {
            open: false,
            panel: DevToolsPanel::Dom,
            selected: 0,
            node_count: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn panel(&self) -> DevToolsPanel {
        self.panel
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn node_count(&self) -> usize {
        self.node_count
    }

    /// Opens on the DOM panel with a bounded selection.
    pub fn open_with(&mut self, node_count: usize, selected: usize) {
        self.open = true;
        self.panel = DevToolsPanel::Dom;
        self.set_node_count(node_count);
        self.selected = selected.min(node_count.saturating_sub(1));
    }

    /// Closes and clears no data (the selection is remembered while closed).
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Resets every piece of state. Used when a tab's source changes so no
    /// panel/selection state leaks into the next document.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Updates the number of selectable nodes, clamping the current index.
    pub fn set_node_count(&mut self, node_count: usize) {
        self.node_count = node_count;
        self.selected = self.selected.min(node_count.saturating_sub(1));
    }

    /// Moves the selection up without wrapping.
    pub fn select_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Moves the selection down without wrapping past the last node.
    pub fn select_down(&mut self) {
        let last = self.node_count.saturating_sub(1);
        self.selected = (self.selected + 1).min(last);
    }

    /// Applies one key. Keys are ignored while the overlay is closed except
    /// [`DevToolsKey::Toggle`], which opens it.
    pub fn process(&mut self, key: DevToolsKey) -> DevToolsAction {
        if !self.open {
            return match key {
                DevToolsKey::Toggle => {
                    self.open = true;
                    DevToolsAction::Open
                }
                _ => DevToolsAction::None,
            };
        }
        match key {
            DevToolsKey::Toggle | DevToolsKey::Escape => {
                self.close();
                DevToolsAction::Close
            }
            DevToolsKey::Tab => {
                self.panel = self.panel.next();
                DevToolsAction::None
            }
            DevToolsKey::Up => {
                self.select_up();
                DevToolsAction::None
            }
            DevToolsKey::Down => {
                self.select_down();
                DevToolsAction::None
            }
            DevToolsKey::Other => DevToolsAction::None,
        }
    }
}

/// One flattened DOM node (pre-order) with its depth for tree indentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatNode<'a> {
    pub depth: usize,
    pub view: &'a DomNodeView,
}

/// Flattens a DOM view in pre-order. The returned order is the exact order
/// used by Up/Down node selection and by the rendered DOM rows.
pub fn flatten_dom(root: &DomNodeView) -> Vec<FlatNode<'_>> {
    fn walk<'a>(node: &'a DomNodeView, depth: usize, out: &mut Vec<FlatNode<'a>>) {
        out.push(FlatNode { depth, view: node });
        for child in &node.children {
            walk(child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out
}

/// Index of the first `body` element in a flattened DOM view, falling back to
/// the document root (index 0) when the document has no body.
pub fn default_node_index(root: &DomNodeView) -> usize {
    flatten_dom(root)
        .iter()
        .position(|flat| {
            flat.view.node_type == NodeTypeView::Element
                && flat
                    .view
                    .tag_name
                    .as_deref()
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("body"))
        })
        .unwrap_or(0)
}

/// DevTools data cached for one tab. It wraps a normal [`DevToolsSnapshot`]
/// and adds the computed-style rows of every flattened DOM node, so changing
/// the selected node never needs another parse or layout pass.
#[derive(Debug, Clone)]
pub struct DevToolsData {
    pub snapshot: DevToolsSnapshot,
    /// `(node id, computed-style rows)` in pre-order, parallel to
    /// [`flatten_dom`] over `snapshot.dom`.
    pub node_styles: Vec<(u32, Vec<StyleRow>)>,
}

impl DevToolsData {
    pub fn node_count(&self) -> usize {
        self.node_styles.len()
    }

    /// Id of the flattened node at `index`, if it exists.
    pub fn node_id(&self, index: usize) -> Option<u32> {
        self.node_styles.get(index).map(|(id, _)| *id)
    }

    /// Computed-style rows of the selected node (empty for an unknown index).
    pub fn styles_for(&self, index: usize) -> &[StyleRow] {
        self.node_styles
            .get(index)
            .map(|(_, rows)| rows.as_slice())
            .unwrap_or(&[])
    }

    /// Index of the default (`body`) node.
    pub fn default_selection(&self) -> usize {
        default_node_index(&self.snapshot.dom)
    }
}

/// Builds a complete [`DevToolsData`] from cached HTML source.
///
/// No JavaScript is evaluated. Style, layout and display-list objects are
/// produced by the same engine APIs the page render uses, but only once per
/// source change; the native window caches the result per tab.
pub fn data_from_source(
    source: &str,
    viewport: Viewport,
    performance_json: Option<&str>,
    options: &SnapshotOptions,
) -> Result<DevToolsData, String> {
    let doc = gudea_html::parse(source).document;
    let css = collect_style_text(&doc);
    let parsed_css = parse_stylesheet(&css);
    let mut engine = StyleEngine::with_viewport(viewport);
    engine.add_stylesheet(parsed_css.stylesheet);

    let root = doc.root();
    let focus = body_node(&doc).unwrap_or(root);
    let focus_style = engine.compute(&doc, focus);

    let styles: &dyn StyleSource = &engine;
    let layout = layout_document(
        &doc,
        root,
        styles,
        &FixedWidthMeasurer::new(),
        viewport.width,
        viewport.height,
    );
    let list = match &layout {
        Some(result) => DisplayListBuilder::build(&result.root),
        None => DisplayList::new(),
    };
    let snapshot = build_snapshot(
        &doc,
        &focus_style,
        layout.as_ref(),
        &list,
        performance_json,
        options,
    )
    .map_err(|error| format!("gudea-devtools: cannot build snapshot: {error}"))?;

    // Styles are computed only for nodes that are actually visible in the
    // bounded DOM view, keeping the cache aligned with `flatten_dom`.
    let mut node_styles = Vec::new();
    for flat in flatten_dom(&snapshot.dom) {
        let id = flat.view.id;
        let style = engine.compute(&doc, NodeId::from_index(id));
        node_styles.push((id, inspect_style(&style)));
    }

    Ok(DevToolsData {
        snapshot,
        node_styles,
    })
}

fn collect_style_text(doc: &Document) -> String {
    let mut css = String::new();
    for id in doc.walk(doc.root()) {
        if doc
            .tag_name(id)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("style"))
        {
            css.push_str(&doc.text_content(id));
            css.push('\n');
        }
    }
    css
}

fn body_node(doc: &Document) -> Option<NodeId> {
    doc.walk(doc.root()).find(|&id| {
        doc.tag_name(id)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("body"))
    })
}

/// Escapes text for insertion into the generated engine document.
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Generates a compact, standalone HTML document for the overlay from cached
/// data and the current state. Deterministic for identical inputs.
pub fn overlay_html(data: &DevToolsData, state: &DevToolsState) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>DevTools</title><style>\
         html,body{margin:0;padding:0;background-color:#151922;color:#e6e9ef;font-size:12px;\
         font-family:sans-serif}\
         #devtools{background-color:#151922;border:2px solid #5b6473;padding:6px}\
         .tabs{height:20px}\
         .tab{color:#8d97a8;padding:2px 8px}\
         .active{background-color:#4a6fb0;color:#ffffff}\
         .title{color:#7fe0a8;padding:2px 6px}\
         .row{padding:1px 6px;white-space:nowrap}\
         .node{color:#cfd6e4}\
         .selected{background-color:#4a6fb0;color:#ffffff}\
         .key{color:#7fe0a8}\
         .val{color:#ffd479}\
         .empty{color:#ffd479;padding:2px 6px}\
         .hint{color:#8d97a8;font-size:11px}\
         </style></head><body><div id=\"devtools\"><div class=\"tabs\">",
    );
    for panel in DevToolsPanel::ALL {
        let active = if panel == state.panel() {
            " active"
        } else {
            ""
        };
        let _ = write!(
            out,
            "<span class=\"tab{active}\" data-panel=\"{}\">{}</span>",
            panel.as_str(),
            panel.label()
        );
    }
    out.push_str("</div><div class=\"body\">");
    match state.panel() {
        DevToolsPanel::Dom => render_dom(&mut out, data, state),
        DevToolsPanel::Style => render_styles(&mut out, data, state),
        DevToolsPanel::DisplayList => render_display_list(&mut out, data),
        DevToolsPanel::Performance => render_performance(&mut out, data),
    }
    out.push_str(
        "</div><div class=\"hint\">Tab: next panel &middot; \
         Up/Down: select node &middot; F12/Esc: close</div></div></body></html>",
    );
    out
}

fn render_dom(out: &mut String, data: &DevToolsData, state: &DevToolsState) {
    let nodes = flatten_dom(&data.snapshot.dom);
    let truncated = nodes
        .iter()
        .any(|flat| flat.view.children_truncated || flat.view.attributes_truncated);
    let _ = write!(
        out,
        "<div class=\"title\">DOM tree — {} node(s), selected #{}{}",
        nodes.len(),
        data.node_id(state.selected_index()).unwrap_or(0),
        if truncated { " (view truncated)" } else { "" },
    );
    out.push_str("</div>");
    if nodes.is_empty() {
        out.push_str("<div class=\"empty\">empty document</div>");
        return;
    }
    for (index, flat) in nodes.iter().enumerate() {
        let selected = if index == state.selected_index() {
            " selected"
        } else {
            ""
        };
        let indent = "&nbsp;".repeat(flat.depth * 2);
        let mut label = node_label(flat.view);
        if flat.view.children_truncated {
            label.push_str(" (&hellip;)");
        }
        let _ = write!(
            out,
            "<div class=\"row node{selected}\">{indent}{label}</div>",
            indent = indent,
            label = escape_html(&label),
        );
    }
}

fn node_label(view: &DomNodeView) -> String {
    match view.node_type {
        NodeTypeView::Document => "#document".to_string(),
        NodeTypeView::Doctype => format!("<!DOCTYPE {}>", view.name.as_deref().unwrap_or("")),
        NodeTypeView::Element => {
            let mut label = format!("<{}", view.tag_name.as_deref().unwrap_or("?"));
            for attribute in &view.attributes {
                let _ = write!(label, " {}=\"{}\"", attribute.name, attribute.value);
            }
            if view.attributes_truncated {
                label.push_str(" ...");
            }
            label.push('>');
            label
        }
        NodeTypeView::Text => format!("\"{}\"", view.text_preview.as_deref().unwrap_or("")),
        NodeTypeView::Comment => {
            format!("<!-- {} -->", view.text_preview.as_deref().unwrap_or(""))
        }
        NodeTypeView::Fragment => "#fragment".to_string(),
    }
}

fn render_styles(out: &mut String, data: &DevToolsData, state: &DevToolsState) {
    let id = data.node_id(state.selected_index()).unwrap_or(0);
    let _ = write!(
        out,
        "<div class=\"title\">Computed style — node #{id}</div>"
    );
    let rows = data.styles_for(state.selected_index());
    if rows.is_empty() {
        out.push_str("<div class=\"empty\">no computed style for this node</div>");
        return;
    }
    let mut section = "";
    for row in rows {
        if row.section != section {
            section = row.section;
            let _ = write!(out, "<div class=\"title\">{}</div>", escape_html(section));
        }
        let _ = write!(
            out,
            "<div class=\"row\"><span class=\"key\">{}</span> <span class=\"val\">{}</span></div>",
            escape_html(row.property),
            escape_html(&row.value),
        );
    }
}

fn render_display_list(out: &mut String, data: &DevToolsData) {
    let summary = &data.snapshot.display_list;
    let _ = write!(
        out,
        "<div class=\"title\">Display list — {} command(s)</div>",
        summary.total_commands
    );
    for (name, count) in summary.rows() {
        let _ = write!(
            out,
            "<div class=\"row\"><span class=\"key\">{}</span> {}</div>",
            escape_html(&name),
            count,
        );
    }
    if !summary.details.is_empty() {
        let _ = write!(
            out,
            "<div class=\"hint\">{} command detail(s) captured</div>",
            summary.details.len()
        );
    }
}

fn render_performance(out: &mut String, data: &DevToolsData) {
    out.push_str("<div class=\"title\">Benchmark dashboard</div>");
    let Some(report) = data.snapshot.performance.as_ref() else {
        out.push_str("<div class=\"empty\">no benchmark report available</div>");
        return;
    };
    out.push_str(
        "<div class=\"empty\">Fixture report — synthetic values, not measured on this machine.</div>",
    );
    for (key, value) in [
        ("tool", report.tool.as_str()),
        ("version", report.version.as_str()),
        ("profile", report.profile.as_str()),
    ] {
        let _ = write!(
            out,
            "<div class=\"row\"><span class=\"key\">{}</span> {}</div>",
            key,
            escape_html(value),
        );
    }
    let _ = write!(
        out,
        "<div class=\"row\"><span class=\"key\">iterations</span> {} <span class=\"key\">viewport</span> {} px</div>",
        report.iterations, report.width,
    );
    if report.stages.is_empty() {
        out.push_str("<div class=\"empty\">report has no stages</div>");
    }
    for stage in &report.stages {
        let _ = write!(
            out,
            "<div class=\"row\"><span class=\"key\">{}</span> median={} mean={} total={}</div>",
            escape_html(&stage.id),
            fmt_duration(Duration::from_nanos(stage.median_ns)),
            fmt_duration(Duration::from_nanos(stage.mean_ns)),
            fmt_duration(Duration::from_nanos(stage.total_ns)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_engine::style::{ComputedStyle, DisplayMode};
    use gudea_renderer::DisplayList;

    const BASIC: &str = "<!DOCTYPE html><html><head><style>\
        body{display:block}#b{width:20px;height:10px;background-color:#000}\
        </style></head><body><div id=\"b\">hello</div></body></html>";

    fn data(source: &str, perf: Option<&str>) -> DevToolsData {
        data_from_source(
            source,
            Viewport {
                width: 400.0,
                height: 300.0,
                device_pixel_ratio: 1.0,
                ..Viewport::default()
            },
            perf,
            &SnapshotOptions::default(),
        )
        .expect("data builds")
    }

    fn empty_data() -> DevToolsData {
        let style = ComputedStyle::default();
        let snapshot = build_snapshot(
            &gudea_html::parse("<html><body></body></html>").document,
            &style,
            None,
            &DisplayList::new(),
            None,
            &SnapshotOptions::default(),
        )
        .expect("snapshot builds");
        DevToolsData {
            snapshot,
            node_styles: Vec::new(),
        }
    }

    // ---- panels and state (12) ---------------------------------------------

    #[test]
    fn all_panels_are_in_tab_order() {
        assert_eq!(
            DevToolsPanel::ALL,
            [
                DevToolsPanel::Dom,
                DevToolsPanel::Style,
                DevToolsPanel::DisplayList,
                DevToolsPanel::Performance,
            ]
        );
    }

    #[test]
    fn panel_next_wraps_from_last_to_first() {
        assert_eq!(DevToolsPanel::Dom.next(), DevToolsPanel::Style);
        assert_eq!(DevToolsPanel::Style.next(), DevToolsPanel::DisplayList);
        assert_eq!(
            DevToolsPanel::DisplayList.next(),
            DevToolsPanel::Performance
        );
        assert_eq!(DevToolsPanel::Performance.next(), DevToolsPanel::Dom);
    }

    #[test]
    fn panel_names_and_labels_are_distinct() {
        let mut names: Vec<_> = DevToolsPanel::ALL.iter().map(|p| p.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 4);
        let mut labels: Vec<_> = DevToolsPanel::ALL.iter().map(|p| p.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), 4);
    }

    #[test]
    fn state_starts_closed_on_the_dom_panel() {
        let state = DevToolsState::new();
        assert!(!state.is_open());
        assert_eq!(state.panel(), DevToolsPanel::Dom);
        assert_eq!(state.selected_index(), 0);
        assert_eq!(state.node_count(), 0);
    }

    #[test]
    fn toggle_opens_and_closes_the_overlay() {
        let mut state = DevToolsState::new();
        assert_eq!(state.process(DevToolsKey::Toggle), DevToolsAction::Open);
        assert!(state.is_open());
        assert_eq!(state.process(DevToolsKey::Toggle), DevToolsAction::Close);
        assert!(!state.is_open());
    }

    #[test]
    fn non_toggle_keys_are_ignored_while_closed() {
        let mut state = DevToolsState::new();
        for key in [
            DevToolsKey::Escape,
            DevToolsKey::Tab,
            DevToolsKey::Up,
            DevToolsKey::Down,
            DevToolsKey::Other,
        ] {
            assert_eq!(state.process(key), DevToolsAction::None);
        }
        assert!(!state.is_open());
    }

    #[test]
    fn tab_cycles_all_panels_and_wraps() {
        let mut state = DevToolsState::new();
        state.process(DevToolsKey::Toggle);
        for expected in [
            DevToolsPanel::Style,
            DevToolsPanel::DisplayList,
            DevToolsPanel::Performance,
            DevToolsPanel::Dom,
        ] {
            assert_eq!(state.process(DevToolsKey::Tab), DevToolsAction::None);
            assert_eq!(state.panel(), expected);
        }
    }

    #[test]
    fn escape_closes_and_further_keys_are_ignored() {
        let mut state = DevToolsState::new();
        state.process(DevToolsKey::Toggle);
        assert_eq!(state.process(DevToolsKey::Escape), DevToolsAction::Close);
        assert_eq!(state.process(DevToolsKey::Tab), DevToolsAction::None);
        assert_eq!(
            state.panel(),
            DevToolsPanel::Dom,
            "closed overlay ignores keys"
        );
    }

    #[test]
    fn up_clamps_at_the_first_node() {
        let mut state = DevToolsState::new();
        state.open_with(5, 2);
        state.process(DevToolsKey::Up);
        assert_eq!(state.selected_index(), 1);
        state.process(DevToolsKey::Up);
        state.process(DevToolsKey::Up);
        state.process(DevToolsKey::Up);
        assert_eq!(state.selected_index(), 0);
    }

    #[test]
    fn down_clamps_at_the_last_node() {
        let mut state = DevToolsState::new();
        state.open_with(3, 0);
        state.process(DevToolsKey::Down);
        assert_eq!(state.selected_index(), 1);
        state.process(DevToolsKey::Down);
        assert_eq!(state.selected_index(), 2);
        state.process(DevToolsKey::Down);
        assert_eq!(state.selected_index(), 2);
    }

    #[test]
    fn node_count_change_clamps_an_out_of_range_selection() {
        let mut state = DevToolsState::new();
        state.open_with(10, 9);
        state.set_node_count(2);
        assert_eq!(state.selected_index(), 1);
        state.set_node_count(0);
        assert_eq!(state.selected_index(), 0);
    }

    #[test]
    fn open_with_bounds_the_requested_index_and_resets_the_panel() {
        let mut state = DevToolsState::new();
        state.open_with(2, 0);
        state.process(DevToolsKey::Tab);
        state.close();
        state.open_with(4, 99);
        assert_eq!(state.panel(), DevToolsPanel::Dom);
        assert_eq!(state.selected_index(), 3);
    }

    #[test]
    fn reset_returns_to_the_initial_state() {
        let mut state = DevToolsState::new();
        state.open_with(5, 4);
        state.process(DevToolsKey::Tab);
        state.reset();
        assert_eq!(state, DevToolsState::new());
    }

    // ---- data / flattening (6) ---------------------------------------------

    #[test]
    fn flatten_is_pre_order_with_depths() {
        let data = data(BASIC, None);
        let flat = flatten_dom(&data.snapshot.dom);
        assert_eq!(flat[0].depth, 0);
        assert_eq!(flat[0].view.node_type, NodeTypeView::Document);
        assert!(flat
            .iter()
            .any(|f| f.depth == 1 && f.view.node_type == NodeTypeView::Doctype));
        assert!(flat.iter().any(|f| f.depth > 1));
        assert_eq!(flat.len(), data.node_styles.len());
    }

    #[test]
    fn default_selection_points_at_body() {
        let data = data(BASIC, None);
        let index = data.default_selection();
        let flat = flatten_dom(&data.snapshot.dom);
        assert_eq!(
            flat[index].view.tag_name.as_deref(),
            Some("body"),
            "default selection must be the body element"
        );
    }

    #[test]
    fn default_selection_falls_back_to_the_root() {
        let data = data("<html></html>", None);
        assert_eq!(data.default_selection(), 0);
    }

    #[test]
    fn building_data_does_not_run_page_scripts() {
        let source = "<html><body><p id=\"t\">before</p>\
            <script>document.getElementById('t').textContent='AFTER';</script>\
            </body></html>";
        let data = data(source, None);
        let dom = data.snapshot.dom.to_json();
        assert!(
            dom.contains("\"text_preview\":\"before\""),
            "source text must be in the snapshot"
        );
        assert!(
            !dom.contains("\"text_preview\":\"AFTER\""),
            "page scripts must not run for DevTools"
        );
    }

    #[test]
    fn computed_styles_are_cached_for_every_flattened_node() {
        let data = data(BASIC, None);
        assert!(data.node_count() > 0);
        assert!(data.node_styles.iter().all(|(_, rows)| rows.len() == 40));
        assert!(!data.styles_for(data.default_selection()).is_empty());
        assert!(data.styles_for(usize::MAX).is_empty());
    }

    #[test]
    fn bundled_fixture_parses_as_a_benchmark_report() {
        let data = data(BASIC, Some(bundled_benchmark_json()));
        let report = data.snapshot.performance.as_ref().expect("fixture parses");
        assert!(report.profile.contains("synthetic"));
        assert_eq!(report.stages.len(), 3);
        assert_eq!(report.stage("html-parse").unwrap().total_ns, 1000);
    }

    // ---- HTML generation (12) ----------------------------------------------

    #[test]
    fn overlay_html_is_a_complete_document() {
        let data = data(BASIC, Some(bundled_benchmark_json()));
        let html = overlay_html(&data, &DevToolsState::new());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("id=\"devtools\""));
        assert!(html.ends_with("</html>"));
    }

    #[test]
    fn overlay_html_marks_the_active_panel() {
        let data = data(BASIC, None);
        let mut state = DevToolsState::new();
        state.process(DevToolsKey::Toggle);
        let first = overlay_html(&data, &state);
        assert!(first.contains("class=\"tab active\" data-panel=\"dom\""));
        assert!(!first.contains("class=\"tab active\" data-panel=\"style\""));
        state.process(DevToolsKey::Tab);
        let second = overlay_html(&data, &state);
        assert!(second.contains("class=\"tab active\" data-panel=\"style\""));
        assert_ne!(first, second);
    }

    #[test]
    fn overlay_html_marks_the_selected_dom_row() {
        let data = data(BASIC, None);
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), data.default_selection());
        let first = overlay_html(&data, &state);
        assert!(first.contains("class=\"row node selected\""));
        state.process(DevToolsKey::Down);
        let second = overlay_html(&data, &state);
        assert_ne!(first, second, "selection must change the rendered rows");
    }

    #[test]
    fn overlay_html_shows_a_dom_tree_summary() {
        let data = data(BASIC, None);
        let html = overlay_html(&data, &DevToolsState::new());
        assert!(html.contains("DOM tree"));
        assert!(html.contains("#document"));
        assert!(html.contains("&lt;body&gt;"));
        assert!(html.contains("hello"));
    }

    #[test]
    fn overlay_html_shows_style_rows_for_the_selected_node() {
        let data = data(BASIC, None);
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), data.default_selection());
        state.process(DevToolsKey::Tab);
        let html = overlay_html(&data, &state);
        assert!(html.contains("Computed style"));
        assert!(html.contains("display"));
        assert!(html.contains("font-size"));
        assert!(html.contains("box-model"));
    }

    #[test]
    fn built_in_body_style_has_block_display() {
        let data = data(BASIC, None);
        let rows = data.styles_for(data.default_selection());
        assert_eq!(
            rows.iter().find(|r| r.property == "display").unwrap().value,
            format!("{:?}", DisplayMode::Block)
        );
    }

    #[test]
    fn overlay_html_shows_display_list_counts() {
        let data = data(BASIC, None);
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), 0);
        state.process(DevToolsKey::Tab);
        state.process(DevToolsKey::Tab);
        let html = overlay_html(&data, &state);
        assert!(html.contains("Display list"));
        for (name, _) in data.snapshot.display_list.rows() {
            assert!(html.contains(&name), "missing command count {name}");
        }
    }

    #[test]
    fn overlay_html_shows_the_benchmark_dashboard_from_the_fixture() {
        let data = data(BASIC, Some(bundled_benchmark_json()));
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), 0);
        for _ in 0..3 {
            state.process(DevToolsKey::Tab);
        }
        let html = overlay_html(&data, &state);
        assert_eq!(state.panel(), DevToolsPanel::Performance);
        assert!(html.contains("Benchmark dashboard"));
        assert!(html.contains("gudea-bench-fixture"));
        assert!(html.contains("html-parse"));
        assert!(html.contains("synthetic values, not measured"));
    }

    #[test]
    fn overlay_html_without_a_report_says_unavailable() {
        let data = data(BASIC, None);
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), 0);
        for _ in 0..3 {
            state.process(DevToolsKey::Tab);
        }
        let html = overlay_html(&data, &state);
        assert!(html.contains("no benchmark report available"));
        assert!(!html.contains("gudea-bench-fixture"));
    }

    #[test]
    fn overlay_html_escapes_unescaped_content() {
        let source = "<html><body><p>&lt;script&gt;x</p></body></html>";
        let data = data(source, None);
        let html = overlay_html(&data, &DevToolsState::new());
        assert!(
            !html.contains("<script>"),
            "generated HTML must not contain a script element"
        );
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn overlay_html_is_deterministic() {
        let data = data(BASIC, Some(bundled_benchmark_json()));
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), 1);
        let a = overlay_html(&data, &state);
        let b = overlay_html(&data, &state);
        assert_eq!(a, b);
    }

    #[test]
    fn overlay_html_handles_data_without_styles_or_report() {
        let data = empty_data();
        let html = overlay_html(&data, &DevToolsState::new());
        assert!(html.contains("DOM tree"));
        let mut state = DevToolsState::new();
        state.open_with(data.node_count(), 0);
        state.process(DevToolsKey::Tab);
        let styles = overlay_html(&data, &state);
        assert!(styles.contains("no computed style for this node"));
        state.process(DevToolsKey::Tab);
        state.process(DevToolsKey::Tab);
        let performance = overlay_html(&data, &state);
        assert!(performance.contains("no benchmark report available"));
    }
}
