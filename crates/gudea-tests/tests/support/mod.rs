//! Support modules for the conformance harness (`tests/conformance_runner.rs`).
//!
//! - [`extract`]: tolerant scenario extraction from corpus markdown.
//! - [`allowlist`]: accepted-mismatch list (`tests/conformance_allowlist.txt`).
//! - [`verify`]: engine checks (serialization equality, fixed point, outline).

// Each integration-test target imports a different subset of this shared
// module tree; unused items in one target are used by another.
#![allow(dead_code)]

pub mod allowlist;
pub mod extract;
pub mod table;
pub mod verify;

use std::path::{Path, PathBuf};

use allowlist::Allowlist;
use extract::extract_file;

/// Aggregated, honest report of one conformance run. All skip/allowlist/
/// outline records are printed by [`RunReport::print_summary`] — nothing is
/// silently ignored.
#[derive(Debug, Default)]
pub struct RunReport {
    pub corpus_dir: String,
    pub corpus_present: bool,
    pub files_seen: usize,
    /// (file, reason)
    pub files_skipped: Vec<(String, String)>,
    /// Every `### ` section, of every kind, that the corpus declared.
    pub scenarios_seen: usize,
    pub scenarios_verified: usize,
    /// Legacy HTML scenarios (the only ones with token/outline/error oracles).
    pub html_scenarios_seen: usize,
    /// Newer-kind (c52 onward) scenarios that have a machine oracle.
    pub table_scenarios_seen: usize,
    pub table_scenarios_skipped: usize,
    pub table_scenarios_verified: usize,
    /// Real engine checks executed for newer-kind scenarios.
    pub table_checks_run: usize,
    /// (file, scenario, reason) — explicitly not counted as verified.
    pub pending_scenarios: Vec<(String, String, String)>,
    /// (file, scenario, reason)
    pub scenarios_skipped: Vec<(String, String, String)>,
    /// (file, scenario, check+detail, reason)
    pub allowlisted: Vec<(String, String, String, String)>,
    /// Precise multi-line messages for non-allowlisted mismatches.
    pub failures: Vec<String>,
    pub outline_checked: usize,
    pub tokens_checked: usize,
    pub errors_checked: usize,
    /// Parse-error prose that could not be fully classified (explicitly
    /// reported as PARTIAL, never silently treated as a match).
    pub errors_partial: usize,
    pub outline_warnings: Vec<String>,
    pub allowlist_entries: usize,
    pub notes: Vec<String>,
}

impl RunReport {
    /// Total failing mismatches (must be 0 for a green suite).
    pub fn failing_count(&self) -> usize {
        self.failures.len()
    }

    /// Prints the full count summary plus every skip/allowlist/warning line.
    pub fn print_summary(&self) {
        println!("=== GUDEA conformance corpus summary ===");
        println!(
            "corpus dir:     {} ({})",
            self.corpus_dir,
            if self.corpus_present {
                "present"
            } else {
                "NOT PRESENT at run time"
            }
        );
        println!("files seen:     {} (*.md)", self.files_seen);
        println!("files skipped:  {}", self.files_skipped.len());
        for (f, r) in &self.files_skipped {
            println!("    SKIP file {f}: {r}");
        }
        println!(
            "scenarios:      seen {} | verified {} | skipped {} | allowlisted mismatches {} | FAILING {}",
            self.scenarios_seen,
            self.scenarios_verified,
            self.scenarios_skipped.len(),
            self.allowlisted.len(),
            self.failing_count()
        );
        println!(
            "  by kind:     html {} | newer {} (verified {}, machine checks {})",
            self.html_scenarios_seen,
            self.table_scenarios_seen,
            self.table_scenarios_verified,
            self.table_checks_run
        );
        for (f, s, reason) in &self.pending_scenarios {
            println!("    PENDING (NOT VERIFIED) \"{s}\" in {f}: {reason}");
        }
        for (f, s, r) in &self.scenarios_skipped {
            println!("    SKIP scenario \"{s}\" in {f}: {r}");
        }
        for (f, s, detail, reason) in &self.allowlisted {
            println!("    ALLOWLISTED mismatch \"{s}\" in {f}: {detail}");
            println!("        reason: {reason}");
        }
        for w in &self.outline_warnings {
            println!("    WARN {w}");
        }
        println!(
            "checks:         token streams {} | DOM outlines {} | parse errors {} (PARTIAL {}) | fully verified scenarios {}",
            self.tokens_checked,
            self.outline_checked,
            self.errors_checked,
            self.errors_partial,
            self.scenarios_verified
        );
        println!("allowlist:      {} entries", self.allowlist_entries);
        for n in &self.notes {
            println!("    note: {n}");
        }
        println!("=== end conformance summary ===");
    }
}

/// Location of the corpus: `CARGO_MANIFEST_DIR/../../conformance/scenarios`.
/// The `GUDEA_CONFORMANCE_DIR` environment variable overrides it (harness
/// smoke-testing only; the default is the real, read-only corpus).
pub fn corpus_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("GUDEA_CONFORMANCE_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/scenarios")
}

/// Location of the allowlist: `CARGO_MANIFEST_DIR/tests/conformance_allowlist.txt`.
pub fn allowlist_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance_allowlist.txt")
}

/// Runs the whole corpus through the engine and builds the report.
/// Never panics on corpus content: mismatches land in [`RunReport::failures`].
pub fn run_conformance() -> RunReport {
    let mut report = RunReport::default();
    let dir = corpus_dir();
    report.corpus_dir = dir.display().to_string();
    let allow = Allowlist::load(&allowlist_path());
    report.allowlist_entries = allow.len();
    if allow.is_empty() {
        report
            .notes
            .push("allowlist is empty: every real corpus mismatch will fail the suite".to_string());
    }
    for w in &allow.warnings {
        report.notes.push(w.clone());
    }

    let entries = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) => {
            report.corpus_present = false;
            report.notes.push(format!(
                "corpus directory could not be listed at run time ({e}); \
                 the suite is runtime-driven and will pick up files automatically later"
            ));
            return report;
        }
    };
    report.corpus_present = true;

    let mut md_files: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .map(|e| e.to_string_lossy().eq_ignore_ascii_case("md"))
                .unwrap_or(false)
        {
            md_files.push(path);
        }
    }
    md_files.sort();

    for path in &md_files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let rel = format!("conformance/scenarios/{name}");
        report.files_seen += 1;
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                report
                    .files_skipped
                    .push((rel, format!("file could not be read: {e}")));
                continue;
            }
        };
        // Newer-kind scenario files (c52 onward, "Scenario kind: ..."), are
        // dispatched to real engine verifiers instead of the legacy HTML
        // token/outline/serialization pipeline.
        if table::file_kind(&text).is_some() {
            let tr = table::run_table_file(&text, &rel, &allow);
            report.scenarios_seen += tr.scenarios;
            report.scenarios_verified += tr.verified;
            report.table_scenarios_seen += tr.scenarios;
            report.table_scenarios_verified += tr.verified;
            report.table_checks_run += tr.checks;
            report.pending_scenarios.extend(tr.pending);
            report.allowlisted.extend(tr.allowlisted);
            report.failures.extend(tr.failures);
            report.table_scenarios_skipped += tr.skips.len();
            for (f, s, reason) in tr.skips {
                report.scenarios_seen += 1;
                report.scenarios_skipped.push((f, s, reason));
            }
            continue;
        }

        let extracted = extract_file(&text);
        report.html_scenarios_seen += extracted.scenarios.len() + extracted.skipped.len();
        for n in &extracted.notes {
            report.notes.push(format!("{rel}: {n}"));
        }
        if extracted.scenarios.is_empty() {
            let reason = format!(
                "no extractable scenarios ({} scenario section(s) skipped; see scenario SKIP lines)",
                extracted.skipped.len()
            );
            report.files_skipped.push((rel.clone(), reason));
        }
        for s in &extracted.skipped {
            report.scenarios_seen += 1;
            report
                .scenarios_skipped
                .push((rel.clone(), s.scenario.clone(), s.reason.clone()));
        }
        for scenario in &extracted.scenarios {
            report.scenarios_seen += 1;
            for n in &scenario.notes {
                report
                    .notes
                    .push(format!("{rel}: scenario \"{}\": {n}", scenario.name));
            }

            let mut scenario_ok = true;
            let mut check = |check_name: &str, result: Result<(), String>| match result {
                Ok(()) => {}
                Err(fail) => {
                    scenario_ok = false;
                    let detail = format!("[{check_name}] {fail}");
                    match allow.reason_for(&rel, &scenario.name) {
                        Some(reason) => report.allowlisted.push((
                            rel.clone(),
                            scenario.name.clone(),
                            detail,
                            reason.to_string(),
                        )),
                        None => report.failures.push(format!(
                            "conformance mismatch\n  file:     {rel}\n  scenario: \"{}\" \
                                 (heading line {}, input line {}, expected line {}, \
                                 token lines at {:?}, error lines at {:?})\n  {detail}",
                            scenario.name,
                            scenario.heading_line,
                            scenario.input_line,
                            scenario.expected_line,
                            scenario.token_line,
                            scenario.parse_errors_line
                        )),
                    }
                }
            };

            if let Some(tokens) = &scenario.tokens {
                report.tokens_checked += 1;
                check(
                    "token stream",
                    verify::check_tokens(&scenario.input, tokens),
                );
            } else {
                check(
                    "oracle completeness",
                    Err("scenario has no extractable Expected token stream summary".to_string()),
                );
            }
            if let Some(outline) = &scenario.outline {
                report.outline_checked += 1;
                check(
                    "DOM outline",
                    verify::check_outline(&scenario.input, outline),
                );
            } else {
                check(
                    "oracle completeness",
                    Err("scenario has no extractable Expected DOM outline".to_string()),
                );
            }
            check(
                "serialization",
                verify::check_serialization(&scenario.input, &scenario.expected),
            );
            if let Some(errors) = &scenario.parse_errors {
                report.errors_checked += 1;
                match verify::check_parse_errors(&scenario.input, errors) {
                    Ok(partial) => {
                        if partial {
                            report.errors_partial += 1;
                            report.notes.push(format!(
                                "{rel}: scenario \"{}\": parse-error prose was only partially classifiable",
                                scenario.name
                            ));
                        }
                    }
                    Err(fail) => check("parse errors", Err(fail)),
                }
            } else {
                check(
                    "oracle completeness",
                    Err("scenario has no extractable Expected parse errors line".to_string()),
                );
            }
            if scenario_ok {
                report.scenarios_verified += 1;
            }
        }
    }
    report
}
