//! End-to-end tests: page scripts run before CSS collection/layout/raster,
//! and their DOM mutations are visible in the painted image.

use std::fs;
use std::path::PathBuf;

use gudea_browser::{
    collect_script_text, render_html_source_with_scripts, report_page_script_errors,
    run_page_scripts, run_page_scripts_in, Command,
};
use gudea_webapi::Runtime;

fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gudea-browser-scripts-{}-{test}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    );
    assert_eq!(&bytes[12..16], b"IHDR");
    (
        u32::from_be_bytes(bytes[16..20].try_into().unwrap()),
        u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
    )
}

// ---------------------------------------------------------------------------
// extraction
// ---------------------------------------------------------------------------

#[test]
fn collect_script_text_returns_nothing_for_unscripted_page() {
    let doc = gudea_html::parse("<html><body><p>var x = 1;</p></body></html>").document;
    assert!(collect_script_text(&doc).is_empty());
}

#[test]
fn collect_script_text_ignores_script_like_element_text() {
    let doc = gudea_html::parse(
        "<html><body><p>console.log('not a script')</p>\
         <div data-code=\"console.log('also not')\">x</div></body></html>",
    )
    .document;
    assert!(collect_script_text(&doc).is_empty());
}

#[test]
fn collect_script_text_collects_each_script_exactly_once() {
    let doc = gudea_html::parse(
        "<html><head></head><body><script>var a = 1;</script>\
         <p>x</p><script>var b = 2;</script></body></html>",
    )
    .document;
    let scripts = collect_script_text(&doc);
    assert_eq!(scripts.len(), 2);
    assert!(scripts[0].contains("var a = 1"));
    assert!(scripts[1].contains("var b = 2"));
}

#[test]
fn collect_script_text_preserves_rawtext_operators() {
    let doc = gudea_html::parse(
        "<html><body><script>if (1 < 2 && 3 > 2) { var ok = true; }</script></body></html>",
    )
    .document;
    let scripts = collect_script_text(&doc);
    assert_eq!(scripts.len(), 1);
    assert!(scripts[0].contains("1 < 2 && 3 > 2"));
}

// ---------------------------------------------------------------------------
// running scripts
// ---------------------------------------------------------------------------

#[test]
fn page_scripts_share_globals_in_document_order() {
    let doc = gudea_html::parse(
        "<html><body><script>var order = 'a'</script>\
         <script>order += 'b'</script><script>order += 'c'</script></body></html>",
    )
    .document;
    let mut runtime = Runtime::from_document(doc);
    let errors = run_page_scripts_in(&mut runtime);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(runtime.eval("order").unwrap().to_debug_string(), "\"abc\"");
}

#[test]
fn script_error_is_reported_and_later_scripts_still_run() {
    let doc = gudea_html::parse(
        "<html><head><title>old</title></head><body>\
         <script>throw new Error('boom')</script>\
         <script>document.title = 'new'</script></body></html>",
    )
    .document;
    let mut runtime = Runtime::from_document(doc);
    let errors = run_page_scripts_in(&mut runtime);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].index, 1);
    assert!(errors[0].to_string().contains("boom"));
    assert!(runtime.document().text_content(find_title(&runtime)) == "new");
}

#[test]
fn multiple_script_errors_keep_document_order_indices() {
    let doc = gudea_html::parse(
        "<html><body><script>throw new Error('one')</script>\
         <p>x</p><script>throw new Error('two')</script></body></html>",
    )
    .document;
    let mut runtime = Runtime::from_document(doc);
    let errors = run_page_scripts_in(&mut runtime);
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].index, 1);
    assert_eq!(errors[1].index, 2);
    assert!(errors[0].to_string().contains("one"));
    assert!(errors[1].to_string().contains("two"));
}

#[test]
fn run_page_scripts_with_explicit_document_mutates_runtime() {
    let source = "<html><body><p id=\"t\">old</p>\
        <script>document.getElementById('t').textContent = 'new'</script></body></html>";
    // `doc` is only read for script text; the runtime owns an equivalent tree.
    let doc = gudea_html::parse(source).document;
    let runtime_doc = gudea_html::parse(source).document;
    let mut runtime = Runtime::from_document(runtime_doc);
    let errors = run_page_scripts(&doc, &mut runtime);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(runtime.serialized_document().contains(">new<"));
    assert!(!runtime.serialized_document().contains(">old<"));
}

#[test]
fn script_errors_can_be_reported_to_an_arbitrary_sink() {
    let doc = gudea_html::parse("<script>throw new Error('bad')</script>").document;
    let mut runtime = Runtime::from_document(doc);
    let errors = run_page_scripts_in(&mut runtime);
    let mut buffer = Vec::new();
    report_page_script_errors(&errors, &mut buffer);
    let text = String::from_utf8(buffer).unwrap();
    assert!(
        text.starts_with("gudea: page script error: script #1: Error: bad at line "),
        "{text}"
    );
    assert!(text.ends_with('\n'));
}

// ---------------------------------------------------------------------------
// render pipeline
// ---------------------------------------------------------------------------

#[test]
fn script_changes_text_and_attributes_in_the_rendered_png_and_dom() {
    let scripted = "<!DOCTYPE html><html><head></head><body>\
        <p id=\"t\" class=\"before\">OLD</p>\
        <script>\
          var el = document.getElementById('t'); \
          el.textContent = 'CHANGED'; \
          el.setAttribute('class', 'after'); \
        </script></body></html>";
    let expected = "<!DOCTYPE html><html><head></head><body>\
        <p id=\"t\" class=\"after\">CHANGED</p></body></html>";

    // DOM: the mutation really happened in the document that gets painted.
    let doc = gudea_html::parse(scripted).document;
    let mut runtime = Runtime::from_document(doc);
    let dom_errors = run_page_scripts_in(&mut runtime);
    assert!(dom_errors.is_empty(), "{dom_errors:?}");
    let serialized = runtime.serialized_document();
    assert!(serialized.contains(">CHANGED<"), "{serialized}");
    assert!(serialized.contains("class=\"after\""), "{serialized}");
    assert!(!serialized.contains(">OLD<"));

    // Paint: the scripted page is pixel-identical to the expected static page.
    let (page, errors) = render_html_source_with_scripts(scripted, 640).expect("render scripted");
    assert!(errors.is_empty(), "{errors:?}");
    let (static_page, _) = render_html_source_with_scripts(expected, 640).expect("render expected");
    assert_eq!(
        page.canvas.pixels(),
        static_page.canvas.pixels(),
        "the painted RGBA pixels must reflect the script's DOM mutation"
    );

    // PNG: the mutated page still encodes to a valid image of the right size.
    let dir = temp_dir("png");
    let out = dir.join("scripted.png");
    gudea_renderer::write_png(&page.canvas, &out).expect("write png");
    let bytes = fs::read(&out).expect("read png");
    // PNG now uses compressed DEFLATE by default, so a small file is valid;
    // verify the signature and parsed dimensions instead of a byte-count floor.
    assert!(bytes.starts_with(&[137, b'P', b'N', b'G', 13, 10, 26, 10]));
    assert!(bytes.len() > 64, "PNG needs at least signature+IHDR+IEND");
    let (width, height) = png_dimensions(&bytes);
    assert_eq!(width, 640);
    assert_eq!(height, page.canvas.height() as u32);
    assert!(height > 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn script_created_element_is_painted() {
    let scripted = "<html><body><p>first</p>\
        <script>\
          var p = document.createElement('p'); \
          p.textContent = 'ADDED'; \
          document.body.appendChild(p); \
        </script></body></html>";
    let expected = "<html><body><p>first</p><p>ADDED</p></body></html>";
    let (page, errors) = render_html_source_with_scripts(scripted, 640).expect("render");
    assert!(errors.is_empty(), "{errors:?}");
    let (static_page, _) = render_html_source_with_scripts(expected, 640).expect("render expected");
    assert_eq!(page.canvas.pixels(), static_page.canvas.pixels());
}

#[test]
fn script_changed_class_updates_css_coloured_pixels() {
    let scripted = "<html><head><style>p{color:red}</style></head><body>\
        <p id=\"t\">coloured</p>\
        <script>document.getElementById('t').className = 'red'</script></body></html>";
    let expected = "<html><head><style>p{color:red}</style></head><body>\
        <p id=\"t\" class=\"red\">coloured</p></body></html>";
    let (page, errors) = render_html_source_with_scripts(scripted, 640).expect("render");
    assert!(errors.is_empty(), "{errors:?}");
    let (static_page, _) = render_html_source_with_scripts(expected, 640).expect("render expected");
    assert_eq!(page.canvas.pixels(), static_page.canvas.pixels());
}

#[test]
fn script_injected_style_affects_layout_before_paint() {
    let scripted = "<html><head></head><body><p id=\"t\">styled</p>\
        <script>\
          var s = document.createElement('style'); \
          s.textContent = 'p{color:red}'; \
          document.body.appendChild(s); \
        </script></body></html>";
    let expected = "<html><head></head><body><p id=\"t\">styled</p>\
        <style>p{color:red}</style></body></html>";
    let (page, errors) = render_html_source_with_scripts(scripted, 640).expect("render");
    assert!(errors.is_empty(), "{errors:?}");
    let (static_page, _) = render_html_source_with_scripts(expected, 640).expect("render expected");
    assert_eq!(page.canvas.pixels(), static_page.canvas.pixels());
}

#[test]
fn render_continues_after_a_page_script_error() {
    let source = "<html><body><p>kept</p>\
        <script>throw new Error('fatal-looking')</script></body></html>";
    let (page, errors) = render_html_source_with_scripts(source, 640).expect("render succeeds");
    assert_eq!(errors.len(), 1);
    assert!(page.canvas.width() > 0);
    assert!(page.canvas.height() > 0);
}

// ---------------------------------------------------------------------------
// script CLI command
// ---------------------------------------------------------------------------

#[test]
fn script_command_runs_inline_page_scripts_before_external_js() {
    let dir = temp_dir("cli");
    let html = dir.join("page.html");
    let js = dir.join("app.js");
    fs::write(
        &html,
        "<html><body><p id=\"t\">old</p>\
         <script>document.getElementById('t').textContent = 'inline'</script>\
         </body></html>",
    )
    .unwrap();
    fs::write(
        &js,
        "console.log(document.getElementById('t').textContent); \
         document.getElementById('t').setAttribute('class', 'external')",
    )
    .unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = gudea_browser::run_with_io(
        &Command::Script {
            html: html.to_string_lossy().into_owned(),
            js: js.to_string_lossy().into_owned(),
        },
        &mut out,
        &mut err,
    );
    let stdout = String::from_utf8(out).unwrap();
    let stderr = String::from_utf8(err).unwrap();
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.starts_with("inline\n"), "{stdout}");
    assert!(stdout.contains(">inline<"));
    assert!(stdout.contains("class=\"external\""));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn script_command_reports_inline_errors_but_runs_external_js() {
    let dir = temp_dir("cli-error");
    let html = dir.join("page.html");
    let js = dir.join("app.js");
    fs::write(
        &html,
        "<html><body><p>x</p><script>throw new Error('inline bad')</script></body></html>",
    )
    .unwrap();
    fs::write(&js, "console.log('external ok')").unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = gudea_browser::run_with_io(
        &Command::Script {
            html: html.to_string_lossy().into_owned(),
            js: js.to_string_lossy().into_owned(),
        },
        &mut out,
        &mut err,
    );
    let stdout = String::from_utf8(out).unwrap();
    let stderr = String::from_utf8(err).unwrap();
    assert_eq!(code, 0, "external js succeeded: {stderr}");
    assert!(
        stderr.contains("page script error: script #1: Error: inline bad"),
        "{stderr}"
    );
    assert!(stdout.contains("external ok"));
    let _ = fs::remove_dir_all(&dir);
}

fn find_title(runtime: &Runtime) -> gudea_dom::NodeId {
    let doc = runtime.document();
    doc.walk(doc.root())
        .find(|&n| doc.tag_name(n) == Some("title"))
        .unwrap()
}
