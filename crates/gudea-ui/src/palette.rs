//! Ctrl+K command palette.
//!
//! [`CommandPalette`] is a pure state machine: it owns the typed filter, the
//! highlighted row and the open/closed flag, and maps a small set of toolkit
//! independent keys to actions. Filtering and execution are deterministic and
//! fully unit-testable without a window. [`palette_html`] renders the filtered
//! command list into an HTML document that the engine rasterizes into the
//! overlay composited above the page by `window.rs`.

use crate::chrome::escape_html;

/// The commands exposed by the palette. Order here is the display order when
/// the filter is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    NewTab,
    CloseTab,
    Reload,
    ToggleReader,
    OpenSettings,
    FocusAddressBar,
    NavigateHome,
    TogglePrivacy,
}

impl Command {
    /// All commands in display order.
    pub fn all() -> [Command; 8] {
        [
            Command::NewTab,
            Command::CloseTab,
            Command::Reload,
            Command::ToggleReader,
            Command::OpenSettings,
            Command::FocusAddressBar,
            Command::NavigateHome,
            Command::TogglePrivacy,
        ]
    }

    /// Human-readable label shown in the palette.
    pub fn label(self) -> &'static str {
        match self {
            Command::NewTab => "New tab",
            Command::CloseTab => "Close tab",
            Command::Reload => "Reload",
            Command::ToggleReader => "Toggle reader",
            Command::OpenSettings => "Open settings",
            Command::FocusAddressBar => "Focus address bar",
            Command::NavigateHome => "Navigate home",
            Command::TogglePrivacy => "Toggle privacy-blocking",
        }
    }

    /// Additional search keywords (matched case-insensitively).
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Command::NewTab => &["new", "tab", "open"],
            Command::CloseTab => &["close", "tab"],
            Command::Reload => &["reload", "refresh", "f5"],
            Command::ToggleReader => &["reader", "read", "f3"],
            Command::OpenSettings => &["settings", "preferences", "configure"],
            Command::FocusAddressBar => &["address", "url", "omnibox", "focus", "location"],
            Command::NavigateHome => &["home", "start", "navigate"],
            Command::TogglePrivacy => &["privacy", "blocking", "block", "shield"],
        }
    }
}

/// Toolkit-independent key intents understood by the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteKey {
    Char(char),
    Backspace,
    Up,
    Down,
    Enter,
    Escape,
}

/// What the caller should do after a key is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    None,
    Close,
    Execute(Command),
}

/// Pure command-palette state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPalette {
    query: String,
    selected: usize,
    open: bool,
}

impl Default for CommandPalette {
    fn default() -> Self {
        CommandPalette::new()
    }
}

impl CommandPalette {
    /// A closed palette with an empty query.
    pub fn new() -> Self {
        CommandPalette {
            query: String::new(),
            selected: 0,
            open: false,
        }
    }

    /// An open palette ready for typing (used by Ctrl+K).
    pub fn opened() -> Self {
        CommandPalette {
            open: true,
            ..CommandPalette::new()
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open();
        }
    }

    /// Replaces the filter text and resets the highlight to the first row.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected = 0;
    }

    /// Commands whose label or keywords contain the (case-insensitive) query.
    pub fn filtered(&self) -> Vec<Command> {
        let needle = self.query.to_lowercase();
        Command::all()
            .into_iter()
            .filter(|command| {
                needle.is_empty()
                    || command.label().to_lowercase().contains(&needle)
                    || command
                        .keywords()
                        .iter()
                        .any(|keyword| keyword.contains(&needle))
            })
            .collect()
    }

    /// The currently highlighted command, if the filter matched anything.
    pub fn selected_command(&self) -> Option<Command> {
        self.filtered().get(self.selected).copied()
    }

    /// Moves the highlight with wrapping; a clamped index is used when there
    /// are no matches.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered().len();
        self.selected = if len == 0 {
            0
        } else {
            (self.selected as isize + delta).rem_euclid(len as isize) as usize
        };
    }

    /// Applies one key and returns the resulting action. Keys are ignored
    /// while the palette is closed.
    pub fn process(&mut self, key: PaletteKey) -> PaletteAction {
        if !self.open {
            return PaletteAction::None;
        }
        match key {
            PaletteKey::Char(c) => {
                if !c.is_control() {
                    self.query.push(c);
                    self.selected = 0;
                }
                PaletteAction::None
            }
            PaletteKey::Backspace => {
                self.query.pop();
                self.selected = 0;
                PaletteAction::None
            }
            PaletteKey::Up => {
                self.move_selection(-1);
                PaletteAction::None
            }
            PaletteKey::Down => {
                self.move_selection(1);
                PaletteAction::None
            }
            PaletteKey::Enter => match self.selected_command() {
                Some(command) => {
                    self.close();
                    PaletteAction::Execute(command)
                }
                None => PaletteAction::None,
            },
            PaletteKey::Escape => {
                self.close();
                PaletteAction::Close
            }
        }
    }
}

/// Generates the engine-rendered palette list document. The highlighted row
/// carries `class="selected"` so the raster shows the current choice.
pub fn palette_html(palette: &CommandPalette) -> String {
    let matches = palette.filtered();
    let query_line = if palette.query().is_empty() {
        "type to filter".to_string()
    } else {
        format!("filter: {}", palette.query())
    };
    let rows = if matches.is_empty() {
        "<div class=\"row empty\">no matching commands</div>".to_string()
    } else {
        matches
            .iter()
            .enumerate()
            .map(|(index, command)| {
                let selected = if index == palette.selected_index() {
                    " selected"
                } else {
                    ""
                };
                format!(
                    "<div class=\"row{selected}\" data-command=\"{id}\">{label}</div>",
                    id = command_name(*command),
                    label = command.label()
                )
            })
            .collect::<Vec<_>>()
            .join("")
    };
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Commands</title>\
         <style>html, body {{ margin: 0; padding: 8px; background-color: #20242b; \
         color: #e6e9ef; font-family: sans-serif; }}\
         #palette {{ background-color: #20242b; border: 2px solid #5b6473; padding: 6px; }}\
         .query {{ color: #7fe0a8; }}\
         .row {{ padding: 3px 8px; color: #cfd6e4; }}\
         .selected {{ background-color: #4a6fb0; color: #ffffff; }}\
         .empty {{ color: #ffd479; }}\
         .hint {{ color: #8d97a8; font-size: 11px; }}</style></head><body>\
         <div id=\"palette\"><div class=\"query\">{}</div>{rows}\
         <div class=\"hint\">Up/Down: select &middot; Enter: run &middot; Esc: close</div>\
         </div></body></html>",
        escape_html(&query_line),
        rows = rows,
    )
}

/// Stable machine name used as the `data-command` attribute.
fn command_name(command: Command) -> &'static str {
    match command {
        Command::NewTab => "new-tab",
        Command::CloseTab => "close-tab",
        Command::Reload => "reload",
        Command::ToggleReader => "toggle-reader",
        Command::OpenSettings => "open-settings",
        Command::FocusAddressBar => "focus-address-bar",
        Command::NavigateHome => "navigate-home",
        Command::TogglePrivacy => "toggle-privacy",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_commands_have_distinct_labels_and_names() {
        let commands = Command::all();
        assert_eq!(commands.len(), 8);
        let labels: Vec<_> = commands.iter().map(|c| c.label()).collect();
        let mut unique = labels.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), labels.len());
        for command in commands {
            assert!(!command.keywords().is_empty());
            assert!(!command_name(command).is_empty());
        }
    }

    #[test]
    fn new_palette_is_closed_and_empty() {
        let palette = CommandPalette::new();
        assert!(!palette.is_open());
        assert_eq!(palette.query(), "");
        assert_eq!(palette.selected_index(), 0);
        assert_eq!(palette.filtered().len(), 8);
    }

    #[test]
    fn opened_starts_with_every_command_visible() {
        let palette = CommandPalette::opened();
        assert!(palette.is_open());
        assert_eq!(palette.filtered(), Command::all().to_vec());
        assert_eq!(palette.selected_command(), Some(Command::NewTab));
    }

    #[test]
    fn open_close_and_toggle_are_exact() {
        let mut palette = CommandPalette::new();
        palette.open();
        assert!(palette.is_open());
        palette.close();
        assert!(!palette.is_open());
        assert_eq!(palette.query(), "");
        palette.toggle();
        assert!(palette.is_open());
        palette.toggle();
        assert!(!palette.is_open());
    }

    #[test]
    fn filter_matches_label_substring_case_insensitively() {
        let mut palette = CommandPalette::opened();
        palette.set_query("RELO");
        assert_eq!(palette.filtered(), vec![Command::Reload]);
        palette.set_query("tab");
        assert_eq!(palette.filtered(), vec![Command::NewTab, Command::CloseTab]);
    }

    #[test]
    fn filter_matches_keywords() {
        let mut palette = CommandPalette::opened();
        palette.set_query("preferences");
        assert_eq!(palette.filtered(), vec![Command::OpenSettings]);
        palette.set_query("f3");
        assert_eq!(palette.filtered(), vec![Command::ToggleReader]);
        palette.set_query("omnibox");
        assert_eq!(palette.filtered(), vec![Command::FocusAddressBar]);
    }

    #[test]
    fn filter_with_no_match_is_empty() {
        let mut palette = CommandPalette::opened();
        palette.set_query("zzzznotacommand");
        assert!(palette.filtered().is_empty());
        assert_eq!(palette.selected_command(), None);
    }

    #[test]
    fn empty_query_always_shows_all_commands() {
        let mut palette = CommandPalette::opened();
        palette.set_query("home");
        palette.set_query("");
        assert_eq!(palette.filtered().len(), 8);
    }

    #[test]
    fn set_query_resets_the_highlight() {
        let mut palette = CommandPalette::opened();
        palette.process(PaletteKey::Down);
        assert_eq!(palette.selected_index(), 1);
        palette.set_query("tab");
        assert_eq!(palette.selected_index(), 0);
    }

    #[test]
    fn down_and_up_wrap_around_the_list() {
        let mut palette = CommandPalette::opened();
        palette.set_query("tab"); // two matches
        palette.process(PaletteKey::Down);
        assert_eq!(palette.selected_command(), Some(Command::CloseTab));
        palette.process(PaletteKey::Down);
        assert_eq!(palette.selected_command(), Some(Command::NewTab));
        palette.process(PaletteKey::Up);
        assert_eq!(palette.selected_command(), Some(Command::CloseTab));
    }

    #[test]
    fn move_selection_is_safe_with_no_matches() {
        let mut palette = CommandPalette::opened();
        palette.set_query("nothing-matches-this");
        palette.process(PaletteKey::Down);
        palette.process(PaletteKey::Up);
        assert_eq!(palette.selected_index(), 0);
        assert_eq!(palette.selected_command(), None);
    }

    #[test]
    fn typing_and_backspace_update_the_query() {
        let mut palette = CommandPalette::opened();
        for c in "reader".chars() {
            assert_eq!(palette.process(PaletteKey::Char(c)), PaletteAction::None);
        }
        assert_eq!(palette.query(), "reader");
        assert_eq!(palette.selected_command(), Some(Command::ToggleReader));
        palette.process(PaletteKey::Backspace);
        assert_eq!(palette.query(), "reade");
        palette.process(PaletteKey::Char('\n')); // control chars ignored
        assert_eq!(palette.query(), "reade");
    }

    #[test]
    fn enter_executes_the_highlighted_command_and_closes() {
        let mut palette = CommandPalette::opened();
        palette.set_query("settings");
        assert_eq!(
            palette.process(PaletteKey::Enter),
            PaletteAction::Execute(Command::OpenSettings)
        );
        assert!(!palette.is_open());
    }

    #[test]
    fn enter_with_no_match_does_nothing() {
        let mut palette = CommandPalette::opened();
        palette.set_query("zzzz");
        assert_eq!(palette.process(PaletteKey::Enter), PaletteAction::None);
        assert!(palette.is_open());
    }

    #[test]
    fn escape_closes_and_reports_close() {
        let mut palette = CommandPalette::opened();
        palette.set_query("something");
        assert_eq!(palette.process(PaletteKey::Escape), PaletteAction::Close);
        assert!(!palette.is_open());
        assert_eq!(palette.query(), "");
    }

    #[test]
    fn closed_palette_ignores_all_keys() {
        let mut palette = CommandPalette::new();
        assert_eq!(palette.process(PaletteKey::Char('r')), PaletteAction::None);
        assert_eq!(palette.process(PaletteKey::Enter), PaletteAction::None);
        assert_eq!(palette.process(PaletteKey::Escape), PaletteAction::None);
        assert_eq!(palette.query(), "");
    }

    #[test]
    fn palette_html_is_a_complete_engine_document() {
        let html = palette_html(&CommandPalette::opened());
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("id=\"palette\""));
        let page = gudea_browser::render_html_source(&html, 480).expect("palette renders");
        assert!(page.elements > 0);
        assert_eq!(page.canvas.width(), 480);
    }

    #[test]
    fn palette_html_lists_every_command_with_data_ids() {
        let html = palette_html(&CommandPalette::opened());
        for command in Command::all() {
            assert!(html.contains(command.label()));
            assert!(html.contains(&format!("data-command=\"{}\"", command_name(command))));
        }
    }

    #[test]
    fn palette_html_marks_the_highlighted_row() {
        let mut palette = CommandPalette::opened();
        let first = palette_html(&palette);
        assert!(first.contains("class=\"row selected\" data-command=\"new-tab\""));
        palette.process(PaletteKey::Down);
        let second = palette_html(&palette);
        assert!(second.contains("class=\"row selected\" data-command=\"close-tab\""));
        assert_ne!(first, second);
    }

    #[test]
    fn palette_html_shows_the_query_escaped_and_no_match_hint() {
        let mut palette = CommandPalette::opened();
        palette.set_query("<script>");
        let html = palette_html(&palette);
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("no matching commands"));

        palette.set_query("home");
        let html = palette_html(&palette);
        assert!(html.contains("data-command=\"navigate-home\""));
        assert!(!html.contains("no matching commands"));
    }
}
