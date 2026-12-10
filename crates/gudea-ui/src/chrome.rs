//! Browser chrome: tab-strip model, engine-rendered address bar and ASCII
//! preview helpers.
//!
//! The address bar is **not** an OS widget. It is an HTML/CSS document built
//! here, rasterized by GUDEA's own engine (`gudea_browser::render_html_source`)
//! and composited above the page texture by `window.rs`. Keeping the model,
//! HTML generation and pixel helpers in this module (free of winit/wgpu types)
//! makes them fully deterministic and unit-testable without a display.
//!
//! The tab strip is a data model plus visible labels; there is no tab DOM and
//! no mouse hit-testing in this milestone.

use crate::options::PageSource;

/// Height reserved for the chrome texture when no natural height is available.
/// The engine's content-driven height is normally used instead; this is only a
/// defensive floor for the compositor.
pub const MIN_CHROME_HEIGHT: u32 = 1;

/// One browser tab. Each tab keeps its own current URL (the omnibox label)
/// and the [`PageSource`] used to reload it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// URL/label shown in this tab's strip and, when active, in the omnibox.
    pub url: String,
    /// Source reloaded when this tab is made active or F5 is pressed on it.
    pub source: PageSource,
    /// Whether this tab currently renders its source through reader mode.
    pub reader: bool,
}

impl Tab {
    pub fn new(url: impl Into<String>, source: PageSource) -> Self {
        Tab {
            url: url.into(),
            source,
            reader: false,
        }
    }
}

/// A minimal two-or-more tab model with an active index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserTabs {
    tabs: Vec<Tab>,
    active: usize,
}

impl BrowserTabs {
    /// Creates a two-tab strip: the first tab shows `first`, the second shows
    /// the built-in welcome document. The first tab is active.
    pub fn new(first_url: impl Into<String>, first_source: PageSource) -> Self {
        let tabs = vec![
            Tab::new(first_url, first_source),
            Tab::new("about:welcome", PageSource::Welcome),
        ];
        BrowserTabs { tabs, active: 0 }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// Borrows the tab at `index` (panics when out of range).
    pub fn tab(&self, index: usize) -> &Tab {
        &self.tabs[index]
    }

    pub fn active_url(&self) -> &str {
        &self.tabs[self.active].url
    }

    pub fn active_source(&self) -> &PageSource {
        &self.tabs[self.active].source
    }

    /// Labels in tab order (index 0 first).
    pub fn labels(&self) -> Vec<String> {
        self.tabs.iter().map(|tab| tab.url.clone()).collect()
    }

    /// Switches to `index` when it is in range.
    pub fn set_active(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            true
        } else {
            false
        }
    }

    /// Ctrl+Tab: advance to the next tab, wrapping at the end.
    pub fn activate_next(&mut self) {
        if !self.tabs.is_empty() {
            self.active = (self.active + 1) % self.tabs.len();
        }
    }

    /// Ctrl+1/Ctrl+2: select the 1-based tab number when it exists.
    pub fn activate_number(&mut self, one_based: usize) -> bool {
        if one_based == 0 {
            return false;
        }
        self.set_active(one_based - 1)
    }

    /// Updates the active tab's URL (called after a successful navigation).
    pub fn set_active_url(&mut self, url: impl Into<String>) {
        self.tabs[self.active].url = url.into();
    }

    /// Updates the active tab's source (called after a successful navigation).
    pub fn set_active_source(&mut self, source: PageSource) {
        self.tabs[self.active].source = source;
    }

    /// Reader state of the tab at `index`.
    pub fn reader_active_at(&self, index: usize) -> bool {
        self.tabs[index].reader
    }

    /// Reader state of the active tab.
    pub fn reader_active(&self) -> bool {
        self.tabs[self.active].reader
    }

    /// Sets reader state for the tab at `index`.
    pub fn set_reader_active_at(&mut self, index: usize, active: bool) {
        self.tabs[index].reader = active;
    }

    /// Flips reader state for the active tab and returns the new state.
    pub fn toggle_reader_active(&mut self) -> bool {
        let tab = &mut self.tabs[self.active];
        tab.reader = !tab.reader;
        tab.reader
    }

    /// Adds a tab at the end and makes it active (used by "New tab").
    pub fn add_tab(&mut self, url: impl Into<String>, source: PageSource) -> usize {
        self.tabs.push(Tab::new(url, source));
        self.active = self.tabs.len() - 1;
        self.active
    }

    /// Closes the active tab and returns its old index. The last tab is kept
    /// so the window always has a page; callers must remove their per-tab
    /// caches at the returned index as well.
    pub fn close_active(&mut self) -> Option<usize> {
        if self.tabs.len() <= 1 {
            return None;
        }
        let removed = self.active;
        self.tabs.remove(removed);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        Some(removed)
    }
}

/// Escapes text so a URL can be inserted into the chrome document safely.
/// `&` is replaced first so entity sequences are not double-expanded.
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// The text shown in the on-screen omnibox. The live typed buffer wins while
/// editing; otherwise the active tab's URL is displayed.
pub fn omnibox_text(typed: &str, tabs: &BrowserTabs) -> String {
    if typed.is_empty() {
        tabs.active_url().to_string()
    } else {
        // A trailing underscore acts as a caret so typing is visibly live.
        format!("{typed}_")
    }
}

/// Builds the chrome document. `omnibox` is the already-selected
/// [`omnibox_text`] value; `tabs` supplies the visible tab labels and which
/// one is active.
///
/// The document is intentionally plain HTML/CSS so GUDEA's own pipeline
/// (parse → style → layout → display list → raster) produces the pixels.
pub fn chrome_html(omnibox: &str, tabs: &BrowserTabs) -> String {
    let mut tab_markup = String::new();
    for (index, label) in tabs.labels().iter().enumerate() {
        let active_class = if index == tabs.active_index() {
            " active-tab"
        } else {
            ""
        };
        let reader_badge = if tabs.reader_active_at(index) {
            " <span class=\"reader-badge\">READER</span>"
        } else {
            ""
        };
        tab_markup.push_str(&format!(
            "<span class=\"tab{active_class}\">{number}: {label}{reader_badge}</span>",
            number = index + 1,
            label = escape_html(label),
        ));
    }
    let mode = if tabs.reader_active() {
        "mode: reader"
    } else {
        "mode: web"
    };

    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
         html, body {{ margin: 0; padding: 0; background-color: #20242b; \
         color: #e6e9ef; font-size: 14px; }}\
         #chrome {{ background-color: #20242b; color: #e6e9ef; \
         padding: 4px 8px 6px 8px; border-bottom: 2px solid #11141a; }}\
         .tabs {{ height: 20px; }}\
         .tab {{ background-color: #343a46; color: #cfd6e4; \
         padding: 2px 8px; border: 1px solid #11141a; }}\
         .active-tab {{ background-color: #4a6fb0; color: #ffffff; }}\
         .omnibox {{ height: 22px; background-color: #101318; color: #7fe0a8; \
         border: 2px solid #5b6473; padding: 2px 6px; }}\
          .mode {{ background-color: #101318; color: #e6e9ef; \
          font-size: 12px; padding: 1px 6px; }}\
          .reader-badge {{ color: #ffd479; }}\
         </style></head><body><div id=\"chrome\">\
         <div class=\"tabs\">{tabs}</div>\
         <div class=\"omnibox\">{omnibox}</div>\
          <div class=\"mode\">{mode}</div>\
         </div></body></html>",
        tabs = tab_markup,
        omnibox = escape_html(omnibox),
        mode = mode,
    )
}

/// Rasterizes the chrome document with GUDEA's own engine. Returns tightly
/// packed RGBA pixels and the (content-driven) dimensions.
pub fn render_chrome(
    omnibox: &str,
    tabs: &BrowserTabs,
    width: u32,
) -> Result<RenderedChrome, String> {
    let html = chrome_html(omnibox, tabs);
    let page = gudea_browser::render_html_source(&html, width)
        .map_err(|error| format!("gudea-window: chrome render failed: {}", error.message()))?;
    let width = page.canvas.width();
    let height = page.canvas.height().max(MIN_CHROME_HEIGHT as usize);
    Ok(RenderedChrome {
        pixels: page.canvas.pixels().to_vec(),
        width: width as u32,
        height: height as u32,
    })
}

/// A rasterized chrome strip: tightly packed RGBA rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedChrome {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Composites the chrome strip above the page pixels into one RGBA buffer.
///
/// Both inputs use the same width; the output is
/// `width × (chrome.height + page_height)`. The first `chrome.height` rows
/// come from the chrome, the rest from the page. This is the single-texture
/// path used by `window.rs`.
///
/// # Panics
///
/// Panics when widths disagree or a buffer is the wrong length.
pub fn composite_chrome_above_page(
    chrome: &RenderedChrome,
    page_pixels: &[u8],
    page_width: u32,
    page_height: u32,
) -> Vec<u8> {
    assert_eq!(
        chrome.width, page_width,
        "chrome and page widths must match for compositing"
    );
    let width = chrome.width as usize;
    let expected_chrome = width
        .checked_mul(chrome.height as usize)
        .and_then(|n| n.checked_mul(4))
        .expect("chrome size overflow");
    let expected_page = width
        .checked_mul(page_height as usize)
        .and_then(|n| n.checked_mul(4))
        .expect("page size overflow");
    assert!(
        chrome.pixels.len() >= expected_chrome,
        "chrome pixel buffer too small"
    );
    assert!(
        page_pixels.len() >= expected_page,
        "page pixel buffer too small"
    );

    let out_height = chrome.height as usize + page_height as usize;
    let mut out = Vec::with_capacity(width * out_height * 4);
    out.extend_from_slice(&chrome.pixels[..expected_chrome]);
    out.extend_from_slice(&page_pixels[..expected_page]);
    out
}

/// Luminance ramp used by [`ascii_preview`], darkest first. Map a cell's
/// average luminance to a character; white becomes a space, near-black
/// becomes `@`.
const ASCII_RAMP: &[u8] = b"@%#*+=-:. ";

/// Downsamples an RGBA image to a deterministic ASCII art string with `rows`
/// lines of `cols` characters. Each cell averages every source pixel it
/// covers, so text and background remain distinguishable at small sizes.
///
/// # Panics
///
/// Panics when `cols`/`rows` are zero or the buffer is too short.
pub fn ascii_preview(
    pixels: &[u8],
    width: usize,
    height: usize,
    cols: usize,
    rows: usize,
) -> String {
    assert!(cols > 0 && rows > 0, "ASCII grid must be non-empty");
    assert!(
        pixels.len() >= width * height * 4,
        "pixel buffer too small for {width}x{height}"
    );
    let mut out = String::with_capacity((cols + 1) * rows);
    for row in 0..rows {
        let y0 = row * height / rows;
        let y1 = ((row + 1) * height / rows).max(y0 + 1).min(height);
        for col in 0..cols {
            let x0 = col * width / cols;
            let x1 = ((col + 1) * width / cols).max(x0 + 1).min(width);
            let mut sum = 0u64;
            let mut count = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * width + x) * 4;
                    // Rec. 601 luma, rounded to the nearest byte.
                    let luma = (pixels[i] as u64 * 299
                        + pixels[i + 1] as u64 * 587
                        + pixels[i + 2] as u64 * 114)
                        / 1000;
                    sum += luma;
                    count += 1;
                }
            }
            let avg = (sum / count.max(1)) as usize;
            let index = avg * (ASCII_RAMP.len() - 1) / 255;
            out.push(ASCII_RAMP[index] as char);
        }
        if row + 1 < rows {
            out.push('\n');
        }
    }
    out
}

/// True when `pixel` at (`x`, `y`) is effectively white.
pub fn is_white(pixels: &[u8], width: usize, x: usize, y: usize) -> bool {
    let i = (y * width + x) * 4;
    pixels[i] > 245 && pixels[i + 1] > 245 && pixels[i + 2] > 245
}

/// Rasterizes an engine-generated overlay document (e.g. the command palette)
/// into the same tightly packed RGBA strip used by the browser chrome. The
/// overlay is then composited above the page by [`composite_overlay_at`] and
/// [`compose_frame`] — no new rendering or GPU path is introduced.
pub fn render_overlay(html: &str, width: u32) -> Result<RenderedChrome, String> {
    let page = gudea_browser::render_html_source(html, width)
        .map_err(|error| format!("gudea-window: overlay render failed: {}", error.message()))?;
    let width = page.canvas.width();
    let height = page.canvas.height().max(MIN_CHROME_HEIGHT as usize);
    Ok(RenderedChrome {
        pixels: page.canvas.pixels().to_vec(),
        width: width as u32,
        height: height as u32,
    })
}

/// Overlays an RGBA strip on top of a full frame at row `top`, clipping rows
/// that would fall below `page_height`. This is a pure pixel operation; it is
/// used for the palette overlay above the page texture.
///
/// # Panics
///
/// Panics when widths disagree or either buffer is too short.
pub fn composite_overlay_at(
    frame_pixels: &[u8],
    frame_width: u32,
    frame_height: u32,
    overlay: &RenderedChrome,
    top: u32,
) -> Vec<u8> {
    assert_eq!(
        overlay.width, frame_width,
        "overlay and frame widths must match"
    );
    let width = frame_width as usize;
    let row_bytes = width * 4;
    let expected = row_bytes * frame_height as usize;
    assert!(
        frame_pixels.len() >= expected,
        "frame pixel buffer too small"
    );
    assert!(
        overlay.pixels.len() >= row_bytes * overlay.height as usize,
        "overlay pixel buffer too small"
    );

    let mut out = frame_pixels[..expected].to_vec();
    for row in 0..overlay.height as usize {
        let y = top as usize + row;
        if y >= frame_height as usize {
            break;
        }
        let start = y * row_bytes;
        out[start..start + row_bytes]
            .copy_from_slice(&overlay.pixels[row * row_bytes..(row + 1) * row_bytes]);
    }
    out
}

/// Composites chrome (top strip), an optional palette overlay, and the page
/// into one RGBA frame. With no overlay this is byte-for-byte the same as
/// [`composite_chrome_above_page`], so the existing compositing path is reused
/// unchanged.
pub fn compose_frame(
    chrome: &RenderedChrome,
    overlay: Option<&RenderedChrome>,
    overlay_top: u32,
    page_pixels: &[u8],
    page_width: u32,
    page_height: u32,
) -> Vec<u8> {
    let base = composite_chrome_above_page(chrome, page_pixels, page_width, page_height);
    match overlay {
        None => base,
        Some(overlay) => {
            let frame_width = chrome.width;
            let frame_height = chrome.height + page_height;
            composite_overlay_at(
                &base,
                frame_width,
                frame_height,
                overlay,
                chrome.height + overlay_top,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tabs() -> BrowserTabs {
        BrowserTabs::new(
            "https://example.test/",
            PageSource::Url("https://example.test/".to_string()),
        )
    }

    // ---- Tab model (6 tests) ------------------------------------------------

    #[test]
    fn new_starts_with_two_tabs_and_first_active() {
        let tabs = tabs();
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs.active_index(), 0);
        assert_eq!(tabs.active_url(), "https://example.test/");
        assert_eq!(
            tabs.labels(),
            vec!["https://example.test/", "about:welcome"]
        );
    }

    #[test]
    fn set_active_rejects_out_of_range() {
        let mut tabs = tabs();
        assert!(tabs.set_active(1));
        assert_eq!(tabs.active_index(), 1);
        assert!(!tabs.set_active(2));
        assert_eq!(tabs.active_index(), 1);
    }

    #[test]
    fn activate_next_wraps_around() {
        let mut tabs = tabs();
        tabs.activate_next();
        assert_eq!(tabs.active_index(), 1);
        tabs.activate_next();
        assert_eq!(tabs.active_index(), 0);
    }

    #[test]
    fn activate_number_is_one_based_and_validates() {
        let mut tabs = tabs();
        assert!(tabs.activate_number(2));
        assert_eq!(tabs.active_index(), 1);
        assert!(tabs.activate_number(1));
        assert_eq!(tabs.active_index(), 0);
        assert!(!tabs.activate_number(0));
        assert!(!tabs.activate_number(3));
        assert_eq!(tabs.active_index(), 0);
    }

    #[test]
    fn active_url_and_source_track_the_selected_tab() {
        let mut tabs = tabs();
        tabs.set_active(1);
        assert_eq!(tabs.active_url(), "about:welcome");
        assert_eq!(tabs.active_source(), &PageSource::Welcome);
    }

    #[test]
    fn navigation_updates_only_the_active_tab() {
        let mut tabs = tabs();
        tabs.set_active_url("file:///tmp/new.html");
        tabs.set_active_source(PageSource::File(PathBuf::from("/tmp/new.html")));
        assert_eq!(tabs.labels()[0], "file:///tmp/new.html");
        assert_eq!(tabs.labels()[1], "about:welcome");
        assert_eq!(
            tabs.active_source(),
            &PageSource::File(PathBuf::from("/tmp/new.html"))
        );
    }

    #[test]
    fn reader_state_is_independent_per_tab() {
        let mut tabs = tabs();
        assert!(!tabs.reader_active());
        assert!(tabs.toggle_reader_active());
        assert!(tabs.reader_active_at(0));
        assert!(!tabs.reader_active_at(1));
        tabs.set_active(1);
        assert!(!tabs.reader_active());
        assert!(tabs.toggle_reader_active());
        assert!(tabs.reader_active_at(1));
        assert!(tabs.reader_active_at(0));
        tabs.set_active(0);
        assert!(tabs.reader_active());
        tabs.set_reader_active_at(0, false);
        assert!(!tabs.reader_active_at(0));
        assert!(tabs.reader_active_at(1));
    }

    #[test]
    fn add_tab_appends_and_activates() {
        let mut tabs = tabs();
        let index = tabs.add_tab("about:settings", PageSource::Settings);
        assert_eq!(index, 2);
        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs.active_index(), 2);
        assert_eq!(tabs.active_url(), "about:settings");
        assert_eq!(tabs.labels()[1], "about:welcome");
    }

    #[test]
    fn close_active_removes_a_tab_and_keeps_one() {
        let mut tabs = tabs();
        assert_eq!(tabs.close_active(), Some(0));
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs.active_index(), 0);
        assert_eq!(tabs.active_url(), "about:welcome");
        assert_eq!(tabs.close_active(), None, "the last tab is never closed");
        assert_eq!(tabs.len(), 1);
    }

    // ---- HTML / escape / omnibox (7 tests) ---------------------------------

    #[test]
    fn chrome_html_is_a_complete_document() {
        let html = chrome_html("https://example.test/", &tabs());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("id=\"chrome\""));
        assert!(html.contains("class=\"omnibox\""));
        assert!(html.contains("class=\"tabs\""));
    }

    #[test]
    fn chrome_html_shows_the_omnibox_text() {
        let html = chrome_html("https://example.test/a?b=1", &tabs());
        assert!(html.contains("https://example.test/a?b=1"));
    }

    #[test]
    fn escape_html_escapes_all_dangerous_characters() {
        assert_eq!(
            escape_html("<a href=\"x\">&'"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;"
        );
    }

    #[test]
    fn chrome_html_escapes_url_text() {
        let html = chrome_html("<script>x</script>", &tabs());
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn omnibox_prefers_typed_buffer_then_active_url() {
        let tabs = tabs();
        assert_eq!(omnibox_text("", &tabs), "https://example.test/");
        assert_eq!(omnibox_text("abc", &tabs), "abc_");
    }

    #[test]
    fn chrome_html_marks_the_active_tab() {
        let mut tabs = tabs();
        let first = chrome_html("x", &tabs);
        assert!(first.contains("class=\"tab active-tab\">1: "));
        assert!(!first.contains("class=\"tab active-tab\">2: "));
        tabs.set_active(1);
        let second = chrome_html("x", &tabs);
        assert!(second.contains("class=\"tab active-tab\">2: "));
        assert!(!second.contains("class=\"tab active-tab\">1: "));
        assert_ne!(first, second);
    }

    #[test]
    fn chrome_html_is_deterministic() {
        let a = chrome_html("https://a.test", &tabs());
        let b = chrome_html("https://a.test", &tabs());
        assert_eq!(a, b);
    }

    #[test]
    fn chrome_html_shows_reader_state_in_tabs_and_mode_line() {
        let mut tabs = tabs();
        let web = chrome_html("x", &tabs);
        assert!(web.contains("mode: web"));
        assert!(!web.contains("mode: reader"));
        assert!(!web.contains("<span class=\"reader-badge\">"));

        tabs.toggle_reader_active();
        let reader = chrome_html("x", &tabs);
        assert!(reader.contains("mode: reader"));
        assert!(
            reader.contains("1: https://example.test/ <span class=\"reader-badge\">READER</span>")
        );
        assert!(!reader.contains("2: about:welcome <span class=\"reader-badge\">"));
        assert_ne!(web, reader);
    }

    // ---- Raster / ASCII / compositing (10 tests) ---------------------------

    #[test]
    fn chrome_renders_at_the_requested_width_with_content() {
        let rendered =
            render_chrome("https://example.test/", &tabs(), 640).expect("chrome renders");
        assert_eq!(rendered.width, 640);
        assert!(rendered.height >= MIN_CHROME_HEIGHT);
        assert_eq!(rendered.pixels.len(), 640 * rendered.height as usize * 4);
    }

    #[test]
    fn chrome_background_is_visibly_distinct_from_white_page() {
        let rendered =
            render_chrome("https://example.test/", &tabs(), 640).expect("chrome renders");
        let top_left = (rendered.pixels[0], rendered.pixels[1], rendered.pixels[2]);
        assert!(
            top_left.0 < 80 && top_left.1 < 80 && top_left.2 < 80,
            "chrome top-left should be dark, got {top_left:?}"
        );
        assert!(!is_white(&rendered.pixels, rendered.width as usize, 0, 0));
    }

    #[test]
    fn ascii_preview_has_requested_dimensions() {
        let art = ascii_preview(&[255u8; 4], 1, 1, 3, 2);
        let lines: Vec<&str> = art.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.chars().count() == 3));
    }

    #[test]
    fn ascii_preview_maps_white_to_spaces_and_black_to_at() {
        let white = ascii_preview(&[255u8; 4], 1, 1, 1, 1);
        let black = ascii_preview(&[0u8; 4], 1, 1, 1, 1);
        assert_eq!(white, " ");
        assert_eq!(black, "@");
    }

    #[test]
    fn ascii_preview_is_deterministic() {
        let rendered = render_chrome("abc", &tabs(), 320).expect("chrome renders");
        let a = ascii_preview(&rendered.pixels, 320, rendered.height as usize, 32, 8);
        let b = ascii_preview(&rendered.pixels, 320, rendered.height as usize, 32, 8);
        assert_eq!(a, b);
    }

    #[test]
    fn ascii_preview_shows_chrome_as_dark_bands() {
        let rendered =
            render_chrome("https://example.test/", &tabs(), 320).expect("chrome renders");
        let art = ascii_preview(&rendered.pixels, 320, rendered.height as usize, 40, 10);
        assert!(
            art.contains('@') || art.contains('%') || art.contains('#'),
            "chrome should render dark blocks: {art}"
        );
    }

    #[test]
    fn different_omnibox_text_changes_the_ascii_preview() {
        let a = render_chrome("aaaa", &tabs(), 320).expect("chrome renders");
        let b = render_chrome("wwww", &tabs(), 320).expect("chrome renders");
        let art_a = ascii_preview(&a.pixels, 320, a.height as usize, 60, 12);
        let art_b = ascii_preview(&b.pixels, 320, b.height as usize, 60, 12);
        assert_ne!(art_a, art_b, "different URL text must change the pixels");
    }

    #[test]
    fn composite_places_chrome_above_page() {
        let chrome = RenderedChrome {
            pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
            width: 1,
            height: 2,
        };
        let page = vec![9, 10, 11, 12];
        let out = composite_chrome_above_page(&chrome, &page, 1, 1);
        assert_eq!(out, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn composite_dimensions_match_chrome_plus_page() {
        let chrome = RenderedChrome {
            pixels: vec![30; 4 * 3 * 2],
            width: 3,
            height: 2,
        };
        let page = vec![200; 4 * 3 * 4];
        let out = composite_chrome_above_page(&chrome, &page, 3, 4);
        assert_eq!(out.len(), 4 * 3 * (2 + 4));
    }

    #[test]
    fn is_white_detects_white_and_dark_pixels() {
        let white = [255, 255, 255, 255];
        let dark = [16, 16, 16, 255];
        assert!(is_white(&white, 1, 0, 0));
        assert!(!is_white(&dark, 1, 0, 0));
    }

    // ---- Overlay generation / compositing (6 tests) ------------------------

    #[test]
    fn render_overlay_has_requested_width_and_content() {
        let overlay = render_overlay("<p>commands</p>", 480).expect("overlay renders");
        assert_eq!(overlay.width, 480);
        assert!(overlay.height >= MIN_CHROME_HEIGHT);
        assert_eq!(overlay.pixels.len(), 480 * overlay.height as usize * 4);
    }

    #[test]
    fn render_overlay_uses_the_engine_dark_background() {
        let overlay = render_overlay(
            "<html><head><style>html,body{margin:0;background-color:#101318}</style>\
             <body><p>x</p></body></html>",
            320,
        )
        .expect("overlay renders");
        let top_left = (overlay.pixels[0], overlay.pixels[1], overlay.pixels[2]);
        assert!(
            top_left.0 < 80 && top_left.1 < 80 && top_left.2 < 80,
            "overlay background should be dark, got {top_left:?}"
        );
    }

    #[test]
    fn overlay_composite_overwrites_only_its_rows() {
        let frame = vec![10u8; 4 * 2 * 3]; // 2px wide, 3px tall
        let overlay = RenderedChrome {
            pixels: vec![200u8; 4 * 2 * 1],
            width: 2,
            height: 1,
        };
        let out = composite_overlay_at(&frame, 2, 3, &overlay, 1);
        assert_eq!(out.len(), frame.len());
        assert_eq!(&out[..8], &frame[..8], "row 0 is untouched");
        assert!(out[8..16].iter().all(|p| *p == 200), "row 1 is the overlay");
        assert_eq!(&out[16..], &frame[16..], "row 2 is untouched");
    }

    #[test]
    fn overlay_composite_clips_at_the_frame_bottom() {
        let frame = vec![10u8; 4 * 1 * 2];
        let overlay = RenderedChrome {
            pixels: vec![200u8; 4 * 1 * 3],
            width: 1,
            height: 3,
        };
        let out = composite_overlay_at(&frame, 1, 2, &overlay, 1);
        assert_eq!(out.len(), frame.len());
        assert_eq!(out[0], 10);
        assert_eq!(out[4], 200);
    }

    #[test]
    fn compose_frame_without_overlay_matches_legacy_compositing() {
        let chrome = render_chrome("x", &tabs(), 320).expect("chrome");
        let page = vec![255u8; 4 * 320 * 5];
        let legacy = composite_chrome_above_page(&chrome, &page, 320, 5);
        let frame = compose_frame(&chrome, None, 4, &page, 320, 5);
        assert_eq!(frame, legacy);
    }

    #[test]
    fn devtools_html_is_renderable_by_the_engine() {
        let data = gudea_devtools::data_from_source(
            "<html><body><p>overlay content</p></body></html>",
            gudea_browser::Viewport {
                width: 480.0,
                height: 360.0,
                device_pixel_ratio: 1.0,
                ..gudea_browser::Viewport::default()
            },
            Some(gudea_devtools::BUNDLED_BENCHMARK_JSON),
            &gudea_devtools::SnapshotOptions::default(),
        )
        .expect("devtools data builds");
        let html = gudea_devtools::overlay_html(&data, &gudea_devtools::DevToolsState::new());
        let page = gudea_browser::render_html_source(&html, 480).expect("devtools HTML renders");
        assert!(page.elements > 0);
        assert_eq!(page.canvas.width(), 480);
    }

    #[test]
    fn devtools_overlay_composites_above_the_page() {
        let data = gudea_devtools::data_from_source(
            "<html><body><p>overlay content</p></body></html>",
            gudea_browser::Viewport {
                width: 480.0,
                height: 360.0,
                device_pixel_ratio: 1.0,
                ..gudea_browser::Viewport::default()
            },
            None,
            &gudea_devtools::SnapshotOptions::default(),
        )
        .expect("devtools data builds");
        let html = gudea_devtools::overlay_html(&data, &gudea_devtools::DevToolsState::new());
        let overlay = render_overlay(&html, 480).expect("overlay renders");
        let chrome = render_chrome("https://example.test/", &tabs(), 480).expect("chrome renders");
        let page = vec![255u8; 4 * 480 * 12];
        let with_overlay = compose_frame(&chrome, Some(&overlay), 8, &page, 480, 12);
        let without_overlay = compose_frame(&chrome, None, 8, &page, 480, 12);
        assert_eq!(with_overlay.len(), without_overlay.len());
        assert_ne!(
            with_overlay, without_overlay,
            "the overlay must change pixels"
        );
        // The rows above the overlay are byte-for-byte the base frame.
        let band_start = (chrome.height as usize + 8) * 4 * 480;
        assert_eq!(&with_overlay[..band_start], &without_overlay[..band_start]);
    }

    #[test]
    fn compose_frame_with_overlay_changes_only_the_overlay_band() {
        let chrome = RenderedChrome {
            pixels: vec![30u8; 4 * 2 * 1],
            width: 2,
            height: 1,
        };
        let page = vec![255u8; 4 * 2 * 4];
        let overlay = RenderedChrome {
            pixels: vec![90u8; 4 * 2 * 1],
            width: 2,
            height: 1,
        };
        let frame = compose_frame(&chrome, Some(&overlay), 2, &page, 2, 4);
        assert_eq!(frame.len(), 4 * 2 * 5);
        // chrome row, two page rows, overlay row, last page row.
        assert!(frame[..8].iter().all(|p| *p == 30));
        assert!(frame[8..24].iter().all(|p| *p == 255));
        assert!(frame[24..32].iter().all(|p| *p == 90));
        assert!(frame[32..].iter().all(|p| *p == 255));
    }
}
