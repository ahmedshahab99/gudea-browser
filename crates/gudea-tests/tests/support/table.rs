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
use gudea_css::{parse_stylesheet, AtRuleBlock, Rule as CssRule};
use std::collections::HashMap;

use gudea_dom::{Document, FormData, NodeData};
use gudea_engine::media::matches_media_query_list;
use gudea_engine::style::StyleEngine;
use gudea_engine::style::{
    AlignItems, ComputedStyle, DisplayMode, FlexDirection, FlexWrap, Float, JustifyContent,
    SizeValue,
};
use gudea_engine::Viewport;
use gudea_font::{generic_preferences, FontBook};
use gudea_html::parse as parse_html;
use gudea_javascript::ast::{ExportDecl, Ident, ImportSpecifier, ModuleName, Stmt};
use gudea_javascript::module::ModuleGraph;
use gudea_javascript::{eval_program, parse_module, ProgramKind};
use gudea_layout::{layout_document, FixedWidthMeasurer, StyleMap, TextMeasurer};
use gudea_network::cache::store::StoredResponse;
use gudea_network::cache::{current_age, freshness_lifetime, lookup, parse_cache_control};
use gudea_network::fetch::{choose_initial_url, is_redirect, next_redirect, parse_url};
use gudea_network::http::Response;
use gudea_network::https_first::{self, Attempt, HttpsFirstMode};
use gudea_network::websocket::{
    decode_frame_with_policy, encode_client_frame, is_valid_close_code, parse_websocket_url,
    FixedMask, Frame, MaskPolicy, OpCode,
};
use gudea_privacy::{Request, ResourceType, RuleSet};
use gudea_security::capability::{
    Capability, CapabilityChecker, CheckResult, DenyReason, Operation, OriginScope,
};
use gudea_security::csp::{
    parse as parse_csp, CheckContext, Decision, ResourceSource, ResourceType as CspResourceType,
    ViolationReason,
};
use gudea_security::origin::{registrable_domain, same_origin, same_site, site_key, Origin};
use gudea_security::{OpaqueReason, SiteInstance, SiteIsolationPolicy};
use gudea_storage::downloads::Downloads;
use gudea_storage::webstorage::{StorageArea, WebStorage};
use gudea_webapi::Runtime as WebRuntime;

use super::allowlist::Allowlist;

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
        if t.starts_with("### ") {
            if let Some(b) = cur.take() {
                finish(b, kind, rel, &mut out);
            }
            cur = Some(Builder {
                name: t[4..].trim().trim_end_matches('#').trim().to_string(),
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
    let mut root_style = ComputedStyle::default();
    root_style.display = DisplayMode::Block;
    styles.insert(r, root_style);
    let mut flex_style = ComputedStyle::default();
    flex_style.display = DisplayMode::Flex;
    flex_style.width = container.0;
    flex_style.height = container.1;
    flex_style.flex_direction = opts.dir;
    flex_style.justify_content = opts.justify;
    flex_style.flex_wrap = opts.wrap;
    flex_style.align_items = opts.align;
    // The DSL's `gap=<main>,<cross>` is translated into CSS longhands:
    // in a row, column-gap is the main gap; in a column, row-gap is.
    let horizontal = matches!(opts.dir, FlexDirection::Row | FlexDirection::RowReverse);
    let (column_gap, row_gap) = if horizontal {
        (opts.gap_main, opts.gap_cross)
    } else {
        (opts.gap_cross, opts.gap_main)
    };
    flex_style.column_gap = SizeValue::Px(column_gap);
    flex_style.row_gap = SizeValue::Px(row_gap);
    styles.insert(f, flex_style);
    for (&id, &(w, h)) in kids.iter().zip(items.iter()) {
        let mut s = ComputedStyle::default();
        s.display = DisplayMode::Block;
        s.width = w;
        s.height = h;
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
    let mut root_style = ComputedStyle::default();
    root_style.display = DisplayMode::Block;
    styles.insert(root_box, root_style);
    let mut parent = ComputedStyle::default();
    parent.display = DisplayMode::Block;
    parent.width = container.0;
    parent.height = container.1;
    styles.insert(container_box, parent);
    for (index, (&id, &(width, height))) in kids.iter().zip(items.iter()).enumerate() {
        let mut style = ComputedStyle::default();
        // Non-floated siblings are inline-blocks: CSS floats shorten line
        // boxes, so block-level siblings are not expected to wrap beside a
        // float in this engine's documented subset.
        style.display = if floats[index] == Float::None {
            DisplayMode::InlineBlock
        } else {
            DisplayMode::Block
        };
        style.width = width;
        style.height = height;
        style.float = floats[index];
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
    let mut root_style = ComputedStyle::default();
    root_style.display = DisplayMode::Block;
    styles.insert(root, root_style);
    let mut table_style = ComputedStyle::default();
    table_style.display = DisplayMode::Table;
    table_style.width = container.0;
    table_style.height = container.1;
    styles.insert(table, table_style);
    let mut group_style = ComputedStyle::default();
    group_style.display = DisplayMode::TableRowGroup;
    styles.insert(tbody, group_style);
    let mut row_style = ComputedStyle::default();
    row_style.display = DisplayMode::TableRow;
    styles.insert(tr, row_style);
    for (&id, &w) in cells.iter().zip(widths.iter()) {
        let mut s = ComputedStyle::default();
        s.display = DisplayMode::TableCell;
        s.width = w;
        s.height = SizeValue::Px(20.0);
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
