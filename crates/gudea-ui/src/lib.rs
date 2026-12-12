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
//! * `Ctrl+K` opens a command palette ([`palette`]): an engine-generated HTML
//!   list of commands, filtered by typed text, with Up/Down selection and
//!   Enter to execute. It is rasterized and composited above the page using
//!   the same compositing path as the chrome.
//! * `F12` toggles an engine-rendered DevTools overlay ([`devtools_ui`]) built
//!   from cached `gudea_devtools` data: DOM tree, computed styles of the
//!   selected node, display-list counts and a synthetic benchmark fixture.
//!   Tab cycles panels, Up/Down selects a node, Escape/F12 closes. Precedence
//!   is DevTools > panels > command palette > address bar; the overlays are
//!   mutually exclusive. Opening DevTools never re-runs page scripts.
//! * Engine-rendered history, bookmarks and downloads panels ([`panels`]) built
//!   from real `gudea-storage` records: `Ctrl+H` / `Ctrl+B` / `Ctrl+J` open them,
//!   `Tab` cycles panels, `Up`/`Down` selects a row, `Enter` navigates to a
//!   selected history/bookmark URL, and `Escape` closes. They are read-only,
//!   per-tab, and rasterized/composited like the palette — no page script runs.
//! * An engine-rendered settings page ([`settings`]) with URL, privacy mode,
//!   reader default, font size and theme controls, saved as first-party JSON
//!   in the profile directory. Its "clear browsing data" action is wired to
//!   `gudea-storage`'s history and bookmark APIs (Ctrl+Delete).
//! * On resize the live viewport is passed to the engine's viewport-aware
//!   style API and every cached tab is re-rendered, so `@media` rules are
//!   re-evaluated for the new size.
//! * GPU upload of the combined (chrome + overlay + page) RGBA buffer as one texture,
//!   nearest-filtered onto a fullscreen triangle, plus resize handling.
//! * An opt-in **process-backed navigation demonstration** ([`process_navigator`]):
//!   `--process-backed` (or Ctrl+P in the window) enables a `ProcessSupervisor`
//!   that reuses or spawns a child when navigation crosses a site boundary,
//!   attests `read-dom`, and dispatches a typed IPC render request. The child's
//!   pixel hash is used **as data only**; the parent still renders locally for
//!   display. This duplicates the engine work deliberately ([`child`]).
//! * A `--child-mode <id>` branch of `gudea-window` ([`child`]) that serves one
//!   IPC render request and writes back a hash of the rendered pixels, without
//!   creating a window.
//! * A pure, unit-tested CLI/options layer, tab model, chrome HTML generator,
//!   ASCII preview helper, address-entry buffer, and RGBA padding helper.
//!
//! TLS and HTTP fetching come from `gudea-network` (audited `rustls` plus
//! `webpki-roots`); this crate never implements encryption itself.
//!
//! ## Honest gaps (Planned, not implemented)
//!
//! * Mouse input in the chrome, palette, DevTools and the panels, hover,
//!   form-widget activation and JS click-event dispatch (keyboard/page-link
//!   clicks only: left-clicking page text follows the enclosing `<a href>`).
//!   Panels cannot edit, delete or redownload entries, do not
//!   open rows in new tabs, and have no filtering/search. Tab thumbnails and
//!   per-tab history are not implemented. Form controls on the settings page
//!   are displayed as data, not clickable DOM widgets. DevTools has no live
//!   protocol, mouse inspection or JS console.
//! * Real font shaping and GPU-accelerated engine rasterization.
//! * **No sandboxing.** The process-backed mode is a demonstration of process
//!   launching, placement decisions and typed IPC. Children inherit the
//!   ordinary OS security context; no Job Object, namespace, seccomp, privilege
//!   drop or resource limit is applied. Site isolation here is a string-key
//!   decision model, not an OS boundary, and attestation is policy data. The
//!   child is **not** a sandboxed renderer.
//! * Navigation performs a blocking fetch on the UI thread; no HSTS, cache
//!   integration or cookie-jar wiring is present.

#![forbid(unsafe_code)]

pub mod child;
pub mod chrome;
pub mod devtools_ui;
pub mod download_io;
pub mod hit;
pub mod navigation;
pub mod options;
pub mod palette;
pub mod panels;
pub mod pixels;
pub mod process_navigator;
pub mod reader;
pub mod scripts;
pub mod settings;
pub mod shell_downloads;
pub mod window;

pub use child::{
    handle_request as handle_child_request, is_hash_payload, pixel_hash, run_child_mode,
    serve_one_request, ChildResult, CHILD_VIEWPORT_WIDTH, HASH_PREFIX,
};
pub use chrome::{
    ascii_preview, chrome_html, compose_frame, composite_chrome_above_page, composite_overlay_at,
    escape_html, omnibox_text, render_chrome, render_overlay, BrowserTabs, RenderedChrome, Tab,
};
pub use devtools_ui::{route_key, KeyRoute, OverlayFocus};
pub use hit::{anchor_at, resolve_href, window_to_page};
pub use navigation::{
    download_url, load_location, strip_download_prefix, AddressInput, InputAction, InputKey,
};
pub use options::{parse_args, parse_child_mode, usage, PageSource, UiOptions};
pub use palette::{palette_html, Command, CommandPalette, PaletteAction, PaletteKey};
pub use panels::{
    bookmark_rows, download_rows, format_progress, format_timestamp_ms, history_rows,
    load_panel_data, panel_html, PanelAction, PanelData, PanelKey, PanelKind, PanelRow, PanelState,
    BOOKMARKS_STORE_FILE, DOWNLOADS_STORE_FILE, HISTORY_STORE_FILE, MAX_PANEL_ROWS,
};
pub use process_navigator::{
    default_attestation, FallbackReason, PlacementDecision, ProcessBackedNavigator,
    ProcessNavigationResult, RenderReceipt, RENDER_OPERATION, RENDER_OPERATION_NAME,
};
pub use reader::{to_reader_html, Block, BlockKind, ReaderArticle};
pub use scripts::{
    render_page, render_page_in_viewport, render_page_reporting,
    render_page_with_privacy_in_viewport, PrivacyStats,
};
pub use settings::{
    clear_browsing_data, load_settings, save_settings, settings_controls, settings_html,
    settings_path, ClearReport, ControlKind, PrivacyMode, SettingControl, Settings, SettingsError,
    Theme,
};
pub use shell_downloads::{
    download_target_filename, file_sink_factory, ProductionShellDownloads, ShellDownloads,
    ShellPumpReport, SystemClock,
};
pub use window::{initial_viewport, load_source, load_source_for, run, viewport_for_resize};
