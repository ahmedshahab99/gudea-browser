//! `gudea-window` — the native GUDEA browser window.
//!
//! `--child-mode <id>` is handled **before** normal option parsing: it serves
//! one IPC render request from stdin and writes a pixel hash to stdout, with
//! no window creation. This is a demonstration child process, **not** a
//! sandboxed renderer: it inherits the ordinary OS security context and only
//! the parent-side attestation gate controls what is dispatched to it.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use gudea_ui::{parse_args, parse_child_mode, run, run_child_mode, usage};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match parse_child_mode(&argv) {
        Ok(Some(child_id)) => return run_child_mode(child_id),
        Ok(None) => {}
        Err(message) => {
            eprintln!("{message}\n");
            eprint!("{}", usage());
            return ExitCode::from(2);
        }
    }
    let options = match parse_args(&argv) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n");
            eprint!("{}", usage());
            return ExitCode::from(2);
        }
    };
    if options.help {
        print!("{}", usage());
        return ExitCode::SUCCESS;
    }
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
