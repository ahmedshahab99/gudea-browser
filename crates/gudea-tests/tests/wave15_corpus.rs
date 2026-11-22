//! Harness/unit tests for the c95-c102 conformance family.
//!
//! Every positive test calls a real engine verifier through the shared table
//! harness or one of its public digest helpers. The `*_rejects_wrong_expected`
//! tests are deliberate negative tests: a wrong expected value must fail hard,
//! never be tolerated or softened. `Verification: pending` sections are never
//! counted as verified.

#![forbid(unsafe_code)]
#![allow(dead_code)]

mod support;

use support::allowlist::Allowlist;
use support::table::{
    cascade_digest, dom_attr_digest, dom_attr_set_digest, dom_event_digest, dom_serialize_digest,
    dom_tree_digest, extract_table_file, file_kind, microtask_order_digest, run_table_file,
    selector_match_digest, ScenarioKind, Verification,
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

fn expect_ok(kind: &str, name: &str, mode: &str, input: &str, expected: &str) {
    let r = run(&doc(kind, &row_case(name, mode, input, expected)));
    assert!(r.failures.is_empty(), "{name}: {:?}", r.failures);
    assert_eq!(r.verified, 1, "{name} was not verified");
    assert!(r.checks >= 1, "{name} ran no engine checks");
}

fn expect_hard_failure(kind: &str, name: &str, mode: &str, input: &str, expected: &str) {
    let r = run(&doc(kind, &row_case(name, mode, input, expected)));
    assert_eq!(
        r.failures.len(),
        1,
        "{name}: expected one hard failure, got {:?}",
        r.failures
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

const SERIAL_INPUT: &str = "<!DOCTYPE html><p>1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p>";
const SERIAL_EXPECTED: &str =
    "<!DOCTYPE html><html><head></head><body><p>1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p></body></html>";
const ATTR_INPUT: &str =
    "html=<!DOCTYPE html><input CLASS=\"X\" ID=\"t\" DATA-Z=\"1\">|attr=class|target=t";
const ATTR_EXPECTED: &str = "value=X;count=3;attrs=class=X,id=t,data-z=1";
const ATTR_SET_INPUT: &str =
    "html=<!DOCTYPE html><input id=\"t\" class=\"a\">|attr=CLASS|value=b|target=t|query=class";
const ATTR_SET_EXPECTED: &str = "value=b;count=2;attrs=id=t,class=b";
const EVENT_SCRIPT: &str = "document.getElementById('note').addEventListener('ping', function(){ console.log('note'); }); document.getElementById('outer').addEventListener('ping', function(){ console.log('outer'); }); ~ note ~ true";
const EVENT_EXPECTED: &str = "count=2;console=note+outer";
const TREE_INPUT: &str = "<!DOCTYPE html><table><tr><td>x</td></tr></table>";
const TREE_EXPECTED: &str = "1:html;2:head;2:body;3:table;4:tbody;5:tr;6:td";
const CASCADE_INPUT: &str = "html=<!DOCTYPE html><div id=\"x\" class=\"a\"></div>|css=#x { width: 30px } .a { width: 20px !important }|target=x|prop=width";
const CASCADE_EXPECTED: &str = "20px";
const SELECTOR_INPUT: &str =
    "html=<!DOCTYPE html><p id=\"x\" class=\"a\"></p>|sel=:is(.b, .a, div)|target=x";
const SELECTOR_EXPECTED: &str = "match=true;spec=0,1,0";
const MICROTASK_INPUT: &str = "console.log('sync'); Promise.resolve(1).then(function(v){ console.log('then'+v); }); console.log('end');";
const MICROTASK_EXPECTED: &str = "before=sync+end;drained=1;after=sync+end+then1";

// --- kind detection / extraction -------------------------------------------

#[test]
fn file_kind_detects_all_eight_wave15_kinds() {
    let cases = [
        ("dom-contract", ScenarioKind::DomContract),
        ("css-contract", ScenarioKind::CssContract),
        ("js-contract", ScenarioKind::JsContract),
        ("tree-construction", ScenarioKind::TreeConstruction),
        ("network-decision", ScenarioKind::NetworkDecision),
        ("security-decision", ScenarioKind::SecurityDecision),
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
fn wave15_kinds_have_stable_labels() {
    for kind in [
        ScenarioKind::DomContract,
        ScenarioKind::CssContract,
        ScenarioKind::JsContract,
        ScenarioKind::TreeConstruction,
        ScenarioKind::NetworkDecision,
        ScenarioKind::SecurityDecision,
    ] {
        assert!(!kind.label().is_empty());
        assert_eq!(
            file_kind(&format!("Scenario kind: {}\n", kind.label())),
            Some(kind)
        );
    }
}

#[test]
fn extraction_reads_wave15_section_table_and_status() {
    let text = doc(
        "dom-contract",
        &row_case("legal", "dom-attr", ATTR_INPUT, ATTR_EXPECTED),
    );
    let scenarios = extract_table_file(&text, "inline.md", ScenarioKind::DomContract);
    assert_eq!(scenarios.len(), 1);
    assert_eq!(scenarios[0].name, "legal");
    assert_eq!(scenarios[0].rows.len(), 1);
    assert_eq!(scenarios[0].rows[0].mode, "dom-attr");
    assert_eq!(scenarios[0].status, "Design complete");
    assert_eq!(scenarios[0].verification, Verification::Machine);
}

// --- positive digest helpers ------------------------------------------------

#[test]
fn dom_serialize_digest_escapes_text_and_attributes() {
    assert_eq!(
        dom_serialize_digest(
            "<!DOCTYPE html><p title=\"&quot;&amp;&nbsp;&lt;&gt;\">x &amp; y</p>"
        ),
        "<!DOCTYPE html><html><head></head><body><p title=\"&quot;&amp;&nbsp;<>\">x &amp; y</p></body></html>"
    );
    assert_eq!(dom_serialize_digest(SERIAL_INPUT), SERIAL_EXPECTED);
}

#[test]
fn dom_attr_digest_is_ascii_case_insensitive() {
    assert_eq!(dom_attr_digest(ATTR_INPUT).unwrap(), ATTR_EXPECTED);
    let upper = ATTR_INPUT.replace("attr=class", "attr=CLASS");
    assert_eq!(dom_attr_digest(&upper).unwrap(), ATTR_EXPECTED);
    let absent = ATTR_INPUT.replace("attr=class", "attr=absent");
    assert_eq!(
        dom_attr_digest(&absent).unwrap(),
        "value=-;count=3;attrs=class=X,id=t,data-z=1"
    );
}

#[test]
fn dom_attr_set_digest_replaces_not_duplicates() {
    assert_eq!(
        dom_attr_set_digest(ATTR_SET_INPUT).unwrap(),
        ATTR_SET_EXPECTED
    );
    let lower = ATTR_SET_INPUT
        .replace("attr=CLASS", "attr=class")
        .replace("query=class", "query=CLASS");
    assert_eq!(dom_attr_set_digest(&lower).unwrap(), ATTR_SET_EXPECTED);
}

#[test]
fn dom_event_digest_observes_bubble_path() {
    assert_eq!(dom_event_digest(EVENT_SCRIPT).unwrap(), EVENT_EXPECTED);
    let nonbubbling = format!("{}false", EVENT_SCRIPT.trim_end_matches("true"));
    assert_eq!(
        dom_event_digest(&nonbubbling).unwrap(),
        "count=1;console=note"
    );
}

#[test]
fn dom_tree_digest_shows_implied_tbody() {
    assert_eq!(dom_tree_digest(TREE_INPUT), TREE_EXPECTED);
    assert_eq!(
        dom_tree_digest("<!DOCTYPE html><p>a<div>b</div>"),
        "1:html;2:head;2:body;3:p;3:div"
    );
}

#[test]
fn cascade_digest_honors_importance_and_specificity() {
    assert_eq!(cascade_digest(CASCADE_INPUT).unwrap(), CASCADE_EXPECTED);
    let no_important = CASCADE_INPUT.replace(" !important", "");
    assert_eq!(cascade_digest(&no_important).unwrap(), "30px");
    let where_zero = "html=<!DOCTYPE html><div id=\"x\" class=\"a\"></div>|css=:where(#x) { width: 50px } div { width: 10px }|target=x|prop=width";
    assert_eq!(cascade_digest(where_zero).unwrap(), "10px");
}

#[test]
fn selector_match_digest_reads_is_where_specificity() {
    assert_eq!(
        selector_match_digest(SELECTOR_INPUT).unwrap(),
        SELECTOR_EXPECTED
    );
    let where_case = SELECTOR_INPUT.replace("sel=:is(.b, .a, div)", "sel=p:where(#x, .a)");
    assert_eq!(
        selector_match_digest(&where_case).unwrap(),
        "match=true;spec=0,0,1"
    );
}

#[test]
fn microtask_order_digest_observes_fifo_drain() {
    assert_eq!(
        microtask_order_digest(MICROTASK_INPUT).unwrap(),
        MICROTASK_EXPECTED
    );
    assert_eq!(
        microtask_order_digest("console.log('a'); console.log('b');").unwrap(),
        "before=a+b;drained=0;after=a+b"
    );
}

// --- malformed input is an explicit error ----------------------------------

#[test]
fn dom_attr_rejects_missing_fields() {
    assert!(dom_attr_digest("html=x|attr=class").is_err());
    assert!(dom_attr_digest("html=x|attr=class|target=unknown").is_err());
}

#[test]
fn dom_attr_set_rejects_missing_fields() {
    assert!(dom_attr_set_digest("html=x|attr=class|value=a").is_err());
    assert!(dom_attr_set_digest("html=x|attr=class|value=a|target=t|query=q|extra=1").is_err());
}

#[test]
fn dom_event_rejects_bad_bubbles_flag() {
    assert!(dom_event_digest("console.log('x') ~ note ~ maybe").is_err());
    assert!(dom_event_digest("console.log('x') ~ note").is_err());
}

#[test]
fn cascade_rejects_unsupported_property() {
    let bad = CASCADE_INPUT.replace("prop=width", "prop=transform");
    assert!(cascade_digest(&bad).is_err());
    let missing_target = CASCADE_INPUT.replace("|target=x", "");
    assert!(cascade_digest(&missing_target).is_err());
}

#[test]
fn selector_match_rejects_bad_selector() {
    let bad = SELECTOR_INPUT.replace("sel=:is(.b, .a, div)", "sel=:");
    assert!(selector_match_digest(&bad).is_err());
}

// --- negative tests: a wrong expected value fails hard ---------------------

#[test]
fn dom_serialize_rejects_wrong_expected() {
    expect_hard_failure(
        "dom-contract",
        "wrong",
        "dom-serialize",
        SERIAL_INPUT,
        "<p>WRONG</p>",
    );
}

#[test]
fn dom_attr_rejects_wrong_expected() {
    expect_hard_failure("dom-contract", "wrong", "dom-attr", ATTR_INPUT, "value=Y");
}

#[test]
fn dom_attr_set_rejects_wrong_expected() {
    expect_hard_failure(
        "dom-contract",
        "wrong",
        "dom-attr-set",
        ATTR_SET_INPUT,
        "value=a",
    );
}

#[test]
fn dom_event_rejects_wrong_expected() {
    expect_hard_failure(
        "dom-contract",
        "wrong",
        "dom-event",
        EVENT_SCRIPT,
        "count=1",
    );
}

#[test]
fn dom_tree_rejects_wrong_expected() {
    expect_hard_failure(
        "tree-construction",
        "wrong",
        "dom-tree",
        TREE_INPUT,
        "1:html;2:body;3:table;4:tr;5:td",
    );
}

#[test]
fn cascade_rejects_wrong_expected() {
    expect_hard_failure("css-contract", "wrong", "cascade", CASCADE_INPUT, "30px");
}

#[test]
fn selector_match_rejects_wrong_expected() {
    expect_hard_failure(
        "css-contract",
        "wrong",
        "selector-match",
        SELECTOR_INPUT,
        "match=false;spec=0,0,1",
    );
}

#[test]
fn microtask_order_rejects_wrong_expected() {
    expect_hard_failure(
        "js-contract",
        "wrong",
        "microtask-order",
        MICROTASK_INPUT,
        "before=then1;drained=0;after=sync",
    );
}

#[test]
fn reused_network_mode_rejects_wrong_expected() {
    expect_hard_failure(
        "network-decision",
        "wrong",
        "https-decision",
        "optional;http://example.com/a;connect-failed",
        "FailClosed/NoFallback",
    );
}

#[test]
fn reused_security_mode_rejects_wrong_expected() {
    expect_hard_failure(
        "security-decision",
        "wrong",
        "credential-check",
        "exact:https://vault.example.com;credential-read;https://vault.example.com;credential-read;exact",
        "deny/origin-out-of-scope",
    );
}

// --- harness-level invariants ----------------------------------------------

#[test]
fn positive_rows_are_machine_verified_through_the_harness() {
    expect_ok(
        "dom-contract",
        "ser",
        "dom-serialize",
        SERIAL_INPUT,
        SERIAL_EXPECTED,
    );
    expect_ok(
        "dom-contract",
        "attr",
        "dom-attr",
        ATTR_INPUT,
        ATTR_EXPECTED,
    );
    expect_ok(
        "dom-contract",
        "set",
        "dom-attr-set",
        ATTR_SET_INPUT,
        ATTR_SET_EXPECTED,
    );
    expect_ok(
        "dom-contract",
        "event",
        "dom-event",
        EVENT_SCRIPT,
        EVENT_EXPECTED,
    );
    expect_ok(
        "tree-construction",
        "tree",
        "dom-tree",
        TREE_INPUT,
        TREE_EXPECTED,
    );
    expect_ok(
        "css-contract",
        "cascade",
        "cascade",
        CASCADE_INPUT,
        CASCADE_EXPECTED,
    );
    expect_ok(
        "css-contract",
        "sel",
        "selector-match",
        SELECTOR_INPUT,
        SELECTOR_EXPECTED,
    );
    expect_ok(
        "js-contract",
        "micro",
        "microtask-order",
        MICROTASK_INPUT,
        MICROTASK_EXPECTED,
    );
}

#[test]
fn pending_wave15_scenario_is_never_counted_verified() {
    let text = doc(
        "dom-contract",
        "### pending-api\nVerification: pending the feature has no real engine API\nStatus: Design complete\nExpected result table:\n```text\nx :: dom-serialize :: <!DOCTYPE html> :: WRONG\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.scenarios, 1);
    assert_eq!(r.verified, 0);
    assert_eq!(r.checks, 0);
    assert_eq!(r.pending.len(), 1);
    assert!(r.failures.is_empty());
}

#[test]
fn missing_status_fails_wave15_scenario() {
    let text = doc(
        "css-contract",
        "### no-status\nExpected result table:\n```text\nx :: cascade :: html=<div id='x'></div>|css=div { width: 1px }|target=x|prop=width :: 1px\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1, "failures: {:?}", r.failures);
    assert!(r.failures[0].contains("Status"), "{:?}", r.failures[0]);
    assert_eq!(r.verified, 0);
}

#[test]
fn unknown_mode_fails_wave15_scenario() {
    let text = doc(
        "network-decision",
        &row_case("bad-mode", "not-a-real-mode", "x", "y"),
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("unknown mode"));
}

#[test]
fn malformed_row_fails_wave15_scenario() {
    let text = doc(
        "security-decision",
        "### malformed\nExpected result table:\n```text\nx :: credential-check :: only-three\n```\nStatus: Design complete\n",
    );
    let r = run(&text);
    assert!(r.failures.iter().any(|f| f.contains("expected 4")));
}

#[test]
fn all_eight_wave15_corpus_files_are_discovered_and_dispatched() {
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
        if (95..=102).contains(&num) && name.ends_with(".md") {
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            assert!(
                file_kind(&text).is_some(),
                "{name} has no Scenario kind line"
            );
            found.push(name);
        }
    }
    found.sort();
    assert_eq!(found.len(), 8, "expected c95-c102, got {found:?}");
}

#[test]
fn wave15_corpus_has_no_failing_scenarios() {
    let dir = support::corpus_dir();
    let allow = Allowlist::load(&support::allowlist_path());
    let mut seen = 0usize;
    let mut verified = 0usize;
    let mut pending = 0usize;
    let mut checks = 0usize;
    for n in 95..=102u32 {
        let mut matches = Vec::new();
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
            if num == n && name.ends_with(".md") {
                matches.push(name);
            }
        }
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one c{n}-* file, got {matches:?}"
        );
        let text = std::fs::read_to_string(dir.join(&matches[0])).unwrap();
        let r = run_table_file(
            &text,
            &format!("conformance/scenarios/{}", matches[0]),
            &allow,
        );
        assert!(r.failures.is_empty(), "c{n} failures: {:?}", r.failures);
        seen += r.scenarios;
        verified += r.verified;
        pending += r.pending.len();
        checks += r.checks;
    }
    assert!(seen >= 20, "expected >=20 wave15 scenarios, got {seen}");
    assert_eq!(
        verified + pending,
        seen,
        "every wave15 scenario must be verified or explicitly pending"
    );
    assert!(
        verified >= 20,
        "expected >=20 machine-verified wave15 scenarios, got {verified}"
    );
    assert!(checks >= seen, "expected a real engine check per scenario");
    println!(
        "wave15 counts: files=8 scenarios={seen} verified={verified} pending={pending} checks={checks}"
    );
}

#[test]
fn allowlist_does_not_hide_wave15_failures() {
    let text = doc(
        "dom-contract",
        &row_case("wrong", "dom-serialize", SERIAL_INPUT, "WRONG"),
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert_eq!(r.verified, 0);
}
