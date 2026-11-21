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
use gudea_dom::Document;
use gudea_engine::media::matches_media_query_list;
use gudea_engine::style::StyleEngine;
use gudea_engine::style::{
    AlignItems, ComputedStyle, DisplayMode, FlexDirection, FlexWrap, Float, JustifyContent,
    SizeValue,
};
use gudea_engine::Viewport;
use gudea_javascript::eval_program;
use gudea_layout::{layout_document, FixedWidthMeasurer, StyleMap};
use gudea_network::cache::store::StoredResponse;
use gudea_network::cache::{current_age, freshness_lifetime, lookup, parse_cache_control};
use gudea_network::fetch::{choose_initial_url, is_redirect, next_redirect, parse_url};
use gudea_network::http::Response;
use gudea_network::https_first::{self, Attempt, HttpsFirstMode};
use gudea_privacy::{Request, ResourceType, RuleSet};
use gudea_security::capability::{
    Capability, CapabilityChecker, CheckResult, DenyReason, Operation, OriginScope,
};
use gudea_security::origin::{registrable_domain, same_origin, same_site, site_key, Origin};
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
