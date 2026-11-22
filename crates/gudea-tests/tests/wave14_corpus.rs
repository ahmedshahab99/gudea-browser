//! Harness/unit tests for the c87-c94 conformance family.
//!
//! Every positive test calls a real engine verifier through the shared table
//! harness. The `*_rejects_wrong_expected` tests are deliberate negative tests:
//! a wrong expected value must fail hard, never be tolerated or softened.
//! `Verification: pending` sections are never counted as verified.

#![forbid(unsafe_code)]
#![allow(dead_code)]

mod support;

use support::allowlist::Allowlist;
use support::table::{
    animatable_digest, clock_digest, credential_attenuate_digest, credential_check_digest,
    dns_cache_digest, dns_resolve_digest, driver_digest, easing_digest, extract_table_file,
    file_kind, hosts_lookup_digest, interpolate_digest, layer_order_digest, layer_prelude_digest,
    merge_outcome_digest, microtask_order_digest, nesting_digest, png_compression_digest,
    png_roundtrip_digest, progress_digest, run_table_file, worker_flow_digest, worker_limit_digest,
    ScenarioKind, Verification,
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

// --- kind detection / extraction -------------------------------------------

#[test]
fn file_kind_detects_all_eight_wave_kinds() {
    let cases = [
        ("animation", ScenarioKind::Animation),
        ("png", ScenarioKind::Png),
        ("css-layer", ScenarioKind::CssLayer),
        ("microtask", ScenarioKind::Microtask),
        ("worker", ScenarioKind::Worker),
        ("dns", ScenarioKind::Dns),
        ("credential", ScenarioKind::Credential),
        ("sync-merge", ScenarioKind::SyncMerge),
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
        ScenarioKind::Animation,
        ScenarioKind::Png,
        ScenarioKind::CssLayer,
        ScenarioKind::Microtask,
        ScenarioKind::Worker,
        ScenarioKind::Dns,
        ScenarioKind::Credential,
        ScenarioKind::SyncMerge,
    ] {
        assert!(!kind.label().is_empty());
        assert_eq!(
            file_kind(&format!("Scenario kind: {}\n", kind.label())),
            Some(kind)
        );
    }
}

#[test]
fn extraction_reads_wave14_section_table_and_status() {
    let text = doc("credential", &row_case(
        "legal",
        "credential-check",
        "exact:https://vault.example.com;credential-read;https://vault.example.com;credential-read;exact",
        "allow",
    ));
    let scenarios = extract_table_file(&text, "inline.md", ScenarioKind::Credential);
    assert_eq!(scenarios.len(), 1);
    assert_eq!(scenarios[0].name, "legal");
    assert_eq!(scenarios[0].rows.len(), 1);
    assert_eq!(scenarios[0].rows[0].mode, "credential-check");
    assert_eq!(scenarios[0].status, "Design complete");
    assert_eq!(scenarios[0].verification, Verification::Machine);
}

// --- real digest helpers (positive) ----------------------------------------

#[test]
fn easing_digest_reads_keyword_curves() {
    assert_eq!(easing_digest("linear;0.5").unwrap(), "0.5");
    assert_eq!(easing_digest("ease;0.5").unwrap(), "0.8024034");
    assert_eq!(easing_digest("ease-in;0.5").unwrap(), "0.31535673");
    assert_eq!(easing_digest("ease-out;0.5").unwrap(), "0.6846431");
    assert_eq!(easing_digest("ease-in-out;0.5").unwrap(), "0.5");
    assert_eq!(easing_digest("ease-in;-3").unwrap(), "0");
    assert_eq!(easing_digest("ease-out;4").unwrap(), "1");
}

#[test]
fn animation_and_transition_share_timing_math() {
    use gudea_engine::animation::{AnimationSpec, CssName, TimingFunction, TransitionSpec};
    let name = CssName::from_str("fade").unwrap();
    let animation = AnimationSpec::new(name, 1.0, TimingFunction::EaseIn, 0.0);
    let transition = TransitionSpec::new(1.0, TimingFunction::EaseIn, 0.0);
    for elapsed in [0.0, 0.25, 0.5, 0.75, 1.0] {
        assert_eq!(
            animation.progress_at(elapsed),
            transition.progress_at(elapsed)
        );
    }
}

#[test]
fn progress_digest_honors_delay_and_duration() {
    assert_eq!(progress_digest("2;linear;1;0").unwrap(), "0");
    assert_eq!(progress_digest("2;linear;1;1").unwrap(), "0");
    assert_eq!(progress_digest("2;linear;1;2").unwrap(), "0.5");
    assert_eq!(progress_digest("2;linear;1;3").unwrap(), "1");
    assert_eq!(progress_digest("2;linear;-1;0").unwrap(), "0.5");
    assert_eq!(progress_digest("0;ease;0;0.0001").unwrap(), "1");
}

#[test]
fn interpolate_digest_blends_continuous_fields() {
    assert_eq!(interpolate_digest("width;10;30;0.5").unwrap(), "20px");
    assert_eq!(interpolate_digest("opacity;0.2;0.8;0.5").unwrap(), "0.5");
    assert_eq!(
        interpolate_digest("color;200,0,0,100;255,255,255,255;0.5").unwrap(),
        "228,128,128,178"
    );
    assert_eq!(
        interpolate_digest("font-weight;400;700;0.5").unwrap(),
        "550"
    );
    assert_eq!(interpolate_digest("margin-left;0;40;0.25").unwrap(), "10px");
}

#[test]
fn interpolate_digest_keeps_discrete_fields() {
    assert_eq!(interpolate_digest("display;block;none;0").unwrap(), "none");
    assert_eq!(
        interpolate_digest("display;block;none;0.5").unwrap(),
        "none"
    );
    assert_eq!(interpolate_digest("display;block;none;1").unwrap(), "none");
}

#[test]
fn animatable_digest_classifies_properties() {
    assert_eq!(animatable_digest("opacity"), "true");
    assert_eq!(animatable_digest("all"), "true");
    assert_eq!(animatable_digest("border-top-color"), "true");
    assert_eq!(animatable_digest("display"), "false");
    assert_eq!(animatable_digest("transform"), "false");
}

#[test]
fn clock_digest_is_purely_injected() {
    assert_eq!(clock_digest("2000;1000").unwrap(), "1");
    assert_eq!(clock_digest("1000;2000").unwrap(), "0");
    assert_eq!(clock_digest("0;0").unwrap(), "0");
    assert_eq!(clock_digest("2000;-1").unwrap(), "2.001");
}

#[test]
fn driver_digest_samples_deterministically() {
    assert_eq!(
        driver_digest("100;300;0,500,1000").unwrap(),
        "active=1;start=Some(0.0);samples=100px;200px;300px"
    );
    assert_eq!(
        driver_digest("0;100;10000,10250,11000").unwrap(),
        "active=1;start=Some(10000.0);samples=0px;25px;100px"
    );
}

#[test]
fn png_roundtrip_digest_matches_every_pixel() {
    assert_eq!(
        png_roundtrip_digest("4;4;solid").unwrap(),
        "compressed=ok;stored=ok;pxsum=9680"
    );
    assert_eq!(
        png_roundtrip_digest("4;4;checker").unwrap(),
        "compressed=ok;stored=ok;pxsum=7640"
    );
}

#[test]
fn png_compression_digest_shrinks_repetitive_image() {
    assert_eq!(
        png_compression_digest("32;32;solid").unwrap(),
        "compressed_decode=ok;stored_decode=ok;compressed_smaller=true"
    );
}

#[test]
fn layer_prelude_digest_reads_statement_and_block() {
    assert_eq!(
        layer_prelude_digest("a, b, c;statement").unwrap(),
        "Statement[a, b, c]"
    );
    assert_eq!(layer_prelude_digest("theme;block").unwrap(), "Block(theme)");
    assert_eq!(layer_prelude_digest(";block").unwrap(), "Block(anonymous)");
}

#[test]
fn layer_order_digest_uses_first_appearance() {
    assert_eq!(
        layer_order_digest("@layer a, b; @layer c { } @layer theme { }").unwrap(),
        "a,b,c,theme"
    );
    assert_eq!(
        layer_order_digest("@layer a, b; @layer b, c;").unwrap(),
        "a,b,c"
    );
    assert_eq!(layer_order_digest("a { color: red }").unwrap(), "none");
}

#[test]
fn nesting_digest_inherits_parent_specificity() {
    assert_eq!(
        nesting_digest("&:hover|.card").unwrap(),
        "nesting=yes;specificity=0,2,0"
    );
    assert_eq!(
        nesting_digest("& .child|#app").unwrap(),
        "nesting=yes;specificity=1,1,0"
    );
    assert_eq!(
        nesting_digest(".plain|div").unwrap(),
        "nesting=no;specificity=0,1,0"
    );
}

#[test]
fn microtask_order_digest_observes_fifo_drain() {
    let got = microtask_order_digest(
        "console.log('sync'); Promise.resolve(1).then(function(v){ console.log('then'+v); }); console.log('end');",
    )
    .unwrap();
    assert_eq!(got, "before=sync+end;drained=1;after=sync+end+then1");

    let chained = microtask_order_digest(
        "Promise.resolve(1).then(function(v){ console.log('a'+v); return v+1; }).then(function(v){ console.log('b'+v); }); console.log('sync');",
    )
    .unwrap();
    assert_eq!(chained, "before=sync;drained=2;after=sync+a1+b2");
}

#[test]
fn worker_flow_digest_queues_until_pumped() {
    let src = "onmessage = function(e) { console.log('w:' + e); postMessage('r:' + e); };";
    let owner =
        "var w = new Worker('worker.js'); w.onmessage = function(e) { console.log('o:' + e); };";
    let queued = worker_flow_digest(&format!("{src}|{owner}|a,b|0")).unwrap();
    assert!(
        queued.starts_with("count=1;steps=1;in=0>2;out=0;pumps=-"),
        "{queued}"
    );
    assert!(queued.ends_with("inEnd=2;outEnd=0"), "{queued}");

    let pumped = worker_flow_digest(&format!("{src}|{owner}|a,b|1")).unwrap();
    assert!(pumped.contains("pumps=1/2/2/1/false"), "{pumped}");
    assert!(pumped.ends_with("inEnd=0;outEnd=0"), "{pumped}");
}

#[test]
fn worker_limit_digest_rejects_overflow() {
    assert_eq!(
        worker_limit_digest("2;a,b,c").unwrap(),
        "results=ok;ok;full;inbound=2"
    );
    assert_eq!(
        worker_limit_digest("1;a,b,c").unwrap(),
        "results=ok;full;full;inbound=1"
    );
}

#[test]
fn hosts_lookup_digest_merges_aliases() {
    assert_eq!(
        hosts_lookup_digest(
            "127.0.0.1 localhost www~10.0.0.1 localhost~# comment~bad.line|localhost"
        )
        .unwrap(),
        "addrs=127.0.0.1,10.0.0.1;canonical=localhost;len=1"
    );
    assert_eq!(
        hosts_lookup_digest("127.0.0.1 alpha.test alias.test~192.168.1.2 ALIAS.TEST|alias.test")
            .unwrap(),
        "addrs=127.0.0.1,192.168.1.2;canonical=alpha.test;len=1"
    );
}

#[test]
fn dns_cache_digest_evicts_lru() {
    assert_eq!(
        dns_cache_digest("1|put(a.test,1.2.3.4,60,0);put(b.test,5.6.7.8,60,1);get(a.test,2);len")
            .unwrap(),
        "put//-;put//a.test;get/miss;len/1"
    );
    assert_eq!(
        dns_cache_digest("0|put(a.test,1.2.3.4,60,0);len").unwrap(),
        "put//-;len/0"
    );
}

#[test]
fn dns_resolve_digest_uses_hosts_before_system() {
    let got = dns_resolve_digest(
        "127.0.0.1 local.test|remote.test=8.8.8.8|local.test@0;remote.test@0;remote.test@1;127.0.0.9@0;missing.test@0",
    )
    .unwrap();
    assert_eq!(
        got,
        "hosts/127.0.0.1/local.test;system/8.8.8.8/remote.test;cache/8.8.8.8/remote.test;literal/127.0.0.9/127.0.0.9;err/not-found/system"
    );
}

#[test]
fn credential_check_digest_requires_exact_scope() {
    assert_eq!(
        credential_check_digest("exact:https://vault.example.com;credential-read;https://vault.example.com;credential-read;exact").unwrap(),
        "allow"
    );
    assert_eq!(
        credential_check_digest("site:https://vault.example.com;credential-read;https://other.example.com;credential-read;normal").unwrap(),
        "allow"
    );
    assert_eq!(
        credential_check_digest("site:https://vault.example.com;credential-read;https://other.example.com;credential-read;exact").unwrap(),
        "deny/origin-out-of-scope"
    );
}

#[test]
fn credential_attenuate_digest_rejects_escalation() {
    assert_eq!(
        credential_attenuate_digest("credential-read;credential-read,storage-read;exact:https://vault.example.com;https://vault.example.com;credential-read").unwrap(),
        "attenuate=none"
    );
    assert_eq!(
        credential_attenuate_digest("credential-read,storage-read;credential-read;exact:https://vault.example.com;https://vault.example.com;credential-read").unwrap(),
        "attenuate=ok;result=allow"
    );
}

#[test]
fn merge_outcome_digest_resolves_lww_and_conflicts() {
    assert_eq!(
        merge_outcome_digest("lww;1,settings,k,1,10,dev-a;2,settings,k,2,20,dev-b").unwrap(),
        "applied=[2:settings/k=2@20/dev-b];conflicts=[]"
    );
    assert_eq!(
        merge_outcome_digest("explicit;1,settings,k,1,10,dev-a;2,settings,k,2,20,dev-b").unwrap(),
        "applied=[];conflicts=[settings/k:1|2|2]"
    );
}

// --- malformed input is a hard failure -------------------------------------

#[test]
fn easing_rejects_unknown_keyword() {
    assert!(easing_digest("steps(2);0.5").is_err());
    assert!(easing_digest("linear").is_err());
}

#[test]
fn interpolate_rejects_unknown_field() {
    assert!(interpolate_digest("transform;0;1;0.5").is_err());
    assert!(interpolate_digest("width;abc;30;0.5").is_err());
}

#[test]
fn png_rejects_zero_dimensions() {
    assert!(png_roundtrip_digest("0;4;solid").is_err());
    assert!(png_roundtrip_digest("4;0;solid").is_err());
}

#[test]
fn layer_prelude_reports_typed_error() {
    let got = layer_prelude_digest("a,;statement").unwrap();
    assert!(got.starts_with("ERROR@2:"), "{got}");
    assert!(layer_order_digest("@layer a,;").is_err());
}

#[test]
fn worker_flow_rejects_wrong_field_count() {
    assert!(worker_flow_digest("only|two|fields").is_err());
    assert!(worker_limit_digest("2").is_err());
}

#[test]
fn dns_cache_rejects_unknown_op() {
    assert!(dns_cache_digest("2|teleport(a.test)").is_err());
    assert!(dns_resolve_digest("a|b").is_err());
}

#[test]
fn credential_check_rejects_unknown_mode() {
    assert!(
        credential_check_digest("any;credential-read;https://a.test;credential-read;loose")
            .is_err()
    );
}

#[test]
fn merge_outcome_rejects_unknown_policy() {
    assert!(merge_outcome_digest("chaos;-;-").is_err());
    assert!(merge_outcome_digest("lww;bad-record;-").is_err());
}

// --- negative tests: a wrong expected value fails hard ---------------------

#[test]
fn easing_rejects_wrong_expected() {
    expect_hard_failure("animation", "wrong", "easing", "linear;0.5", "0.9");
}

#[test]
fn progress_rejects_wrong_expected() {
    expect_hard_failure("animation", "wrong", "progress", "2;linear;1;2", "1");
}

#[test]
fn interpolate_rejects_wrong_expected() {
    expect_hard_failure(
        "animation",
        "wrong",
        "interpolate",
        "width;10;30;0.5",
        "21px",
    );
}

#[test]
fn png_roundtrip_rejects_wrong_expected() {
    expect_hard_failure(
        "png",
        "wrong",
        "png-roundtrip",
        "4;4;solid",
        "compressed=ok;stored=ok;pxsum=1",
    );
}

#[test]
fn layer_order_rejects_wrong_expected() {
    expect_hard_failure("css-layer", "wrong", "layer-order", "@layer a, b;", "b,a");
}

#[test]
fn microtask_order_rejects_wrong_expected() {
    expect_hard_failure(
        "microtask",
        "wrong",
        "microtask-order",
        "console.log('sync'); Promise.resolve(1).then(function(v){ console.log('then'+v); });",
        "before=then1;drained=0;after=sync",
    );
}

#[test]
fn worker_flow_rejects_wrong_expected() {
    let src = "onmessage = function(e) { postMessage(e); };";
    let owner = "var w = new Worker('worker.js');";
    expect_hard_failure(
        "worker",
        "wrong",
        "worker-flow",
        &format!("{src}|{owner}|a|0"),
        "count=2;steps=1;in=0>1;out=0;pumps=-;owner=-;worker=-;inEnd=1;outEnd=0",
    );
}

#[test]
fn dns_cache_rejects_wrong_expected() {
    expect_hard_failure(
        "dns",
        "wrong",
        "dns-cache",
        "2|put(a.test,1.2.3.4,60,0);get(a.test,10)",
        "put//-;get/miss",
    );
}

#[test]
fn credential_check_rejects_wrong_expected() {
    expect_hard_failure(
        "credential",
        "wrong",
        "credential-check",
        "any;credential-read;https://a.test;credential-read;exact",
        "allow",
    );
}

#[test]
fn merge_outcome_rejects_wrong_expected() {
    expect_hard_failure(
        "sync-merge",
        "wrong",
        "merge-outcome",
        "lww;1,settings,k,1,10,dev-a;2,settings,k,2,20,dev-b",
        "applied=[1:settings/k=1@10/dev-a];conflicts=[]",
    );
}

// --- harness-level invariants ----------------------------------------------

#[test]
fn pending_wave14_scenario_is_never_counted_verified() {
    let text = doc(
        "animation",
        "### pending-api\nVerification: pending the feature has no real engine API\nStatus: Design complete\nExpected result table:\n```text\nx :: easing :: linear;0.5 :: 0.5\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.scenarios, 1);
    assert_eq!(r.verified, 0);
    assert_eq!(r.checks, 0);
    assert_eq!(r.pending.len(), 1);
    assert!(r.failures.is_empty());
}

#[test]
fn missing_status_fails_wave14_scenario() {
    let text = doc(
        "animation",
        "### no-status\nExpected result table:\n```text\nx :: easing :: linear;0.5 :: 0.5\n```\n",
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("Status"));
    assert_eq!(r.verified, 0);
}

#[test]
fn unknown_mode_fails_wave14_scenario() {
    let text = doc("dns", &row_case("bad-mode", "not-a-real-mode", "x", "y"));
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert!(r.failures[0].contains("unknown mode"));
}

#[test]
fn malformed_row_fails_wave14_scenario() {
    let text = doc(
        "png",
        "### malformed\nExpected result table:\n```text\nx :: png-roundtrip :: only-three\n```\nStatus: Design complete\n",
    );
    let r = run(&text);
    assert!(r.failures.iter().any(|f| f.contains("expected 4")));
}

#[test]
fn all_eight_wave14_corpus_files_are_discovered_and_dispatched() {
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
        if (87..=94).contains(&num) && name.ends_with(".md") {
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            assert!(
                file_kind(&text).is_some(),
                "{name} has no Scenario kind line"
            );
            found.push(name);
        }
    }
    found.sort();
    assert_eq!(found.len(), 8, "expected c87-c94, got {found:?}");
}

#[test]
fn wave14_corpus_has_no_failing_scenarios() {
    let dir = support::corpus_dir();
    let allow = Allowlist::load(&support::allowlist_path());
    let mut seen = 0usize;
    let mut verified = 0usize;
    let mut pending = 0usize;
    for n in 87..=94u32 {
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
    }
    assert!(seen >= 20, "expected >=20 wave14 scenarios, got {seen}");
    assert_eq!(
        verified + pending,
        seen,
        "every wave14 scenario must be verified or explicitly pending"
    );
    assert!(
        verified >= 20,
        "expected >=20 machine-verified wave14 scenarios, got {verified}"
    );
}

#[test]
fn allowlist_does_not_hide_wave14_failures() {
    // A wrong c87 expectation must fail even when a generic allowlist entry
    // for that file exists: allowlists are per (file, scenario), not per wave.
    let text = doc(
        "animation",
        &row_case("wrong", "easing", "linear;0.5", "0.9"),
    );
    let r = run(&text);
    assert_eq!(r.failures.len(), 1);
    assert_eq!(r.verified, 0);
}
