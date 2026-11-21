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
//! 1. **Serialization equality** — `gudea_html::parse(input)` then
//!    `Document::serialize(document root)` must EQUAL the corpus'
//!    "Expected serialization (the fixed point)" block.
//! 2. **Fixed-point stability** — re-parsing that serialization and
//!    serializing again must yield the identical string.
//! 3. **DOM outline (optional, PARTIAL)** — when a scenario carries an
//!    "Expected DOM outline" block, tag order (subsequence) and quoted text
//!    are checked against the parsed document. The outline extractor is a
//!    line-based approximation, so outline verification is always labelled
//!    PARTIAL and its findings are printed as `WARN` lines (counted
//!    separately; never silently dropped). Outline findings do not fail the
//!    suite; serialization mismatches do.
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
//!   corpus and fails on any non-allowlisted mismatch.
//! - `conformance_summary` — prints the real counts (files seen, scenarios
//!   verified / skipped with reasons, allowlisted vs failing mismatches,
//!   outline warnings). Use `cargo test -- --nocapture` to see the output.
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
fn conformance_summary() {
    let r = report();
    r.print_summary();
    println!(
        "conformance counts: files_seen={} scenarios_seen={} verified={} \
         skipped={} allowlisted={} failing={}",
        r.files_seen,
        r.scenarios_seen,
        r.scenarios_verified,
        r.scenarios_skipped.len(),
        r.allowlisted.len(),
        r.failing_count()
    );
}
