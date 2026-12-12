//! GUDEA benchmark harness — every number this binary prints is measured
//! live on the machine that runs it. No benchmark numbers are stored in
//! the source, docs or this binary.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use gudea_benchmarks::cli::{parse_args, usage, Args};
use gudea_benchmarks::metrics::time_iterations;
use gudea_benchmarks::report::{BenchmarkReport, StageResult};
use gudea_benchmarks::workloads::{build_workloads, STAGE_IDS};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}\n");
            eprint!("{}", usage());
            ExitCode::from(2)
        }
    }
}

/// Executes one invocation, returning the process exit code or an error
/// line for `main` to print with usage.
fn run(argv: &[String]) -> Result<u8, String> {
    let args = parse_args(argv)?;
    if args.help {
        print!("{}", usage());
        return Ok(0);
    }
    let report = collect(&args)?;
    if args.json {
        println!("{}", report.to_json());
    } else {
        print!("{}", report.to_text());
    }
    Ok(0)
}

/// Builds the workloads, times each selected stage and assembles a report.
/// Kept separate from printing so it is directly unit-testable.
fn collect(args: &Args) -> Result<BenchmarkReport, String> {
    if let Some(stage) = &args.stage {
        if !STAGE_IDS.contains(&stage.as_str()) {
            return Err(format!(
                "gudea-bench: unknown stage {stage:?} (use one of: {})",
                STAGE_IDS.join(", ")
            ));
        }
    }
    let html_override = match &args.input {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .map_err(|error| format!("gudea-bench: cannot read {path}: {error}"))?,
        ),
        None => None,
    };
    let workloads = build_workloads(args.profile, args.width, html_override);
    let mut stages = Vec::new();
    for workload in workloads {
        if let Some(stage) = &args.stage {
            if workload.id != stage {
                continue;
            }
        }
        let (timing, work_units) = time_iterations(args.iterations as usize, || workload.run());
        stages.push(StageResult {
            id: workload.id,
            label: workload.label,
            input_bytes: workload.input_bytes,
            units: workload.units,
            work_units: *work_units.last().expect("at least one iteration"),
            timing,
        });
    }
    Ok(BenchmarkReport::new(
        args.profile.as_str(),
        args.iterations,
        args.width,
        stages,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn one_stage_one_iteration_produces_a_real_report() {
        let args = parse_args(&argv(&["--stage", "html-parse", "--iterations", "1"])).unwrap();
        let report = collect(&args).unwrap();
        assert_eq!(report.stages.len(), 1);
        assert_eq!(report.stages[0].id, "html-parse");
        assert_eq!(report.stages[0].timing.iterations, 1);
        assert!(report.stages[0].work_units > 0);
        assert!(report.stages[0].input_bytes > 0);
    }

    #[test]
    fn all_stages_run_with_one_iteration() {
        let args = parse_args(&argv(&["--iterations", "1"])).unwrap();
        let report = collect(&args).unwrap();
        assert_eq!(report.stages.len(), STAGE_IDS.len());
        for stage in &report.stages {
            assert!(stage.work_units > 0, "{} had no work", stage.id);
        }
    }

    #[test]
    fn invalid_stage_is_rejected_with_the_valid_list() {
        let args = parse_args(&argv(&["--stage", "nope"])).unwrap();
        let error = collect(&args).unwrap_err();
        assert!(error.contains("unknown stage"));
        assert!(error.contains("html-parse"));
    }

    const NEW_IDS: &[&str] = &[
        "style-media-vars",
        "layout-flex",
        "layout-float",
        "layout-grid",
        "js-builtins",
        "webapi",
        "http-cache",
        "privacy",
    ];

    #[test]
    fn cli_filters_each_new_stage() {
        for id in NEW_IDS {
            let args = parse_args(&argv(&["--stage", id, "--iterations", "1"])).unwrap();
            let report = collect(&args).unwrap();
            assert_eq!(report.stages.len(), 1, "stage {id}");
            assert_eq!(report.stages[0].id, *id);
            assert_eq!(report.stages[0].timing.iterations, 1);
            assert!(report.stages[0].work_units > 0, "stage {id} had no work");
        }
    }

    #[test]
    fn all_sixteen_stages_run_with_one_iteration() {
        let args = parse_args(&argv(&["--iterations", "1"])).unwrap();
        let report = collect(&args).unwrap();
        assert_eq!(report.stages.len(), 16);
        for stage in &report.stages {
            assert!(stage.work_units > 0, "{} had no work", stage.id);
        }
    }

    #[test]
    fn help_lists_every_new_stage() {
        let help = usage();
        for id in NEW_IDS {
            assert!(help.contains(id), "usage omits {id}");
        }
    }

    #[test]
    fn json_cli_output_includes_new_stage_id() {
        let args =
            parse_args(&argv(&["--stage", "webapi", "--iterations", "1", "--json"])).unwrap();
        let report = collect(&args).unwrap();
        assert!(report.to_json().contains("\"id\":\"webapi\""));
    }
}
