//! c112-c114 conformance coverage for this wave (Waves 19-22 surface).
//!
//! The real corpus files live in `conformance/scenarios/` and are executed by
//! `conformance_runner.rs::run_conformance`. This file adds the honest-count
//! pins for the new files, focused oracles that call the new table modes
//! directly, and synthetic *wrong-expected-value* negatives: they prove the
//! harness reports a real mismatch instead of silently accepting a row.
//! Pending sections are never counted as verified.

#![forbid(unsafe_code)]
#![allow(dead_code)]

mod support;

use std::path::{Path, PathBuf};

use support::allowlist::Allowlist;
use support::table::{
    canvas_blit_digest, canvas_data_url_digest, canvas_fill_style_digest, canvas_image_data_digest,
    canvas_op_digest, canvas_pixel_digest, launch_shaping_digest, run_table_file, TableRun,
};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/scenarios")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(corpus_dir().join(name))
        .unwrap_or_else(|e| panic!("cannot read {name}: {e}"))
}

fn run(name: &str) -> TableRun {
    run_table_file(
        &read(name),
        &format!("conformance/scenarios/{name}"),
        &Allowlist::default(),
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
/// extraction -> verification pipeline, not just a digest helper.
fn run_inline(kind: &str, mode: &str, input: &str, expected: &str) -> TableRun {
    let text = format!(
        "Scenario kind: {kind}\n\n### Synthetic row\n\nStatus: verified\n\nResult table:\n\n```\nrow :: {mode} :: {input} :: {expected}\n```\n"
    );
    run_table_file(&text, "synthetic-negative.md", &Allowlist::default())
}

// ---- discovery + honest counts -------------------------------------------

#[test]
fn c112_through_c114_files_are_discovered() {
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
        if (112..=114).contains(&num) && name.ends_with(".md") {
            names.push(name);
        }
    }
    names.sort();
    assert_eq!(names.len(), 3, "expected c112-c114, got {names:?}");
}

#[test]
fn wave23_counts_are_honest() {
    let names = [
        "c112-canvas-2d-subset.md",
        "c113-canvas-page-blit.md",
        "c114-process-launch-shaping.md",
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
    assert_eq!(verified, 11, "expected 11 verified, got {verified}");
    assert_eq!(pending, 0, "expected 0 pending, got {pending}");
    assert_eq!(checks, 63, "expected 63 engine checks, got {checks}");
}

// ---- per-file conformance ------------------------------------------------

#[test]
fn c112_canvas_subset_is_machine_verified() {
    let r = run("c112-canvas-2d-subset.md");
    assert_clean(&r, "c112");
    assert_eq!(
        r.verified, 5,
        "c112 fillStyle, op recording, raster replay, getImageData and toDataURL \
         sections must verify"
    );
    assert!(
        r.pending.is_empty(),
        "c112 must have no pending sections: {:?}",
        r.pending
    );
    assert_eq!(r.checks, 31, "c112 has 31 real engine checks");
}

#[test]
fn c113_canvas_blit_is_machine_verified() {
    let r = run("c113-canvas-page-blit.md");
    assert_clean(&r, "c113");
    assert_eq!(r.verified, 2, "both c113 sections must verify");
    assert!(r.pending.is_empty(), "c113 must have no pending sections");
    assert_eq!(r.checks, 6, "c113 has 6 real engine checks");
}

#[test]
fn c114_launch_shaping_is_machine_verified() {
    let r = run("c114-process-launch-shaping.md");
    assert_clean(&r, "c114");
    assert_eq!(r.verified, 4, "all four c114 aspects must verify");
    assert!(r.pending.is_empty(), "c114 must have no pending sections");
    assert_eq!(r.checks, 26, "c114 has 26 real engine checks");
}

// ---- focused positive oracles --------------------------------------------

#[test]
fn oracle_canvas_fill_style_serialization() {
    assert_eq!(
        canvas_fill_style_digest("#F00").unwrap(),
        "initial=#000000;after=#ff0000"
    );
    assert_eq!(
        canvas_fill_style_digest("#0f08").unwrap(),
        "initial=#000000;after=#00ff0088"
    );
    // An unparsable assignment is ignored: the previous value is reported again.
    assert_eq!(
        canvas_fill_style_digest("#123456|not-a-color").unwrap(),
        "initial=#000000;after=#123456,#123456"
    );
}

#[test]
fn oracle_canvas_recorded_ops() {
    let got = canvas_op_digest("4x3|style=#ff0000|fill=10,20,30,40").unwrap();
    assert_eq!(
        got,
        "w=4;h=3;ops=1;FillRect(10,20,30,40,Color(\"#ff0000\"))"
    );
    assert_eq!(
        canvas_op_digest("4x3|save|restore").unwrap(),
        "w=4;h=3;ops=2;Save;Restore"
    );
}

#[test]
fn oracle_canvas_raster_src_over_and_coverage() {
    // Alpha 0.5 quantizes to byte 128, so src-over over opaque red gives 127/128.
    let got = canvas_pixel_digest(
        "2x1|style=#ff0000|fill=0,0,2,1|style=rgba(0, 0, 255, 0.5)|fill=0,0,1,1|at=0,0;1,0",
    )
    .unwrap();
    assert_eq!(got, "raster=2x1;(0,0)=127,0,128,255;(1,0)=255,0,0,255");
    // Pixel centers 0.5 and 1.5 are inside [0.4, 1.6); 2.5 is not.
    assert_eq!(
        canvas_pixel_digest("3x1|style=blue|fill=0.4,0,1.2,1|at=0,0;1,0;2,0").unwrap(),
        "raster=3x1;(0,0)=0,0,255,255;(1,0)=0,0,255,255;(2,0)=0,0,0,0"
    );
}

#[test]
fn oracle_canvas_image_data_and_data_url() {
    assert_eq!(
        canvas_image_data_digest("2x1|style=#00ff00|fill=1,0,1,1|get=0,0,2,1").unwrap(),
        "dims=2x1;len=8;data=0,0,0,0;0,255,0,255"
    );
    // A zero-sized read throws in the engine; the digest records the kind.
    assert_eq!(
        canvas_image_data_digest("2x1|get=0,0,0,1").unwrap(),
        "ERROR:TypeError"
    );
    let url = canvas_data_url_digest("1x1|style=#ff0000|fill=0,0,1,1").unwrap();
    assert!(
        url.starts_with("prefix=data:image/png;base64;bytes=73;magic=89504e470d0a1a0a;ihdr=1x1;"),
        "got {url}"
    );
    assert!(url.ends_with("decoded=1x1;px0=255,0,0,255"), "got {url}");
}

#[test]
fn oracle_canvas_page_blit_end_to_end() {
    let html = "<html><body><canvas id=\"cv\" width=\"20\" height=\"10\"></canvas>\
        <script>var ctx = document.getElementById('cv').getContext('2d'); \
        ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 20, 10);</script></body></html>";
    let got = canvas_blit_digest(&format!("100|{html}")).unwrap();
    assert_eq!(
        got,
        "viewport=100;raster=100x20;content=100x20;box=0,0,20,10;\
         colors=ff0000ff/200,ffffffff/1800;\
         at=(1,1):ff0000ff;at=(10,5):ff0000ff;at=(18,8):ff0000ff"
    );
}

#[test]
fn oracle_launch_shaping_env_and_spec() {
    assert_eq!(
        launch_shaping_digest("env|allow,+FOO,+BOO").unwrap(),
        "policy=AllowList[BOO,FOO];steps=allow(\"FOO\")=Ok;allow(\"BOO\")=Ok;\
         probes=-;keys=\"BOO\",\"FOO\";validate=Ok"
    );
    let spec = launch_shaping_digest("spec|linux|prog|allow:HOME|/srv/gudea").unwrap();
    assert!(
        spec.contains("applied_env=AllowList[HOME];applied_wd=/srv/gudea;"),
        "got {spec}"
    );
    let spawned = launch_shaping_digest("supervisor|linux|prog|allow:HOME|/srv/gudea").unwrap();
    assert!(
        spawned.contains("template=accepted;spawned=1;child_id=1;spawn_env=AllowList[HOME]"),
        "got {spawned}"
    );
}

// ---- wrong-expected-value negatives --------------------------------------

#[test]
fn negative_canvas_fill_style_wrong_serialization_is_caught() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-fill-style",
        "#F00",
        "initial=#000000;after=#f00",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty(), "short-hex expansion must fail");
    assert!(r.failures[0].contains("result differs"));
}

#[test]
fn negative_canvas_op_wrong_args_are_caught() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-op",
        "4x3|style=#ff0000|fill=10,20,30,40",
        "w=4;h=3;ops=1;FillRect(10,20,30,41,Color(\"#ff0000\"))",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_canvas_pixel_wrong_color_is_caught() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-pixel",
        "4x3|fill=1,1,2,1|at=1,1",
        "raster=4x3;(1,1)=255,0,0,255",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty(), "a wrong pixel color must fail");
}

#[test]
fn negative_canvas_image_data_wrong_dims_are_caught() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-image-data",
        "2x1|get=5,5,1,1",
        "dims=2x1;len=4;data=0,0,0,0",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_canvas_data_url_wrong_ihdr_is_caught() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-data-url",
        "1x1",
        "prefix=data:image/png;base64;bytes=73;magic=89504e470d0a1a0a;ihdr=2x1;\
         decoded=1x1;px0=0,0,0,0",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_canvas_blit_wrong_color_is_caught() {
    let html = "<html><body><canvas id=\"cv\" width=\"20\" height=\"10\"></canvas>\
        <script>var ctx = document.getElementById('cv').getContext('2d'); \
        ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 20, 10);</script></body></html>";
    let r = run_inline(
        "canvas-page-blit",
        "canvas-blit",
        &format!("100|{html}"),
        "viewport=100;raster=100x20;content=100x20;box=0,0,20,10;\
         colors=0000ffff/200,ffffffff/1800;\
         at=(1,1):0000ffff;at=(10,5):0000ffff;at=(18,8):0000ffff",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty(), "a wrong blitted color must fail");
}

#[test]
fn negative_launch_shaping_wrong_policy_is_caught() {
    let r = run_inline(
        "process-launch-shaping",
        "launch-shaping",
        "env|allow,+FOO",
        "policy=Empty;steps=allow(\"FOO\")=Ok;probes=-;keys=\"FOO\";validate=Ok",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_launch_shaping_wrong_working_dir_is_caught() {
    let r = run_inline(
        "process-launch-shaping",
        "launch-shaping",
        "supervisor|linux|prog|allow:HOME|/srv/gudea",
        "template=accepted;spawned=1;child_id=1;spawn_env=AllowList[HOME];spawn_wd=/tmp;\
         spawn_limits=mem=-,as=-,cpu=-,files=-,procs=-;spawn_plan=linux:planned-not-applied;\
         spawn_argv=--child-mode 1",
    );
    assert_eq!(r.verified, 0);
    assert!(!r.failures.is_empty());
}

#[test]
fn negative_unknown_canvas_step_is_a_hard_error() {
    let r = run_inline(
        "canvas-2d-subset",
        "canvas-pixel",
        "4x3|nonsense=1|at=0,0",
        "raster=4x3;(0,0)=0,0,0,0",
    );
    assert_eq!(r.verified, 0);
    assert!(
        r.failures[0].contains("unknown canvas step"),
        "got {:?}",
        r.failures
    );
}
