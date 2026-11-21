//! Unit tests for the c61+ conformance verifiers.
//!
//! Inline tables are executed through the same extraction and verification
//! path as the real corpus. Correct rows must verify; wrong rows must fail
//! hard. Nothing is mocked and no check is weakened to force a pass.

#![forbid(unsafe_code)]
#![allow(dead_code)]

mod support;

use support::allowlist::Allowlist;
use support::table::{file_kind, run_table_file, ScenarioKind};

fn doc(kind: &str, body: &str) -> String {
    format!("# Inline scenario\n\nScenario kind: {kind}\n\n{body}")
}

fn rows_case(name: &str, rows: &[(&str, &str, &str, &str)]) -> String {
    let mut s = format!(
        "### {name}\nExpected result table:\n```text\n# name :: mode :: input :: expected\n"
    );
    for (label, mode, input, expected) in rows {
        s.push_str(&format!("{label} :: {mode} :: {input} :: {expected}\n"));
    }
    s.push_str("```\nOracle: real engine call.\nStatus: Design complete\n");
    s
}

fn run(text: &str) -> support::table::TableRun {
    run_table_file(
        text,
        "conformance/scenarios/inline.md",
        &Allowlist::default(),
    )
}

#[test]
fn file_kind_detects_https_and_cache() {
    assert_eq!(
        file_kind("Scenario kind: https-first\n"),
        Some(ScenarioKind::HttpsFirst)
    );
    assert_eq!(
        file_kind("Scenario kind: https-first-decision\n"),
        Some(ScenarioKind::HttpsFirst)
    );
    assert_eq!(
        file_kind("Scenario kind: cache\n"),
        Some(ScenarioKind::Cache)
    );
    assert_eq!(
        file_kind("Scenario kind: http-cache\n"),
        Some(ScenarioKind::Cache)
    );
}

#[test]
fn file_kind_detects_webapi_storage_float_and_fetch() {
    assert_eq!(
        file_kind("Scenario kind: webapi-console\n"),
        Some(ScenarioKind::WebConsole)
    );
    assert_eq!(
        file_kind("Scenario kind: webapi-timer\n"),
        Some(ScenarioKind::WebTimer)
    );
    assert_eq!(
        file_kind("Scenario kind: web-storage\n"),
        Some(ScenarioKind::WebStorage)
    );
    assert_eq!(
        file_kind("Scenario kind: float\n"),
        Some(ScenarioKind::Float)
    );
    assert_eq!(
        file_kind("Scenario kind: fetch-url\n"),
        Some(ScenarioKind::FetchUrl)
    );
}

#[test]
fn https_decision_rows_match_the_engine() {
    let r = run(&doc(
        "https-first",
        &rows_case(
            "table",
            &[
                (
                    "disabled",
                    "https-decision",
                    "disabled;http://example.com/a;initial",
                    "Http/PolicyDisabled",
                ),
                (
                    "optional",
                    "https-decision",
                    "optional;http://example.com/a;connect-failed",
                    "Http/ConnectFailureFallback",
                ),
                (
                    "always",
                    "https-decision",
                    "always;http://example.com/a;initial",
                    "Https/Upgrade",
                ),
                (
                    "loopback",
                    "https-decision",
                    "always;http://localhost/x;initial",
                    "Http/LocalhostExempt",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 4);
    assert_eq!(r.verified, 1);
}

#[test]
fn https_decision_wrong_value_fails_hard() {
    let r = run(&doc(
        "https-first",
        &rows_case(
            "bad",
            &[(
                "bad",
                "https-decision",
                "always;http://example.com/a;initial",
                "Http/PolicyDisabled",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
    assert_eq!(r.verified, 0);
}

#[test]
fn https_decision_malformed_input_fails_hard() {
    let r = run(&doc(
        "https-first",
        &rows_case(
            "bad",
            &[(
                "bad",
                "https-decision",
                "always;http://example.com/a",
                "Https/Upgrade",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("needs mode;url;attempt"));
}

#[test]
fn https_helpers_match_the_engine() {
    let r = run(&doc(
        "https-first",
        &rows_case(
            "helpers",
            &[
                (
                    "rewrite",
                    "https-rewrite",
                    "http://example.com/a",
                    "https://example.com/a",
                ),
                (
                    "no-rewrite",
                    "https-rewrite",
                    "https://example.com/a",
                    "none",
                ),
                ("local", "local-host", "LOCALHOST", "true"),
                ("remote", "local-host", "example.com", "false"),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 4);
}

#[test]
fn cache_control_digest_matches_the_engine() {
    let r = run(&doc(
        "cache",
        &rows_case(
            "directives",
            &[
                ("max-age", "cache-control", "max-age=100", "max-age=100"),
                (
                    "all",
                    "cache-control",
                    "max-age=60, no-store, no-cache, must-revalidate",
                    "max-age=60/no-store/no-cache/must-revalidate",
                ),
                ("unknown", "cache-control", "s-maxage=99, private", "none"),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 3);
    assert_eq!(r.verified, 1);
}

#[test]
fn cache_lookup_rows_match_the_engine() {
    let r = run(&doc(
        "cache",
        &rows_case(
            "lookup",
            &[
                ("miss", "cache-lookup", "-|1000|1000", "Miss"),
                (
                    "hit",
                    "cache-lookup",
                    "Cache-Control=max-age=100|1000|1001",
                    "Hit",
                ),
                (
                    "stale",
                    "cache-lookup",
                    "Cache-Control=max-age=5|1000|1010",
                    "StaleAllowed",
                ),
                (
                    "revalidate",
                    "cache-lookup",
                    "Cache-Control=max-age=5, must-revalidate|1000|1010",
                    "Revalidate",
                ),
                (
                    "no-store",
                    "cache-lookup",
                    "Cache-Control=no-store|1000|1000",
                    "Miss",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 5);
}

#[test]
fn cache_age_and_lifetime_rows_match_the_engine() {
    let r = run(&doc(
        "cache",
        &rows_case(
            "time",
            &[
                (
                    "resident",
                    "cache-age",
                    "Cache-Control=max-age=100|1000|1010",
                    "10",
                ),
                (
                    "age",
                    "cache-age",
                    "Cache-Control=max-age=100;Age=20|1000|1000",
                    "20",
                ),
                (
                    "lifetime",
                    "cache-lifetime",
                    "Cache-Control=max-age=100|1000|1000",
                    "100",
                ),
                (
                    "no-freshness",
                    "cache-lifetime",
                    "Last-Modified=Wed, 21 Oct 2015 07:28:00 GMT|1000|1000",
                    "none",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 4);
}

#[test]
fn cache_lookup_wrong_value_fails_hard() {
    let r = run(&doc(
        "cache",
        &rows_case("bad", &[("bad", "cache-lookup", "-|1000|1000", "Hit")]),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn console_rows_match_the_real_runtime() {
    let r = run(&doc(
        "webapi-console",
        &rows_case(
            "console",
            &[
                ("number", "console", "console.log(1 + 1)", "2"),
                (
                    "multi",
                    "console",
                    "console.log('x', 42, true)",
                    "x 42 true",
                ),
                (
                    "aliases",
                    "console",
                    "console.info('i');console.warn('w')",
                    "i | w",
                ),
                ("none", "console", "var x = 1", "-"),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    // One check for the real `Runtime::eval`, one for the console comparison.
    assert_eq!(r.checks, 8);
}

#[test]
fn console_wrong_value_fails_hard() {
    let r = run(&doc(
        "webapi-console",
        &rows_case("bad", &[("bad", "console", "console.log('x')", "y")]),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn console_script_error_fails_hard() {
    let r = run(&doc(
        "webapi-console",
        &rows_case("err", &[("err", "console", "null.x;", "-")]),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("script raised"));
}

#[test]
fn timer_rows_match_the_real_runtime() {
    let r = run(&doc(
        "webapi-timer",
        &rows_case(
            "timers",
            &[
                ("single", "timer", "setTimeout(() => console.log('tick'), 10)|10", "1,1,0,tick"),
                ("ordered", "timer", "setTimeout(() => console.log('late'), 20);setTimeout(() => console.log('early'), 5)|5,20", "2,2,0,early+late"),
                ("cancel", "timer", "var id = setTimeout(() => console.log('no'), 5);clearTimeout(id)|10", "0,0,0,-"),
                ("none", "timer", "var x = 1|10", "0,0,0,-"),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    // One check for the real `Runtime::eval`, one for the timer-state digest.
    assert_eq!(r.checks, 8);
}

#[test]
fn timer_wrong_value_fails_hard() {
    let r = run(&doc(
        "webapi-timer",
        &rows_case(
            "bad",
            &[(
                "bad",
                "timer",
                "setTimeout(() => console.log('x'), 5)|5",
                "9,9,9,x",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn origin_rows_match_the_engine() {
    let r = run(&doc(
        "web-storage",
        &rows_case(
            "origins",
            &[
                (
                    "key",
                    "origin-key",
                    "https://example.com/a",
                    "https://example.com",
                ),
                (
                    "key-port",
                    "origin-key",
                    "https://example.com:8443/a",
                    "https://example.com:8443",
                ),
                (
                    "same",
                    "origin-relation",
                    "https://example.com/a;https://example.com:443/b",
                    "same-origin",
                ),
                (
                    "site",
                    "origin-relation",
                    "https://news.example.com;https://shop.example.com",
                    "same-site",
                ),
                (
                    "site-key",
                    "origin-site-key",
                    "https://deep.a.example.com:8443/x",
                    "https://example.com",
                ),
                (
                    "rd",
                    "registrable-domain",
                    "a.example.co.uk",
                    "example.co.uk",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 6);
}

#[test]
fn origin_relation_wrong_value_fails_hard() {
    let r = run(&doc(
        "web-storage",
        &rows_case(
            "bad",
            &[(
                "bad",
                "origin-relation",
                "http://a.test;https://b.test",
                "same-origin",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn storage_capability_rows_match_the_engine() {
    let r = run(&doc(
        "web-storage",
        &rows_case(
            "capability",
            &[
                (
                    "allow",
                    "storage-capability",
                    "exact:https://example.com;storage-read;https://example.com/page;storage-read",
                    "allow",
                ),
                (
                    "scope",
                    "storage-capability",
                    "exact:https://example.com;storage-read;https://other.example;storage-read",
                    "deny/origin-out-of-scope",
                ),
                (
                    "op",
                    "storage-capability",
                    "exact:https://example.com;storage-read;https://example.com;storage-write",
                    "deny/operation-not-granted",
                ),
                (
                    "site",
                    "storage-capability",
                    "site:https://example.com;storage-write;https://news.example.com;storage-write",
                    "allow",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 4);
}

#[test]
fn storage_capability_wrong_value_fails_hard() {
    let r = run(&doc(
        "web-storage",
        &rows_case(
            "bad",
            &[(
                "bad",
                "storage-capability",
                "any;-;https://x.test;storage-read",
                "allow",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn url_parse_and_redirect_rows_match_the_engine() {
    let r = run(&doc(
        "fetch-url",
        &rows_case(
            "urls",
            &[
                (
                    "parse",
                    "url-parse",
                    "http://example.com/a",
                    "http|example.com|80|example.com|/a",
                ),
                (
                    "fragment",
                    "url-parse",
                    "https://example.test/p?q=1#frag",
                    "https|example.test|443|example.test|/p?q=1",
                ),
                (
                    "absolute",
                    "url-redirect",
                    "https://example.test/a/b;http://other.test/z;0;10",
                    "http://other.test/z",
                ),
                (
                    "relative",
                    "url-redirect",
                    "http://example.test/a/b/c;../d;0;10",
                    "http://example.test/a/d",
                ),
                (
                    "limit",
                    "url-redirect",
                    "http://a.test/x;/y;10;10",
                    "ERROR:RedirectLimit(10)",
                ),
                ("301", "redirect-status", "301", "true"),
                (
                    "policy",
                    "fetch-policy",
                    "http://example.test/a;optional",
                    "https://example.test/a",
                ),
            ],
        ),
    ));
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.checks, 7);
}

#[test]
fn url_parse_wrong_value_fails_hard() {
    let r = run(&doc(
        "fetch-url",
        &rows_case(
            "bad",
            &[(
                "bad",
                "url-parse",
                "http://example.com/a",
                "ftp|bad|1|bad|/",
            )],
        ),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn unknown_mode_is_a_hard_failure() {
    let r = run(&doc(
        "https-first",
        &rows_case("bad", &[("bad", "not-a-mode", "x", "y")]),
    ));
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("unknown mode"));
}

#[test]
fn pending_float_scenario_is_never_counted_as_verified() {
    let text = doc(
        "float",
        "### float-pending\nVerification: pending gudea-layout does not implement floats\nOracle: design only\nStatus: Pending\nExpected result table:\n```text\nx :: float-geometry :: 200x100|40x30|float=left :: 0,0,40,30\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.scenarios, 1);
    assert_eq!(r.verified, 0);
    assert_eq!(r.checks, 0);
    assert_eq!(r.pending.len(), 1);
    assert!(r.failures.is_empty());
}

#[test]
fn float_row_with_wrong_expected_value_hard_fails() {
    let r = run(&doc(
        "float",
        &rows_case(
            "float",
            &[(
                "float",
                "float-geometry",
                "200x100|40x30|float=left",
                "999,999,999,999",
            )],
        ),
    ));
    assert!(!r.failures.is_empty(), "wrong geometry must fail hard");
    assert!(
        r.failures[0].contains("differs"),
        "unexpected failure: {:?}",
        r.failures
    );
    assert_eq!(r.verified, 0);
}

#[test]
fn real_corpus_c61_through_c68_are_recognised_and_verified() {
    let dir = support::corpus_dir();
    for n in 61..=68u32 {
        let mut path = None;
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
                path = Some(entry.path());
                break;
            }
        }
        let path = path.unwrap_or_else(|| panic!("corpus file c{n} is missing"));
        let text = std::fs::read_to_string(&path).unwrap();
        let kind = file_kind(&text).unwrap_or_else(|| panic!("c{n} has no Scenario kind line"));
        let r = run_table_file(
            &text,
            &format!("conformance/scenarios/c{n}.md"),
            &Allowlist::default(),
        );
        assert!(r.scenarios > 0, "c{n} has no scenarios");
        {
            assert!(r.checks > 0, "c{n} executed no engine checks");
            assert!(
                r.failures.is_empty(),
                "c{n} has real mismatches: {:?}",
                r.failures
            );
            assert_eq!(r.verified, r.scenarios, "c{n} has unverified scenarios");
            let _ = kind;
        }
    }
}
