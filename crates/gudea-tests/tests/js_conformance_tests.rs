//! Machine checks for the test262-style JS conformance slice (c69-c76).
//!
//! Every scenario row in `conformance/scenarios/c69-*.md` .. `c76-*.md` is
//! executed through the shared table harness, which calls
//! `gudea_javascript::eval_program` and compares `Value::to_debug_string()`.
//! This file adds:
//!
//! - per-file checks that the passing scenarios really are clean;
//! - checks that four previously divergent rows and the RegExp-evaluation
//!   row are now spec-correct and machine-verified (pending count is zero);
//! - negative tests proving a wrong expected value fails hard, so a forged
//!   "passing" conformance table cannot be produced.

mod support;

use std::sync::OnceLock;

use gudea_javascript::eval_program;
use support::allowlist::Allowlist;
use support::table::{
    eval_debug, extract_table_file, run_table_file, ScenarioKind, TableRun, Verification,
};

const SLICE: [&str; 8] = [
    "c69-js-operator-precedence.md",
    "c70-js-closures-this.md",
    "c71-js-builtins-composition.md",
    "c72-js-destructuring.md",
    "c73-js-classes.md",
    "c74-js-template-literals.md",
    "c75-js-error-types-and-messages.md",
    "c76-js-asi-regex-division.md",
];

/// No scenario may be pending. RegExp evaluation is now implemented and its
/// c76 row is machine-verified; this list is deliberately empty and any
/// future pending row must be justified explicitly in a harness test.
const PENDING_SCENARIOS: [&str; 0] = [];

static RUNS: OnceLock<Vec<(String, TableRun)>> = OnceLock::new();

fn runs() -> &'static Vec<(String, TableRun)> {
    RUNS.get_or_init(|| {
        SLICE
            .iter()
            .map(|name| {
                let text = std::fs::read_to_string(support::corpus_dir().join(name))
                    .unwrap_or_else(|e| panic!("cannot read {name}: {e}"));
                let rel = format!("conformance/scenarios/{name}");
                let run = run_table_file(&text, &rel, &Allowlist::default());
                ((*name).to_string(), run)
            })
            .collect()
    })
}

fn run_for(name: &str) -> &'static TableRun {
    &runs()
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no run for {name}"))
        .1
}

fn failures_for(name: &str, scenario: &str) -> Vec<&'static String> {
    let key = format!("scenario: {scenario:?}");
    run_for(name)
        .failures
        .iter()
        .filter(|f| f.contains(&key))
        .collect()
}

fn assert_clean(name: &str, scenarios: &[&str]) {
    for scenario in scenarios {
        let fails = failures_for(name, scenario);
        assert!(
            fails.is_empty(),
            "{name} / {scenario} must be machine verified, got {fails:?}"
        );
    }
}

fn assert_divergence(
    name: &str,
    scenario: &str,
    expression_or_input: &str,
    expected: &str,
    actual: &str,
) {
    let fails = failures_for(name, scenario);
    assert_eq!(
        fails.len(),
        1,
        "{name} / {scenario}: expected exactly one reported failure, got {fails:?}"
    );
    let msg = fails[0].as_str();
    assert!(msg.contains(expression_or_input), "missing input in {msg}");
    // The harness formats values with `{:?}`, so a quoted expected/actual
    // appears escaped inside the message; accept either rendering.
    assert!(
        msg.contains(expected) || msg.contains(&format!("{expected:?}")),
        "missing expected {expected:?} in {msg}"
    );
    assert!(
        msg.contains(actual) || msg.contains(&format!("{actual:?}")),
        "missing actual {actual:?} in {msg}"
    );
}

fn run_synthetic(md: &str) -> TableRun {
    run_table_file(
        md,
        "conformance/scenarios/__synthetic_negative__.md",
        &Allowlist::default(),
    )
}

// ---------------------------------------------------------------------------
// Discovery / oracle completeness (8 tests)
// ---------------------------------------------------------------------------

#[test]
fn c69_through_c76_files_exist_with_js_kind() {
    let dir = support::corpus_dir();
    for name in SLICE {
        let text = std::fs::read_to_string(dir.join(name))
            .unwrap_or_else(|e| panic!("missing scenario file {name}: {e}"));
        assert_eq!(
            support::table::file_kind(&text),
            Some(ScenarioKind::Js),
            "{name} must declare `Scenario kind: js`"
        );
    }
}

#[test]
fn new_slice_has_exactly_eight_files() {
    let mut found: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(support::corpus_dir()).unwrap().flatten() {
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
        if (69..=76).contains(&num) && name.ends_with(".md") {
            found.push(name);
        }
    }
    found.sort();
    assert_eq!(found.len(), 8, "expected c69-c76, got {found:?}");
}

#[test]
fn every_new_scenario_has_status_rows_and_machine_verification() {
    let dir = support::corpus_dir();
    for name in SLICE {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let rel = format!("conformance/scenarios/{name}");
        let scenarios = extract_table_file(&text, &rel, ScenarioKind::Js);
        assert!(!scenarios.is_empty(), "{name} has no `### ` scenarios");
        for s in scenarios {
            assert_eq!(
                s.verification,
                Verification::Machine,
                "{} / {} must be machine-verified: {:?}",
                name,
                s.name,
                s.verification
            );
            assert!(!s.status.is_empty(), "{} / {} has no Status", name, s.name);
            assert!(
                !s.rows.is_empty() || s.input.is_some(),
                "{} / {} has neither a table nor an Input block",
                name,
                s.name
            );
            for row in &s.rows {
                assert_ne!(row.mode, "invalid", "{} / {} row {:?}", name, s.name, row);
            }
        }
    }
}

#[test]
fn new_slice_has_at_least_twenty_scenarios() {
    let total: usize = SLICE
        .iter()
        .map(|name| {
            let text = std::fs::read_to_string(support::corpus_dir().join(name)).unwrap();
            extract_table_file(&text, "synthetic", ScenarioKind::Js).len()
        })
        .sum();
    assert!(total >= 20, "only {total} scenarios in c69-c76");
}

#[test]
fn no_scenario_is_pending() {
    for (name, run) in runs() {
        assert!(
            run.pending.is_empty(),
            "{name} still has pending scenarios: {:?}",
            run.pending
        );
        for (file, scenario, reason) in &run.pending {
            assert!(
                PENDING_SCENARIOS.contains(&scenario.as_str()),
                "unjustified pending scenario {scenario} in {file}: {reason}"
            );
        }
    }
    let total: usize = runs().iter().map(|(_, r)| r.pending.len()).sum();
    assert_eq!(total, 0, "no pending scenarios may remain");
}

#[test]
fn new_slice_runs_over_one_hundred_real_engine_checks() {
    let checks: usize = runs().iter().map(|(_, r)| r.checks).sum();
    assert!(checks >= 100, "only {checks} real engine checks ran");
}

#[test]
fn new_slice_has_no_allowlisted_mismatches() {
    for (name, run) in runs() {
        assert!(
            run.allowlisted.is_empty(),
            "{name} has allowlisted mismatches: {:?}",
            run.allowlisted
        );
    }
}

#[test]
fn new_slice_uses_no_waivers_and_reports_all_failures() {
    let failures: usize = runs().iter().map(|(_, r)| r.failures.len()).sum();
    let verified: usize = runs().iter().map(|(_, r)| r.verified).sum();
    let scenarios: usize = runs().iter().map(|(_, r)| r.scenarios).sum();
    assert_eq!(failures, 0, "unexpected failure count: {failures}");
    assert_eq!(
        scenarios - verified,
        0,
        "every scenario must be machine-verified (including RegExp evaluation)"
    );
}

// ---------------------------------------------------------------------------
// Per-file passing checks (7 tests)
// ---------------------------------------------------------------------------

#[test]
fn c69_precedence_and_coercion_rows_pass() {
    assert_clean(
        "c69-js-operator-precedence.md",
        &[
            "arithmetic-precedence",
            "coercion-and-equality",
            "logical-comparison-and-typeof",
        ],
    );
}

#[test]
fn c70_closure_and_method_this_rows_pass() {
    assert_clean(
        "c70-js-closures-this.md",
        &[
            "closure-capture",
            "this-binding",
            "sloppy-this-default-binding",
        ],
    );
}

#[test]
fn c71_array_string_and_object_rows_pass() {
    assert_clean(
        "c71-js-builtins-composition.md",
        &[
            "array-pipeline",
            "string-pipeline",
            "object-utilities",
            "charat-negative-index",
        ],
    );
}

#[test]
fn c72_destructuring_rows_pass() {
    assert_clean(
        "c72-js-destructuring.md",
        &["array-patterns", "object-and-parameter-patterns"],
    );
}

#[test]
fn c73_class_rows_pass() {
    assert_clean(
        "c73-js-classes.md",
        &["construction-and-members", "inheritance-and-accessors"],
    );
}

#[test]
fn c74_template_rows_pass() {
    assert_clean(
        "c74-js-template-literals.md",
        &[
            "substitution-and-cooking",
            "tagged-and-raw",
            "cooked-newline",
        ],
    );
}

#[test]
fn c75_error_object_and_catch_rows_pass() {
    assert_clean(
        "c75-js-error-types-and-messages.md",
        &[
            "error-objects-and-names",
            "throwing-and-catching",
            "standard-constructors",
        ],
    );
}

#[test]
fn c76_division_and_plain_asi_rows_pass() {
    assert_clean(
        "c76-js-asi-regex-division.md",
        &[
            "division-goal-after-operands",
            "automatic-semicolon-insertion",
            "asi-statement-boundaries",
            "asi-postfix-restriction",
            "regex-vs-division-goal-switch",
            "asi-regex-goal-after-newline",
        ],
    );
}

// ---------------------------------------------------------------------------
// Previously divergent rows are now spec-correct and verified.
// ---------------------------------------------------------------------------

#[test]
fn regexp_evaluation_row_is_machine_verified() {
    let run = run_for("c76-js-asi-regex-division.md");
    assert!(
        run.pending.is_empty(),
        "the c76 RegExp row must no longer be pending: {:?}",
        run.pending
    );
    assert!(
        failures_for(
            "c76-js-asi-regex-division.md",
            "regex-vs-division-goal-switch"
        )
        .is_empty(),
        "the c76 RegExp row must be clean, not waived"
    );
    assert_eq!(
        eval_debug("/x/.test('x')"),
        "true",
        "the spec-correct oracle result must be produced by the real engine"
    );
}

// The `assert_divergence` helper remains available for future regressions.

#[allow(dead_code)]
fn _assert_divergence_is_available(
    name: &str,
    scenario: &str,
    input: &str,
    expected: &str,
    actual: &str,
) {
    assert_divergence(name, scenario, input, expected, actual);
}

// ---------------------------------------------------------------------------
// Negative tests: a wrong or malformed oracle must fail hard (7 tests)
// ---------------------------------------------------------------------------

#[test]
fn negative_wrong_table_expected_value_fails_hard() {
    let md = r#"Scenario kind: js

### forged-pass
Result table:
```text
probe :: eval :: 1 + 2 :: 99
```
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.scenarios, 1);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    let msg = &run.failures[0];
    assert!(msg.contains("1 + 2"), "no input in {msg}");
    assert!(msg.contains("99"), "no expected in {msg}");
    assert!(msg.contains("3"), "no actual in {msg}");
}

#[test]
fn negative_wrong_input_block_expected_value_fails_hard() {
    let md = r#"Scenario kind: js

### forged-input-pass
Input (JS):
```text
1 + 2
```
Expected completion value:
```text
99
```
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("Input block eval differs"));
    assert!(run.failures[0].contains("99"));
    assert!(run.failures[0].contains("actual:"));
    assert!(run.failures[0].contains('3'));
}

#[test]
fn negative_engine_error_cannot_be_forged_as_a_value() {
    let md = r#"Scenario kind: js

### forged-error-pass
Result table:
```text
probe :: eval :: zzz :: "undefined"
```
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(
        run.failures[0].contains("ERROR:ReferenceError"),
        "{:?}",
        run.failures
    );
}

#[test]
fn negative_missing_status_fails_hard() {
    let md = r#"Scenario kind: js

### no-status
Result table:
```text
probe :: eval :: 1 + 2 :: 3
```
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("[oracle completeness]"));
    assert!(run.failures[0].contains("no `Status:` line"));
}

#[test]
fn negative_malformed_row_fails_hard() {
    let md = r#"Scenario kind: js

### malformed-row
Result table:
```text
probe :: eval :: 1 + 2
```
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("expected 4 `::`-separated fields"));
}

#[test]
fn negative_unknown_mode_fails_hard() {
    let md = r#"Scenario kind: js

### unknown-mode
Result table:
```text
probe :: bogus :: 1 + 2 :: 3
```
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("unknown mode"));
}

#[test]
fn negative_empty_scenario_fails_hard() {
    let md = r#"Scenario kind: js

### empty-scenario
Status: synthetic negative test
"#;
    let run = run_synthetic(md);
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("no Input block and no Result table"));
}

// ---------------------------------------------------------------------------
// Harness ↔ engine API contract (3 tests)
// ---------------------------------------------------------------------------

#[test]
fn harness_eval_debug_uses_the_real_engine_api() {
    for (source, expected) in [
        ("1 + 2", "3"),
        ("'a' + 'b'", "\"ab\""),
        ("[1,2].map(x=>x*2).join(',')", "\"2,4\""),
        ("function f(){return 7;} f()", "7"),
    ] {
        let value = eval_program(source).unwrap_or_else(|e| panic!("{source}: {e}"));
        assert_eq!(
            eval_debug(source),
            value.to_debug_string(),
            "source {source}"
        );
        assert_eq!(eval_debug(source), expected, "source {source}");
    }
}

#[test]
fn error_debug_encoding_is_stable() {
    assert_eq!(eval_debug("throw 'boom'"), "ERROR:Thrown(\"boom\")");
    assert_eq!(eval_debug("zzz"), "ERROR:ReferenceError");
    assert_eq!(eval_debug("null.x"), "ERROR:TypeError");
}

#[test]
fn c76_regex_scenario_exists_once_and_is_machine_verified() {
    let mut all: Vec<String> = Vec::new();
    for name in SLICE {
        let text = std::fs::read_to_string(support::corpus_dir().join(name)).unwrap();
        let rel = format!("conformance/scenarios/{name}");
        for s in extract_table_file(&text, &rel, ScenarioKind::Js) {
            all.push(s.name);
        }
    }
    let target = "regex-vs-division-goal-switch";
    assert_eq!(
        all.iter().filter(|n| *n == target).count(),
        1,
        "{target} must appear exactly once"
    );
    let text = std::fs::read_to_string(support::corpus_dir().join("c76-js-asi-regex-division.md"))
        .unwrap();
    let scenarios = extract_table_file(
        &text,
        "conformance/scenarios/c76-js-asi-regex-division.md",
        ScenarioKind::Js,
    );
    let regex = scenarios.iter().find(|s| s.name == target).unwrap();
    assert_eq!(regex.verification, Verification::Machine);
    assert!(regex
        .rows
        .iter()
        .any(|r| r.input == "/x/.test('x')" && r.expected == "true"));
}
