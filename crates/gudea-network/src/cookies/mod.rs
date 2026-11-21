//! RFC 6265 cookie engine: `Set-Cookie` parsing, storage, and cookie-string
//! generation.
//!
//! **Status: Implemented and tested** for the state-management model of
//! RFC 6265: attribute parsing with per-attribute error handling (§5.2),
//! storage (§5.3: domain/path defaulting, public-suffix check, persistent vs
//! session, expiry), retrieval and the §5.4 cookie ordering. The
//! `__Host-` / `__Secure-` name prefix rules follow RFC 6265bis §5.6.
//!
//! # Documented simplifications
//!
//! * The **public-suffix check** (§5.3 step 5) is simplified: a
//!   single-label domain (`com`, `net`, …) or one of the small built-in
//!   [`TWO_LABEL_SUFFIXES`] list counts as a public suffix. The full Public
//!   Suffix List is **Planned**.
//! * The cookie-date parser ([`date::parse_cookie_date`]) accepts the
//!   standard cookie-date shapes; the time zone token is ignored per
//!   §5.1.1.
//! * **Planned:** jar persistence to disk, `SameSite`/`HttpOnly`
//!   *enforcement* (both attributes are parsed and stored; enforcement
//!   belongs to the fetch/script policy layers).

pub mod date;
mod jar;

#[cfg(test)]
mod tests;

pub use jar::{CookieJar, StoreOutcome};

use std::time::{Duration, SystemTime};

/// The `SameSite` attribute of a cookie (parsed and stored; enforcement is
/// **Planned**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

/// A parsed `Set-Cookie` header value, before the §5.3 storage model
/// applies defaulting and validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetCookie {
    pub name: String,
    pub value: String,
    /// `Domain` attribute (one leading dot stripped); `None` when absent or
    /// ignored per §5.2.3.
    pub domain: Option<String>,
    /// `Path` attribute; `None` when absent or not `/`-rooted (§5.2.4).
    pub path: Option<String>,
    /// `Expires` attribute when it parsed as a valid cookie-date.
    pub expires: Option<SystemTime>,
    /// `Max-Age` in seconds (may be ≤ 0, meaning "expire now").
    pub max_age: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<SameSite>,
}

/// A stored cookie after the RFC 6265 §5.3 storage model has run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Cookie-domain without leading dot.
    pub domain: String,
    /// Host-only flag (§5.3): `true` when no `Domain` attribute was given.
    pub host_only: bool,
    pub path: String,
    /// Persistent flag (§5.3): `true` when `Max-Age` or `Expires` was given.
    pub persistent: bool,
    /// Absolute expiry; `None` for session cookies.
    pub expires_at: Option<SystemTime>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<SameSite>,
    pub creation_time: SystemTime,
    pub last_access_time: SystemTime,
}

/// Typed errors from `Set-Cookie` parsing and cookie storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieError {
    /// The `Set-Cookie` string had no `=` in its name-value pair; per
    /// RFC 6265 §5.2 the whole string is ignored.
    NoNameValue,
    /// The `Domain` attribute does not domain-match the request host
    /// (§5.3 step 6) — the cookie is rejected.
    DomainMismatch,
    /// The `Domain` attribute is a public suffix and not identical to the
    /// request host (§5.3 step 5, simplified check).
    PublicSuffixDomain,
    /// A `__Host-` / `__Secure-` name prefix rule (RFC 6265bis §5.6) was
    /// violated — the cookie is rejected.
    InvalidPrefix { name: String },
}

impl std::fmt::Display for CookieError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CookieError::NoNameValue => write!(f, "Set-Cookie without a name=value pair"),
            CookieError::DomainMismatch => write!(f, "cookie Domain does not match request host"),
            CookieError::PublicSuffixDomain => write!(f, "cookie Domain is a public suffix"),
            CookieError::InvalidPrefix { name } => {
                write!(f, "cookie name {name:?} violates its name-prefix rules")
            }
        }
    }
}

impl std::error::Error for CookieError {}

/// Small built-in two-label public suffixes (**simplification** — the full
/// Public Suffix List is **Planned**).
pub const TWO_LABEL_SUFFIXES: [&str; 7] = [
    "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "co.jp",
];

/// Simplified public-suffix predicate: single-label domains and the
/// [`TWO_LABEL_SUFFIXES`] list count as public suffixes.
pub fn is_public_suffix(domain: &str) -> bool {
    let domain = domain.trim_end_matches('.');
    if !domain.contains('.') {
        return !domain.is_empty();
    }
    TWO_LABEL_SUFFIXES
        .iter()
        .any(|s| domain.eq_ignore_ascii_case(s))
}

/// RFC 6265 §5.1.3 `domain-matches`: identical (case-insensitive), or the
/// domain is a dot-separated suffix of a host-name string (never for IP
/// literals).
pub fn domain_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    let domain = domain.trim_end_matches('.');
    if host.is_empty() || domain.is_empty() {
        return false;
    }
    if host.eq_ignore_ascii_case(domain) {
        return true;
    }
    if is_ip_literal(host) {
        return false; // §5.1.3: the string must be a host name, not an IP
    }
    if domain.len() >= host.len() {
        return false;
    }
    let split = host.len() - domain.len();
    host.as_bytes()[split - 1] == b'.'
        && host[split..].eq_ignore_ascii_case(domain)
}

/// RFC 6265 §5.1.4 `path-matches`.
pub fn path_matches(request_path: &str, cookie_path: &str) -> bool {
    if request_path == cookie_path {
        return true;
    }
    if !request_path.starts_with(cookie_path) {
        return false;
    }
    if cookie_path.ends_with('/') {
        return true;
    }
    request_path
        .as_bytes()
        .get(cookie_path.len())
        .is_some_and(|&b| b == b'/')
}

/// RFC 6265 §5.1.4 `default-path` algorithm.
pub fn default_path(request_path: &str) -> String {
    if request_path.is_empty() || !request_path.starts_with('/') {
        return "/".to_string();
    }
    match request_path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => request_path[..i].to_string(),
    }
}

/// True for IPv4/IPv6 literals (simplified shape check).
fn is_ip_literal(host: &str) -> bool {
    if host.contains(':') {
        return true; // IPv6 (possibly bracketed)
    }
    let mut parts = host.split('.');
    let mut count = 0;
    for part in parts.by_ref() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) || part.len() > 3 {
            return false;
        }
        count += 1;
    }
    count == 4
}

/// Parse one `Set-Cookie` header value per RFC 6265 §5.2.
///
/// Attribute errors are handled exactly as the RFC specifies: unknown
/// attributes are ignored, an unparseable `Expires` is ignored, an invalid
/// `Max-Age` is ignored, an empty `Domain` is ignored, and a `Path` that
/// does not start with `/` is ignored. A missing `=` in the name-value pair
/// yields [`CookieError::NoNameValue`] ("ignore the set-cookie-string").
pub fn parse_set_cookie(input: &str) -> Result<SetCookie, CookieError> {
    let mut parts = input.split(';');
    let name_value = parts.next().unwrap_or("").trim();
    let (name, value) = match name_value.split_once('=') {
        Some((n, v)) => (n.trim(), v.trim()),
        None => return Err(CookieError::NoNameValue),
    };
    let mut cookie = SetCookie {
        name: name.to_string(),
        value: value.to_string(),
        domain: None,
        path: None,
        expires: None,
        max_age: None,
        secure: false,
        http_only: false,
        same_site: None,
    };
    for part in parts {
        let (attr_name, attr_value) = match part.split_once('=') {
            Some((n, v)) => (n.trim(), v.trim()),
            None => (part.trim(), ""),
        };
        if attr_name.eq_ignore_ascii_case("domain") {
            // §5.2.3: strip exactly one leading '.'; empty values ignored.
            let d = attr_value.strip_prefix('.').unwrap_or(attr_value);
            if !d.is_empty() {
                cookie.domain = Some(d.to_string());
            }
        } else if attr_name.eq_ignore_ascii_case("path") {
            if attr_value.starts_with('/') {
                cookie.path = Some(attr_value.to_string());
            }
        } else if attr_name.eq_ignore_ascii_case("expires") {
            // §5.2.2: unparseable dates are ignored (not an error).
            cookie.expires = date::parse_cookie_date(attr_value);
        } else if attr_name.eq_ignore_ascii_case("max-age") {
            if let Some(secs) = parse_max_age(attr_value) {
                cookie.max_age = Some(secs);
            }
        } else if attr_name.eq_ignore_ascii_case("secure") {
            cookie.secure = true;
        } else if attr_name.eq_ignore_ascii_case("httponly") {
            cookie.http_only = true;
        } else if attr_name.eq_ignore_ascii_case("samesite") {
            cookie.same_site = if attr_value.eq_ignore_ascii_case("strict") {
                Some(SameSite::Strict)
            } else if attr_value.eq_ignore_ascii_case("lax") {
                Some(SameSite::Lax)
            } else if attr_value.eq_ignore_ascii_case("none") {
                Some(SameSite::None)
            } else {
                None // unknown values ignored
            };
        }
        // unknown attributes are ignored per §5.2
    }
    Ok(cookie)
}

/// `Max-Age` parsing per §5.2.2: first character must be a digit or `-`,
/// the rest must be digits; anything else is ignored (`None`).
fn parse_max_age(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if !(bytes[0].is_ascii_digit() || bytes[0] == b'-') {
        return None;
    }
    if !bytes[1..].iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// Compute the cookie expiry at creation time per §5.3 step 3: `Max-Age`
/// beats `Expires`; neither means a session cookie.
pub(crate) fn expiry_at(
    set: &SetCookie,
    now: SystemTime,
) -> (bool, Option<SystemTime>) {
    if let Some(max_age) = set.max_age {
        if max_age <= 0 {
            // Already expired at creation: the storage model treats this as
            // deletion ("Max-Age beats Expires").
            return (true, Some(now));
        }
        return (true, Some(now + Duration::from_secs(max_age as u64)));
    }
    if let Some(expires) = set.expires {
        return (true, Some(expires));
    }
    (false, None)
}
