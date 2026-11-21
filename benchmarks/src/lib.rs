//! # gudea-benchmarks — the GUDEA benchmark harness
//!
//! `gudea-bench` measures every engine stage **live** on the machine that
//! runs it: HTML tokenize+parse, CSS parse, style compute, layout,
//! display-list build + raster, and JS evaluation.
//!
//! ## Honesty rules (non-negotiable)
//!
//! * Every number printed by this crate is produced by
//!   [`std::time::Instant`] timing of a real call into the engine crates
//!   during the current run.
//! * This repository cites **no benchmark numbers anywhere**. Nothing in
//!   this crate (or its README) contains measured values; every number a
//!   reader sees must come from a live run on their own machine.
//! * Memory / RSS measurement is **not available std-only** and is
//!   labelled **Planned** — it is never estimated or faked.
//! * Work-unit counts (nodes, rules, boxes, pixels, ...) are counted by
//!   actually running the stage on the exact input during an untimed setup
//!   pass; they are measured, never guessed.
//!
//! No external crates: timing, argument parsing and JSON output are all
//! std-only and `#![forbid(unsafe_code)]` everywhere.

#![forbid(unsafe_code)]

pub mod cli;
pub mod generators;
pub mod json;
pub mod metrics;
pub mod pipeline;
pub mod report;
pub mod workloads;

pub use cli::{parse_args, usage, Args, Profile};
pub use metrics::{fmt_duration, time_iterations, Timing};
pub use report::{BenchmarkReport, StageResult};
pub use workloads::{build_workloads, Workload};
