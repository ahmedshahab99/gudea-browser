//! History, bookmarks and downloads panels for the native window.
//!
//! This module turns **real** profile data into engine-rendered HTML documents:
//!
//! * [`Visit`] records produced by `gudea_storage::History`,
//! * [`Node`] records produced by `gudea_storage::Bookmarks`, and
//! * [`VersionedDownloadRecord`] values produced by
//!   `gudea_downloads::DownloadManager` and persisted through
//!   `gudea_storage::DownloadRecords`.
//!
//! The records are read **only** through those crates' existing read APIs
//! ([`History::query`], [`Bookmarks::flatten`], [`DownloadRecords::all`]). This
//! module never mutates a store, never invents fixture data at runtime, and
//! adds no dependency on `gudea-downloads`: the records it renders are exactly
//! the `gudea-storage` values the manager writes, read back through the
//! storage counterpart so the crate stays dependency-neutral.
//!
//! [`PanelState`] is a pure, per-tab state machine (open/closed panel, which
//! panel, highlighted row). [`panel_html`] builds a complete HTML/CSS document
//! from a [`PanelData`] snapshot and that state; the window rasterizes it with
//! the same `render_overlay` / `compose_frame` path used by the command palette
//! and DevTools. The generated document contains **no scripts** and all text —
//! including data-derived titles, URLs and filenames — is HTML-escaped, so
//! opening a panel cannot re-run a page's scripts or inject markup.

use std::path::Path;

use gudea_storage::{
    Bookmarks, DownloadRecords, History, HistoryQuery, Node, NodeKind, VersionedDownloadRecord,
    Visit,
};

use crate::chrome::escape_html;

/// Profile file names (kept here so the window and tests agree on them).
pub const HISTORY_STORE_FILE: &str = "history.log";
pub const BOOKMARKS_STORE_FILE: &str = "bookmarks.log";
pub const DOWNLOADS_STORE_FILE: &str = "downloads.log";

/// Upper bound on rows loaded into a panel, so a large profile stays renderable.
pub const MAX_PANEL_ROWS: usize = 500;

/// The three panels, in the order Ctrl+Tab-style cycling visits them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKind {
    History,
    Bookmarks,
    Downloads,
}

impl PanelKind {
    /// Display/cycle order.
    pub const ALL: [PanelKind; 3] = [
        PanelKind::History,
        PanelKind::Bookmarks,
        PanelKind::Downloads,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PanelKind::History => "History",
            PanelKind::Bookmarks => "Bookmarks",
            PanelKind::Downloads => "Downloads",
        }
    }

    /// The keyboard chord that opens this panel.
    pub fn key_hint(self) -> &'static str {
        match self {
            PanelKind::History => "Ctrl+H",
            PanelKind::Bookmarks => "Ctrl+B",
            PanelKind::Downloads => "Ctrl+J",
        }
    }

    /// Stable CSS class used by the generated document.
    pub fn css_class(self) -> &'static str {
        match self {
            PanelKind::History => "history",
            PanelKind::Bookmarks => "bookmarks",
            PanelKind::Downloads => "downloads",
        }
    }

    /// Next panel in cycle order (wraps back to History).
    pub fn next(self) -> Self {
        match self {
            PanelKind::History => PanelKind::Bookmarks,
            PanelKind::Bookmarks => PanelKind::Downloads,
            PanelKind::Downloads => PanelKind::History,
        }
    }
}

/// One rendered row. Text is stored **unescaped** here and escaped only when
/// the HTML document is built, so a title containing `<script>` stays text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelRow {
    /// Title (history/bookmarks) or target filename (downloads).
    pub primary: String,
    /// URL (history/bookmarks) or byte progress (downloads).
    pub secondary: String,
    /// Human-readable time (history/bookmarks) or state (downloads).
    pub tertiary: String,
    /// Navigation target; `None` for folders and downloads.
    pub url: Option<String>,
}

/// An immutable snapshot of the three row sets, built from real store records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelData {
    pub history: Vec<PanelRow>,
    pub bookmarks: Vec<PanelRow>,
    pub downloads: Vec<PanelRow>,
}

impl PanelData {
    /// Build all three row sets from real store records (read-only).
    pub fn new(
        history: &[Visit],
        bookmarks: &[Node],
        downloads: &[VersionedDownloadRecord],
    ) -> Self {
        PanelData {
            history: history_rows(history),
            bookmarks: bookmark_rows(bookmarks),
            downloads: download_rows(downloads),
        }
    }

    pub fn rows(&self, kind: PanelKind) -> &[PanelRow] {
        match kind {
            PanelKind::History => &self.history,
            PanelKind::Bookmarks => &self.bookmarks,
            PanelKind::Downloads => &self.downloads,
        }
    }

    /// Number of rows in each panel, in [`PanelKind::ALL`] order.
    pub fn counts(&self) -> [usize; 3] {
        [
            self.history.len(),
            self.bookmarks.len(),
            self.downloads.len(),
        ]
    }
}

/// Read the three real profile stores under `profile` without modifying them.
/// Missing store files yield empty row sets (no files are created).
pub fn load_panel_data(profile: &Path) -> Result<PanelData, String> {
    let mut data = PanelData::default();

    let history_path = profile.join(HISTORY_STORE_FILE);
    if history_path.exists() {
        let history = History::open(&history_path)
            .map_err(|error| format!("panels: cannot open {}: {error}", history_path.display()))?;
        let query = HistoryQuery {
            limit: Some(MAX_PANEL_ROWS),
            ..HistoryQuery::default()
        };
        data.history = history_rows(&history.query(&query));
    }

    let bookmarks_path = profile.join(BOOKMARKS_STORE_FILE);
    if bookmarks_path.exists() {
        let bookmarks = Bookmarks::open(&bookmarks_path).map_err(|error| {
            format!("panels: cannot open {}: {error}", bookmarks_path.display())
        })?;
        let mut nodes = bookmarks.flatten();
        nodes.truncate(MAX_PANEL_ROWS);
        data.bookmarks = bookmark_rows(&nodes);
    }

    let downloads_path = profile.join(DOWNLOADS_STORE_FILE);
    if downloads_path.exists() {
        let records = DownloadRecords::open(&downloads_path).map_err(|error| {
            format!("panels: cannot open {}: {error}", downloads_path.display())
        })?;
        let mut records = records.all();
        // Most recently created first, ties broken by descending id.
        records.sort_by(|a, b| {
            b.created_ms
                .cmp(&a.created_ms)
                .then_with(|| b.id.cmp(&a.id))
        });
        records.truncate(MAX_PANEL_ROWS);
        data.downloads = download_rows(&records);
    }

    Ok(data)
}

/// Rows for history visits, in the order the store's query returned.
pub fn history_rows(visits: &[Visit]) -> Vec<PanelRow> {
    visits
        .iter()
        .map(|visit| PanelRow {
            primary: if visit.title.is_empty() {
                "(untitled)".to_string()
            } else {
                visit.title.clone()
            },
            secondary: visit.url.clone(),
            tertiary: format_timestamp_ms(visit.timestamp_ms),
            url: Some(visit.url.clone()),
        })
        .collect()
}

/// Rows for a flattened bookmark tree. Folders have no navigation target.
pub fn bookmark_rows(nodes: &[Node]) -> Vec<PanelRow> {
    nodes
        .iter()
        .map(|node| {
            let is_folder = node.kind == NodeKind::Folder;
            PanelRow {
                primary: if node.title.is_empty() {
                    "(untitled)".to_string()
                } else {
                    node.title.clone()
                },
                secondary: if is_folder {
                    "folder".to_string()
                } else {
                    node.url.clone()
                },
                tertiary: format_timestamp_ms(node.created_ms),
                url: if is_folder {
                    None
                } else {
                    Some(node.url.clone())
                },
            }
        })
        .collect()
}

/// Rows for download-manager records: filename, progress and state.
pub fn download_rows(records: &[VersionedDownloadRecord]) -> Vec<PanelRow> {
    records
        .iter()
        .map(|record| PanelRow {
            primary: record.target.clone(),
            secondary: format_progress(record.received_bytes, record.total_bytes),
            tertiary: record.phase.as_str().to_string(),
            url: None, // downloads never navigate
        })
        .collect()
}

/// Human-readable, deterministic byte progress. A zero total means "unknown".
pub fn format_progress(received: u64, total: u64) -> String {
    if total == 0 {
        format!("{received} bytes")
    } else {
        let percent = ((received as u128) * 100 / (total as u128)).min(100);
        format!("{percent}% ({received}/{total} bytes)")
    }
}

/// Formats Unix-epoch milliseconds as `YYYY-MM-DD HH:MM:SS UTC` without a
/// clock, timezone database or dependency. The conversion is pure and
/// deterministic (civil-from-days, proleptic Gregorian).
pub fn format_timestamp_ms(millis: u64) -> String {
    let seconds = (millis / 1000) as i64;
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hours = second_of_day / 3600;
    let minutes = (second_of_day % 3600) / 60;
    let secs = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02} {hours:02}:{minutes:02}:{secs:02} UTC")
}

/// Howard Hinnant's `civil_from_days` (days since 1970-01-01 → Y/M/D).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = mp + if mp < 10 { 3 } else { -9 }; // [1, 12]
    (
        year + if month <= 2 { 1 } else { 0 },
        month as u32,
        day as u32,
    )
}

/// Toolkit-independent keys understood while a panel owns input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKey {
    Tab,
    Up,
    Down,
    Enter,
    Escape,
    Other,
}

/// What the window should do after applying a panel key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelAction {
    None,
    Close,
    /// Enter on a history/bookmark row with a navigation target.
    Navigate(String),
}

/// Pure, per-tab panel state: whether a panel is open, which one, and the
/// highlighted row index for each of the three panels (kept independently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelState {
    open: bool,
    active: PanelKind,
    selected: [usize; 3],
}

impl Default for PanelState {
    fn default() -> Self {
        PanelState::new()
    }
}

impl PanelState {
    pub fn new() -> Self {
        PanelState {
            open: false,
            active: PanelKind::History,
            selected: [0; 3],
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn active(&self) -> PanelKind {
        self.active
    }

    fn slot(kind: PanelKind) -> usize {
        match kind {
            PanelKind::History => 0,
            PanelKind::Bookmarks => 1,
            PanelKind::Downloads => 2,
        }
    }

    /// Highlighted row index in the currently active panel.
    pub fn selected(&self) -> usize {
        self.selected[Self::slot(self.active)]
    }

    pub fn selected_at(&self, kind: PanelKind) -> usize {
        self.selected[Self::slot(kind)]
    }

    /// Open `kind` and reset its highlight to the first row.
    pub fn open_at(&mut self, kind: PanelKind) {
        self.open = true;
        self.active = kind;
        self.selected[Self::slot(kind)] = 0;
    }

    /// Ctrl+H/B/J behaviour: clicking the same open panel closes it; otherwise
    /// the requested panel becomes active. Returns the new open state.
    pub fn toggle(&mut self, kind: PanelKind) -> bool {
        if self.open && self.active == kind {
            self.close();
        } else {
            self.open_at(kind);
        }
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
        self.active = PanelKind::History;
        self.selected = [0; 3];
    }

    /// Tab: cycle to the next panel, keeping each panel's own highlight.
    pub fn cycle(&mut self) {
        self.active = self.active.next();
    }

    /// Move the active panel's highlight with wrapping; empty lists stay at 0.
    pub fn move_selection(&mut self, delta: isize, row_count: usize) {
        let slot = Self::slot(self.active);
        self.selected[slot] = if row_count == 0 {
            0
        } else {
            (self.selected[slot] as isize + delta).rem_euclid(row_count as isize) as usize
        };
    }

    /// Clamp every highlight after a data refresh shrank a row set.
    pub fn clamp_selections(&mut self, counts: &[usize; 3]) {
        for (slot, count) in counts.iter().enumerate() {
            if *count == 0 {
                self.selected[slot] = 0;
            } else if self.selected[slot] >= *count {
                self.selected[slot] = count - 1;
            }
        }
    }

    /// Apply one key against a data snapshot. Keys are ignored while closed.
    pub fn process(&mut self, key: PanelKey, data: &PanelData) -> PanelAction {
        if !self.open {
            return PanelAction::None;
        }
        let row_count = data.rows(self.active).len();
        match key {
            PanelKey::Tab => {
                self.cycle();
                PanelAction::None
            }
            PanelKey::Up => {
                self.move_selection(-1, row_count);
                PanelAction::None
            }
            PanelKey::Down => {
                self.move_selection(1, row_count);
                PanelAction::None
            }
            PanelKey::Enter => data
                .rows(self.active)
                .get(self.selected())
                .and_then(|row| row.url.clone())
                .map_or(PanelAction::None, PanelAction::Navigate),
            PanelKey::Escape => {
                self.close();
                PanelAction::Close
            }
            PanelKey::Other => PanelAction::None,
        }
    }
}

/// Builds a complete engine-rendered HTML document for the active panel.
/// Every data-derived string is escaped; the document contains no scripts.
pub fn panel_html(data: &PanelData, state: &PanelState) -> String {
    let active = state.active();
    let tabs = PanelKind::ALL
        .iter()
        .map(|kind| {
            let class = if *kind == active {
                "panel-tab active-panel"
            } else {
                "panel-tab"
            };
            format!(
                "<span class=\"{class}\">{label} ({count}) {hint}</span>",
                class = class,
                label = escape_html(kind.label()),
                count = escape_html(&data.rows(*kind).len().to_string()),
                hint = escape_html(kind.key_hint()),
            )
        })
        .collect::<Vec<_>>()
        .join("");

    let rows = data.rows(active);
    let body = if rows.is_empty() {
        "<div class=\"row empty\">no entries</div>".to_string()
    } else {
        rows.iter()
            .enumerate()
            .map(|(index, row)| {
                let selected = if state.is_open() && index == state.selected() {
                    " selected"
                } else {
                    ""
                };
                format!(
                    "<div class=\"row{selected}\" data-row=\"{index}\">\
                     <span class=\"primary\">{primary}</span>\
                     <span class=\"secondary\">{secondary}</span>\
                     <span class=\"tertiary\">{tertiary}</span></div>",
                    selected = selected,
                    index = index,
                    primary = escape_html(&row.primary),
                    secondary = escape_html(&row.secondary),
                    tertiary = escape_html(&row.tertiary),
                )
            })
            .collect::<Vec<_>>()
            .join("")
    };

    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Panels</title>\
         <style>html, body {{ margin: 0; padding: 6px 8px; background-color: #20242b; \
         color: #e6e9ef; font-family: sans-serif; }}\
         #panels {{ background-color: #20242b; border: 2px solid #5b6473; padding: 6px; }}\
         .panel-tab {{ padding: 3px 8px; color: #8d97a8; }}\
         .active-panel {{ background-color: #4a6fb0; color: #ffffff; }}\
         .row {{ padding: 3px 8px; color: #cfd6e4; }}\
         .selected {{ background-color: #4a6fb0; color: #ffffff; }}\
         .primary {{ font-weight: bold; }}\
         .secondary {{ color: #7fe0a8; }}\
         .tertiary {{ color: #ffd479; }}\
         .empty {{ color: #ffd479; }}\
         .hint {{ color: #8d97a8; font-size: 11px; }}</style></head><body>\
         <div id=\"panels\">{tabs}{body}\
         <div class=\"hint\">Tab: panel &middot; Up/Down: select &middot; \
         Enter: open &middot; Esc: close</div></div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::{compose_frame, render_overlay};
    use gudea_storage::{DownloadPhase, MemoryKv};

    fn history_fixture() -> History<MemoryKv> {
        let mut history = History::private().expect("private history");
        history
            .visit("https://old.test/", "Old", 1_000)
            .expect("visit");
        history
            .visit("https://new.test/?a=1&b=2", "New <Page>", 2_000)
            .expect("visit");
        history
            .visit("https://x.test/", "<script>alert(1)</script>", 3_000)
            .expect("visit");
        history
    }

    fn bookmark_fixture() -> Bookmarks<MemoryKv> {
        let mut bookmarks = Bookmarks::private().expect("private bookmarks");
        let root = bookmarks.root_id();
        bookmarks
            .add_bookmark(root, "Docs", "https://docs.test/", 1_000)
            .expect("bookmark");
        let folder = bookmarks
            .add_folder(root, "News \"&\"", 2_000)
            .expect("folder");
        bookmarks
            .add_bookmark(folder, "A & B", "https://news.test/?a=1&b=2", 3_000)
            .expect("bookmark");
        bookmarks
    }

    fn record(
        id: u64,
        target: &str,
        phase: DownloadPhase,
        received: u64,
        total: u64,
    ) -> VersionedDownloadRecord {
        VersionedDownloadRecord {
            id,
            url: format!("https://files.test/{target}"),
            target: target.to_string(),
            phase,
            total_bytes: total,
            received_bytes: received,
            resume_from: 0,
            created_ms: 4_000,
            updated_ms: 4_000,
            last_tick_ms: 4_000,
            speed_bps: 0,
        }
    }

    fn downloads_fixture() -> Vec<VersionedDownloadRecord> {
        vec![
            record(1, "report.pdf", DownloadPhase::Active, 50, 100),
            record(2, "song.mp3", DownloadPhase::Completed, 200, 200),
            record(3, "unknown.bin", DownloadPhase::Queued, 0, 0),
        ]
    }

    fn fixture_data() -> PanelData {
        PanelData::new(
            &history_fixture().query(&HistoryQuery::default()),
            &bookmark_fixture().flatten(),
            &downloads_fixture(),
        )
    }

    // ---- Rows from real store data -----------------------------------------

    #[test]
    fn history_rows_come_from_real_history_records() {
        let visits = history_fixture().query(&HistoryQuery::default());
        let rows = history_rows(&visits);
        assert_eq!(rows.len(), 3);
        // History::query is most-recent-first.
        assert_eq!(rows[0].primary, "<script>alert(1)</script>");
        assert_eq!(rows[0].secondary, "https://x.test/");
        assert_eq!(rows[0].url.as_deref(), Some("https://x.test/"));
        assert_eq!(rows[2].primary, "Old");
        assert_eq!(rows[2].tertiary, format_timestamp_ms(1_000));
    }

    #[test]
    fn history_rows_use_untitled_placeholder_for_empty_title() {
        let mut history = History::private().unwrap();
        history.visit("https://blank.test/", "", 9_000).unwrap();
        let rows = history_rows(&history.query(&HistoryQuery::default()));
        assert_eq!(rows[0].primary, "(untitled)");
        assert_eq!(rows[0].url.as_deref(), Some("https://blank.test/"));
    }

    #[test]
    fn bookmark_rows_include_folders_without_a_navigation_target() {
        let nodes = bookmark_fixture().flatten();
        let rows = bookmark_rows(&nodes);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].primary, "Docs");
        assert_eq!(rows[0].url.as_deref(), Some("https://docs.test/"));
        assert_eq!(rows[1].primary, "News \"&\"");
        assert_eq!(rows[1].secondary, "folder");
        assert_eq!(rows[1].url, None);
        assert_eq!(rows[2].primary, "A & B");
        assert_eq!(rows[2].url.as_deref(), Some("https://news.test/?a=1&b=2"));
    }

    #[test]
    fn download_rows_show_filename_progress_and_state() {
        let rows = download_rows(&downloads_fixture());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].primary, "report.pdf");
        assert_eq!(rows[0].secondary, "50% (50/100 bytes)");
        assert_eq!(rows[0].tertiary, "active");
        assert_eq!(rows[1].tertiary, "completed");
        assert_eq!(rows[2].secondary, "0 bytes");
        assert!(rows.iter().all(|row| row.url.is_none()));
    }

    #[test]
    fn panel_data_counts_and_rows_match_the_kinds() {
        let data = fixture_data();
        assert_eq!(data.counts(), [3, 3, 3]);
        assert_eq!(data.rows(PanelKind::History).len(), 3);
        assert_eq!(data.rows(PanelKind::Bookmarks).len(), 3);
        assert_eq!(data.rows(PanelKind::Downloads).len(), 3);
    }

    #[test]
    fn load_panel_data_on_a_missing_profile_is_empty_and_creates_no_files() {
        let dir = std::env::temp_dir().join(format!("gudea-panels-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = load_panel_data(&dir).expect("missing profile loads");
        assert_eq!(data, PanelData::default());
        assert!(!dir.join(HISTORY_STORE_FILE).exists());
        assert!(!dir.join(BOOKMARKS_STORE_FILE).exists());
        assert!(!dir.join(DOWNLOADS_STORE_FILE).exists());
    }

    // ---- Formatting ---------------------------------------------------------

    #[test]
    fn timestamp_formats_the_unix_epoch() {
        assert_eq!(format_timestamp_ms(0), "1970-01-01 00:00:00 UTC");
    }

    #[test]
    fn timestamp_formats_a_known_utc_date() {
        assert_eq!(
            format_timestamp_ms(1_609_459_200_000),
            "2021-01-01 00:00:00 UTC"
        );
    }

    #[test]
    fn timestamp_includes_sub_second_precision_truncation() {
        assert_eq!(format_timestamp_ms(1_999), "1970-01-01 00:00:01 UTC");
    }

    #[test]
    fn progress_with_unknown_total_shows_raw_bytes() {
        assert_eq!(format_progress(512, 0), "512 bytes");
    }

    #[test]
    fn progress_with_known_total_shows_percentage_and_bytes() {
        assert_eq!(format_progress(1, 4), "25% (1/4 bytes)");
    }

    #[test]
    fn progress_never_exceeds_one_hundred_percent() {
        assert_eq!(format_progress(150, 100), "100% (150/100 bytes)");
    }

    // ---- HTML generation with real fixture data ----------------------------

    #[test]
    fn panel_html_is_a_complete_engine_document() {
        let html = panel_html(&fixture_data(), &PanelState::new());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("id=\"panels\""));
    }

    #[test]
    fn panel_html_lists_real_history_rows_with_timestamps() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        let html = panel_html(&data, &state);
        assert!(!html.contains("<Page>")); // escaped below
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("https://new.test/?a=1&amp;b=2"));
        assert!(html.contains(&format_timestamp_ms(2_000)));
    }

    #[test]
    fn panel_html_escapes_every_dangerous_character() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Bookmarks);
        let html = panel_html(&data, &state);
        assert!(html.contains("News &quot;&amp;&quot;"));
        assert!(html.contains("A &amp; B"));
        assert!(html.contains("https://news.test/?a=1&amp;b=2"));
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn panel_html_escapes_download_filenames() {
        let records = vec![record(1, "a<b>&\"'.txt", DownloadPhase::Failed, 0, 0)];
        let data = PanelData::new(&[], &[], &records);
        let mut state = PanelState::new();
        state.open_at(PanelKind::Downloads);
        let html = panel_html(&data, &state);
        assert!(html.contains("a&lt;b&gt;&amp;&quot;&#39;.txt"));
        assert!(!html.contains("a<b>"));
        assert!(html.contains("failed"));
    }

    #[test]
    fn panel_html_has_no_script_tag_even_with_malicious_data() {
        let data = fixture_data();
        for kind in PanelKind::ALL {
            let mut state = PanelState::new();
            state.open_at(kind);
            assert!(!panel_html(&data, &state).contains("<script"));
        }
    }

    #[test]
    fn panel_html_marks_the_selected_row() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        let first = panel_html(&data, &state);
        assert!(first.contains("class=\"row selected\" data-row=\"0\""));
        state.move_selection(1, data.rows(PanelKind::History).len());
        let second = panel_html(&data, &state);
        assert!(second.contains("class=\"row selected\" data-row=\"1\""));
        assert_ne!(first, second);
    }

    #[test]
    fn panel_html_shows_all_three_panel_tabs_with_counts() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Bookmarks);
        let html = panel_html(&data, &state);
        for kind in PanelKind::ALL {
            assert!(html.contains(kind.label()));
            assert!(html.contains(kind.key_hint()));
        }
        assert!(html.contains("Bookmarks (3)"));
        assert!(html.contains("class=\"panel-tab active-panel\">Bookmarks"));
    }

    #[test]
    fn panel_html_shows_an_empty_message_for_empty_data() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::Downloads);
        let html = panel_html(&PanelData::default(), &state);
        assert!(html.contains("no entries"));
    }

    #[test]
    fn panel_html_is_deterministic() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        assert_eq!(panel_html(&data, &state), panel_html(&data, &state));
    }

    #[test]
    fn panel_html_changes_with_the_active_panel() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        let history = panel_html(&data, &state);
        state.cycle();
        let bookmarks = panel_html(&data, &state);
        assert_ne!(history, bookmarks);
        assert!(bookmarks.contains("active-panel\">Bookmarks"));
    }

    #[test]
    fn panel_html_is_renderable_by_the_engine() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        let page = gudea_browser::render_html_source(&panel_html(&data, &state), 480)
            .expect("panel HTML renders");
        assert!(page.elements > 0);
        assert_eq!(page.canvas.width(), 480);
    }

    // ---- Panel state machine and selection bounds --------------------------

    #[test]
    fn panel_html_runs_no_scripts_at_all() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        let (_, errors) =
            gudea_browser::render_html_source_with_scripts(&panel_html(&data, &state), 480)
                .expect("panel HTML renders");
        assert!(errors.is_empty(), "panel documents must never run scripts");
    }

    #[test]
    fn panel_overlay_composites_above_the_page_via_the_shared_path() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Bookmarks);
        let overlay = render_overlay(&panel_html(&data, &state), 480).expect("overlay renders");
        let chrome = crate::chrome::RenderedChrome {
            pixels: vec![40u8; 4 * 480 * 2],
            width: 480,
            height: 2,
        };
        let page = vec![255u8; 4 * 480 * 40];
        let with = compose_frame(&chrome, Some(&overlay), 8, &page, 480, 40);
        let without = compose_frame(&chrome, None, 8, &page, 480, 40);
        assert_eq!(with.len(), without.len());
        assert_ne!(with, without, "the panel overlay must change pixels");
        // Rows above the overlay band are byte-for-byte the base frame.
        let band_start = (chrome.height as usize + 8) * 4 * 480;
        assert_eq!(&with[..band_start], &without[..band_start]);
    }

    #[test]
    fn new_panel_state_is_closed_with_history_active() {
        let state = PanelState::new();
        assert!(!state.is_open());
        assert_eq!(state.active(), PanelKind::History);
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn toggle_opens_then_closes_the_same_panel() {
        let mut state = PanelState::new();
        assert!(state.toggle(PanelKind::History));
        assert!(state.is_open());
        assert!(!state.toggle(PanelKind::History));
        assert!(!state.is_open());
    }

    #[test]
    fn toggle_a_different_panel_switches_without_closing() {
        let mut state = PanelState::new();
        state.toggle(PanelKind::History);
        assert!(state.toggle(PanelKind::Downloads));
        assert!(state.is_open());
        assert_eq!(state.active(), PanelKind::Downloads);
    }

    #[test]
    fn open_at_resets_only_that_panels_highlight() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        state.move_selection(2, 3);
        state.open_at(PanelKind::Bookmarks);
        assert_eq!(state.selected_at(PanelKind::History), 2);
        assert_eq!(state.selected_at(PanelKind::Bookmarks), 0);
    }

    #[test]
    fn cycle_visits_every_panel_and_wraps() {
        let mut state = PanelState::new();
        assert_eq!(state.active(), PanelKind::History);
        state.cycle();
        assert_eq!(state.active(), PanelKind::Bookmarks);
        state.cycle();
        assert_eq!(state.active(), PanelKind::Downloads);
        state.cycle();
        assert_eq!(state.active(), PanelKind::History);
    }

    #[test]
    fn down_and_up_wrap_around_the_rows() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        state.move_selection(1, 3);
        assert_eq!(state.selected(), 1);
        state.move_selection(1, 3);
        assert_eq!(state.selected(), 2);
        state.move_selection(1, 3);
        assert_eq!(state.selected(), 0);
        state.move_selection(-1, 3);
        assert_eq!(state.selected(), 2);
    }

    #[test]
    fn selection_stays_zero_when_there_are_no_rows() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::Downloads);
        state.move_selection(1, 0);
        state.move_selection(-1, 0);
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn clamp_selections_bounds_every_panel_after_a_data_refresh() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        state.selected = [8, 4, 2];
        state.clamp_selections(&[3, 1, 0]);
        assert_eq!(state.selected, [2, 0, 0]);
    }

    #[test]
    fn selection_is_independent_per_panel() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        state.move_selection(1, 3);
        state.cycle();
        state.move_selection(2, 3);
        assert_eq!(state.selected_at(PanelKind::History), 1);
        assert_eq!(state.selected_at(PanelKind::Bookmarks), 2);
        state.cycle();
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn escape_closes_and_reports_close() {
        let mut state = PanelState::new();
        state.toggle(PanelKind::History);
        assert_eq!(
            state.process(PanelKey::Escape, &fixture_data()),
            PanelAction::Close
        );
        assert!(!state.is_open());
    }

    // ---- Navigation actions from a selected row ----------------------------

    #[test]
    fn enter_navigates_to_the_selected_history_url() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        // Most-recent-first: row 0 is https://x.test/, row 1 is new.test.
        state.move_selection(1, 3);
        assert_eq!(
            state.process(PanelKey::Enter, &data),
            PanelAction::Navigate("https://new.test/?a=1&b=2".to_string())
        );
    }

    #[test]
    fn enter_navigates_to_the_selected_bookmark_url() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Bookmarks);
        assert_eq!(
            state.process(PanelKey::Enter, &data),
            PanelAction::Navigate("https://docs.test/".to_string())
        );
    }

    #[test]
    fn enter_on_a_bookmark_folder_does_nothing() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Bookmarks);
        state.move_selection(1, 3); // the folder row
        assert_eq!(state.process(PanelKey::Enter, &data), PanelAction::None);
    }

    #[test]
    fn enter_on_a_download_row_does_nothing() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::Downloads);
        assert_eq!(state.process(PanelKey::Enter, &data), PanelAction::None);
    }

    #[test]
    fn enter_on_an_empty_panel_does_nothing() {
        let mut state = PanelState::new();
        state.open_at(PanelKind::Downloads);
        assert_eq!(
            state.process(PanelKey::Enter, &PanelData::default()),
            PanelAction::None
        );
    }

    #[test]
    fn tab_and_arrows_only_move_state_and_return_no_action() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        assert_eq!(state.process(PanelKey::Tab, &data), PanelAction::None);
        assert_eq!(state.active(), PanelKind::Bookmarks);
        assert_eq!(state.process(PanelKey::Down, &data), PanelAction::None);
        assert_eq!(state.selected(), 1);
        assert_eq!(state.process(PanelKey::Up, &data), PanelAction::None);
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn a_closed_panel_ignores_every_key() {
        let data = fixture_data();
        let mut state = PanelState::new();
        for key in [
            PanelKey::Tab,
            PanelKey::Up,
            PanelKey::Down,
            PanelKey::Enter,
            PanelKey::Escape,
            PanelKey::Other,
        ] {
            assert_eq!(state.process(key, &data), PanelAction::None);
        }
        assert!(!state.is_open());
    }

    #[test]
    fn other_key_is_a_noop_while_open() {
        let data = fixture_data();
        let mut state = PanelState::new();
        state.open_at(PanelKind::History);
        assert_eq!(state.process(PanelKey::Other, &data), PanelAction::None);
        assert_eq!(state.selected(), 0);
    }

    #[test]
    fn panel_kind_cycle_order_is_stable() {
        assert_eq!(
            PanelKind::ALL,
            [
                PanelKind::History,
                PanelKind::Bookmarks,
                PanelKind::Downloads
            ]
        );
        for kind in PanelKind::ALL {
            assert_eq!(kind.next(), PanelKind::ALL[(index(kind) + 1) % 3]);
        }
    }

    // Helper used only by the cycle-order test.
    fn index(kind: PanelKind) -> usize {
        PanelState::slot(kind)
    }
}
