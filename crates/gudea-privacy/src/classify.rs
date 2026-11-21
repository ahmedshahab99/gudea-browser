//! Request classification: resource types, host parsing, third-party
//! determination, and resource-type inference.
//!
//! # Status
//!
//! * Resource-type keywords and URL/`Accept`-based inference — **Implemented
//!   and tested** (inference is a heuristic; see below).
//! * Host parsing — **Implemented and tested**.
//! * Third-party determination — **Implemented but not fully tested**: it uses
//!   a *registrable-domain approximation* (the last two labels of the host),
//!   **not** the full Public Suffix List. See [`registrable_domain`].
//!
//! # Registrable-domain approximation (documented simplification)
//!
//! The true registrable domain is "public suffix + 1 label" per the Public
//! Suffix List (PSL). GUDEA has no PSL data yet (adding one is **Planned**),
//! so this module approximates the public suffix as the *last label* of the
//! host and takes the last two labels as the registrable domain:
//!
//! * `ads.doubleclick.net` → `doubleclick.net` (correct).
//! * `sub.example.com` → `example.com` (correct).
//! * `example.co.uk` → `co.uk` (**wrong**: the real registrable domain is
//!   `example.co.uk`, since `co.uk` is a public suffix). Multi-label public
//!   suffixes (`co.uk`, `com.au`, `github.io`, …) are therefore classified
//!   incorrectly; sibling sites under such suffixes look first-party. This
//!   is a known, accepted limitation for this milestone.

use std::fmt;

/// The kind of resource a network request is fetching.
///
/// The variants match the option keywords supported by the rule parser
/// (`crate::rules`). `Other` is the fallback for anything unclassified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceType {
    Script,
    Image,
    Stylesheet,
    Xhr,
    Fetch,
    Document,
    Subdocument,
    Font,
    Media,
    Websocket,
    Other,
}

impl ResourceType {
    /// The canonical rule-option keyword for this type (`"script"`, …).
    pub fn keyword(self) -> &'static str {
        match self {
            ResourceType::Script => "script",
            ResourceType::Image => "image",
            ResourceType::Stylesheet => "stylesheet",
            ResourceType::Xhr => "xhr",
            ResourceType::Fetch => "fetch",
            ResourceType::Document => "document",
            ResourceType::Subdocument => "subdocument",
            ResourceType::Font => "font",
            ResourceType::Media => "media",
            ResourceType::Websocket => "websocket",
            ResourceType::Other => "other",
        }
    }

    /// Parse a rule-option keyword into a resource type.
    ///
    /// Accepts `xmlhttprequest` as an alias for [`ResourceType::Xhr`]
    /// (the classic adblock spelling). Returns `None` for unknown keywords.
    pub fn from_keyword(s: &str) -> Option<ResourceType> {
        match s {
            "script" => Some(ResourceType::Script),
            "image" => Some(ResourceType::Image),
            "stylesheet" => Some(ResourceType::Stylesheet),
            "xhr" | "xmlhttprequest" => Some(ResourceType::Xhr),
            "fetch" => Some(ResourceType::Fetch),
            "document" => Some(ResourceType::Document),
            "subdocument" => Some(ResourceType::Subdocument),
            "font" => Some(ResourceType::Font),
            "media" => Some(ResourceType::Media),
            "websocket" => Some(ResourceType::Websocket),
            "other" => Some(ResourceType::Other),
            _ => None,
        }
    }
}

impl fmt::Display for ResourceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.keyword())
    }
}

/// Extract the host (authority minus userinfo and port) from a URL.
///
/// Handles `scheme://host[:port]/path`, scheme-less `host/path`, and
/// bracketed IPv6 literals (`http://[::1]:8080/` → `[::1]`). Returns `None`
/// for an empty host. The host is returned as-is; comparisons elsewhere in
/// this crate are ASCII case-insensitive (host names are case-insensitive).
pub fn parse_host(url: &str) -> Option<&str> {
    let after_scheme = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    let authority = match after_scheme.find(['/', '?', '#']) {
        Some(i) => &after_scheme[..i],
        None => after_scheme,
    };
    // Strip userinfo (`user:pass@`).
    let authority = match authority.rfind('@') {
        Some(i) => &authority[i + 1..],
        None => authority,
    };
    if authority.starts_with('[') {
        // IPv6 literal: keep up to and including ']'.
        return authority.find(']').map(|i| &authority[..=i]);
    }
    let host = match authority.find(':') {
        Some(i) => &authority[..i],
        None => authority,
    };
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Approximate the registrable domain of `host` as its last two labels.
///
/// **Documented simplification** — this is *not* PSL-based; see the module
/// docs for the exact limitations (`co.uk` and friends are misclassified).
/// Hosts with fewer than two labels are returned unchanged.
pub fn registrable_domain(host: &str) -> &str {
    let mut last_dot: Option<usize> = None;
    let mut prev_dot: Option<usize> = None;
    for (i, b) in host.as_bytes().iter().enumerate() {
        if *b == b'.' {
            prev_dot = last_dot;
            last_dot = Some(i);
        }
    }
    match prev_dot {
        Some(i) => &host[i + 1..],
        None => host,
    }
}

/// Is `request_host` third-party with respect to `page_host`?
///
/// Compares approximate registrable domains ([`registrable_domain`]),
/// ASCII case-insensitively. An empty/unknown host on either side is treated
/// as third-party (the conservative choice for a blocker: it blocks more).
pub fn is_third_party(request_host: &str, page_host: &str) -> bool {
    if request_host.is_empty() || page_host.is_empty() {
        return true;
    }
    let a = registrable_domain(request_host).to_ascii_lowercase();
    let b = registrable_domain(page_host).to_ascii_lowercase();
    a != b
}

/// Infer a [`ResourceType`] from the URL path extension and, failing that,
/// an `Accept` header hint. Returns [`ResourceType::Other`] when neither
/// provides evidence.
///
/// This is a *heuristic helper* for callers that lack an authoritative type
/// (e.g. offline analysis); the network stack assigns the real type when it
/// initiates a request. Extension match wins over the `Accept` hint because
/// hints are frequently generic (`*/*`).
pub fn infer_resource_type(url: &str, accept_hint: Option<&str>) -> ResourceType {
    if let Some(ext) = path_extension(url) {
        let t = match ext.as_str() {
            "js" | "mjs" => Some(ResourceType::Script),
            "css" => Some(ResourceType::Stylesheet),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" | "bmp" | "apng" => {
                Some(ResourceType::Image)
            }
            "woff" | "woff2" | "ttf" | "otf" | "eot" => Some(ResourceType::Font),
            "mp4" | "webm" | "ogv" | "mp3" | "ogg" | "wav" | "m4s" | "m3u8" | "mpd" => {
                Some(ResourceType::Media)
            }
            "html" | "htm" => Some(ResourceType::Document),
            _ => None,
        };
        if let Some(t) = t {
            return t;
        }
    }
    if let Some(accept) = accept_hint {
        let a = accept.to_ascii_lowercase();
        if a.contains("text/html") || a.contains("application/xhtml") {
            return ResourceType::Document;
        }
        if a.contains("text/css") {
            return ResourceType::Stylesheet;
        }
        if a.contains("javascript") {
            return ResourceType::Script;
        }
        if a.contains("image/") {
            return ResourceType::Image;
        }
        if a.contains("font/") || a.contains("application/font") || a.contains("x-font") {
            return ResourceType::Font;
        }
        if a.contains("video/") || a.contains("audio/") {
            return ResourceType::Media;
        }
    }
    ResourceType::Other
}

/// Lower-cased file extension of the URL path (before `?` / `#`), if any.
fn path_extension(url: &str) -> Option<String> {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let path = &url[..end];
    let slash = path.rfind('/')?;
    let file = &path[slash + 1..];
    let dot = file.rfind('.')?;
    let ext = &file[dot + 1..];
    if ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_host_extracts_host() {
        assert_eq!(parse_host("http://example.com/a?b#c"), Some("example.com"));
        assert_eq!(
            parse_host("https://example.com:8443/x"),
            Some("example.com")
        );
        assert_eq!(
            parse_host("http://user:pw@sub.example.com/"),
            Some("sub.example.com")
        );
        assert_eq!(parse_host("example.com/path"), Some("example.com"));
        assert_eq!(parse_host("http://[::1]:8080/"), Some("[::1]"));
        assert_eq!(parse_host("http:///path"), None);
    }

    #[test]
    fn registrable_domain_takes_last_two_labels() {
        assert_eq!(registrable_domain("ads.doubleclick.net"), "doubleclick.net");
        assert_eq!(registrable_domain("sub.example.com"), "example.com");
        assert_eq!(registrable_domain("example.com"), "example.com");
        assert_eq!(registrable_domain("localhost"), "localhost");
        // Documented simplification: multi-label public suffixes are wrong.
        assert_eq!(registrable_domain("example.co.uk"), "co.uk");
    }

    #[test]
    fn third_party_classification() {
        assert!(!is_third_party("example.com", "www.example.com"));
        assert!(!is_third_party("cdn.example.com", "example.com"));
        assert!(is_third_party("tracker.net", "example.com"));
        assert!(!is_third_party("EXAMPLE.com", "example.COM"));
        // Conservative: unknown host counts as third-party.
        assert!(is_third_party("", "example.com"));
    }

    #[test]
    fn infer_type_from_extension() {
        assert_eq!(
            infer_resource_type("https://a/x/app.js", None),
            ResourceType::Script
        );
        assert_eq!(
            infer_resource_type("https://a/x/site.css?v=1", None),
            ResourceType::Stylesheet
        );
        assert_eq!(
            infer_resource_type("https://a/x/logo.PNG", None),
            ResourceType::Image
        );
        assert_eq!(
            infer_resource_type("https://a/f.woff2", None),
            ResourceType::Font
        );
        assert_eq!(
            infer_resource_type("https://a/v.mp4", None),
            ResourceType::Media
        );
        assert_eq!(
            infer_resource_type("https://a/page.html", None),
            ResourceType::Document
        );
    }

    #[test]
    fn infer_type_from_accept_hint() {
        assert_eq!(
            infer_resource_type("https://a/x", Some("text/css")),
            ResourceType::Stylesheet
        );
        assert_eq!(
            infer_resource_type("https://a/x", Some("image/webp,*/*")),
            ResourceType::Image
        );
        assert_eq!(
            infer_resource_type("https://a/x", Some("*/*")),
            ResourceType::Other
        );
        assert_eq!(
            infer_resource_type("https://a/x.tar.gz", None),
            ResourceType::Other
        );
    }

    #[test]
    fn keyword_round_trip() {
        assert_eq!(
            ResourceType::from_keyword("xmlhttprequest"),
            Some(ResourceType::Xhr)
        );
        assert_eq!(ResourceType::from_keyword("xhr"), Some(ResourceType::Xhr));
        assert_eq!(ResourceType::from_keyword("nope"), None);
        assert_eq!(ResourceType::Websocket.keyword(), "websocket");
    }
}
