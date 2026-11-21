//! # Conformance harness — corpus → automated tests
//!
//! STATUS: ACTIVE — runtime-driven; grows with the corpus automatically.
//!
//! ## What this harness verifies
//!
//! The GUDEA conformance corpus lives in `conformance/scenarios/*.md`
//! (workspace root, written concurrently by other agents — READ-ONLY here).
//! At test runtime this harness reads every `*.md` file with `std::fs`, and
//! for each extractable scenario runs the real engine:
//!
//! 1. **Token stream** — the "Expected token stream summary" lines are parsed
//!    into typed tokens and compared with the exact stream the tree builder
//!    consumed (via `gudea_html::parse_traced`, including RAWTEXT/RCDATA mode
//!    switches).
//! 2. **DOM outline** — the indented outline is compared node-for-node
//!    (document, doctype, elements with attributes, text, comments, depth)
//!    with the document parsed from the scenario's Input.
//! 3. **Serialization equality** — `gudea_html::parse(input)` then
//!    `Document::serialize(document root)` must EQUAL the corpus'
//!    "Expected serialization (the fixed point)" block.
//! 4. **Fixed-point stability** — re-parsing that serialization and
//!    serializing again must yield the identical string.
//! 5. **Parse errors** — the free-form "Expected parse errors" prose is
//!    reduced to a category multiset + count and compared with the engine's
//!    recoverable errors (tree-construction errors, plus tokenizer errors for
//!    scenarios describing tokenizer recovery). Prose that cannot be fully
//!    classified is counted and printed as PARTIAL, never silently ignored.
//!
//! Every scenario must carry all four oracle blocks; a missing one is a hard
//! "oracle completeness" mismatch. All four checks are hard checks.
//!
//! ## Extraction format (tolerant)
//!
//! A scenario is a `### ` headed section containing fenced code blocks whose
//! labels (plain, bold, or headings; case-insensitive, colon optional) are:
//!
//! ```text
//! ### Scenario name
//! Input (HTML):            -> fenced block with the HTML input
//! Expected serialization (the fixed point):  -> fenced block with output
//! Expected DOM outline:    -> optional fenced block with a tree outline
//! ```
//!
//! Label matching accepts variants ("expected serialization:",
//! "expected (fixed point):", "input:", "DOM outline:", ...). Block text is
//! compared after CRLF→LF normalization, common-indent stripping, and
//! trailing-whitespace trimming. Sections that deviate (missing blocks,
//! unlabeled fences, no `### ` sections, unreadable files) are counted as
//! SKIPPED and printed with a reason in the summary — never silently
//! ignored. Because the corpus is generated concurrently, an empty or
//! partial corpus at run time is reported exactly as found; the suite picks
//! up new files automatically on later runs.
//!
//! ## Failure and allowlist policy
//!
//! A real mismatch FAILS with a precise message (file, scenario name,
//! input, expected, actual). `tests/conformance_allowlist.txt` lists
//! consciously accepted mismatches (path + scenario + mandatory reason).
//! An allowlisted mismatch does not fail the suite but is always printed
//! with its reason. The allowlist starts EMPTY; malformed entries are
//! reported and ignored so their mismatches fail loudly. Never weaken a
//! correct expectation to force a pass — record a justified allowlist entry
//! instead.
//!
//! ## Tests
//!
//! - `conformance_scenarios_match_expected_serializations` — runs the whole
//!   corpus and fails on any non-allowlisted mismatch (any check).
//! - `conformance_token_streams_match_engine`, `conformance_outlines_match_engine`,
//!   `conformance_parse_errors_match_engine` — focused assertions whose failure
//!   messages identify which check failed.
//! - `conformance_summary` — prints the real counts (files seen, scenarios
//!   verified / skipped with reasons, per-check coverage, allowlisted vs
//!   failing mismatches, PARTIAL notes). Use `cargo test -- --nocapture`.
//!
//! Scenarios from c52 onward declare `Scenario kind:` and are dispatched to
//! `support::table`, which executes their result tables against gudea-css,
//! gudea-javascript, gudea-layout and gudea-privacy. Sections that depend on an
//! unlanded engine API carry `Verification: pending ...` and are printed as
//! PENDING (NOT VERIFIED) — never counted as verified and never silently
//! treated as a pass.
//!
//! The corpus is read at test runtime from
//! `CARGO_MANIFEST_DIR/../../conformance/scenarios`.

mod support;

use std::sync::OnceLock;

use support::RunReport;

static REPORT: OnceLock<RunReport> = OnceLock::new();

fn report() -> &'static RunReport {
    REPORT.get_or_init(support::run_conformance)
}

#[test]
fn conformance_scenarios_match_expected_serializations() {
    let r = report();
    let mut msg = String::new();
    for f in &r.failures {
        msg.push_str(f);
        msg.push_str("\n\n");
    }
    assert!(
        r.failures.is_empty(),
        "{}conformance mismatches: {} failing scenario(s). \
         A consciously accepted mismatch may be recorded in \
         tests/conformance_allowlist.txt with a reason; do not weaken the \
         expectation itself.",
        msg,
        r.failing_count()
    );
}

#[test]
fn conformance_token_streams_match_engine() {
    let r = report();
    let failures: Vec<&String> = r
        .failures
        .iter()
        .filter(|f| f.contains("[token stream]") || f.contains("[oracle completeness]"))
        .collect();
    assert!(
        failures.is_empty(),
        "{} token-stream mismatch(es): {failures:?}",
        failures.len()
    );
    assert!(
        r.tokens_checked == r.html_scenarios_seen,
        "only {} of {} HTML scenarios had a token-stream oracle extracted",
        r.tokens_checked,
        r.html_scenarios_seen
    );
}

#[test]
fn conformance_outlines_match_engine() {
    let r = report();
    let failures: Vec<&String> = r
        .failures
        .iter()
        .filter(|f| f.contains("[DOM outline]") || f.contains("[oracle completeness]"))
        .collect();
    assert!(
        failures.is_empty(),
        "{} DOM-outline mismatch(es): {failures:?}",
        failures.len()
    );
    assert!(
        r.outline_checked == r.html_scenarios_seen,
        "only {} of {} HTML scenarios had a DOM-outline oracle extracted",
        r.outline_checked,
        r.html_scenarios_seen
    );
}

#[test]
fn conformance_parse_errors_match_engine() {
    let r = report();
    let failures: Vec<&String> = r
        .failures
        .iter()
        .filter(|f| f.contains("[parse errors]") || f.contains("[oracle completeness]"))
        .collect();
    assert!(
        failures.is_empty(),
        "{} parse-error mismatch(es): {failures:?}",
        failures.len()
    );
    assert!(
        r.errors_checked == r.html_scenarios_seen,
        "only {} of {} HTML scenarios had a parse-error oracle extracted",
        r.errors_checked,
        r.html_scenarios_seen
    );
}

#[test]
fn conformance_summary() {
    let r = report();
    r.print_summary();
    println!(
        "conformance counts: files_seen={} scenarios_seen={} verified={} \
         skipped={} allowlisted={} failing={} token_streams={} outlines={} parse_errors={} \
         html={} newer={} newer_verified={} newer_checks={} pending={}",
        r.files_seen,
        r.scenarios_seen,
        r.scenarios_verified,
        r.scenarios_skipped.len(),
        r.allowlisted.len(),
        r.failing_count(),
        r.tokens_checked,
        r.outline_checked,
        r.errors_checked,
        r.html_scenarios_seen,
        r.table_scenarios_seen,
        r.table_scenarios_verified,
        r.table_checks_run,
        r.pending_scenarios.len()
    );
}

#[test]
fn conformance_table_scenarios_are_machine_verified() {
    let r = report();
    assert!(
        r.table_scenarios_seen >= 9,
        "expected the c52-c60 scenario family to be discovered, saw {}",
        r.table_scenarios_seen
    );
    assert!(
        r.table_scenarios_verified >= 8,
        "only {} of {} newer-kind scenarios were machine-verified",
        r.table_scenarios_verified,
        r.table_scenarios_seen
    );
    assert!(
        r.table_checks_run >= 40,
        "expected real engine checks to run, got {}",
        r.table_checks_run
    );
}

#[test]
fn conformance_all_newer_kind_scenarios_are_machine_verified() {
    let r = report();
    // C67 (float layout) is now machine-verified against gudea-layout. The
    // single remaining pending scenario is the standalone `/x/.test('x')`
    // row in c76: RegExp evaluation is an explicitly Planned feature and is
    // reported as PENDING with its spec-correct expected value intact. Any
    // other pending scenario must still be justified here explicitly, never
    // silently accepted.
    let mut justified_pending = 0usize;
    for (file, name, reason) in &r.pending_scenarios {
        assert!(
            reason.trim().to_ascii_lowercase().starts_with("pending"),
            "pending scenario {name} in {file} has no reason: {reason:?}"
        );
        assert!(
            file.contains("c76") && name.to_ascii_lowercase().contains("regex"),
            "unjustified pending scenario: file={file:?} name={name:?} reason={reason:?}"
        );
        justified_pending += 1;
    }
    assert_eq!(
        justified_pending, 1,
        "exactly one justified pending scenario is allowed, got {:?}",
        r.pending_scenarios
    );
    assert_eq!(
        r.table_scenarios_verified,
        r.table_scenarios_seen - justified_pending,
        "every non-pending newer-kind scenario must be machine-verified"
    );
}

#[test]
fn conformance_c61_through_c68_are_discovered() {
    // Count the new corpus files from the real directory, not from a hardcoded
    // list, so a missing file is a hard failure.
    let mut names: Vec<String> = Vec::new();
    let dir = support::corpus_dir();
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
        if (61..=68).contains(&num) && name.ends_with(".md") {
            names.push(name);
        }
    }
    names.sort();
    assert_eq!(names.len(), 8, "expected c61-c68, got {names:?}");
}

#[test]
fn conformance_counts_are_consistent() {
    let r = report();
    assert_eq!(
        r.scenarios_seen,
        r.html_scenarios_seen + r.table_scenarios_seen + r.table_scenarios_skipped
    );
    assert!(r.table_scenarios_verified <= r.table_scenarios_seen);
    assert!(r.table_checks_run >= 40);
}
