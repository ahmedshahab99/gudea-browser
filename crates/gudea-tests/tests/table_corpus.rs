//! Unit tests for the newer-kind conformance harness (c52 onward).
//!
//! Every test calls the real verifiers with inline scenario text; nothing is
//! mocked and no expectation is weakened to force a pass.

#![forbid(unsafe_code)]
// This binary imports the whole `support` tree; most of the legacy HTML
// verifier is intentionally unused here.
#![allow(dead_code)]

mod support;

use support::allowlist::Allowlist;
use support::table::{
    eval_debug, extract_table_file, file_kind, run_table_file, ScenarioKind, Verification,
};

fn doc(kind: &str, body: &str) -> String {
    format!("# Inline scenario\n\nScenario kind: {kind}\n\n{body}")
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

#[test]
fn file_kind_detects_css() {
    assert_eq!(
        file_kind("# x\nScenario kind: css\n"),
        Some(ScenarioKind::Css)
    );
    assert_eq!(
        file_kind("Scenario kind: css-custom-properties\n"),
        Some(ScenarioKind::Css)
    );
    assert_eq!(
        file_kind("Scenario kind: css-media\n"),
        Some(ScenarioKind::Css)
    );
}

#[test]
fn file_kind_detects_flex_js_privacy() {
    assert_eq!(file_kind("Scenario kind: flex\n"), Some(ScenarioKind::Flex));
    assert_eq!(
        file_kind("Scenario kind: js-eval\n"),
        Some(ScenarioKind::Js)
    );
    assert_eq!(
        file_kind("Scenario kind: privacy-decision\n"),
        Some(ScenarioKind::Privacy)
    );
}

#[test]
fn file_kind_ignores_legacy_and_fenced_text() {
    assert_eq!(file_kind("# C01 — Basic tags\n"), None);
    assert_eq!(
        file_kind("```text\nScenario kind: css\n```\n"),
        None,
        "a kind marker inside a fenced block must not dispatch the file"
    );
}

#[test]
fn extraction_reads_sections_and_status() {
    let text = doc("css", &row_case("one", "eval", "1 + 1", "2"));
    let scenarios = extract_table_file(&text, "inline.md", ScenarioKind::Css);
    assert_eq!(scenarios.len(), 1);
    assert_eq!(scenarios[0].name, "one");
    assert_eq!(scenarios[0].rows.len(), 1);
    assert_eq!(scenarios[0].rows[0].mode, "eval");
    assert_eq!(scenarios[0].status, "Design complete");
    assert_eq!(scenarios[0].verification, Verification::Machine);
}

#[test]
fn extraction_marks_pending_sections() {
    let text = doc(
        "css",
        "### pending\nVerification: pending the API\nOracle: t\nStatus: Design complete\n",
    );
    let scenarios = extract_table_file(&text, "inline.md", ScenarioKind::Css);
    assert_eq!(scenarios.len(), 1);
    assert_eq!(
        scenarios[0].verification,
        Verification::Pending("pending the API".into())
    );
}

#[test]
fn pending_sections_are_never_counted_as_verified() {
    let text = doc(
        "js",
        "### pending\nVerification: pending eval\nOracle: t\nStatus: Design complete\nExpected result table:\n```text\nx :: eval :: 1 + 1 :: 999\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.scenarios, 1);
    assert_eq!(r.verified, 0);
    assert_eq!(r.checks, 0);
    assert!(r.failures.is_empty());
    assert_eq!(r.pending.len(), 1);
}

#[test]
fn missing_status_is_a_hard_failure() {
    let text = doc(
        "js",
        "### no-status\nExpected result table:\n```text\nx :: eval :: 1 + 1 :: 2\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("Status"));
    assert_eq!(r.verified, 0);
}

#[test]
fn malformed_row_has_four_fields() {
    let text = doc(
        "js",
        "### malformed\nExpected result table:\n```text\nx :: eval :: 1 + 1\n```\nStatus: Design complete\n",
    );
    let r = run(&text);
    assert!(
        r.failures.iter().any(|f| f.contains("expected 4")),
        "failures: {:?}",
        r.failures
    );
}

#[test]
fn eval_debug_renders_numbers_strings_and_booleans() {
    assert_eq!(eval_debug("1 + 1"), "2");
    assert_eq!(eval_debug("'a' + 'b'"), "\"ab\"");
    assert_eq!(eval_debug("[NaN].includes(NaN)"), "true");
    assert_eq!(eval_debug("0 / 0"), "NaN");
}

#[test]
fn eval_debug_renders_error_kind() {
    assert_eq!(eval_debug("null.x;"), "ERROR:TypeError");
}

#[test]
fn js_row_verifies_success_and_detects_wrong_value() {
    let good = run(&doc(
        "js",
        &row_case("ok", "eval", "'ab'.repeat(3)", "\"ababab\""),
    ));
    assert!(good.failures.is_empty(), "{:?}", good.failures);
    assert_eq!(good.verified, 1);
    assert_eq!(good.checks, 1);

    let bad = run(&doc(
        "js",
        &row_case("bad", "eval", "'ab'.repeat(3)", "\"ab\""),
    ));
    assert_eq!(bad.failures.len(), 1);
    assert!(bad.failures[0].contains("eval differs"));
    assert_eq!(bad.verified, 0);
}

#[test]
fn css_serialization_row_verifies_and_detects_wrong_output() {
    let good = run(&doc(
        "css",
        &row_case(
            "css",
            "serialization",
            "a { color: red }",
            "a { color: red }",
        ),
    ));
    assert!(good.failures.is_empty(), "{:?}", good.failures);
    assert_eq!(good.checks, 2, "serialization plus fixed-point check");
    assert_eq!(good.verified, 1);

    let bad = run(&doc(
        "css",
        &row_case(
            "css",
            "serialization",
            "a { color: red }",
            "a { color: blue }",
        ),
    ));
    assert_eq!(bad.failures.len(), 1);
    assert!(bad.failures[0].contains("CSS serialization differs"));
}

#[test]
fn css_declaration_digest_marks_custom_and_important() {
    let r = run(&doc(
        "css",
        &row_case(
            "decl",
            "declarations",
            "a { --x: var(--y, 2px); color: var(--x, red) !important }",
            "--x|var(--y, 2px)|custom|normal;color|var(--x, red)|std|important",
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.verified, 1);
}

#[test]
fn css_shape_reports_media_prelude_and_nested_count() {
    let r = run(&doc(
        "css",
        &row_case(
            "shape",
            "shape",
            "@media (min-width: 600px) { a { color: red } b { margin: 0 } }",
            "@media[(min-width: 600px)]{2}",
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.verified, 1);
}

#[test]
fn geometry_row_verifies_row_center() {
    let r = run(&doc(
        "flex",
        &row_case(
            "center",
            "geometry",
            "200xauto|30x20,30x20|dir=row;justify=center",
            "70,0,30,20;100,0,30,20",
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 2, "one check per item rectangle");
    assert_eq!(r.verified, 1);
}

#[test]
fn geometry_row_detects_wrong_rectangle() {
    let r = run(&doc(
        "flex",
        &row_case(
            "center",
            "geometry",
            "200xauto|30x20,30x20|dir=row;justify=center",
            "70,0,30,20;101,0,30,20",
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("item 2 axis 0 differs"));
}

#[test]
fn geometry_row_verifies_wrap_with_gaps() {
    let r = run(&doc(
        "flex",
        &row_case(
            "wrap",
            "geometry",
            "100xauto|30x20,30x20,30x20|dir=row;wrap=wrap;gap=10,5",
            "0,0,30,20;40,0,30,20;0,25,30,20",
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 3);
}

#[test]
fn geometry_row_detects_unknown_option() {
    let r = run(&doc(
        "flex",
        &row_case(
            "bad",
            "geometry",
            "200xauto|30x20|dir=row;nope=1",
            "0,0,30,20",
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("unknown option"));
}

#[test]
fn decision_row_verifies_exception_precedence() {
    let r = run(&doc(
        "privacy",
        &row_case(
            "exc",
            "decision",
            "/ads/ + @@||ok.example.com/ads/;http://ok.example.com/ads/1.js;script;ok.example.com",
            "Allow/AllowedByException/1",
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 2);
    assert_eq!(r.verified, 1);
}

#[test]
fn decision_row_detects_wrong_action() {
    let r = run(&doc(
        "privacy",
        &row_case(
            "exc",
            "decision",
            "/ads/ + @@||ok.example.com/ads/;http://ok.example.com/ads/1.js;script;ok.example.com",
            "Block/Blocked/1",
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("decision differs"));
}

#[test]
fn media_evaluation_rows_verify_boundaries_and_types() {
    let body = format!(
        "{}{}{}{}",
        row_case(
            "narrow",
            "eval-media",
            "query=(min-width: 600px);width=599;height=800;dpr=1",
            "false"
        ),
        row_case(
            "exact",
            "eval-media",
            "query=(min-width: 600px);width=600;height=800;dpr=1",
            "true"
        ),
        row_case(
            "screen",
            "eval-media",
            "query=screen and (min-width: 600px);width=600;height=800;dpr=1",
            "true"
        ),
        row_case(
            "print",
            "eval-media",
            "query=print and (min-width: 600px);width=600;height=800;dpr=1",
            "false"
        )
    );
    let r = run(&doc("css", &body));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 4);
    assert_eq!(r.verified, 4, "each row_case is its own `### ` scenario");
}

#[test]
fn computed_style_rows_verify_var_fallback_resolution() {
    let body = format!(
        "{}{}",
        row_case(
            "declared",
            "computed-style",
            "css=div { --w: 42px; width: var(--w) }|prop=width",
            "42px"
        ),
        row_case(
            "fallback",
            "computed-style",
            "css=div { width: var(--missing, 15px) }|prop=width",
            "15px"
        )
    );
    let r = run(&doc("css", &body));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 2);
    assert_eq!(r.verified, 2, "each row_case is its own `### ` scenario");
}

#[test]
fn run_table_file_counts_scenarios_checks_and_verified() {
    let body = format!(
        "{}{}",
        row_case("a", "eval", "1 + 1", "2"),
        row_case("b", "eval", "2 + 2", "4")
    );
    let r = run(&doc("js", &body));
    assert_eq!(r.scenarios, 2);
    assert_eq!(r.verified, 2);
    assert_eq!(r.checks, 2);
    assert!(r.failures.is_empty());
}

#[test]
fn allowlisted_table_failure_does_not_fail_the_run() {
    let allow_path =
        std::env::temp_dir().join(format!("gudea-table-allowlist-{}.txt", std::process::id()));
    std::fs::write(
        &allow_path,
        "path: inline.md\nscenario: bad\nreason: documented inline test\n",
    )
    .unwrap();
    let allow = Allowlist::load(&allow_path);
    let text = doc("js", &row_case("bad", "eval", "1 + 1", "999"));
    let r = run_table_file(&text, "conformance/scenarios/inline.md", &allow);
    let _ = std::fs::remove_file(&allow_path);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.allowlisted.len(), 1);
    assert_eq!(r.verified, 0);
}

#[test]
fn real_corpus_c52_through_c60_are_discovered() {
    let dir = support::corpus_dir();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('c') && name.ends_with(".md") {
            let num: u32 = name
                .chars()
                .skip(1)
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0);
            if (52..=60).contains(&num) {
                found.push(name);
            }
        }
    }
    found.sort();
    assert_eq!(found.len(), 9, "expected c52-c60, got {found:?}");
    for name in found {
        let text = std::fs::read_to_string(dir.join(&name)).unwrap();
        assert!(
            file_kind(&text).is_some(),
            "{name} has no Scenario kind line"
        );
    }
}
