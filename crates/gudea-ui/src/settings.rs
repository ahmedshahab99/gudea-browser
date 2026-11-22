//! User-facing settings for the native window.
//!
//! The settings page is a generated HTML document rendered by GUDEA's own
//! engine — the same `parse → cascade → layout → raster` path used for web
//! pages and browser chrome. The controls are *data* first ([`SettingControl`],
//! [`settings_controls`]); [`settings_html`] renders that data into plain
//! HTML/CSS. Persistence uses the first-party `gudea_extensions::json` value,
//! parser and serializer (std-only, no `serde`, no `unsafe`) in a JSON file in
//! the profile directory.
//!
//! "Clear browsing data" is wired to the real `gudea-storage` profile stores:
//! the history visit log and the bookmark tree are opened at their documented
//! paths and emptied through their public APIs. There is no full settings
//! backend: clearing download records and WebStorage is an explicit non-goal
//! (see [`clear_browsing_data`]).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use gudea_extensions::json::{self, Json};
use gudea_storage::{Bookmarks, History};

use crate::chrome::escape_html;

/// Filename for the settings JSON inside the profile directory.
pub const SETTINGS_FILE: &str = "settings.json";
/// Environment variable that overrides the profile directory (tests use it
/// only indirectly; production code prefers an explicit path).
pub const PROFILE_ENV: &str = "GUDEA_PROFILE_DIR";
/// Current settings file format version.
pub const SETTINGS_VERSION: u32 = 1;

/// Smallest and largest allowed editor font size, in CSS pixels.
pub const MIN_FONT_SIZE: u16 = 8;
pub const MAX_FONT_SIZE: u16 = 32;

/// Colour theme selection persisted in settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    System,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            "system" => Some(Theme::System),
            _ => None,
        }
    }
}

/// Privacy Shield mode. `Off` disables the policy; the other two modes enable
/// the policy compiled from the profile's `blocklist.txt` (an absent file
/// yields an empty, no-op policy — never a silently invented rule set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyMode {
    Off,
    Balanced,
    Strict,
}

impl PrivacyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PrivacyMode::Off => "off",
            PrivacyMode::Balanced => "balanced",
            PrivacyMode::Strict => "strict",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "off" => Some(PrivacyMode::Off),
            "balanced" => Some(PrivacyMode::Balanced),
            "strict" => Some(PrivacyMode::Strict),
            _ => None,
        }
    }

    pub fn enabled(self) -> bool {
        self != PrivacyMode::Off
    }
}

/// The persisted settings. Every field is plain data, so the whole struct is
/// deterministic and unit-testable without a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub home_page_url: String,
    pub privacy_mode: PrivacyMode,
    pub reader_mode_default: bool,
    pub font_size: u16,
    pub theme: Theme,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            home_page_url: "about:welcome".to_string(),
            privacy_mode: PrivacyMode::Balanced,
            reader_mode_default: false,
            font_size: 16,
            theme: Theme::Dark,
        }
    }
}

/// Why loading, saving or clearing settings failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError(pub String);

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SettingsError {}

impl From<SettingsError> for String {
    fn from(error: SettingsError) -> Self {
        error.0
    }
}

/// Kind of one settings-row control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// Free-form text (home page URL).
    Text,
    /// Pick one of `options` (privacy mode, theme).
    Select,
    /// On/off switch (reader mode default).
    Toggle,
    /// Trigger an action (clear browsing data).
    Action,
}

/// One user-facing control, represented as data before any HTML is generated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingControl {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: ControlKind,
    /// Current text value, or the selected option id for `Select`.
    pub value: String,
    /// `(id, label)` pairs for `Select` controls; empty otherwise.
    pub options: Vec<(String, String)>,
    /// Current state for `Toggle` controls.
    pub checked: bool,
}

fn select_options(pairs: &[(&'static str, &'static str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(id, label)| ((*id).to_string(), (*label).to_string()))
        .collect()
}

/// The six settings controls as data, in display order.
pub fn settings_controls(settings: &Settings) -> Vec<SettingControl> {
    vec![
        SettingControl {
            id: "home_page_url",
            label: "Home page URL",
            kind: ControlKind::Text,
            value: settings.home_page_url.clone(),
            options: Vec::new(),
            checked: false,
        },
        SettingControl {
            id: "privacy_mode",
            label: "Privacy mode",
            kind: ControlKind::Select,
            value: settings.privacy_mode.as_str().to_string(),
            options: select_options(&[
                ("off", "Off"),
                ("balanced", "Balanced"),
                ("strict", "Strict"),
            ]),
            checked: false,
        },
        SettingControl {
            id: "reader_mode_default",
            label: "Reader mode by default",
            kind: ControlKind::Toggle,
            value: String::new(),
            options: Vec::new(),
            checked: settings.reader_mode_default,
        },
        SettingControl {
            id: "font_size",
            label: "Font size (px)",
            kind: ControlKind::Text,
            value: settings.font_size.to_string(),
            options: Vec::new(),
            checked: false,
        },
        SettingControl {
            id: "theme",
            label: "Theme",
            kind: ControlKind::Select,
            value: settings.theme.as_str().to_string(),
            options: select_options(&[("light", "Light"), ("dark", "Dark"), ("system", "System")]),
            checked: false,
        },
        SettingControl {
            id: "clear_browsing_data",
            label: "Clear browsing data",
            kind: ControlKind::Action,
            value: String::new(),
            options: Vec::new(),
            checked: false,
        },
    ]
}

/// `(page background, text, row background, heading)` colours for a theme.
pub fn theme_colors(theme: Theme) -> (&'static str, &'static str, &'static str, &'static str) {
    match theme {
        Theme::Light => ("#f4f5f8", "#20242b", "#ffffff", "#2f5fbf"),
        Theme::Dark => ("#20242b", "#e6e9ef", "#2a2f38", "#7fb0ff"),
        // No OS theme query API yet: System resolves to the light palette.
        Theme::System => ("#f4f5f8", "#20242b", "#ffffff", "#2f5fbf"),
    }
}

/// Generates the engine-rendered settings document from the control data.
/// The engine has no form widget layer or mouse targeting in this milestone,
/// so controls are shown as labelled rows with their current values; changing
/// a value is done in the persisted JSON, not by clicking these rows. The
/// `theme` and `font_size` settings do affect this page's CSS, so the values
/// are visible rather than decorative.
pub fn settings_html(settings: &Settings) -> String {
    settings_html_with_status(settings, "")
}

/// Like [`settings_html`], with a status line (used to report a completed
/// "clear browsing data" action).
pub fn settings_html_with_status(settings: &Settings, status: &str) -> String {
    let colors = theme_colors(settings.theme);
    let mut rows = String::new();
    for control in settings_controls(settings) {
        let current = match control.kind {
            ControlKind::Text => format!(
                "<span class=\"value\">{}</span>",
                escape_html(&control.value)
            ),
            ControlKind::Select => {
                let options = control
                    .options
                    .iter()
                    .map(|(id, label)| {
                        let marker = if id == &control.value { "*" } else { " " };
                        format!("{marker}{label}")
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                format!("<span class=\"value\">{}</span>", escape_html(&options))
            }
            ControlKind::Toggle => {
                let state = if control.checked { "on" } else { "off" };
                format!("<span class=\"value\">{state}</span>")
            }
            ControlKind::Action => "<span class=\"value\">action</span>".to_string(),
        };
        rows.push_str(&format!(
            "<div class=\"row\"><span class=\"label\">{}</span>{current}</div>",
            escape_html(control.label)
        ));
    }
    let status_row = if status.is_empty() {
        String::new()
    } else {
        format!("<p class=\"status\">{}</p>", escape_html(status))
    };
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>GUDEA Settings</title>\
         <style>html, body {{ margin: 0; padding: 16px; background-color: {bg}; \
         color: {fg}; font-family: sans-serif; font-size: {font}px; }}\
         h1 {{ color: {heading}; font-size: 20px; }}\
         .row {{ background-color: {row}; border: 1px solid #c8ccd6; \
         padding: 6px 10px; margin: 6px 0; }}\
         .label {{ color: #303644; }}\
         .value {{ color: #1f6f43; }}\
         .status {{ color: #6b4a00; }}\
         .note {{ color: #606976; font-size: 12px; }}</style></head><body>\
         <h1>GUDEA Settings</h1>{rows}{status_row}\
         <p class=\"note\">Rendered by GUDEA's own engine. Persistence: \
         {file} in the profile directory. Ctrl+Delete runs Clear browsing data.</p>\
         </body></html>",
        rows = rows,
        status_row = status_row,
        file = SETTINGS_FILE,
        bg = colors.0,
        fg = colors.1,
        row = colors.2,
        heading = colors.3,
        font = settings.font_size,
    )
}

// ---- JSON persistence -----------------------------------------------------

/// The settings as a first-party JSON value. Keys are inserted into a
/// `BTreeMap`, so serialization is stable byte-for-byte.
pub fn settings_to_json(settings: &Settings) -> Json {
    let mut map = BTreeMap::new();
    map.insert(
        "font_size".to_string(),
        Json::Number(settings.font_size.to_string()),
    );
    map.insert(
        "home_page_url".to_string(),
        Json::String(settings.home_page_url.clone()),
    );
    map.insert(
        "privacy_mode".to_string(),
        Json::String(settings.privacy_mode.as_str().to_string()),
    );
    map.insert(
        "reader_mode_default".to_string(),
        Json::Bool(settings.reader_mode_default),
    );
    map.insert(
        "theme".to_string(),
        Json::String(settings.theme.as_str().to_string()),
    );
    map.insert(
        "version".to_string(),
        Json::Number(SETTINGS_VERSION.to_string()),
    );
    Json::Object(map)
}

/// Deterministic JSON text for `settings`.
pub fn settings_to_json_string(settings: &Settings) -> String {
    json::stringify(&settings_to_json(settings))
}

fn field_text<'a>(
    map: &'a BTreeMap<String, Json>,
    key: &str,
) -> Result<Option<&'a str>, SettingsError> {
    match map.get(key) {
        None => Ok(None),
        Some(Json::String(value)) => Ok(Some(value)),
        Some(other) => Err(SettingsError(format!(
            "settings: {key} must be a string, got {}",
            other.kind()
        ))),
    }
}

/// Parses settings JSON. Missing fields fall back to [`Settings::default`];
/// present fields must have the documented type. `font_size` is clamped to
/// [`MIN_FONT_SIZE`]..=[`MAX_FONT_SIZE`] and unknown enum values are errors
/// rather than silent fallbacks.
pub fn settings_from_json_str(text: &str) -> Result<Settings, SettingsError> {
    let value = json::parse(text).map_err(|error| SettingsError(format!("settings: {error}")))?;
    let map = value
        .as_object()
        .ok_or_else(|| SettingsError("settings: root must be a JSON object".to_string()))?;

    if let Some(version) = map.get("version") {
        let raw = version
            .as_number()
            .ok_or_else(|| SettingsError("settings: version must be a number".to_string()))?;
        if raw != SETTINGS_VERSION.to_string().as_str() {
            return Err(SettingsError(format!(
                "settings: unsupported version {raw} (expected {SETTINGS_VERSION})"
            )));
        }
    }

    let mut settings = Settings::default();
    if let Some(home) = field_text(map, "home_page_url")? {
        settings.home_page_url = home.to_string();
    }
    if let Some(raw) = field_text(map, "privacy_mode")? {
        settings.privacy_mode = PrivacyMode::parse(raw)
            .ok_or_else(|| SettingsError(format!("settings: unknown privacy_mode {raw:?}")))?;
    }
    if let Some(raw) = field_text(map, "theme")? {
        settings.theme = Theme::parse(raw)
            .ok_or_else(|| SettingsError(format!("settings: unknown theme {raw:?}")))?;
    }
    if let Some(value) = map.get("reader_mode_default") {
        settings.reader_mode_default = value.as_bool().ok_or_else(|| {
            SettingsError("settings: reader_mode_default must be a boolean".to_string())
        })?;
    }
    if let Some(value) = map.get("font_size") {
        let raw = value
            .as_number()
            .ok_or_else(|| SettingsError("settings: font_size must be a number".to_string()))?;
        let parsed: u16 = raw
            .parse()
            .map_err(|_| SettingsError(format!("settings: invalid font_size {raw:?}")))?;
        settings.font_size = parsed.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    }
    Ok(settings)
}

/// Round-trips `settings` through the JSON text and parser.
pub fn settings_from_json_roundtrip(settings: &Settings) -> Result<Settings, SettingsError> {
    settings_from_json_str(&settings_to_json_string(settings))
}

/// Default profile directory: `$GUDEA_PROFILE_DIR` when set, otherwise
/// `<home>/.gudea`, with a relative `gudea-profile` as the last fallback.
pub fn profile_dir() -> PathBuf {
    if let Ok(dir) = std::env::var(PROFILE_ENV) {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return PathBuf::from(home).join(".gudea");
    }
    PathBuf::from("gudea-profile")
}

/// Full path of the settings file in `profile_dir`.
pub fn settings_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(SETTINGS_FILE)
}

/// Loads settings from `profile_dir`. A missing file is not an error: the
/// documented defaults are returned so a fresh profile works immediately.
pub fn load_settings(profile_dir: &Path) -> Result<Settings, SettingsError> {
    let path = settings_path(profile_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Settings::default())
        }
        Err(error) => {
            return Err(SettingsError(format!(
                "settings: cannot read {}: {error}",
                path.display()
            )))
        }
    };
    settings_from_json_str(&text)
}

/// Saves settings as JSON in `profile_dir`, creating the directory if needed.
pub fn save_settings(profile_dir: &Path, settings: &Settings) -> Result<(), SettingsError> {
    std::fs::create_dir_all(profile_dir).map_err(|error| {
        SettingsError(format!(
            "settings: cannot create profile dir {}: {error}",
            profile_dir.display()
        ))
    })?;
    let path = settings_path(profile_dir);
    std::fs::write(&path, settings_to_json_string(settings)).map_err(|error| {
        SettingsError(format!(
            "settings: cannot write {}: {error}",
            path.display()
        ))
    })
}

/// What the "clear browsing data" action actually removed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClearReport {
    pub visits_removed: usize,
    pub bookmarks_removed: usize,
}

impl ClearReport {
    /// One-line human-readable summary used on the rendered settings page.
    pub fn summary(&self) -> String {
        format!(
            "browsing data cleared: {} history visits, {} bookmarks",
            self.visits_removed, self.bookmarks_removed
        )
    }
}

/// Clears the profile stores that expose real deletion APIs:
///
/// * `history.log` via [`History::delete_range`] (all visits), then flush;
/// * `bookmarks.log` via [`Bookmarks::delete`] on every root child, then flush.
///
/// The root bookmark folder itself is kept (the store contract forbids
/// deleting it). Downloads and WebStorage are **not** touched: this is not a
/// full settings/privacy backend and no claim to the contrary is made.
/// Missing store files are skipped, so clearing an empty profile is a no-op.
pub fn clear_browsing_data(profile_dir: &Path) -> Result<ClearReport, SettingsError> {
    let mut report = ClearReport::default();

    let history_path = profile_dir.join("history.log");
    if history_path.exists() {
        let mut history = History::open(&history_path).map_err(|error| {
            SettingsError(format!(
                "settings: cannot open {}: {error}",
                history_path.display()
            ))
        })?;
        report.visits_removed = history
            .delete_range(0, u64::MAX)
            .map_err(|error| SettingsError(format!("settings: cannot clear history: {error}")))?;
        history
            .flush()
            .map_err(|error| SettingsError(format!("settings: cannot flush history: {error}")))?;
    }

    let bookmarks_path = profile_dir.join("bookmarks.log");
    if bookmarks_path.exists() {
        let mut bookmarks = Bookmarks::open(&bookmarks_path).map_err(|error| {
            SettingsError(format!(
                "settings: cannot open {}: {error}",
                bookmarks_path.display()
            ))
        })?;
        let root = bookmarks.root_id();
        let children: Vec<u64> = bookmarks
            .children(root)
            .into_iter()
            .map(|node| node.id)
            .collect();
        for id in children {
            bookmarks.delete(id).map_err(|error| {
                SettingsError(format!("settings: cannot delete bookmark subtree: {error}"))
            })?;
            report.bookmarks_removed += 1;
        }
        bookmarks
            .flush()
            .map_err(|error| SettingsError(format!("settings: cannot flush bookmarks: {error}")))?;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp_profile(name: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "gudea-ui-settings-{}-{name}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    // --- defaults and data model (4) ---

    #[test]
    fn default_settings_are_documented() {
        let s = Settings::default();
        assert_eq!(s.home_page_url, "about:welcome");
        assert_eq!(s.privacy_mode, PrivacyMode::Balanced);
        assert!(!s.reader_mode_default);
        assert_eq!(s.font_size, 16);
        assert_eq!(s.theme, Theme::Dark);
    }

    #[test]
    fn enum_strings_roundtrip_and_reject_unknown() {
        for theme in [Theme::Light, Theme::Dark, Theme::System] {
            assert_eq!(Theme::parse(theme.as_str()), Some(theme));
        }
        for mode in [PrivacyMode::Off, PrivacyMode::Balanced, PrivacyMode::Strict] {
            assert_eq!(PrivacyMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(Theme::parse("solarized"), None);
        assert_eq!(PrivacyMode::parse("paranoid"), None);
        assert_eq!(Theme::parse("DARK"), Some(Theme::Dark));
        assert!(!PrivacyMode::Off.enabled());
        assert!(PrivacyMode::Balanced.enabled());
    }

    #[test]
    fn settings_controls_are_data_in_display_order() {
        let controls = settings_controls(&Settings::default());
        assert_eq!(controls.len(), 6);
        assert_eq!(
            controls.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![
                "home_page_url",
                "privacy_mode",
                "reader_mode_default",
                "font_size",
                "theme",
                "clear_browsing_data"
            ]
        );
        assert_eq!(controls[0].kind, ControlKind::Text);
        assert_eq!(controls[1].kind, ControlKind::Select);
        assert_eq!(controls[1].options.len(), 3);
        assert_eq!(controls[2].kind, ControlKind::Toggle);
        assert_eq!(controls[3].kind, ControlKind::Text);
        assert_eq!(controls[4].kind, ControlKind::Select);
        assert_eq!(controls[5].kind, ControlKind::Action);
        assert!(!controls[2].checked);
    }

    #[test]
    fn controls_reflect_current_values() {
        let settings = Settings {
            home_page_url: "https://home.test/".to_string(),
            privacy_mode: PrivacyMode::Strict,
            reader_mode_default: true,
            font_size: 22,
            theme: Theme::Light,
        };
        let controls = settings_controls(&settings);
        assert_eq!(controls[0].value, "https://home.test/");
        assert_eq!(controls[1].value, "strict");
        assert!(controls[2].checked);
        assert_eq!(controls[3].value, "22");
        assert_eq!(controls[4].value, "light");
    }

    // --- JSON persistence (7) ---

    #[test]
    fn json_roundtrip_preserves_every_field() {
        let settings = Settings {
            home_page_url: "https://home.test/a?b=1".to_string(),
            privacy_mode: PrivacyMode::Off,
            reader_mode_default: true,
            font_size: 20,
            theme: Theme::Light,
        };
        assert_eq!(settings_from_json_roundtrip(&settings).unwrap(), settings);
    }

    #[test]
    fn json_is_deterministic_and_contains_all_keys() {
        let a = settings_to_json_string(&Settings::default());
        let b = settings_to_json_string(&Settings::default());
        assert_eq!(a, b);
        for key in [
            "version",
            "home_page_url",
            "privacy_mode",
            "reader_mode_default",
            "font_size",
            "theme",
        ] {
            assert!(a.contains(&format!("\"{key}\"")), "missing {key}");
        }
        assert!(a.starts_with('{') && a.ends_with('}'));
    }

    #[test]
    fn json_escapes_quotes_and_backslashes_in_home_url() {
        let settings = Settings {
            home_page_url: "https://x.test/a\"b\\c".to_string(),
            ..Settings::default()
        };
        let text = settings_to_json_string(&settings);
        assert!(text.contains("\\\""));
        assert!(text.contains("\\\\"));
        assert_eq!(settings_from_json_str(&text).unwrap(), settings);
    }

    #[test]
    fn json_parse_rejects_malformed_and_wrong_types() {
        assert!(settings_from_json_str("{").is_err());
        assert!(settings_from_json_str("[]").is_err());
        assert!(settings_from_json_str("{\"font_size\": \"big\"}").is_err());
        assert!(settings_from_json_str("{\"reader_mode_default\": 1}").is_err());
        assert!(settings_from_json_str("{\"version\": 99}").is_err());
    }

    #[test]
    fn json_parse_rejects_unknown_enum_values() {
        assert!(settings_from_json_str("{\"privacy_mode\":\"paranoid\"}").is_err());
        assert!(settings_from_json_str("{\"theme\":\"sepia\"}").is_err());
    }

    #[test]
    fn json_parse_defaults_missing_fields_and_clamps_font_size() {
        let parsed = settings_from_json_str("{}").unwrap();
        assert_eq!(parsed, Settings::default());
        let clamped = settings_from_json_str("{\"font_size\": 999}").unwrap();
        assert_eq!(clamped.font_size, MAX_FONT_SIZE);
        let clamped = settings_from_json_str("{\"font_size\": 1}").unwrap();
        assert_eq!(clamped.font_size, MIN_FONT_SIZE);
    }

    #[test]
    fn settings_path_joins_the_profile_directory() {
        let path = settings_path(Path::new("profile"));
        assert_eq!(path, PathBuf::from("profile").join("settings.json"));
    }

    // --- load/save and clearing (7) ---

    #[test]
    fn load_missing_file_returns_defaults() {
        let dir = temp_profile("missing");
        assert_eq!(load_settings(&dir).unwrap(), Settings::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_creates_directory_and_load_roundtrips() {
        let dir = temp_profile("save");
        let settings = Settings {
            home_page_url: "file:///home.html".to_string(),
            privacy_mode: PrivacyMode::Strict,
            reader_mode_default: true,
            font_size: 24,
            theme: Theme::System,
        };
        save_settings(&dir, &settings).unwrap();
        assert!(settings_path(&dir).exists());
        assert_eq!(load_settings(&dir).unwrap(), settings);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_is_deterministic_on_disk() {
        let dir = temp_profile("deterministic");
        save_settings(&dir, &Settings::default()).unwrap();
        let first = std::fs::read(settings_path(&dir)).unwrap();
        save_settings(&dir, &Settings::default()).unwrap();
        let second = std::fs::read(settings_path(&dir)).unwrap();
        assert_eq!(first, second);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_settings_file_reports_an_error() {
        let dir = temp_profile("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(settings_path(&dir), "{not json").unwrap();
        assert!(load_settings(&dir).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_browsing_data_removes_history_and_bookmarks() {
        let dir = temp_profile("clear");
        {
            let mut history = History::open(dir.join("history.log")).unwrap();
            history.visit("https://a.test/", "A", 1).unwrap();
            history.flush().unwrap();
            let mut bookmarks = Bookmarks::open(dir.join("bookmarks.log")).unwrap();
            let root = bookmarks.root_id();
            bookmarks
                .add_bookmark(root, "A", "https://a.test/", 1)
                .unwrap();
            bookmarks.flush().unwrap();
        }
        let report = clear_browsing_data(&dir).unwrap();
        assert_eq!(report.visits_removed, 1);
        assert_eq!(report.bookmarks_removed, 1);
        assert!(report.summary().contains("1 history visits"));
        {
            let history = History::open(dir.join("history.log")).unwrap();
            assert_eq!(history.count(), 0);
            let bookmarks = Bookmarks::open(dir.join("bookmarks.log")).unwrap();
            assert_eq!(bookmarks.flatten().len(), 0);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_browsing_data_is_idempotent_on_a_fresh_profile() {
        let dir = temp_profile("clear-empty");
        assert_eq!(clear_browsing_data(&dir).unwrap(), ClearReport::default());
        assert_eq!(clear_browsing_data(&dir).unwrap(), ClearReport::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_report_summary_is_stable() {
        let report = ClearReport {
            visits_removed: 3,
            bookmarks_removed: 2,
        };
        assert_eq!(
            report.summary(),
            "browsing data cleared: 3 history visits, 2 bookmarks"
        );
    }

    // --- HTML generation (4) ---

    #[test]
    fn settings_html_is_a_complete_engine_document() {
        let html = settings_html(&Settings::default());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("GUDEA Settings"));
        let page = gudea_browser::render_html_source(&html, 640).expect("settings render");
        assert!(page.elements > 0);
        assert_eq!(page.canvas.width(), 640);
        assert!(page.canvas.height() > 0);
    }

    #[test]
    fn settings_html_shows_every_control_label() {
        let html = settings_html(&Settings::default());
        for label in [
            "Home page URL",
            "Privacy mode",
            "Reader mode by default",
            "Font size (px)",
            "Theme",
            "Clear browsing data",
        ] {
            assert!(html.contains(label), "missing {label}");
        }
    }

    #[test]
    fn settings_html_reflects_values_and_escapes_the_home_url() {
        let settings = Settings {
            home_page_url: "<script>alert(1)</script>".to_string(),
            theme: Theme::Light,
            reader_mode_default: true,
            ..Settings::default()
        };
        let html = settings_html(&settings);
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("class=\"value\">on"));
        assert!(html.contains("Light"));
    }

    #[test]
    fn theme_and_font_size_change_the_generated_css() {
        let light = Settings {
            font_size: 12,
            theme: Theme::Light,
            ..Settings::default()
        };
        let dark = Settings {
            font_size: 28,
            theme: Theme::Dark,
            ..Settings::default()
        };
        let a = settings_html(&light);
        let b = settings_html(&dark);
        assert!(a.contains("font-size: 12px"));
        assert!(b.contains("font-size: 28px"));
        assert!(a.contains(theme_colors(Theme::Light).0));
        assert!(b.contains(theme_colors(Theme::Dark).0));
        assert_ne!(a, b);
    }

    #[test]
    fn settings_html_status_line_is_escaped_and_optional() {
        let plain = settings_html(&Settings::default());
        assert!(!plain.contains("class=\"status\""));
        let with = settings_html_with_status(&Settings::default(), "cleared <b>now</b>");
        assert!(with.contains("class=\"status\""));
        assert!(with.contains("&lt;b&gt;now&lt;/b&gt;"));
        assert!(!with.contains("<b>now</b>"));
    }
}
