//! Pointer mapping for the native window: physical window coordinates to
//! page CSS pixels, anchor lookup, and href resolution for link clicks.
//!
//! The frame texture is `chrome.width x (chrome.height + page.height)`,
//! stretched to the surface by a fullscreen triangle with no aspect
//! correction, and the page aspect is therefore the texture's lower band.
//! There is no scrolling: page CSS coordinates equal texture coordinates
//! below the chrome strip. Clicks activate links only — no hover, drag,
//! form widgets, JS click dispatch, or chrome/panel mouse handling.

use std::path::Path;

use gudea_browser::{hit_test, AnchorTarget, LayoutResult};

/// Map a physical window point to page CSS pixels.
///
/// Returns `None` outside the frame or inside the chrome band.
pub fn window_to_page(
    physical: (f64, f64),
    surface: (u32, u32),
    frame: (u32, u32),
    chrome_height: u32,
) -> Option<(f32, f32)> {
    if surface.0 == 0 || surface.1 == 0 || frame.0 == 0 || frame.1 == 0 {
        return None;
    }
    let tx = physical.0 * f64::from(frame.0) / f64::from(surface.0);
    let ty = physical.1 * f64::from(frame.1) / f64::from(surface.1);
    if !tx.is_finite() || !ty.is_finite() {
        return None;
    }
    if tx < 0.0
        || ty < f64::from(chrome_height)
        || tx >= f64::from(frame.0)
        || ty >= f64::from(frame.1)
    {
        return None;
    }
    Some((tx as f32, (ty - f64::from(chrome_height)) as f32))
}

/// The href of the nearest anchor at or above the hit point, if any.
pub fn anchor_at(
    layout: &LayoutResult,
    anchors: &[AnchorTarget],
    x: f32,
    y: f32,
) -> Option<String> {
    let path = hit_test(&layout.root, x, y)?;
    for node in path.nodes_rev() {
        if let Some(anchor) = anchors.iter().find(|a| a.node == node) {
            return Some(anchor.href.clone());
        }
    }
    None
}

/// Resolve an anchor `href` against the current page location.
///
/// Absolute http(s)/file URLs pass through; `about:welcome`/`about:settings`
/// pass through; fragment-only and non-navigable schemes (`javascript:`,
/// `data:`, `vbscript:`, `mailto:`, `tel:`) return `None`. Relative hrefs
/// resolve against http(s) bases via the network resolver and against file
/// bases by path joining.
pub fn resolve_href(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with('#')
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        return None;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")
    {
        return Some(href.to_string());
    }
    if lower == "about:welcome" || lower == "about:settings" {
        return Some(href.to_string());
    }
    if lower.starts_with("about:") {
        return None;
    }
    let base_lower = base.to_ascii_lowercase();
    if base_lower.starts_with("http://") || base_lower.starts_with("https://") {
        return gudea_network::fetch::resolve_location(base, href).ok();
    }
    if href.starts_with('/') {
        return Some(href.to_string());
    }
    match Path::new(base).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            Some(parent.join(href).to_string_lossy().into_owned())
        }
        _ => Some(href.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_point_scales_surface_to_frame_below_chrome() {
        // surface 800x600, frame 400x400, chrome 40: centre maps to (200, 160).
        let (x, y) = window_to_page((400.0, 300.0), (800, 600), (400, 400), 40).unwrap();
        assert!((x - 200.0).abs() < 0.01);
        assert!((y - 160.0).abs() < 0.01);
    }

    #[test]
    fn chrome_band_and_outside_map_to_none() {
        assert!(window_to_page((400.0, 10.0), (800, 600), (400, 400), 40).is_none());
        assert!(window_to_page((-1.0, 300.0), (800, 600), (400, 400), 40).is_none());
        assert!(window_to_page((900.0, 300.0), (800, 600), (400, 400), 40).is_none());
        assert!(window_to_page((400.0, 300.0), (0, 600), (400, 400), 40).is_none());
    }

    #[test]
    fn anchor_at_finds_rendered_anchor() {
        let page = gudea_browser::render_html_source(
            "<html><body><a href=\"https://example.test/x\">go</a></body></html>",
            800,
        )
        .expect("render should succeed");
        let layout = page.layout.expect("render retains layout");
        assert_eq!(page.anchors.len(), 1);
        // The link text starts at the top-left of the page.
        assert_eq!(
            anchor_at(&layout, &page.anchors, 4.0, 4.0).as_deref(),
            Some("https://example.test/x")
        );
        assert_eq!(anchor_at(&layout, &page.anchors, 700.0, 400.0), None);
    }

    #[test]
    fn resolve_href_classifies_schemes() {
        assert_eq!(
            resolve_href("https://example.test/a/", "https://other.test/").as_deref(),
            Some("https://other.test/")
        );
        assert_eq!(
            resolve_href("https://example.test/a/b.html", "c.html").as_deref(),
            Some("https://example.test/a/c.html")
        );
        assert_eq!(resolve_href("https://example.test/", "#frag"), None);
        assert_eq!(
            resolve_href("https://example.test/", "javascript:alert(1)"),
            None
        );
        assert_eq!(
            resolve_href("https://example.test/", "mailto:a@b.test"),
            None
        );
        assert_eq!(resolve_href("https://example.test/", ""), None);
        // `Path::parent`/`join` use the platform separator. On Windows the
        // backslashes in the base split into components and the href joins
        // under `C:\pages`; on Unix `C:\pages\index.html` is a single
        // component (no `/`), so `parent()` is empty and `resolve_href`
        // falls back to returning the href unchanged.
        #[cfg(windows)]
        assert_eq!(
            resolve_href("C:\\pages\\index.html", "next.html").as_deref(),
            Some("C:\\pages\\next.html")
        );
        #[cfg(not(windows))]
        assert_eq!(
            resolve_href("C:\\pages\\index.html", "next.html").as_deref(),
            Some("next.html")
        );
    }
}
