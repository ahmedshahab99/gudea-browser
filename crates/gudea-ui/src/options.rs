//! Command-line parsing and the built-in welcome page for `gudea-window`.
//!
//! This is pure data (no windowing calls), so it is fully unit-testable
//! without a display server.

use std::path::PathBuf;

use crate::navigation::is_url;

/// Where the page content comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageSource {
    /// The built-in welcome document (no file I/O, no network).
    Welcome,
    /// The engine-rendered settings page ("about:settings").
    Settings,
    /// A local HTML file, read once at startup and on reload.
    File(PathBuf),
    /// An `http://` or `https://` URL fetched through `gudea-network`.
    Url(String),
}

/// A parsed `gudea-window` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOptions {
    /// Page to display.
    pub source: PageSource,
    /// CSS-pixel viewport width handed to the engine's layout stage.
    pub viewport_width: u32,
    /// Initial native window width in physical pixels.
    pub window_width: u32,
    /// Initial native window height in physical pixels.
    pub window_height: u32,
    /// Print usage instead of opening a window.
    pub help: bool,
    /// Opt in to the process-backed navigation demonstration (default off).
    pub process_backed: bool,
    /// Directory downloaded files are written to; `None` means the window
    /// falls back to `<profile>/downloads` (see `--download-dir`).
    pub download_dir: Option<PathBuf>,
}

impl Default for UiOptions {
    fn default() -> Self {
        UiOptions {
            source: PageSource::Welcome,
            viewport_width: 1280,
            window_width: 1280,
            window_height: 800,
            help: false,
            process_backed: false,
            download_dir: None,
        }
    }
}

/// Maps `argv` (program name already stripped) to [`UiOptions`].
pub fn parse_args(args: &[String]) -> Result<UiOptions, String> {
    let mut out = UiOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => out.help = true,
            "--process-backed" => out.process_backed = true,
            "--width" => {
                i += 1;
                let raw = args.get(i).ok_or("gudea-window: --width needs a value")?;
                let value = raw
                    .parse::<u32>()
                    .map_err(|_| format!("gudea-window: invalid width {raw:?}"))?;
                if value == 0 {
                    return Err("gudea-window: --width must be at least 1".to_string());
                }
                out.viewport_width = value;
                out.window_width = value;
            }
            "--download-dir" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or("gudea-window: --download-dir needs a value")?;
                if raw.is_empty() {
                    return Err("gudea-window: --download-dir must not be empty".to_string());
                }
                out.download_dir = Some(PathBuf::from(raw));
            }
            "--height" => {
                i += 1;
                let raw = args.get(i).ok_or("gudea-window: --height needs a value")?;
                let value = raw
                    .parse::<u32>()
                    .map_err(|_| format!("gudea-window: invalid height {raw:?}"))?;
                if value == 0 {
                    return Err("gudea-window: --height must be at least 1".to_string());
                }
                out.window_height = value;
            }
            other if other.starts_with('-') => {
                return Err(format!("gudea-window: unexpected flag {other:?}"));
            }
            path => {
                if out.source != PageSource::Welcome {
                    return Err(format!("gudea-window: unexpected argument {path:?}"));
                }
                out.source = if is_url(path) {
                    PageSource::Url(path.to_string())
                } else {
                    PageSource::File(PathBuf::from(path))
                };
            }
        }
        i += 1;
    }
    Ok(out)
}

/// Detects the demonstration-child invocation before normal option parsing.
///
/// The supervisor launches `binary --child-mode <id>` (see
/// `gudea_platform::supervisor::ChildSpec::argv`), so the marker is always the
/// first argument. This is an argv marker only: it applies **no** OS sandbox.
/// Returns `Ok(None)` for ordinary `gudea-window` invocations.
pub fn parse_child_mode(args: &[String]) -> Result<Option<u64>, String> {
    if args.first().map(String::as_str) != Some("--child-mode") {
        return Ok(None);
    }
    if args.len() != 2 {
        return Err("gudea-window: --child-mode needs exactly one id".to_string());
    }
    args[1]
        .parse::<u64>()
        .map(Some)
        .map_err(|_| format!("gudea-window: invalid child id {:?}", args[1]))
}

/// The exact `gudea-window --help` text.
pub fn usage() -> String {
    format!(
        "gudea-window — GUDEA Browser native window (engine-rendered page)\n\
         \n\
         usage:\n\
         \x20 gudea-window [file.html|http://host/path] [--width N] [--height N] [--download-dir DIR]\n\
         \n\
         --download-dir <path> chooses where files fetched via a\n\
         `download:<url>` address-bar entry are written (default:\n\
         <profile>/downloads). The directory is created on first use.\n\
         \n\
         --process-backed opts into a demonstration that reuses/spawns a child\n\
         across site boundaries and dispatches a typed IPC render request. The\n\
         child is NOT sandboxed; it inherits the ordinary OS security context.\n\
         Its pixel hash is data only — the parent still renders for display.\n\
         --child-mode <id> is the internal child entry point: it serves one IPC\n\
         request from stdin and writes a hash to stdout, with no window.\n\
         \n\
         With no argument, a built-in welcome page is displayed. An http(s)\n\
         URL is fetched with rustls-backed TLS; any other argument is a file.\n\
         Type a URL or path and press Enter to navigate; Backspace edits the\n\
         text, Escape exits, F5 (or Ctrl+R) reloads. Ctrl+Tab, Ctrl+1 and\n\
         Ctrl+2 switch tabs; F3 toggles reader mode. Ctrl+K opens the command palette (type to filter, Up/Down to select, Enter to run, Esc to close), including the engine-rendered settings page. The typed text is shown live in the on-screen\n\
         address bar, which is drawn by GUDEA's own engine.\n\
         \n\
         The page and chrome are parsed, styled, laid out and rasterized by\n\
         GUDEA's own engine, composited into one RGBA buffer and uploaded to\n\
         the GPU as a texture. No WebView is used."
    )
}

/// A self-contained page that exercises the HTML/CSS/layout/render pipeline
/// on startup, including nesting, a class selector, a list and a table.
pub fn welcome_html() -> &'static str {
    "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>GUDEA</title>\
     <style>body { margin: 32px; font-family: sans-serif; color: #202020; }\
     h1 { color: #2f5fbf; } .card { border: 2px solid #8888aa; padding: 12px; margin: 16px 0; }\
     .note { color: #555; } table { border-collapse: collapse; margin-top: 12px; }\
     td { border: 1px solid #999; padding: 4px 10px; }</style></head><body>\
     <h1>GUDEA Browser</h1>\
     <p class=\"note\">An independent browser engine, written in Rust from scratch.</p>\
     <div class=\"card\"><strong>Native window</strong>\
     <p>This page was parsed, styled, laid out and rasterized by GUDEA's own engine, \
     then uploaded to the GPU as a texture. No WebView, no embedded browser engine.</p></div>\
     <h2>Engine stages</h2><ul><li>HTML tokenizer and tree builder</li>\
     <li>CSS parser, cascade and computed styles</li>\
     <li>Block, inline and flexbox layout</li>\
     <li>Display list and software rasterizer</li>\
     <li>JavaScript interpreter and builtins</li></ul>\
     <table><tr><td>Stage</td><td>Status</td></tr>\
     <tr><td>Engine</td><td>first-party Rust</td></tr>\
     <tr><td>UI</td><td>winit + wgpu infrastructure</td></tr></table>\
     </body></html>"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_show_welcome_page() {
        let opts = parse_args(&[]).unwrap();
        assert_eq!(opts.source, PageSource::Welcome);
        assert_eq!(opts.viewport_width, 1280);
        assert_eq!(opts.window_height, 800);
        assert!(!opts.help);
    }

    #[test]
    fn process_backed_mode_defaults_to_off_and_can_be_requested() {
        assert!(!parse_args(&[]).unwrap().process_backed);
        let opts = parse_args(&argv(&["--process-backed", "page.html"])).unwrap();
        assert!(opts.process_backed);
        assert_eq!(opts.source, PageSource::File(PathBuf::from("page.html")));
    }

    #[test]
    fn child_mode_is_parsed_before_normal_options() {
        assert_eq!(parse_child_mode(&argv(&["--child-mode", "7"])), Ok(Some(7)));
        assert_eq!(parse_child_mode(&argv(&["--child-mode", "0"])), Ok(Some(0)));
        assert_eq!(parse_child_mode(&argv(&["page.html"])), Ok(None));
        assert_eq!(parse_child_mode(&[]), Ok(None));
    }

    #[test]
    fn malformed_child_mode_invocations_are_rejected() {
        assert!(parse_child_mode(&argv(&["--child-mode"])).is_err());
        assert!(parse_child_mode(&argv(&["--child-mode", "x"])).is_err());
        assert!(parse_child_mode(&argv(&["--child-mode", "1", "extra"])).is_err());
    }

    #[test]
    fn usage_documents_the_demonstration_and_its_non_sandbox_scope() {
        let text = usage();
        assert!(text.contains("--process-backed"));
        assert!(text.contains("--child-mode <id>"));
        assert!(text.contains("NOT sandboxed"));
    }

    #[test]
    fn parses_file_and_flags() {
        let opts = parse_args(&argv(&["page.html", "--width", "900", "--height", "600"])).unwrap();
        assert_eq!(opts.source, PageSource::File(PathBuf::from("page.html")));
        assert_eq!(opts.viewport_width, 900);
        assert_eq!(opts.window_width, 900);
        assert_eq!(opts.window_height, 600);
    }

    #[test]
    fn download_dir_defaults_to_none_and_parses_a_value() {
        assert_eq!(parse_args(&[]).unwrap().download_dir, None);
        let opts = parse_args(&argv(&["--download-dir", "some/dir", "page.html"])).unwrap();
        assert_eq!(opts.download_dir, Some(PathBuf::from("some/dir")));
        assert_eq!(opts.source, PageSource::File(PathBuf::from("page.html")));
        let opts = parse_args(&argv(&["page.html", "--download-dir", "C:\\dl"])).unwrap();
        assert_eq!(opts.download_dir, Some(PathBuf::from("C:\\dl")));
    }

    #[test]
    fn usage_documents_the_download_dir_option() {
        let text = usage();
        assert!(text.contains("--download-dir <path>"));
        assert!(text.contains("download:<url>"));
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(parse_args(&argv(&["a.html", "b.html"])).is_err());
        assert!(parse_args(&argv(&["--width", "0"])).is_err());
        assert!(parse_args(&argv(&["--height", "x"])).is_err());
        assert!(parse_args(&argv(&["--download-dir"])).is_err());
        assert!(parse_args(&argv(&["--download-dir", ""])).is_err());
        assert!(parse_args(&argv(&["--bogus"])).is_err());
    }

    #[test]
    fn parses_http_url_argument() {
        let opts = parse_args(&argv(&["http://example.com/a?b=1"])).unwrap();
        assert_eq!(
            opts.source,
            PageSource::Url("http://example.com/a?b=1".to_string())
        );
    }

    #[test]
    fn parses_https_url_with_flags_and_case_insensitive_scheme() {
        let opts = parse_args(&argv(&[
            "HTTPS://example.com/x",
            "--width",
            "1024",
            "--height",
            "768",
        ]))
        .unwrap();
        assert_eq!(
            opts.source,
            PageSource::Url("HTTPS://example.com/x".to_string())
        );
        assert_eq!(opts.viewport_width, 1024);
        assert_eq!(opts.window_height, 768);
    }

    #[test]
    fn rejects_multiple_locations_including_urls() {
        assert!(parse_args(&argv(&["http://a.test", "b.html"])).is_err());
        assert!(parse_args(&argv(&["https://a.test", "https://b.test"])).is_err());
    }

    #[test]
    fn local_path_argument_still_resolves_to_file() {
        let opts = parse_args(&argv(&["./pages/index.html"])).unwrap();
        assert_eq!(
            opts.source,
            PageSource::File(PathBuf::from("./pages/index.html"))
        );
    }

    #[test]
    fn welcome_page_is_real_html() {
        let html = welcome_html();
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("GUDEA Browser"));
        let parsed = gudea_browser::render_html_source(html, 900);
        let page = parsed.expect("welcome page must render");
        assert!(page.elements > 0);
        assert_eq!(page.canvas.width(), 900);
        assert!(page.canvas.height() > 0);
    }
}
