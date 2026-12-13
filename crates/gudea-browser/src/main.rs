//! GUDEA Browser — command-line front end (`gudea` binary).
//!
//! This binary is the first executable front end of the GUDEA browser. It
//! is deliberately thin: [`gudea_browser::parse_args`] maps `argv` to a
//! [`gudea_browser::Command`] and [`gudea_browser::run`] executes it. All
//! behavior — `parse`, `tokens`, `bench`, `render`, `run`, `eval`,
//! `script`, `forms`, `pdf`, `--version`, `--help` — lives in the library
//! so it is unit-testable without spawning a process. The native desktop
//! interface replaces this shell in Phase 7 of the roadmap without changing
//! the engine crates.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use gudea_browser::{parse_args, run};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args) {
        Ok(command) => run(&command),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
