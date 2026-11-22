//! Keyboard precedence between the DevTools overlay, the history/bookmarks/
//! downloads panels, the command palette and the address bar.
//!
//! This is a pure routing table: no window, GPU or winit types are involved,
//! so the precedence rule is directly unit-testable. The overlays are mutually
//! exclusive — opening one closes the others — which makes the rule
//! unambiguous:
//!
//! **DevTools > panels > command palette > address bar**
//!
//! Concretely, while DevTools owns input it swallows ordinary keys; only the
//! dedicated overlay-switch chords (`Ctrl+K`, `Ctrl+H`, `Ctrl+B`, `Ctrl+J`)
//! move focus to another overlay. Panels swallow ordinary keys the same way,
//! but additionally accept `Tab`/`Up`/`Down`/`Enter`/`Escape`. `F12` always
//! returns to DevTools and `Ctrl+K` always returns to the palette.

use crate::navigation::InputKey;
use crate::panels::PanelKind;

/// Which keyboard consumer currently owns input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayFocus {
    /// Neither overlay is open; keys edit the address buffer / drive the page.
    Page,
    /// Ctrl+K command palette is open.
    Palette,
    /// A history/bookmarks/downloads panel is open.
    Panels,
    /// F12 DevTools overlay is open.
    DevTools,
}

/// Where a key should be delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRoute {
    /// Deliver to the DevTools state machine (including F12/Escape to close).
    DevTools(InputKey),
    /// Deliver to the command palette state machine.
    Palette(InputKey),
    /// Deliver to the history/bookmarks/downloads panel state machine.
    Panels(InputKey),
    /// Deliver to the address buffer / normal page bindings.
    Address(InputKey),
    /// Close the palette (if any) and open DevTools for the active tab.
    OpenDevTools,
    /// Close DevTools (if any) and open the command palette.
    OpenPalette,
    /// Close the other overlays and open/toggle one of the three panels.
    OpenPanel(PanelKind),
}

/// Resolves precedence for one key (see the module docs for the full rule).
///
/// The three "open overlay" chords are always global switches; every other key
/// is delivered to the single overlay that currently owns input, or to the
/// address bar when no overlay is open.
pub fn route_key(focus: OverlayFocus, key: InputKey) -> KeyRoute {
    if let Some(kind) = panel_chord(&key) {
        return KeyRoute::OpenPanel(kind);
    }
    match focus {
        OverlayFocus::DevTools => match key {
            InputKey::OpenPalette => KeyRoute::OpenPalette,
            other => KeyRoute::DevTools(other),
        },
        OverlayFocus::Panels => match key {
            InputKey::OpenPalette => KeyRoute::OpenPalette,
            InputKey::ToggleDevTools => KeyRoute::OpenDevTools,
            other => KeyRoute::Panels(other),
        },
        OverlayFocus::Palette => match key {
            InputKey::ToggleDevTools => KeyRoute::OpenDevTools,
            other => KeyRoute::Palette(other),
        },
        OverlayFocus::Page => match key {
            InputKey::ToggleDevTools => KeyRoute::OpenDevTools,
            InputKey::OpenPalette => KeyRoute::OpenPalette,
            other => KeyRoute::Address(other),
        },
    }
}

/// Maps Ctrl+H/Ctrl+B/Ctrl+J to a panel. Kept separate so the switch chords
/// are checked before per-focus consumption.
fn panel_chord(key: &InputKey) -> Option<PanelKind> {
    match key {
        InputKey::OpenHistory => Some(PanelKind::History),
        InputKey::OpenBookmarks => Some(PanelKind::Bookmarks),
        InputKey::OpenDownloads => Some(PanelKind::Downloads),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_keys() -> Vec<InputKey> {
        vec![
            InputKey::Char('a'),
            InputKey::Backspace,
            InputKey::Enter,
            InputKey::Escape,
            InputKey::Reload,
            InputKey::NextTab,
            InputKey::TabNumber(1),
            InputKey::ToggleReader,
            InputKey::OpenPalette,
            InputKey::Up,
            InputKey::Down,
            InputKey::ClearBrowsingData,
            InputKey::Tab,
            InputKey::ToggleDevTools,
            InputKey::OpenHistory,
            InputKey::OpenBookmarks,
            InputKey::OpenDownloads,
            InputKey::Other,
        ]
    }

    fn is_panel_chord(key: &InputKey) -> bool {
        matches!(
            key,
            InputKey::OpenHistory | InputKey::OpenBookmarks | InputKey::OpenDownloads
        )
    }

    #[test]
    fn page_mode_f12_opens_devtools_and_ctrl_k_opens_palette() {
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::ToggleDevTools),
            KeyRoute::OpenDevTools
        );
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::OpenPalette),
            KeyRoute::OpenPalette
        );
    }

    #[test]
    fn page_mode_keeps_every_existing_binding() {
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::Char('x')),
            KeyRoute::Address(InputKey::Char('x'))
        );
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::Reload),
            KeyRoute::Address(InputKey::Reload)
        );
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::Tab),
            KeyRoute::Address(InputKey::Tab)
        );
    }

    #[test]
    fn devtools_consumes_printable_and_navigation_keys() {
        for key in [
            InputKey::Char('a'),
            InputKey::Backspace,
            InputKey::Enter,
            InputKey::Reload,
            InputKey::NextTab,
            InputKey::ToggleReader,
            InputKey::TabNumber(2),
            InputKey::ClearBrowsingData,
        ] {
            assert_eq!(
                route_key(OverlayFocus::DevTools, key.clone()),
                KeyRoute::DevTools(key),
                "DevTools must swallow keys while open"
            );
        }
    }

    #[test]
    fn devtools_receives_its_own_bindings() {
        for key in [
            InputKey::Tab,
            InputKey::Up,
            InputKey::Down,
            InputKey::Escape,
            InputKey::ToggleDevTools,
        ] {
            assert_eq!(
                route_key(OverlayFocus::DevTools, key.clone()),
                KeyRoute::DevTools(key)
            );
        }
    }

    #[test]
    fn ctrl_k_from_devtools_switches_to_the_palette() {
        assert_eq!(
            route_key(OverlayFocus::DevTools, InputKey::OpenPalette),
            KeyRoute::OpenPalette
        );
    }

    #[test]
    fn palette_swallows_keys_other_than_f12_and_panel_chords() {
        for key in all_keys() {
            if key == InputKey::ToggleDevTools || is_panel_chord(&key) {
                continue;
            }
            assert_eq!(
                route_key(OverlayFocus::Palette, key.clone()),
                KeyRoute::Palette(key)
            );
        }
    }

    #[test]
    fn f12_from_palette_switches_to_devtools() {
        assert_eq!(
            route_key(OverlayFocus::Palette, InputKey::ToggleDevTools),
            KeyRoute::OpenDevTools
        );
    }

    #[test]
    fn routing_is_total_for_every_focus_and_key() {
        // A match that forgot a variant would make this loop panic or leave a
        // key unrouted; every combination must produce exactly one route.
        for focus in [
            OverlayFocus::Page,
            OverlayFocus::Palette,
            OverlayFocus::Panels,
            OverlayFocus::DevTools,
        ] {
            for key in all_keys() {
                let route = route_key(focus, key);
                assert!(matches!(
                    route,
                    KeyRoute::DevTools(_)
                        | KeyRoute::Palette(_)
                        | KeyRoute::Panels(_)
                        | KeyRoute::Address(_)
                        | KeyRoute::OpenDevTools
                        | KeyRoute::OpenPalette
                        | KeyRoute::OpenPanel(_)
                ));
            }
        }
    }

    #[test]
    fn page_mode_panel_chords_open_the_three_panels() {
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::OpenHistory),
            KeyRoute::OpenPanel(PanelKind::History)
        );
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::OpenBookmarks),
            KeyRoute::OpenPanel(PanelKind::Bookmarks)
        );
        assert_eq!(
            route_key(OverlayFocus::Page, InputKey::OpenDownloads),
            KeyRoute::OpenPanel(PanelKind::Downloads)
        );
    }

    #[test]
    fn panel_chords_are_global_switches_from_every_focus() {
        for focus in [
            OverlayFocus::Page,
            OverlayFocus::Palette,
            OverlayFocus::Panels,
            OverlayFocus::DevTools,
        ] {
            for (key, kind) in [
                (InputKey::OpenHistory, PanelKind::History),
                (InputKey::OpenBookmarks, PanelKind::Bookmarks),
                (InputKey::OpenDownloads, PanelKind::Downloads),
            ] {
                assert_eq!(
                    route_key(focus, key),
                    KeyRoute::OpenPanel(kind),
                    "panel chords must win over any focus"
                );
            }
        }
    }

    #[test]
    fn panels_receive_navigation_keys_and_swallow_ordinary_ones() {
        for key in [
            InputKey::Tab,
            InputKey::Up,
            InputKey::Down,
            InputKey::Enter,
            InputKey::Escape,
            InputKey::Char('a'),
            InputKey::Reload,
        ] {
            assert_eq!(
                route_key(OverlayFocus::Panels, key.clone()),
                KeyRoute::Panels(key)
            );
        }
    }

    #[test]
    fn overlay_switch_keys_win_while_panels_are_open() {
        assert_eq!(
            route_key(OverlayFocus::Panels, InputKey::ToggleDevTools),
            KeyRoute::OpenDevTools
        );
        assert_eq!(
            route_key(OverlayFocus::Panels, InputKey::OpenPalette),
            KeyRoute::OpenPalette
        );
    }

    #[test]
    fn devtools_swallows_panel_navigation_keys() {
        for key in [InputKey::Tab, InputKey::Up, InputKey::Down, InputKey::Enter] {
            assert_eq!(
                route_key(OverlayFocus::DevTools, key.clone()),
                KeyRoute::DevTools(key)
            );
        }
    }
}
