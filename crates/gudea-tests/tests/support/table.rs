//! Machine-verification for the newer conformance scenario kinds (c52 onward).
//!
//! Files in this family carry a top-level `Scenario kind: <kind>` line. Each
//! `### ` section has a fenced `Result table:` block whose rows are
//! `label :: mode :: input :: expected`. Every row is executed against the real
//! engine; a wrong expected value is a hard failure. Sections that depend on
//! an API another agent has not landed yet carry a `Verification: pending ...`
//! line: they are reported explicitly and are **never** counted as verified.
//!
//! std-only, no unsafe, no mocked results.

#![forbid(unsafe_code)]

use gudea_css::media::parse_media_query_list_from_str;
use gudea_css::{
    parse_layer_prelude_from_str, parse_selectors, parse_stylesheet, AtRuleBlock, LayerPrelude,
    Rule as CssRule, SelectorList, SimpleSelector,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use gudea_browser::render_html_source;
use gudea_dom::{Document, FormData, Namespace, NodeData, NodeId};
use gudea_engine::animation::{CssName, TimingFunction, TransitionSpec};
use gudea_engine::interpolation::{
    interpolate, is_animatable_property, AnimationClock, TransitionDriver,
};
use gudea_engine::matching::matches_selector_list;
use gudea_engine::media::matches_media_query_list;
use gudea_engine::style::StyleEngine;
use gudea_engine::style::{
    AlignItems, BorderColors, BreakValue, Color, ComputedStyle, DisplayMode, EdgeF32,
    FlexDirection, FlexWrap, Float, JustifyContent, SizeValue,
};
use gudea_engine::Viewport;
use gudea_font::{generic_preferences, FontBook};
use gudea_html::parse as parse_html;
use gudea_javascript::ast::{ExportDecl, Ident, ImportSpecifier, ModuleName, Stmt};
use gudea_javascript::module::ModuleGraph;
use gudea_javascript::promise::pending_microtask_count;
use gudea_javascript::value::Value;
use gudea_javascript::{
    clear_microtasks, drain_microtasks, eval_program, parse_module, queue_microtask, ProgramKind,
};
use gudea_layout::{
    layout_document, paginate, BoxKind, FixedWidthMeasurer, LayoutBox, Rect, StyleMap, TextMeasurer,
};
use gudea_network::cache::store::StoredResponse;
use gudea_network::cache::{current_age, freshness_lifetime, lookup, parse_cache_control};
use gudea_network::dns::{
    DnsCache, DnsCacheStatus, HostsFile, NegativeReason, ResolveError, ResolveSource, Resolver,
    SystemResolveError,
};
use gudea_network::fetch::{choose_initial_url, is_redirect, next_redirect, parse_url};
use gudea_network::h2::{
    data, decode_frame, encode_settings, headers, Frame as H2Frame, FrameType, H2Connection,
    PeerSettings, Setting, DEFAULT_MAX_FRAME_SIZE,
};
use gudea_network::http::Response;
use gudea_network::https_first::{self, Attempt, HttpsFirstMode};
use gudea_network::websocket::{
    decode_frame_with_policy, encode_client_frame, is_valid_close_code, parse_websocket_url,
    FixedMask, Frame, MaskPolicy, OpCode,
};
use gudea_platform::{
    ChildSpec, EnvPolicy, FakeChildFactory, Platform, ProcessConfig, ProcessConfigError,
    ProcessSupervisor, ResourceLimits, SandboxPlan, SupervisorOptions,
};
use gudea_privacy::{Request, ResourceType, RuleSet};
use gudea_renderer::gpu::{translate_to_quads, GpuQuadKind};
use gudea_renderer::image::{decode_image, encode_png_compressed, encode_png_stored};
use gudea_renderer::{Canvas, DisplayCommand, DisplayList, Transform};
use gudea_security::capability::{CheckResult, DenyReason};
use gudea_security::csp::{
    parse as parse_csp, CheckContext, Decision, ResourceSource, ResourceType as CspResourceType,
    ViolationReason,
};
use gudea_security::origin::{registrable_domain, same_origin, same_site, site_key, Origin};
use gudea_security::{
    BrowsingContextGroup, Capability, CapabilityChecker, OpaqueReason, Operation, OriginScope,
    SiteInstance, SiteIsolationPolicy,
};
// (Capability/CapabilityChecker/Operation/OriginScope come from this re-export.)
use gudea_storage::downloads::Downloads;
use gudea_storage::webstorage::{StorageArea, WebStorage};
use gudea_sync::{reconcile, ChangeRecord, ConflictPolicy};
use gudea_webapi::workers::{WorkerError, WorkerLimits, WorkerScheduler};
use gudea_webapi::{CanvasOp, Runtime as WebRuntime};

use super::allowlist::Allowlist;
use super::verify::serialize_input;

/// The engine surface a scenario file exercises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenarioKind {
    /// gudea-css parse/serialize/AST (custom properties included).
    Css,
    /// gudea-layout computed-style flexbox geometry.
    Flex,
    /// gudea-javascript `eval_program` completion values.
    Js,
    /// gudea-privacy filter-list request decisions.
    Privacy,
    /// gudea-network HTTPS-first upgrade/fallback decision table.
    HttpsFirst,
    /// gudea-network RFC 9111 cache freshness/lookup decision table.
    Cache,
    /// gudea-webapi captured console (`Runtime::console`).
    WebConsole,
    /// gudea-webapi deterministic timer queue (`Runtime::pump_timers`).
    WebTimer,
    /// gudea-security origin keys / same-origin storage isolation.
    WebStorage,
    /// CSS float layout geometry (not implemented by gudea-layout yet).
    Float,
    /// gudea-network URL parsing / redirect resolution decisions.
    FetchUrl,
    /// ES module parse-time linking shape (`gudea-javascript::parse_module`).
    ModuleLinking,
    /// CSS table display / geometry decisions (`gudea-engine` computed style).
    TableGeometry,
    /// HTML form control markup decisions (`gudea-html` + `gudea-dom`).
    FormData,
    /// WebSocket URL / resource-classification decisions.
    WebSocket,
    /// URL / URLSearchParams-style URL decisions.
    UrlApi,
    /// Download manager state-machine transitions (`gudea-storage::downloads`).
    Download,
    /// Site-isolation / storage-compartment decisions.
    SiteIsolation,
    /// Text measurement and font-size/weight decisions.
    TextFont,
    /// Animation easing / style interpolation (c87).
    Animation,
    /// PNG encode → decode round-trip and compression (c88).
    Png,
    /// CSS `@layer` / nesting AST decisions (c89).
    CssLayer,
    /// Promise/microtask FIFO ordering (c90).
    Microtask,
    /// Worker message scheduling (c91).
    Worker,
    /// DNS hosts-file / cache decisions (c92).
    Dns,
    /// Credential capability decisions (c93).
    Credential,
    /// Sync merge outcomes (c94).
    SyncMerge,
    /// c95-c96: DOM contract tables (serialization escaping, attribute case,
    /// event dispatch order).
    DomContract,
    /// c97-c98: CSS cascade and selector-matching contracts against the real
    /// style engine.
    CssContract,
    /// c99: JavaScript eval + Promise/microtask contracts.
    JsContract,
    /// c100: HTML tree-construction contracts from spec examples.
    TreeConstruction,
    /// c101: networking decision tables (cache / HTTPS-first / DNS).
    NetworkDecision,
    /// c102: security capability decision tables.
    SecurityDecision,
    /// c103: host-driven microtask ordering (async/await itself is pending).
    AsyncMicrotask,
    /// c104: HTTP/2 frame / SETTINGS / fetch decisions.
    H2Fetch,
    /// c105: site-isolation browsing-context placement + capability transfer.
    IsolationPlacement,
    /// c106: display-list → GPU quad translation.
    GpuQuad,
    /// c107: MessagePort scheduling (not implemented in gudea-webapi).
    MessagePort,
    /// c108: fragmentation / pagination geometry (`gudea-layout::paginate`).
    PaginationGeometry,
    /// c109: SVG/MathML foreign-content tree shape (`gudea-html` + `gudea-dom`).
    ForeignTree,
    /// c110: accessibility roles derived from the DOM (`gudea-a11y::build_tree`).
    A11yRole,
    /// c112: canvas 2D recording / raster-replay subset (`gudea-webapi`).
    Canvas2d,
    /// c113: end-to-end `<canvas>` blit through `gudea-browser`'s page render.
    CanvasBlit,
    /// c114: `gudea-platform` process-launch shaping (`ProcessConfig`/`ChildSpec`).
    ProcessLaunch,
}

impl ScenarioKind {
    pub fn parse(s: &str) -> Option<Self> {
        let key = s.trim().to_ascii_lowercase();
        match key.as_str() {
            "css" | "css-serialization" | "css-custom-properties" | "css-media" => {
                Some(ScenarioKind::Css)
            }
            "flex" | "flex-layout" | "flexbox" => Some(ScenarioKind::Flex),
            "js" | "js-eval" | "javascript" => Some(ScenarioKind::Js),
            "privacy" | "privacy-decision" => Some(ScenarioKind::Privacy),
            "https" | "https-first" | "https-first-decision" | "https-decision" => {
                Some(ScenarioKind::HttpsFirst)
            }
            "cache" | "http-cache" | "cache-decision" => Some(ScenarioKind::Cache),
            "console" | "webapi-console" | "web-console" => Some(ScenarioKind::WebConsole),
            "timer" | "webapi-timer" | "web-timer" => Some(ScenarioKind::WebTimer),
            "web-storage" | "storage" | "origin-isolation" => Some(ScenarioKind::WebStorage),
            "float" | "float-layout" | "float-geometry" => Some(ScenarioKind::Float),
            "url" | "url-resolution" | "fetch-url" | "fetch" => Some(ScenarioKind::FetchUrl),
            "module" | "module-linking" | "es-module" => Some(ScenarioKind::ModuleLinking),
            "table-geometry" | "css-table" | "table-layout" => Some(ScenarioKind::TableGeometry),
            "form" | "form-data" | "html-form" => Some(ScenarioKind::FormData),
            "websocket" | "ws" | "websocket-decision" => Some(ScenarioKind::WebSocket),
            "url-api" | "url-api-decision" | "urlsearchparams" => Some(ScenarioKind::UrlApi),
            "download" | "download-state" | "downloads" => Some(ScenarioKind::Download),
            "site-isolation" | "site-isolation-decision" | "site-isolate" => {
                Some(ScenarioKind::SiteIsolation)
            }
            "text-font" | "text-font-selection" | "text-measure" => Some(ScenarioKind::TextFont),
            "animation" | "animation-easing" | "interpolation" => Some(ScenarioKind::Animation),
            "png" | "png-compression" | "png-roundtrip" => Some(ScenarioKind::Png),
            "css-layer" | "layer" | "css-nesting" | "css-layer-nesting" => {
                Some(ScenarioKind::CssLayer)
            }
            "microtask" | "promise" | "promise-microtask" => Some(ScenarioKind::Microtask),
            "worker" | "worker-message" | "worker-scheduling" => Some(ScenarioKind::Worker),
            "dns" | "dns-hosts" | "dns-cache" => Some(ScenarioKind::Dns),
            "credential" | "credential-capability" | "credentials" => {
                Some(ScenarioKind::Credential)
            }
            "sync" | "sync-merge" | "merge" => Some(ScenarioKind::SyncMerge),
            "dom" | "dom-contract" | "dom-serialization" | "dom-attributes" | "dom-events" => {
                Some(ScenarioKind::DomContract)
            }
            "css-contract" | "cascade" | "selector-match" | "css-cascade" => {
                Some(ScenarioKind::CssContract)
            }
            "js-contract" | "javascript-contract" | "js-contracts" => {
                Some(ScenarioKind::JsContract)
            }
            "tree-construction" | "html-tree" | "tree-contract" => {
                Some(ScenarioKind::TreeConstruction)
            }
            "network" | "network-decision" | "network-decisions" | "net" => {
                Some(ScenarioKind::NetworkDecision)
            }
            "security" | "security-decision" | "security-decisions" | "capability" => {
                Some(ScenarioKind::SecurityDecision)
            }
            "async" | "async-microtask" | "microtask-ordering" | "async-microtask-ordering" => {
                Some(ScenarioKind::AsyncMicrotask)
            }
            "h2" | "h2-fetch" | "http2" | "http2-fetch" | "h2-decision" => {
                Some(ScenarioKind::H2Fetch)
            }
            "isolation-placement" | "site-placement" | "placement" | "browsing-context" => {
                Some(ScenarioKind::IsolationPlacement)
            }
            "gpu" | "gpu-quad" | "gpu-quad-translation" | "quad" => Some(ScenarioKind::GpuQuad),
            "messageport" | "message-port" | "message-channel" => Some(ScenarioKind::MessagePort),
            "pagination" | "pagination-geometry" | "paged" | "fragmentation" => {
                Some(ScenarioKind::PaginationGeometry)
            }
            "foreign-tree" | "svg" | "mathml" | "svg-mathml" | "foreign-content" => {
                Some(ScenarioKind::ForeignTree)
            }
            "a11y" | "accessibility" | "accessibility-role" | "a11y-role" | "aria-role" => {
                Some(ScenarioKind::A11yRole)
            }
            "canvas" | "canvas-2d" | "canvas-2d-subset" | "canvas-ops" | "canvas-recording" => {
                Some(ScenarioKind::Canvas2d)
            }
            "canvas-page-blit" | "canvas-blit" | "page-blit" => Some(ScenarioKind::CanvasBlit),
            "process-launch-shaping" | "launch-shaping" | "process-launch" | "launch" => {
                Some(ScenarioKind::ProcessLaunch)
            }
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScenarioKind::Css => "css",
            ScenarioKind::Flex => "flex",
            ScenarioKind::Js => "js",
            ScenarioKind::Privacy => "privacy",
            ScenarioKind::HttpsFirst => "https-first",
            ScenarioKind::Cache => "cache",
            ScenarioKind::WebConsole => "web-console",
            ScenarioKind::WebTimer => "web-timer",
            ScenarioKind::WebStorage => "web-storage",
            ScenarioKind::Float => "float",
            ScenarioKind::FetchUrl => "fetch-url",
            ScenarioKind::ModuleLinking => "module-linking",
            ScenarioKind::TableGeometry => "table-geometry",
            ScenarioKind::FormData => "form-data",
            ScenarioKind::WebSocket => "websocket",
            ScenarioKind::UrlApi => "url-api",
            ScenarioKind::Download => "download",
            ScenarioKind::SiteIsolation => "site-isolation",
            ScenarioKind::TextFont => "text-font",
            ScenarioKind::Animation => "animation",
            ScenarioKind::Png => "png",
            ScenarioKind::CssLayer => "css-layer",
            ScenarioKind::Microtask => "microtask",
            ScenarioKind::Worker => "worker",
            ScenarioKind::Dns => "dns",
            ScenarioKind::Credential => "credential",
            ScenarioKind::SyncMerge => "sync-merge",
            ScenarioKind::DomContract => "dom-contract",
            ScenarioKind::CssContract => "css-contract",
            ScenarioKind::JsContract => "js-contract",
            ScenarioKind::TreeConstruction => "tree-construction",
            ScenarioKind::NetworkDecision => "network-decision",
            ScenarioKind::SecurityDecision => "security-decision",
            ScenarioKind::AsyncMicrotask => "async-microtask",
            ScenarioKind::H2Fetch => "h2-fetch",
            ScenarioKind::IsolationPlacement => "isolation-placement",
            ScenarioKind::GpuQuad => "gpu-quad",
            ScenarioKind::MessagePort => "message-port",
            ScenarioKind::PaginationGeometry => "pagination-geometry",
            ScenarioKind::ForeignTree => "foreign-tree",
            ScenarioKind::A11yRole => "a11y-role",
            ScenarioKind::Canvas2d => "canvas-2d",
            ScenarioKind::CanvasBlit => "canvas-blit",
            ScenarioKind::ProcessLaunch => "process-launch",
        }
    }
}

/// Whether a section is actually executed. `Pending` is never counted as
/// verified; the reason is printed in the summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verification {
    Machine,
    Pending(String),
}

/// One `label :: mode :: input :: expected` table row.
#[derive(Debug, Clone)]
pub struct Row {
    pub line: usize,
    pub label: String,
    pub mode: String,
    pub input: String,
    pub expected: String,
}

/// One `### ` scenario section of a newer-kind corpus file.
#[derive(Debug, Clone)]
pub struct TableScenario {
    pub file: String,
    pub name: String,
    pub kind: ScenarioKind,
    pub input: Option<String>,
    pub expected: Option<String>,
    pub rows: Vec<Row>,
    pub verification: Verification,
    pub status: String,
}

fn plain_label(raw: &str) -> String {
    let mut s = raw.trim();
    while s.starts_with('#') {
        s = s[1..].trim_start();
    }
    if s.starts_with("- ") || s.starts_with("* ") || s.starts_with("+ ") {
        s = s[2..].trim_start();
    }
    s.chars()
        .filter(|c| !matches!(c, '*' | '_' | '`'))
        .collect::<String>()
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase()
}

/// Returns the kind declared anywhere in the file, or `None` for legacy HTML
/// corpus files (which must keep using the original harness).
pub fn file_kind(text: &str) -> Option<ScenarioKind> {
    let mut in_fence = false;
    for raw in text.lines() {
        let t = raw.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = t.strip_prefix("Scenario kind:") {
            if let Some(k) = ScenarioKind::parse(rest) {
                return Some(k);
            }
        }
    }
    None
}

#[derive(Debug, Default)]
struct Builder {
    name: String,
    input: Option<String>,
    expected: Option<String>,
    table: Vec<(usize, String)>,
    verification: Option<Verification>,
    status: String,
}

fn finish(b: Builder, kind: ScenarioKind, rel: &str, out: &mut Vec<TableScenario>) {
    let mut rows = Vec::new();
    for (line_no, raw) in &b.table {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<String> = line.split("::").map(|f| f.trim().to_string()).collect();
        if fields.len() != 4 {
            rows.push(Row {
                line: *line_no,
                label: line.to_string(),
                mode: "invalid".into(),
                input: "expected 4 `::`-separated fields".into(),
                expected: line.to_string(),
            });
            continue;
        }
        rows.push(Row {
            line: *line_no,
            label: fields[0].clone(),
            mode: fields[1].clone(),
            input: fields[2].clone(),
            expected: fields[3].clone(),
        });
    }
    out.push(TableScenario {
        file: rel.to_string(),
        name: b.name,
        kind,
        input: b.input,
        expected: b.expected,
        rows,
        verification: b.verification.unwrap_or(Verification::Machine),
        status: b.status,
    });
}

/// Extracts every `### ` scenario section of a newer-kind file.
pub fn extract_table_file(text: &str, rel: &str, kind: ScenarioKind) -> Vec<TableScenario> {
    let mut out = Vec::new();
    let mut cur: Option<Builder> = None;
    let mut last_label = String::new();
    let mut fence: Option<(String, Vec<(usize, String)>)> = None;
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let t = raw.trim();
        if let Some((label, buf)) = fence.as_mut() {
            if t.starts_with("```") || t.starts_with("~~~") {
                let (label, content) = (label.clone(), std::mem::take(buf));
                fence = None;
                if let Some(b) = cur.as_mut() {
                    match label.as_str() {
                        "input" if b.input.is_none() => {
                            b.input = Some(
                                content
                                    .into_iter()
                                    .map(|(_, s)| s)
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            )
                        }
                        "expected" if b.expected.is_none() => {
                            b.expected = Some(
                                content
                                    .into_iter()
                                    .map(|(_, s)| s)
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            )
                        }
                        "table" => b.table.extend(content),
                        _ => {}
                    }
                }
                continue;
            }
            buf.push((line_no, raw.to_string()));
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            let label = plain_label(&last_label);
            let block = if label.contains("result") || label.contains("table") {
                "table"
            } else if label.contains("input") {
                "input"
            } else if label.contains("serial")
                || label.contains("fixed")
                || label.contains("expect")
            {
                "expected"
            } else {
                "other"
            };
            fence = Some((block.to_string(), Vec::new()));
            continue;
        }
        if let Some(rest) = t.strip_prefix("### ") {
            if let Some(b) = cur.take() {
                finish(b, kind, rel, &mut out);
            }
            cur = Some(Builder {
                name: rest.trim().trim_end_matches('#').trim().to_string(),
                ..Builder::default()
            });
            last_label.clear();
            continue;
        }
        if t.starts_with('#') {
            // A `##`/`#` heading closes a section, just like `###` does.
            if let Some(b) = cur.take() {
                finish(b, kind, rel, &mut out);
            }
            last_label = t.to_string();
            continue;
        }
        if t.is_empty() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("Verification:") {
            if let Some(b) = cur.as_mut() {
                let reason = rest.trim().to_string();
                b.verification = if reason.eq_ignore_ascii_case("machine") {
                    Some(Verification::Machine)
                } else {
                    Some(Verification::Pending(reason))
                };
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("Status:") {
            if let Some(b) = cur.as_mut() {
                b.status = rest.trim().to_string();
            }
            continue;
        }
        last_label = t.to_string();
    }
    if let Some((_, content)) = fence {
        if let Some(b) = cur.as_mut() {
            b.table.extend(content);
        }
    }
    if let Some(b) = cur.take() {
        finish(b, kind, rel, &mut out);
    }
    out
}

/// Outcome of verifying one scenario: number of real engine checks and every
/// precise failure message (all rows are checked, not just the first one).
#[derive(Debug, Default)]
pub struct ScenarioOutcome {
    pub checks: usize,
    pub failures: Vec<String>,
}

/// Aggregated result of one newer-kind corpus file.
#[derive(Debug, Default)]
pub struct TableRun {
    pub scenarios: usize,
    pub verified: usize,
    pub checks: usize,
    pub pending: Vec<(String, String, String)>,
    pub allowlisted: Vec<(String, String, String, String)>,
    pub failures: Vec<String>,
    pub skips: Vec<(String, String, String)>,
}

/// Runs one newer-kind file against the real engine.
pub fn run_table_file(text: &str, rel: &str, allow: &Allowlist) -> TableRun {
    let mut run = TableRun::default();
    let Some(kind) = file_kind(text) else {
        return run;
    };
    let scenarios = extract_table_file(text, rel, kind);
    if scenarios.is_empty() {
        run.skips.push((
            rel.to_string(),
            "(whole file)".into(),
            "no `### ` scenario sections found".into(),
        ));
        return run;
    }
    for s in scenarios {
        run.scenarios += 1;
        if let Verification::Pending(reason) = &s.verification {
            run.pending
                .push((rel.to_string(), s.name.clone(), reason.clone()));
            continue;
        }
        let outcome = verify_scenario(&s);
        run.checks += outcome.checks;
        let mut ok = true;
        if s.status.is_empty() {
            outcome_failures_push(
                &mut run,
                &s,
                allow,
                "oracle completeness".into(),
                "scenario has no `Status:` line".into(),
                &mut ok,
            );
        }
        if s.rows.is_empty() && s.input.is_none() {
            ok = false;
            outcome_failures_push(
                &mut run,
                &s,
                allow,
                "oracle completeness".into(),
                "scenario has no Input block and no Result table".into(),
                &mut ok,
            );
        }
        for fail in outcome.failures {
            outcome_failures_push(&mut run, &s, allow, "result".into(), fail, &mut ok);
        }
        if ok {
            run.verified += 1;
        }
    }
    run
}

fn outcome_failures_push(
    run: &mut TableRun,
    s: &TableScenario,
    allow: &Allowlist,
    check: String,
    detail: String,
    ok: &mut bool,
) {
    *ok = false;
    let detail = format!("[{check}] {detail}");
    if let Some(reason) = allow.reason_for(&s.file, &s.name) {
        run.allowlisted
            .push((s.file.clone(), s.name.clone(), detail, reason.to_string()));
    } else {
        run.failures.push(format!(
            "conformance mismatch\n  file:     {}\n  scenario: {:?} (kind {})\n  {detail}",
            s.file,
            s.name,
            s.kind.label()
        ));
    }
}

fn verify_scenario(s: &TableScenario) -> ScenarioOutcome {
    let mut out = ScenarioOutcome::default();
    if let (Some(input), Some(expected)) = (&s.input, &s.expected) {
        match s.kind {
            ScenarioKind::Css => check_css_serialization(input, expected, &mut out),
            ScenarioKind::Js => {
                let got = eval_debug(input);
                out.checks += 1;
                if got != *expected {
                    out.failures.push(format!(
                        "Input block eval differs\n    input:    {input:?}\n    expected: {expected:?}\n    actual:   {got:?}"
                    ));
                }
            }
            _ => {
                out.checks += 1;
                out.failures.push(format!(
                    "kind {} does not support an Input/Expected pair; use a Result table",
                    s.kind.label()
                ));
            }
        }
    }
    for row in &s.rows {
        if row.mode == "invalid" {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: {}",
                row.label, row.line, row.input
            ));
            continue;
        }
        match row.mode.as_str() {
            "serialization" => check_css_serialization(&row.input, &row.expected, &mut out),
            "declarations" => {
                out.checks += 1;
                let got = css_declaration_digest(&row.input);
                if got != row.expected {
                    out.failures.push(format!(
                        "row {:?} at table line {} declaration digest differs\n    input:    {:?}\n    expected: {:?}\n    actual:   {:?}",
                        row.label, row.line, row.input, row.expected, got
                    ));
                }
            }
            "shape" => {
                out.checks += 1;
                let got = css_shape(&row.input);
                if got != row.expected {
                    out.failures.push(format!(
                        "row {:?} at table line {} AST shape differs\n    input:    {:?}\n    expected: {:?}\n    actual:   {:?}",
                        row.label, row.line, row.input, row.expected, got
                    ));
                }
            }
            "eval" => {
                out.checks += 1;
                let got = eval_debug(&row.input);
                if got != row.expected {
                    out.failures.push(format!(
                        "row {:?} at table line {} eval differs\n    expression: {:?}\n    expected:   {:?}\n    actual:     {:?}",
                        row.label, row.line, row.input, row.expected, got
                    ));
                }
            }
            "geometry" => check_geometry(row, &mut out),
            "decision" => check_decision(row, &mut out),
            "eval-media" => check_media(row, &mut out),
            "computed-style" => check_computed_style(row, &mut out),
            "https-decision" => check_https_decision(row, &mut out),
            "https-rewrite" => check_https_rewrite(row, &mut out),
            "local-host" => check_local_host(row, &mut out),
            "cache-control" => check_cache_control(row, &mut out),
            "cache-lookup" => check_cache_lookup(row, &mut out),
            "cache-age" => check_cache_age(row, &mut out),
            "cache-lifetime" => check_cache_lifetime(row, &mut out),
            "console" => check_console(row, &mut out),
            "timer" => check_timer(row, &mut out),
            "origin-key" => check_origin_key(row, &mut out),
            "origin-relation" => check_origin_relation(row, &mut out),
            "origin-site-key" => check_site_key(row, &mut out),
            "storage-capability" => check_storage_capability(row, &mut out),
            "url-parse" => check_url_parse(row, &mut out),
            "url-redirect" => check_url_redirect(row, &mut out),
            "redirect-status" => check_redirect_status(row, &mut out),
            "fetch-policy" => check_fetch_policy(row, &mut out),
            "registrable-domain" => check_registrable_domain(row, &mut out),
            "float-geometry" => check_float_geometry(row, &mut out),
            "table-geometry" => check_table_geometry(row, &mut out),
            "module-parse" => check_module_parse(row, &mut out),
            "module-link" => check_module_link(row, &mut out),
            "computed-display" => check_computed_display(row, &mut out),
            "form-controls" => check_form_controls(row, &mut out),
            "form-data" => check_form_data(row, &mut out),
            "ws-resource-type" => check_ws_resource_type(row, &mut out),
            "ws-csp" => check_ws_csp(row, &mut out),
            "ws-url" => check_ws_url(row, &mut out),
            "ws-frame" => check_ws_frame(row, &mut out),
            "ws-close-code" => check_ws_close_code(row, &mut out),
            "web-api" => check_console(row, &mut out),
            "isolate-decision" => check_isolate_decision(row, &mut out),
            "download-transition" => check_download_transition(row, &mut out),
            "storage-compartment" => check_storage_compartment(row, &mut out),
            "text-measure" => check_text_measure(row, &mut out),
            "computed-font" => check_computed_font(row, &mut out),
            "generic-family" => check_generic_family(row, &mut out),
            "empty-book-fallback" => check_empty_book_fallback(row, &mut out),
            // c87-c94: this wave's real engine APIs.
            "easing" => check_easing(row, &mut out),
            "progress" => check_progress(row, &mut out),
            "interpolate" => check_interpolate(row, &mut out),
            "animatable" => check_animatable(row, &mut out),
            "clock" => check_clock(row, &mut out),
            "driver" => check_driver(row, &mut out),
            "png-roundtrip" => check_png_roundtrip(row, &mut out),
            "png-compression" => check_png_compression(row, &mut out),
            "layer-prelude" => check_layer_prelude(row, &mut out),
            "layer-order" => check_layer_order(row, &mut out),
            "nesting" => check_nesting(row, &mut out),
            "microtask-order" => check_microtask_order(row, &mut out),
            "worker-flow" => check_worker_flow(row, &mut out),
            "worker-limit" => check_worker_limit(row, &mut out),
            "hosts-lookup" => check_hosts_lookup(row, &mut out),
            "dns-cache" => check_dns_cache(row, &mut out),
            "dns-resolve" => check_dns_resolve(row, &mut out),
            "credential-check" => check_credential_check(row, &mut out),
            "credential-attenuate" => check_credential_attenuate(row, &mut out),
            "merge-outcome" => check_merge_outcome(row, &mut out),
            // c95-c100: DOM/CSS/JS/tree contracts. Each mode calls a real
            // engine API; no oracle value is mocked or inferred from the
            // engine's own output.
            "dom-serialize" => check_dom_serialize(row, &mut out),
            "dom-attr" => check_dom_attr(row, &mut out),
            "dom-attr-set" => check_dom_attr_set(row, &mut out),
            "dom-event" => check_dom_event(row, &mut out),
            "dom-tree" => check_dom_tree(row, &mut out),
            "cascade" => check_cascade(row, &mut out),
            "selector-match" => check_selector_match(row, &mut out),
            // c103-c110 — this wave's decision tables. Every mode below calls
            // a real public engine API; there are no mocked or echoed results.
            "microtask-queue" => check_microtask_queue(row, &mut out),
            "async-order" => match microtask_order_digest(row.input.trim()) {
                Ok(got) => assert_row(row, &mut out, got),
                Err(e) => row_fail(row, &mut out, e),
            },
            "timer-microtask" => check_timer_microtask(row, &mut out),
            "h2-frame" => check_h2_frame(row, &mut out),
            "h2-settings" => check_h2_settings(row, &mut out),
            "h2-fetch" => check_h2_fetch(row, &mut out),
            "placement-join" => check_placement_join(row, &mut out),
            "placement-transfer" => check_placement_transfer(row, &mut out),
            "quad-translate" => check_quad_translate(row, &mut out),
            "message-port" => check_message_port(row, &mut out),
            "pagination-geometry" => check_pagination_geometry(row, &mut out),
            "foreign-tree" => check_foreign_tree(row, &mut out),
            "a11y-role" => check_a11y_role(row, &mut out),
            // c112-c114 — Wave 19-22 surface: canvas recording/raster replay,
            // the end-to-end canvas page blit, and process-launch shaping.
            "canvas-fill-style" => check_canvas_fill_style(row, &mut out),
            "canvas-op" => check_canvas_op(row, &mut out),
            "canvas-pixel" => check_canvas_pixel(row, &mut out),
            "canvas-image-data" => check_canvas_image_data(row, &mut out),
            "canvas-data-url" => check_canvas_data_url(row, &mut out),
            "canvas-blit" => check_canvas_blit(row, &mut out),
            "launch-shaping" => check_launch_shaping(row, &mut out),
            other => {
                out.checks += 1;
                out.failures.push(format!(
                    "row {:?} at table line {} has unknown mode {other:?}",
                    row.label, row.line
                ));
            }
        }
    }
    out
}

/// Evaluates a JS expression with the real library API used by `gudea eval`.
pub fn eval_debug(source: &str) -> String {
    match eval_program(source) {
        Ok(v) => v.to_debug_string(),
        Err(e) => format!("ERROR:{:?}", e.kind),
    }
}

fn check_css_serialization(input: &str, expected: &str, out: &mut ScenarioOutcome) {
    out.checks += 1;
    let parsed = parse_stylesheet(input);
    if !parsed.errors.is_empty() {
        out.failures.push(format!(
            "CSS input produced parse errors: {:?}\n    input: {input:?}",
            parsed.errors
        ));
        return;
    }
    let actual = parsed.stylesheet.to_css();
    if actual.trim() != expected.trim() {
        out.failures.push(format!(
            "CSS serialization differs\n    input:    {input:?}\n    expected: {:?}\n    actual:   {actual:?}",
            expected.trim()
        ));
        return;
    }
    out.checks += 1;
    let again = parse_stylesheet(&actual);
    if !again.errors.is_empty() || again.stylesheet.to_css() != actual {
        out.failures.push(format!(
            "CSS serialization is not a fixed point\n    serialized: {actual:?}\n    second:     {:?}\n    errors:     {:?}",
            again.stylesheet.to_css(),
            again.errors
        ));
    }
}

fn css_declaration_digest(css: &str) -> String {
    fn walk(rules: &[CssRule], out: &mut Vec<String>) {
        for r in rules {
            match r {
                CssRule::Qualified(q) => {
                    for d in &q.declarations {
                        out.push(format!(
                            "{}|{}|{}|{}",
                            d.name,
                            d.value_raw,
                            if d.is_custom_property {
                                "custom"
                            } else {
                                "std"
                            },
                            if d.important { "important" } else { "normal" }
                        ));
                    }
                }
                CssRule::At(a) => {
                    if let AtRuleBlock::Rules(rs) = &a.block {
                        walk(rs, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&parse_stylesheet(css).stylesheet.rules, &mut out);
    out.join(";")
}

fn css_shape(css: &str) -> String {
    fn rule_shape(r: &CssRule) -> String {
        match r {
            CssRule::At(a) => {
                let block = match &a.block {
                    AtRuleBlock::None => ";".to_string(),
                    AtRuleBlock::Rules(rs) => format!("{{{}}}", rs.len()),
                    AtRuleBlock::Raw(_) => "{raw}".to_string(),
                };
                format!("@{}[{}]{}", a.name, a.prelude, block)
            }
            CssRule::Qualified(q) => format!(
                "{{{}}}",
                q.declarations
                    .iter()
                    .map(|d| d.name.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
    parse_stylesheet(css)
        .stylesheet
        .rules
        .iter()
        .map(rule_shape)
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_size(s: &str) -> Option<SizeValue> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("auto") {
        Some(SizeValue::Auto)
    } else {
        s.parse::<f32>().ok().map(SizeValue::Px)
    }
}

fn parse_size_pair(s: &str) -> Option<(SizeValue, SizeValue)> {
    let (a, b) = s.trim().split_once('x')?;
    Some((parse_size(a)?, parse_size(b)?))
}

#[derive(Debug, Clone, Copy)]
struct FlexCase {
    dir: FlexDirection,
    justify: JustifyContent,
    wrap: FlexWrap,
    align: AlignItems,
    gap_main: f32,
    gap_cross: f32,
}

impl Default for FlexCase {
    fn default() -> Self {
        FlexCase {
            dir: FlexDirection::Row,
            justify: JustifyContent::FlexStart,
            wrap: FlexWrap::NoWrap,
            align: AlignItems::Stretch,
            gap_main: 0.0,
            gap_cross: 0.0,
        }
    }
}

fn parse_flex_options(src: &str) -> Result<FlexCase, String> {
    let mut c = FlexCase::default();
    for part in src.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (k, v) = part
            .split_once('=')
            .ok_or_else(|| format!("bad option {part:?}"))?;
        let (k, v) = (k.trim(), v.trim());
        match k {
            "dir" => {
                c.dir = match v {
                    "row" => FlexDirection::Row,
                    "row-reverse" => FlexDirection::RowReverse,
                    "column" => FlexDirection::Column,
                    "column-reverse" => FlexDirection::ColumnReverse,
                    _ => return Err(format!("unknown dir {v:?}")),
                }
            }
            "justify" => {
                c.justify = match v {
                    "flex-start" => JustifyContent::FlexStart,
                    "center" => JustifyContent::Center,
                    "flex-end" => JustifyContent::FlexEnd,
                    "space-between" => JustifyContent::SpaceBetween,
                    "space-around" => JustifyContent::SpaceAround,
                    _ => return Err(format!("unknown justify {v:?}")),
                }
            }
            "wrap" => {
                c.wrap = match v {
                    "nowrap" => FlexWrap::NoWrap,
                    "wrap" => FlexWrap::Wrap,
                    _ => return Err(format!("unknown wrap {v:?}")),
                }
            }
            "align" => {
                c.align = match v {
                    "stretch" => AlignItems::Stretch,
                    "center" => AlignItems::Center,
                    "flex-start" => AlignItems::FlexStart,
                    "flex-end" => AlignItems::FlexEnd,
                    _ => return Err(format!("unknown align {v:?}")),
                }
            }
            "gap" => {
                let (a, b) = v.split_once(',').ok_or_else(|| format!("bad gap {v:?}"))?;
                c.gap_main = a.trim().parse::<f32>().map_err(|e| e.to_string())?;
                c.gap_cross = b.trim().parse::<f32>().map_err(|e| e.to_string())?;
            }
            _ => return Err(format!("unknown option {k:?}")),
        }
    }
    Ok(c)
}

fn parse_rect(s: &str) -> Option<[f32; 4]> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0.0; 4];
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse::<f32>().ok()?;
    }
    Some(out)
}

fn check_geometry(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        out.checks += 1;
        out.failures.push(format!(
            "row {:?} at table line {}: geometry input needs container|items|options, got {:?}",
            row.label, row.line, row.input
        ));
        return;
    }
    let container = match parse_size_pair(spec[0]) {
        Some(v) => v,
        None => {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: bad container size {:?}",
                row.label, row.line, spec[0]
            ));
            return;
        }
    };
    let mut items = Vec::new();
    for pair in spec[1].split(',') {
        match parse_size_pair(pair) {
            Some(v) => items.push(v),
            None => {
                out.checks += 1;
                out.failures.push(format!(
                    "row {:?} at table line {}: bad item size {:?}",
                    row.label, row.line, pair
                ));
                return;
            }
        }
    }
    let opts = match parse_flex_options(spec[2]) {
        Ok(v) => v,
        Err(e) => {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: {e}",
                row.label, row.line
            ));
            return;
        }
    };
    let expected: Vec<[f32; 4]> = row.expected.split(';').filter_map(parse_rect).collect();
    if expected.len() != items.len() {
        out.checks += 1;
        out.failures.push(format!(
            "row {:?} at table line {}: {} item(s) but {} expected rect(s)",
            row.label,
            row.line,
            items.len(),
            expected.len()
        ));
        return;
    }

    let mut doc = Document::new();
    let r = doc.create_element("r");
    let f = doc.create_element("f");
    doc.append_child(doc.root(), r).unwrap();
    doc.append_child(r, f).unwrap();
    let kids: Vec<_> = (0..items.len())
        .map(|_| {
            let id = doc.create_element("i");
            doc.append_child(f, id).unwrap();
            id
        })
        .collect();
    let mut styles = StyleMap::new();
    let root_style = ComputedStyle {
        display: DisplayMode::Block,
        ..Default::default()
    };
    styles.insert(r, root_style);
    // The DSL's `gap=<main>,<cross>` is translated into CSS longhands:
    // in a row, column-gap is the main gap; in a column, row-gap is.
    let horizontal = matches!(opts.dir, FlexDirection::Row | FlexDirection::RowReverse);
    let (column_gap, row_gap) = if horizontal {
        (opts.gap_main, opts.gap_cross)
    } else {
        (opts.gap_cross, opts.gap_main)
    };
    let flex_style = ComputedStyle {
        display: DisplayMode::Flex,
        width: container.0,
        height: container.1,
        flex_direction: opts.dir,
        justify_content: opts.justify,
        flex_wrap: opts.wrap,
        align_items: opts.align,
        column_gap: SizeValue::Px(column_gap),
        row_gap: SizeValue::Px(row_gap),
        ..Default::default()
    };
    styles.insert(f, flex_style);
    for (&id, &(w, h)) in kids.iter().zip(items.iter()) {
        let s = ComputedStyle {
            display: DisplayMode::Block,
            width: w,
            height: h,
            ..Default::default()
        };
        styles.insert(id, s);
    }
    let result = match layout_document(&doc, f, &styles, &FixedWidthMeasurer::new(), 200.0, 1000.0)
    {
        Some(v) => v,
        None => {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: layout returned None",
                row.label, row.line
            ));
            return;
        }
    };
    for (i, &id) in kids.iter().enumerate() {
        out.checks += 1;
        let box_ = match result.root.find_by_node(id) {
            Some(b) => b,
            None => {
                out.failures.push(format!(
                    "row {:?} at table line {}: no layout box for item {}",
                    row.label,
                    row.line,
                    i + 1
                ));
                continue;
            }
        };
        let rect = box_.border_box;
        let got = [rect.x, rect.y, rect.width, rect.height];
        let want = expected[i];
        for axis in 0..4 {
            if (got[axis] - want[axis]).abs() > 1e-2 {
                out.failures.push(format!(
                    "row {:?} at table line {}: item {} axis {} differs (expected {}, got {})",
                    row.label,
                    row.line,
                    i + 1,
                    axis,
                    want[axis],
                    got[axis]
                ));
                break;
            }
        }
    }
}

/// Verifies a `float-geometry` row by building a real document with floated
/// boxes, running `gudea-layout`, and comparing every item's border box.
fn check_float_geometry(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        out.checks += 1;
        out.failures.push(format!(
            "row {:?} at table line {}: float input needs container|items|float=..., got {:?}",
            row.label, row.line, row.input
        ));
        return;
    }
    let container = match parse_size_pair(spec[0]) {
        Some(v) => v,
        None => {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: bad container size {:?}",
                row.label, row.line, spec[0]
            ));
            return;
        }
    };
    let mut items = Vec::new();
    for pair in spec[1].split(',') {
        match parse_size_pair(pair) {
            Some(v) => items.push(v),
            None => {
                out.checks += 1;
                out.failures.push(format!(
                    "row {:?} at table line {}: bad item size {:?}",
                    row.label, row.line, pair
                ));
                return;
            }
        }
    }
    let mut floats = vec![Float::None; items.len()];
    for (index, option) in spec[2].split(',').enumerate() {
        if index >= items.len() {
            break;
        }
        match option.trim().strip_prefix("float=") {
            Some("left") => floats[index] = Float::Left,
            Some("right") => floats[index] = Float::Right,
            Some("none") => floats[index] = Float::None,
            _ => {
                out.checks += 1;
                out.failures.push(format!(
                    "row {:?} at table line {}: unknown float option {:?}",
                    row.label, row.line, option
                ));
                return;
            }
        }
    }
    let expected: Vec<[f32; 4]> = row.expected.split(';').filter_map(parse_rect).collect();
    if expected.len() != items.len() {
        out.checks += 1;
        out.failures.push(format!(
            "row {:?} at table line {}: {} item(s) but {} expected rect(s)",
            row.label,
            row.line,
            items.len(),
            expected.len()
        ));
        return;
    }

    let mut doc = Document::new();
    let root_box = doc.create_element("r");
    let container_box = doc.create_element("f");
    doc.append_child(doc.root(), root_box).unwrap();
    doc.append_child(root_box, container_box).unwrap();
    let kids: Vec<_> = (0..items.len())
        .map(|_| {
            let id = doc.create_element("i");
            doc.append_child(container_box, id).unwrap();
            id
        })
        .collect();

    let mut styles = StyleMap::new();
    let root_style = ComputedStyle {
        display: DisplayMode::Block,
        ..Default::default()
    };
    styles.insert(root_box, root_style);
    let parent = ComputedStyle {
        display: DisplayMode::Block,
        width: container.0,
        height: container.1,
        ..Default::default()
    };
    styles.insert(container_box, parent);
    for (index, (&id, &(width, height))) in kids.iter().zip(items.iter()).enumerate() {
        // Non-floated siblings are inline-blocks: CSS floats shorten line
        // boxes, so block-level siblings are not expected to wrap beside a
        // float in this engine's documented subset.
        let style = ComputedStyle {
            display: if floats[index] == Float::None {
                DisplayMode::InlineBlock
            } else {
                DisplayMode::Block
            },
            width,
            height,
            float: floats[index],
            ..Default::default()
        };
        styles.insert(id, style);
    }
    let result = match layout_document(
        &doc,
        container_box,
        &styles,
        &FixedWidthMeasurer::new(),
        200.0,
        1000.0,
    ) {
        Some(result) => result,
        None => {
            out.checks += 1;
            out.failures.push(format!(
                "row {:?} at table line {}: layout returned None",
                row.label, row.line
            ));
            return;
        }
    };
    for (index, &id) in kids.iter().enumerate() {
        out.checks += 1;
        let box_ = match result.root.find_by_node(id) {
            Some(box_) => box_,
            None => {
                out.failures.push(format!(
                    "row {:?} at table line {}: no layout box for item {}",
                    row.label,
                    row.line,
                    index + 1
                ));
                continue;
            }
        };
        let rect = box_.border_box;
        let got = [rect.x, rect.y, rect.width, rect.height];
        let want = expected[index];
        for axis in 0..4 {
            if (got[axis] - want[axis]).abs() > 1e-2 {
                out.failures.push(format!(
                    "row {:?} at table line {}: item {} axis {} differs (expected {}, got {}; full rect {:?})",
                    row.label,
                    row.line,
                    index + 1,
                    axis,
                    want[axis],
                    got[axis],
                    got
                ));
                break;
            }
        }
    }
}

fn decision_digest(rules: &str, url: &str, ty: &str, page: &str) -> Result<String, String> {
    let rule_text = rules.split(" + ").collect::<Vec<_>>().join("\n");
    let (set, errors) = RuleSet::from_text(&rule_text);
    if !errors.is_empty() {
        return Err(format!("rule errors: {errors:?}"));
    }
    let rt =
        ResourceType::from_keyword(ty).ok_or_else(|| format!("unknown resource type {ty:?}"))?;
    let req = Request::from_url(url, rt, page);
    let d = set.check(&req);
    let matched = d
        .matched_rule
        .map(|id| id.to_string())
        .unwrap_or_else(|| "none".into());
    Ok(format!("{:?}/{:?}/{matched}", d.action, d.reason))
}

fn check_media(row: &Row, out: &mut ScenarioOutcome) {
    out.checks += 1;
    let mut query = "";
    let mut width = 800.0f32;
    let mut height = 600.0f32;
    let mut dpr = 1.0f32;
    for part in row.input.split(';') {
        let (k, v) = match part.trim().split_once('=') {
            Some(kv) => kv,
            None => {
                out.failures.push(format!(
                    "row {:?} at table line {}: bad media field {part:?}",
                    row.label, row.line
                ));
                return;
            }
        };
        match k.trim() {
            "query" => query = v.trim(),
            "width" => match v.trim().parse() {
                Ok(n) => width = n,
                Err(e) => {
                    out.failures.push(format!(
                        "row {:?} at table line {}: bad width ({e})",
                        row.label, row.line
                    ));
                    return;
                }
            },
            "height" => match v.trim().parse() {
                Ok(n) => height = n,
                Err(e) => {
                    out.failures.push(format!(
                        "row {:?} at table line {}: bad height ({e})",
                        row.label, row.line
                    ));
                    return;
                }
            },
            "dpr" => match v.trim().parse() {
                Ok(n) => dpr = n,
                Err(e) => {
                    out.failures.push(format!(
                        "row {:?} at table line {}: bad dpr ({e})",
                        row.label, row.line
                    ));
                    return;
                }
            },
            other => {
                out.failures.push(format!(
                    "row {:?} at table line {}: unknown media field {other:?}",
                    row.label, row.line
                ));
                return;
            }
        }
    }
    let list = match parse_media_query_list_from_str(query) {
        Ok(v) => v,
        Err(e) => {
            out.failures.push(format!(
                "row {:?} at table line {}: media query parse error: {e}",
                row.label, row.line
            ));
            return;
        }
    };
    let got = matches_media_query_list(
        &list,
        Viewport {
            width,
            height,
            device_pixel_ratio: dpr,
            ..Viewport::default()
        },
    )
    .to_string();
    if got != row.expected {
        out.failures.push(format!(
            "row {:?} at table line {}: media evaluation differs\n    query:    {query:?}\n    viewport: {width}x{height}@{dpr}\n    expected: {:?}\n    actual:   {got:?}",
            row.label, row.line, row.expected
        ));
    }
}

fn format_size(size: SizeValue) -> String {
    match size {
        SizeValue::Auto => "auto".to_string(),
        SizeValue::Px(v) => {
            if v.fract() == 0.0 {
                format!("{}px", v as i64)
            } else {
                format!("{v}px")
            }
        }
        SizeValue::Percent(v) => {
            if v.fract() == 0.0 {
                format!("{}%", v as i64)
            } else {
                format!("{v}%")
            }
        }
    }
}

/// Verifies `var()` fallback resolution through the public style engine: a
/// real DOM, a real stylesheet and `StyleEngine::compute`.
fn check_computed_style(row: &Row, out: &mut ScenarioOutcome) {
    out.checks += 1;
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        out.failures.push(format!(
            "row {:?} at table line {}: computed-style input needs css=...|prop=..., got {:?}",
            row.label, row.line, row.input
        ));
        return;
    }
    let css = match spec[0].strip_prefix("css=") {
        Some(v) => v.trim(),
        None => {
            out.failures.push(format!(
                "row {:?} at table line {}: missing css= field",
                row.label, row.line
            ));
            return;
        }
    };
    let prop = match spec[1].strip_prefix("prop=") {
        Some(v) => v.trim(),
        None => {
            out.failures.push(format!(
                "row {:?} at table line {}: missing prop= field",
                row.label, row.line
            ));
            return;
        }
    };
    let parsed = parse_stylesheet(css);
    if !parsed.errors.is_empty() {
        out.failures.push(format!(
            "row {:?} at table line {}: stylesheet errors: {:?}",
            row.label, row.line, parsed.errors
        ));
        return;
    }
    let mut doc = Document::new();
    let root = doc.root();
    let html = doc.create_element("html");
    doc.append_child(root, html).unwrap();
    let body = doc.create_element("body");
    doc.append_child(html, body).unwrap();
    let div = doc.create_element("div");
    doc.set_attribute(div, "id", "x").unwrap();
    doc.append_child(body, div).unwrap();
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let style = engine.compute(&doc, div);
    let got = match prop {
        "width" => format_size(style.width),
        "height" => format_size(style.height),
        other => {
            out.failures.push(format!(
                "row {:?} at table line {}: unsupported property {other:?}",
                row.label, row.line
            ));
            return;
        }
    };
    if got != row.expected {
        out.failures.push(format!(
            "row {:?} at table line {}: computed value differs\n    css:      {css:?}\n    expected: {:?}\n    actual:   {got:?}",
            row.label, row.line, row.expected
        ));
    }
}

fn check_decision(row: &Row, out: &mut ScenarioOutcome) {
    // `;` separates fields because adblock rules legitimately contain `|`
    // (domain anchors) and `~` (negated options).
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    out.checks += 2;
    if spec.len() != 4 {
        out.failures.push(format!(
            "row {:?} at table line {}: decision input needs rules;url;type;page, got {:?}",
            row.label, row.line, row.input
        ));
        return;
    }
    match decision_digest(spec[0], spec[1], spec[2], spec[3]) {
        Ok(got) => {
            if got != row.expected {
                out.failures.push(format!(
                    "row {:?} at table line {}: decision differs\n    input:    {:?}\n    expected: {:?}\n    actual:   {:?}",
                    row.label, row.line, row.input, row.expected, got
                ));
            }
        }
        Err(e) => out.failures.push(format!(
            "row {:?} at table line {}: {e}",
            row.label, row.line
        )),
    }
}

// ---------------------------------------------------------------------------
// c61+: HTTPS-first, cache, WebAPI, origin/storage and fetch decision tables.
// Each row calls a real public engine API. No value is mocked or assumed.
// ---------------------------------------------------------------------------

fn row_fail(row: &Row, out: &mut ScenarioOutcome, detail: impl std::fmt::Display) {
    out.checks += 1;
    out.failures.push(format!(
        "row {:?} at table line {}: {detail}",
        row.label, row.line
    ));
}

fn assert_row(row: &Row, out: &mut ScenarioOutcome, got: String) {
    out.checks += 1;
    if got != row.expected {
        out.failures.push(format!(
            "row {:?} at table line {}: result differs\n    input:    {:?}\n    expected: {:?}\n    actual:   {:?}",
            row.label, row.line, row.input, row.expected, got
        ));
    }
}

fn parse_mode(s: &str) -> Option<HttpsFirstMode> {
    match s.trim().to_ascii_lowercase().as_str() {
        "disabled" => Some(HttpsFirstMode::Disabled),
        "optional" => Some(HttpsFirstMode::Optional),
        "always" => Some(HttpsFirstMode::Always),
        _ => None,
    }
}

fn parse_attempt(s: &str) -> Option<Attempt> {
    match s.trim().to_ascii_lowercase().as_str() {
        "initial" => Some(Attempt::Initial),
        "connect-failed" | "connect_failed" => Some(Attempt::ConnectFailed),
        "non-connect-failure" | "non_connect_failure" => Some(Attempt::NonConnectFailure),
        _ => None,
    }
}

/// `mode;url;attempt` → `Action/Reason` from `https_first::decide`.
fn check_https_decision(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        row_fail(row, out, "https-decision input needs mode;url;attempt");
        return;
    }
    let (Some(mode), Some(attempt)) = (parse_mode(spec[0]), parse_attempt(spec[2])) else {
        row_fail(row, out, format!("bad mode or attempt in {:?}", row.input));
        return;
    };
    let d = https_first::decide(mode, spec[1], attempt);
    assert_row(row, out, format!("{:?}/{:?}", d.action, d.reason));
}

/// `url` → `rewrite_to_https` output, or `none`.
fn check_https_rewrite(row: &Row, out: &mut ScenarioOutcome) {
    let got = https_first::rewrite_to_https(row.input.trim()).unwrap_or_else(|| "none".to_string());
    assert_row(row, out, got);
}

/// `host` → `is_local_host` boolean.
fn check_local_host(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(
        row,
        out,
        https_first::is_local_host(row.input.trim()).to_string(),
    );
}

fn cache_digest(d: &gudea_network::cache::CacheDirectives) -> String {
    let mut parts = Vec::new();
    if let Some(n) = d.max_age {
        parts.push(format!("max-age={n}"));
    }
    if d.no_store {
        parts.push("no-store".to_string());
    }
    if d.no_cache {
        parts.push("no-cache".to_string());
    }
    if d.must_revalidate {
        parts.push("must-revalidate".to_string());
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("/")
    }
}

/// `header value` → the four supported `Cache-Control` directives as data.
fn check_cache_control(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(
        row,
        out,
        cache_digest(&parse_cache_control(row.input.trim())),
    );
}

/// `headers|received_secs|now_secs` → `Lookup`, built from a real `StoredResponse`.
/// `headers` is `Name=Value;Name=Value`; `-` means "no stored entry".
fn cache_entry(row: &Row) -> Result<(Option<StoredResponse>, u64, u64), String> {
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("cache input needs headers|received_secs|now_secs".to_string());
    }
    let received = spec[1]
        .parse::<u64>()
        .map_err(|e| format!("bad received time: {e}"))?;
    let now = spec[2]
        .parse::<u64>()
        .map_err(|e| format!("bad now time: {e}"))?;
    if spec[0].trim() == "-" {
        return Ok((None, received, now));
    }
    let mut response = Response::new(200, b"body".to_vec());
    for pair in spec[0].split(';') {
        let (name, value) = pair
            .trim()
            .split_once('=')
            .ok_or_else(|| format!("bad header pair {pair:?}"))?;
        response.headers.insert(name.trim(), value.trim());
    }
    let received_at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(received);
    Ok((
        Some(StoredResponse::from_response(&response, received_at)),
        received,
        now,
    ))
}

fn check_cache_lookup(row: &Row, out: &mut ScenarioOutcome) {
    let (entry, _, now) = match cache_entry(row) {
        Ok(v) => v,
        Err(e) => {
            row_fail(row, out, e);
            return;
        }
    };
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(now);
    assert_row(row, out, format!("{:?}", lookup(entry.as_ref(), at)));
}

fn check_cache_age(row: &Row, out: &mut ScenarioOutcome) {
    let (entry, _, now) = match cache_entry(row) {
        Ok(v) => v,
        Err(e) => {
            row_fail(row, out, e);
            return;
        }
    };
    let Some(entry) = entry else {
        row_fail(row, out, "cache-age needs a stored entry, got '-'");
        return;
    };
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(now);
    assert_row(row, out, current_age(&entry, at).as_secs().to_string());
}

/// `headers|received_secs|now_secs` → freshness lifetime in seconds (`none` when
/// no explicit freshness information exists).
fn check_cache_lifetime(row: &Row, out: &mut ScenarioOutcome) {
    let (entry, _, _) = match cache_entry(row) {
        Ok(v) => v,
        Err(e) => {
            row_fail(row, out, e);
            return;
        }
    };
    let Some(entry) = entry else {
        row_fail(row, out, "cache-lifetime needs a stored entry, got '-'");
        return;
    };
    assert_row(
        row,
        out,
        freshness_lifetime(&entry)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|| "none".to_string()),
    );
}

/// A real WebAPI runtime evaluates the script; captured console lines are the
/// oracle. Empty console is written as `-`.
fn check_console(row: &Row, out: &mut ScenarioOutcome) {
    let mut runtime = WebRuntime::new();
    out.checks += 1;
    if let Err(e) = runtime.eval(row.input.trim()) {
        out.failures.push(format!(
            "row {:?} at table line {}: script raised {e:?}\n    script: {:?}",
            row.label, row.line, row.input
        ));
        return;
    }
    let lines = runtime.console();
    let got = if lines.is_empty() {
        "-".to_string()
    } else {
        lines.join(" | ")
    };
    assert_row(row, out, got);
}

/// `script|pump1,pump2,...` → `initial,fired,pending,console` where console lines
/// are joined with `+`. Timers only progress through `pump_timers`.
fn check_timer(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        row_fail(row, out, "timer input needs script|pump-times");
        return;
    }
    let mut runtime = WebRuntime::new();
    out.checks += 1;
    if let Err(e) = runtime.eval(spec[0]) {
        out.failures.push(format!(
            "row {:?} at table line {}: script raised {e:?}",
            row.label, row.line
        ));
        return;
    }
    let initial = runtime.pending_timers();
    let mut fired = 0usize;
    if !spec[1].is_empty() {
        for time in spec[1].split(',') {
            let time = match time.trim().parse::<f64>() {
                Ok(t) => t,
                Err(e) => {
                    out.failures.push(format!(
                        "row {:?} at table line {}: bad pump time {e}",
                        row.label, row.line
                    ));
                    return;
                }
            };
            fired += runtime.pump_timers(time);
        }
    }
    let pending = runtime.pending_timers();
    let console = runtime.console().join("+");
    let console = if console.is_empty() {
        "-".to_string()
    } else {
        console
    };
    assert_row(row, out, format!("{initial},{fired},{pending},{console}"));
}

fn parse_origin(url: &str) -> Result<Origin, String> {
    Origin::parse(url).map_err(|e| format!("ERROR:{e:?}"))
}

/// `url` → the engine's canonical origin key (the storage partition key).
fn check_origin_key(row: &Row, out: &mut ScenarioOutcome) {
    let got = match parse_origin(row.input.trim()) {
        Ok(o) => o.origin_key(),
        Err(e) => e,
    };
    assert_row(row, out, got);
}

/// `urlA;urlB` → `same-origin` / `same-site` / `different` (or a typed error).
fn check_origin_relation(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        row_fail(row, out, "origin-relation input needs urlA;urlB");
        return;
    }
    let got = match (parse_origin(spec[0]), parse_origin(spec[1])) {
        (Ok(a), Ok(b)) => {
            if same_origin(&a, &b) {
                "same-origin".to_string()
            } else if same_site(&a, &b) {
                "same-site".to_string()
            } else {
                "different".to_string()
            }
        }
        (Err(e), _) => format!("ERROR:A:{}", e.trim_start_matches("ERROR:")),
        (_, Err(e)) => format!("ERROR:B:{}", e.trim_start_matches("ERROR:")),
    };
    assert_row(row, out, got);
}

/// `url` → the schemeful site key (coarse isolation grouping).
fn check_site_key(row: &Row, out: &mut ScenarioOutcome) {
    let got = match parse_origin(row.input.trim()) {
        Ok(o) => site_key(&o),
        Err(e) => e,
    };
    assert_row(row, out, got);
}

fn parse_operation(s: &str) -> Option<Operation> {
    match s.trim().to_ascii_lowercase().as_str() {
        "read-dom" => Some(Operation::ReadDom),
        "write-dom" => Some(Operation::WriteDom),
        "network-fetch" => Some(Operation::NetworkFetch),
        "storage-read" => Some(Operation::StorageRead),
        "storage-write" => Some(Operation::StorageWrite),
        "clipboard-read" => Some(Operation::ClipboardRead),
        "clipboard-write" => Some(Operation::ClipboardWrite),
        "file-read" => Some(Operation::FileRead),
        "file-write" => Some(Operation::FileWrite),
        "credential-read" => Some(Operation::CredentialRead),
        "credential-write" => Some(Operation::CredentialWrite),
        _ => None,
    }
}

fn check_result_digest(result: CheckResult) -> String {
    match result {
        CheckResult::Allow => "allow".to_string(),
        CheckResult::Deny(DenyReason::UnknownToken(_)) => "deny/unknown-token".to_string(),
        CheckResult::Deny(DenyReason::OperationNotGranted { .. }) => {
            "deny/operation-not-granted".to_string()
        }
        CheckResult::Deny(DenyReason::OriginOutOfScope { .. }) => {
            "deny/origin-out-of-scope".to_string()
        }
    }
}

/// `scope;grant_ops;caller_url;requested_op` → a real capability check result.
/// `scope` is `exact:<url>`, `site:<url>` or `any`; `grant_ops` is a comma list
/// (or `-`). This is the storage-isolation decision layer: a renderer can only
/// touch a storage partition when its origin is in the granted token's scope.
fn check_storage_capability(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    if spec.len() != 4 {
        row_fail(
            row,
            out,
            "storage-capability input needs scope;ops;caller;op",
        );
        return;
    }
    let scope = if let Some(url) = spec[0].strip_prefix("exact:") {
        match parse_origin(url) {
            Ok(o) => OriginScope::Exact(o),
            Err(e) => {
                row_fail(row, out, e);
                return;
            }
        }
    } else if let Some(url) = spec[0].strip_prefix("site:") {
        match parse_origin(url) {
            Ok(o) => OriginScope::for_site(&o),
            Err(e) => {
                row_fail(row, out, e);
                return;
            }
        }
    } else if spec[0] == "any" {
        OriginScope::Any
    } else {
        row_fail(row, out, format!("bad scope {:?}", spec[0]));
        return;
    };
    let mut ops = Vec::new();
    if spec[1] != "-" {
        for op in spec[1].split(',') {
            match parse_operation(op) {
                Some(op) => ops.push(op),
                None => {
                    row_fail(row, out, format!("bad operation {op:?}"));
                    return;
                }
            }
        }
    }
    let caller = match parse_origin(spec[2]) {
        Ok(o) => o,
        Err(e) => {
            row_fail(row, out, e);
            return;
        }
    };
    let Some(requested) = parse_operation(spec[3]) else {
        row_fail(row, out, format!("bad requested operation {:?}", spec[3]));
        return;
    };
    let mut checker = CapabilityChecker::new();
    checker.grant(Capability::new(7, scope, &ops));
    assert_row(
        row,
        out,
        check_result_digest(checker.check(7, &caller, requested)),
    );
}

/// `url` → `scheme|host|port|host_header|target` from `fetch::parse_url`.
fn check_url_parse(row: &Row, out: &mut ScenarioOutcome) {
    let got = match parse_url(row.input.trim()) {
        Ok(u) => format!(
            "{}|{}|{}|{}|{}",
            u.scheme, u.host, u.port, u.host_header, u.target
        ),
        Err(e) => format!("ERROR:{e:?}"),
    };
    assert_row(row, out, got);
}

/// `base;location;redirects;limit` → `next_redirect` resolution or typed error.
fn check_url_redirect(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    if spec.len() != 4 {
        row_fail(
            row,
            out,
            "url-redirect input needs base;location;redirects;limit",
        );
        return;
    }
    let redirects = match spec[2].parse::<usize>() {
        Ok(n) => n,
        Err(e) => {
            row_fail(row, out, format!("bad redirect count: {e}"));
            return;
        }
    };
    let limit = match spec[3].parse::<usize>() {
        Ok(n) => n,
        Err(e) => {
            row_fail(row, out, format!("bad redirect limit: {e}"));
            return;
        }
    };
    let got = match next_redirect(spec[0], spec[1], redirects, limit) {
        Ok(url) => url,
        Err(e) => format!("ERROR:{e:?}"),
    };
    assert_row(row, out, got);
}

/// `status` → `is_redirect` decision.
fn check_redirect_status(row: &Row, out: &mut ScenarioOutcome) {
    let status = match row.input.trim().parse::<u16>() {
        Ok(s) => s,
        Err(e) => {
            row_fail(row, out, format!("bad status: {e}"));
            return;
        }
    };
    assert_row(row, out, is_redirect(status).to_string());
}

/// `url;mode` → `choose_initial_url` (the HTTPS-first URL actually requested).
fn check_fetch_policy(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        row_fail(row, out, "fetch-policy input needs url;mode");
        return;
    }
    let Some(mode) = parse_mode(spec[1]) else {
        row_fail(row, out, format!("bad mode {:?}", spec[1]));
        return;
    };
    let got = match choose_initial_url(spec[0], mode) {
        Ok(url) => url,
        Err(e) => format!(
            "ERROR:{}",
            match e {
                gudea_network::fetch::FetchError::InvalidUrl(_) => "invalid-url",
                gudea_network::fetch::FetchError::UnsupportedScheme(_) => "unsupported-scheme",
                gudea_network::fetch::FetchError::Tls(_) => "tls-policy",
                gudea_network::fetch::FetchError::Io(_) => "io",
                gudea_network::fetch::FetchError::Http(_) => "http",
                gudea_network::fetch::FetchError::RedirectLimit(_) => "redirect-limit",
                gudea_network::fetch::FetchError::Blocked { .. } => "blocked",
            }
        ),
    };
    assert_row(row, out, got);
}

/// The registrable-domain heuristic that backs same-site isolation.
fn check_registrable_domain(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, registrable_domain(row.input.trim()));
}

// ---------------------------------------------------------------------------
// c79-c86: newer wave. Each helper below calls a real public engine API;
// nothing is mocked. Sections whose feature has not landed are marked
// `Verification: pending ...` in the corpus and never reach these helpers.
// ---------------------------------------------------------------------------

fn module_name(name: &ModuleName) -> String {
    match name {
        ModuleName::Ident(i) => i.name.clone(),
        ModuleName::Str { cooked, .. } => cooked.clone(),
    }
}

fn ident_name(i: &Ident) -> String {
    i.name.clone()
}

/// Structural digest of a parsed ES module: goal, import sources/specifier
/// kinds and export clause kinds. Uses the real `gudea_javascript::parse_module`.
pub fn module_parse_digest(src: &str) -> String {
    match parse_module(src) {
        Ok(program) => {
            let goal = match program.kind {
                ProgramKind::Module => "M",
                ProgramKind::Script => "S",
            };
            let mut items = Vec::new();
            for stmt in &program.body {
                match stmt {
                    Stmt::Import(d) => {
                        let mut kinds = Vec::new();
                        for spec in &d.specifiers {
                            match spec {
                                ImportSpecifier::Default { local, .. } => {
                                    kinds.push(format!("d:{}", ident_name(local)))
                                }
                                ImportSpecifier::Namespace { local, .. } => {
                                    kinds.push(format!("ns:{}", ident_name(local)))
                                }
                                ImportSpecifier::Named {
                                    imported, local, ..
                                } => kinds.push(format!(
                                    "n:{}>{}",
                                    module_name(imported),
                                    ident_name(local)
                                )),
                            }
                        }
                        let kinds = if kinds.is_empty() {
                            "-".to_string()
                        } else {
                            kinds.join("+")
                        };
                        items.push(format!("import({}:{})", d.source, kinds));
                    }
                    Stmt::Export(decl) => match decl {
                        ExportDecl::Named {
                            specifiers, source, ..
                        } => {
                            let names: Vec<String> = specifiers
                                .iter()
                                .map(|s| module_name(&s.exported))
                                .collect();
                            let names = if names.is_empty() {
                                "-".to_string()
                            } else {
                                names.join(",")
                            };
                            match source {
                                Some(src) => items.push(format!("reexport({}):{}", src, names)),
                                None => items.push(format!("export-named:{}", names)),
                            }
                        }
                        ExportDecl::All { source, .. } => {
                            items.push(format!("export-all:{}", source))
                        }
                        ExportDecl::Default { .. } => items.push("export-default".to_string()),
                        ExportDecl::Decl { .. } => items.push("export-decl".to_string()),
                    },
                    _ => items.push("stmt".to_string()),
                }
            }
            format!("{}({})", goal, items.join(","))
        }
        Err(e) => format!("ERROR:{:?}", e.kind),
    }
}

fn check_module_parse(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, module_parse_digest(row.input.trim()));
}

fn display_label(mode: DisplayMode) -> &'static str {
    match mode {
        DisplayMode::Block => "block",
        DisplayMode::Inline => "inline",
        DisplayMode::InlineBlock => "inline-block",
        DisplayMode::Flex => "flex",
        DisplayMode::InlineFlex => "inline-flex",
        DisplayMode::Grid => "grid",
        DisplayMode::InlineGrid => "inline-grid",
        DisplayMode::ListItem => "list-item",
        DisplayMode::Table => "table",
        DisplayMode::InlineTable => "inline-table",
        DisplayMode::TableRow => "table-row",
        DisplayMode::TableCell => "table-cell",
        DisplayMode::TableHeaderGroup => "table-header-group",
        DisplayMode::TableRowGroup => "table-row-group",
        DisplayMode::TableFooterGroup => "table-footer-group",
        DisplayMode::None => "none",
    }
}

/// Computes a real style for one element from a tag name plus author CSS.
/// Returns an error string for malformed input (never a guessed style).
fn computed_for(tag: &str, css: &str) -> Result<ComputedStyle, String> {
    let mut doc = Document::new();
    let html = doc.create_element("html");
    doc.append_child(doc.root(), html).unwrap();
    let body = doc.create_element("body");
    doc.append_child(html, body).unwrap();
    let el = doc.create_element(tag);
    doc.append_child(body, el).unwrap();
    let mut engine = StyleEngine::new();
    if !css.trim().is_empty() {
        let parsed = parse_stylesheet(css);
        if !parsed.errors.is_empty() {
            return Err(format!("stylesheet errors: {:?}", parsed.errors));
        }
        engine.add_stylesheet(parsed.stylesheet);
    }
    Ok(engine.compute(&doc, el))
}

/// `tag=<tag>;css=<css>` → computed `display`, via the real style engine.
pub fn computed_display_digest(input: &str) -> Result<String, String> {
    let mut tag: Option<&str> = None;
    let mut css = "";
    for field in input.split(';') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("tag=") {
            tag = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("css=") {
            css = v.trim();
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let tag = tag.ok_or_else(|| "missing tag= field".to_string())?;
    Ok(display_label(computed_for(tag, css)?.display).to_string())
}

fn check_computed_display(row: &Row, out: &mut ScenarioOutcome) {
    match computed_display_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

const FORM_TAGS: &[&str] = &[
    "form", "input", "select", "textarea", "button", "option", "optgroup", "label", "fieldset",
    "datalist", "output", "meter", "progress",
];

/// Parses real HTML and digests form controls with their attributes in
/// document order. This is the verifiable DOM half of form handling; the
/// form-data *set* algorithm is a separate (pending) feature.
pub fn form_controls_digest(html: &str) -> String {
    fn walk(doc: &Document, id: gudea_dom::NodeId, out: &mut Vec<String>) {
        if let Some(NodeData::Element {
            tag_name,
            attributes,
            ..
        }) = doc.data(id)
        {
            if FORM_TAGS.contains(&tag_name.as_str()) {
                let mut attrs: Vec<String> = attributes
                    .iter()
                    .map(|a| format!("{}={}", a.name, a.value))
                    .collect();
                attrs.sort();
                out.push(format!("{}[{}]", tag_name, attrs.join(",")));
            }
        }
        for &child in doc.children(id) {
            walk(doc, child, out);
        }
    }
    let doc = parse_html(html).document;
    let mut out = Vec::new();
    walk(&doc, doc.root(), &mut out);
    if out.is_empty() {
        "-".to_string()
    } else {
        out.join(";")
    }
}

fn check_form_controls(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, form_controls_digest(row.input.trim()));
}

fn check_ws_resource_type(row: &Row, out: &mut ScenarioOutcome) {
    let got = match ResourceType::from_keyword(row.input.trim()) {
        Some(rt) => format!("{:?}/{}", rt, rt.keyword()),
        None => "none".to_string(),
    };
    assert_row(row, out, got);
}

/// `policy;url;document` → a real CSP `connect-src` decision for a WS(S) URL.
pub fn ws_csp_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("ws-csp input needs policy;url;document".to_string());
    }
    let origin = parse_origin(spec[2])?;
    let policy = parse_csp(spec[0]);
    let hashes: Vec<String> = Vec::new();
    let decision = policy.check(&CheckContext {
        resource_type: CspResourceType::Connect,
        source: ResourceSource::Url(spec[1]),
        nonce: None,
        hashes: &hashes,
        document_origin: &origin,
    });
    Ok(match decision {
        Decision::Allow { .. } => "allow".to_string(),
        Decision::Block(v) => format!(
            "block/{}",
            match v.reason {
                ViolationReason::NoMatchingSource => "no-match",
                ViolationReason::InvalidUrl => "invalid-url",
            }
        ),
    })
}

fn check_ws_csp(row: &Row, out: &mut ScenarioOutcome) {
    match ws_csp_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn io_error_label(err: &std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::InvalidInput => "err/invalid-input".to_string(),
        other => format!("err/{other:?}"),
    }
}

/// `total;op,op,...` → results of a real download state-machine run.
/// Ops: `progress(n)`, `total(n)`, `complete`, `cancel`, `fail`, `state`, `count`.
pub fn download_transition_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("download input needs total;ops".to_string());
    }
    let total = spec[0]
        .parse::<u64>()
        .map_err(|e| format!("bad total: {e}"))?;
    let mut dl = Downloads::private().map_err(|e| format!("private store: {e}"))?;
    let id = dl
        .start("https://example.test/file", "downloads/file", total, 1000)
        .map_err(|e| format!("start: {e}"))?;
    let mut results = Vec::new();
    for (index, op) in spec[1].split(',').enumerate() {
        let op = op.trim();
        let now = 1001 + index as u64;
        let result = if let Some(n) = op
            .strip_prefix("progress(")
            .and_then(|s| s.strip_suffix(')'))
        {
            match n.trim().parse::<u64>() {
                Ok(n) => match dl.progress(id, n, now) {
                    Ok(()) => "progress=ok".to_string(),
                    Err(e) => format!("progress={}", io_error_label(&e)),
                },
                Err(e) => return Err(format!("bad progress value: {e}")),
            }
        } else if let Some(n) = op.strip_prefix("total(").and_then(|s| s.strip_suffix(')')) {
            match n.trim().parse::<u64>() {
                Ok(n) => match dl.set_total(id, n, now) {
                    Ok(()) => "total=ok".to_string(),
                    Err(e) => format!("total={}", io_error_label(&e)),
                },
                Err(e) => return Err(format!("bad total value: {e}")),
            }
        } else {
            match op {
                "complete" => match dl.complete(id, now) {
                    Ok(()) => "complete=ok".to_string(),
                    Err(e) => format!("complete={}", io_error_label(&e)),
                },
                "cancel" => match dl.cancel(id, now) {
                    Ok(()) => "cancel=ok".to_string(),
                    Err(e) => format!("cancel={}", io_error_label(&e)),
                },
                "fail" => match dl.fail(id, now) {
                    Ok(()) => "fail=ok".to_string(),
                    Err(e) => format!("fail={}", io_error_label(&e)),
                },
                "state" => match dl.get(id) {
                    Some(r) => {
                        format!("state={:?}/{}/{}", r.state, r.received_bytes, r.total_bytes)
                    }
                    None => "state=missing".to_string(),
                },
                "count" => format!("count={}", dl.count()),
                _ => return Err(format!("unknown op {op:?}")),
            }
        };
        results.push(result);
    }
    Ok(results.join(";"))
}

fn check_download_transition(row: &Row, out: &mut ScenarioOutcome) {
    match download_transition_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn parse_storage_area(s: &str) -> Result<StorageArea, String> {
    for area in [StorageArea::Local, StorageArea::Session] {
        if s.trim() == area.as_str() {
            return Ok(area);
        }
    }
    Err(format!("unknown storage area {s:?}"))
}

/// `urlA;areaA;urlB;areaB;key;value` → whether a write in compartment A is
/// visible from compartment B, checked with a real in-memory `WebStorage`.
pub fn storage_compartment_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 6 {
        return Err("compartment input needs urlA;areaA;urlB;areaB;key;value".to_string());
    }
    let a = parse_origin(spec[0])?;
    let b = parse_origin(spec[2])?;
    let area_a = parse_storage_area(spec[1])?;
    let area_b = parse_storage_area(spec[3])?;
    let mut store = WebStorage::in_memory(1024 * 1024).map_err(|e| format!("store: {e}"))?;
    store
        .set(&a, area_a, spec[4], spec[5])
        .map_err(|e| format!("set: {e}"))?;
    let in_a = store.get(&a, area_a, spec[4]).unwrap_or("-").to_string();
    let in_b = store.get(&b, area_b, spec[4]).unwrap_or("-").to_string();
    Ok(format!(
        "A={};B={};origins={}",
        in_a,
        in_b,
        store.origins().len()
    ))
}

fn check_storage_compartment(row: &Row, out: &mut ScenarioOutcome) {
    match storage_compartment_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn format_float(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// `text;ratio;font_size` → `FixedWidthMeasurer::measure` result (CSS px).
pub fn text_measure_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("text-measure input needs text;ratio;font_size".to_string());
    }
    let measurer = if spec[1] == "default" {
        FixedWidthMeasurer::new()
    } else {
        let ratio = spec[1]
            .parse::<f32>()
            .map_err(|e| format!("bad ratio: {e}"))?;
        FixedWidthMeasurer::with_ratio(ratio)
    };
    let size = spec[2]
        .parse::<f32>()
        .map_err(|e| format!("bad font size: {e}"))?;
    Ok(format_float(measurer.measure(spec[0], size)))
}

fn check_text_measure(row: &Row, out: &mut ScenarioOutcome) {
    match text_measure_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `generic-family`: the real first-party generic-family preference list.
fn check_generic_family(row: &Row, out: &mut ScenarioOutcome) {
    let preferences = generic_preferences(row.input.trim());
    let got = if preferences.is_empty() {
        "none".to_string()
    } else {
        preferences.join(", ")
    };
    assert_row(row, out, got);
}

/// `empty-book-fallback`: with no fonts registered, selection must fail so the
/// renderer falls back to its bitmap font. Deterministic on every machine.
fn check_empty_book_fallback(row: &Row, out: &mut ScenarioOutcome) {
    let book = FontBook::new();
    let selected = book.select(row.input.trim(), 16.0, 400, false);
    assert_row(
        row,
        out,
        if selected.is_some() {
            "selected".to_string()
        } else {
            "fallback".to_string()
        },
    );
}

/// `tag=<tag>;css=<css>;prop=<font-size|font-weight|line-height>` → the real
/// computed text/font value, including inheritance and the bolder/lighter
/// weight table implemented by the style engine.
pub fn computed_font_digest(input: &str) -> Result<String, String> {
    let mut tag: Option<&str> = None;
    let mut css = "";
    let mut prop: Option<&str> = None;
    for field in input.split(';') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("tag=") {
            tag = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("css=") {
            css = v.trim();
        } else if let Some(v) = field.strip_prefix("prop=") {
            prop = Some(v.trim());
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let tag = tag.ok_or_else(|| "missing tag= field".to_string())?;
    let prop = prop.ok_or_else(|| "missing prop= field".to_string())?;
    let style = computed_for(tag, css)?;
    Ok(match prop {
        "font-size" => format_float(style.font_size),
        "font-weight" => style.font_weight.to_string(),
        "line-height" => format_float(style.line_height),
        other => return Err(format!("unsupported prop {other:?}")),
    })
}

fn check_computed_font(row: &Row, out: &mut ScenarioOutcome) {
    match computed_font_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// Verifies a `table-geometry` row by building a real table DOM with CSS table
/// display values, running `gudea_layout::layout_document` and comparing each
/// cell's border box with the expected rectangles.
fn check_table_geometry(row: &Row, out: &mut ScenarioOutcome) {
    let spec: Vec<&str> = row.input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        row_fail(row, out, "table input needs container|cellwidths");
        return;
    }
    let container = match parse_size_pair(spec[0]) {
        Some(v) => v,
        None => {
            row_fail(row, out, format!("bad table size {:?}", spec[0]));
            return;
        }
    };
    let mut widths = Vec::new();
    for pair in spec[1].split(',') {
        match parse_size(pair) {
            Some(v) => widths.push(v),
            None => {
                row_fail(row, out, format!("bad cell width {pair:?}"));
                return;
            }
        }
    }
    let expected: Vec<[f32; 4]> = row.expected.split(';').filter_map(parse_rect).collect();
    if expected.len() != widths.len() {
        row_fail(
            row,
            out,
            format!(
                "{} cell(s) but {} expected rect(s)",
                widths.len(),
                expected.len()
            ),
        );
        return;
    }

    let mut doc = Document::new();
    let root = doc.create_element("r");
    doc.append_child(doc.root(), root).unwrap();
    let table = doc.create_element("table");
    doc.append_child(root, table).unwrap();
    let tbody = doc.create_element("tbody");
    doc.append_child(table, tbody).unwrap();
    let tr = doc.create_element("tr");
    doc.append_child(tbody, tr).unwrap();
    let cells: Vec<_> = (0..widths.len())
        .map(|_| {
            let id = doc.create_element("td");
            doc.append_child(tr, id).unwrap();
            id
        })
        .collect();

    let mut styles = StyleMap::new();
    let root_style = ComputedStyle {
        display: DisplayMode::Block,
        ..Default::default()
    };
    styles.insert(root, root_style);
    let table_style = ComputedStyle {
        display: DisplayMode::Table,
        width: container.0,
        height: container.1,
        ..Default::default()
    };
    styles.insert(table, table_style);
    let group_style = ComputedStyle {
        display: DisplayMode::TableRowGroup,
        ..Default::default()
    };
    styles.insert(tbody, group_style);
    let row_style = ComputedStyle {
        display: DisplayMode::TableRow,
        ..Default::default()
    };
    styles.insert(tr, row_style);
    for (&id, &w) in cells.iter().zip(widths.iter()) {
        let s = ComputedStyle {
            display: DisplayMode::TableCell,
            width: w,
            height: SizeValue::Px(20.0),
            ..Default::default()
        };
        styles.insert(id, s);
    }
    let result = match layout_document(
        &doc,
        table,
        &styles,
        &FixedWidthMeasurer::new(),
        200.0,
        1000.0,
    ) {
        Some(v) => v,
        None => {
            row_fail(row, out, "table layout returned None");
            return;
        }
    };
    for (i, &id) in cells.iter().enumerate() {
        out.checks += 1;
        let box_ = match result.root.find_by_node(id) {
            Some(b) => b,
            None => {
                out.failures.push(format!(
                    "row {:?} at table line {}: no layout box for cell {}",
                    row.label,
                    row.line,
                    i + 1
                ));
                continue;
            }
        };
        let rect = box_.border_box;
        let got = [rect.x, rect.y, rect.width, rect.height];
        for axis in 0..4 {
            if (got[axis] - expected[i][axis]).abs() > 1e-2 {
                out.failures.push(format!(
                    "row {:?} at table line {}: cell {} axis {} differs (expected {}, got {}; full rect {:?})",
                    row.label,
                    row.line,
                    i + 1,
                    axis,
                    expected[i][axis],
                    got[axis],
                    got
                ));
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// c79-c86 continued: real linker, FormData, WebSocket codec and site-isolation
// decisions. All inputs are supplied by the scenario; there are no mocked
// engine results.
// ---------------------------------------------------------------------------

/// `root|<spec=source~...>|<name,name,...>` → a real ModuleGraph link+evaluate
/// digest. The `~`/`=`/`|` DSL keeps JS source (which may contain `;`/`:`)
/// intact inside a single table cell.
pub fn module_link_digest(input: &str) -> Result<String, String> {
    let parts: Vec<&str> = input.split('|').collect();
    if parts.len() != 3 {
        return Err("module-link input needs root|modules|exports".to_string());
    }
    let root = parts[0].trim();
    let mut sources: HashMap<String, String> = HashMap::new();
    for def in parts[1].split('~') {
        let (spec, src) = def
            .split_once('=')
            .ok_or_else(|| format!("bad module definition {def:?}"))?;
        sources.insert(spec.trim().to_string(), src.trim().to_string());
    }
    let root_source = sources
        .get(root)
        .cloned()
        .ok_or_else(|| format!("root module {root:?} has no source"))?;
    let resolver = |spec: &str| sources.get(spec).cloned();
    let mut graph = ModuleGraph::new(&resolver);
    graph
        .add(root, root_source)
        .map_err(|e| format!("add: {:?}", e.kind))?;
    if let Err(e) = graph.link() {
        return Ok(format!("ERROR:link:{:?}", e.kind));
    }
    let mut out = vec![
        format!("count={}", graph.module_count()),
        format!("order={}", graph.post_order().join(",")),
        format!(
            "cycles={}",
            if graph.has_cycle() {
                graph
                    .cycles()
                    .iter()
                    .map(|c| c.join(">"))
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                "none".to_string()
            }
        ),
    ];
    match graph.evaluate() {
        Ok(ns) => {
            // Dynamic `import()` promises settle through the host-pumped
            // microtask queue; drain once so `.then` reactions queued during
            // evaluation are observable through the export readers.
            let _ = drain_microtasks();
            out.push("eval=ok".to_string());
            out.push(format!("ns={}", ns.names().join(",")));
            for name in parts[2].split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let value = match ns.get(name) {
                    Ok(v) => v.to_debug_string(),
                    Err(e) => format!("ERROR:{:?}", e.kind),
                };
                out.push(format!("{name}={value}"));
            }
        }
        Err(e) => out.push(format!("eval=ERROR:{:?}", e.kind)),
    }
    Ok(out.join("|"))
}

fn check_module_link(row: &Row, out: &mut ScenarioOutcome) {
    match module_link_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn first_form(doc: &Document) -> Option<gudea_dom::NodeId> {
    fn walk(doc: &Document, id: gudea_dom::NodeId) -> Option<gudea_dom::NodeId> {
        if let Some(NodeData::Element { tag_name, .. }) = doc.data(id) {
            if tag_name == "form" {
                return Some(id);
            }
        }
        for &child in doc.children(id) {
            if let Some(found) = walk(doc, child) {
                return Some(found);
            }
        }
        None
    }
    walk(doc, doc.root())
}

/// Parses real HTML, finds the first `<form>` and builds its real `FormData`.
pub fn form_data_digest(html: &str) -> String {
    let doc = parse_html(html).document;
    let Some(form) = first_form(&doc) else {
        return "no-form".to_string();
    };
    let data = FormData::from_form(&doc, form);
    let entries: Vec<String> = data
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    if entries.is_empty() {
        "empty".to_string()
    } else {
        entries.join("&")
    }
}

fn check_form_data(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, form_data_digest(row.input.trim()));
}

fn check_ws_url(row: &Row, out: &mut ScenarioOutcome) {
    let got = match parse_websocket_url(row.input.trim()) {
        Ok(u) => format!("{}/{}/{}/{}", u.secure, u.host, u.host_header, u.target),
        Err(e) => format!("ERROR:{e:?}"),
    };
    assert_row(row, out, got);
}

fn parse_opcode(s: &str) -> Option<OpCode> {
    match s.trim().to_ascii_lowercase().as_str() {
        "continuation" => Some(OpCode::Continuation),
        "text" => Some(OpCode::Text),
        "binary" => Some(OpCode::Binary),
        "close" => Some(OpCode::Close),
        "ping" => Some(OpCode::Ping),
        "pong" => Some(OpCode::Pong),
        _ => None,
    }
}

/// `opcode;fin;payload;mask(8 hex)` → a real client-frame encode followed by a
/// strict server-side decode, reporting wire bytes and the decoded frame.
pub fn ws_frame_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 4 {
        return Err("ws-frame input needs opcode;fin;payload;mask".to_string());
    }
    let opcode = parse_opcode(spec[0]).ok_or_else(|| format!("bad opcode {:?}", spec[0]))?;
    let fin = match spec[1] {
        "true" => true,
        "false" => false,
        other => return Err(format!("bad fin {other:?}")),
    };
    let mask_hex = spec[3];
    if mask_hex.len() != 8 {
        return Err("mask must be 8 hex digits".to_string());
    }
    let mut key = [0u8; 4];
    for (i, chunk) in mask_hex.as_bytes().chunks(2).enumerate() {
        let byte = u8::from_str_radix(std::str::from_utf8(chunk).unwrap_or(""), 16)
            .map_err(|e| format!("bad mask: {e}"))?;
        key[i] = byte;
    }
    let frame = Frame::new(fin, opcode, spec[2].as_bytes().to_vec());
    let wire =
        encode_client_frame(&frame, &mut FixedMask(key)).map_err(|e| format!("encode: {e:?}"))?;
    let hex: String = wire.iter().map(|b| format!("{b:02x}")).collect();
    let (decoded, consumed) = decode_frame_with_policy(&wire, 1024, MaskPolicy::ClientToServer)
        .map_err(|e| format!("decode: {e:?}"))?;
    Ok(format!(
        "wire={hex};frame={}/{}/{};consumed={}",
        decoded.fin,
        decoded.opcode.name(),
        String::from_utf8_lossy(&decoded.payload),
        consumed
    ))
}

fn check_ws_frame(row: &Row, out: &mut ScenarioOutcome) {
    match ws_frame_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn check_ws_close_code(row: &Row, out: &mut ScenarioOutcome) {
    let code = match row.input.trim().parse::<u16>() {
        Ok(c) => c,
        Err(e) => {
            row_fail(row, out, format!("bad close code: {e}"));
            return;
        }
    };
    assert_row(row, out, is_valid_close_code(code).to_string());
}

fn parse_site(input: &str) -> Result<SiteInstance, String> {
    if let Some(id) = input.trim().strip_prefix("opaque:") {
        let id = id
            .parse::<u64>()
            .map_err(|e| format!("bad opaque id: {e}"))?;
        return Ok(SiteInstance::opaque(id, OpaqueReason::SandboxedDocument));
    }
    let origin = parse_origin(input)?;
    Ok(SiteInstance::for_origin(origin))
}

/// `policy;siteA;siteB` → a real site-isolation decision. `policy` is one of
/// `strict`, `permissive`, `cross-off`, `origin-off`, `sensitive-off`,
/// `opaque-off`; a site is a URL or `opaque:<id>`.
pub fn isolate_decision_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("isolate input needs policy;siteA;siteB".to_string());
    }
    let policy = match spec[0] {
        "strict" => SiteIsolationPolicy::strict(),
        "permissive" => SiteIsolationPolicy::permissive(),
        "cross-off" => SiteIsolationPolicy::strict().with_isolate_cross_site(false),
        "origin-off" => SiteIsolationPolicy::strict().with_isolate_same_site_origins(false),
        "sensitive-off" => SiteIsolationPolicy::strict().with_isolate_sensitive_schemes(false),
        "opaque-off" => SiteIsolationPolicy::strict().with_isolate_opaque_origins(false),
        other => return Err(format!("unknown policy {other:?}")),
    };
    let a = parse_site(spec[1])?;
    let b = parse_site(spec[2])?;
    Ok(policy.decide(&a, &b).to_string())
}

fn check_isolate_decision(row: &Row, out: &mut ScenarioOutcome) {
    match isolate_decision_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

// ---------------------------------------------------------------------------
// c87-c94 — this wave's real engine APIs. Every digest below calls a public
// engine function with values supplied by the scenario. No result is mocked,
// no expected value is inferred from the engine, and malformed input is an
// explicit error rather than a guessed answer.
// ---------------------------------------------------------------------------

/// Stable shortest representation of an f32. Integers print without a decimal
/// so expectations stay readable (0 → "0", 0.5 → "0.5").
fn format_f32(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn parse_timing(s: &str) -> Result<TimingFunction, String> {
    TimingFunction::parse(s.trim()).ok_or_else(|| format!("unknown timing function {s:?}"))
}

fn parse_f32_field(s: &str, field: &str) -> Result<f32, String> {
    s.trim()
        .parse::<f32>()
        .map_err(|e| format!("bad {field}: {e}"))
}

/// `timing;t` → `TimingFunction::ease(t)` (c87).
pub fn easing_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("easing input needs timing;t".to_string());
    }
    let tf = parse_timing(spec[0])?;
    let t = parse_f32_field(spec[1], "t")?;
    Ok(format_f32(tf.ease(t)))
}

fn check_easing(row: &Row, out: &mut ScenarioOutcome) {
    match easing_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `duration;timing;delay;elapsed` → `TransitionSpec::progress_at` (c87).
pub fn progress_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 4 {
        return Err("progress input needs duration;timing;delay;elapsed".to_string());
    }
    let duration = parse_f32_field(spec[0], "duration")?;
    let tf = parse_timing(spec[1])?;
    let delay = parse_f32_field(spec[2], "delay")?;
    let elapsed = parse_f32_field(spec[3], "elapsed")?;
    Ok(format_f32(
        TransitionSpec::new(duration, tf, delay).progress_at(elapsed),
    ))
}

fn check_progress(row: &Row, out: &mut ScenarioOutcome) {
    match progress_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn parse_color(s: &str) -> Result<Color, String> {
    let p: Vec<&str> = s.split(',').map(str::trim).collect();
    if p.len() != 4 {
        return Err(format!("color needs r,g,b,a; got {s:?}"));
    }
    Ok(Color {
        r: p[0].parse().map_err(|e| format!("bad red: {e}"))?,
        g: p[1].parse().map_err(|e| format!("bad green: {e}"))?,
        b: p[2].parse().map_err(|e| format!("bad blue: {e}"))?,
        a: p[3].parse().map_err(|e| format!("bad alpha: {e}"))?,
    })
}

fn format_color(c: Color) -> String {
    format!("{},{},{},{}", c.r, c.g, c.b, c.a)
}

fn parse_display(s: &str) -> Result<DisplayMode, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "block" => Ok(DisplayMode::Block),
        "none" => Ok(DisplayMode::None),
        "inline" => Ok(DisplayMode::Inline),
        "flex" => Ok(DisplayMode::Flex),
        other => Err(format!("unsupported display {other:?}")),
    }
}

/// `field;from;to;progress` → one interpolated field of a real ComputedStyle
/// pair (c87). Discrete fields take the target value at every progress.
pub fn interpolate_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 4 {
        return Err("interpolate input needs field;from;to;progress".to_string());
    }
    let (field, from, to) = (spec[0], spec[1], spec[2]);
    let progress = parse_f32_field(spec[3], "progress")?;
    let mut a = ComputedStyle::default();
    let mut b = ComputedStyle::default();
    match field {
        "width" => {
            a.width = SizeValue::Px(parse_f32_field(from, "width")?);
            b.width = SizeValue::Px(parse_f32_field(to, "width")?);
        }
        "opacity" => {
            a.opacity = parse_f32_field(from, "opacity")?;
            b.opacity = parse_f32_field(to, "opacity")?;
        }
        "color" => {
            a.color = parse_color(from)?;
            b.color = parse_color(to)?;
        }
        "font-weight" => {
            a.font_weight = from.parse().map_err(|e| format!("bad weight: {e}"))?;
            b.font_weight = to.parse().map_err(|e| format!("bad weight: {e}"))?;
        }
        "margin-left" => {
            a.margin.left = SizeValue::Px(parse_f32_field(from, "margin")?);
            b.margin.left = SizeValue::Px(parse_f32_field(to, "margin")?);
        }
        "display" => {
            a.display = parse_display(from)?;
            b.display = parse_display(to)?;
        }
        other => return Err(format!("unsupported interpolate field {other:?}")),
    }
    let out = interpolate(&a, &b, progress);
    Ok(match field {
        "width" => format_size(out.width),
        "opacity" => format_f32(out.opacity),
        "color" => format_color(out.color),
        "font-weight" => out.font_weight.to_string(),
        "margin-left" => format_size(out.margin.left),
        "display" => display_label(out.display).to_string(),
        _ => unreachable!(),
    })
}

fn check_interpolate(row: &Row, out: &mut ScenarioOutcome) {
    match interpolate_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `name` → `is_animatable_property(name)` (c87).
pub fn animatable_digest(input: &str) -> String {
    is_animatable_property(input.trim()).to_string()
}

fn check_animatable(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, animatable_digest(row.input.trim()));
}

/// `now_ms;earlier_ms` → injected-clock elapsed seconds (c87).
pub fn clock_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("clock input needs now_ms;earlier_ms".to_string());
    }
    let now = spec[0]
        .parse::<f64>()
        .map_err(|e| format!("bad now_ms: {e}"))?;
    let earlier = spec[1]
        .parse::<f64>()
        .map_err(|e| format!("bad earlier_ms: {e}"))?;
    Ok(format_f32(AnimationClock::new(now).elapsed_since(earlier)))
}

fn check_clock(row: &Row, out: &mut ScenarioOutcome) {
    match clock_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `from_px;to_px;times` → real TransitionDriver samples (c87). The driver
/// captures its start time on the first sample and clamps progress at the end.
pub fn driver_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("driver input needs from_px;to_px;times".to_string());
    }
    let from_px = parse_f32_field(spec[0], "from_px")?;
    let to_px = parse_f32_field(spec[1], "to_px")?;
    let start = spec[2].trim();
    if start.is_empty() {
        return Err("driver needs at least one sample time".to_string());
    }
    let from = ComputedStyle {
        width: SizeValue::Px(from_px),
        ..Default::default()
    };
    let mut to = ComputedStyle {
        width: SizeValue::Px(to_px),
        ..Default::default()
    };
    let layer = TransitionSpec::with_property(
        CssName::from_str("width").expect("static ident"),
        1.0,
        TimingFunction::Linear,
        0.0,
    );
    to.transitions =
        gudea_engine::animation::TransitionList::from_slice(&[layer]).expect("one layer fits");
    let mut driver = TransitionDriver::new();
    driver.set_targets(from, to);
    let mut samples = Vec::new();
    for time in start.split(',') {
        let ms = time
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("bad sample time: {e}"))?;
        samples.push(format_size(driver.sample(ms).width));
    }
    Ok(format!(
        "active={};start={:?};samples={}",
        driver.active_count(),
        driver.start_ms(),
        samples.join(";")
    ))
}

fn check_driver(row: &Row, out: &mut ScenarioOutcome) {
    match driver_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn png_canvas(w: usize, h: usize, pattern: &str) -> Result<Canvas, String> {
    if w == 0 || h == 0 {
        return Err("PNG requires non-zero dimensions".to_string());
    }
    let mut canvas = Canvas::new(w, h);
    match pattern {
        "solid" => {
            for y in 0..h {
                for x in 0..w {
                    canvas.set_pixel(
                        x,
                        y,
                        Color {
                            r: 200,
                            g: 100,
                            b: 50,
                            a: 255,
                        },
                    );
                }
            }
        }
        "checker" => {
            for y in 0..h {
                for x in 0..w {
                    let color = if (x + y) % 2 == 0 {
                        Color {
                            r: 12,
                            g: 34,
                            b: 56,
                            a: 255,
                        }
                    } else {
                        Color {
                            r: 220,
                            g: 240,
                            b: 10,
                            a: 128,
                        }
                    };
                    canvas.set_pixel(x, y, color);
                }
            }
        }
        other => return Err(format!("unknown PNG pattern {other:?}")),
    }
    Ok(canvas)
}

fn png_decodes_to_canvas(canvas: &Canvas, bytes: &[u8]) -> bool {
    let Ok(decoded) = decode_image(bytes) else {
        return false;
    };
    if decoded.width as usize != canvas.width() || decoded.height as usize != canvas.height() {
        return false;
    }
    decoded.image().as_raw() == canvas.pixels()
}

/// `w;h;pattern` → both real PNG encoders round-trip through the real decoder
/// and reproduce every pixel byte-for-byte (c88).
pub fn png_roundtrip_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("png-roundtrip input needs w;h;pattern".to_string());
    }
    let w = spec[0]
        .parse::<usize>()
        .map_err(|e| format!("bad w: {e}"))?;
    let h = spec[1]
        .parse::<usize>()
        .map_err(|e| format!("bad h: {e}"))?;
    let canvas = png_canvas(w, h, spec[2])?;
    let compressed = encode_png_compressed(&canvas).map_err(|e| format!("compress: {e}"))?;
    let stored = encode_png_stored(&canvas).map_err(|e| format!("store: {e}"))?;
    let sum: u32 = canvas
        .pixels()
        .iter()
        .fold(0u32, |acc, &b| acc.wrapping_add(b as u32));
    Ok(format!(
        "compressed={};stored={};pxsum={}",
        if png_decodes_to_canvas(&canvas, &compressed) {
            "ok"
        } else {
            "mismatch"
        },
        if png_decodes_to_canvas(&canvas, &stored) {
            "ok"
        } else {
            "mismatch"
        },
        sum
    ))
}

fn check_png_roundtrip(row: &Row, out: &mut ScenarioOutcome) {
    match png_roundtrip_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `w;h;pattern` → real DEFLATE compression is smaller than stored-DEFLATE for
/// a repetitive image, and both streams decode (c88).
pub fn png_compression_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("png-compression input needs w;h;pattern".to_string());
    }
    let w = spec[0]
        .parse::<usize>()
        .map_err(|e| format!("bad w: {e}"))?;
    let h = spec[1]
        .parse::<usize>()
        .map_err(|e| format!("bad h: {e}"))?;
    let canvas = png_canvas(w, h, spec[2])?;
    let compressed = encode_png_compressed(&canvas).map_err(|e| format!("compress: {e}"))?;
    let stored = encode_png_stored(&canvas).map_err(|e| format!("store: {e}"))?;
    Ok(format!(
        "compressed_decode={};stored_decode={};compressed_smaller={}",
        if png_decodes_to_canvas(&canvas, &compressed) {
            "ok"
        } else {
            "mismatch"
        },
        if png_decodes_to_canvas(&canvas, &stored) {
            "ok"
        } else {
            "mismatch"
        },
        compressed.len() < stored.len()
    ))
}

fn check_png_compression(row: &Row, out: &mut ScenarioOutcome) {
    match png_compression_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `prelude;statement|block` → structured @layer prelude AST (c89).
pub fn layer_prelude_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("layer-prelude input needs prelude;form".to_string());
    }
    let is_statement = match spec[1] {
        "statement" => true,
        "block" => false,
        other => return Err(format!("unknown layer form {other:?}")),
    };
    Ok(match parse_layer_prelude_from_str(spec[0], is_statement) {
        Ok(LayerPrelude::Statement(names)) => format!("Statement[{}]", names.join(", ")),
        Ok(LayerPrelude::Block(Some(name))) => format!("Block({name})"),
        Ok(LayerPrelude::Block(None)) => "Block(anonymous)".to_string(),
        Err(e) => format!("ERROR@{}:{}", e.position, e.message),
    })
}

fn check_layer_prelude(row: &Row, out: &mut ScenarioOutcome) {
    match layer_prelude_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `css` → `Stylesheet::layer_order()` from the real parsed AST (c89).
pub fn layer_order_digest(css: &str) -> Result<String, String> {
    let parsed = parse_stylesheet(css);
    if !parsed.errors.is_empty() {
        return Err(format!("stylesheet errors: {:?}", parsed.errors));
    }
    let order = parsed.stylesheet.layer_order();
    Ok(if order.is_empty() {
        "none".to_string()
    } else {
        order.join(",")
    })
}

fn check_layer_order(row: &Row, out: &mut ScenarioOutcome) {
    match layer_order_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn selector_has_nesting(list: &SelectorList) -> bool {
    list.0.iter().any(|sel| {
        sel.first
            .0
            .iter()
            .chain(sel.rest.iter().flat_map(|(_, c)| c.0.iter()))
            .any(|s| matches!(s, SimpleSelector::Nesting))
    })
}

/// `child|parent` → `&` presence in the real selector AST plus the specificity
/// computed with the enclosing rule substituted for `&` (c89).
pub fn nesting_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("nesting input needs child|parent".to_string());
    }
    let child = parse_selectors(spec[0]).map_err(|e| format!("child parse: {e:?}"))?;
    let parent = parse_selectors(spec[1]).map_err(|e| format!("parent parse: {e:?}"))?;
    let (a, b, c) = child.specificity_with_parent(&parent);
    Ok(format!(
        "nesting={};specificity={a},{b},{c}",
        if selector_has_nesting(&child) {
            "yes"
        } else {
            "no"
        }
    ))
}

fn check_nesting(row: &Row, out: &mut ScenarioOutcome) {
    match nesting_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn console_digest(lines: &[String]) -> String {
    if lines.is_empty() {
        "-".to_string()
    } else {
        lines.join("+")
    }
}

/// `script` → console state before and after an explicit host-driven
/// microtask drain (c90). The interpreter never drains implicitly, so this is
/// a real ordering oracle for Promise reactions and queued jobs.
pub fn microtask_order_digest(script: &str) -> Result<String, String> {
    clear_microtasks();
    let mut runtime = WebRuntime::new();
    runtime
        .eval(script.trim())
        .map_err(|e| format!("eval: {e:?}"))?;
    let before = console_digest(&runtime.console());
    let drained = match drain_microtasks() {
        Ok(n) => n.to_string(),
        Err(e) => format!("ERROR:{:?}", e.kind),
    };
    let after = console_digest(&runtime.console());
    Ok(format!("before={before};drained={drained};after={after}"))
}

fn check_microtask_order(row: &Row, out: &mut ScenarioOutcome) {
    match microtask_order_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `worker_src|owner_src|posts|pumps` → real WorkerScheduler queue/pump data
/// (c91). Messages are structured-cloned into bounded queues and only progress
/// when the host explicitly pumps them.
pub fn worker_flow_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 4 {
        return Err("worker-flow input needs worker_src|owner_src|posts|pumps".to_string());
    }
    let scheduler = WorkerScheduler::new();
    scheduler
        .register_script("worker.js", spec[0])
        .map_err(|e| format!("register: {e:?}"))?;
    let mut runtime = WebRuntime::new();
    scheduler.install(&mut runtime);
    runtime
        .eval(spec[1])
        .map_err(|e| format!("owner eval: {e:?}"))?;
    let id = *scheduler.ids().first().ok_or("no worker was created")?;
    let inbound_before = scheduler
        .pending_inbound(id)
        .map_err(|e| format!("{e:?}"))?;
    for value in spec[2].split(',').map(str::trim).filter(|s| !s.is_empty()) {
        scheduler
            .post_message(id, &Value::String(value.to_string().into()))
            .map_err(|e| format!("post: {e:?}"))?;
    }
    let inbound_after = scheduler
        .pending_inbound(id)
        .map_err(|e| format!("{e:?}"))?;
    let outbound_before = scheduler
        .pending_outbound(id)
        .map_err(|e| format!("{e:?}"))?;
    let pumps = spec[3]
        .parse::<usize>()
        .map_err(|e| format!("bad pump count: {e}"))?;
    let mut pumped = Vec::new();
    for _ in 0..pumps {
        let p = scheduler
            .pump_worker(id)
            .map_err(|e| format!("pump: {e:?}"))?;
        pumped.push(format!(
            "{}/{}/{}/{}/{}",
            p.worker_id, p.messages_run, p.replies_delivered, p.steps, p.worker_terminated
        ));
    }
    let owner = console_digest(&runtime.console());
    let worker = console_digest(&scheduler.worker_console(id).map_err(|e| format!("{e:?}"))?);
    let inbound_end = scheduler
        .pending_inbound(id)
        .map_err(|e| format!("{e:?}"))?;
    let outbound_end = scheduler
        .pending_outbound(id)
        .map_err(|e| format!("{e:?}"))?;
    Ok(format!(
        "count={};steps={};in={}>{};out={};pumps={};owner={};worker={};inEnd={};outEnd={}",
        scheduler.worker_count(),
        scheduler.script_steps(id).map_err(|e| format!("{e:?}"))?,
        inbound_before,
        inbound_after,
        outbound_before,
        if pumped.is_empty() {
            "-".to_string()
        } else {
            pumped.join(";")
        },
        owner,
        worker,
        inbound_end,
        outbound_end
    ))
}

fn check_worker_flow(row: &Row, out: &mut ScenarioOutcome) {
    match worker_flow_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `max_queue;posts` → bounded-queue accept/reject decisions (c91).
pub fn worker_limit_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("worker-limit input needs max_queue;posts".to_string());
    }
    let max_queue = spec[0]
        .parse::<usize>()
        .map_err(|e| format!("bad max_queue: {e}"))?;
    let scheduler = WorkerScheduler::with_limits(WorkerLimits {
        max_queue,
        max_steps: 10_000,
    });
    scheduler
        .register_script("w", "onmessage = function(e) { postMessage(e); };")
        .map_err(|e| format!("register: {e:?}"))?;
    let mut runtime = WebRuntime::new();
    scheduler.install(&mut runtime);
    runtime
        .eval("var w = new Worker('w');")
        .map_err(|e| format!("owner eval: {e:?}"))?;
    let id = *scheduler.ids().first().ok_or("no worker was created")?;
    let mut results = Vec::new();
    for value in spec[1].split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match scheduler.post_message(id, &Value::String(value.to_string().into())) {
            Ok(()) => results.push("ok".to_string()),
            Err(WorkerError::QueueFull { .. }) => results.push("full".to_string()),
            Err(e) => results.push(format!("err:{e:?}")),
        }
    }
    Ok(format!(
        "results={};inbound={}",
        results.join(";"),
        scheduler
            .pending_inbound(id)
            .map_err(|e| format!("{e:?}"))?
    ))
}

fn check_worker_limit(row: &Row, out: &mut ScenarioOutcome) {
    match worker_limit_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn hosts_text(text: &str) -> String {
    if text.trim().is_empty() {
        String::new()
    } else {
        text.split('~')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `lines~query` → first-party hosts-file lookup (c92). `~` separates lines.
pub fn hosts_lookup_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("hosts-lookup input needs lines|query".to_string());
    }
    let hosts = HostsFile::parse(&hosts_text(spec[0]));
    let addresses = hosts
        .lookup(spec[1])
        .map(|list| {
            list.iter()
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_else(|| "none".to_string());
    let canonical = hosts.canonical_name(spec[1]).unwrap_or("none");
    Ok(format!(
        "addrs={addresses};canonical={canonical};len={}",
        hosts.len()
    ))
}

fn check_hosts_lookup(row: &Row, out: &mut ScenarioOutcome) {
    match hosts_lookup_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn instant(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

fn dns_status_digest(status: DnsCacheStatus) -> String {
    match status {
        DnsCacheStatus::Miss => "miss".to_string(),
        DnsCacheStatus::Expired => "expired".to_string(),
        DnsCacheStatus::HitNegative(NegativeReason::NotFound) => "neg/not-found".to_string(),
        DnsCacheStatus::HitNegative(NegativeReason::NoAddresses) => "neg/no-addresses".to_string(),
        DnsCacheStatus::HitPositive(entry) => format!(
            "pos/{}/{}",
            entry
                .addresses
                .iter()
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>()
                .join(","),
            entry.canonical.unwrap_or_else(|| "-".to_string())
        ),
    }
}

fn four_args<'a>(name: &str, inner: &'a str) -> Result<Vec<&'a str>, String> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!("{name} needs 4 args, got {inner:?}"));
    }
    Ok(parts)
}

/// `capacity|ops` → real DnsCache decisions (c92). Ops are `;`-separated:
/// `put(name,ip,ttl,now)`, `putneg(name,reason,ttl,now)`, `get(name,now)`,
/// `peek(name,now)`, `evict(now)`, `len`.
pub fn dns_cache_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("dns-cache input needs capacity|ops".to_string());
    }
    let capacity = spec[0]
        .parse::<usize>()
        .map_err(|e| format!("bad capacity: {e}"))?;
    let mut cache = DnsCache::with_capacity(capacity);
    let mut results = Vec::new();
    // `;` separates whole ops (each op's arguments are comma-separated).
    for op in spec[1].split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(inner) = op.strip_prefix("put(").and_then(|s| s.strip_suffix(')')) {
            let p = four_args("put", inner)?;
            let ip = p[1].parse::<IpAddr>().map_err(|e| format!("bad ip: {e}"))?;
            let ttl = p[2].parse::<u64>().map_err(|e| format!("bad ttl: {e}"))?;
            let now = p[3].parse::<u64>().map_err(|e| format!("bad now: {e}"))?;
            let report =
                cache.insert_positive(p[0], vec![ip], None, Duration::from_secs(ttl), instant(now));
            results.push(format!(
                "put/{}/{}",
                report.expired_removed.join(","),
                report.lru_removed.unwrap_or_else(|| "-".to_string())
            ));
        } else if let Some(inner) = op.strip_prefix("putneg(").and_then(|s| s.strip_suffix(')')) {
            let p = four_args("putneg", inner)?;
            let reason = match p[1] {
                "not-found" => NegativeReason::NotFound,
                "no-addresses" => NegativeReason::NoAddresses,
                other => return Err(format!("unknown negative reason {other:?}")),
            };
            let ttl = p[2].parse::<u64>().map_err(|e| format!("bad ttl: {e}"))?;
            let now = p[3].parse::<u64>().map_err(|e| format!("bad now: {e}"))?;
            let report =
                cache.insert_negative(p[0], reason, Duration::from_secs(ttl), instant(now));
            results.push(format!(
                "putneg/{}/{}",
                report.expired_removed.join(","),
                report.lru_removed.unwrap_or_else(|| "-".to_string())
            ));
        } else if let Some(inner) = op.strip_prefix("get(").and_then(|s| s.strip_suffix(')')) {
            let p: Vec<&str> = inner.split(',').map(str::trim).collect();
            if p.len() != 2 {
                return Err(format!("get needs name,now; got {inner:?}"));
            }
            let now = p[1].parse::<u64>().map_err(|e| format!("bad now: {e}"))?;
            results.push(format!(
                "get/{}",
                dns_status_digest(cache.get(p[0], instant(now)))
            ));
        } else if let Some(inner) = op.strip_prefix("peek(").and_then(|s| s.strip_suffix(')')) {
            let p: Vec<&str> = inner.split(',').map(str::trim).collect();
            if p.len() != 2 {
                return Err(format!("peek needs name,now; got {inner:?}"));
            }
            let now = p[1].parse::<u64>().map_err(|e| format!("bad now: {e}"))?;
            results.push(format!(
                "peek/{}",
                dns_status_digest(cache.peek(p[0], instant(now)))
            ));
        } else if let Some(inner) = op.strip_prefix("evict(").and_then(|s| s.strip_suffix(')')) {
            let now = inner.parse::<u64>().map_err(|e| format!("bad now: {e}"))?;
            let removed = cache.evict_expired(instant(now));
            results.push(format!(
                "evict/{}",
                if removed.is_empty() {
                    "-".to_string()
                } else {
                    removed.join(",")
                }
            ));
        } else if op == "len" {
            results.push(format!("len/{}", cache.len()));
        } else {
            return Err(format!("unknown dns-cache op {op:?}"));
        }
    }
    Ok(results.join(";"))
}

fn check_dns_cache(row: &Row, out: &mut ScenarioOutcome) {
    match dns_cache_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn resolve_source_label(source: ResolveSource) -> &'static str {
    match source {
        ResolveSource::Literal => "literal",
        ResolveSource::Hosts => "hosts",
        ResolveSource::Cache => "cache",
        ResolveSource::System => "system",
    }
}

fn resolve_error_label(error: ResolveError) -> String {
    match error {
        ResolveError::InvalidName { .. } => "invalid".to_string(),
        ResolveError::NotFound { source, .. } => {
            format!("not-found/{}", resolve_source_label(source))
        }
        ResolveError::Timeout { .. } => "timeout".to_string(),
        ResolveError::System { .. } => "system".to_string(),
    }
}

/// `lines|system_map|queries` → deterministic resolver decisions (c92).
/// The final system lookup is injected, so no DNS packet or OS call occurs.
pub fn dns_resolve_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("dns-resolve input needs lines|system_map|queries".to_string());
    }
    let hosts = HostsFile::parse(&hosts_text(spec[0]));
    let mut system: HashMap<String, IpAddr> = HashMap::new();
    for pair in spec[1].split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (name, ip) = pair
            .split_once('=')
            .ok_or_else(|| format!("bad system pair {pair:?}"))?;
        system.insert(
            name.trim().to_ascii_lowercase(),
            ip.trim()
                .parse::<IpAddr>()
                .map_err(|e| format!("bad ip: {e}"))?,
        );
    }
    let mut resolver =
        Resolver::with_fn(
            hosts,
            DnsCache::new(),
            move |name: &str, _port: u16| match system.get(&name.to_ascii_lowercase()) {
                Some(ip) => Ok(vec![*ip]),
                None => Err(SystemResolveError::NoAddresses),
            },
        );
    let mut results = Vec::new();
    for query in spec[2].split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (host, now) = query
            .split_once('@')
            .ok_or_else(|| format!("bad query {query:?}"))?;
        let now = now
            .trim()
            .parse::<u64>()
            .map_err(|e| format!("bad now: {e}"))?;
        match resolver.resolve(host.trim(), instant(now)) {
            Ok(result) => results.push(format!(
                "{}/{}/{}",
                resolve_source_label(result.source),
                result
                    .addresses
                    .iter()
                    .map(|ip| ip.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                result.terminal
            )),
            Err(e) => results.push(format!("err/{}", resolve_error_label(e))),
        }
    }
    Ok(results.join(";"))
}

fn check_dns_resolve(row: &Row, out: &mut ScenarioOutcome) {
    match dns_resolve_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn parse_scope_arg(s: &str) -> Result<OriginScope, String> {
    if let Some(url) = s.trim().strip_prefix("exact:") {
        Ok(OriginScope::Exact(parse_origin(url)?))
    } else if let Some(url) = s.trim().strip_prefix("site:") {
        Ok(OriginScope::for_site(&parse_origin(url)?))
    } else if s.trim() == "any" {
        Ok(OriginScope::Any)
    } else {
        Err(format!("bad scope {s:?}"))
    }
}

fn parse_ops_arg(s: &str) -> Result<Vec<Operation>, String> {
    if s.trim().is_empty() || s.trim() == "-" {
        return Ok(Vec::new());
    }
    s.split(',')
        .map(|op| parse_operation(op).ok_or_else(|| format!("bad operation {}", op.trim())))
        .collect()
}

/// `scope;grants;caller;op;normal|exact` → real capability decision (c93).
/// Credential operations additionally require an Exact scope via
/// `check_exact_origin`, which is exactly what the `exact` mode exercises.
pub fn credential_check_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 5 {
        return Err("credential-check input needs scope;grants;caller;op;mode".to_string());
    }
    let scope = parse_scope_arg(spec[0])?;
    let grants = parse_ops_arg(spec[1])?;
    let caller = parse_origin(spec[2])?;
    let op = parse_operation(spec[3]).ok_or_else(|| format!("bad op {:?}", spec[3]))?;
    let exact = match spec[4] {
        "normal" => false,
        "exact" => true,
        other => return Err(format!("unknown mode {other:?}")),
    };
    let mut checker = CapabilityChecker::new();
    checker.grant(Capability::new(7, scope, &grants));
    let decision = if exact {
        checker.check_exact_origin(7, &caller, op)
    } else {
        checker.check(7, &caller, op)
    };
    Ok(check_result_digest(decision))
}

fn check_credential_check(row: &Row, out: &mut ScenarioOutcome) {
    match credential_check_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `grants;subset;scope;caller;op` → attenuation then exact-scope check (c93).
pub fn credential_attenuate_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 5 {
        return Err("credential-attenuate input needs grants;subset;scope;caller;op".to_string());
    }
    let grants = parse_ops_arg(spec[0])?;
    let subset = parse_ops_arg(spec[1])?;
    let scope = parse_scope_arg(spec[2])?;
    let caller = parse_origin(spec[3])?;
    let op = parse_operation(spec[4]).ok_or_else(|| format!("bad op {:?}", spec[4]))?;
    let mut checker = CapabilityChecker::new();
    checker.grant(Capability::new(1, scope, &grants));
    let original = checker.get(1).expect("granted").clone();
    let Some(attenuated) = original.attenuate(2, &subset) else {
        return Ok("attenuate=none".to_string());
    };
    checker.grant(attenuated);
    Ok(format!(
        "attenuate=ok;result={}",
        check_result_digest(checker.check_exact_origin(2, &caller, op))
    ))
}

fn check_credential_attenuate(row: &Row, out: &mut ScenarioOutcome) {
    match credential_attenuate_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn parse_sync_records(text: &str) -> Result<Vec<ChangeRecord>, String> {
    let mut out = Vec::new();
    if text.trim().is_empty() || text.trim() == "-" {
        return Ok(out);
    }
    for item in text.split('~') {
        let fields: Vec<&str> = item.trim().split(',').map(str::trim).collect();
        if fields.len() != 6 {
            return Err(format!(
                "record needs id,coll,key,value,timestamp,device; got {item:?}"
            ));
        }
        out.push(ChangeRecord::new(
            fields[0].parse().map_err(|e| format!("bad id: {e}"))?,
            fields[1],
            fields[2],
            vec![fields[3].parse().map_err(|e| format!("bad value: {e}"))?],
            fields[4]
                .parse()
                .map_err(|e| format!("bad timestamp: {e}"))?,
            fields[5],
        ));
    }
    Ok(out)
}

/// `policy;local;remote` → real `reconcile` outcome (c94). Records are
/// `id,coll,key,value,timestamp,device` separated by `~`; `-` means no records.
pub fn merge_outcome_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split(';').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("merge-outcome input needs policy;local;remote".to_string());
    }
    let policy = match spec[0] {
        "lww" => ConflictPolicy::LastWriterWins,
        "explicit" => ConflictPolicy::ExplicitConflict,
        other => return Err(format!("unknown merge policy {other:?}")),
    };
    let local = parse_sync_records(spec[1])?;
    let remote = parse_sync_records(spec[2])?;
    let outcome = reconcile(&local, &remote, policy);
    let applied: Vec<String> = outcome
        .applied
        .iter()
        .map(|r| {
            format!(
                "{}:{}/{}={}@{}/{}",
                r.id,
                r.collection,
                r.key,
                r.value.first().copied().unwrap_or(0),
                r.timestamp,
                r.device_id
            )
        })
        .collect();
    let conflicts: Vec<String> = outcome
        .conflicts
        .iter()
        .map(|c| {
            format!(
                "{}/{}:{}|{}|{}",
                c.collection, c.key, c.local.id, c.remote.id, c.lww_winner.id
            )
        })
        .collect();
    Ok(format!(
        "applied=[{}];conflicts=[{}]",
        applied.join(","),
        conflicts.join(",")
    ))
}

fn check_merge_outcome(row: &Row, out: &mut ScenarioOutcome) {
    match merge_outcome_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

// ---------------------------------------------------------------------------
// c95-c100 — DOM, CSS, JavaScript and tree-construction contracts.
//
// Every helper below calls a real public engine API with values supplied by
// the scenario file. Nothing is mocked and no oracle value is reverse-derived
// from the engine: malformed input is an explicit error, never a guessed
// result. The hash-less digests below are deliberately human-readable so a
// spec-derived expectation can be checked line by line.
// ---------------------------------------------------------------------------

/// First element with `id=<id>`, searched with the real `Document::attribute`.
fn find_by_id(doc: &Document, id: &str) -> Option<gudea_dom::NodeId> {
    doc.walk(doc.root())
        .find(|&n| doc.attribute(n, "id") == Some(id))
}

fn attr_list_fragment(doc: &Document, id: gudea_dom::NodeId) -> String {
    let attrs: Vec<String> = doc
        .attributes(id)
        .iter()
        .map(|a| format!("{}={}", a.name, a.value))
        .collect();
    if attrs.is_empty() {
        "-".to_string()
    } else {
        attrs.join(",")
    }
}

/// `html` → canonical serialization of the parsed document root (c95).
///
/// Uses the same real `gudea_html::parse` + `Document::serialize` path as the
/// legacy corpus; escaping (`&` → `&amp;`, text `<` → `&lt;`, attribute `"` →
/// `&quot;`, NBSP → `&nbsp;`) is observable in the returned string.
pub fn dom_serialize_digest(html: &str) -> String {
    serialize_input(html)
}

/// `html=...|attr=<name>|target=<id>` → the attribute as the DOM sees it
/// (c95/c96). `Document::attribute` is ASCII case-insensitive, so querying
/// `CLASS` and `class` must agree. The digest also exposes the stored
/// attribute names and count — where HTML's case-folding contract is visible.
pub fn dom_attr_digest(input: &str) -> Result<String, String> {
    let mut html: Option<&str> = None;
    let mut attr: Option<&str> = None;
    let mut target: Option<&str> = None;
    for field in input.split('|') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("html=") {
            html = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("attr=") {
            attr = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("target=") {
            target = Some(v.trim());
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let html = html.ok_or_else(|| "missing html= field".to_string())?;
    let attr = attr.ok_or_else(|| "missing attr= field".to_string())?;
    let target = target.ok_or_else(|| "missing target= field".to_string())?;
    let doc = parse_html(html).document;
    let el = find_by_id(&doc, target).ok_or_else(|| format!("no element with id {target:?}"))?;
    Ok(format!(
        "value={};count={};attrs={}",
        doc.attribute(el, attr).unwrap_or("-"),
        doc.attributes(el).len(),
        attr_list_fragment(&doc, el)
    ))
}

/// `html=...|attr=<name>|value=<v>|target=<id>|query=<name>` → a real
/// `Document::set_attribute` result (c96). Setting under a different ASCII
/// case must replace, not duplicate, the attribute — the WHATWG DOM contract
/// for HTML elements. `query` is looked up case-insensitively afterwards.
pub fn dom_attr_set_digest(input: &str) -> Result<String, String> {
    let mut html: Option<&str> = None;
    let mut attr: Option<&str> = None;
    let mut value: Option<&str> = None;
    let mut target: Option<&str> = None;
    let mut query: Option<&str> = None;
    for field in input.split('|') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("html=") {
            html = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("attr=") {
            attr = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("value=") {
            value = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("target=") {
            target = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("query=") {
            query = Some(v.trim());
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let html = html.ok_or_else(|| "missing html= field".to_string())?;
    let attr = attr.ok_or_else(|| "missing attr= field".to_string())?;
    let value = value.ok_or_else(|| "missing value= field".to_string())?;
    let target = target.ok_or_else(|| "missing target= field".to_string())?;
    let query = query.ok_or_else(|| "missing query= field".to_string())?;
    let mut doc = parse_html(html).document;
    let el = find_by_id(&doc, target).ok_or_else(|| format!("no element with id {target:?}"))?;
    doc.set_attribute(el, attr, value)
        .map_err(|e| format!("set_attribute: {e:?}"))?;
    Ok(format!(
        "value={};count={};attrs={}",
        doc.attribute(el, query).unwrap_or("-"),
        doc.attributes(el).len(),
        attr_list_fragment(&doc, el)
    ))
}

/// A fixed arena DOM for dispatch tests: `html > head, body > #outer > #note`.
fn event_fixture() -> WebRuntime {
    let rt = WebRuntime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let head = doc.create_element("head");
        let body = doc.create_element("body");
        doc.append_child(html, head).unwrap();
        doc.append_child(html, body).unwrap();
        let outer = doc.create_element("div");
        doc.set_attribute(outer, "id", "outer").unwrap();
        doc.append_child(body, outer).unwrap();
        let note = doc.create_element("p");
        doc.set_attribute(note, "id", "note").unwrap();
        doc.append_child(outer, note).unwrap();
    }
    rt
}

/// `script ~ target-id ~ bubbles` → real `Runtime::dispatch_event` order (c96).
///
/// The script registers JS listeners; the host then dispatches one event.
/// Listener callbacks append to the captured console, so the observed order is
/// the DOM event path: target listeners in registration order, then ancestors
/// when the event bubbles.
pub fn dom_event_digest(input: &str) -> Result<String, String> {
    let parts: Vec<&str> = input.split('~').map(str::trim).collect();
    if parts.len() != 3 {
        return Err("dom-event input needs script~target-id~bubbles".to_string());
    }
    let bubbles = match parts[2] {
        "true" => true,
        "false" => false,
        other => return Err(format!("bad bubbles flag {other:?}")),
    };
    let mut rt = event_fixture();
    rt.eval(parts[0]).map_err(|e| format!("eval: {e:?}"))?;
    let target = {
        let doc = rt.document();
        find_by_id(&doc, parts[1]).ok_or_else(|| format!("unknown target {:?}", parts[1]))?
    };
    let count = rt
        .dispatch_event(target, "ping", bubbles)
        .map_err(|e| format!("dispatch: {e:?}"))?;
    let console = console_digest(&rt.console());
    Ok(format!("count={count};console={console}"))
}

/// `html` → element tree in preorder as `depth:tag` pairs (c100).
///
/// Tree-construction edge cases (implied end tags, foster parenting) change
/// the parent/child structure, so this digest exposes it independently of the
/// serialization oracle.
pub fn dom_tree_digest(html: &str) -> String {
    fn walk(doc: &Document, id: gudea_dom::NodeId, depth: usize, out: &mut Vec<String>) {
        if doc.data(id).is_some_and(NodeData::is_element) {
            out.push(format!("{}:{}", depth, doc.tag_name(id).unwrap_or("?")));
        }
        for &child in doc.children(id) {
            walk(doc, child, depth + 1, out);
        }
    }
    let doc = parse_html(html).document;
    let mut out = Vec::new();
    walk(&doc, doc.root(), 0, &mut out);
    if out.is_empty() {
        "-".to_string()
    } else {
        out.join(";")
    }
}

/// `html=...|css=...|target=<id>|prop=<name>` → one computed value (c97).
///
/// Runs the real `gudea_css::parse_stylesheet` → `StyleEngine::compute` path,
/// i.e. the real cascade (origin/importance, specificity, source order) and
/// the real selector matcher (including `:is()`/`:where()`).
pub fn cascade_digest(input: &str) -> Result<String, String> {
    let mut html: Option<&str> = None;
    let mut css = "";
    let mut target: Option<&str> = None;
    let mut prop: Option<&str> = None;
    for field in input.split('|') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("html=") {
            html = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("css=") {
            css = v.trim();
        } else if let Some(v) = field.strip_prefix("target=") {
            target = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("prop=") {
            prop = Some(v.trim());
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let html = html.ok_or_else(|| "missing html= field".to_string())?;
    let target = target.ok_or_else(|| "missing target= field".to_string())?;
    let prop = prop.ok_or_else(|| "missing prop= field".to_string())?;
    let doc = parse_html(html).document;
    let el = find_by_id(&doc, target).ok_or_else(|| format!("no element with id {target:?}"))?;
    let parsed = parse_stylesheet(css);
    if !parsed.errors.is_empty() {
        return Err(format!("stylesheet errors: {:?}", parsed.errors));
    }
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed.stylesheet);
    let style = engine.compute(&doc, el);
    Ok(match prop {
        "width" => format_size(style.width),
        "height" => format_size(style.height),
        "color" => format_color(style.color),
        "display" => display_label(style.display).to_string(),
        "opacity" => format_f32(style.opacity),
        "font-size" => format_float(style.font_size),
        _ => return Err(format!("unsupported cascade property {prop:?}")),
    })
}

/// `html=...|sel=<selector>|target=<id>` → real selector match + specificity.
///
/// `parse_selectors` comes from `gudea-css`, `matches_selector_list` and
/// `SelectorList::specificity()` from the real style engine. `:is()` takes the
/// specificity of its most specific argument, `:where()` contributes zero
/// (Selectors 4 § 3.6.1).
pub fn selector_match_digest(input: &str) -> Result<String, String> {
    let mut html: Option<&str> = None;
    let mut sel: Option<&str> = None;
    let mut target: Option<&str> = None;
    for field in input.split('|') {
        let field = field.trim();
        if let Some(v) = field.strip_prefix("html=") {
            html = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("sel=") {
            sel = Some(v.trim());
        } else if let Some(v) = field.strip_prefix("target=") {
            target = Some(v.trim());
        } else if !field.is_empty() {
            return Err(format!("bad field {field:?}"));
        }
    }
    let html = html.ok_or_else(|| "missing html= field".to_string())?;
    let sel = sel.ok_or_else(|| "missing sel= field".to_string())?;
    let target = target.ok_or_else(|| "missing target= field".to_string())?;
    let list = parse_selectors(sel).map_err(|e| format!("selector parse: {e:?}"))?;
    let doc = parse_html(html).document;
    let el = find_by_id(&doc, target).ok_or_else(|| format!("no element with id {target:?}"))?;
    let (a, b, c) = list.specificity();
    Ok(format!(
        "match={};spec={a},{b},{c}",
        matches_selector_list(&doc, el, &list)
    ))
}

fn check_dom_serialize(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, dom_serialize_digest(row.input.trim()));
}

fn check_dom_attr(row: &Row, out: &mut ScenarioOutcome) {
    match dom_attr_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn check_dom_attr_set(row: &Row, out: &mut ScenarioOutcome) {
    match dom_attr_set_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn check_dom_event(row: &Row, out: &mut ScenarioOutcome) {
    match dom_event_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn check_dom_tree(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, dom_tree_digest(row.input.trim()));
}

fn check_cascade(row: &Row, out: &mut ScenarioOutcome) {
    match cascade_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn check_selector_match(row: &Row, out: &mut ScenarioOutcome) {
    match selector_match_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

// ---------------------------------------------------------------------------
// c103-c110 — this wave's decision tables.
//
// Everything below calls a real public engine API with values supplied by the
// scenario. Nothing is mocked and no oracle is reverse-derived from the
// engine's output: malformed input is an explicit `Err`, never a guessed answer.
// ---------------------------------------------------------------------------

/// c103: `name` or `name>child` job descriptions, comma separated.
///
/// Runs the real host microtask queue: seeds every job, records the pending
/// count, drains with `drain_microtasks()` (jobs enqueued *during* the drain
/// must join the same checkpoint at the back of the FIFO), then records the
/// final count. The observed order is the oracle.
pub fn microtask_queue_digest(input: &str) -> Result<String, String> {
    fn enqueue_chain(log: &Arc<Mutex<Vec<String>>>, names: Vec<String>) {
        let Some(name) = names.first().cloned() else {
            return;
        };
        let rest = names[1..].to_vec();
        let log = Arc::clone(log);
        queue_microtask(move || {
            log.lock().expect("microtask log mutex").push(name);
            enqueue_chain(&log, rest);
            Ok(())
        });
    }

    clear_microtasks();
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    for spec in input
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "-")
    {
        let names: Vec<String> = spec
            .split('>')
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        if !names.is_empty() {
            enqueue_chain(&log, names);
        }
    }
    let before = pending_microtask_count();
    let drained = match drain_microtasks() {
        Ok(n) => n.to_string(),
        Err(e) => format!("ERROR:{:?}", e.kind),
    };
    let after = pending_microtask_count();
    let order = log.lock().expect("microtask log mutex").join(",");
    Ok(format!(
        "before={before};order={order};drained={drained};after={after}"
    ))
}

fn check_microtask_queue(row: &Row, out: &mut ScenarioOutcome) {
    match microtask_queue_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// c103: `script|ops` → host-pumped interaction between the timer task
/// source and promise jobs. `ops` is a comma list of `d` (one
/// `drain_microtasks()` checkpoint) or `t<ms>` (`Runtime::pump_timers(<ms>)`).
/// The script runs against a real `WebRuntime`; neither pump is implied by
/// the other — only the host ops in the input make progress observable. The
/// digest records, per op, the console state after it (`opN=<console>`) plus
/// the value each op returned (`drained=` job count / `fired=` callback
/// count), and a final `pending=` field combining pending timers and pending
/// microtasks.
pub fn timer_microtask_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("timer-microtask input needs script|ops".to_string());
    }
    clear_microtasks();
    let mut runtime = WebRuntime::new();
    runtime.eval(spec[0]).map_err(|e| format!("eval: {e:?}"))?;
    let mut fields = Vec::new();
    for (index, raw) in spec[1]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        if raw == "d" {
            fields.push(format!(
                "drained{}={}",
                index + 1,
                drain_microtasks().map_err(|e| format!("drain: {e:?}"))?
            ));
        } else if let Some(ms) = raw.strip_prefix('t') {
            let time: f64 = ms
                .trim()
                .parse()
                .map_err(|e| format!("bad timer pump {raw:?}: {e}"))?;
            fields.push(format!("fired{}={}", index + 1, runtime.pump_timers(time)));
        } else {
            return Err(format!("unknown timer-microtask op {raw:?}"));
        }
        fields.push(format!(
            "op{}={}",
            index + 1,
            console_digest(&runtime.console())
        ));
    }
    fields.push(format!(
        "pending={}/{}",
        runtime.pending_timers(),
        pending_microtask_count()
    ));
    Ok(fields.join(";"))
}

fn check_timer_microtask(row: &Row, out: &mut ScenarioOutcome) {
    match timer_microtask_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// A deterministic in-memory `Read + Write` byte pipe for the h2 connection
/// state machine. Input is preloaded before construction, so the external
/// crate needs no `pub(crate)` stream accessor.
#[derive(Debug, Default)]
struct H2TestStream {
    input: Vec<u8>,
    pos: usize,
    output: Vec<u8>,
}

impl Read for H2TestStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = &self.input[self.pos..];
        if remaining.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(remaining.len());
        buf[..n].copy_from_slice(&remaining[..n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for H2TestStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn parse_h2_hex(s: &str) -> Result<Vec<u8>, String> {
    let t = s.trim();
    if !t.len().is_multiple_of(2) {
        return Err("hex input has odd length".to_string());
    }
    (0..t.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&t[i..i + 2], 16)
                .map_err(|e| format!("bad hex at byte {}: {e}", i / 2))
        })
        .collect()
}

fn h2_frame_label(frame: &H2Frame) -> String {
    FrameType::from_u8(frame.frame_type())
        .map(|t| t.name().to_string())
        .unwrap_or_else(|| format!("unknown({})", frame.frame_type()))
}

/// c104: `hex|max_frame_size` → a real strict `decode_frame` decision plus a
/// re-encode round-trip check. `max` may be omitted (RFC default 16 KiB).
pub fn h2_frame_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.is_empty() || spec.len() > 2 || spec[0].is_empty() {
        return Err("h2-frame input needs hex[|max_frame_size]".to_string());
    }
    let max = if spec.len() == 2 {
        spec[1]
            .parse::<u32>()
            .map_err(|e| format!("bad max frame size: {e}"))?
    } else {
        DEFAULT_MAX_FRAME_SIZE
    };
    let bytes = parse_h2_hex(spec[0])?;
    Ok(match decode_frame(&bytes, max) {
        Ok((frame, used)) => {
            let reencoded = frame.encode().map_err(|e| format!("re-encode: {e:?}"))?;
            format!(
                "type={};sid={};len={};used={};roundtrip={}",
                h2_frame_label(&frame),
                frame.stream_id(),
                frame.payload_len(),
                used,
                reencoded == bytes
            )
        }
        Err(e) => format!("ERROR:{e:?}"),
    })
}

fn check_h2_frame(row: &Row, out: &mut ScenarioOutcome) {
    match h2_frame_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// c104: `key=value,...` SETTINGS → the real `PeerSettings::apply_frame`
/// negotiation result. Keys: header-table, enable-push, max-streams,
/// initial-window, max-frame, max-header-list. `-` means empty SETTINGS.
pub fn h2_settings_digest(input: &str) -> Result<String, String> {
    let mut entries = Vec::new();
    if input.trim() != "-" {
        for item in input
            .trim()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (key, raw) = item
                .split_once('=')
                .ok_or_else(|| format!("bad setting {item:?}"))?;
            let value = raw
                .trim()
                .parse::<u32>()
                .map_err(|e| format!("bad setting value {raw:?}: {e}"))?;
            entries.push(match key.trim() {
                "header-table" => Setting::HeaderTableSize(value),
                "enable-push" => Setting::EnablePush(value != 0),
                "max-streams" => Setting::MaxConcurrentStreams(value),
                "initial-window" => Setting::InitialWindowSize(value),
                "max-frame" => Setting::MaxFrameSize(value),
                "max-header-list" => Setting::MaxHeaderListSize(value),
                other => return Err(format!("unknown setting {other:?}")),
            });
        }
    }
    let frame = encode_settings(&entries);
    let mut peer = PeerSettings::new();
    if let Err(e) = peer.apply_frame(&frame) {
        return Ok(format!("ERROR:{e:?}"));
    }
    Ok(format!(
        "table={};streams={};window={};frame={};entries={}",
        peer.header_table_size(),
        peer.max_concurrent_streams()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "-".to_string()),
        peer.initial_window_size(),
        peer.max_frame_size(),
        entries.len()
    ))
}

fn check_h2_settings(row: &Row, out: &mut ScenarioOutcome) {
    match h2_settings_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// A literal header field without indexing (valid HPACK for short fields).
fn h2_literal(name: &str, value: &str) -> Vec<u8> {
    assert!(name.len() < 128 && value.len() < 128);
    let mut out = vec![0x00, name.len() as u8];
    out.extend_from_slice(name.as_bytes());
    out.push(value.len() as u8);
    out.extend_from_slice(value.as_bytes());
    out
}

/// c104: `status|body|extra` → a full real `H2Connection` fetch over an
/// injected byte pipe: preface/SETTINGS handshake, GET, response assembly.
/// `body` or `extra` may be `-`; `extra` is `name=value,...`.
pub fn h2_fetch_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("h2-fetch input needs status|body|extra".to_string());
    }
    let status = spec[0]
        .parse::<u16>()
        .map_err(|e| format!("bad status: {e}"))?;
    let body = if spec[1] == "-" { "" } else { spec[1] };
    let mut block = h2_literal(":status", &status.to_string());
    if spec[2] != "-" {
        for pair in spec[2].split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, value) = pair
                .split_once('=')
                .ok_or_else(|| format!("bad header {pair:?}"))?;
            let (name, value) = (name.trim(), value.trim());
            if name.is_empty() || name.len() >= 128 || value.len() >= 128 {
                return Err(format!("header field too long or empty: {pair:?}"));
            }
            block.extend(h2_literal(name, value));
        }
    }
    let mut wire = encode_settings(&[])
        .encode()
        .map_err(|e| format!("settings: {e:?}"))?;
    wire.extend(
        headers(1, block, body.is_empty(), true)
            .encode()
            .map_err(|e| format!("headers: {e:?}"))?,
    );
    if !body.is_empty() {
        wire.extend(
            data(1, body.as_bytes().to_vec(), true)
                .encode()
                .map_err(|e| format!("data: {e:?}"))?,
        );
    }
    let stream = H2TestStream {
        input: wire,
        ..H2TestStream::default()
    };
    let mut conn = H2Connection::new(stream);
    let fresh = format!("{:?}", conn.state());
    conn.handshake().map_err(|e| format!("handshake: {e:?}"))?;
    let hs = format!("{:?}", conn.state());
    conn.await_settings()
        .map_err(|e| format!("await-settings: {e:?}"))?;
    let settings = format!("{:?}", conn.state());
    let sid = conn
        .send_get("example.test", "/index")
        .map_err(|e| format!("send-get: {e:?}"))?;
    let resp = conn
        .receive_response(sid)
        .map_err(|e| format!("receive-response: {e:?}"))?;
    let hdrs = resp
        .headers
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!(
        "fresh={fresh};hs={hs};settings={settings};sid={sid};status={};body={};headers={hdrs};final={:?}",
        resp.status,
        String::from_utf8_lossy(&resp.body),
        conn.state()
    ))
}

fn check_h2_fetch(row: &Row, out: &mut ScenarioOutcome) {
    match h2_fetch_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// Shared site parser for c105 (`https://...` or `opaque:<id>`).
fn placement_site(input: &str) -> Result<SiteInstance, String> {
    if let Some(id) = input.trim().strip_prefix("opaque:") {
        let id = id
            .parse::<u64>()
            .map_err(|e| format!("bad opaque id: {e}"))?;
        return Ok(SiteInstance::opaque(id, OpaqueReason::SandboxedDocument));
    }
    Ok(SiteInstance::for_origin(parse_origin(input)?))
}

/// c105: `policy|sites|candidate` → a real browsing-context-group placement
/// decision. `sites` is a comma list; the first conflicting member wins.
pub fn placement_join_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("placement-join input needs policy|sites|candidate".to_string());
    }
    let policy = parse_placement_policy(spec[0])?;
    let mut group = BrowsingContextGroup::new(7);
    for site in spec[1].split(',').map(str::trim).filter(|s| !s.is_empty()) {
        group.add(placement_site(site)?);
    }
    let candidate = placement_site(spec[2])?;
    let decision = group.evaluate_join(&candidate, &policy);
    Ok(format!(
        "eval={decision:?};can={};members={}",
        group.can_join(&candidate, &policy),
        group.sites().len()
    ))
}

fn parse_placement_policy(s: &str) -> Result<SiteIsolationPolicy, String> {
    Ok(match s.trim() {
        "strict" => SiteIsolationPolicy::strict(),
        "permissive" => SiteIsolationPolicy::permissive(),
        "cross-off" => SiteIsolationPolicy::strict().with_isolate_cross_site(false),
        "origin-off" => SiteIsolationPolicy::strict().with_isolate_same_site_origins(false),
        "sensitive-off" => SiteIsolationPolicy::strict().with_isolate_sensitive_schemes(false),
        "opaque-off" => SiteIsolationPolicy::strict().with_isolate_opaque_origins(false),
        other => return Err(format!("unknown policy {other:?}")),
    })
}

fn check_placement_join(row: &Row, out: &mut ScenarioOutcome) {
    match placement_join_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// c105: `policy|source|target|scope|ops|op` → a real capability-transfer
/// decision across a navigation (process boundary checked before the token).
pub fn placement_transfer_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 6 {
        return Err("placement-transfer input needs policy|source|target|scope|ops|op".to_string());
    }
    let policy = parse_placement_policy(spec[0])?;
    let source = placement_site(spec[1])?;
    let target = placement_site(spec[2])?;
    let scope = parse_scope_arg(spec[3])?;
    let ops = parse_ops_arg(spec[4])?;
    let op = parse_operation(spec[5]).ok_or_else(|| format!("bad operation {:?}", spec[5]))?;
    let mut checker = CapabilityChecker::new();
    checker.grant(Capability::new(7, scope, &ops));
    let decision = policy.check_capability_transfer(&checker, 7, &source, &target, op);
    Ok(format!("transfer={decision:?}"))
}

fn check_placement_transfer(row: &Row, out: &mut ScenarioOutcome) {
    match placement_transfer_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn gpu_quad_kind(kind: &GpuQuadKind) -> &'static str {
    match kind {
        GpuQuadKind::Solid => "Solid",
        GpuQuadKind::Image => "Image",
        GpuQuadKind::Text { .. } => "Text",
        GpuQuadKind::Gradient { .. } => "Gradient",
        GpuQuadKind::Shadow { .. } => "Shadow",
        GpuQuadKind::GroupBegin { .. } => "GroupBegin",
        GpuQuadKind::GroupEnd { .. } => "GroupEnd",
        GpuQuadKind::GroupComposite { .. } => "GroupComposite",
    }
}

/// c106: `WxH|command;command;...` → real display-list → GPU-quad lowering.
/// Commands: `fill=`, `border=`, `clip=`, `unclip`, `layer=`, `unlayer`,
/// `transform=`, `untransform`, `text=`, `gradient=`, `shadow=`.
pub fn gpu_quad_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 2 {
        return Err("quad input needs WxH|commands".to_string());
    }
    let (w, h) = spec[0]
        .split_once('x')
        .ok_or_else(|| format!("bad surface size {:?}", spec[0]))?;
    let width = w
        .trim()
        .parse::<u32>()
        .map_err(|e| format!("bad width: {e}"))?;
    let height = h
        .trim()
        .parse::<u32>()
        .map_err(|e| format!("bad height: {e}"))?;

    let mut list = DisplayList::new();
    for raw in spec[1].split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (cmd, args) = raw
            .split_once('=')
            .map(|(c, a)| (c.trim(), Some(a.trim())))
            .unwrap_or((raw, None));
        match cmd {
            "unclip" => list.push(DisplayCommand::PopClip),
            "unlayer" => list.push(DisplayCommand::PopLayer),
            "untransform" => list.push(DisplayCommand::PopTransform),
            "clip" | "fill" | "border" | "layer" | "transform" | "text" | "gradient" | "shadow" => {
                let args = args.ok_or_else(|| format!("{cmd} needs arguments"))?;
                let f: Vec<f32> = args
                    .split(',')
                    .map(|v| {
                        v.trim()
                            .parse::<f32>()
                            .map_err(|e| format!("bad {cmd} argument {v:?}: {e}"))
                    })
                    .collect::<Result<_, _>>()?;
                match cmd {
                    "fill" => {
                        if f.len() != 8 {
                            return Err("fill needs x,y,w,h,r,g,b,a".to_string());
                        }
                        list.push(DisplayCommand::FillRect {
                            rect: Rect::new(f[0], f[1], f[2], f[3]),
                            color: Color {
                                r: f[4] as u8,
                                g: f[5] as u8,
                                b: f[6] as u8,
                                a: f[7] as u8,
                            },
                        });
                    }
                    "border" => {
                        if f.len() != 12 {
                            return Err("border needs x,y,w,h,r,g,b,a,t,r,b,l".to_string());
                        }
                        let color = Color {
                            r: f[4] as u8,
                            g: f[5] as u8,
                            b: f[6] as u8,
                            a: f[7] as u8,
                        };
                        list.push(DisplayCommand::DrawBorder {
                            rect: Rect::new(f[0], f[1], f[2], f[3]),
                            widths: EdgeF32 {
                                top: f[8],
                                right: f[9],
                                bottom: f[10],
                                left: f[11],
                            },
                            colors: BorderColors {
                                top: color,
                                right: color,
                                bottom: color,
                                left: color,
                            },
                        });
                    }
                    "clip" => {
                        if f.len() != 4 {
                            return Err("clip needs x,y,w,h".to_string());
                        }
                        list.push(DisplayCommand::PushClip {
                            rect: Rect::new(f[0], f[1], f[2], f[3]),
                        });
                    }
                    "layer" => {
                        if f.len() != 1 {
                            return Err("layer needs opacity".to_string());
                        }
                        list.push(DisplayCommand::PushLayer { opacity: f[0] });
                    }
                    "transform" => {
                        if f.len() != 2 {
                            return Err("transform needs dx,dy".to_string());
                        }
                        list.push(DisplayCommand::PushTransform {
                            transform: Transform::translate(f[0], f[1]),
                        });
                    }
                    "text" => {
                        if f.len() != 2 {
                            return Err("text needs x,y".to_string());
                        }
                        list.push(DisplayCommand::DrawText {
                            x: f[0],
                            y: f[1],
                            text: "gpu-skipped".to_string(),
                            font_size: 12.0,
                            color: Color {
                                r: 255,
                                g: 255,
                                b: 255,
                                a: 255,
                            },
                        });
                    }
                    "gradient" => {
                        if f.len() != 4 {
                            return Err("gradient needs x,y,w,h".to_string());
                        }
                        list.push(DisplayCommand::FillGradient {
                            rect: Rect::new(f[0], f[1], f[2], f[3]),
                            gradient: gudea_renderer::Gradient::Linear(
                                gudea_renderer::LinearGradient {
                                    start: (f[0], f[1]),
                                    end: (f[2], f[3]),
                                    stops: Vec::new(),
                                },
                            ),
                            opacity: 1.0,
                        });
                    }
                    "shadow" => {
                        if f.len() != 6 {
                            return Err("shadow needs x,y,w,h,dx,dy".to_string());
                        }
                        list.push(DisplayCommand::DrawShadow {
                            rect: Rect::new(f[0], f[1], f[2], f[3]),
                            offset: (f[4], f[5]),
                            blur: 0.0,
                            spread: 0.0,
                            color: Color {
                                r: 0,
                                g: 0,
                                b: 0,
                                a: 255,
                            },
                        });
                    }
                    _ => unreachable!(),
                }
            }
            other => return Err(format!("unknown quad command {other:?}")),
        }
    }

    let quads = translate_to_quads(&list, width, height);
    let rendered: Vec<String> = quads
        .iter()
        .map(|q| {
            let r = q.rect;
            let scissor = q
                .scissor
                .map(|s| format!("{},{}, {},{}", s.x, s.y, s.width, s.height))
                .unwrap_or_else(|| "none".to_string());
            format!(
                "{}/{}/{}/{}/{}/{}/{}/{}",
                gpu_quad_kind(&q.kind),
                format_f32(r.x),
                format_f32(r.y),
                format_f32(r.width),
                format_f32(r.height),
                format_color(q.color),
                format_f32(q.alpha),
                scissor
            )
        })
        .collect();
    Ok(format!(
        "count={};quads={}",
        quads.len(),
        rendered.join(";")
    ))
}

fn check_quad_translate(row: &Row, out: &mut ScenarioOutcome) {
    match gpu_quad_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// c107: `script|pumps` → real `MessageChannel` port state and FIFO delivery.
/// The script runs against a real `WebRuntime` with `WorkerScheduler` bindings;
/// only `pump_messages()` moves queued port messages to `onmessage` handlers.
pub fn message_port_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').collect();
    if spec.len() != 2 {
        return Err("message-port input needs script|pumps".to_string());
    }
    let pumps = spec[1]
        .trim()
        .parse::<usize>()
        .map_err(|e| format!("bad pump count: {e}"))?;
    let scheduler = WorkerScheduler::new();
    let mut runtime = WebRuntime::new();
    scheduler.install(&mut runtime);
    runtime
        .eval(spec[0].trim())
        .map_err(|e| format!("eval: {e:?}"))?;
    let count = scheduler.port_count();
    let peer = format!("{:?}", scheduler.port_peer(0));
    let started = format!(
        "{}/{}",
        scheduler.port_started(0),
        scheduler.port_started(1)
    );
    let before = format!(
        "{}/{}",
        scheduler.port_pending(0),
        scheduler.port_pending(1)
    );
    let mut delivered = Vec::new();
    for _ in 0..pumps {
        delivered.push(scheduler.pump_messages().to_string());
    }
    let after = format!(
        "{}/{}",
        scheduler.port_pending(0),
        scheduler.port_pending(1)
    );
    Ok(format!(
        "count={count};peer={peer};started={started};before={before};pumps={};after={after};console={}",
        if delivered.is_empty() {
            "-".to_string()
        } else {
            delivered.join(",")
        },
        console_digest(&runtime.console())
    ))
}

fn check_message_port(row: &Row, out: &mut ScenarioOutcome) {
    match message_port_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn parse_break_token(token: &str) -> Result<(BreakValue, BreakValue, BreakValue), String> {
    let mut before = BreakValue::Auto;
    let mut after = BreakValue::Auto;
    let mut inside = BreakValue::Auto;
    for part in token.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        let value = match part {
            "ba" => BreakValue::Always,
            "bp" => BreakValue::Page,
            "bl" => BreakValue::Left,
            "br" => BreakValue::Right,
            "aa" => BreakValue::Always,
            "ap" => BreakValue::Page,
            "al" => BreakValue::Left,
            "ar" => BreakValue::Right,
            "ia" => BreakValue::Avoid,
            "n" => BreakValue::Auto,
            other => return Err(format!("unknown break token {other:?}")),
        };
        match part.chars().next() {
            Some('b') => before = value,
            Some('a') => after = value,
            Some('i') => inside = value,
            // `n` (no break) leaves every slot at its Auto default.
            Some('n') => {}
            _ => return Err(format!("unknown break token {part:?}")),
        }
    }
    Ok((before, after, inside))
}

/// c108: `pageWxpageH|h,h,...|break,...` → real `gudea_layout::paginate`
/// output geometry: page count, one-based numbers, blank flags, source bands
/// and the number of box fragments placed on each page.
pub fn pagination_digest(input: &str) -> Result<String, String> {
    let spec: Vec<&str> = input.split('|').map(str::trim).collect();
    if spec.len() != 3 {
        return Err("pagination input needs pageWxpageH|heights|breaks".to_string());
    }
    let (pw, ph) = spec[0]
        .split_once('x')
        .ok_or_else(|| format!("bad page size {:?}", spec[0]))?;
    let page_w = pw
        .trim()
        .parse::<f32>()
        .map_err(|e| format!("bad page width: {e}"))?;
    let page_h = ph
        .trim()
        .parse::<f32>()
        .map_err(|e| format!("bad page height: {e}"))?;
    let heights: Vec<f32> = spec[1]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<f32>()
                .map_err(|e| format!("bad height {s:?}: {e}"))
        })
        .collect::<Result<_, _>>()?;
    let breaks: Vec<&str> = spec[2]
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if heights.is_empty() || breaks.len() != heights.len() {
        return Err("pagination needs one break token per height".to_string());
    }

    let mut doc = Document::new();
    let root = doc.create_element("r");
    doc.append_child(doc.root(), root).unwrap();
    let container = doc.create_element("c");
    doc.append_child(root, container).unwrap();
    let kids: Vec<_> = (0..heights.len())
        .map(|_| {
            let id = doc.create_element("i");
            doc.append_child(container, id).unwrap();
            id
        })
        .collect();

    let mut styles = StyleMap::new();
    let root_style = ComputedStyle {
        display: DisplayMode::Block,
        width: SizeValue::Px(page_w),
        ..Default::default()
    };
    styles.insert(root, root_style);
    let container_style = ComputedStyle {
        display: DisplayMode::Block,
        width: SizeValue::Px(page_w),
        ..Default::default()
    };
    styles.insert(container, container_style);
    for (index, (&id, &height)) in kids.iter().zip(heights.iter()).enumerate() {
        let (before, after, inside) = parse_break_token(breaks[index])?;
        let style = ComputedStyle {
            display: DisplayMode::Block,
            width: SizeValue::Px(page_w),
            height: SizeValue::Px(height),
            break_before: before,
            break_after: after,
            break_inside: inside,
            ..Default::default()
        };
        styles.insert(id, style);
    }
    let layout = match layout_document(
        &doc,
        container,
        &styles,
        &FixedWidthMeasurer::new(),
        page_w,
        page_h * 100.0,
    ) {
        Some(v) => v,
        None => return Err("layout returned None".to_string()),
    };
    let pages = paginate(&layout, page_w, page_h);
    let rendered: Vec<String> = pages
        .iter()
        .map(|p| {
            format!(
                "{}/{}/{}/{}-{}",
                p.number,
                p.blank,
                p.boxes.len(),
                format_f32(p.band.0),
                format_f32(p.band.1)
            )
        })
        .collect();
    Ok(format!(
        "pages={};pages_data={}",
        pages.len(),
        rendered.join(";")
    ))
}

fn check_pagination_geometry(row: &Row, out: &mut ScenarioOutcome) {
    match pagination_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn namespace_label(ns: Namespace) -> &'static str {
    match ns {
        Namespace::Html => "html",
        Namespace::Svg => "svg",
        Namespace::MathMl => "mathml",
    }
}

/// c109: `html` → the element tree with each element's namespace and its
/// stored (case-adjusted) tag name, from a real `gudea_html::parse`.
pub fn foreign_tree_digest(html: &str) -> String {
    fn walk(doc: &Document, id: gudea_dom::NodeId, depth: usize, out: &mut Vec<String>) {
        if let Some(NodeData::Element { tag_name, .. }) = doc.data(id) {
            out.push(format!(
                "{}:{}:{}",
                depth,
                tag_name,
                namespace_label(doc.namespace(id))
            ));
        }
        for &child in doc.children(id) {
            walk(doc, child, depth + 1, out);
        }
    }
    let doc = parse_html(html).document;
    let mut out = Vec::new();
    walk(&doc, doc.root(), 0, &mut out);
    if out.is_empty() {
        "-".to_string()
    } else {
        out.join(";")
    }
}

fn check_foreign_tree(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, foreign_tree_digest(row.input.trim()));
}

/// c110: `html` → the accessibility tree from a real `gudea_a11y::build_tree`
/// (DOM-only, layout `None`): one `role/name/description/state-flags` entry
/// per AX node in `tree.nodes()` preorder, joined by `;`. Roles use the
/// `Debug` spelling (`Heading(2)`, `Button`, …); state flags are the set
/// letters `f` focusable, `c` checked, `d` disabled, `e` expanded, `h`
/// hidden, `r` required, `p` pressed (empty when none).
pub fn a11y_role_digest(html: &str) -> String {
    use gudea_a11y::{build_tree, AxRole};
    let doc = parse_html(html).document;
    let tree = build_tree(&doc, None);
    let rendered: Vec<String> = tree
        .nodes()
        .iter()
        .map(|node| {
            let state = &node.state;
            let mut flags = String::new();
            if state.focusable {
                flags.push('f');
            }
            if state.checked {
                flags.push('c');
            }
            if state.disabled {
                flags.push('d');
            }
            if state.expanded {
                flags.push('e');
            }
            if state.hidden {
                flags.push('h');
            }
            if state.required {
                flags.push('r');
            }
            if state.pressed {
                flags.push('p');
            }
            let role = match node.role {
                AxRole::Heading(level) => format!("Heading({level})"),
                other => format!("{other:?}"),
            };
            format!("{}/{}/{}/{}", role, node.name, node.description, flags,)
        })
        .collect();
    if rendered.is_empty() {
        "-".to_string()
    } else {
        rendered.join(";")
    }
}

fn check_a11y_role(row: &Row, out: &mut ScenarioOutcome) {
    assert_row(row, out, a11y_role_digest(row.input.trim()));
}

// ---------------------------------------------------------------------------
// c112-c114 — Wave 19-22 surface: the canvas 2D recording / raster-replay
// subset in `gudea-webapi`, the browser's end-to-end `<canvas>` page blit, and
// `gudea-platform`'s process-launch shaping. Every digest below is produced by
// calling the real public API (real JS evaluation, real layout/raster, real
// `ProcessConfig`/`ChildSpec` data); nothing is mocked or echoed.
// ---------------------------------------------------------------------------

/// A deterministic float rendering for digests (`2`, `1.5`, `-0.25`).
fn format_f64(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Expands the DSL's textual escapes (`\0`, `\n`, `\t`, `\s`, `\\`) into real
/// characters, so a corpus row can express a NUL-bearing argument, a path, or
/// a space-padded value without embedding a control byte in Markdown (`\s` is
/// needed because the row parser trims field ends).
fn unescape_dsl(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('0') => out.push('\0'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Quotes a value as a JS single-quoted string literal.
fn js_single_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            other => out.push(other),
        }
    }
    out.push('\'');
    out
}

/// The inverse of [`unescape_dsl`]: renders control characters (and the escape
/// character itself) back into printable DSL text, so a digest never embeds a
/// raw NUL/newline that a corpus row could not express.
fn escape_dsl(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

/// Builds the `html > body > canvas#c` document the canvas modes paint into.
/// Returns the runtime and the canvas node id.
fn canvas_fixture() -> (WebRuntime, NodeId) {
    let rt = WebRuntime::new();
    let id = {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).expect("append html");
        let body = doc.create_element("body");
        doc.append_child(html, body).expect("append body");
        let canvas = doc.create_element("canvas");
        doc.set_attribute(canvas, "id", "c").expect("set canvas id");
        doc.append_child(body, canvas).expect("append canvas");
        canvas
    };
    (rt, id)
}

/// Evaluates `src` and returns its JS string form.
fn eval_string(rt: &mut WebRuntime, src: &str) -> Result<String, String> {
    let value = rt
        .eval(src)
        .map_err(|e| format!("eval {src:?} failed: {:?}", e.kind))?;
    value
        .to_js_string()
        .map_err(|e| format!("eval {src:?} is not stringifiable: {:?}", e.kind))
}

/// One step of a canvas op script.
enum CanvasStep {
    Style(String),
    Fill([f64; 4]),
    Clear([f64; 4]),
    Save,
    Restore,
}

fn canvas_dim(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s
        .trim()
        .split_once('x')
        .ok_or_else(|| format!("canvas size {s:?} must be WxH"))?;
    let parse = |label: &str, raw: &str| {
        raw.trim()
            .parse::<u32>()
            .map_err(|e| format!("bad canvas {label} {raw:?}: {e}"))
    };
    Ok((parse("width", w)?, parse("height", h)?))
}

fn canvas_num(raw: &str) -> Result<f64, String> {
    let v = raw
        .trim()
        .parse::<f64>()
        .map_err(|e| format!("bad canvas number {raw:?}: {e}"))?;
    if !v.is_finite() {
        return Err(format!("canvas number {raw:?} must be finite"));
    }
    Ok(v)
}

fn canvas_rect(s: &str, step: &str) -> Result<[f64; 4], String> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return Err(format!("{step} needs x,y,w,h, got {s:?}"));
    }
    let mut out = [0.0; 4];
    for (slot, raw) in out.iter_mut().zip(parts) {
        *slot = canvas_num(raw)?;
    }
    Ok(out)
}

/// Parses `WxH|style=<fillStyle>|fill=<x,y,w,h>|clear=<x,y,w,h>|save|restore`.
fn parse_canvas_steps(input: &str) -> Result<(u32, u32, Vec<CanvasStep>), String> {
    let mut parts = input.split('|');
    let size = parts
        .next()
        .ok_or_else(|| "empty canvas input".to_string())?;
    let (w, h) = canvas_dim(size)?;
    let mut steps = Vec::new();
    for raw in parts {
        let step = raw.trim();
        if step.is_empty() {
            continue;
        }
        if let Some(value) = step.strip_prefix("style=") {
            steps.push(CanvasStep::Style(value.to_string()));
        } else if let Some(value) = step.strip_prefix("fill=") {
            steps.push(CanvasStep::Fill(canvas_rect(value, "fill")?));
        } else if let Some(value) = step.strip_prefix("clear=") {
            steps.push(CanvasStep::Clear(canvas_rect(value, "clear")?));
        } else if step == "save" {
            steps.push(CanvasStep::Save);
        } else if step == "restore" {
            steps.push(CanvasStep::Restore);
        } else {
            return Err(format!("unknown canvas step {step:?}"));
        }
    }
    Ok((w, h, steps))
}

/// The real JS source that drives the canvas: size it, take its 2d context,
/// then issue the recorded ops in order.
fn canvas_script(w: u32, h: u32, steps: &[CanvasStep]) -> String {
    let mut src = format!(
        "var c = document.getElementById('c'); c.width = {w}; c.height = {h}; \
         var ctx = c.getContext('2d');"
    );
    for step in steps {
        match step {
            CanvasStep::Style(value) => {
                src.push_str("ctx.fillStyle = ");
                src.push_str(&js_single_quoted(value));
                src.push(';');
            }
            CanvasStep::Fill([x, y, width, height]) => src.push_str(&format!(
                "ctx.fillRect({},{},{},{});",
                format_f64(*x),
                format_f64(*y),
                format_f64(*width),
                format_f64(*height)
            )),
            CanvasStep::Clear([x, y, width, height]) => src.push_str(&format!(
                "ctx.clearRect({},{},{},{});",
                format_f64(*x),
                format_f64(*y),
                format_f64(*width),
                format_f64(*height)
            )),
            CanvasStep::Save => src.push_str("ctx.save();"),
            CanvasStep::Restore => src.push_str("ctx.restore();"),
        }
    }
    src
}

/// Paints a `WxH|steps` script into a fresh runtime canvas.
fn paint_canvas(input: &str) -> Result<(WebRuntime, NodeId, u32, u32), String> {
    let (w, h, steps) = parse_canvas_steps(input)?;
    let (mut rt, id) = canvas_fixture();
    rt.eval(&canvas_script(w, h, &steps))
        .map_err(|e| format!("canvas script failed: {:?}", e.kind))?;
    Ok((rt, id, w, h))
}

/// `style|style|...` → the engine's own serialization of `ctx.fillStyle` after
/// each assignment, plus the initial value read before any assignment. Invalid
/// assignments are ignored by the engine, so the previous value is reported
/// again (that repetition is the observable "ignored" behavior).
pub fn canvas_fill_style_digest(input: &str) -> Result<String, String> {
    let (mut rt, _id) = canvas_fixture();
    rt.eval("var ctx = document.getElementById('c').getContext('2d');")
        .map_err(|e| format!("getContext failed: {:?}", e.kind))?;
    let initial = eval_string(&mut rt, "ctx.fillStyle")?;
    let mut after = Vec::new();
    for raw in input.split('|') {
        let value = raw.trim();
        if value.is_empty() {
            continue;
        }
        rt.eval(&format!(
            "ctx.fillStyle = {};",
            js_single_quoted(&unescape_dsl(value))
        ))
        .map_err(|e| format!("fillStyle assignment {value:?} failed: {:?}", e.kind))?;
        after.push(eval_string(&mut rt, "ctx.fillStyle")?);
    }
    if after.is_empty() {
        return Err("canvas-fill-style input needs at least one assignment".to_string());
    }
    Ok(format!("initial={initial};after={}", after.join(",")))
}

fn check_canvas_fill_style(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_fill_style_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `WxH|steps` → the recorded op list the engine's `canvas_ops_for_test` seam
/// reports: canvas size, op count and one `Op(args)` entry per recorded op
/// (a `FillRect` carries the paint style captured at fill time, rendered with
/// its derived `Debug` form — `Color("#ff0000")` for a solid serialized color).
pub fn canvas_op_digest(input: &str) -> Result<String, String> {
    let (rt, id, w, h) = paint_canvas(input)?;
    let ops = rt.canvas_ops_for_test(id);
    let rendered: Vec<String> = ops
        .iter()
        .map(|op| match op {
            CanvasOp::FillRect {
                x,
                y,
                width,
                height,
                fill_style,
                ..
            } => format!(
                "FillRect({},{},{},{},{fill_style:?})",
                format_f64(*x),
                format_f64(*y),
                format_f64(*width),
                format_f64(*height)
            ),
            CanvasOp::ClearRect {
                x,
                y,
                width,
                height,
                ..
            } => format!(
                "ClearRect({},{},{},{})",
                format_f64(*x),
                format_f64(*y),
                format_f64(*width),
                format_f64(*height)
            ),
            CanvasOp::Save => "Save".to_string(),
            CanvasOp::Restore => "Restore".to_string(),
            other => format!("{other:?}"),
        })
        .collect();
    Ok(format!(
        "w={w};h={h};ops={};{}",
        ops.len(),
        if rendered.is_empty() {
            "-".to_string()
        } else {
            rendered.join(";")
        }
    ))
}

fn check_canvas_op(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_op_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// Parses a `x,y;x,y` probe list.
fn canvas_probes(s: &str) -> Result<Vec<(u32, u32)>, String> {
    let mut out = Vec::new();
    for raw in s.split(';') {
        let probe = raw.trim();
        if probe.is_empty() {
            continue;
        }
        let (x, y) = probe
            .split_once(',')
            .ok_or_else(|| format!("canvas probe {probe:?} needs x,y"))?;
        let parse = |label: &str, raw: &str| {
            raw.trim()
                .parse::<u32>()
                .map_err(|e| format!("bad canvas probe {label} {raw:?}: {e}"))
        };
        out.push((parse("x", x)?, parse("y", y)?));
    }
    Ok(out)
}

/// `WxH|steps|at=x,y;x,y` → the raster-replayed RGBA buffer's dimensions plus
/// the exact straight-RGBA pixel at each requested coordinate (`oob` when the
/// probe is outside the backing store). `raster=None` means the engine refused
/// to allocate the backing store.
pub fn canvas_pixel_digest(input: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = input.split('|').collect();
    let probes = match parts.last().and_then(|s| s.trim().strip_prefix("at=")) {
        Some(list) => {
            let parsed = canvas_probes(list)?;
            parts.pop();
            parsed
        }
        None => Vec::new(),
    };
    let (rt, id, _w, _h) = paint_canvas(&parts.join("|"))?;
    let mut out = String::new();
    match rt.canvas_rgba_for_test(id) {
        None => out.push_str("raster=None"),
        Some((w, h, buf)) => {
            out.push_str(&format!("raster={w}x{h}"));
            for (x, y) in probes {
                if x >= w || y >= h {
                    out.push_str(&format!(";({x},{y})=oob"));
                    continue;
                }
                let i = (((y * w) + x) * 4) as usize;
                out.push_str(&format!(
                    ";({x},{y})={},{},{},{}",
                    buf[i],
                    buf[i + 1],
                    buf[i + 2],
                    buf[i + 3]
                ));
            }
        }
    }
    Ok(out)
}

fn check_canvas_pixel(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_pixel_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn canvas_get_args(s: &str) -> Result<[i64; 4], String> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return Err(format!("getImageData needs x,y,w,h, got {s:?}"));
    }
    let mut out = [0i64; 4];
    for (slot, raw) in out.iter_mut().zip(parts) {
        *slot = raw
            .trim()
            .parse::<i64>()
            .map_err(|e| format!("bad getImageData argument {raw:?}: {e}"))?;
    }
    Ok(out)
}

/// `WxH|steps|get=x,y,w,h` → `dims`/`len` of the `ImageData` the real engine
/// returns plus every returned channel value, or `ERROR:<kind>` when the call
/// throws (zero width or height).
pub fn canvas_image_data_digest(input: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = input.split('|').collect();
    let get = parts
        .last()
        .and_then(|s| s.trim().strip_prefix("get="))
        .ok_or_else(|| "canvas-image-data input needs a final get=x,y,w,h segment".to_string())?
        .to_string();
    parts.pop();
    let args = canvas_get_args(&get)?;
    let (mut rt, _id, _w, _h) = paint_canvas(&parts.join("|"))?;
    let setup = format!(
        "var d = ctx.getImageData({},{},{},{});",
        args[0], args[1], args[2], args[3]
    );
    if let Err(e) = rt.eval(&setup) {
        return Ok(format!("ERROR:{:?}", e.kind));
    }
    let dims = eval_string(&mut rt, "d.width + 'x' + d.height")?;
    let len = eval_string(&mut rt, "d.data.length")?;
    let count: usize = len
        .parse()
        .map_err(|e| format!("getImageData data length {len:?}: {e}"))?;
    if !count.is_multiple_of(4) {
        return Err(format!(
            "getImageData data length {count} is not a multiple of 4"
        ));
    }
    let mut expr = String::from("''");
    for pixel in 0..count / 4 {
        let base = pixel * 4;
        if pixel > 0 {
            expr.push_str(" + ';'");
        }
        for channel in 0..4 {
            if channel > 0 {
                expr.push_str(" + ','");
            }
            expr.push_str(&format!(" + d.data[{}]", base + channel));
        }
    }
    let data = eval_string(&mut rt, &expr)?;
    Ok(format!("dims={dims};len={len};data={data}"))
}

fn check_canvas_image_data(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_image_data_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// `WxH|steps` → the real `toDataURL()` payload: MIME prefix, PNG byte length,
/// the 8 PNG magic bytes, the IHDR dimensions read out of the encoded PNG, and
/// the first pixel after decoding that PNG back with the real decoder.
pub fn canvas_data_url_digest(input: &str) -> Result<String, String> {
    let (mut rt, _id, _w, _h) = paint_canvas(input)?;
    let url = eval_string(&mut rt, "document.getElementById('c').toDataURL()")?;
    let encoded = url
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(|| format!("toDataURL returned an unexpected URL: {url:?}"))?;
    let png = gudea_network::websocket::base64_decode(encoded)
        .map_err(|e| format!("base64 decode of the toDataURL payload failed: {e:?}"))?;
    let magic: String = png.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let be_u32 = |range: std::ops::Range<usize>| -> Option<u32> {
        png.get(range)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_be_bytes)
    };
    let ihdr = match (be_u32(16..20), be_u32(20..24)) {
        (Some(w), Some(h)) => format!("{w}x{h}"),
        _ => "-".to_string(),
    };
    let decoded = decode_image(&png).map_err(|e| format!("PNG decode: {e}"))?;
    let image = decoded.image();
    let first = match image.as_raw().get(0..4) {
        Some(px) => format!("{},{},{},{}", px[0], px[1], px[2], px[3]),
        None => "-".to_string(),
    };
    Ok(format!(
        "prefix=data:image/png;base64;bytes={};magic={};ihdr={};decoded={}x{};px0={}",
        png.len(),
        magic,
        ihdr,
        decoded.width,
        decoded.height,
        first
    ))
}

fn check_canvas_data_url(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_data_url_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

/// First replaced-image box in preorder. A `<canvas>` is laid out as a replaced
/// `BoxKind::Image` box, so on a page with no `<img>` element this is the
/// canvas's own box.
fn first_image_box(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == BoxKind::Image {
        return Some(b);
    }
    b.children.iter().find_map(first_image_box)
}

fn page_pixel(pixels: &[u8], w: usize, h: usize, x: i64, y: i64) -> String {
    if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
        return "oob".to_string();
    }
    let i = ((y as usize) * w + x as usize) * 4;
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        pixels[i],
        pixels[i + 1],
        pixels[i + 2],
        pixels[i + 3]
    )
}

/// `<viewportWidth>|<html>` → end-to-end page render through
/// `gudea_browser::render_html_source`: raster/content sizes, the full
/// distinct-`rgba` color histogram of the page raster (`<hex>/<pixel count>`,
/// sorted), the laid-out canvas border box, and the exact page pixel color at
/// three coordinates derived from that real box (top-left inset, center,
/// bottom-right inset). Coordinates are absolute page pixels.
pub fn canvas_blit_digest(input: &str) -> Result<String, String> {
    let (width, html) = input
        .split_once('|')
        .ok_or_else(|| "canvas-blit input needs <viewportWidth>|<html>".to_string())?;
    let width = width
        .trim()
        .parse::<u32>()
        .map_err(|e| format!("bad viewport width {width:?}: {e}"))?;
    let page = render_html_source(html.trim(), width)
        .map_err(|e| format!("render_html_source failed: {e:?}"))?;
    let raster_w = page.canvas.width();
    let raster_h = page.canvas.height();
    let pixels = page.canvas.pixels();
    let mut histogram: BTreeMap<u32, usize> = BTreeMap::new();
    for px in pixels.as_chunks::<4>().0.iter() {
        let key = (u32::from(px[0]) << 24)
            | (u32::from(px[1]) << 16)
            | (u32::from(px[2]) << 8)
            | u32::from(px[3]);
        *histogram.entry(key).or_insert(0) += 1;
    }
    let colors: Vec<String> = histogram
        .iter()
        .map(|(rgba, count)| format!("{rgba:08x}/{count}"))
        .collect();
    let layout = page
        .layout
        .as_ref()
        .ok_or_else(|| "render produced no layout tree".to_string())?;
    let canvas_box = first_image_box(&layout.root)
        .ok_or_else(|| "no replaced-image box (canvas) in the layout tree".to_string())?;
    let b = &canvas_box.border_box;
    let left = i64::from(b.x as i32);
    let top = i64::from(b.y as i32);
    let right = left + i64::from(b.width as i32);
    let bottom = top + i64::from(b.height as i32);
    let probes = [
        (left + 1, top + 1),
        ((left + right) / 2, (top + bottom) / 2),
        (right - 2, bottom - 2),
    ];
    let mut out = format!(
        "viewport={width};raster={raster_w}x{raster_h};content={}x{};box={},{},{},{};colors={}",
        page.content_width,
        page.content_height,
        format_f64(f64::from(b.x)),
        format_f64(f64::from(b.y)),
        format_f64(f64::from(b.width)),
        format_f64(f64::from(b.height)),
        colors.join(",")
    );
    for (x, y) in probes {
        out.push_str(&format!(
            ";at=({x},{y}):{}",
            page_pixel(pixels, raster_w, raster_h, x, y)
        ));
    }
    Ok(out)
}

fn check_canvas_blit(row: &Row, out: &mut ScenarioOutcome) {
    match canvas_blit_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}

fn platform_from(s: &str) -> Result<Platform, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "linux" => Ok(Platform::Linux),
        "windows" => Ok(Platform::Windows),
        "macos" | "darwin" | "osx" => Ok(Platform::MacOS),
        other => Err(format!("unknown platform {other:?} (linux|windows|macos)")),
    }
}

fn env_policy_label(policy: &EnvPolicy) -> String {
    match policy {
        EnvPolicy::Empty => "Empty".to_string(),
        EnvPolicy::InheritAll => "InheritAll".to_string(),
        EnvPolicy::AllowList(_) => {
            let keys: Vec<&str> = policy.keys().collect();
            if keys.is_empty() {
                "AllowList[]".to_string()
            } else {
                format!("AllowList[{}]", keys.join(","))
            }
        }
    }
}

fn limits_label(limits: &ResourceLimits) -> String {
    let part = |label: &str, value: Option<u64>| match value {
        Some(v) => format!("{label}={v}"),
        None => format!("{label}=-"),
    };
    format!(
        "{},{},{},{},{}",
        part("mem", limits.max_memory_bytes()),
        part("as", limits.max_address_space_bytes()),
        part("cpu", limits.max_cpu_seconds()),
        part("files", limits.max_open_files()),
        part("procs", limits.max_process_count().map(u64::from)),
    )
}

fn plan_label(plan: &SandboxPlan) -> String {
    format!(
        "{}:{}",
        plan.platform().as_str(),
        if plan.is_enforced() {
            "enforced"
        } else {
            "planned-not-applied"
        }
    )
}

fn path_label(path: Option<&PathBuf>) -> String {
    match path {
        Some(p) => escape_dsl(&p.to_string_lossy()),
        None => "none".to_string(),
    }
}

/// `empty` | `inherit` | `allow` | `allow:K1,K2,...`.
fn parse_env_policy(spec: &str) -> Result<EnvPolicy, String> {
    let spec = spec.trim();
    if spec.is_empty() || spec.eq_ignore_ascii_case("empty") {
        return Ok(EnvPolicy::Empty);
    }
    if spec.eq_ignore_ascii_case("inherit") {
        return Ok(EnvPolicy::InheritAll);
    }
    let list = match spec.strip_prefix("allow:") {
        Some(list) => Some(list),
        None if spec.eq_ignore_ascii_case("allow") => Some(""),
        None => None,
    };
    let Some(list) = list else {
        return Err(format!(
            "unknown env policy {spec:?} (empty|inherit|allow[:K1,K2])"
        ));
    };
    let mut policy = EnvPolicy::allow_list();
    for raw in list.split(',') {
        let key = raw.trim();
        if key.is_empty() {
            continue;
        }
        let key = unescape_dsl(key);
        policy
            .allow(key.clone())
            .map_err(|e| format!("env key {key:?} rejected: {e:?}"))?;
    }
    Ok(policy)
}

struct LaunchSpec {
    platform: Platform,
    argv: Vec<String>,
    env: EnvPolicy,
    working_dir: Option<PathBuf>,
}

/// `platform|argv|env|working-dir` — argv is `;`-separated or `-` for empty,
/// working-dir is `none` or a path; both use the DSL escapes.
fn parse_launch_spec(rest: &str) -> Result<LaunchSpec, String> {
    let parts: Vec<&str> = rest.split('|').collect();
    if parts.len() != 4 {
        return Err(format!(
            "launch-shaping config input needs <platform>|<argv>|<env>|<working-dir>, \
             got {} segment(s)",
            parts.len()
        ));
    }
    let argv = if parts[1].trim() == "-" || parts[1].trim().is_empty() {
        Vec::new()
    } else {
        parts[1]
            .split(';')
            .map(|arg| unescape_dsl(arg.trim()))
            .collect()
    };
    let working_dir = match parts[3].trim() {
        "none" | "-" => None,
        path => Some(PathBuf::from(unescape_dsl(path))),
    };
    Ok(LaunchSpec {
        platform: platform_from(parts[0])?,
        argv,
        env: parse_env_policy(parts[2])?,
        working_dir,
    })
}

fn config_from(spec: &LaunchSpec) -> Result<ProcessConfig, ProcessConfigError> {
    let config = ProcessConfig::new(spec.platform, &spec.argv)?.with_env(spec.env.clone());
    Ok(match &spec.working_dir {
        Some(dir) => config.with_working_dir(dir.clone()),
        None => config,
    })
}

/// `env|empty|inherit|allow[:...]` plus `+KEY` (attempt `allow`) and `?KEY`
/// (probe `allows`) tokens, comma-separated and applied in order. The digest
/// reports the resulting policy, every action's typed result, every probe's
/// visibility at that point, the stable key order and the final validation.
fn launch_env_digest(rest: &str) -> Result<String, String> {
    let mut policy = EnvPolicy::Empty;
    let mut actions: Vec<String> = Vec::new();
    let mut probes: Vec<String> = Vec::new();
    let mut base_seen = false;
    for raw in rest.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(key) = token.strip_prefix('+') {
            let key = unescape_dsl(key);
            match policy.allow(key.clone()) {
                Ok(()) => actions.push(format!("allow({key:?})=Ok")),
                Err(e) => actions.push(format!("allow({key:?})=Err({e:?})")),
            }
            continue;
        }
        if let Some(key) = token.strip_prefix('?') {
            let key = unescape_dsl(key);
            probes.push(format!("{key:?}={}", policy.allows(&key)));
            continue;
        }
        if base_seen {
            return Err(format!(
                "env spec declares more than one base policy ({token:?})"
            ));
        }
        policy = parse_env_policy(token)?;
        base_seen = true;
    }
    let keys: Vec<String> = policy.keys().map(|key| format!("{key:?}")).collect();
    let validate = match policy.validate() {
        Ok(()) => "Ok".to_string(),
        Err(e) => format!("Err({e:?})"),
    };
    Ok(format!(
        "policy={};steps={};probes={};keys={};validate={validate}",
        env_policy_label(&policy),
        if actions.is_empty() {
            "-".to_string()
        } else {
            actions.join(";")
        },
        if probes.is_empty() {
            "-".to_string()
        } else {
            probes.join(";")
        },
        if keys.is_empty() {
            "-".to_string()
        } else {
            keys.join(",")
        },
    ))
}

/// `config|platform|argv|env|working-dir` → the config's own data (argv, env
/// policy, working dir, limits, plan + enforcement status) and its validation
/// result. A construction error is reported as `new=Err(<typed error>)`.
fn launch_config_digest(rest: &str) -> Result<String, String> {
    let spec = parse_launch_spec(rest)?;
    let config = match ProcessConfig::new(spec.platform, &spec.argv) {
        Ok(config) => config,
        Err(e) => return Ok(format!("new=Err({e:?})")),
    };
    let config = match &spec.working_dir {
        Some(dir) => config.with_working_dir(dir.clone()),
        None => config,
    }
    .with_env(spec.env.clone());
    let validate = match config.validate() {
        Ok(()) => "Ok".to_string(),
        Err(e) => format!("Err({e:?})"),
    };
    Ok(format!(
        "new=Ok;argv={};env={};wd={};limits={};plan={};validate={validate}",
        if config.argv().is_empty() {
            "-".to_string()
        } else {
            config
                .argv()
                .iter()
                .map(|arg| escape_dsl(arg))
                .collect::<Vec<_>>()
                .join(",")
        },
        env_policy_label(config.env()),
        config
            .working_dir()
            .map_or_else(|| "none".to_string(), |p| escape_dsl(&p.to_string_lossy())),
        limits_label(config.limits()),
        plan_label(config.plan()),
    ))
}

fn launch_site() -> Result<SiteInstance, String> {
    let origin = Origin::parse("https://a.example/").map_err(|e| format!("origin parse: {e:?}"))?;
    Ok(SiteInstance::for_origin(origin))
}

/// `spec|platform|argv|env|working-dir` → a fresh `ChildSpec`'s deny-by-default
/// launch shaping alongside the same spec after `with_process_config` layered
/// the config's env/working dir/limits/plan onto it.
fn launch_spec_digest(rest: &str) -> Result<String, String> {
    let spec = parse_launch_spec(rest)?;
    let config = match config_from(&spec) {
        Ok(config) => config,
        Err(e) => return Ok(format!("config=Err({e:?})")),
    };
    let site = launch_site()?;
    let process_key = site.process_key().clone();
    let base = ChildSpec::new(
        PathBuf::from("gudea"),
        1,
        process_key,
        site,
        SandboxPlan::for_platform(Platform::Linux),
    );
    let defaults = format!(
        "env={};wd={};limits={};plan={};child_argv={}",
        env_policy_label(&base.env),
        path_label(base.working_dir.as_ref()),
        limits_label(&base.limits),
        plan_label(&base.plan),
        base.argv().join(" "),
    );
    Ok(match base.with_process_config(&config) {
        Err(e) => format!("defaults={defaults};applied=Err({e:?})"),
        Ok(applied) => format!(
            "defaults={defaults};applied_env={};applied_wd={};applied_limits={};\
             applied_plan={};applied_argv={}",
            env_policy_label(&applied.env),
            path_label(applied.working_dir.as_ref()),
            limits_label(&applied.limits),
            plan_label(&applied.plan),
            applied.argv().join(" "),
        ),
    })
}

/// `supervisor|platform|argv|env|working-dir` → the real `ProcessSupervisor`
/// path: install the config as the launch template (which validates it), then
/// spawn one child through the recording fake factory and report the shaping
/// that actually reached the spawn spec.
fn launch_supervisor_digest(rest: &str) -> Result<String, String> {
    let spec = parse_launch_spec(rest)?;
    let config = match config_from(&spec) {
        Ok(config) => config,
        Err(e) => return Ok(format!("config=Err({e:?})")),
    };
    let site = launch_site()?;
    let factory = Rc::new(RefCell::new(FakeChildFactory::new()));
    let mut supervisor = ProcessSupervisor::new(
        PathBuf::from("gudea"),
        Box::new(Rc::clone(&factory)),
        SiteIsolationPolicy::strict(),
        SupervisorOptions::default(),
    )
    .map_err(|e| format!("supervisor construction: {e:?}"))?;
    if let Err(e) = supervisor.set_process_template(Some(config)) {
        return Ok(format!(
            "template=rejected;err={e:?};spawned={}",
            factory.borrow().spawned_count()
        ));
    }
    let child_id = match supervisor.ensure_child(&site) {
        Ok(id) => id,
        Err(e) => {
            return Ok(format!(
                "template=accepted;spawn=Err({e:?});spawned={}",
                factory.borrow().spawned_count()
            ))
        }
    };
    let recorded = factory.borrow();
    let first = recorded
        .spawned_specs()
        .first()
        .ok_or_else(|| "the fake child factory recorded no spawn spec".to_string())?;
    Ok(format!(
        "template=accepted;spawned={};child_id={child_id};spawn_env={};spawn_wd={};\
         spawn_limits={};spawn_plan={};spawn_argv={}",
        recorded.spawned_count(),
        env_policy_label(&first.env),
        path_label(first.working_dir.as_ref()),
        limits_label(&first.limits),
        plan_label(&first.plan),
        first.argv().join(" "),
    ))
}

/// `launch-shaping` mode entry point. The first segment selects the aspect:
/// `env`, `config`, `spec` or `supervisor` (documented in c114's header).
pub fn launch_shaping_digest(input: &str) -> Result<String, String> {
    let (aspect, rest) = input.split_once('|').ok_or_else(|| {
        "launch-shaping input needs <aspect>|<args> (aspect: env, config, spec, supervisor)"
            .to_string()
    })?;
    match aspect.trim() {
        "env" => launch_env_digest(rest.trim()),
        "config" => launch_config_digest(rest.trim()),
        "spec" => launch_spec_digest(rest.trim()),
        "supervisor" => launch_supervisor_digest(rest.trim()),
        other => Err(format!("unknown launch-shaping aspect {other:?}")),
    }
}

fn check_launch_shaping(row: &Row, out: &mut ScenarioOutcome) {
    match launch_shaping_digest(row.input.trim()) {
        Ok(got) => assert_row(row, out, got),
        Err(e) => row_fail(row, out, e),
    }
}
