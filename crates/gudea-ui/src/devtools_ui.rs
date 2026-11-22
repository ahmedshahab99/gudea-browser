//! Keyboard precedence between the DevTools overlay, the command palette and
//! the address bar.
//!
//! This is a pure routing table: no window, GPU or winit types are involved,
//! so the precedence rule is directly unit-testable. The two overlays are
//! mutually exclusive — opening one closes the other — which makes the rule
//! unambiguous: **DevTools > command palette > address bar**.

use crate::navigation::InputKey;

/// Which keyboard consumer currently owns input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayFocus {
    /// Neither overlay is open; keys edit the address buffer / drive the page.
    Page,
    /// Ctrl+K command palette is open.
    Palette,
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
    /// Deliver to the address buffer / normal page bindings.
    Address(InputKey),
    /// Close the palette (if any) and open DevTools for the active tab.
    OpenDevTools,
    /// Close DevTools (if any) and open the command palette.
    OpenPalette,
}

/// Resolves precedence for one key.
///
/// * With DevTools open it consumes every key except Ctrl+K, which switches
///   directly to the palette. F12 is delivered to DevTools so it closes.
/// * With the palette open, F12 switches to DevTools; everything else (including
///   a second Ctrl+K) stays with the palette.
/// * With no overlay, F12 opens DevTools, Ctrl+K opens the palette, and all
///   other keys keep their existing address-bar/page bindings.
pub fn route_key(focus: OverlayFocus, key: InputKey) -> KeyRoute {
    match focus {
        OverlayFocus::DevTools => match key {
            InputKey::OpenPalette => KeyRoute::OpenPalette,
            other => KeyRoute::DevTools(other),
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
            InputKey::Other,
        ]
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
    fn palette_swallows_keys_other_than_f12() {
        for key in all_keys() {
            if key == InputKey::ToggleDevTools {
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
        // key unrouted; every combination must produce one of five routes.
        for focus in [
            OverlayFocus::Page,
            OverlayFocus::Palette,
            OverlayFocus::DevTools,
        ] {
            for key in all_keys() {
                let route = route_key(focus, key);
                assert!(matches!(
                    route,
                    KeyRoute::DevTools(_)
                        | KeyRoute::Palette(_)
                        | KeyRoute::Address(_)
                        | KeyRoute::OpenDevTools
                        | KeyRoute::OpenPalette
                ));
            }
        }
    }
}
