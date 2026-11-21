//! # gudea-ui — the GUDEA native browser window
//!
//! This crate is the first native front end for the independent engine. It
//! opens a real OS window with `winit` and displays the engine's rasterized
//! RGBA output with `wgpu`. The web content is produced entirely by
//! `gudea-browser`'s pipeline (HTML → style → layout → display list →
//! software raster); no WebView, CEF, Chromium, Gecko or Servo component is
//! used anywhere.
//!
//! ## What is implemented
//!
//! * A window showing the built-in welcome page, a local HTML file, or a
//!   fetched `http://`/`https://` page rendered by GUDEA's own engine.
//! * Inline page scripts run on initial load, navigation and reload **before**
//!   the page is painted ([`render_page`]); their errors go to stderr (there
//!   is no console widget in this UI).
//! * An on-screen browser chrome drawn by GUDEA's own pipeline: a tab strip
//!   and an address bar built as HTML/CSS, rasterized by the engine, then
//!   composited above the page texture and uploaded to the GPU.
//! * Navigation by typing a URL/path: printable characters append to an
//!   input buffer, Backspace edits, Enter navigates, Escape exits,
//!   `F5`/`Ctrl+R` reloads, and `Ctrl+Tab` / `Ctrl+1` / `Ctrl+2` switch tabs.
//!   The typed buffer is shown live in the on-screen address bar.
//! * `F3` toggles a deterministic reader mode for the active tab
//!   ([`reader`]): the current source is re-rendered through the extractor
//!   before painting, and `F3` again restores the original source. Reader
//!   state is per tab and is visible in the on-screen chrome.
//! * GPU upload of the combined (chrome + page) RGBA buffer as one texture,
//!   nearest-filtered onto a fullscreen triangle, plus resize handling.
//! * A pure, unit-tested CLI/options layer, tab model, chrome HTML generator,
//!   ASCII preview helper, address-entry buffer, and RGBA padding helper.
//!
//! TLS and HTTP fetching come from `gudea-network` (audited `rustls` plus
//! `webpki-roots`); this crate never implements encryption itself.
//!
//! ## Honest gaps (Planned, not implemented)
//!
//! * Mouse click targeting in the chrome, bookmarks UI, settings, devtools,
//!   tab thumbnails, per-tab history.
//! * Real font shaping and GPU-accelerated engine rasterization.
//! * Sandboxing and site isolation — no isolation claims are made here.
//! * Navigation performs a blocking fetch on the UI thread; no HSTS, cache
//!   integration or cookie-jar wiring is present.

#![forbid(unsafe_code)]

pub mod chrome;
pub mod navigation;
pub mod options;
pub mod pixels;
pub mod reader;
pub mod scripts;
pub mod window;

pub use chrome::{
    ascii_preview, chrome_html, composite_chrome_above_page, escape_html, omnibox_text,
    render_chrome, BrowserTabs, RenderedChrome, Tab,
};
pub use navigation::{load_location, AddressInput, InputAction, InputKey};
pub use options::{parse_args, usage, PageSource, UiOptions};
pub use reader::{to_reader_html, Block, BlockKind, ReaderArticle};
pub use scripts::{render_page, render_page_reporting};
pub use window::{load_source, load_source_for, run};
