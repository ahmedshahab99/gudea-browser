//! Origin and site model used for isolation and "same site" decisions.
//!
//! An [`Origin`] here is the classic **tuple origin**: a triple of
//! `(scheme, host, port)`. The port stored is the *effective* port — an
//! explicit port if one was present, otherwise the scheme's default port (see
//! [`default_port`]). Canonicalization lowercases the scheme and host, strips
//! DNS root dots from the host, and removes IPv6 brackets.
//!
//! ## Honest scope
//!
//! * This is **not** a full URL parser. Only enough of the URL is read to
//!   extract the origin; paths, queries and fragments are ignored by design.
//!   User information in the authority is ignored (it is not part of an
//!   origin).
//! * URLs without an authority (`data:`, `about:`, `javascript:`, `file:`,
//!   `blob:`) do not have a tuple origin here. [`Origin::parse`] returns
//!   [`OriginError::MissingAuthority`] for them. Opaque origins are therefore
//!   **out of scope**.
//! * [`registrable_domain`] is a **heuristic**, not the Public Suffix List:
//!   it uses the last two DNS labels, with a small built-in list of common
//!   two-label suffixes (`co.uk`, `com.au`, …). It is adequate for tests and
//!   isolation experiments but is explicitly **not** PSL-accurate. See the
//!   function documentation for the exact algorithm.
//! * [`same_site`] is a **schemeful** approximation (scheme + registrable
//!   domain), chosen for isolation decisions. Cookie-style "schemeless site"
//!   semantics are out of scope.
//! * Internationalized domain names are not converted to/from punycode;
//!   hosts are treated as already-canonical ASCII strings.
//! * IPv4 and IPv6 literals are recognized by simple syntactic checks and
//!   treated as their own registrable domain.

use std::fmt;
use std::str::FromStr;

/// A tuple origin: `(scheme, host, effective port)`.
///
/// Construct with [`Origin::new`] or parse with [`Origin::parse`] /
/// [`Origin::from_str`] so that all invariants (lowercasing, trailing-dot
/// removal, default-port resolution) are applied.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// Builds a canonical origin from explicit parts.
    ///
    /// `scheme` and `host` are lowercased; trailing dots are stripped from
    /// `host`. If `port` is `None`, the scheme's default port (if any) is
    /// used. An explicit port equal to the default is kept as-is, so equality
    /// is unaffected.
    pub fn new(scheme: &str, host: &str, port: Option<u16>) -> Result<Self, OriginError> {
        let scheme = scheme.trim().to_ascii_lowercase();
        if !valid_scheme(&scheme) {
            return Err(OriginError::InvalidScheme(scheme));
        }
        let host = canonicalize_host(host)?;
        let port = port.or_else(|| default_port(&scheme));
        Ok(Self { scheme, host, port })
    }

    /// Parses the origin of a hierarchical URL such as
    /// `https://user@example.com:8443/path?q=1#f`.
    ///
    /// The scheme delimiter must be `://`; user info is ignored; the host and
    /// port are taken from the authority before the first `/`, `?` or `#`.
    /// Bracketed IPv6 hosts are supported. URLs without an authority produce
    /// [`OriginError::MissingAuthority`].
    pub fn parse(url: &str) -> Result<Self, OriginError> {
        let url = url.trim();
        let (scheme, rest) = url.split_once("://").ok_or(OriginError::MissingAuthority)?;
        let scheme = scheme.to_ascii_lowercase();
        if !valid_scheme(&scheme) {
            return Err(OriginError::InvalidScheme(scheme));
        }
        let authority_end = rest
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        // User info is not part of an origin; everything up to the last '@'
        // is discarded.
        let hostport = match authority.rfind('@') {
            Some(i) => &authority[i + 1..],
            None => authority,
        };
        let (host, port) = split_host_port(hostport)?;
        Self::new(&scheme, host, port)
    }

    /// The canonical lowercase scheme (e.g. `https`).
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// The canonical lowercase host (no trailing dot, no IPv6 brackets).
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The effective port: explicit or the scheme's default port. `None` when
    /// the scheme has no known default and no port was supplied.
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// Whether this origin is same-origin with `other` (exact tuple match).
    pub fn same_origin(&self, other: &Origin) -> bool {
        same_origin(self, other)
    }

    /// Whether this origin is same-site with `other` using the schemeful,
    /// registrable-domain heuristic.
    pub fn same_site(&self, other: &Origin) -> bool {
        same_site(self, other)
    }

    /// A stable string key for the schemeful site (scheme + registrable
    /// domain). Ports are intentionally excluded: this key groups *sites*,
    /// not origins. Use [`Origin::origin_key`] when the port matters.
    pub fn site_key(&self) -> String {
        site_key(self)
    }

    /// A stable, unambiguous string for the full origin tuple. The default
    /// port is omitted from the string, so `https://example.com` and
    /// `https://example.com:443` produce the same key.
    pub fn origin_key(&self) -> String {
        let mut key = format!("{}://{}", self.scheme, self.host);
        if let Some(port) = self.port {
            if default_port(&self.scheme) != Some(port) {
                key.push_str(&format!(":{}", port));
            }
        }
        key
    }
}

impl FromStr for Origin {
    type Err = OriginError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Origin::parse(s)
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.origin_key())
    }
}

/// Exact tuple-origin comparison: scheme, host and effective port must match.
pub fn same_origin(a: &Origin, b: &Origin) -> bool {
    a.scheme == b.scheme && a.host == b.host && a.port == b.port
}

/// Schemeful same-site comparison: equal scheme and equal (heuristic)
/// registrable domain.
///
/// See [`registrable_domain`] for the documented heuristic and its limits.
pub fn same_site(a: &Origin, b: &Origin) -> bool {
    a.scheme == b.scheme && registrable_domain(&a.host) == registrable_domain(&b.host)
}

/// Schemeful site key: `scheme://registrable-domain`, with no port.
///
/// Intended for coarse isolation grouping. Ports and subdomains are dropped
/// by design.
pub fn site_key(origin: &Origin) -> String {
    format!("{}://{}", origin.scheme, registrable_domain(&origin.host))
}

/// Common multi-label suffixes used by the registrable-domain heuristic.
///
/// This is deliberately a **small built-in list**, not the Public Suffix
/// List. Adding entries here does not make the heuristic PSL-complete.
const MULTI_LABEL_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "org.au", "co.nz", "co.jp", "com.br",
    "com.cn", "co.in", "co.kr", "com.mx", "co.za",
];

/// Returns a heuristic "registrable domain" (eTLD+1 approximation) for a host.
///
/// Algorithm, exactly:
///
/// 1. Trim whitespace and a trailing DNS root dot, lowercase the result.
/// 2. A host containing `:` (IPv6) or whose labels are all numeric (IPv4) is
///    returned unchanged.
/// 3. Two or fewer labels are returned unchanged.
/// 4. If the last two labels are in [`MULTI_LABEL_SUFFIXES`], the last three
///    labels are returned (or all labels if there are only two).
/// 5. Otherwise the last two labels are returned.
///
/// This is an approximation: private suffixes, country-specific exceptions
/// and many real eTLDs are not covered. The result is a new [`String`] so
/// that normalization (lowercasing / trailing-dot removal) is reflected.
pub fn registrable_domain(host: &str) -> String {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() || h.contains(':') {
        return h;
    }
    let labels: Vec<&str> = h.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 2 {
        return h;
    }
    // IPv4 heuristic: every label is numeric.
    if labels.iter().all(|l| l.chars().all(|c| c.is_ascii_digit())) {
        return h;
    }
    let last = labels.len() - 1;
    let last_two = format!("{}.{}", labels[last - 1], labels[last]);
    if MULTI_LABEL_SUFFIXES.contains(&last_two.as_str()) {
        return format!("{}.{}", labels[last - 2], last_two);
    }
    last_two
}

/// Default port for well-known schemes. Returns `None` for unknown schemes.
pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

/// Errors produced while building or parsing an [`Origin`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginError {
    /// The input had no `://` scheme delimiter (e.g. `data:`, `about:blank`).
    MissingAuthority,
    /// The scheme was empty or contained invalid characters.
    InvalidScheme(String),
    /// The authority did not contain a host.
    MissingHost,
    /// The host was malformed (bad brackets, stray colon, invalid character).
    InvalidHost,
    /// The port text was not a valid `u16`.
    InvalidPort(String),
}

impl fmt::Display for OriginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OriginError::MissingAuthority => f.write_str("URL has no authority (://)"),
            OriginError::InvalidScheme(s) => write!(f, "invalid scheme: {:?}", s),
            OriginError::MissingHost => f.write_str("missing host"),
            OriginError::InvalidHost => f.write_str("invalid host"),
            OriginError::InvalidPort(p) => write!(f, "invalid port: {:?}", p),
        }
    }
}

impl std::error::Error for OriginError {}

fn valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn canonicalize_host(host: &str) -> Result<String, OriginError> {
    let mut host = host.trim().to_ascii_lowercase();
    while host.ends_with('.') {
        host.pop();
    }
    if host.is_empty() {
        return Err(OriginError::MissingHost);
    }
    if host
        .chars()
        .any(|c| c.is_ascii_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '\\'))
    {
        return Err(OriginError::InvalidHost);
    }
    Ok(host)
}

fn split_host_port(hostport: &str) -> Result<(&str, Option<u16>), OriginError> {
    if hostport.is_empty() {
        return Err(OriginError::MissingHost);
    }
    if let Some(inner) = hostport.strip_prefix('[') {
        let end = inner.find(']').ok_or(OriginError::InvalidHost)?;
        let host = &inner[..end];
        if host.is_empty() {
            return Err(OriginError::InvalidHost);
        }
        let tail = &inner[end + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let digits = tail.strip_prefix(':').ok_or(OriginError::InvalidHost)?;
            Some(parse_port(digits)?)
        };
        return Ok((host, port));
    }
    if let Some((host, digits)) = hostport.rsplit_once(':') {
        // An unbracketed colon in the host is an IPv6 literal and is not
        // supported; bracket it instead.
        if digits.contains(':') || host.is_empty() {
            return Err(OriginError::InvalidHost);
        }
        return Ok((host, Some(parse_port(digits)?)));
    }
    Ok((hostport, None))
}

fn parse_port(digits: &str) -> Result<u16, OriginError> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(OriginError::InvalidPort(digits.to_string()));
    }
    digits
        .parse::<u16>()
        .map_err(|_| OriginError::InvalidPort(digits.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_default_port() {
        let o = Origin::parse("http://example.com/path?q=1#f").unwrap();
        assert_eq!(o.scheme(), "http");
        assert_eq!(o.host(), "example.com");
        assert_eq!(o.port(), Some(80));
    }

    #[test]
    fn parses_https_and_explicit_default_port_identically() {
        let a = Origin::parse("https://example.com").unwrap();
        let b = Origin::parse("https://example.com:443").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.to_string(), "https://example.com");
    }

    #[test]
    fn parses_explicit_non_default_port() {
        let o = Origin::parse("https://example.com:8443").unwrap();
        assert_eq!(o.port(), Some(8443));
        assert_eq!(o.to_string(), "https://example.com:8443");
    }

    #[test]
    fn userinfo_path_and_case_are_ignored_or_canonicalized() {
        let o = Origin::parse("  HTTPS://User:pass@Example.COM.:8080/a/b?x#y  ").unwrap();
        assert_eq!(o.scheme(), "https");
        assert_eq!(o.host(), "example.com");
        assert_eq!(o.port(), Some(8080));
    }

    #[test]
    fn parses_bracketed_ipv6_with_port() {
        let o = Origin::parse("https://[::1]:8443/x").unwrap();
        assert_eq!(o.host(), "::1");
        assert_eq!(o.port(), Some(8443));
    }

    #[test]
    fn rejects_non_hierarchical_urls() {
        assert_eq!(
            Origin::parse("data:text/html,hi"),
            Err(OriginError::MissingAuthority)
        );
        assert_eq!(
            Origin::parse("about:blank"),
            Err(OriginError::MissingAuthority)
        );
    }

    #[test]
    fn rejects_invalid_port_and_host() {
        assert_eq!(
            Origin::parse("http://example.com:notaport"),
            Err(OriginError::InvalidPort("notaport".to_string()))
        );
        assert_eq!(
            Origin::parse("http://example.com:70000"),
            Err(OriginError::InvalidPort("70000".to_string()))
        );
        assert_eq!(Origin::parse("http://"), Err(OriginError::MissingHost));
    }

    #[test]
    fn same_origin_requires_scheme_host_and_port() {
        let a = Origin::parse("https://example.com").unwrap();
        let same = Origin::parse("https://example.com:443/index").unwrap();
        let other_port = Origin::parse("https://example.com:8443").unwrap();
        let other_scheme = Origin::parse("http://example.com").unwrap();
        let other_host = Origin::parse("https://other.com").unwrap();
        assert!(a.same_origin(&same));
        assert!(!a.same_origin(&other_port));
        assert!(!a.same_origin(&other_scheme));
        assert!(!a.same_origin(&other_host));
    }

    #[test]
    fn same_site_uses_scheme_and_registrable_domain() {
        let a = Origin::parse("https://news.example.com").unwrap();
        let sibling = Origin::parse("https://shop.example.com").unwrap();
        let other = Origin::parse("https://example.org").unwrap();
        let http = Origin::parse("http://news.example.com").unwrap();
        assert!(a.same_site(&sibling));
        assert!(!a.same_site(&other));
        assert!(!a.same_site(&http)); // schemeful by design
    }

    #[test]
    fn same_site_handles_multi_label_suffix_heuristic() {
        let a = Origin::parse("https://a.example.co.uk").unwrap();
        let sibling = Origin::parse("https://b.example.co.uk").unwrap();
        let different = Origin::parse("https://c.other.co.uk").unwrap();
        assert!(a.same_site(&sibling));
        assert!(!a.same_site(&different));
        assert_eq!(registrable_domain("a.example.co.uk"), "example.co.uk");
    }

    #[test]
    fn site_key_and_registrable_domain_for_ips() {
        let a = Origin::parse("https://deep.a.example.com:8443").unwrap();
        assert_eq!(a.site_key(), "https://example.com");
        assert_eq!(registrable_domain("192.168.1.10"), "192.168.1.10");
        assert_eq!(registrable_domain("[::1]"), "[::1]".to_ascii_lowercase());
        let ip = Origin::parse("http://127.0.0.1").unwrap();
        assert_eq!(ip.site_key(), "http://127.0.0.1");
    }

    #[test]
    fn new_canonicalizes_and_resolves_default_port() {
        let o = Origin::new("HTTP", "Example.COM.", None).unwrap();
        assert_eq!(o, Origin::parse("http://example.com").unwrap());
        let custom = Origin::new("custom", "example.com", None).unwrap();
        assert_eq!(custom.port(), None);
        assert_eq!(custom.origin_key(), "custom://example.com");
    }
}
