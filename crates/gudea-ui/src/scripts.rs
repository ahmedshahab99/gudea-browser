//! Page-script integration for the native window.
//!
//! Navigation, reload and the initial page all funnel through
//! [`render_page`], which runs the page's inline scripts (via the shared
//! `gudea_browser` runner) **before** style collection, layout and raster.
//! There is no console widget, so script failures are surfaced on stderr and
//! rendering continues. Chrome is rasterized by the same engine through
//! `crate::chrome`, which has no scripts.

/// Renders `source` at `viewport_width`, running page scripts first.
///
/// Script errors are printed to stderr with a `gudea-window:` prefix; they
/// never abort the render. Use [`render_page_reporting`] when the errors need
/// to be inspected instead of printed.
pub fn render_page(
    source: &str,
    viewport_width: u32,
) -> Result<gudea_browser::RenderedPage, String> {
    let (page, errors) = render_page_reporting(source, viewport_width)?;
    for error in &errors {
        eprintln!("gudea-window: page script error: {error}");
    }
    Ok(page)
}

/// Like [`render_page`], but returns the script errors to the caller without
/// printing them. Kept public so the UI's script behaviour is testable
/// without opening a window.
pub fn render_page_reporting(
    source: &str,
    viewport_width: u32,
) -> Result<
    (
        gudea_browser::RenderedPage,
        Vec<gudea_browser::PageScriptError>,
    ),
    String,
> {
    gudea_browser::render_html_source_with_scripts(source, viewport_width)
        .map_err(|error| format!("gudea-window: render failed: {}", error.message()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUTATING: &str = "<!DOCTYPE html><html><head></head><body>\
        <p id=\"t\">before</p>\
        <script>document.getElementById('t').textContent = 'AFTER';</script>\
        </body></html>";

    const EXPECTED: &str = "<!DOCTYPE html><html><head></head><body>\
        <p id=\"t\">AFTER</p>\
        </body></html>";

    #[test]
    fn page_script_mutation_is_visible_in_the_painted_canvas() {
        let (mutated, errors) = render_page_reporting(MUTATING, 320).expect("render scripted page");
        assert!(errors.is_empty(), "unexpected script errors: {errors:?}");
        let (expected, _) = render_page_reporting(EXPECTED, 320).expect("render expected page");
        assert_eq!(
            mutated.canvas.pixels(),
            expected.canvas.pixels(),
            "the painted pixels must reflect the script's DOM mutation"
        );
        assert_eq!(mutated.canvas.width(), expected.canvas.width());
        assert_eq!(mutated.canvas.height(), expected.canvas.height());
    }

    #[test]
    fn unscripted_page_has_no_script_errors() {
        let (page, errors) = render_page_reporting("<p>plain</p>", 320).expect("render");
        assert!(errors.is_empty());
        assert!(page.canvas.width() > 0);
    }

    #[test]
    fn script_errors_are_returned_without_aborting_the_render() {
        let source = "<html><body><p>ok</p>\
            <script>throw new Error('boom')</script>\
            <p>still here</p></body></html>";
        let (page, errors) = render_page_reporting(source, 320).expect("render continues");
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].to_string().contains("boom"),
            "error should carry the JS message: {}",
            errors[0]
        );
        assert!(page.canvas.width() > 0, "a canvas is still produced");
    }

    #[test]
    fn later_scripts_still_run_after_an_earlier_error() {
        let source = "<html><body><p id=\"t\">before</p>\
            <script>throw new Error('first')</script>\
            <script>document.getElementById('t').textContent = 'after error'</script>\
            </body></html>";
        let (page, errors) = render_page_reporting(source, 320).expect("render");
        assert_eq!(errors.len(), 1);
        let expected_source = "<html><body><p id=\"t\">after error</p></body></html>";
        let (expected, _) = render_page_reporting(expected_source, 320).expect("render expected");
        assert_eq!(page.canvas.pixels(), expected.canvas.pixels());
    }

    #[test]
    fn render_page_prints_errors_and_returns_a_canvas() {
        let page = render_page(
            "<html><body><p>x</p><script>undefinedFunction()</script></body></html>",
            320,
        )
        .expect("render continues after script error");
        assert!(page.canvas.width() > 0);
    }
}
