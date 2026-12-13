//! # gudea-browser
//!
//! GUDEA Browser's application shell: the library behind the `gudea`
//! command-line binary. [`parse_args`] maps `argv` to a [`Command`];
//! [`run`] executes one and returns the process exit code. `src/main.rs`
//! is a thin wrapper over exactly those two calls, so every CLI behavior —
//! including the whole `render` pipeline — is unit-testable at the library
//! level without spawning a process.
//!
//! ## Commands
//!
//! * `gudea parse <file.html>` — parse HTML, print the DOM tree.
//! * `gudea tokens <file.html>` — print the HTML token stream.
//! * `gudea bench <file.html> [--iterations N]` — real measured parse
//!   timings from the machine that runs it.
//! * `gudea render <file.html> <out.png|out.ppm> [--width N]` — run the
//!   full engine pipeline and write an image (default viewport width 800
//!   CSS px).
//! * `gudea run <file.js>` — evaluate a JavaScript file and print the
//!   completion value as one exact line (nothing when it is `undefined`).
//! * `gudea eval <expr>` — evaluate a one-line JavaScript expression with
//!   the same output rules as `run`.
//! * `gudea script <file.html> <file.js>` — evaluate a script against the
//!   parsed page through `gudea-webapi` (DOM bindings, console, timers).
//! * `gudea forms <file.html>` — print one JSON line per form submission,
//!   derived from `gudea-dom`'s form data model ([`forms`]).
//! * `gudea pdf <file.pdf>` — extract text from an uncompressed PDF and
//!   print it, with the page count on stderr ([`pdf`]).
//! * `gudea --version` / `gudea --help`.
//!
//! ## Privacy Shield in the pipeline
//!
//! [`render_html_source`] and [`render_html_file`] keep their existing
//! no-policy behavior. Callers that want Privacy Shield use
//! [`PrivacyPolicy`] (compiled from a rule string or file) with
//! [`render_html_source_with_privacy`]: `##` element-hiding decisions remove
//! matched DOM elements before scripts/style/layout, and blocked subresource
//! URLs are returned as data. No filter list is downloaded, no JavaScript is
//! injected, and rule syntax is the documented `gudea-privacy` subset.
//!
//! ## Opt-in text measurement
//!
//! Default renders keep the documented `FixedWidthMeasurer` placeholder
//! (stage 5 below). Callers that want font-backed metrics pass a
//! `gudea_layout::TextMeasurer` to [`render_html_source_with_measurer`];
//! [`font_measurer::FontMeasurer`] is the shipped provider-based
//! implementation (injected coverage/advance closures per font, no
//! `gudea-font` dependency in this crate). The privacy path does not take
//! a measurer yet and always uses the default placeholder.
//!
//! ## The `render` pipeline, stage by stage
//!
//! | # | Stage | Driven by | Status |
//! | --- | --- | --- | --- |
//! | 1 | HTML parse | `gudea_html::parse` | *Implemented and tested* (gudea-html) |
//! | 1a | Page scripts | DOM walk of every `<script>` element in document order, each evaluated through `gudea_webapi::Runtime` against the same document **before** style collection ([`run_page_scripts`], [`run_page_scripts_in`]) | *Implemented and tested* (this crate) |
//! | 1b | `<img>` sources | DOM walk of every `<img src>`; `data:image/png\|jpeg;base64,...` and relative local files decoded through `gudea_renderer`; failures become documented placeholder boxes ([`collect_images`]) | *Implemented and tested* (this crate) |
//! | 1c | Form controls | DOM walk via `gudea-dom`'s form model; visible labelled boxes + fixed CSS injected into the in-memory render document ([`inject_form_overlay`]); source unchanged | *Implemented and tested* (this crate) |
//! | 2 | `<style>` extraction | DOM walk; the text of every `<style>` element, concatenated in document order ([`collect_style_text`]) | *Implemented and tested* (this crate) |
//! | 3 | CSS parse | `gudea_css::parse_stylesheet` | *Implemented and tested* (gudea-css) |
//! | 4 | Cascade + compute | `gudea_engine::style::StyleEngine::add_stylesheet` (registration order = source order), then per-element `StyleEngine::compute` through gudea-layout's `StyleSource` impl for `StyleEngine` | *Implemented and tested* (gudea-engine); the wiring is *Implemented and tested* here |
//! | 5 | Layout | `gudea_layout::layout_document` with the `FixedWidthMeasurer` placeholder | *Implemented and tested* (gudea-layout) |
//! | 6 | Display list | `gudea_renderer::DisplayListBuilder::build` | *Implemented and tested* (gudea-renderer) |
//! | 7 | Raster | `gudea_renderer::render_to_canvas` onto an opaque white canvas | *Implemented and tested* (gudea-renderer) |
//! | 8 | Encode + write | PNG (`.png`) or PPM P6 (`.ppm`) selected by the output extension | *Implemented and tested* (gudea-renderer) |
//!
//! The image width is `--width` (the viewport width). The image height is
//! `max(1, ceil(max content bottom))`, measured from the laid-out box tree
//! (every box border/padding/content rect, line box and text fragment). The
//! viewport height passed to `layout_document` is a nominal 4:3 of the
//! width; it only affects percentage heights and `position: fixed`
//! placement, because the image height itself is content-driven.
//!
//! ## The `run` / `eval` pipeline, stage by stage
//!
//! | # | Stage | Driven by | Status |
//! | --- | --- | --- | --- |
//! | 1 | JavaScript parse + evaluate (classic script) | `gudea_javascript::eval_program` | *Implemented and tested* (gudea-javascript) |
//! | 2 | Completion value → stdout | one exact `Value::to_debug_string` line, printed **only** when the completion value is not `undefined` ([`run_javascript`]) | *Implemented and tested* (this crate) |
//! | 3 | Errors → stderr + exit 1 | `error: <message> at line L column C`, built from `gudea_javascript::JsError` (message + line/column) | *Implemented and tested* (this crate) |
//!
//! ## Honest gaps in this milestone
//!
//! * **Page scripts are classic, inline, synchronous and deterministic.**
//!   Only the text of `<script>` elements that exist in the parsed document
//!   runs, in document order, before CSS collection/layout/raster. `src=`
//!   scripts, `async`/`defer`, `document.write`, module scripts and timers
//!   advanced by wall-clock time are *Planned* (never faked). A script error
//!   is reported on stderr and the next script (and the render) continues.
//! * **Inline `style=""` attributes: not applied** (*Planned*). The style
//!   engine's cascade consumes stylesheet rules only; attributes take part
//!   in selector matching only. `style="color: red"` has no effect on the
//!   rendered output today.
//! * **Only CSS inside `<style>` elements flows into the cascade** in this
//!   milestone. External stylesheets (`<link rel="stylesheet">`) and
//!   `@import` are *Planned*.
//! * The UA stylesheet is `gudea-engine`'s documented UA element table
//!   (e.g. `html`/`body`/headings/lists/tables → `display` defaults;
//!   `head`, `style`, `script`, `title`, `meta`, `link` → `display: none`),
//!   not a CSS file. Author rules cascade over it normally.
//! * **Images are static and local only.** `data:image/png;base64,...` and
//!   `data:image/jpeg;base64,...` plus paths relative to the input document
//!   are supported. Network URLs, GIF/WebP animation, sprites and CSS
//!   `background-image` are **non-goals**; unsupported sources render a
//!   gray/red-cross placeholder box (never a panic).
//! * Text is drawn with `gudea-renderer`'s documented micro-font
//!   placeholder (embedded 5×7 ASCII bitmap, integer scaling, bi-level
//!   pixels — no shaping, hinting, kerning, antialiasing or font
//!   fallback). Real font rendering is *Planned*.
//! * PNG output uses stored-deflate (uncompressed but fully valid) zlib
//!   blocks; PNG compression is *Planned* (gudea-renderer).
//! * Rasterization is capped at [`MAX_OUTPUT_PIXELS`] (checked before any
//!   allocation) so a hostile `--width` cannot exhaust memory —
//!   *Implemented and tested* here.
//! * **Forms are a static visual/data snapshot.** Form controls are detected
//!   through `gudea-dom`'s form model and overlaid with visible, labelled
//!   boxes during rendering ([`forms::inject_form_overlay`]); submissions are
//!   emitted as data by [`forms::collect_form_submissions`]. There is no
//!   interactive editing, no file upload and no network submission. See the
//!   [`forms`] module for the exact subset and its non-goals.
//! * **PDF is text extraction only.** `gudea pdf` reads uncompressed,
//!   unencrypted, classic-cross-reference PDFs into a document model of
//!   positioned text runs ([`pdf`]). There is no PDF rendering, no
//!   compressed-stream (zlib) decoding, no cross-reference streams,
//!   incremental updates or object streams, and no CID/Type0 font mapping.
//!   A PDF viewer is a *Planned* `gudea-ui` feature; this is its first,
//!   deliberately narrow data slice.
//!
//! Status labels follow `documentation/status.md`: *Implemented and
//! tested*, *Implemented but not fully tested*, *Partially implemented*,
//! *Planned*, *Blocked*.

#![forbid(unsafe_code)]

pub mod font_measurer;
pub mod forms;
pub mod images;
pub mod pdf;
pub mod privacy;

pub use font_measurer::{FontCandidate, FontMeasurer};
pub use forms::{
    append_query, collect_form_submissions, encode_fields, form_control_markup, form_urlencode,
    inject_form_overlay, json_quote, FormControlMarkup, FormSubmission, FORM_OVERLAY_CSS,
};
pub use gudea_engine::Viewport;
pub use gudea_layout::{hit_test, HitPath, LayoutResult};
pub use images::{
    base64_decode, collect_canvases, collect_images, load_image, resolve_src, Base64Error,
    ImageSourceError,
};
pub use pdf::{
    extract_pdf_text, pdf_text, PdfDocument, PdfError, PdfPage, PdfTextRun, MAX_PAGES,
    MAX_PAGE_TREE_DEPTH, MAX_STREAM_BYTES, MAX_TEXT_RUNS, MAX_TOTAL_STREAM_BYTES,
};
pub use privacy::{
    hide_elements_in_source, BlockedRequest, PolicyError, PrivacyPolicy, RequestDecision,
};

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gudea_dom::{Document, NodeId};
use gudea_engine::style::StyleEngine;
use gudea_javascript::JsError;
use gudea_layout::{FixedWidthMeasurer, LayoutBox, StyleSource, TextMeasurer};
use gudea_renderer::{render_to_canvas, write_png, write_ppm, Canvas, Color, DisplayListBuilder};
use gudea_webapi::Runtime;

/// The package version, reported by `gudea --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default viewport width for `gudea render`, in CSS pixels.
pub const DEFAULT_RENDER_WIDTH: u32 = 800;

/// Upper bound on rasterized pixels (100 megapixels ≈ 400 MB RGBA),
/// checked before any canvas allocation.
pub const MAX_OUTPUT_PIXELS: u64 = 100_000_000;

/// The opaque white page background used by `render`.
const WHITE: Color = Color {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};

/// The outcome of parsing `argv` — one [`Command`] per invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `gudea parse <file.html>`
    Parse { path: String },
    /// `gudea tokens <file.html>`
    Tokens { path: String },
    /// `gudea bench <file.html> [--iterations N]`
    Bench { path: String, iterations: u32 },
    /// `gudea render <file.html> <out.png|out.ppm> [--width N]`
    Render {
        input: String,
        output: String,
        width: u32,
    },
    /// `gudea run <file.js>`
    Run { path: String },
    /// `gudea eval <expr>`
    Eval { expr: String },
    /// `gudea script <file.html> <file.js>`
    Script { html: String, js: String },
    /// `gudea forms <file.html>`
    Forms { path: String },
    /// `gudea pdf <file.pdf>`
    Pdf { path: PathBuf },
    /// `gudea --version`
    Version,
    /// `gudea --help`, or no arguments at all.
    Help,
    /// An unrecognized subcommand: print help and fail.
    Unknown { name: String },
}

/// Maps command-line arguments (the program name already stripped) to a
/// [`Command`]. `Err` carries the exact error line to print on stderr.
pub fn parse_args(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => Ok(Command::Version),
        Some("--help") | Some("-h") | None => Ok(Command::Help),
        Some("parse") => match args.get(1) {
            Some(path) => Ok(Command::Parse { path: path.clone() }),
            None => Err("gudea parse: missing <file.html>".to_string()),
        },
        Some("tokens") => match args.get(1) {
            Some(path) => Ok(Command::Tokens { path: path.clone() }),
            None => Err("gudea tokens: missing <file.html>".to_string()),
        },
        Some("bench") => parse_bench_args(&args[1..]),
        Some("render") => parse_render_args(&args[1..]),
        Some("run") => match args.get(1) {
            Some(path) => Ok(Command::Run { path: path.clone() }),
            None => Err("gudea run: missing <file.js>".to_string()),
        },
        Some("eval") => {
            if args.len() < 2 {
                return Err("gudea eval: missing <expr>".to_string());
            }
            // A one-liner expression; extra words are joined with single
            // spaces so both `gudea eval "1+2"` and `gudea eval 1 + 2`
            // evaluate the same program.
            Ok(Command::Eval {
                expr: args[1..].join(" "),
            })
        }
        Some("script") => {
            let html = args
                .get(1)
                .ok_or_else(|| "gudea script: missing <file.html>".to_string())?;
            let js = args
                .get(2)
                .ok_or_else(|| "gudea script: missing <file.js>".to_string())?;
            Ok(Command::Script {
                html: html.clone(),
                js: js.clone(),
            })
        }
        Some("forms") => match args.get(1) {
            Some(path) => Ok(Command::Forms { path: path.clone() }),
            None => Err("gudea forms: missing <file.html>".to_string()),
        },
        Some("pdf") => match args.get(1) {
            Some(path) => Ok(Command::Pdf {
                path: PathBuf::from(path),
            }),
            None => Err("gudea pdf: missing <file.pdf>".to_string()),
        },
        Some(other) => Ok(Command::Unknown {
            name: other.to_string(),
        }),
    }
}

/// `gudea bench <file.html> [--iterations N]` argument parsing.
fn parse_bench_args(args: &[String]) -> Result<Command, String> {
    let mut iterations: u32 = 20;
    let mut path: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--iterations" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    return Err("gudea bench: --iterations needs a number".to_string());
                };
                match value.parse::<u32>() {
                    Ok(n) if n > 0 => iterations = n,
                    _ => return Err(format!("gudea bench: invalid iteration count {value:?}")),
                }
            }
            other if path.is_none() => path = Some(other),
            other => return Err(format!("gudea bench: unexpected argument {other:?}")),
        }
        i += 1;
    }
    let Some(path) = path else {
        return Err("gudea bench: missing <file.html>".to_string());
    };
    Ok(Command::Bench {
        path: path.to_string(),
        iterations,
    })
}

/// `gudea render <file.html> <out.png|out.ppm> [--width N]` argument
/// parsing: two positional arguments (`input`, `output`) plus `--width`.
fn parse_render_args(args: &[String]) -> Result<Command, String> {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut width: u32 = DEFAULT_RENDER_WIDTH;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    return Err("gudea render: --width needs a number".to_string());
                };
                match value.parse::<u32>() {
                    Ok(n) if n > 0 => width = n,
                    _ => return Err(format!("gudea render: invalid width {value:?}")),
                }
            }
            other if input.is_none() => input = Some(other.to_string()),
            other if output.is_none() => output = Some(other.to_string()),
            other => return Err(format!("gudea render: unexpected argument {other:?}")),
        }
        i += 1;
    }
    let Some(input) = input else {
        return Err("gudea render: missing <file.html>".to_string());
    };
    let Some(output) = output else {
        return Err("gudea render: missing <out.png|out.ppm>".to_string());
    };
    Ok(Command::Render {
        input,
        output,
        width,
    })
}

/// Executes a parsed [`Command`] and returns the process exit code.
///
/// All process I/O happens here (via [`run_with_io`] with the real stdout
/// and stderr); [`parse_args`] is pure.
pub fn run(cmd: &Command) -> ExitCode {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    ExitCode::from(run_with_io(cmd, &mut out, &mut err))
}

/// Executes a parsed [`Command`] against explicit output sinks and
/// returns the process exit code as `u8` (0 = success).
///
/// [`run`] delegates here with the real stdout/stderr; tests call it with
/// buffers to capture the exact bytes the `gudea` binary prints without
/// spawning a process. The written bytes are identical either way.
pub fn run_with_io(
    cmd: &Command,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
    match cmd {
        Command::Version => {
            let _ = writeln!(out, "gudea {VERSION}");
            0
        }
        Command::Help => {
            let _ = write!(out, "{}", help_text());
            0
        }
        Command::Unknown { name } => {
            let _ = writeln!(err, "gudea: unknown command {name:?}\n");
            let _ = write!(out, "{}", help_text());
            1
        }
        Command::Parse { path } => cmd_parse(path, out, err),
        Command::Tokens { path } => cmd_tokens(path, out, err),
        Command::Bench { path, iterations } => cmd_bench(path, *iterations, out, err),
        Command::Render {
            input,
            output,
            width,
        } => cmd_render(input, output, *width, out, err),
        Command::Run { path } => cmd_run(path, out, err),
        Command::Eval { expr } => cmd_eval(expr, out, err),
        Command::Script { html, js } => cmd_script(html, js, out, err),
        Command::Forms { path } => cmd_forms(path, out, err),
        Command::Pdf { path } => cmd_pdf(path, out, err),
    }
}

/// The exact `gudea --help` text (printed to stdout).
pub fn help_text() -> String {
    format!(
        "gudea {VERSION} — GUDEA Browser (independent Rust browser engine)\n\
         \n\
         usage:\n\
         \x20 gudea parse <file.html>              Parse HTML and print the DOM tree\n\
         \x20 gudea tokens <file.html>             Print the HTML token stream\n\
         \x20 gudea bench <file.html> [--iterations N]\n\
         \x20                                     Parse repeatedly and report real timings\n\
         \x20 gudea render <file.html> <out.png|out.ppm> [--width N]\n\
         \x20                                     Render HTML to a PNG/PPM image (default width 800)\n\
         \x20 gudea run <file.js>                 Evaluate a JavaScript file and print its value\n\
         \x20 gudea eval <expr>                   Evaluate a JavaScript expression and print its value\n\
         \x20 gudea script <file.html> <file.js>  Run a script against the page's DOM (Web APIs)\n\
         \x20 gudea forms <file.html>              Print form submissions as JSON lines\n\
         \x20 gudea pdf <file.pdf>                  Extract PDF text (uncompressed PDF subset)\n\
          \x20 gudea --version                      Print the version"
    )
}

fn read_input(path: &str, err: &mut dyn std::io::Write) -> Result<String, u8> {
    std::fs::read_to_string(path).map_err(|error| {
        let _ = writeln!(err, "gudea: cannot read {path}: {error}");
        1
    })
}

fn cmd_parse(path: &str, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let source = match read_input(path, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let result = gudea_html::parse(&source);
    for error in &result.errors {
        let _ = writeln!(err, "parse error: {}", error.message);
    }
    let root = result.document.root();
    let _ = writeln!(out, "{}", result.document.serialize_pretty(root));
    if result.errors.is_empty() {
        0
    } else {
        2
    }
}

fn cmd_tokens(path: &str, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let source = match read_input(path, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let (tokens, errors) = gudea_html::tokenize(&source);
    for token in &tokens {
        let _ = writeln!(out, "{token:?}");
    }
    for error in &errors {
        let _ = writeln!(
            err,
            "tokenize error at byte {}: {}",
            error.position, error.message
        );
    }
    0
}

fn cmd_bench(
    path: &str,
    iterations: u32,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
    let source = match read_input(path, err) {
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
    let _ = write!(out, "{report}");
    0
}

// ---------------------------------------------------------------------------
// run / eval: JavaScript execution
// ---------------------------------------------------------------------------

/// The exact stdout bytes, stderr bytes and exit code of one `gudea run` /
/// `gudea eval` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsCommandOutput {
    /// Bytes written to stdout (the completion value line, or empty).
    pub stdout: String,
    /// Bytes written to stderr (the error line, or empty).
    pub stderr: String,
    /// Process exit code: 0 on success, 1 on error.
    pub exit_code: u8,
}

/// Evaluates JavaScript `source` exactly the way `gudea run` / `gudea
/// eval` do and returns the bytes each stream receives plus the exit code
/// ([`run_with_io`] prints exactly these bytes).
///
/// * Success: the completion value's `Value::to_debug_string` as one exact
///   machine-friendly line on stdout — and nothing at all when the
///   completion value is `undefined`.
/// * Failure: `error: <message> at line L column C` on stderr (from
///   `gudea_javascript::JsError`'s message + line/column) and exit code 1.
///
/// Status: *Implemented and tested* (this crate) over `gudea_javascript`'s
/// *Implemented and tested* `eval_program`.
pub fn run_javascript(source: &str) -> JsCommandOutput {
    match gudea_javascript::eval_program(source) {
        Ok(value) => {
            if value.is_undefined() {
                JsCommandOutput {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: 0,
                }
            } else {
                JsCommandOutput {
                    stdout: format!("{}\n", value.to_debug_string()),
                    stderr: String::new(),
                    exit_code: 0,
                }
            }
        }
        Err(error) => JsCommandOutput {
            stdout: String::new(),
            stderr: format!(
                "error: {} at line {} column {}\n",
                error.message, error.line, error.column
            ),
            exit_code: 1,
        },
    }
}

fn cmd_run(path: &str, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let source = match read_input(path, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let result = run_javascript(&source);
    let _ = write!(out, "{}", result.stdout);
    let _ = write!(err, "{}", result.stderr);
    result.exit_code
}

fn cmd_eval(expr: &str, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let result = run_javascript(expr);
    let _ = write!(out, "{}", result.stdout);
    let _ = write!(err, "{}", result.stderr);
    result.exit_code
}

/// Runs `script` against the DOM parsed from `html` through `gudea-webapi`.
///
/// The exact stdout is every captured `console` line in order, followed by
/// the compact serialization of the (possibly mutated) document. Errors go
/// to stderr with the JS message and line/column when available.
fn cmd_script(
    html_path: &str,
    js_path: &str,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
    let html = match read_input(html_path, err) {
        Ok(source) => source,
        Err(code) => return code,
    };
    let js = match read_input(js_path, err) {
        Ok(source) => source,
        Err(code) => return code,
    };
    let doc = gudea_html::parse(&html).document;
    let mut runtime = Runtime::from_document(doc);
    // Inline page scripts run first, in document order. Their errors are
    // reported but do not abort the external `file.js` evaluation.
    let script_errors = run_page_scripts_in(&mut runtime);
    report_page_script_errors(&script_errors, err);
    if let Err(error) = runtime.eval(&js) {
        let _ = writeln!(err, "gudea script: {error}");
        return 1;
    }
    for line in runtime.take_console() {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "{}", runtime.serialized_document());
    0
}

/// `gudea forms <file.html>`: parse the file and print one JSON line per form
/// submission. Parse errors go to stderr (and do not abort), so malformed but
/// parsable markup still yields whatever submissions the DOM model can derive.
fn cmd_forms(path: &str, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let source = match read_input(path, err) {
        Ok(source) => source,
        Err(code) => return code,
    };
    let result = gudea_html::parse(&source);
    for error in &result.errors {
        let _ = writeln!(err, "parse error: {}", error.message);
    }
    for submission in collect_form_submissions(&result.document) {
        let _ = writeln!(out, "{}", submission.to_json_line());
    }
    0
}

/// `gudea pdf <file.pdf>`: extract text and print it on stdout; the extracted
/// page count is reported on stderr.
///
/// Exit codes: `0` success, `1` unreadable file (I/O, not format), `2` a
/// typed [`pdf::PdfError`] — malformed input or a documented unsupported PDF
/// feature. The error line is `gudea pdf: <message>` on stderr.
fn cmd_pdf(path: &Path, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) -> u8 {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = writeln!(err, "gudea pdf: cannot read {}: {error}", path.display());
            return 1;
        }
    };
    match extract_pdf_text(&bytes) {
        Ok(document) => {
            let _ = write!(out, "{}", document.text());
            let _ = writeln!(err, "gudea pdf: {} page(s)", document.page_count());
            0
        }
        Err(error) => {
            let _ = writeln!(err, "gudea pdf: {error}");
            2
        }
    }
}

// ---------------------------------------------------------------------------
// render: HTML file in, image file out
// ---------------------------------------------------------------------------

/// Real, measured figures from one successful [`render_html_file`] run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSummary {
    /// Element nodes that produced laid-out boxes.
    pub elements: usize,
    /// The viewport width handed to layout (`--width`, CSS px).
    pub viewport_width: u32,
    /// Laid-out content extent, CSS px (rounded up).
    pub content_width: u32,
    pub content_height: u32,
    /// Dimensions of the written image, in pixels.
    pub image_width: u32,
    pub image_height: u32,
    /// Size of the written image file, in bytes.
    pub output_bytes: u64,
}

/// Why a `render` run failed.
#[derive(Debug)]
pub enum RenderError {
    /// The input HTML file could not be read.
    ReadInput { path: String, error: std::io::Error },
    /// The output file's extension is neither `.png` nor `.ppm`.
    UnsupportedExtension { path: String },
    /// Layout produced nothing (the document root is `display: none`).
    NoLayout,
    /// The requested image exceeds [`MAX_OUTPUT_PIXELS`].
    TooLarge { width: u32, height: u64 },
    /// The image file could not be written.
    WriteOutput { path: String, error: std::io::Error },
}

impl RenderError {
    /// The exact error line printed on stderr.
    pub fn message(&self) -> String {
        match self {
            RenderError::ReadInput { path, error } => {
                format!("gudea render: cannot read {path}: {error}")
            }
            RenderError::UnsupportedExtension { path } => {
                format!("gudea render: unsupported output extension for {path} (use .png or .ppm)")
            }
            RenderError::NoLayout => {
                "gudea render: nothing to lay out (the document root is display: none)".to_string()
            }
            RenderError::TooLarge { width, height } => format!(
                "gudea render: image {width}x{height} exceeds the {MAX_OUTPUT_PIXELS}-pixel cap"
            ),
            RenderError::WriteOutput { path, error } => {
                format!("gudea render: cannot write {path}: {error}")
            }
        }
    }
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for RenderError {}

/// The supported output image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Png,
    Ppm,
}

fn output_format(output: &Path) -> Result<OutputFormat, RenderError> {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Ok(OutputFormat::Png),
        Some("ppm") => Ok(OutputFormat::Ppm),
        _ => Err(RenderError::UnsupportedExtension {
            path: output.display().to_string(),
        }),
    }
}

/// Concatenates the text of every `<style>` element in the document, in
/// document order (this crate's pipeline stage 2). This milestone feeds
/// only `<style>` element CSS into the cascade; `<link>` stylesheets and
/// inline `style=""` attributes are documented gaps (see the module docs).
pub fn collect_style_text(doc: &Document) -> String {
    let mut css = String::new();
    for id in doc.walk(doc.root()) {
        if doc
            .tag_name(id)
            .is_some_and(|t| t.eq_ignore_ascii_case("style"))
        {
            css.push_str(&doc.text_content(id));
            css.push('\n');
        }
    }
    css
}

// ---------------------------------------------------------------------------
// page scripts: extract → evaluate through gudea-webapi → report
// ---------------------------------------------------------------------------

/// One page-script failure, kept so callers can report it without aborting
/// the render pipeline.
#[derive(Debug, Clone)]
pub struct PageScriptError {
    /// 1-based position of the failing `<script>` in document order.
    pub index: usize,
    /// The JavaScript error raised by `Runtime::eval`.
    pub error: JsError,
}

impl std::fmt::Display for PageScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "script #{}: {} at line {} column {}",
            self.index,
            page_script_error_message(&self.error),
            self.error.line,
            self.error.column
        )
    }
}

/// `throw new Error("x")` is a `Thrown` value in the JS engine; its default
/// display is `[object Object]`. Read the error object's own `message` (and
/// `name`) property when available so stderr carries the useful text.
fn page_script_error_message(error: &JsError) -> String {
    use gudea_javascript::value::{Property, Value};
    if let gudea_javascript::JsErrorKind::Thrown(Value::Object(object)) = &error.kind {
        let guard = object.borrow();
        let message = match guard.props.get("message") {
            Some(Property::Data(Value::String(text))) => Some(text.to_string()),
            _ => None,
        };
        let name = match guard.props.get("name") {
            Some(Property::Data(Value::String(text))) => Some(text.to_string()),
            _ => None,
        };
        if let Some(message) = message {
            return match name {
                Some(name) => format!("{name}: {message}"),
                None => message,
            };
        }
    }
    error.message.clone()
}

/// Concatenated text of every `<script>` element in document order.
///
/// Script text comes from the parsed arena DOM via `Document::text_content`,
/// so a `<script>` produced by an earlier script's DOM mutation is *not*
/// picked up (scripts are extracted once, before evaluation).
pub fn collect_script_text(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for id in doc.walk(doc.root()) {
        if doc
            .tag_name(id)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("script"))
        {
            out.push(doc.text_content(id));
        }
    }
    out
}

fn run_script_sources(sources: &[String], runtime: &mut Runtime) -> Vec<PageScriptError> {
    let mut errors = Vec::new();
    for (position, source) in sources.iter().enumerate() {
        if let Err(error) = runtime.eval(source) {
            errors.push(PageScriptError {
                index: position + 1,
                error,
            });
        }
    }
    errors
}

/// Extracts page scripts from `doc` and evaluates them in `runtime`.
///
/// The caller is responsible for creating `runtime` from that same document
/// (`Runtime::from_document`); `doc` is used only as the source of script
/// text. Errors are returned, never propagated, so later scripts and the
/// render still run.
pub fn run_page_scripts(doc: &Document, runtime: &mut Runtime) -> Vec<PageScriptError> {
    run_script_sources(&collect_script_text(doc), runtime)
}

/// Like [`run_page_scripts`], but reads the scripts from the document already
/// owned by `runtime`. This is the form used by the render pipeline and the
/// native UI, which only hold the runtime after `from_document`.
pub fn run_page_scripts_in(runtime: &mut Runtime) -> Vec<PageScriptError> {
    let sources = collect_script_text(&runtime.document());
    run_script_sources(&sources, runtime)
}

/// Writes script failures to a sink, one per line. Used by the `script` CLI
/// command and by [`render_html_source`] (which targets stderr).
pub fn report_page_script_errors(errors: &[PageScriptError], err: &mut dyn std::io::Write) {
    for error in errors {
        let _ = writeln!(err, "gudea: page script error: {error}");
    }
}

/// The laid-out content extent (max content right/bottom, CSS px) across
/// the box tree, and the number of element nodes that produced boxes.
fn content_extent(doc: &Document, root: &LayoutBox) -> (f32, f32, usize) {
    let mut max_right = 0.0f32;
    let mut max_bottom = 0.0f32;
    let mut elements = 0usize;
    let mut stack: Vec<&LayoutBox> = vec![root];
    while let Some(b) = stack.pop() {
        if b.node
            .is_some_and(|id| doc.data(id).is_some_and(|d| d.is_element()))
        {
            elements += 1;
        }
        for rect in [b.border_box, b.padding_box, b.content_box] {
            max_right = max_right.max(rect.x + rect.width);
            max_bottom = max_bottom.max(rect.y + rect.height);
        }
        for line in &b.lines {
            max_right = max_right.max(line.x + line.width);
            max_bottom = max_bottom.max(line.y + line.height);
            for frag in &line.fragments {
                max_right = max_right.max(frag.x + frag.width);
                max_bottom = max_bottom.max(frag.y + frag.height);
            }
        }
        for frag in &b.fragments {
            max_right = max_right.max(frag.x + frag.width);
            max_bottom = max_bottom.max(frag.y + frag.height);
        }
        for child in &b.children {
            stack.push(child);
        }
    }
    (max_right, max_bottom, elements)
}

/// The in-memory result of rendering an HTML source string: the rasterized
/// RGBA canvas plus the real layout figures measured during the run.
///
/// This is the front end shared by `gudea render` (which encodes it to a
/// file) and the native UI (which uploads it to a GPU texture).
pub struct RenderedPage {
    /// Rasterized RGBA pixels, `width * height * 4` bytes.
    pub canvas: Canvas,
    /// Element nodes that produced laid-out boxes.
    pub elements: usize,
    /// Laid-out content extent, CSS px (rounded up).
    pub content_width: u32,
    pub content_height: u32,
    /// Retained layout tree for hit-testing (mouse link activation in the
    /// native UI). `None` only for pages constructed without layout.
    pub layout: Option<LayoutResult>,
    /// Anchor elements with a non-empty `href`, collected from the laid-out
    /// (post-script) document in document order.
    pub anchors: Vec<AnchorTarget>,
}

/// One clickable anchor found during layout: its DOM node and verbatim
/// (trimmed) `href` attribute value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorTarget {
    pub node: NodeId,
    pub href: String,
}

/// Collect `<a href>` anchors from boxes of the laid-out tree.
fn collect_anchors(doc: &Document, root: &LayoutBox) -> Vec<AnchorTarget> {
    let mut out = Vec::new();
    let mut stack: Vec<&LayoutBox> = vec![root];
    while let Some(b) = stack.pop() {
        if let Some(id) = b.node {
            let is_anchor = doc
                .tag_name(id)
                .map(|t| t.eq_ignore_ascii_case("a"))
                .unwrap_or(false);
            if is_anchor {
                if let Some(href) = doc.attribute(id, "href") {
                    let href = href.trim();
                    if !href.is_empty() {
                        out.push(AnchorTarget {
                            node: id,
                            href: href.to_string(),
                        });
                    }
                }
            }
        }
        stack.extend(b.children.iter().rev());
    }
    out
}

/// Renders an HTML source string to an in-memory canvas — the full pipeline
/// documented in the module docs, without any file I/O.
///
/// `width` is the viewport width in CSS pixels; the image height follows
/// the laid-out content. Every stage is the same one `gudea render` uses.
/// Page scripts run **before** style collection/layout/raster; their errors
/// are printed to stderr and never abort the render.
pub fn render_html_source(source: &str, width: u32) -> Result<RenderedPage, RenderError> {
    render_html_source_in(source, width, None)
}

/// Like [`render_html_source`], but resolves relative local `<img src>`
/// paths against `base_dir`. `None` means the process working directory.
/// Data URLs need no base directory. No network source is ever fetched.
pub fn render_html_source_in(
    source: &str,
    width: u32,
    base_dir: Option<&Path>,
) -> Result<RenderedPage, RenderError> {
    let (page, script_errors) = render_html_source_with_scripts_in(source, width, base_dir)?;
    let mut stderr = std::io::stderr();
    report_page_script_errors(&script_errors, &mut stderr);
    Ok(page)
}

/// The same pipeline as [`render_html_source`], but also returns the errors
/// raised by page scripts so a caller (e.g. the native UI) can report them
/// through its own stderr sink. Nothing is written to stderr here.
pub fn render_html_source_with_scripts(
    source: &str,
    width: u32,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    render_html_source_with_scripts_in(source, width, None)
}

/// The base-directory-aware form of [`render_html_source_with_scripts`].
pub fn render_html_source_with_scripts_in(
    source: &str,
    width: u32,
    base_dir: Option<&Path>,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    // Stage 1: HTML parse.
    let parsed = gudea_html::parse(source);
    for error in &parsed.errors {
        eprintln!("parse error: {}", error.message);
    }
    render_document(parsed.document, width, base_dir)
}

/// Like [`render_html_source`], but measures text with the caller-supplied
/// `measurer` instead of the default `FixedWidthMeasurer` placeholder.
///
/// This is the **opt-in** font-backed measuring path (see
/// [`font_measurer::FontMeasurer`]): every other stage is identical to
/// [`render_html_source`], page-script errors go to stderr, and the
/// default render path — including its snapshot metrics — is unchanged.
/// The privacy render path does not accept a measurer yet.
pub fn render_html_source_with_measurer(
    source: &str,
    width: u32,
    measurer: &dyn TextMeasurer,
) -> Result<RenderedPage, RenderError> {
    let (page, script_errors) =
        render_html_source_with_scripts_and_measurer(source, width, None, measurer)?;
    let mut stderr = std::io::stderr();
    report_page_script_errors(&script_errors, &mut stderr);
    Ok(page)
}

/// The base-directory-aware, script-error-returning form of
/// [`render_html_source_with_measurer`]: identical pipeline stages, with
/// layout's text metrics supplied by `measurer` instead of the default
/// placeholder. Nothing is written to stderr here (parse errors aside,
/// matching [`render_html_source_with_scripts_in`]).
pub fn render_html_source_with_scripts_and_measurer(
    source: &str,
    width: u32,
    base_dir: Option<&Path>,
    measurer: &dyn TextMeasurer,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    // Stage 1: HTML parse.
    let parsed = gudea_html::parse(source);
    for error in &parsed.errors {
        eprintln!("parse error: {}", error.message);
    }
    render_document_with_measurer(parsed.document, width, base_dir, measurer)
}

/// Raster width derived from a viewport's CSS-pixel width (never zero).
fn viewport_pixel_width(viewport: Viewport) -> u32 {
    (viewport.width.max(1.0).round()) as u32
}

/// Renders HTML with an explicit [`Viewport`], re-evaluating `@media`
/// conditions against it. This is the responsive path used by the native
/// window when the viewport changes (e.g. on resize): call it again with the
/// new viewport and the cascade produces freshly matched styles.
///
/// The raster width is `viewport.width` (CSS px) and the layout viewport
/// height is `viewport.height`; DPR comes from the viewport too. Page scripts
/// run first as in every pipeline path; their errors go to stderr.
pub fn render_html_source_in_viewport(
    source: &str,
    viewport: Viewport,
) -> Result<RenderedPage, RenderError> {
    let (page, script_errors) = render_html_source_with_scripts_in_viewport(source, viewport)?;
    let mut stderr = std::io::stderr();
    report_page_script_errors(&script_errors, &mut stderr);
    Ok(page)
}

/// Like [`render_html_source_in_viewport`], but returns page-script errors as
/// data instead of printing them (used by the native UI's script reporter).
pub fn render_html_source_with_scripts_in_viewport(
    source: &str,
    viewport: Viewport,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    let parsed = gudea_html::parse(source);
    for error in &parsed.errors {
        eprintln!("parse error: {}", error.message);
    }
    let measurer = FixedWidthMeasurer::new();
    render_document_in_viewport(
        parsed.document,
        viewport_pixel_width(viewport),
        viewport.height,
        None,
        viewport,
        &measurer,
    )
}

/// Stages 1a–8 of the render pipeline over an already parsed (and, for the
/// privacy path, already privacy-filtered) document. Factored out so the
/// default and privacy paths execute byte-for-byte the same stages.
fn render_document(
    doc: Document,
    width: u32,
    base_dir: Option<&Path>,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    let measurer = FixedWidthMeasurer::new();
    render_document_with_measurer(doc, width, base_dir, &measurer)
}

/// [`render_document`] with an explicit text measurer — the opt-in path
/// behind [`render_html_source_with_measurer`]. The default paths pass
/// the `FixedWidthMeasurer` placeholder here, so their metrics are
/// unchanged; only layout's text metrics differ on this path.
fn render_document_with_measurer(
    doc: Document,
    width: u32,
    base_dir: Option<&Path>,
    measurer: &dyn TextMeasurer,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    // Backwards-compatible default: the style engine keeps its documented
    // 800x600 viewport and the layout height stays a nominal 4:3 of `width`.
    // Callers that need responsive behaviour use the `*_in_viewport` APIs.
    render_document_in_viewport(
        doc,
        width,
        width as f32 * 3.0 / 4.0,
        base_dir,
        Viewport::default(),
        measurer,
    )
}

/// Stages 1a–8 with an explicit style viewport. `viewport` drives `@media`
/// evaluation in the cascade; `viewport_height` drives percentage heights and
/// `position: fixed` in layout. `width` remains the raster/image width.
/// `measurer` supplies layout's text metrics (the default paths pass the
/// `FixedWidthMeasurer` placeholder).
fn render_document_in_viewport(
    doc: Document,
    width: u32,
    viewport_height: f32,
    base_dir: Option<&Path>,
    viewport: Viewport,
    measurer: &dyn TextMeasurer,
) -> Result<(RenderedPage, Vec<PageScriptError>), RenderError> {
    // Stage 1a: run page scripts against this very document BEFORE any CSS
    // collection, cascade, layout or raster. Scripts share one interpreter,
    // so globals declared by an earlier script are visible to later ones.
    let mut runtime = Runtime::from_document(doc);
    let script_errors = run_page_scripts_in(&mut runtime);

    // Stage 1c: form visual overlay. After page scripts (so values reflect
    // any script mutations) and before style/layout, inject visible boxes for
    // the form controls discovered through gudea-dom's form model. Injection
    // is deterministic (document order) and changes only this in-memory
    // render document — never the source string (see `forms` module docs).
    {
        let mut live = runtime.document_mut();
        let _ = inject_form_overlay(&mut live);
    }
    let doc = runtime.document();

    // Stage 2 + 3: <style> text in source order, then CSS parse.
    let css = collect_style_text(&doc);
    let parsed_css = gudea_css::parse_stylesheet(&css);
    for error in &parsed_css.errors {
        eprintln!(
            "css parse error at byte {}: {}",
            error.position, error.message
        );
    }

    // Stage 4: cascade. Registration order = <style> source order (the
    // text is concatenated in document order into one sheet). Per-element
    // StyleEngine::compute runs during box-tree construction through
    // gudea-layout's StyleSource impl for StyleEngine. UA defaults come
    // from gudea-engine's UA element table (module docs).
    // The engine's viewport-aware style API: media queries are re-evaluated
    // against `viewport` on every cascade pass (here: every render call).
    let mut engine = StyleEngine::with_viewport(viewport);
    engine.add_stylesheet(parsed_css.stylesheet);
    let styles: &dyn StyleSource = &engine;

    // Stage 5: layout. The viewport height only feeds percentage heights and
    // position: fixed; the image height below is content-driven. Text metrics
    // come from `measurer` (default: the documented FixedWidthMeasurer
    // placeholder; opt-in: see `render_html_source_with_measurer`).
    // <img> sources are resolved before layout: data: URLs and local files
    // only (no network). Failures become documented placeholder boxes.
    // <canvas> bitmaps are rasterized from the script recording (Stage 1a
    // already ran) under layout's synthetic keys; canvases without a
    // context/sane backing store stay transparent boxes.
    let mut image_cache = collect_images(&doc, base_dir);
    collect_canvases(&runtime, &doc, &mut image_cache);
    let viewport_width = width as f32;
    let layout = gudea_layout::layout_document_with_images(
        &doc,
        doc.root(),
        styles,
        measurer,
        viewport_width,
        viewport_height,
        &image_cache,
    )
    .ok_or(RenderError::NoLayout)?;

    // Image size: viewport width x content height (floor 1 px).
    let (content_right, content_bottom, elements) = content_extent(&doc, &layout.root);
    let content_width = content_right.ceil().max(0.0) as u32;
    let content_height = content_bottom.ceil().max(0.0) as u32;
    let image_height = content_height.max(1);
    let pixels = u64::from(width) * u64::from(image_height);
    if pixels > MAX_OUTPUT_PIXELS {
        return Err(RenderError::TooLarge {
            width,
            height: u64::from(image_height),
        });
    }

    // Stage 6 + 7: display list, then raster onto a white canvas.
    let list = DisplayListBuilder::build(&layout.root);
    let canvas: Canvas =
        render_to_canvas(&list, width as usize, image_height as usize, Some(WHITE));

    let anchors = collect_anchors(&doc, &layout.root);
    Ok((
        RenderedPage {
            canvas,
            elements,
            content_width,
            content_height,
            layout: Some(layout),
            anchors,
        },
        script_errors,
    ))
}

/// The result of [`render_html_source_with_privacy`]: the normal rendered
/// page plus Privacy Shield data for callers that want to report it.
pub struct PrivacyRenderResult {
    /// The page as rendered after element hiding.
    pub page: RenderedPage,
    /// Page-script errors, returned as data (nothing is written to stderr).
    pub script_errors: Vec<PageScriptError>,
    /// Serialized DOM after element hiding, before page scripts run.
    pub serialized_dom: String,
    /// Number of DOM elements removed by `##` rules.
    pub hidden_elements: usize,
    /// Verdicts for every subresource URL referenced by the DOM.
    pub request_decisions: Vec<RequestDecision>,
    /// The blocked subset of [`PrivacyRenderResult::request_decisions`].
    pub blocked_requests: Vec<BlockedRequest>,
}

/// Renders HTML with an optional Privacy Shield [`PrivacyPolicy`].
///
/// Element-hiding (`##`) decisions are applied to the parsed DOM **before**
/// page scripts, style collection, layout and raster: matched elements are
/// removed. Subresource URLs found in the DOM are classified and their
/// allow/block verdicts returned as data; no request is ever issued here.
/// Malformed rules are ignored (see [`PrivacyPolicy::parse_errors`]).
pub fn render_html_source_with_privacy(
    source: &str,
    width: u32,
    policy: &PrivacyPolicy,
) -> Result<PrivacyRenderResult, PrivacyRenderError> {
    let viewport = Viewport {
        width: width as f32,
        height: width as f32 * 3.0 / 4.0,
        device_pixel_ratio: 1.0,
        ..Viewport::default()
    };
    render_html_source_with_privacy_in_viewport(source, viewport, policy)
}

/// Privacy Shield render with an explicit [`Viewport`], so element hiding,
/// subresource verdicts and `@media` re-evaluation all use the same live
/// viewport as the normal responsive path. Same data, no network I/O.
pub fn render_html_source_with_privacy_in_viewport(
    source: &str,
    viewport: Viewport,
    policy: &PrivacyPolicy,
) -> Result<PrivacyRenderResult, PrivacyRenderError> {
    let parsed = gudea_html::parse(source);
    for error in &parsed.errors {
        eprintln!("parse error: {}", error.message);
    }
    let mut doc = parsed.document;
    let hidden_elements = privacy::apply_element_hiding(&mut doc, policy);
    let serialized_dom = doc.serialize(doc.root());
    let request_decisions = privacy::collect_request_decisions(&doc, policy);
    let blocked_requests = request_decisions
        .iter()
        .filter(|decision| decision.is_blocked())
        .cloned()
        .collect();
    let measurer = FixedWidthMeasurer::new();
    let (page, script_errors) = render_document_in_viewport(
        doc,
        viewport_pixel_width(viewport),
        viewport.height,
        None,
        viewport,
        &measurer,
    )?;
    Ok(PrivacyRenderResult {
        page,
        script_errors,
        serialized_dom,
        hidden_elements,
        request_decisions,
        blocked_requests,
    })
}

/// Render failure with a privacy policy attached. The pipeline has the same
/// failure modes as the default path, so this is a transparent wrapper.
pub type PrivacyRenderError = RenderError;

/// Renders an HTML source string to an image file — the full pipeline
/// documented in the module docs. `width` is the viewport width in CSS
/// pixels; the image height follows the laid-out content.
pub fn render_html_file(
    input: &Path,
    output: &Path,
    width: u32,
) -> Result<RenderSummary, RenderError> {
    // Validate the output extension before doing any work.
    let format = output_format(output)?;
    let source = std::fs::read_to_string(input).map_err(|error| RenderError::ReadInput {
        path: input.display().to_string(),
        error,
    })?;

    // Relative <img src> paths resolve against the input document's folder.
    let base_dir = input.parent().filter(|p| !p.as_os_str().is_empty());
    let page = render_html_source_in(&source, width, base_dir)?;
    let image_width = page.canvas.width() as u32;
    let image_height = page.canvas.height() as u32;

    // Stage 8: encode + write by extension.
    let write_err = |error: std::io::Error| RenderError::WriteOutput {
        path: output.display().to_string(),
        error,
    };
    match format {
        OutputFormat::Png => write_png(&page.canvas, output).map_err(write_err)?,
        OutputFormat::Ppm => write_ppm(&page.canvas, output).map_err(write_err)?,
    }
    let output_bytes = std::fs::metadata(output).map_err(write_err)?.len();

    Ok(RenderSummary {
        elements: page.elements,
        viewport_width: width,
        content_width: page.content_width,
        content_height: page.content_height,
        image_width,
        image_height,
        output_bytes,
    })
}

fn cmd_render(
    input: &str,
    output: &str,
    width: u32,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
    match render_html_file(Path::new(input), Path::new(output), width) {
        Ok(s) => {
            let _ = writeln!(
                out,
                "gudea render: {} elements laid out, content {}x{} px, {} bytes written to {}",
                s.elements, s.content_width, s.content_height, s.output_bytes, output
            );
            0
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.message());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rendered_page_retains_layout_and_anchors() {
        let page = render_html_source(
            "<html><body><a href=\"https://example.test/next\">go</a> \
             <a>no href</a></body></html>",
            800,
        )
        .expect("render should succeed");
        assert!(page.layout.is_some());
        assert_eq!(page.anchors.len(), 1);
        assert_eq!(page.anchors[0].href, "https://example.test/next");
    }

    // --- existing CLI behaviors: args -> command dispatch ---

    #[test]
    fn version_flags_dispatch_to_version() {
        assert_eq!(parse_args(&args(&["--version"])), Ok(Command::Version));
        assert_eq!(parse_args(&args(&["-V"])), Ok(Command::Version));
    }

    #[test]
    fn help_flags_and_no_args_dispatch_to_help() {
        assert_eq!(parse_args(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse_args(&args(&["-h"])), Ok(Command::Help));
        assert_eq!(parse_args(&[]), Ok(Command::Help));
    }

    #[test]
    fn parse_dispatches_with_path() {
        assert_eq!(
            parse_args(&args(&["parse", "page.html"])),
            Ok(Command::Parse {
                path: "page.html".to_string()
            })
        );
    }

    #[test]
    fn parse_missing_file_errors() {
        assert_eq!(
            parse_args(&args(&["parse"])),
            Err("gudea parse: missing <file.html>".to_string())
        );
    }

    #[test]
    fn tokens_dispatches_with_path() {
        assert_eq!(
            parse_args(&args(&["tokens", "page.html"])),
            Ok(Command::Tokens {
                path: "page.html".to_string()
            })
        );
        assert_eq!(
            parse_args(&args(&["tokens"])),
            Err("gudea tokens: missing <file.html>".to_string())
        );
    }

    #[test]
    fn bench_dispatches_with_default_iterations() {
        assert_eq!(
            parse_args(&args(&["bench", "page.html"])),
            Ok(Command::Bench {
                path: "page.html".to_string(),
                iterations: 20
            })
        );
    }

    #[test]
    fn bench_dispatches_with_custom_iterations() {
        assert_eq!(
            parse_args(&args(&["bench", "page.html", "--iterations", "7"])),
            Ok(Command::Bench {
                path: "page.html".to_string(),
                iterations: 7
            })
        );
    }

    #[test]
    fn bench_argument_errors() {
        assert_eq!(
            parse_args(&args(&["bench"])),
            Err("gudea bench: missing <file.html>".to_string())
        );
        assert_eq!(
            parse_args(&args(&["bench", "f.html", "--iterations"])),
            Err("gudea bench: --iterations needs a number".to_string())
        );
        assert_eq!(
            parse_args(&args(&["bench", "f.html", "--iterations", "0"])),
            Err("gudea bench: invalid iteration count \"0\"".to_string())
        );
        assert_eq!(
            parse_args(&args(&["bench", "f.html", "extra"])),
            Err("gudea bench: unexpected argument \"extra\"".to_string())
        );
    }

    #[test]
    fn unknown_command_dispatches_to_unknown() {
        assert_eq!(
            parse_args(&args(&["frobnicate"])),
            Ok(Command::Unknown {
                name: "frobnicate".to_string()
            })
        );
    }

    // --- new render subcommand dispatch ---

    #[test]
    fn render_dispatches_with_default_width() {
        assert_eq!(
            parse_args(&args(&["render", "page.html", "out.png"])),
            Ok(Command::Render {
                input: "page.html".to_string(),
                output: "out.png".to_string(),
                width: DEFAULT_RENDER_WIDTH,
            })
        );
    }

    #[test]
    fn render_dispatches_with_custom_width() {
        assert_eq!(
            parse_args(&args(&["render", "page.html", "out.ppm", "--width", "640"])),
            Ok(Command::Render {
                input: "page.html".to_string(),
                output: "out.ppm".to_string(),
                width: 640,
            })
        );
    }

    #[test]
    fn render_argument_errors() {
        assert_eq!(
            parse_args(&args(&["render"])),
            Err("gudea render: missing <file.html>".to_string())
        );
        assert_eq!(
            parse_args(&args(&["render", "page.html"])),
            Err("gudea render: missing <out.png|out.ppm>".to_string())
        );
        assert_eq!(
            parse_args(&args(&["render", "a.html", "b.png", "--width"])),
            Err("gudea render: --width needs a number".to_string())
        );
        assert_eq!(
            parse_args(&args(&["render", "a.html", "b.png", "--width", "0"])),
            Err("gudea render: invalid width \"0\"".to_string())
        );
        assert_eq!(
            parse_args(&args(&["render", "a.html", "b.png", "extra"])),
            Err("gudea render: unexpected argument \"extra\"".to_string())
        );
    }

    // --- new run/eval subcommand dispatch ---

    #[test]
    fn run_dispatches_with_path() {
        assert_eq!(
            parse_args(&args(&["run", "app.js"])),
            Ok(Command::Run {
                path: "app.js".to_string()
            })
        );
    }

    #[test]
    fn run_missing_file_errors() {
        assert_eq!(
            parse_args(&args(&["run"])),
            Err("gudea run: missing <file.js>".to_string())
        );
    }

    #[test]
    fn eval_dispatches_with_expression() {
        assert_eq!(
            parse_args(&args(&["eval", "1+2"])),
            Ok(Command::Eval {
                expr: "1+2".to_string()
            })
        );
    }

    #[test]
    fn eval_joins_unquoted_arguments() {
        assert_eq!(
            parse_args(&args(&["eval", "1", "+", "2"])),
            Ok(Command::Eval {
                expr: "1 + 2".to_string()
            })
        );
    }

    #[test]
    fn eval_missing_expression_errors() {
        assert_eq!(
            parse_args(&args(&["eval"])),
            Err("gudea eval: missing <expr>".to_string())
        );
    }

    #[test]
    fn script_dispatches_and_validates_paths() {
        assert_eq!(
            parse_args(&args(&["script", "page.html", "app.js"])),
            Ok(Command::Script {
                html: "page.html".to_string(),
                js: "app.js".to_string(),
            })
        );
        assert_eq!(
            parse_args(&args(&["script"])),
            Err("gudea script: missing <file.html>".to_string())
        );
        assert_eq!(
            parse_args(&args(&["script", "page.html"])),
            Err("gudea script: missing <file.js>".to_string())
        );
    }

    #[test]
    fn forms_dispatches_with_path() {
        assert_eq!(
            parse_args(&args(&["forms", "page.html"])),
            Ok(Command::Forms {
                path: "page.html".to_string()
            })
        );
    }

    #[test]
    fn forms_missing_file_errors() {
        assert_eq!(
            parse_args(&args(&["forms"])),
            Err("gudea forms: missing <file.html>".to_string())
        );
    }

    #[test]
    fn pdf_dispatches_with_path() {
        assert_eq!(
            parse_args(&args(&["pdf", "doc.pdf"])),
            Ok(Command::Pdf {
                path: std::path::PathBuf::from("doc.pdf")
            })
        );
        assert_eq!(
            parse_args(&args(&["pdf"])),
            Err("gudea pdf: missing <file.pdf>".to_string())
        );
    }

    #[test]
    fn help_text_documents_all_commands() {
        let help = help_text();
        for needle in [
            "gudea parse <file.html>",
            "gudea tokens <file.html>",
            "gudea bench <file.html> [--iterations N]",
            "gudea render <file.html> <out.png|out.ppm> [--width N]",
            "gudea run <file.js>",
            "gudea eval <expr>",
            "gudea script <file.html> <file.js>",
            "gudea forms <file.html>",
            "gudea pdf <file.pdf>",
            "gudea --version",
        ] {
            assert!(help.contains(needle), "help text missing {needle:?}");
        }
    }

    // --- pipeline stage 2: <style> extraction ---

    #[test]
    fn collect_style_text_concatenates_in_document_order() {
        let doc = gudea_html::parse(
            "<html><head><style>a { color: red; }</style></head>\
             <body><p>x</p><style>b { color: blue; }</style></body></html>",
        )
        .document;
        let css = collect_style_text(&doc);
        let a = css.find("a { color: red; }").expect("first sheet text");
        let b = css.find("b { color: blue; }").expect("second sheet text");
        assert!(a < b, "style text must follow document order");
    }

    #[test]
    fn collect_style_text_ignores_script_and_plain_text() {
        let doc = gudea_html::parse(
            "<html><body><script>var s = '<style>nope{}</style>';</script>\
             <p>style { not: css; }</p></body></html>",
        )
        .document;
        let css = collect_style_text(&doc);
        assert!(
            !css.contains("nope{}"),
            "script text must not be treated as CSS"
        );
        assert!(
            !css.contains("not: css"),
            "element text must not be treated as CSS"
        );
    }

    #[test]
    fn script_command_mutates_the_parsed_page() {
        // Scratch files live under the workspace `target/` dir (git-ignored),
        // never in %TEMP%: the temp dir is unreliable on this machine and the
        // project rule is to keep Temp clean.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("gudea-script-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("page.html");
        let js = dir.join("page.js");
        std::fs::write(
            &html,
            "<!DOCTYPE html><html><head></head><body><p id=\"target\">old</p></body></html>",
        )
        .unwrap();
        std::fs::write(
            &js,
            "var el = document.getElementById('target'); \
             console.log(el.textContent); \
             el.textContent = 'new'; \
             el.setAttribute('class', 'changed');",
        )
        .unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_script(
            &html.to_string_lossy(),
            &js.to_string_lossy(),
            &mut out,
            &mut err,
        );
        let stdout = String::from_utf8(out).unwrap();
        let stderr = String::from_utf8(err).unwrap();
        assert_eq!(code, 0, "{stderr}");
        assert!(
            stdout.starts_with("old\n"),
            "console output first: {stdout}"
        );
        assert!(stdout.contains(">new<"), "textContent changed: {stdout}");
        assert!(
            stdout.contains("class=\"changed\""),
            "attribute set: {stdout}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
