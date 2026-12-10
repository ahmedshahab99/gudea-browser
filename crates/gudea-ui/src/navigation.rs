//! Pure navigation helpers: address-entry buffer, URL detection, and loading
//! page bytes through `gudea-network`'s audited fetch layer.
//!
//! Typed text is shown live in the engine-rendered on-screen address bar
//! (`crate::chrome`); the native window title is kept in sync as a fallback.
//! Keeping the buffer logic here (free of winit types) makes it fully
//! deterministic and unit-testable.

use std::path::PathBuf;

use crate::options::PageSource;

/// A normalized key intent, independent of any windowing toolkit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKey {
    Char(char),
    Backspace,
    Enter,
    Escape,
    Reload,
    /// Ctrl+Tab: advance to the next tab.
    NextTab,
    /// Ctrl+1/Ctrl+2: select a tab by its 1-based number.
    TabNumber(usize),
    /// F3: toggle reader mode for the active tab.
    ToggleReader,
    /// Ctrl+K: open/toggle the command palette.
    OpenPalette,
    /// Arrow Up: move the palette selection up.
    Up,
    /// Arrow Down: move the palette selection down.
    Down,
    /// Ctrl+Delete: run the settings "clear browsing data" action.
    ClearBrowsingData,
    /// Tab without Ctrl: cycle DevTools panels (only routed when DevTools is open).
    Tab,
    /// F12: toggle the DevTools overlay.
    ToggleDevTools,
    /// Ctrl+H: open/toggle the history panel.
    OpenHistory,
    /// Ctrl+B: open/toggle the bookmarks panel.
    OpenBookmarks,
    /// Ctrl+J: open/toggle the downloads panel.
    OpenDownloads,
    /// Ctrl+P: toggle the process-backed navigation demonstration (default off).
    ToggleProcessMode,
    Other,
}

/// What the window should do after a key is applied to the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    None,
    Navigate(String),
    Reload,
    Exit,
    /// Switch to the next tab (Ctrl+Tab).
    NextTab,
    /// Switch to the 1-based tab number (Ctrl+1/Ctrl+2).
    SelectTab(usize),
    /// Toggle reader mode for the active tab (F3).
    ToggleReader,
    /// Open the command palette (Ctrl+K).
    OpenPalette,
    /// Arrow Up (only used while the palette is open).
    Up,
    /// Arrow Down (only used while the palette is open).
    Down,
    /// Clear profile history/bookmarks (Ctrl+Delete).
    ClearBrowsingData,
    /// Tab: cycle DevTools panels (handled by the overlay, not the address bar).
    NextPanel,
    /// F12: toggle the DevTools overlay.
    ToggleDevTools,
    /// Ctrl+H: open/toggle the history panel.
    OpenHistory,
    /// Ctrl+B: open/toggle the bookmarks panel.
    OpenBookmarks,
    /// Ctrl+J: open/toggle the downloads panel.
    OpenDownloads,
    /// Toggle process-backed mode (children are NOT sandboxed).
    ToggleProcessMode,
    /// Enqueue a download for this URL (typed as `download:<url>`).
    Download(String),
}

/// The typed address buffer. Printable characters append, Backspace pops one
/// Unicode scalar, and Enter hands the buffer to the loader and clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddressInput {
    buffer: String,
}

impl AddressInput {
    pub fn new() -> Self {
        AddressInput {
            buffer: String::new(),
        }
    }

    pub fn buffer(&self) -> &str {
        &self.buffer
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Append a printable character. Control characters are ignored, so a
    /// stray newline can never enter a navigation target.
    pub fn push_char(&mut self, c: char) {
        if !c.is_control() {
            self.buffer.push(c);
        }
    }

    /// Remove the last Unicode scalar (no-op on an empty buffer).
    pub fn backspace(&mut self) {
        self.buffer.pop();
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Apply a key and return the resulting action.
    pub fn process(&mut self, key: InputKey) -> InputAction {
        match key {
            InputKey::Char(c) => {
                self.push_char(c);
                InputAction::None
            }
            InputKey::Backspace => {
                self.backspace();
                InputAction::None
            }
            InputKey::Enter => {
                if self.buffer.is_empty() {
                    InputAction::None
                } else {
                    let buffer = std::mem::take(&mut self.buffer);
                    // A valid `download:<url>` enqueues instead of navigating.
                    // An invalid one falls through as Navigate so the window's
                    // `go_to_location` can reject it with a logged error rather
                    // than silently treating it as a local file path.
                    match download_url(&buffer) {
                        Some(url) => InputAction::Download(url.to_string()),
                        None => InputAction::Navigate(buffer),
                    }
                }
            }
            InputKey::Escape => InputAction::Exit,
            InputKey::Reload => InputAction::Reload,
            InputKey::NextTab => InputAction::NextTab,
            InputKey::TabNumber(number) => InputAction::SelectTab(number),
            InputKey::ToggleReader => InputAction::ToggleReader,
            InputKey::OpenPalette => InputAction::OpenPalette,
            InputKey::Up => InputAction::Up,
            InputKey::Down => InputAction::Down,
            InputKey::ClearBrowsingData => InputAction::ClearBrowsingData,
            InputKey::Tab => InputAction::NextPanel,
            InputKey::ToggleDevTools => InputAction::ToggleDevTools,
            InputKey::OpenHistory => InputAction::OpenHistory,
            InputKey::OpenBookmarks => InputAction::OpenBookmarks,
            InputKey::OpenDownloads => InputAction::OpenDownloads,
            InputKey::ToggleProcessMode => InputAction::ToggleProcessMode,
            InputKey::Other => InputAction::None,
        }
    }
}

/// Strip a case-insensitive `download:` prefix, returning the remainder
/// (trimmed of surrounding whitespace). Returns `None` when the location does
/// not start with the prefix. This is the raw split only: use
/// [`download_url`] for the validated form the window accepts.
pub fn strip_download_prefix(location: &str) -> Option<&str> {
    let prefix = location.get(..9)?;
    if prefix.eq_ignore_ascii_case("download:") {
        Some(location[9..].trim())
    } else {
        None
    }
}

/// The validated download URL carried by a `download:<url>` location.
///
/// The remainder is used as-is only when it is an absolute `http://` /
/// `https://` URL (see [`is_url`]) or a `file://` URL (scheme matched
/// case-insensitively). Everything else — an empty remainder, a bare host or
/// relative path (`download:example.com/a.bin`, `download:file.txt`), or a
/// non-HTTP scheme (`ftp://...`) — is rejected as `None`: there is no current
/// page base available here to resolve a relative form against, and guessing
/// one would download the wrong resource.
pub fn download_url(location: &str) -> Option<&str> {
    let rest = strip_download_prefix(location)?;
    if rest.is_empty() {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if is_url(rest) || lower.starts_with("file://") {
        Some(rest)
    } else {
        None
    }
}

/// True for an absolute HTTP(S) URL; anything else is a local file path.
pub fn is_url(location: &str) -> bool {
    let lower = location.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Human-readable label for the currently displayed source (used as the
/// initial omnibox text and as a fallback window-title label).
pub fn source_label(source: &PageSource) -> String {
    match source {
        PageSource::Welcome => "about:welcome (built-in)".to_string(),
        PageSource::Settings => "about:settings (built-in)".to_string(),
        PageSource::File(path) => path.display().to_string(),
        PageSource::Url(url) => url.clone(),
    }
}

/// Title text: show the live typed buffer while editing, otherwise the
/// current location. The on-screen omnibox uses [`crate::chrome::omnibox_text`].
pub fn title_for(location: &str, input: &AddressInput) -> String {
    if input.is_empty() {
        format!("GUDEA Browser — {location}")
    } else {
        format!("GUDEA Browser — {}", input.buffer())
    }
}

/// Load HTML for a user-entered location: fetch URLs through
/// `gudea_network::fetch::fetch_url`, decode bytes as UTF-8 with replacement
/// for invalid sequences, and read local paths from disk.
pub fn load_location(location: &str) -> Result<String, String> {
    if is_url(location) {
        let response = gudea_network::fetch::fetch_url(location)
            .map_err(|error| format!("gudea-window: cannot fetch {location}: {error}"))?;
        Ok(String::from_utf8_lossy(&response.body).into_owned())
    } else {
        std::fs::read_to_string(location)
            .map_err(|error| format!("gudea-window: cannot read {location}: {error}"))
    }
}

/// Convert a typed location into the [`PageSource`] used for reloads.
pub fn source_for_location(location: &str) -> PageSource {
    if location.eq_ignore_ascii_case("about:welcome") {
        PageSource::Welcome
    } else if location.eq_ignore_ascii_case("about:settings") {
        PageSource::Settings
    } else if is_url(location) {
        PageSource::Url(location.to_string())
    } else {
        PageSource::File(PathBuf::from(location))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_http_and_https_urls_case_insensitively() {
        assert!(is_url("http://example.com/a"));
        assert!(is_url("HTTPS://example.com/a"));
        assert!(is_url("HtTp://example.com"));
    }

    #[test]
    fn treats_everything_else_as_a_path() {
        for path in ["index.html", "C:\\tmp\\a.html", "./local", "ftp://x/y"] {
            assert!(!is_url(path), "expected path: {path}");
        }
    }

    #[test]
    fn source_for_location_classifies_urls_and_files() {
        assert_eq!(
            source_for_location("http://example.com/a"),
            PageSource::Url("http://example.com/a".to_string())
        );
        assert_eq!(
            source_for_location("page.html"),
            PageSource::File(PathBuf::from("page.html"))
        );
    }

    #[test]
    fn typing_appends_printable_characters() {
        let mut input = AddressInput::new();
        assert_eq!(input.process(InputKey::Char('h')), InputAction::None);
        input.process(InputKey::Char('i'));
        assert_eq!(input.buffer(), "hi");
    }

    #[test]
    fn push_ignores_control_characters() {
        let mut input = AddressInput::new();
        input.push_char('a');
        input.push_char('\n');
        input.push_char('\r');
        input.push_char('\t');
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn backspace_removes_one_scalar_and_stops_at_empty() {
        let mut input = AddressInput::new();
        input.process(InputKey::Char('a'));
        input.process(InputKey::Char('b'));
        input.process(InputKey::Backspace);
        assert_eq!(input.buffer(), "a");
        input.process(InputKey::Backspace);
        assert!(input.is_empty());
        input.process(InputKey::Backspace);
        assert!(input.is_empty());
    }

    #[test]
    fn backspace_handles_multibyte_unicode() {
        let mut input = AddressInput::new();
        for c in "café".chars() {
            input.push_char(c);
        }
        assert_eq!(input.buffer(), "café");
        input.backspace();
        assert_eq!(input.buffer(), "caf");
    }

    #[test]
    fn enter_navigates_and_clears_the_buffer() {
        let mut input = AddressInput::new();
        for c in "https://a.test".chars() {
            input.push_char(c);
        }
        assert_eq!(
            input.process(InputKey::Enter),
            InputAction::Navigate("https://a.test".to_string())
        );
        assert!(input.is_empty());
    }

    #[test]
    fn enter_on_empty_buffer_is_a_noop() {
        let mut input = AddressInput::new();
        assert_eq!(input.process(InputKey::Enter), InputAction::None);
        input.push_char('x');
        input.clear();
        assert_eq!(input.process(InputKey::Enter), InputAction::None);
    }

    #[test]
    fn escape_exits_and_five_reloads() {
        let mut input = AddressInput::new();
        assert_eq!(input.process(InputKey::Escape), InputAction::Exit);
        assert_eq!(input.process(InputKey::Reload), InputAction::Reload);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let mut input = AddressInput::new();
        input.push_char('a');
        assert_eq!(input.process(InputKey::Other), InputAction::None);
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn next_tab_and_tab_number_keys_map_to_actions() {
        let mut input = AddressInput::new();
        assert_eq!(input.process(InputKey::NextTab), InputAction::NextTab);
        assert_eq!(
            input.process(InputKey::TabNumber(2)),
            InputAction::SelectTab(2)
        );
        assert!(input.is_empty(), "tab keys never touch the URL buffer");
    }

    #[test]
    fn tab_keys_do_not_disturb_typed_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        input.process(InputKey::NextTab);
        input.process(InputKey::TabNumber(1));
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn toggle_reader_key_maps_to_reader_action() {
        let mut input = AddressInput::new();
        assert_eq!(
            input.process(InputKey::ToggleReader),
            InputAction::ToggleReader
        );
    }

    #[test]
    fn reader_key_does_not_touch_the_address_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        input.process(InputKey::ToggleReader);
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn title_shows_typed_buffer_then_current_location() {
        let mut input = AddressInput::new();
        assert_eq!(
            title_for("index.html", &input),
            "GUDEA Browser — index.html"
        );
        input.push_char('h');
        input.push_char('i');
        assert_eq!(title_for("index.html", &input), "GUDEA Browser — hi");
        input.clear();
        assert_eq!(
            title_for("https://a.test", &input),
            "GUDEA Browser — https://a.test"
        );
    }

    #[test]
    fn source_labels_are_explicit() {
        assert_eq!(
            source_label(&PageSource::Welcome),
            "about:welcome (built-in)"
        );
        assert_eq!(
            source_label(&PageSource::Settings),
            "about:settings (built-in)"
        );
        assert_eq!(
            source_label(&PageSource::Url("https://a.test/x".into())),
            "https://a.test/x"
        );
        assert_eq!(
            source_label(&PageSource::File(PathBuf::from("p.html"))),
            "p.html"
        );
    }

    #[test]
    fn special_about_locations_map_to_builtin_sources() {
        assert_eq!(source_for_location("about:welcome"), PageSource::Welcome);
        assert_eq!(source_for_location("ABOUT:SETTINGS"), PageSource::Settings);
        assert_eq!(
            source_for_location("https://a.test"),
            PageSource::Url("https://a.test".to_string())
        );
    }

    #[test]
    fn devtools_keys_map_to_actions_without_touching_the_url_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        assert_eq!(input.process(InputKey::Tab), InputAction::NextPanel);
        assert_eq!(
            input.process(InputKey::ToggleDevTools),
            InputAction::ToggleDevTools
        );
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn palette_keys_map_to_actions_without_touching_the_url_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        assert_eq!(
            input.process(InputKey::OpenPalette),
            InputAction::OpenPalette
        );
        assert_eq!(input.process(InputKey::Up), InputAction::Up);
        assert_eq!(input.process(InputKey::Down), InputAction::Down);
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn process_mode_toggle_maps_to_its_action_without_touching_the_url_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        assert_eq!(
            input.process(InputKey::ToggleProcessMode),
            InputAction::ToggleProcessMode
        );
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn panel_open_keys_map_to_actions_without_touching_the_url_buffer() {
        let mut input = AddressInput::new();
        input.push_char('a');
        assert_eq!(
            input.process(InputKey::OpenHistory),
            InputAction::OpenHistory
        );
        assert_eq!(
            input.process(InputKey::OpenBookmarks),
            InputAction::OpenBookmarks
        );
        assert_eq!(
            input.process(InputKey::OpenDownloads),
            InputAction::OpenDownloads
        );
        assert_eq!(input.buffer(), "a");
    }

    #[test]
    fn download_prefix_is_stripped_case_insensitively() {
        assert_eq!(
            strip_download_prefix("download:https://a.test/f.bin"),
            Some("https://a.test/f.bin")
        );
        assert_eq!(
            strip_download_prefix("DOWNLOAD:https://a.test/f.bin"),
            Some("https://a.test/f.bin")
        );
        assert_eq!(
            strip_download_prefix("Download:  https://a.test/f.bin "),
            Some("https://a.test/f.bin")
        );
        assert_eq!(strip_download_prefix("download:"), Some(""));
        assert_eq!(strip_download_prefix("downloads:https://a.test"), None);
        assert_eq!(strip_download_prefix("xdownload:https://a.test"), None);
        assert_eq!(strip_download_prefix("https://a.test/f.bin"), None);
        assert_eq!(strip_download_prefix("é:https://a.test"), None);
    }

    #[test]
    fn download_url_accepts_only_absolute_http_https_and_file_urls() {
        assert_eq!(
            download_url("download:http://a.test/f.bin"),
            Some("http://a.test/f.bin")
        );
        assert_eq!(
            download_url("download:HTTPS://a.test/f.bin?q=1"),
            Some("HTTPS://a.test/f.bin?q=1")
        );
        assert_eq!(
            download_url("download:file:///C:/tmp/f.bin"),
            Some("file:///C:/tmp/f.bin")
        );
        assert_eq!(
            download_url("DOWNLOAD:FILE://host/f.bin"),
            Some("FILE://host/f.bin")
        );
    }

    #[test]
    fn download_url_rejects_empty_relative_and_other_schemes() {
        for location in [
            "download:",
            "download:   ",
            "download:example.com/f.bin",
            "download:f.bin",
            "download:./f.bin",
            "download:ftp://a.test/f.bin",
            "download:https:a.test",
            "https://a.test/f.bin",
        ] {
            assert_eq!(
                download_url(location),
                None,
                "expected rejection: {location}"
            );
        }
    }

    #[test]
    fn enter_on_a_download_location_yields_a_download_action() {
        let mut input = AddressInput::new();
        for c in "download:https://a.test/f.bin".chars() {
            input.push_char(c);
        }
        assert_eq!(
            input.process(InputKey::Enter),
            InputAction::Download("https://a.test/f.bin".to_string())
        );
        assert!(input.is_empty(), "the buffer is consumed either way");
    }

    #[test]
    fn enter_on_an_invalid_download_location_falls_through_to_navigation() {
        // The window rejects `download:` locations that carry no valid URL
        // with a logged error; it must never be treated as a file path.
        let mut input = AddressInput::new();
        for c in "download:example.com/f.bin".chars() {
            input.push_char(c);
        }
        assert_eq!(
            input.process(InputKey::Enter),
            InputAction::Navigate("download:example.com/f.bin".to_string())
        );
        assert_eq!(
            source_for_location("https://a.test"),
            PageSource::Url("https://a.test".to_string())
        );
    }
}
