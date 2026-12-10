//! Integration tests for the viewport-aware render APIs: media queries are
//! re-evaluated from the caller-supplied [`Viewport`] on every render, which
//! is what the native window calls again on resize.

use gudea_browser::{
    render_html_source_in_viewport, render_html_source_with_scripts_in_viewport, Viewport,
};

const MEDIA_HTML: &str = "<!DOCTYPE html><html><head><style>\
    html, body { margin: 0; }\
    #box { width: 40px; height: 40px; background-color: white; }\
    @media (min-width: 700px) { #box { background-color: black; } }\
    </style></head><body><div id=\"box\"></div></body></html>";

fn viewport(width: f32, height: f32, dpr: f32) -> Viewport {
    Viewport {
        width,
        height,
        device_pixel_ratio: dpr,
        ..Viewport::default()
    }
}

fn pixel(page: &gudea_browser::RenderedPage, x: usize, y: usize) -> [u8; 4] {
    let width = page.canvas.width();
    let i = (y * width + x) * 4;
    let p = page.canvas.pixels();
    [p[i], p[i + 1], p[i + 2], p[i + 3]]
}

#[test]
fn min_width_media_query_reevaluates_for_each_viewport() {
    let narrow = render_html_source_in_viewport(MEDIA_HTML, viewport(400.0, 600.0, 1.0))
        .expect("narrow render");
    let wide = render_html_source_in_viewport(MEDIA_HTML, viewport(900.0, 600.0, 1.0))
        .expect("wide render");

    let narrow_px = pixel(&narrow, 5, 5);
    let wide_px = pixel(&wide, 5, 5);
    assert!(
        narrow_px[0] > 200 && narrow_px[1] > 200 && narrow_px[2] > 200,
        "below the breakpoint the box stays white: {narrow_px:?}"
    );
    assert!(
        wide_px[0] < 60 && wide_px[1] < 60 && wide_px[2] < 60,
        "above the breakpoint the box turns black: {wide_px:?}"
    );
    assert_ne!(narrow_px, wide_px);
}

#[test]
fn boundary_widths_are_inclusive() {
    let at = render_html_source_in_viewport(MEDIA_HTML, viewport(700.0, 600.0, 1.0))
        .expect("render at breakpoint");
    let below = render_html_source_in_viewport(MEDIA_HTML, viewport(699.0, 600.0, 1.0))
        .expect("render below breakpoint");
    assert!(pixel(&at, 5, 5)[0] < 60, "700px matches min-width: 700px");
    assert!(pixel(&below, 5, 5)[0] > 200, "699px does not match");
}

#[test]
fn raster_width_follows_the_viewport() {
    let page = render_html_source_in_viewport(MEDIA_HTML, viewport(512.0, 600.0, 1.0))
        .expect("render at 512px");
    assert_eq!(page.canvas.width(), 512);
    assert!(page.canvas.height() > 0);
}

#[test]
fn resolution_media_query_uses_viewport_dpr() {
    let html = "<!DOCTYPE html><html><head><style>\
        html, body { margin: 0; }\
        #box { width: 20px; height: 20px; background-color: white; }\
        @media (min-resolution: 2dppx) { #box { background-color: black; } }\
        </style></head><body><div id=\"box\"></div></body></html>";
    let low = render_html_source_in_viewport(html, viewport(320.0, 480.0, 1.0)).expect("dpr 1");
    let high = render_html_source_in_viewport(html, viewport(320.0, 480.0, 2.0)).expect("dpr 2");
    assert!(pixel(&low, 5, 5)[0] > 200);
    assert!(pixel(&high, 5, 5)[0] < 60);
}

#[test]
fn viewport_path_still_runs_page_scripts_and_reports_errors_as_data() {
    let html = "<html><head><style>html, body { margin: 0; }</style></head><body>\
        <p id=\"t\">before</p>\
        <script>document.getElementById('t').textContent = 'after';</script>\
        <script>throw new Error('viewport-boom')</script></body></html>";
    let (page, errors) =
        render_html_source_with_scripts_in_viewport(html, viewport(480.0, 640.0, 1.0))
            .expect("viewport render with scripts");
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("viewport-boom"));
    assert_eq!(page.canvas.width(), 480);
    assert!(page.canvas.height() > 0);
}

#[test]
fn reevaluating_does_not_mutate_the_source() {
    render_html_source_in_viewport(MEDIA_HTML, viewport(400.0, 600.0, 1.0)).expect("narrow");
    render_html_source_in_viewport(MEDIA_HTML, viewport(900.0, 600.0, 1.0)).expect("wide");
    let again = render_html_source_in_viewport(MEDIA_HTML, viewport(400.0, 600.0, 1.0))
        .expect("narrow again");
    let once = render_html_source_in_viewport(MEDIA_HTML, viewport(400.0, 600.0, 1.0))
        .expect("fresh narrow");
    assert_eq!(again.canvas.pixels(), once.canvas.pixels());
}
