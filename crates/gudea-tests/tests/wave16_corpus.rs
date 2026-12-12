//! c103-c110 conformance coverage for this wave.
//!
//! The real corpus files live in `conformance/scenarios/` and are executed by
//! `conformance_runner.rs::run_conformance`. This file adds focused oracles that
//! call the new table modes directly, plus synthetic *wrong-expected-value*
//! negatives: they prove the harness reports a real mismatch instead of
//! silently accepting a row. Pending sections are never counted as verified.

mod support;

use std::path::{Path, PathBuf};

use support::allowlist::Allowlist;
use support::table::{
    gpu_quad_digest, h2_fetch_digest, h2_frame_digest, h2_settings_digest, microtask_queue_digest,
    placement_join_digest, placement_transfer_digest, run_table_file, TableRun,
};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/scenarios")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(corpus_dir().join(name))
        .unwrap_or_else(|e| panic!("cannot read {name}: {e}"))
}

fn run(name: &str) -> TableRun {
    let allow = Allowlist::default();
    run_table_file(
        &read(name),
        &format!("conformance/scenarios/{name}"),
        &allow,
    )
}

fn assert_clean(run: &TableRun, name: &str) {
    assert!(
        run.failures.is_empty(),
        "{name}: unexpected conformance failures:\n{}",
        run.failures.join("\n\n")
    );
    assert!(run.scenarios > 0, "{name}: no scenarios discovered");
}

/// Builds a one-row inline corpus so a negative can flow through the *whole*
/// extraction → verification pipeline, not just a digest helper.
fn run_inline(kind: &str, mode: &str, input: &str, expected: &str) -> TableRun {
    let text = format!(
        "Scenario kind: {kind}\n\n### Synthetic row\n\nStatus: verified\n\nResult table:\n\n```\nrow :: {mode} :: {input} :: {expected}\n```\n"
    );
    run_table_file(&text, "synthetic-negative.md", &Allowlist::default())
}

// ---- discovery + honest counts -------------------------------------------

#[test]
fn c103_through_c110_files_are_discovered() {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(corpus_dir()).unwrap().flatten() {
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
        if (103..=110).contains(&num) && name.ends_with(".md") {
            names.push(name);
        }
    }
    names.sort();
    assert_eq!(names.len(), 8, "expected c103-c110, got {names:?}");
}

#[test]
fn wave16_counts_are_honest() {
    let names = [
        "c103-async-microtask-ordering.md",
        "c104-h2-fetch-decisions.md",
        "c105-site-isolation-placement.md",
        "c106-gpu-quad-translation.md",
        "c107-messageport-scheduling.md",
        "c108-pagination-geometry.md",
        "c109-svg-mathml-tree-shape.md",
        "c110-accessibility-roles.md",
    ];
    let mut seen = 0usize;
    let mut verified = 0usize;
    let mut pending = 0usize;
    let mut checks = 0usize;
    let allow = Allowlist::default();
    for name in names {
        let r = run_table_file(
            &read(name),
            &format!("conformance/scenarios/{name}"),
            &allow,
        );
        assert_clean(&r, name);
        seen += r.scenarios;
        verified += r.verified;
        pending += r.pending.len();
        checks += r.checks;
    }
    // No skipped sections in these files: every scenario is verified or
    // explicitly pending.
    assert_eq!(
        verified + pending,
        seen,
        "every scenario must be verified or explicitly pending"
    );
    assert_eq!(verified, 19, "expected 19 verified, got {verified}");
    assert_eq!(pending, 0, "expected 0 pending, got {pending}");
    assert!(checks >= 40, "expected real engine checks, got {checks}");
}

// ---- per-file conformance -------------------------------------------------

#[test]
fn c103_microtasks_and_async_are_machine_verified() {
    let r = run("c103-async-microtask-ordering.md");
    assert_clean(&r, "c103");
    assert_eq!(
        r.verified, 3,
        "c103 host microtask, await-continuation, and timer-vs-job sections must verify"
    );
    assert!(
        r.pending.is_empty(),
        "c103 must have no pending sections: {:?}",
        r.pending
    );
}

#[test]
fn c104_h2_decisions_are_machine_verified() {
    let r = run("c104-h2-fetch-decisions.md");
    assert_clean(&r, "c104");
    assert_eq!(r.verified, 4, "all four c104 sections must verify");
    assert!(r.pending.is_empty());
}

#[test]
fn c105_placement_decisions_are_machine_verified() {
    let r = run("c105-site-isolation-placement.md");
    assert_clean(&r, "c105");
    assert_eq!(r.verified, 2);
    assert!(r.pending.is_empty());
}

#[test]
fn c106_gpu_translation_is_machine_verified() {
    let r = run("c106-gpu-quad-translation.md");
    assert_clean(&r, "c106");
    assert_eq!(r.verified, 3, "c106 has three verified sections");
    assert!(r.pending.is_empty());
}

#[test]
fn c107_messageport_is_machine_verified() {
    let r = run("c107-messageport-scheduling.md");
    assert_clean(&r, "c107");
    assert_eq!(r.verified, 2, "both c107 sections must verify");
    assert!(
        r.pending.is_empty(),
        "c107 must have no pending sections: {:?}",
        r.pending
    );
}

#[test]
fn c108_pagination_is_machine_verified() {
    let r = run("c108-pagination-geometry.md");
    assert_clean(&r, "c108");
    assert_eq!(r.verified, 1, "c108 pagination section must verify");
    assert!(r.pending.is_empty(), "c108 must have no pending sections");
}

#[test]
fn c109_foreign_tree_is_machine_verified() {
    let r = run("c109-svg-mathml-tree-shape.md");
    assert_clean(&r, "c109");
    assert_eq!(r.verified, 2, "both c109 sections must verify");
    assert!(r.pending.is_empty(), "c109 must have no pending sections");
}

#[test]
fn c110_a11y_roles_are_machine_verified() {
    let r = run("c110-accessibility-roles.md");
    assert_clean(&r, "c110");
    assert_eq!(r.verified, 2, "both c110 sections must verify");
    assert!(r.pending.is_empty(), "c110 must have no pending sections");
}

// ---- focused positive oracles --------------------------------------------

#[test]
fn oracle_microtask_fifo_with_nested_job() {
    assert_eq!(
        microtask_queue_digest("a,b>c,d").unwrap(),
        "before=3;order=a,b,d,c;drained=4;after=0"
    );
}

#[test]
fn oracle_h2_frame_decode_and_reject() {
    assert_eq!(
        h2_frame_digest("0000020001000000016869").unwrap(),
        "type=DATA;sid=1;len=2;used=11;roundtrip=true"
    );
    assert_eq!(
        h2_frame_digest("0000").unwrap(),
        "ERROR:TruncatedFrameHeader { available: 2 }"
    );
}

#[test]
fn oracle_h2_settings_negotiation() {
    assert_eq!(
        h2_settings_digest("initial-window=32768,max-frame=32768,max-streams=10").unwrap(),
        "table=0;streams=10;window=32768;frame=32768;entries=3"
    );
}

#[test]
fn oracle_h2_fetch_state_machine() {
    let got = h2_fetch_digest("200|hello|-").unwrap();
    assert!(got.contains("settings=Ready"), "got {got}");
    assert!(
        got.contains("status=200;body=hello;headers=:status=200"),
        "got {got}"
    );
    assert!(got.contains("final=Ready"), "got {got}");
}

#[test]
fn oracle_placement_join_and_transfer() {
    assert_eq!(
        placement_join_digest("strict|https://a.example|https://b.example").unwrap(),
        "eval=MustNotShare(CrossSite);can=false;members=1"
    );
    assert_eq!(
        placement_transfer_digest(
            "strict|https://a.example|https://b.example|any|read-dom|read-dom"
        )
        .unwrap(),
        "transfer=Deny(ProcessBoundary(CrossSite))"
    );
}

#[test]
fn oracle_gpu_quad_translation() {
    assert_eq!(
        gpu_quad_digest("100x100|fill=10,20,30,40,255,0,0,255").unwrap(),
        "count=1;quads=Solid/10/20/30/40/255,0,0,255/1/none"
    );
    assert_eq!(
        gpu_quad_digest("100x100|text=1,2;fill=1,1,10,10,255,255,255,255").unwrap(),
        "count=1;quads=Solid/1/1/10/10/255,255,255,255/1/none"
    );
}

#[test]
fn positive_inline_row_verifies() {
    let r = run_inline(
        "gpu-quad",
        "quad-translate",
        "10x10|fill=1,2,3,4,1,2,3,255",
        "count=1;quads=Solid/1/2/3/4/1,2,3,255/1/none",
    );
    assert_clean(&r, "positive inline");
    assert_eq!(r.verified, 1);
}

// ---- wrong-expected-value negatives --------------------------------------

#[test]
fn negative_microtask_wrong_order_is_caught() {
    let r = run_inline(
        "async-microtask",
        "microtask-queue",
        "a,b>c,d",
        "before=3;order=a,b,c,d;drained=4;after=0",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty(), "wrong microtask order must fail");
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn negative_h2_frame_wrong_type_is_caught() {
    let r = run_inline(
        "h2-fetch",
        "h2-frame",
        "0000020001000000016869",
        "type=HEADERS;sid=1;len=2;used=11;roundtrip=true",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_h2_settings_wrong_value_is_caught() {
    let r = run_inline(
        "h2-fetch",
        "h2-settings",
        "initial-window=32768",
        "table=0;streams=-;window=65535;frame=16384;entries=1",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_h2_fetch_wrong_status_is_caught() {
    let r = run_inline(
        "h2-fetch",
        "h2-fetch",
        "200|hello|-",
        "fresh=Fresh;hs=HandshakeSent;settings=Ready;sid=1;status=404;body=hello;headers=:status=200;final=Ready",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_placement_join_wrong_reason_is_caught() {
    let r = run_inline(
        "isolation-placement",
        "placement-join",
        "strict|https://a.example|https://b.example",
        "eval=MayShare;can=true;members=1",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_placement_transfer_wrong_decision_is_caught() {
    let r = run_inline(
        "isolation-placement",
        "placement-transfer",
        "permissive|https://a.example|https://b.example|any|read-dom|read-dom",
        "transfer=Deny(ProcessBoundary(CrossSite))",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_gpu_quad_wrong_count_is_caught() {
    let r = run_inline(
        "gpu-quad",
        "quad-translate",
        "100x100|fill=10,20,0,40,255,0,0,255",
        "count=1;quads=10/20/0/40/255,0,0,255/1/none",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_gpu_quad_wrong_alpha_is_caught() {
    let r = run_inline(
        "gpu-quad",
        "quad-translate",
        "100x100|layer=0.5;fill=10,20,30,40,255,0,0,255;unlayer",
        "count=1;quads=10/20/30/40/255,0,0,255/1/none",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_malformed_input_fails_loudly() {
    let r = run_inline("gpu-quad", "quad-translate", "not-a-surface|?", "-");
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}
