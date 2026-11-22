//! Harness/unit tests for the c79-c86 conformance family.
//!
//! Every test calls a real engine verifier through the shared table harness.
//! The `*_rejects_wrong_expected` tests are deliberate negative tests: a wrong
//! expected value must fail hard, never be tolerated or silently softened.

#![forbid(unsafe_code)]
#![allow(dead_code)]

mod support;

use support::allowlist::Allowlist;
use support::table::{
    computed_display_digest, computed_font_digest, download_transition_digest, extract_table_file,
    file_kind, form_controls_digest, form_data_digest, isolate_decision_digest, module_link_digest,
    module_parse_digest, run_table_file, storage_compartment_digest, text_measure_digest,
    ws_csp_digest, ws_frame_digest, ScenarioKind, Verification,
};

fn doc(kind: &str, body: &str) -> String {
    format!("# Inline\n\nScenario kind: {kind}\n\n{body}")
}

fn row_case(name: &str, mode: &str, input: &str, expected: &str) -> String {
    format!(
        "### {name}\nExpected result table:\n```text\n# name :: mode :: input :: expected\n{name} :: {mode} :: {input} :: {expected}\n```\nOracle: real engine call.\nStatus: Design complete\n"
    )
}

fn run(text: &str) -> support::table::TableRun {
    run_table_file(
        text,
        "conformance/scenarios/inline.md",
        &Allowlist::default(),
    )
}

fn expect_ok(name: &str, mode: &str, input: &str, expected: &str) {
    let r = run(&doc("js", &row_case(name, mode, input, expected)));
    assert!(r.failures.is_empty(), "{name}: {:?}", r.failures);
    assert_eq!(r.verified, 1, "{name} was not verified");
}

fn expect_hard_failure(name: &str, mode: &str, input: &str, expected: &str) {
    let r = run(&doc("js", &row_case(name, mode, input, expected)));
    assert_eq!(
        r.failures.len(),
        1,
        "{name}: expected exactly one hard failure"
    );
    assert!(
        r.failures[0].contains("differs"),
        "{name}: wrong failure shape: {:?}",
        r.failures[0]
    );
    assert_eq!(
        r.verified, 0,
        "{name} was counted verified despite a wrong oracle"
    );
}

// --- kind detection / extraction -------------------------------------------

#[test]
fn file_kind_detects_all_eight_wave_kinds() {
    let cases = [
        ("module-linking", ScenarioKind::ModuleLinking),
        ("table-geometry", ScenarioKind::TableGeometry),
        ("form-data", ScenarioKind::FormData),
        ("websocket", ScenarioKind::WebSocket),
        ("url-api", ScenarioKind::UrlApi),
        ("download", ScenarioKind::Download),
        ("site-isolation", ScenarioKind::SiteIsolation),
        ("text-font", ScenarioKind::TextFont),
    ];
    for (key, want) in cases {
        assert_eq!(
            file_kind(&format!("Scenario kind: {key}\n")),
            Some(want),
            "{key}"
        );
    }
}

#[test]
fn wave_kinds_have_stable_labels() {
    for kind in [
        ScenarioKind::ModuleLinking,
        ScenarioKind::TableGeometry,
        ScenarioKind::FormData,
        ScenarioKind::WebSocket,
        ScenarioKind::UrlApi,
        ScenarioKind::Download,
        ScenarioKind::SiteIsolation,
        ScenarioKind::TextFont,
    ] {
        assert!(!kind.label().is_empty());
        assert_eq!(
            file_kind(&format!("Scenario kind: {}\n", kind.label())),
            Some(kind)
        );
    }
}

#[test]
fn extraction_reads_wave_section_table_and_status() {
    let text = doc(
        "download",
        &row_case(
            "legal",
            "download-transition",
            "100;state,complete,state",
            "PROBE",
        ),
    );
    let scenarios = extract_table_file(&text, "inline.md", ScenarioKind::Download);
    assert_eq!(scenarios.len(), 1);
    assert_eq!(scenarios[0].name, "legal");
    assert_eq!(scenarios[0].rows.len(), 1);
    assert_eq!(scenarios[0].rows[0].mode, "download-transition");
    assert_eq!(scenarios[0].status, "Design complete");
    assert_eq!(scenarios[0].verification, Verification::Machine);
}

// --- real digest helpers (positive) ----------------------------------------

#[test]
fn module_parse_digest_reads_goal_and_clauses() {
    let got = module_parse_digest("import x from './m.js'; export default x;");
    assert!(got.starts_with("M("), "{got}");
    assert!(got.contains("import(./m.js:"), "{got}");
    assert!(got.contains("export-default"), "{got}");
}

#[test]
fn module_parse_digest_reports_syntax_error() {
    assert!(module_parse_digest("import x from ;").starts_with("ERROR:"));
}

#[test]
fn module_link_digest_reads_order_and_exports() {
    let got = module_link_digest(
        "main|main=import { v } from './dep.js'; export const out = v + 1;~./dep.js=export const v = 41;|out",
    )
    .unwrap();
    assert!(got.contains("count=2"), "{got}");
    assert!(got.contains("eval=ok"), "{got}");
    assert!(got.contains("out=42"), "{got}");
}

#[test]
fn module_link_digest_detects_cycle() {
    let got = module_link_digest(
        "./a.js|./a.js=import { b } from './b.js'; export const a = b;~./b.js=import { a } from './a.js'; export const b = 2;|a",
    )
    .unwrap();
    assert!(got.contains("cycles=./a.js>./b.js"), "{got}");
    assert!(got.contains("a=2"), "{got}");
}

#[test]
fn computed_display_digest_reads_table_display_values() {
    assert_eq!(
        computed_display_digest("tag=div;css=div { display: table }").unwrap(),
        "table"
    );
    assert_eq!(
        computed_display_digest("tag=td;css=td { display: table-cell }").unwrap(),
        "table-cell"
    );
}

#[test]
fn computed_display_digest_reads_ua_table_defaults() {
    assert_eq!(computed_display_digest("tag=table").unwrap(), "table");
    assert_eq!(computed_display_digest("tag=span").unwrap(), "inline");
}

#[test]
fn form_data_digest_collects_successful_controls() {
    let got = form_data_digest("<form><input name=a value=1><input name=b value=2></form>");
    assert_eq!(got, "a=1&b=2");
}

#[test]
fn form_data_digest_skips_disabled_and_unnamed() {
    let got = form_data_digest(
        "<form><input name=a value=1 disabled><input value=2><input name=c value=3></form>",
    );
    assert_eq!(got, "c=3");
}

#[test]
fn form_controls_digest_includes_markup_attributes() {
    let got = form_controls_digest("<form id=f><input name=x value=1></form>");
    assert!(got.contains("form[id=f]"), "{got}");
    assert!(got.contains("input[name=x,value=1]"), "{got}");
}

#[test]
fn ws_frame_digest_round_trips_a_client_frame() {
    let got = ws_frame_digest("text;true;hi;00000000").unwrap();
    assert!(got.starts_with("wire=8182"), "{got}");
    assert!(got.contains("frame=true/text/hi"), "{got}");
    assert!(got.contains("consumed=8"), "{got}");
}

#[test]
fn ws_csp_digest_enforces_connect_src() {
    assert_eq!(
        ws_csp_digest("connect-src 'none';wss://chat.example.com/s;https://app.example.com")
            .unwrap(),
        "block/no-match"
    );
    assert_eq!(
        ws_csp_digest("connect-src *;wss://chat.example.com/s;https://app.example.com").unwrap(),
        "allow"
    );
}

#[test]
fn download_transition_digest_enforces_terminal_states() {
    let got = download_transition_digest("100;complete,complete,state").unwrap();
    assert_eq!(
        got,
        "complete=ok;complete=err/invalid-input;state=Complete/0/100"
    );
}

#[test]
fn storage_compartment_digest_isolates_by_origin_and_area() {
    let same =
        storage_compartment_digest("https://example.com;local;https://example.com;local;k;v")
            .unwrap();
    assert_eq!(same, "A=v;B=v;origins=1");
    let other =
        storage_compartment_digest("https://example.com;local;https://example.org;local;k;v")
            .unwrap();
    assert_eq!(other, "A=v;B=-;origins=1");
    let area =
        storage_compartment_digest("https://example.com;local;https://example.com;session;k;v")
            .unwrap();
    assert_eq!(area, "A=v;B=-;origins=1");
}

#[test]
fn isolate_decision_digest_uses_precedence() {
    assert_eq!(
        isolate_decision_digest("strict;https://example.com;https://example.org").unwrap(),
        "must-not-share:cross-site"
    );
    assert_eq!(
        isolate_decision_digest("strict;https://example.com;https://example.com:8443").unwrap(),
        "must-not-share:different-origin"
    );
    assert_eq!(
        isolate_decision_digest("strict;https://example.com/a;https://example.com/b").unwrap(),
        "may-share"
    );
}

#[test]
fn text_measure_digest_uses_placeholder_metrics() {
    assert_eq!(text_measure_digest("hello;default;16").unwrap(), "40");
    assert_eq!(text_measure_digest("abcd;0.25;20").unwrap(), "20");
}

#[test]
fn computed_font_digest_reads_computed_values() {
    assert_eq!(
        computed_font_digest("tag=p;css=;prop=font-size").unwrap(),
        "16"
    );
    assert_eq!(
        computed_font_digest("tag=p;css=p { font-weight: 700 };prop=font-weight").unwrap(),
        "700"
    );
}

// --- harness misuse / malformed input is a hard failure --------------------

#[test]
fn download_rejects_unknown_op() {
    assert!(download_transition_digest("100;teleport").is_err());
}

#[test]
fn module_link_rejects_unknown_root() {
    assert!(module_link_digest("missing|a=export const x = 1;|x").is_err());
}

#[test]
fn isolate_rejects_unknown_policy() {
    assert!(isolate_decision_digest("chaos;https://a.test;https://b.test").is_err());
}

#[test]
fn storage_rejects_unknown_area() {
    assert!(storage_compartment_digest("https://a.test;global;https://b.test;local;k;v").is_err());
}

#[test]
fn text_measure_rejects_bad_ratio() {
    assert!(text_measure_digest("hi;abc;16").is_err());
}

#[test]
fn ws_frame_rejects_bad_opcode() {
    assert!(ws_frame_digest("bogus;true;hi;00000000").is_err());
}

#[test]
fn ws_csp_rejects_bad_document_url() {
    assert!(ws_csp_digest("connect-src *;ws://x/s;not a url").is_err());
}

#[test]
fn computed_font_rejects_unknown_property() {
    assert!(computed_font_digest("tag=p;css=;prop=color").is_err());
}

#[test]
fn computed_display_rejects_unknown_field() {
    assert!(computed_display_digest("tag=div;bogus=1").is_err());
}

// --- negative tests: a wrong expected value fails hard ---------------------

#[test]
fn module_link_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "module-link",
        "main|main=export const out = 42;|out",
        "count=1|order=main|cycles=none|eval=ok|ns=out|out=999",
    );
}

#[test]
fn computed_display_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "computed-display",
        "tag=div;css=div { display: table }",
        "block",
    );
}

#[test]
fn form_data_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "form-data",
        "<form><input name=a value=1></form>",
        "a=2",
    );
}

#[test]
fn form_controls_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "form-controls",
        "<form id=f></form>",
        "form[id=wrong]",
    );
}

#[test]
fn ws_frame_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "ws-frame",
        "text;true;hi;00000000",
        "wire=00;frame=true/text/hi;consumed=8",
    );
}

#[test]
fn ws_url_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "ws-url",
        "ws://example.com/chat",
        "false/example.org/example.org/chat",
    );
}

#[test]
fn ws_close_code_rejects_wrong_expected() {
    expect_hard_failure("wrong", "ws-close-code", "1000", "false");
}

#[test]
fn ws_csp_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "ws-csp",
        "connect-src 'none';wss://chat.example.com/s;https://app.example.com",
        "allow",
    );
}

#[test]
fn download_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "download-transition",
        "100;complete,state",
        "complete=err/invalid-input;state=Complete/0/100",
    );
}

#[test]
fn storage_compartment_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "storage-compartment",
        "https://example.com;local;https://example.org;local;k;v",
        "A=v;B=v;origins=2",
    );
}

#[test]
fn isolate_decision_rejects_wrong_expected() {
    expect_hard_failure(
        "wrong",
        "isolate-decision",
        "strict;https://example.com;https://example.org",
        "may-share",
    );
}

#[test]
fn text_measure_rejects_wrong_expected() {
    expect_hard_failure("wrong", "text-measure", "hello;default;16", "41");
}

#[test]
fn computed_font_rejects_wrong_expected() {
    expect_hard_failure("wrong", "computed-font", "tag=p;css=;prop=font-size", "17");
}

#[test]
fn module_parse_rejects_wrong_expected() {
    expect_hard_failure("wrong", "module-parse", "export default 1;", "M(nope)");
}

#[test]
fn web_api_rejects_wrong_expected() {
    expect_hard_failure("wrong", "web-api", "console.log('x');", "y");
}

// --- harness-level invariants ----------------------------------------------

#[test]
fn pending_wave_scenario_is_never_counted_verified() {
    let text = doc(
        "text-font",
        "### pending-font\nVerification: pending gudea-font is a scaffold\nStatus: Design complete\nExpected result table:\n```text\nx :: text-measure :: hi;default;16 :: 999\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.scenarios, 1);
    assert_eq!(r.verified, 0);
    assert_eq!(r.checks, 0);
    assert_eq!(r.pending.len(), 1);
    assert!(r.failures.is_empty());
}

#[test]
fn missing_status_fails_wave_scenario() {
    let text = doc(
        "download",
        "### no-status\nExpected result table:\n```text\nx :: download-transition :: 100;complete :: complete=ok\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("Status"));
    assert_eq!(r.verified, 0);
}

#[test]
fn unknown_mode_fails_wave_scenario() {
    let text = doc(
        "websocket",
        &row_case("bad-mode", "not-a-real-mode", "x", "y"),
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("unknown mode"));
}

#[test]
fn malformed_row_fails_wave_scenario() {
    let text = doc(
        "form-data",
        "### malformed\nExpected result table:\n```text\nx :: form-data :: only-three\n```\nStatus: Design complete\n",
    );
    let r = run(&text);
    assert!(r.failures.iter().any(|f| f.contains("expected 4")));
}

#[test]
fn table_geometry_row_verifies_distributed_cell_widths() {
    expect_ok(
        "correct",
        "table-geometry",
        "200xauto|50,50",
        "0,0,100,20;100,0,100,20",
    );
}

#[test]
fn table_geometry_row_rejects_wrong_cell_width() {
    expect_hard_failure(
        "wrong-width",
        "table-geometry",
        "200xauto|50,50",
        "0,0,100,20;100,0,101,20",
    );
}

#[test]
fn all_eight_wave_corpus_files_are_discovered_and_dispatched() {
    let dir = support::corpus_dir();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let num: u32 = name
            .strip_prefix('c')
            .and_then(|s| {
                s.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        if (79..=86).contains(&num) && name.ends_with(".md") {
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            assert!(
                file_kind(&text).is_some(),
                "{name} has no Scenario kind line"
            );
            found.push(name);
        }
    }
    found.sort();
    assert_eq!(found.len(), 8, "expected c79-c86, got {found:?}");
}
