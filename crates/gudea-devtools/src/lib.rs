//! # gudea-devtools
//!
//! Data model and keyboard-toggled overlay for GUDEA DevTools. Every inspector
//! is a real, read-only view over an engine object; no value is fabricated.
//!
//! * [`dom_inspector`] — bounded, serializable DOM tree views.
//! * [`style_inspector`] — key/value rows over a computed style.
//! * [`layout_inspector`] — bounded walk of a layout box tree.
//! * [`display_list_inspector`] — counts/details of display commands.
//! * [`performance`] — std-only reader for `gudea-bench --json` output.
//! * [`overlay`] — pure key state machine and standalone overlay HTML.
//!
//! This crate is std-only and `#![forbid(unsafe_code)]`. It provides the
//! DevTools **data model plus an engine-rendered overlay**: [`overlay`]
//! generates a compact standalone HTML document and owns the keyboard state
//! machine. There is no live debugging protocol, no mouse inspection and no
//! heap profiler (all explicitly out of scope). The bundled benchmark report
//! is a clearly labelled synthetic UI fixture, not a performance claim.

#![forbid(unsafe_code)]

mod format;

pub mod display_list_inspector;
pub mod dom_inspector;
pub mod layout_inspector;
pub mod overlay;
pub mod performance;
pub mod style_inspector;

pub use overlay::{
    bundled_benchmark_json, data_from_source, default_node_index, escape_html, flatten_dom,
    overlay_html, DevToolsAction, DevToolsData, DevToolsKey, DevToolsPanel, DevToolsState,
    FlatNode, BUNDLED_BENCHMARK_JSON,
};

use gudea_benchmarks::json::Json;
use gudea_dom::Document;
use gudea_engine::style::ComputedStyle;
use gudea_layout::LayoutResult;
use gudea_renderer::DisplayList;

use display_list_inspector::{summarize_with_limit, DisplayListSummary};
use dom_inspector::{inspect_document, DomInspectOptions, DomNodeView};
use layout_inspector::{inspect_layout, LayoutInspectOptions, LayoutInspection};
use performance::{parse_report, BenchmarkSnapshot, ReportError};
use style_inspector::{inspect_style, StyleRow};

/// Limits applied by [`build_snapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotOptions {
    pub dom: DomInspectOptions,
    pub layout: LayoutInspectOptions,
    /// Maximum number of display commands kept as details.
    pub max_command_details: usize,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        SnapshotOptions {
            dom: DomInspectOptions::default(),
            layout: LayoutInspectOptions::default(),
            max_command_details: 32,
        }
    }
}

/// Everything a future panel would display, as plain data.
#[derive(Debug, Clone)]
pub struct DevToolsSnapshot {
    pub dom: DomNodeView,
    pub styles: Vec<StyleRow>,
    pub layout: Option<LayoutInspection>,
    pub display_list: DisplayListSummary,
    pub performance: Option<BenchmarkSnapshot>,
}

impl DevToolsSnapshot {
    /// Serializes the whole snapshot using the benchmark harness's std-only
    /// JSON writer, so the output can be consumed by any JSON reader.
    pub fn to_json(&self) -> String {
        Json::object(vec![
            ("dom", self.dom.to_json_value()),
            (
                "styles",
                Json::Arr(self.styles.iter().map(StyleRow::to_json_value).collect()),
            ),
            (
                "layout",
                self.layout
                    .as_ref()
                    .map(LayoutInspection::to_json_value)
                    .unwrap_or(Json::Null),
            ),
            ("display_list", self.display_list.to_json_value()),
            (
                "performance",
                self.performance
                    .as_ref()
                    .map(|p| performance_to_json(p))
                    .unwrap_or(Json::Null),
            ),
        ])
        .to_json()
    }
}

/// Builds all inspectors from live engine objects in one bounded pass.
///
/// `performance_json` is the raw string printed by `gudea-bench --json`; when
/// absent the performance section is `None`. A malformed report is an error
/// rather than a snapshot with invented zeros.
pub fn build_snapshot(
    doc: &Document,
    style: &ComputedStyle,
    layout: Option<&LayoutResult>,
    display_list: &DisplayList,
    performance_json: Option<&str>,
    options: &SnapshotOptions,
) -> Result<DevToolsSnapshot, ReportError> {
    let perf = match performance_json {
        Some(json) => Some(parse_report(json)?),
        None => None,
    };
    Ok(DevToolsSnapshot {
        dom: inspect_document(doc, &options.dom),
        styles: inspect_style(style),
        layout: layout.map(|l| inspect_layout(l, &options.layout)),
        display_list: summarize_with_limit(display_list, options.max_command_details),
        performance: perf,
    })
}

fn performance_to_json(snapshot: &BenchmarkSnapshot) -> Json {
    Json::object(vec![
        ("tool", Json::string(snapshot.tool.clone())),
        ("version", Json::string(snapshot.version.clone())),
        ("profile", Json::string(snapshot.profile.clone())),
        ("iterations", Json::Num(snapshot.iterations)),
        ("width", Json::Num(snapshot.width)),
        (
            "stages",
            Json::Arr(
                snapshot
                    .stages
                    .iter()
                    .map(|s| {
                        Json::object(vec![
                            ("id", Json::string(s.id.clone())),
                            ("median_ns", Json::Num(s.median_ns)),
                            ("mean_ns", Json::Num(s.mean_ns)),
                            ("total_ns", Json::Num(s.total_ns)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_benchmarks::{BenchmarkReport, StageResult, Timing};
    use gudea_dom::Document;
    use gudea_engine::style::ComputedStyle;
    use gudea_renderer::DisplayList;
    use std::time::Duration;

    fn fixture_json() -> String {
        let timing = Timing::from_samples(&[
            Duration::from_millis(1),
            Duration::from_millis(2),
            Duration::from_millis(3),
        ]);
        BenchmarkReport::new(
            "snapshot",
            3,
            800,
            vec![StageResult {
                id: "html-parse",
                label: "parse",
                input_bytes: 10,
                units: "nodes",
                work_units: 2,
                timing,
            }],
        )
        .to_json()
    }

    #[test]
    fn empty_snapshot_serializes_all_sections() {
        let doc = Document::new();
        let style = ComputedStyle::default();
        let list = DisplayList::new();
        let snapshot =
            build_snapshot(&doc, &style, None, &list, None, &SnapshotOptions::default()).unwrap();
        let json = snapshot.to_json();
        for needle in [
            "\"dom\":",
            "\"styles\":",
            "\"layout\":null",
            "\"display_list\":",
            "\"performance\":null",
        ] {
            assert!(json.contains(needle), "snapshot JSON missing {needle:?}");
        }
    }

    #[test]
    fn snapshot_with_performance_includes_real_stage_timings() {
        let doc = Document::new();
        let style = ComputedStyle::default();
        let list = DisplayList::new();
        let perf = fixture_json();
        let snapshot = build_snapshot(
            &doc,
            &style,
            None,
            &list,
            Some(&perf),
            &SnapshotOptions::default(),
        )
        .unwrap();
        assert_eq!(
            snapshot
                .performance
                .unwrap()
                .stage("html-parse")
                .unwrap()
                .total_ns,
            6_000_000
        );
    }

    #[test]
    fn malformed_performance_json_is_an_error() {
        let doc = Document::new();
        let style = ComputedStyle::default();
        let list = DisplayList::new();
        assert!(build_snapshot(
            &doc,
            &style,
            None,
            &list,
            Some("not json"),
            &SnapshotOptions::default(),
        )
        .is_err());
    }
}
