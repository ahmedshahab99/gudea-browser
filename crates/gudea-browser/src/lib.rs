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
//! * `gudea --version` / `gudea --help`.
//!
//! ## The `render` pipeline, stage by stage
//!
//! | # | Stage | Driven by | Status |
//! | --- | --- | --- | --- |
//! | 1 | HTML parse | `gudea_html::parse` | *Implemented and tested* (gudea-html) |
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
//! ## Honest gaps in this milestone
//!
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
//! * Text is drawn with `gudea-renderer`'s documented micro-font
//!   placeholder (embedded 5×7 ASCII bitmap, integer scaling, bi-level
//!   pixels — no shaping, hinting, kerning, antialiasing or font
//!   fallback). Real font rendering is *Planned*.
//! * PNG output uses stored-deflate (uncompressed but fully valid) zlib
//!   blocks; PNG compression is *Planned* (gudea-renderer).
//! * Rasterization is capped at [`MAX_OUTPUT_PIXELS`] (checked before any
//!   allocation) so a hostile `--width` cannot exhaust memory —
//!   *Implemented and tested* here.
//!
//! Status labels follow `documentation/status.md`: *Implemented and
//! tested*, *Implemented but not fully tested*, *Partially implemented*,
//! *Planned*, *Blocked*.

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gudea_dom::Document;
use gudea_engine::style::StyleEngine;
use gudea_layout::{FixedWidthMeasurer, LayoutBox, StyleSource};
use gudea_renderer::{render_to_canvas, write_png, write_ppm, Canvas, Color, DisplayListBuilder};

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
/// All process I/O happens here; [`parse_args`] is pure.
pub fn run(cmd: &Command) -> ExitCode {
    match cmd {
        Command::Version => {
            println!("gudea {VERSION}");
            ExitCode::SUCCESS
        }
        Command::Help => {
            print!("{}", help_text());
            ExitCode::SUCCESS
        }
        Command::Unknown { name } => {
            eprintln!("gudea: unknown command {name:?}\n");
            print!("{}", help_text());
            ExitCode::FAILURE
        }
        Command::Parse { path } => cmd_parse(path),
        Command::Tokens { path } => cmd_tokens(path),
        Command::Bench { path, iterations } => cmd_bench(path, *iterations),
        Command::Render {
            input,
            output,
            width,
        } => cmd_render(input, output, *width),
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
         \x20 gudea --version                      Print the version"
    )
}

fn read_input(path: &str) -> Result<String, ExitCode> {
    std::fs::read_to_string(path).map_err(|err| {
        eprintln!("gudea: cannot read {path}: {err}");
        ExitCode::FAILURE
    })
}

fn cmd_parse(path: &str) -> ExitCode {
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

fn cmd_tokens(path: &str) -> ExitCode {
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

fn cmd_bench(path: &str, iterations: u32) -> ExitCode {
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
    ReadInput {
        path: String,
        error: std::io::Error,
    },
    /// The output file's extension is neither `.png` nor `.ppm`.
    UnsupportedExtension { path: String },
    /// Layout produced nothing (the document root is `display: none`).
    NoLayout,
    /// The requested image exceeds [`MAX_OUTPUT_PIXELS`].
    TooLarge { width: u32, height: u64 },
    /// The image file could not be written.
    WriteOutput {
        path: String,
        error: std::io::Error,
    },
}

impl RenderError {
    /// The exact error line printed on stderr.
    pub fn message(&self) -> String {
        match self {
            RenderError::ReadInput { path, error } => {
                format!("gudea render: cannot read {path}: {error}")
            }
            RenderError::UnsupportedExtension { path } => format!(
                "gudea render: unsupported output extension for {path} (use .png or .ppm)"
            ),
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
            .map_or(false, |t| t.eq_ignore_ascii_case("style"))
        {
            css.push_str(&doc.text_content(id));
            css.push('\n');
        }
    }
    css
}

/// The laid-out content extent (max content right/bottom, CSS px) across
/// the box tree, and the number of element nodes that produced boxes.
fn content_extent(doc: &Document, root: &LayoutBox) -> (f32, f32, usize) {
    let mut max_right = 0.0f32;
    let mut max_bottom = 0.0f32;
    let mut elements = 0usize;
    let mut stack: Vec<&LayoutBox> = vec![root];
    while let Some(b) = stack.pop() {
        if b
            .node
            .map_or(false, |id| doc.data(id).map_or(false, |d| d.is_element()))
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
    let source =
        std::fs::read_to_string(input).map_err(|error| RenderError::ReadInput {
            path: input.display().to_string(),
            error,
        })?;

    // Stage 1: HTML parse.
    let parsed = gudea_html::parse(&source);
    for error in &parsed.errors {
        eprintln!("parse error: {}", error.message);
    }
    let doc = parsed.document;

    // Stage 2 + 3: <style> text in source order, then CSS parse.
    let css = collect_style_text(&doc);
    let parsed_css = gudea_css::parse_stylesheet(&css);
    for error in &parsed_css.errors {
        eprintln!("css parse error at byte {}: {}", error.position, error.message);
    }

    // Stage 4: cascade. Registration order = <style> source order (the
    // text is concatenated in document order into one sheet). Per-element
    // StyleEngine::compute runs during box-tree construction through
    // gudea-layout's StyleSource impl for StyleEngine. UA defaults come
    // from gudea-engine's UA element table (module docs).
    let mut engine = StyleEngine::new();
    engine.add_stylesheet(parsed_css.stylesheet);
    let styles: &dyn StyleSource = &engine;

    // Stage 5: layout. The viewport height is nominal 4:3 (it only feeds
    // percentage heights and position: fixed); the image height below is
    // content-driven. Text metrics use the documented placeholder
    // measurer until GUDEA's font stack lands.
    let measurer = FixedWidthMeasurer::new();
    let viewport_width = width as f32;
    let viewport_height = (width as f32) * 3.0 / 4.0;
    let layout = gudea_layout::layout_document(
        &doc,
        doc.root(),
        styles,
        &measurer,
        viewport_width,
        viewport_height,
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
    let canvas: Canvas = render_to_canvas(
        &list,
        width as usize,
        image_height as usize,
        Some(WHITE),
    );

    // Stage 8: encode + write by extension.
    let write_err = |error: std::io::Error| RenderError::WriteOutput {
        path: output.display().to_string(),
        error,
    };
    match format {
        OutputFormat::Png => write_png(&canvas, output).map_err(write_err)?,
        OutputFormat::Ppm => write_ppm(&canvas, output).map_err(write_err)?,
    }
    let output_bytes = std::fs::metadata(output).map_err(write_err)?.len();

    Ok(RenderSummary {
        elements,
        viewport_width: width,
        content_width,
        content_height,
        image_width: width,
        image_height,
        output_bytes,
    })
}

fn cmd_render(input: &str, output: &str, width: u32) -> ExitCode {
    match render_html_file(Path::new(input), Path::new(output), width) {
        Ok(s) => {
            println!(
                "gudea render: {} elements laid out, content {}x{} px, {} bytes written to {}",
                s.elements, s.content_width, s.content_height, s.output_bytes, output
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", err.message());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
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

    #[test]
    fn help_text_documents_all_commands() {
        let help = help_text();
        for needle in [
            "gudea parse <file.html>",
            "gudea tokens <file.html>",
            "gudea bench <file.html> [--iterations N]",
            "gudea render <file.html> <out.png|out.ppm> [--width N]",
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
        assert!(!css.contains("nope{}"), "script text must not be treated as CSS");
        assert!(!css.contains("not: css"), "element text must not be treated as CSS");
    }
}
