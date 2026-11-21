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
//!   is no console widget in this title-only UI).
//! * Navigation by typing a URL/path: printable characters append to an
//!   input buffer, Backspace edits, Enter navigates, Escape exits, and
//!   `F5`/`Ctrl+R` reloads the current location. With no address-bar widget,
//!   the window title shows the typed buffer or the current location.
//! * GPU upload of the engine's canvas as an RGBA texture, nearest-filtered
//!   onto a fullscreen triangle, plus resize handling.
//! * A pure, unit-tested CLI/options layer, address-entry buffer, and RGBA
//!   padding helper.
//!
//! TLS and HTTP fetching come from `gudea-network` (audited `rustls` plus
//! `webpki-roots`); this crate never implements encryption itself.
//!
//! ## Honest gaps (Planned, not implemented)
//!
//! * Real address-bar widget, tabs, bookmarks UI, settings, devtools.
//! * Real font shaping, GPU-accelerated engine rasterization, compositing.
//! * Sandboxing and site isolation — no isolation claims are made here.
//! * Navigation performs a blocking fetch on the UI thread; no HSTS, cache
//!   integration or cookie-jar wiring is present.

#![forbid(unsafe_code)]

pub mod navigation;
pub mod options;
pub mod pixels;
pub mod scripts;
pub mod window;

pub use navigation::{load_location, AddressInput, InputAction, InputKey};
pub use options::{parse_args, usage, PageSource, UiOptions};
pub use scripts::{render_page, render_page_reporting};
pub use window::{load_source, load_source_for, run};
