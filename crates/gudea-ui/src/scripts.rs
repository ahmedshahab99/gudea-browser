//! Page-script integration for the native window.
//!
//! Navigation, reload and the initial page all funnel through
//! [`render_page`], which runs the page's inline scripts (via the shared
//! `gudea_browser` runner) **before** style collection, layout and raster.
//! There is no console widget, so script failures are surfaced on stderr and
//! rendering continues. Chrome is rasterized by the same engine through
//! `crate::chrome`, which has no scripts.

use gudea_browser::Viewport;

/// Outcome of a Privacy Shield render, returned as data for the UI status line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrivacyStats {
    pub hidden_elements: usize,
    pub blocked_requests: usize,
}

/// Renders `source` in an explicit [`Viewport`], running page scripts first.
/// This is the responsive path called by the window on load, resize, reload
/// and reader toggles: `@media` rules are re-evaluated for `viewport` by the
/// engine's viewport-aware style API.
pub fn render_page_in_viewport(
    source: &str,
    viewport: Viewport,
) -> Result<gudea_browser::RenderedPage, String> {
    let (page, errors) = render_page_reporting_in_viewport(source, viewport)?;
    for error in &errors {
        eprintln!("gudea-window: page script error: {error}");
    }
    Ok(page)
}

/// Like [`render_page_in_viewport`], but returns script errors to the caller.
pub fn render_page_reporting_in_viewport(
    source: &str,
    viewport: Viewport,
) -> Result<
    (
        gudea_browser::RenderedPage,
        Vec<gudea_browser::PageScriptError>,
    ),
    String,
> {
    gudea_browser::render_html_source_with_scripts_in_viewport(source, viewport).map_err(|error| {
        format!(
            "gudea-window: responsive render failed: {}",
            error.message()
        )
    })
}

/// Renders `source` with a Privacy Shield policy compiled from `rules_text`.
/// Element hiding and request verdicts use the same live `viewport` as the
/// normal responsive path. No network request is issued here.
pub fn render_page_with_privacy_in_viewport(
    source: &str,
    viewport: Viewport,
    rules_text: &str,
    page_url: &str,
) -> Result<(gudea_browser::RenderedPage, PrivacyStats), String> {
    let policy = gudea_browser::PrivacyPolicy::from_text(rules_text, page_url);
    let result =
        gudea_browser::render_html_source_with_privacy_in_viewport(source, viewport, &policy)
            .map_err(|error| format!("gudea-window: privacy render failed: {}", error.message()))?;
    for error in &result.script_errors {
        eprintln!("gudea-window: page script error: {error}");
    }
    Ok((
        result.page,
        PrivacyStats {
            hidden_elements: result.hidden_elements,
            blocked_requests: result.blocked_requests.len(),
        },
    ))
}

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

    fn viewport(width: f32, height: f32) -> Viewport {
        Viewport {
            width,
            height,
            device_pixel_ratio: 1.0,
            ..Viewport::default()
        }
    }

    #[test]
    fn responsive_render_reevaluates_media_queries() {
        let source = "<html><head><style>html,body{margin:0}\
            #b{width:30px;height:30px;background-color:white}\
            @media (min-width:600px){#b{background-color:black}}\
            </style></head><body><div id=\"b\"></div></body></html>";
        let narrow = render_page_in_viewport(source, viewport(400.0, 400.0)).expect("narrow");
        let wide = render_page_in_viewport(source, viewport(800.0, 400.0)).expect("wide");
        let px = |p: &gudea_browser::RenderedPage| p.canvas.pixels()[5 * 4];
        assert!(px(&narrow) > 200);
        assert!(px(&wide) < 60);
        assert_eq!(narrow.canvas.width(), 400);
        assert_eq!(wide.canvas.width(), 800);
    }

    #[test]
    fn responsive_render_reports_script_errors_as_data() {
        let source =
            "<html><body><script>throw new Error('responsive-boom')</script></body></html>";
        let (page, errors) =
            render_page_reporting_in_viewport(source, viewport(320.0, 480.0)).expect("render");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].to_string().contains("responsive-boom"));
        assert_eq!(page.canvas.width(), 320);
    }

    #[test]
    fn privacy_render_hides_matched_elements_and_counts_verdicts() {
        let source = "<html><head><style>html,body{margin:0}</style></head><body>\
            <div class=\"ad\">ad</div><img src=\"https://tracker.test/x.png\">\
            <p>kept</p></body></html>";
        let (page, stats) = render_page_with_privacy_in_viewport(
            source,
            viewport(480.0, 640.0),
            "##.ad\n||tracker.test^\n",
            "https://page.test/",
        )
        .expect("privacy render");
        assert_eq!(stats.hidden_elements, 1);
        assert_eq!(stats.blocked_requests, 1);
        assert_eq!(page.canvas.width(), 480);
    }

    #[test]
    fn privacy_render_with_an_empty_policy_changes_nothing() {
        let source = "<html><body><div class=\"ad\">ad</div><p>kept</p></body></html>";
        let (page, stats) = render_page_with_privacy_in_viewport(
            source,
            viewport(480.0, 640.0),
            "",
            "https://page.test/",
        )
        .expect("privacy render");
        assert_eq!(stats, PrivacyStats::default());
        assert_eq!(page.canvas.width(), 480);
    }
}
