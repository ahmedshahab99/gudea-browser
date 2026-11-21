//! Report assembly: one text view and one JSON view of the same live
//! measurements. No value is stored in this crate; every duration comes
//! from [`crate::metrics::Timing`] built from [`std::time::Instant`]
//! samples taken during the current process run.

use std::fmt::Write as _;
use std::time::Duration;

use crate::json::Json;
use crate::metrics::{fmt_duration, Timing};

/// The honesty banner printed in both text and JSON reports.
pub const HONESTY_NOTE: &str = "All timings are live std::time::Instant measurements from this run. No benchmark numbers are embedded in this binary or its documentation; memory/RSS is not measured.";

/// The measured result of one engine stage.
#[derive(Debug, Clone)]
pub struct StageResult {
    /// Stable stage identifier.
    pub id: &'static str,
    /// Human-readable stage name.
    pub label: &'static str,
    /// Actual byte length of the input this stage consumed.
    pub input_bytes: usize,
    /// What `work_units` counts.
    pub units: &'static str,
    /// Work units produced by the stage (counted by running it).
    pub work_units: usize,
    /// Timing statistics over the measured iterations.
    pub timing: Timing,
}

/// A complete benchmark report.
#[derive(Debug, Clone)]
pub struct BenchmarkReport {
    /// Package version of the harness.
    pub version: &'static str,
    /// Name of the generated input profile.
    pub profile: &'static str,
    /// Measured iterations per stage.
    pub iterations: u32,
    /// Layout viewport width used by render stages.
    pub width: u32,
    /// OS the measurements were taken on.
    pub os: &'static str,
    /// CPU architecture the measurements were taken on.
    pub arch: &'static str,
    /// Per-stage results, in execution order.
    pub stages: Vec<StageResult>,
}

impl BenchmarkReport {
    /// Builds a report from measured stage results.
    pub fn new(
        profile: &'static str,
        iterations: u32,
        width: u32,
        stages: Vec<StageResult>,
    ) -> Self {
        BenchmarkReport {
            version: env!("CARGO_PKG_VERSION"),
            profile,
            iterations,
            width,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            stages,
        }
    }

    /// Renders the human-readable report.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "gudea-bench — real measurements from this machine");
        let _ = writeln!(out, "version:    {}", self.version);
        let _ = writeln!(out, "profile:    {}", self.profile);
        let _ = writeln!(out, "iterations: {}", self.iterations);
        let _ = writeln!(out, "viewport:   {} px", self.width);
        let _ = writeln!(out, "machine:    {}-{}", self.os, self.arch);
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "{:<14} {:<38} {:>12} {:<18} {:>12} {:>12} {:>12} {:>12} {:>12}",
            "stage",
            "description",
            "input bytes",
            "units/run",
            "min",
            "median",
            "mean",
            "max",
            "total"
        );
        for stage in &self.stages {
            let _ = writeln!(
                out,
                "{:<14} {:<38} {:>12} {:<18} {:>12} {:>12} {:>12} {:>12} {:>12}",
                stage.id,
                stage.label,
                stage.input_bytes,
                format!("{} {}", stage.work_units, stage.units),
                fmt_duration(stage.timing.min),
                fmt_duration(stage.timing.median),
                fmt_duration(stage.timing.mean),
                fmt_duration(stage.timing.max),
                fmt_duration(stage.timing.total),
            );
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "{HONESTY_NOTE}");
        out
    }

    /// Renders the machine-readable report using [`crate::json`].
    pub fn to_json(&self) -> String {
        let stages: Vec<Json> = self
            .stages
            .iter()
            .map(|s| {
                Json::object(vec![
                    ("id", Json::string(s.id)),
                    ("label", Json::string(s.label)),
                    ("input_bytes", Json::Num(s.input_bytes as u64)),
                    ("units", Json::string(s.units)),
                    ("units_per_run", Json::Num(s.work_units as u64)),
                    (
                        "timing",
                        Json::object(vec![
                            ("iterations", Json::Num(s.timing.iterations as u64)),
                            ("min_ns", Json::Num(duration_ns(s.timing.min))),
                            ("median_ns", Json::Num(duration_ns(s.timing.median))),
                            ("mean_ns", Json::Num(duration_ns(s.timing.mean))),
                            ("max_ns", Json::Num(duration_ns(s.timing.max))),
                            ("total_ns", Json::Num(duration_ns(s.timing.total))),
                        ]),
                    ),
                ])
            })
            .collect();
        Json::object(vec![
            ("tool", Json::string("gudea-bench")),
            ("version", Json::string(self.version)),
            ("honesty", Json::string(HONESTY_NOTE)),
            (
                "environment",
                Json::object(vec![
                    ("os", Json::string(self.os)),
                    ("arch", Json::string(self.arch)),
                ]),
            ),
            ("profile", Json::string(self.profile)),
            ("iterations", Json::Num(self.iterations as u64)),
            ("width", Json::Num(self.width as u64)),
            ("stages", Json::Arr(stages)),
        ])
        .to_json()
    }
}

fn duration_ns(d: Duration) -> u64 {
    d.as_nanos().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report() -> BenchmarkReport {
        let timing = Timing::from_samples(&[
            Duration::from_millis(1),
            Duration::from_millis(2),
            Duration::from_millis(3),
        ]);
        BenchmarkReport::new(
            "small",
            3,
            1280,
            vec![StageResult {
                id: "html-parse",
                label: "HTML tokenize + tree build",
                input_bytes: 1234,
                units: "nodes/tree",
                work_units: 42,
                timing,
            }],
        )
    }

    #[test]
    fn text_report_contains_live_measurement_header() {
        let text = sample_report().to_text();
        assert!(text.contains("real measurements from this machine"));
        assert!(text.contains("html-parse"));
        assert!(text.contains("42 nodes/tree"));
        assert!(text.contains(HONESTY_NOTE));
    }

    #[test]
    fn json_report_contains_nanosecond_timings() {
        let json = sample_report().to_json();
        for needle in [
            "\"tool\":\"gudea-bench\"",
            "\"profile\":\"small\"",
            "\"units_per_run\":42",
            "\"min_ns\":1000000",
            "\"median_ns\":2000000",
            "\"total_ns\":6000000",
        ] {
            assert!(json.contains(needle), "JSON missing {needle:?}");
        }
    }

    fn report_with_all_stage_ids() -> BenchmarkReport {
        let timing = Timing::from_samples(&[Duration::from_millis(1)]);
        let stages = crate::workloads::STAGE_IDS
            .iter()
            .map(|&id| StageResult {
                id,
                label: "stage",
                input_bytes: 100,
                units: "units",
                work_units: 7,
                timing: timing.clone(),
            })
            .collect();
        BenchmarkReport::new("small", 1, 1280, stages)
    }

    #[test]
    fn text_report_lists_every_stage_id() {
        let text = report_with_all_stage_ids().to_text();
        for id in crate::workloads::STAGE_IDS {
            assert!(text.contains(id), "text report missing stage {id}");
        }
    }

    #[test]
    fn json_report_lists_every_stage_id() {
        let json = report_with_all_stage_ids().to_json();
        for id in crate::workloads::STAGE_IDS {
            assert!(
                json.contains(&format!("\"id\":\"{id}\"")),
                "JSON report missing stage {id}"
            );
        }
    }
}
