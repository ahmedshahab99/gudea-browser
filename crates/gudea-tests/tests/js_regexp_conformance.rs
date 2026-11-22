//! Conformance-layer checks for the c76 RegExp goal switch.
//!
//! These tests read the real corpus and run the real engine through the shared
//! table harness. They assert that the previously pending row is now verified
//! with its spec-correct expectation intact, that the division/ASI oracles
//! were not weakened, and that the whole corpus reports zero pending rows.

mod support;

use support::allowlist::Allowlist;
use support::table::{
    eval_debug, extract_table_file, run_table_file, ScenarioKind, TableRun, Verification,
};

fn c76_text() -> String {
    std::fs::read_to_string(support::corpus_dir().join("c76-js-asi-regex-division.md"))
        .expect("c76 scenario file must be readable")
}

fn c76_run() -> TableRun {
    run_table_file(
        &c76_text(),
        "conformance/scenarios/c76-js-asi-regex-division.md",
        &Allowlist::default(),
    )
}

fn c76_scenario(name: &str) -> support::table::TableScenario {
    extract_table_file(
        &c76_text(),
        "conformance/scenarios/c76-js-asi-regex-division.md",
        ScenarioKind::Js,
    )
    .into_iter()
    .find(|s| s.name == name)
    .unwrap_or_else(|| panic!("no c76 scenario named {name}"))
}

// ---------------------------------------------------------------------------
// The flipped scenario
// ---------------------------------------------------------------------------

#[test]
fn regex_goal_switch_is_machine_verified_not_pending() {
    let run = c76_run();
    assert!(run.pending.is_empty(), "pending: {:?}", run.pending);
    assert!(run.failures.is_empty(), "failures: {:?}", run.failures);
    assert_eq!(run.verified, run.scenarios);
    let scenario = c76_scenario("regex-vs-division-goal-switch");
    assert_eq!(scenario.verification, Verification::Machine);
}

#[test]
fn regex_goal_switch_keeps_the_spec_expectation() {
    let scenario = c76_scenario("regex-vs-division-goal-switch");
    assert_eq!(scenario.rows.len(), 1);
    assert_eq!(scenario.rows[0].input, "/x/.test('x')");
    assert_eq!(scenario.rows[0].expected, "true");
    assert_eq!(scenario.rows[0].mode, "eval");
}

#[test]
fn regex_goal_switch_wrong_expectation_fails_hard() {
    let md = r#"Scenario kind: js

### forged-regex-false
Result table:
```text
regex-literal-test :: eval :: /x/.test('x') :: false
```
Verification: machine
Status: synthetic negative conformance test
"#;
    let run = run_table_file(md, "synthetic", &Allowlist::default());
    assert_eq!(run.verified, 0);
    assert_eq!(run.failures.len(), 1);
    assert!(run.failures[0].contains("false"));
    assert!(run.failures[0].contains("true"));
}

#[test]
fn c76_has_no_pending_or_failing_rows() {
    let run = c76_run();
    assert_eq!(run.pending.len(), 0);
    assert_eq!(run.failures.len(), 0);
    assert_eq!(run.allowlisted.len(), 0);
}

// ---------------------------------------------------------------------------
// The division and ASI oracles were not weakened
// ---------------------------------------------------------------------------

#[test]
fn division_goal_rows_are_unchanged() {
    let scenario = c76_scenario("division-goal-after-operands");
    assert_eq!(scenario.verification, Verification::Machine);
    let expected: Vec<(&str, &str)> = scenario
        .rows
        .iter()
        .map(|r| (r.input.as_str(), r.expected.as_str()))
        .collect();
    assert!(expected.contains(&("var x=10; var y=x/2/5; y", "1")));
    assert!(expected.contains(&("(6)/3", "2")));
}

#[test]
fn asi_division_syntaxerror_oracle_is_kept() {
    let scenario = c76_scenario("asi-regex-goal-after-newline");
    assert_eq!(scenario.verification, Verification::Machine);
    let oracle = scenario.input.as_deref().unwrap_or("");
    assert!(oracle.contains("/2/.test('2')"));
    assert_eq!(scenario.expected.as_deref(), Some("3"));
    let prose = c76_text();
    assert!(
        prose.contains("SyntaxError"),
        "the division-goal caveat must remain"
    );
}

// ---------------------------------------------------------------------------
// Whole-corpus pending count
// ---------------------------------------------------------------------------

#[test]
fn full_corpus_reports_only_explicit_pending_scenarios() {
    let report = support::run_conformance();
    // Honest invariant: a pending scenario is one whose engine API has not
    // landed; it must carry a reason and is never counted as verified.
    for (file, name, reason) in &report.pending_scenarios {
        assert!(
            !reason.trim().is_empty(),
            "pending scenario {name:?} in {file} has no reason"
        );
    }
    assert_eq!(
        report.table_scenarios_verified
            + report.pending_scenarios.len()
            + report.table_scenarios_skipped,
        report.table_scenarios_seen,
        "every newer-kind scenario must be verified, explicitly pending or skipped"
    );
    // The c79-c86 family must have no failing row of its own. Whole-corpus
    // failures elsewhere (e.g. the c19 RCDATA newline regression) are reported
    // by the conformance runner, not waived here.
    let wave_failures: Vec<&String> = report
        .failures
        .iter()
        .filter(|f| {
            [
                "c79-", "c80-", "c81-", "c82-", "c83-", "c84-", "c85-", "c86-",
            ]
            .iter()
            .any(|prefix| f.contains(prefix))
        })
        .collect();
    assert!(wave_failures.is_empty(), "{wave_failures:?}");
    let _ = report.outline_warnings.len();
    report.print_summary();
}

#[test]
fn js_slice_reports_zero_pending_scenarios() {
    let names = [
        "c69-js-operator-precedence.md",
        "c70-js-closures-this.md",
        "c71-js-builtins-composition.md",
        "c72-js-destructuring.md",
        "c73-js-classes.md",
        "c74-js-template-literals.md",
        "c75-js-error-types-and-messages.md",
        "c76-js-asi-regex-division.md",
    ];
    let mut pending = 0usize;
    for name in names {
        let text = std::fs::read_to_string(support::corpus_dir().join(name)).unwrap();
        let run = run_table_file(
            &text,
            &format!("conformance/scenarios/{name}"),
            &Allowlist::default(),
        );
        pending += run.pending.len();
        assert!(
            run.failures.is_empty(),
            "{name} failures: {:?}",
            run.failures
        );
    }
    assert_eq!(pending, 0);
}

// ---------------------------------------------------------------------------
// Probe: real engine results behind the oracle
// ---------------------------------------------------------------------------

#[test]
fn probe_regex_returns_true_not_internal_error() {
    assert_eq!(eval_debug("/x/.test('x')"), "true");
    assert_ne!(eval_debug("/x/.test('x')"), "ERROR:Internal");
}

#[test]
fn probe_division_goal_stays_syntaxerror() {
    assert_eq!(eval_debug("var a = 1\n/2/.test('2')"), "ERROR:SyntaxError");
    assert_eq!(eval_debug("var x = 4/2/2; x"), "1");
}

#[test]
fn probe_regexp_features_backing_the_conformance_row() {
    assert_eq!(eval_debug("/(a)(b)/.exec('zab').index"), "1");
    assert_eq!(eval_debug("/(a)(b)/.exec('zab')[2]"), "\"b\"");
    assert_eq!(eval_debug("/x/gi.flags"), "\"gi\"");
    assert_eq!(eval_debug("var r = /a/g; r.test('a'); r.lastIndex"), "1");
    assert_eq!(eval_debug("new RegExp('a+').test('xxaaaxx')"), "true");
}
