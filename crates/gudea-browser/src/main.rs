//! GUDEA Browser — command-line front end.
//!
//! This binary is the first executable front end of the GUDEA browser. It
//! exposes the HTML engine directly (`parse`, `tokens`) and a real
//! measurement harness (`bench`). The native desktop interface replaces this
//! shell in Phase 7 of the roadmap without changing the engine crates.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("gudea {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") | None => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("parse") => cmd_parse(&args[1..]),
        Some("tokens") => cmd_tokens(&args[1..]),
        Some("bench") => cmd_bench(&args[1..]),
        Some(other) => {
            eprintln!("gudea: unknown command {other:?}\n");
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        "gudea {VERSION} — GUDEA Browser (independent Rust browser engine)\n\
         \n\
         usage:\n\
         \x20 gudea parse <file.html>              Parse HTML and print the DOM tree\n\
         \x20 gudea tokens <file.html>             Print the HTML token stream\n\
         \x20 gudea bench <file.html> [--iterations N]\n\
         \x20                                     Parse repeatedly and report real timings\n\
         \x20 gudea --version                      Print the version"
    );
}

fn read_input(path: &str) -> Result<String, ExitCode> {
    std::fs::read_to_string(path).map_err(|err| {
        eprintln!("gudea: cannot read {path}: {err}");
        ExitCode::FAILURE
    })
}

fn cmd_parse(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("gudea parse: missing <file.html>");
        return ExitCode::FAILURE;
    };
    let source = match read_input(path) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let result = gudea_html::parse(&source);
    for error in &result.errors {
        eprintln!("parse error: {}", error.message);
    }
    let root = result.document.root();
    println!("{}", result.document.serialize_pretty(root));
    if result.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn cmd_tokens(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("gudea tokens: missing <file.html>");
        return ExitCode::FAILURE;
    };
    let source = match read_input(path) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let (tokens, errors) = gudea_html::tokenize(&source);
    for token in &tokens {
        println!("{token:?}");
    }
    for error in &errors {
        eprintln!(
            "tokenize error at byte {}: {}",
            error.position, error.message
        );
    }
    ExitCode::SUCCESS
}

fn cmd_bench(args: &[String]) -> ExitCode {
    let mut iterations: u32 = 20;
    let mut path: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--iterations" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    eprintln!("gudea bench: --iterations needs a number");
                    return ExitCode::FAILURE;
                };
                match value.parse::<u32>() {
                    Ok(n) if n > 0 => iterations = n,
                    _ => {
                        eprintln!("gudea bench: invalid iteration count {value:?}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            other if path.is_none() => path = Some(other),
            other => {
                eprintln!("gudea bench: unexpected argument {other:?}");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }
    let Some(path) = path else {
        eprintln!("gudea bench: missing <file.html>");
        return ExitCode::FAILURE;
    };
    let source = match read_input(path) {
        Ok(s) => s,
        Err(code) => return code,
    };

    // Real measurements on this machine — no estimates, no extrapolation.
    let mut samples: Vec<Duration> = Vec::with_capacity(iterations as usize);
    let mut nodes = 0usize;
    let bench_start = Instant::now();
    for _ in 0..iterations {
        let start = Instant::now();
        let result = gudea_html::parse(&source);
        samples.push(start.elapsed());
        nodes = result.document.walk(result.document.root()).count();
    }
    let total = bench_start.elapsed();

    samples.sort();
    let min = samples.first().copied().unwrap_or_default();
    let max = samples.last().copied().unwrap_or_default();
    let mean = total / iterations;
    let median = samples[samples.len() / 2];
    let mut report = String::new();
    let _ = writeln!(report, "gudea bench — real measurements from this machine");
    let _ = writeln!(report, "input:       {path} ({} bytes)", source.len());
    let _ = writeln!(report, "iterations:  {iterations}");
    let _ = writeln!(report, "nodes/tree:  {nodes}");
    let _ = writeln!(report, "min:         {min:?}");
    let _ = writeln!(report, "median:      {median:?}");
    let _ = writeln!(report, "mean:        {mean:?}");
    let _ = writeln!(report, "max:         {max:?}");
    let _ = writeln!(report, "total:       {total:?}");
    print!("{report}");
    ExitCode::SUCCESS
}
