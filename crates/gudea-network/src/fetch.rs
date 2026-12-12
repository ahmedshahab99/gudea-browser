//! Synchronous HTTP/1.1/HTTPS fetching for browser navigation, with an
//! opt-in HTTP/2 path.
//!
//! **Status: Implemented and tested** (deterministic URL/redirect/header/TLS
//! configuration tests, in-memory h2 integration tests plus real loopback
//! HTTP fetches). Live-internet tests are `#[ignore]`d so the test suite
//! never requires external connectivity.
//!
//! This module deliberately keeps TLS *out* of first-party code: encryption is
//! provided by `rustls` (audited, memory-safe, no `unsafe` in GUDEA) with the
//! `webpki-roots` CA bundle. The HTTP response parser is the same
//! [`crate::http::parse_response`] used by the connection layer.
//!
//! # Session state
//!
//! [`FetchSession`] owns an [`crate::cache::HttpCache`] and an
//! [`crate::cookies::CookieJar`]. It serves fresh cache hits without a
//! network request, sends `If-None-Match` / `If-Modified-Since` on stale
//! entries and merges `304` responses, stores `Set-Cookie` values with the
//! full RFC 6265 domain/path/secure rules, attaches matching `Cookie` headers,
//! and preserves all of this across requests (including redirect chains).
//! The free [`fetch_url`] function is the stateless convenience wrapper: it
//! creates a fresh default session per call.
//!
//! Every time decision goes through an injected [`SessionClock`]. Tests pin
//! time with [`FetchSession::with_now`] / [`FetchSession::set_now`], so no test
//! asserts on the wall clock. A test may also inject a deterministic transport
//! with [`FetchSession::with_transport`] to observe the exact request headers
//! and avoid sockets entirely.
//!
//! # Privacy Shield enforcement
//!
//! A [`FetchSession`] may carry a `gudea_privacy::RuleSet`. Before any network
//! hop (the initial URL, an HTTPS-first upgrade, a fallback, or any redirect
//! target) the URL is classified as a `gudea_privacy::Request` and decided by
//! the rule set. A block returns [`FetchError::Blocked`] **before** a cache
//! lookup, transport call or socket is attempted. [`FetchSession::check_privacy`]
//! exposes the same allow/block verdict with the matched rule as data, and
//! [`FetchSession::privacy_decisions`] records every enforced decision.
//!
//! # Scope / honest limitations
//!
//! * No HTTP/3, no proxy/CONNECT support, no cookie persistence and no
//!   cookie encryption. HSTS state is held in a session-owned
//!   [`crate::hsts::HstsStore`]: `Strict-Transport-Security` headers from
//!   HTTPS responses are recorded, and a listed host's http URLs are
//!   upgraded to https before the initial fetch and before every redirect
//!   hop — HSTS wins even when HTTPS-first is `Disabled`, and an
//!   HSTS-mandated upgrade never falls back to http. HTTP/2 is an explicit
//!   opt-in via
//!   [`FetchSession::with_h2_transport`]: the default transport is HTTP/1.1,
//!   TLS/ALPN is performed by the caller, and [`ProtocolPreference`] is policy
//!   data checked against the caller-reported
//!   [`crate::h2::NegotiatedProtocol`]. h2 responses flow through the same
//!   cache, cookie and privacy paths as h1 responses. A first-party
//!   [`crate::dns::Resolver`] can be attached as an optional resolver hook
//!   ([`FetchSession::with_resolver`]); with no hook the OS resolver via
//!   `ToSocketAddrs` is used, exactly as before. The hook is not a DNS wire
//!   protocol implementation.
//! * `Vary` selects among stored variants using the request headers of each
//!   hop ([`crate::cache::vary`]); `Vary: *` responses are never reused.
//!   Shared-cache directives are parsed as data but this session remains a
//!   private cache ([`crate::cache::freshness::CacheRole::Private`]).
//! * Cache persistence is optional and explicit: attach a
//!   [`crate::cache::CacheStore`] with [`FetchSession::with_store`] and call
//!   [`FetchSession::load_cache`] / [`FetchSession::save_cache`]. Nothing is
//!   persisted automatically.
//! * Redirects are followed for GET only (the only method issued here) with a
//!   configurable limit (default 10); `Location` values are resolved against
//!   the current URL.
//! * HTTPS-first uses the pure [`crate::https_first`] decision table: remote
//!   `http://` URLs are upgraded in `Optional` mode with fallback only on a
//!   connect/handshake failure; loopback is exempt.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

pub use gudea_privacy::ResourceType;
use gudea_privacy::{
    registrable_domain, Action, Decision as PrivacyShieldDecision, DecisionReason,
    Request as PolicyRequest, RuleSet,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::cache::{
    apply_conditional_headers, lookup, parse_range, slice_stored_response, CacheKey, CacheStore,
    CacheStoreError, HttpCache, Lookup, RangeParse, StoredResponse,
};
use crate::connection::{self, ConnectionError};
use crate::cookies::{CookieJar, SameSiteContext};
use crate::h2::{
    H2FetchError, H2FetchResponse, H2FetchSession, NegotiatedProtocol, ProtocolPreference,
};
use crate::hsts::HstsStore;
use crate::http::{
    self, reason_phrase, Completeness, Headers, HttpVersion, MessageKind, Method, Request, Response,
};
use crate::https_first::{self, is_local_host, Attempt, HttpsFirstMode, UpgradeAction};

/// Default `User-Agent` sent with every fetch.
pub const USER_AGENT: &str = "GUDEA/0.1 (independent Rust engine)";
/// Maximum number of redirects followed by [`fetch_url`].
pub const DEFAULT_REDIRECT_LIMIT: usize = 10;
/// TCP connect timeout.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Read/write timeout applied to the socket once connected.
pub const IO_TIMEOUT: Duration = Duration::from_secs(15);

/// The result of a successful fetch, after redirect following.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The URL actually fetched (after any redirects or HTTPS upgrade).
    pub final_url: String,
}

/// The Privacy Shield rule that blocked a request, as reported in
/// [`FetchError::Blocked`]. Both the numeric rule id (source order) and the
/// original rule text are preserved for a future privacy dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedRule {
    pub id: u32,
    pub text: String,
}

/// Typed failures for [`fetch_url`]. No failure class is guessed: malformed
/// URLs, unsupported schemes, socket I/O, TLS, HTTP parsing, redirect
/// loops, and Privacy Shield blocks are distinct.
#[derive(Debug)]
pub enum FetchError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    Io(io::Error),
    Tls(String),
    Http(String),
    RedirectLimit(usize),
    /// A `gudea_privacy` rule denied this URL. No socket was opened for it.
    Blocked {
        rule: Option<BlockedRule>,
        url: String,
    },
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::InvalidUrl(u) => write!(f, "invalid URL {u:?}"),
            FetchError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme {s:?}"),
            FetchError::Io(e) => write!(f, "network I/O error: {e}"),
            FetchError::Tls(s) => write!(f, "TLS error: {s}"),
            FetchError::Http(s) => write!(f, "HTTP error: {s}"),
            FetchError::RedirectLimit(n) => write!(f, "redirect limit ({n}) exceeded"),
            FetchError::Blocked { rule, url } => match rule {
                Some(rule) => write!(
                    f,
                    "privacy shield blocked {url:?} by rule #{} ({})",
                    rule.id, rule.text
                ),
                None => write!(f, "privacy shield blocked {url:?}"),
            },
        }
    }
}

impl std::error::Error for FetchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FetchError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for FetchError {
    fn from(e: io::Error) -> Self {
        FetchError::Io(e)
    }
}

impl From<ConnectionError> for FetchError {
    fn from(e: ConnectionError) -> Self {
        match e {
            ConnectionError::Io(io) => FetchError::Io(io),
            other => FetchError::Http(other.to_string()),
        }
    }
}

impl From<H2FetchError> for FetchError {
    fn from(e: H2FetchError) -> Self {
        FetchError::Http(e.to_string())
    }
}

/// The Privacy Shield verdict for one URL, exposed as data so callers can
/// log it (e.g. into a privacy dashboard). This is returned by
/// [`FetchSession::check_privacy`] and recorded for every enforced URL in
/// [`FetchSession::privacy_decisions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyDecision {
    pub url: String,
    pub resource_type: ResourceType,
    pub action: Action,
    pub reason: DecisionReason,
    /// Id of the winning rule, if any.
    pub matched_rule: Option<u32>,
    /// Source text of the winning rule, if any.
    pub matched_rule_text: Option<String>,
    /// Data-only URL rewrite from a matching `$removeparam`/`$replace`
    /// rule, if any. Recorded as data; this session never applies it to a
    /// request (that policy belongs to a caller).
    pub transformed_url: Option<String>,
    /// Source text of the rule that supplied the rewrite, if any.
    pub transform_rule_text: Option<String>,
}

impl PrivacyDecision {
    pub fn is_blocked(&self) -> bool {
        matches!(self.action, Action::Block)
    }

    pub fn is_allowed(&self) -> bool {
        matches!(self.action, Action::Allow)
    }

    fn from_shield(
        url: &str,
        resource_type: ResourceType,
        decision: PrivacyShieldDecision,
    ) -> Self {
        PrivacyDecision {
            url: url.to_string(),
            resource_type,
            action: decision.action,
            reason: decision.reason,
            matched_rule: decision.matched_rule,
            matched_rule_text: decision.matched_rule_text,
            transformed_url: decision.transformed_url,
            transform_rule_text: decision.transform_rule_text,
        }
    }
}

/// A validated, normalized URL. `host` excludes brackets/userinfo/port;
/// `host_header` is the exact `Host` field value; `target` is the origin-form
/// request target (path + query, no fragment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub host_header: String,
    pub target: String,
}

/// Parse an absolute `http://` or `https://` URL.
///
/// The parser is intentionally strict: it rejects missing authorities, empty
/// hosts, invalid ports, forbidden characters (including CR/LF, which would
/// enable header injection) and unsupported schemes. Fragments are stripped
/// from the request target.
pub fn parse_url(url: &str) -> Result<ParsedUrl, FetchError> {
    let Some(idx) = url.find("://") else {
        return Err(FetchError::InvalidUrl(url.to_string()));
    };
    let scheme = url[..idx].to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(FetchError::UnsupportedScheme(scheme));
    }
    let rest = &url[idx + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(FetchError::InvalidUrl(url.to_string()));
    }
    // Drop userinfo; it is not sent on the wire.
    let authority = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);

    let (host, port) = split_authority(authority, &scheme, url)?;
    validate_host(&host, url)?;

    let default_port = (scheme == "http" && port == 80) || (scheme == "https" && port == 443);
    let host_header = if host.contains(':') {
        // IPv6 literals need brackets around the host, outside the port.
        if default_port {
            format!("[{host}]")
        } else {
            format!("[{host}]:{port}")
        }
    } else if default_port {
        host.clone()
    } else {
        format!("{host}:{port}")
    };

    let raw_target = &rest[authority_end..];
    let raw_target = raw_target.split('#').next().unwrap_or("");
    let target = if raw_target.is_empty() {
        "/".to_string()
    } else if raw_target.starts_with('/') {
        raw_target.to_string()
    } else {
        format!("/{raw_target}")
    };
    if target.bytes().any(|b| b <= 0x20 || b == 0x7f || b == b'\\') {
        return Err(FetchError::InvalidUrl(url.to_string()));
    }

    Ok(ParsedUrl {
        scheme,
        host,
        port,
        host_header,
        target,
    })
}

fn split_authority(authority: &str, scheme: &str, url: &str) -> Result<(String, u16), FetchError> {
    let default_port = if scheme == "https" { 443 } else { 80 };
    if let Some(inner) = authority.strip_prefix('[') {
        let end = inner
            .find(']')
            .ok_or_else(|| FetchError::InvalidUrl(url.to_string()))?;
        let host = inner[..end].to_string();
        let remainder = &inner[end + 1..];
        let port = if remainder.is_empty() {
            default_port
        } else {
            let p = remainder
                .strip_prefix(':')
                .ok_or_else(|| FetchError::InvalidUrl(url.to_string()))?;
            p.parse::<u16>()
                .map_err(|_| FetchError::InvalidUrl(url.to_string()))?
        };
        return Ok((host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .map_err(|_| FetchError::InvalidUrl(url.to_string()))?;
            Ok((host.to_string(), port))
        }
        None => Ok((authority.to_string(), default_port)),
    }
}

fn validate_host(host: &str, url: &str) -> Result<(), FetchError> {
    let valid = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'%'));
    if valid {
        Ok(())
    } else {
        Err(FetchError::InvalidUrl(url.to_string()))
    }
}

/// Build the GET request for a parsed URL.
pub fn build_request(url: &ParsedUrl) -> Result<Request, FetchError> {
    let mut request = Request::new(Method::Get, url.target.clone(), Vec::new());
    request.headers.append("Host", url.host_header.clone());
    request.headers.append("User-Agent", USER_AGENT);
    request.headers.append("Connection", "close");
    Ok(request)
}

/// Resolve a redirect `Location` against the current URL.
///
/// Handles absolute URLs, scheme-relative (`//host/x`), absolute-path (`/x`),
/// relative-path (`a/../b`), query-only (`?q=1`) and fragment-only (`#f`)
/// references. Path dot-segments are normalized.
pub fn resolve_location(base: &str, location: &str) -> Result<String, FetchError> {
    let base_parsed = parse_url(base)?;
    let location = location.trim();
    if location.is_empty() {
        return Ok(strip_fragment(base).to_string());
    }
    let lower = location.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        // Validate the absolute target now rather than failing later.
        parse_url(location)?;
        return Ok(location.to_string());
    }
    let scheme = base_parsed.scheme.clone();
    let authority = format!(
        "{}://{}{}",
        scheme,
        // Render the authority with brackets for IPv6, matching parse_url.
        if base_parsed.host.contains(':') {
            format!("[{}]", base_parsed.host)
        } else {
            base_parsed.host.clone()
        },
        if (scheme == "http" && base_parsed.port == 80)
            || (scheme == "https" && base_parsed.port == 443)
        {
            String::new()
        } else {
            format!(":{}", base_parsed.port)
        }
    );
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("{scheme}://{rest}"));
    }
    if let Some(rest) = location.strip_prefix('#') {
        let _ = rest;
        return Ok(format!("{}#{rest}", strip_fragment(base)));
    }
    if location.starts_with('/') {
        return Ok(format!("{authority}{location}"));
    }
    if location.starts_with('?') {
        let path = strip_fragment(base);
        let path = path.split('?').next().unwrap_or(path);
        return Ok(format!("{path}{location}"));
    }

    // Relative path: resolve against the base directory.
    let base_no_fragment = strip_fragment(base);
    let base_path = base_no_fragment
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or("/");
    let dir = match base_path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &base_path[..i + 1],
    };
    let combined = format!("{dir}{location}");
    let normalized = normalize_path(&combined);
    Ok(format!("{authority}{normalized}"))
}

fn strip_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

fn normalize_path(path: &str) -> String {
    let (path_part, query) = match path.split_once('?') {
        Some((p, q)) => (p, format!("?{q}")),
        None => (path, String::new()),
    };
    let trailing_slash = path_part.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in path_part.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut out = format!("/{}", segments.join("/"));
    if trailing_slash && !segments.is_empty() && !out.ends_with('/') {
        out.push('/');
    }
    out.push_str(&query);
    out
}

/// Apply the redirect limit and resolve one hop. Pure and directly testable.
pub fn next_redirect(
    current: &str,
    location: &str,
    redirects: usize,
    limit: usize,
) -> Result<String, FetchError> {
    if redirects >= limit {
        return Err(FetchError::RedirectLimit(limit));
    }
    resolve_location(current, location)
}

/// `true` for status codes that carry a `Location` the client should follow.
pub fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Build a rustls client using the audited `ring` provider and the Mozilla
/// root bundle from `webpki-roots`. No wall clock or OS trust store is read.
pub fn tls_config() -> Result<Arc<ClientConfig>, FetchError> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(Arc::clone(config));
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if roots.is_empty() {
        return Err(FetchError::Tls("no trusted root certificates".to_string()));
    }
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let config = Arc::new(config);
    let _ = CONFIG.set(Arc::clone(&config));
    Ok(config)
}

/// Validate and convert a host to an owned rustls server name (DNS or IP).
pub fn server_name(host: &str) -> Result<ServerName<'static>, FetchError> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if bare.is_empty() {
        return Err(FetchError::Tls("empty server name".to_string()));
    }
    ServerName::try_from(bare.to_string())
        .map_err(|_| FetchError::Tls(format!("invalid server name {bare:?}")))
}

/// Choose the initial URL according to the HTTPS-first policy. Pure.
pub fn choose_initial_url(url: &str, mode: HttpsFirstMode) -> Result<String, FetchError> {
    parse_url(url)?; // reject unsupported schemes before deciding
    match https_first::decide(mode, url, Attempt::Initial).action {
        UpgradeAction::Https => Ok(https_first::rewrite_to_https(url).unwrap_or_else(|| {
            // An explicit https URL is already correct; rewrite_to_https only
            // returns None for non-http schemes, which parse_url rejected.
            url.to_string()
        })),
        UpgradeAction::Http | UpgradeAction::Unchanged => Ok(url.to_string()),
        UpgradeAction::FailClosed => Err(FetchError::Tls(
            "HTTPS required by policy; no fallback".to_string(),
        )),
    }
}

fn is_connect_failure(error: &FetchError) -> bool {
    matches!(error, FetchError::Io(_) | FetchError::Tls(_))
}

fn fallback_url(url: &str, mode: HttpsFirstMode) -> Option<String> {
    match https_first::decide(mode, url, Attempt::ConnectFailed).action {
        UpgradeAction::Http => Some(url.to_string()),
        _ => None,
    }
}

/// Clock source for a [`FetchSession`].
///
/// Every cache-freshness and cookie-expiry decision goes through this type.
/// [`SessionClock::Fixed`] is used by deterministic tests and never touches
/// the wall clock; [`SessionClock::System`] is the default for real fetching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionClock {
    /// Read the system clock at each request (default, for real navigation).
    System,
    /// A caller-supplied time, reused for every request until changed.
    Fixed(SystemTime),
}

impl SessionClock {
    /// Resolve the current time according to this clock source.
    pub fn now(self) -> SystemTime {
        match self {
            SessionClock::System => SystemTime::now(),
            SessionClock::Fixed(time) => time,
        }
    }
}

/// A deterministic transport hook for [`FetchSession`].
///
/// It is called once per network hop with the fully built request (including
/// conditional validators and the `Cookie` header) and returns that hop's
/// response. Tests use this to avoid sockets and to inspect the exact wire
/// headers; the default transport uses TCP/rustls.
pub type FetchTransport = dyn FnMut(&ParsedUrl, &Request) -> Result<Response, FetchError> + 'static;

/// An optional first-party resolver hook for [`FetchSession`].
///
/// When attached, the network path asks the hook for IP addresses instead of
/// calling `ToSocketAddrs`. It is never consulted when an injected
/// [`FetchTransport`] is present, so hook tests need no sockets.
///
/// [`crate::dns::Resolver::into_fetch_hook`] adapts the first-party resolver
/// facade into this type.
pub type ResolveHook = dyn FnMut(&str) -> Result<Vec<IpAddr>, FetchError> + 'static;

/// A caller-supplied byte transport for the opt-in HTTP/2 path. It is an alias
/// for `Read + Write` so a rustls stream, a loopback socket or an in-memory
/// test double can all be used. The caller is responsible for connecting and
/// authenticating it before handing it to the fetch layer.
pub trait H2TransportStream: Read + Write {}
impl<T: Read + Write> H2TransportStream for T {}

/// One HTTP/2 transport produced by an [`H2TransportFactory`].
///
/// `negotiated` reports what was negotiated out-of-band (for example by
/// ALPN) as data; the session's [`ProtocolPreference`] decides whether that
/// result may be used. No negotiation is performed by this crate.
pub struct H2Transport {
    pub negotiated: NegotiatedProtocol,
    pub stream: Box<dyn H2TransportStream>,
}

/// Optional factory for trusted HTTP/2 transports, one per network hop.
///
/// Attaching one is the **only** way [`FetchSession`] speaks h2; with no
/// factory the session uses HTTP/1.1 exactly as before. The factory is never
/// consulted for cache hits, privacy blocks or when a plain
/// [`FetchTransport`] is attached (injected h1 transports take precedence).
pub type H2TransportFactory = dyn FnMut(&ParsedUrl) -> Result<H2Transport, FetchError> + 'static;

/// A stateful navigation session: a private HTTP cache plus an RFC 6265
/// cookie jar, shared by all fetches made through this instance.
///
/// The session owns:
///
/// * an [`HttpCache`] keyed by GET + URL (fragments excluded), used to serve
///   fresh hits without a request and to revalidate stale entries;
/// * a [`CookieJar`] populated from `Set-Cookie` and consulted for every
///   outgoing request (including redirect hops), with RFC 6265bis
///   `SameSite` enforcement in context (document navigations are
///   top-level GETs; other resource types are treated as non-top-level);
/// * an [`HstsStore`] populated from HTTPS responses and consulted before
///   the initial fetch and every redirect hop (HSTS wins over
///   HTTPS-first `Disabled`);
/// * an HTTPS-first [`HttpsFirstMode`] and a redirect limit;
/// * an injected [`SessionClock`] so all time decisions are deterministic;
/// * an optional Privacy Shield [`RuleSet`], consulted before *every*
///   network hop (initial URL and redirects), plus the page host used for
///   third-party/domain rule options and a log of all decisions;
/// * an optional [`CacheStore`] for explicit cache persistence;
/// * an optional [`ResolveHook`] that replaces OS name resolution on the
///   network path (default: none, so behaviour is unchanged).
pub struct FetchSession {
    cache: HttpCache,
    cookies: CookieJar,
    hsts: HstsStore,
    mode: HttpsFirstMode,
    clock: SessionClock,
    redirect_limit: usize,
    transport: Option<Box<FetchTransport>>,
    h2_transport: Option<Box<H2TransportFactory>>,
    h2_preference: ProtocolPreference,
    resolver: Option<Box<ResolveHook>>,
    privacy: Option<RuleSet>,
    page_host: Option<String>,
    privacy_decisions: Vec<PrivacyDecision>,
    store: Option<Box<dyn CacheStore>>,
    last_load_corrupted: usize,
}

impl std::fmt::Debug for FetchSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchSession")
            .field("cache", &self.cache)
            .field("cookies", &self.cookies)
            .field("hsts", &self.hsts)
            .field("mode", &self.mode)
            .field("clock", &self.clock)
            .field("redirect_limit", &self.redirect_limit)
            .field("transport", &self.transport.as_ref().map(|_| "<injected>"))
            .field(
                "h2_transport",
                &self.h2_transport.as_ref().map(|_| "<h2 factory>"),
            )
            .field("h2_preference", &self.h2_preference)
            .field("resolver", &self.resolver.as_ref().map(|_| "<injected>"))
            .field(
                "privacy_rules",
                &self.privacy.as_ref().map_or(0, RuleSet::len),
            )
            .field("page_host", &self.page_host)
            .field("privacy_decisions", &self.privacy_decisions.len())
            .field("store", &self.store.as_ref().map(|_| "<cache store>"))
            .field("last_load_corrupted", &self.last_load_corrupted)
            .finish()
    }
}

impl Default for FetchSession {
    fn default() -> Self {
        Self::new()
    }
}

impl FetchSession {
    /// A session with default HTTPS-first (`Optional`) policy and the system
    /// clock. No cache entries and no cookies.
    pub fn new() -> Self {
        Self::with_mode(HttpsFirstMode::Optional)
    }

    /// A session with an explicit HTTPS-first policy mode.
    pub fn with_mode(mode: HttpsFirstMode) -> Self {
        FetchSession {
            cache: HttpCache::new(),
            cookies: CookieJar::new(),
            hsts: HstsStore::new(),
            mode,
            clock: SessionClock::System,
            redirect_limit: DEFAULT_REDIRECT_LIMIT,
            transport: None,
            h2_transport: None,
            h2_preference: ProtocolPreference::Auto,
            resolver: None,
            privacy: None,
            page_host: None,
            privacy_decisions: Vec::new(),
            store: None,
            last_load_corrupted: 0,
        }
    }

    /// A session whose time is pinned to `now` (deterministic tests).
    pub fn with_now(now: SystemTime) -> Self {
        let mut session = Self::new();
        session.clock = SessionClock::Fixed(now);
        session
    }

    /// Pin (or advance) the session time. Subsequent requests use `now` for
    /// freshness and cookie expiry instead of the wall clock.
    pub fn set_now(&mut self, now: SystemTime) -> &mut Self {
        self.clock = SessionClock::Fixed(now);
        self
    }

    /// The clock currently used by this session.
    pub fn now(&self) -> SystemTime {
        self.clock.now()
    }

    /// Set the HTTPS-first policy mode.
    pub fn set_mode(&mut self, mode: HttpsFirstMode) -> &mut Self {
        self.mode = mode;
        self
    }

    /// The HTTPS-first policy mode of this session.
    pub fn mode(&self) -> HttpsFirstMode {
        self.mode
    }

    /// Set the maximum number of redirects followed per fetch.
    pub fn set_redirect_limit(&mut self, limit: usize) -> &mut Self {
        self.redirect_limit = limit;
        self
    }

    /// The redirect limit of this session.
    pub fn redirect_limit(&self) -> usize {
        self.redirect_limit
    }

    /// Replace the network transport (used by deterministic tests).
    pub fn with_transport<F>(mut self, transport: F) -> Self
    where
        F: FnMut(&ParsedUrl, &Request) -> Result<Response, FetchError> + 'static,
    {
        self.transport = Some(Box::new(transport));
        self
    }

    // -----------------------------------------------------------------------
    // Optional HTTP/2 transport (opt-in; default stays HTTP/1.1)
    // -----------------------------------------------------------------------

    /// Attach a factory that supplies a caller-trusted HTTP/2 transport for
    /// each network hop, together with the policy deciding whether h2 may be
    /// used. With no factory (the default) the session is HTTP/1.1 only.
    ///
    /// Cache lookups, cookie storage/attachment, redirects and Privacy Shield
    /// checks all run unchanged for h2 responses: only the `send` step below
    /// differs. An attached [`FetchTransport`] takes precedence over h2.
    pub fn with_h2_transport<F>(mut self, factory: F, preference: ProtocolPreference) -> Self
    where
        F: FnMut(&ParsedUrl) -> Result<H2Transport, FetchError> + 'static,
    {
        self.h2_transport = Some(Box::new(factory));
        self.h2_preference = preference;
        self
    }

    /// Replace the HTTP/2 transport factory and policy.
    pub fn set_h2_transport<F>(&mut self, factory: F, preference: ProtocolPreference) -> &mut Self
    where
        F: FnMut(&ParsedUrl) -> Result<H2Transport, FetchError> + 'static,
    {
        self.h2_transport = Some(Box::new(factory));
        self.h2_preference = preference;
        self
    }

    /// Remove the HTTP/2 factory, restoring the HTTP/1.1 network path.
    pub fn clear_h2_transport(&mut self) -> &mut Self {
        self.h2_transport = None;
        self
    }

    /// Whether an HTTP/2 transport factory is attached.
    pub fn has_h2_transport(&self) -> bool {
        self.h2_transport.is_some()
    }

    /// The protocol preference used by the h2 path. `Auto` by default.
    pub fn protocol_preference(&self) -> ProtocolPreference {
        self.h2_preference
    }

    /// Change the protocol preference without replacing the factory.
    pub fn set_protocol_preference(&mut self, preference: ProtocolPreference) -> &mut Self {
        self.h2_preference = preference;
        self
    }

    // -----------------------------------------------------------------------
    // Optional resolver hook
    // -----------------------------------------------------------------------

    /// Attach a first-party resolver hook. By default the session uses the OS
    /// resolver (`ToSocketAddrs`); attaching a hook replaces that step on the
    /// network transport path only. Cache hits and injected transports never
    /// call the hook.
    ///
    /// [`crate::dns::Resolver::into_fetch_hook`] produces a suitable hook.
    pub fn with_resolver<F>(mut self, resolver: F) -> Self
    where
        F: FnMut(&str) -> Result<Vec<IpAddr>, FetchError> + 'static,
    {
        self.resolver = Some(Box::new(resolver));
        self
    }

    /// Replace this session's resolver hook.
    pub fn set_resolver<F>(&mut self, resolver: F) -> &mut Self
    where
        F: FnMut(&str) -> Result<Vec<IpAddr>, FetchError> + 'static,
    {
        self.resolver = Some(Box::new(resolver));
        self
    }

    /// Remove the resolver hook, restoring OS name resolution.
    pub fn clear_resolver(&mut self) -> &mut Self {
        self.resolver = None;
        self
    }

    /// Whether a resolver hook is attached.
    pub fn has_resolver(&self) -> bool {
        self.resolver.is_some()
    }

    /// Resolve `host` through the attached hook, if any. `None` means no hook
    /// is attached (the default path uses OS resolution).
    pub fn resolve_host(&mut self, host: &str) -> Option<Result<Vec<IpAddr>, FetchError>> {
        self.resolver.as_mut().map(|hook| hook(host))
    }

    /// The session's HTTP cache.
    pub fn cache(&self) -> &HttpCache {
        &self.cache
    }

    /// Mutable access to the session's HTTP cache (for test setup).
    pub fn cache_mut(&mut self) -> &mut HttpCache {
        &mut self.cache
    }

    /// The session's cookie jar.
    pub fn cookie_jar(&self) -> &CookieJar {
        &self.cookies
    }

    /// Mutable access to the session's cookie jar (for test setup).
    pub fn cookie_jar_mut(&mut self) -> &mut CookieJar {
        &mut self.cookies
    }

    /// The session's HSTS store (empty unless HTTPS responses carrying
    /// `Strict-Transport-Security` have been observed, or a caller seeded
    /// it via [`FetchSession::hsts_store_mut`]).
    pub fn hsts_store(&self) -> &HstsStore {
        &self.hsts
    }

    /// Mutable access to the session's HSTS store (for test setup).
    pub fn hsts_store_mut(&mut self) -> &mut HstsStore {
        &mut self.hsts
    }

    // -----------------------------------------------------------------------
    // Optional cache persistence
    // -----------------------------------------------------------------------

    /// Attach a cache store. Persistence is explicit: this only records the
    /// backend; call [`FetchSession::load_cache`] and
    /// [`FetchSession::save_cache`] when desired.
    pub fn with_store(mut self, store: Box<dyn CacheStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// Replace this session's cache store (see [`FetchSession::with_store`]).
    pub fn set_store(&mut self, store: Box<dyn CacheStore>) -> &mut Self {
        self.store = Some(store);
        self
    }

    /// The attached cache store, if any.
    pub fn store(&self) -> Option<&dyn CacheStore> {
        self.store.as_deref()
    }

    /// Load all persisted variants into this session's cache, replacing its
    /// current contents. Returns the number of entries loaded. With no
    /// attached store this is a no-op returning `0`.
    ///
    /// Individual damaged records are skipped by the backend; the count is
    /// available through [`FetchSession::last_load_corrupted`].
    pub fn load_cache(&mut self) -> Result<usize, CacheStoreError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(0);
        };
        let loaded = store.load()?;
        self.last_load_corrupted = loaded.corrupted_records;
        let count = loaded.entries.len();
        self.cache.replace_from_persisted(loaded.entries);
        Ok(count)
    }

    /// Save this session's cache variants to the attached store. Returns the
    /// number of entries written. With no attached store this is a no-op
    /// returning `0`.
    pub fn save_cache(&self) -> Result<usize, CacheStoreError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(0);
        };
        let entries = self.cache.to_persisted();
        let count = entries.len();
        store.save(&entries)?;
        Ok(count)
    }

    /// Number of damaged records skipped by the most recent
    /// [`FetchSession::load_cache`].
    pub fn last_load_corrupted(&self) -> usize {
        self.last_load_corrupted
    }

    // -----------------------------------------------------------------------
    // Privacy Shield integration
    // -----------------------------------------------------------------------

    /// Attach a Privacy Shield rule set. Every URL fetched through this
    /// session (initial URL and each redirect target) is classified before
    /// any cache lookup, transport call or socket is attempted. `None`
    /// (the default) means no filtering.
    pub fn with_privacy(mut self, rules: RuleSet) -> Self {
        self.privacy = Some(rules);
        self
    }

    /// Replace this session's Privacy Shield rule set.
    pub fn set_privacy(&mut self, rules: RuleSet) -> &mut Self {
        self.privacy = Some(rules);
        self
    }

    /// Remove the Privacy Shield rule set (restore unfiltered fetching).
    pub fn clear_privacy(&mut self) -> &mut Self {
        self.privacy = None;
        self
    }

    /// The attached rule set, if any.
    pub fn privacy_rules(&self) -> Option<&RuleSet> {
        self.privacy.as_ref()
    }

    /// Override the page host used for `$third-party` / `$domain=` matching.
    /// When unset, the host of the navigation URL is used.
    pub fn set_page_host(&mut self, host: impl Into<String>) -> &mut Self {
        self.page_host = Some(host.into());
        self
    }

    /// The explicit page host override, if any.
    pub fn page_host(&self) -> Option<&str> {
        self.page_host.as_deref()
    }

    /// Classify `url` without changing session state or touching the network.
    /// With no rule set attached this returns an allow decision with
    /// `AllowedNoMatch` and no matched rule. Callers that want to log every
    /// enforced decision can read [`FetchSession::privacy_decisions`].
    pub fn check_privacy(&self, url: &str, resource_type: ResourceType) -> PrivacyDecision {
        let page_host = self.page_host.as_deref().unwrap_or("");
        self.privacy_decision(url, resource_type, page_host)
    }

    /// Every decision enforced by this session so far, in URL order.
    pub fn privacy_decisions(&self) -> &[PrivacyDecision] {
        &self.privacy_decisions
    }

    /// Take (and clear) the enforced decision log, e.g. for reporting.
    pub fn take_privacy_decisions(&mut self) -> Vec<PrivacyDecision> {
        std::mem::take(&mut self.privacy_decisions)
    }

    fn privacy_decision(
        &self,
        url: &str,
        resource_type: ResourceType,
        page_host: &str,
    ) -> PrivacyDecision {
        let decision = match &self.privacy {
            Some(rules) => rules.check(&PolicyRequest::from_url(url, resource_type, page_host)),
            None => PrivacyShieldDecision {
                action: Action::Allow,
                reason: DecisionReason::AllowedNoMatch,
                matched_rule: None,
                matched_rule_text: None,
                transformed_url: None,
                transform_rule_text: None,
            },
        };
        PrivacyDecision::from_shield(url, resource_type, decision)
    }

    /// Record the decision and fail with [`FetchError::Blocked`] before any
    /// socket/transport is used. This is the single choke point for both the
    /// initial URL and redirect hops.
    fn enforce_privacy(
        &mut self,
        url: &str,
        resource_type: ResourceType,
        page_host: &str,
    ) -> Result<(), FetchError> {
        let decision = self.privacy_decision(url, resource_type, page_host);
        let blocked = decision.is_blocked();
        self.privacy_decisions.push(decision.clone());
        if blocked {
            let rule = match (decision.matched_rule, decision.matched_rule_text) {
                (Some(id), Some(text)) => Some(BlockedRule { id, text }),
                (Some(id), None) => Some(BlockedRule {
                    id,
                    text: format!("#{id}"),
                }),
                (None, _) => None,
            };
            Err(FetchError::Blocked {
                rule,
                url: url.to_string(),
            })
        } else {
            Ok(())
        }
    }

    /// Fetch `url` using this session's cache, cookies and HTTPS-first policy.
    ///
    /// Fresh cache entries are served without a request. Stale entries are
    /// revalidated with conditional headers and `304` responses are merged
    /// with the stored body. `Set-Cookie` values from every response are
    /// stored, and matching `Cookie` headers are attached to every request.
    ///
    /// Navigations are classified as [`ResourceType::Document`]; use
    /// [`FetchSession::fetch_with_type`] for subresource requests. When a
    /// Privacy Shield rule blocks a URL, this returns
    /// [`FetchError::Blocked`] before any socket is opened.
    pub fn fetch(&mut self, url: &str) -> Result<FetchResponse, FetchError> {
        self.fetch_with_type(url, ResourceType::Document)
    }

    /// Like [`FetchSession::fetch`], but classifies the request with an
    /// explicit [`ResourceType`] so `$script`/`$image`/… rules apply.
    pub fn fetch_with_type(
        &mut self,
        url: &str,
        resource_type: ResourceType,
    ) -> Result<FetchResponse, FetchError> {
        self.fetch_with_headers(url, resource_type, &[])
    }

    /// Like [`FetchSession::fetch_with_type`], but adds caller-supplied headers
    /// (for example a `Range` for a resumable download) to every request hop.
    /// Ranged responses are returned as-is; callers must validate status and
    /// `Content-Range` themselves. A single well-formed range may be
    /// synthesized by slicing a fresh stored full `200`; multi-range,
    /// malformed and `If-Range` requests bypass the cache lookup, and no
    /// ranged network response is ever stored (a partial `206` body must
    /// never be stored under the plain URL key and poison later full
    /// fetches). Other extra headers still participate in `Vary` selection.
    pub fn fetch_with_headers(
        &mut self,
        url: &str,
        resource_type: ResourceType,
        extra_headers: &[(String, String)],
    ) -> Result<FetchResponse, FetchError> {
        // Validate the user-supplied URL up front so unsupported schemes fail
        // before any connection (or transport call) is attempted.
        let original = parse_url(url)?;
        let page_host = self
            .page_host
            .clone()
            .unwrap_or_else(|| original.host.clone());
        // Check the caller-supplied URL *before* HTTPS-first rewrites it, so a
        // rule written for the http URL cannot be bypassed by an upgrade.
        self.enforce_privacy(url, resource_type, &page_host)?;
        // HSTS is independent of (and outranks) the HTTPS-first mode: a
        // listed http host is upgraded even when the mode is Disabled, and
        // an HSTS-mandated upgrade never falls back to http on a connect
        // failure. The privacy check above already ran on the original
        // URL; the upgraded form is re-checked at the top of the loop.
        // Loopback/local hosts are exempt from HSTS upgrades exactly as for
        // HTTPS-first, so a policy seeded for `localhost`/`127.*`/`::1`
        // never forces a local dev server onto TLS. (The store itself is
        // policy-blind; this session applies the exemption.)
        let start_now = self.clock.now();
        let hsts_forces_https = original.scheme == "http"
            && !is_local_host(&original.host)
            && self.hsts.should_upgrade(&original.host, start_now);
        let initial = choose_initial_url(url, self.mode)?;
        let initial = if hsts_forces_https {
            self.hsts
                .upgrade_url(&initial, start_now)
                .unwrap_or(initial)
        } else {
            // Loopback hosts stay http even with a seeded/observed policy:
            // hsts_forces_https already encodes the exemption. Non-loopback
            // hosts where the store has no covering policy also skip this
            // rewrite (upgrade_url would return None anyway); HTTPS-first
            // upgrades from choose_initial_url are untouched either way.
            initial
        };
        let upgraded = initial != url;
        let mut current = initial;
        let mut redirects = 0usize;
        let mut fallback_used = false;
        // Set on the HTTPS-first http fallback hop only, so the per-hop
        // HSTS check at the top of the loop does not immediately undo the
        // (non-HSTS) fallback by re-upgrading it. Redirects clear it again.
        let mut suppress_hsts_upgrade = false;

        loop {
            // Every hop (including each redirect target) is classified before
            // the cache is consulted and before any network I/O.
            if current != url {
                self.enforce_privacy(&current, resource_type, &page_host)?;
            }
            // Per-hop HSTS check, like the privacy check: a redirect target
            // on a listed http host is rewritten to https before any cache
            // lookup or transport call, and the rewritten form is
            // privacy-checked too. Loopback targets are exempt, matching
            // the initial-URL rule above.
            if !suppress_hsts_upgrade {
                if let Some(hsts_upgraded) = self.hsts.upgrade_url(&current, self.clock.now()) {
                    if hsts_upgraded != current {
                        let target_host_is_loopback = parse_url(&hsts_upgraded)
                            .is_ok_and(|parsed| is_local_host(&parsed.host));
                        if !target_host_is_loopback {
                            current = hsts_upgraded;
                            self.enforce_privacy(&current, resource_type, &page_host)?;
                        }
                    }
                }
            }
            let parsed = parse_url(&current)?;
            let now = self.clock.now();
            let key = cache_key(&current);
            // Build the request first: `Vary` variant selection needs the
            // exact header set this hop would send.
            let mut request = build_request(&parsed)?;
            for (name, value) in extra_headers {
                request.headers.insert(name.clone(), value.clone());
            }
            if let Some(cookie) = self.cookie_header_for(&parsed, now, &page_host, resource_type) {
                request.headers.insert("Cookie", cookie);
            }
            // Range handling (no range merging): a single well-formed
            // range may be synthesized from a fresh stored full `200`;
            // multi-range/malformed/`If-Range` requests bypass the lookup,
            // and no ranged network response is ever stored (a partial
            // `206` body must not poison the plain URL key).
            let has_if_range = request.headers.get("if-range").is_some();
            let range_parse = parse_range(&request.headers);
            let single_range = if has_if_range {
                None
            } else if let RangeParse::Single(spec) = range_parse {
                Some(spec)
            } else {
                None
            };
            let lookup_bypass = has_if_range || matches!(range_parse, RangeParse::Unsupported);
            let storage_bypass = has_if_range || !matches!(range_parse, RangeParse::Absent);
            let stored_entry = if lookup_bypass {
                None
            } else {
                self.cache.get_variant(&key, &request.headers)
            };
            let mut decision = if lookup_bypass {
                Lookup::Miss
            } else {
                lookup(stored_entry, now)
            };
            let synthesized = match (decision, single_range, stored_entry) {
                (Lookup::Hit, Some(spec), Some(stored)) if stored.status == 200 => {
                    slice_stored_response(stored, &spec)
                }
                _ => None,
            };
            if single_range.is_some()
                && synthesized.is_none()
                && decision == Lookup::Hit
                && stored_entry.map(|s| s.status) == Some(200)
            {
                // A stored `200` that cannot satisfy the range (out of
                // bounds) must not be served whole: ask the network.
                decision = Lookup::Miss;
            }

            let response = if let Some(synthesized) = synthesized {
                synthesized
            } else {
                match decision {
                    Lookup::Hit => {
                        let stored = self
                            .cache
                            .get_variant(&key, &request.headers)
                            .expect("a cache hit always has a stored entry");
                        stored_to_response(stored)
                    }
                    Lookup::Miss | Lookup::Revalidate | Lookup::StaleAllowed => {
                        if decision != Lookup::Miss {
                            if let Some(stored) = self.cache.get_variant(&key, &request.headers) {
                                apply_conditional_headers(&mut request, &stored.validators());
                            }
                        }

                        let network = match self.send(&parsed, &request) {
                            Ok(response) => response,
                            Err(error)
                                if upgraded
                                    && !fallback_used
                                    // An HSTS-mandated upgrade never falls
                                    // back to http, in any HTTPS-first mode.
                                    && !hsts_forces_https
                                    && original.scheme == "http"
                                    && is_connect_failure(&error) =>
                            {
                                match fallback_url(url, self.mode) {
                                    Some(fallback) => {
                                        fallback_used = true;
                                        suppress_hsts_upgrade = true;
                                        current = fallback;
                                        continue;
                                    }
                                    None => return Err(error),
                                }
                            }
                            Err(error) => return Err(error),
                        };

                        self.store_cookies(&parsed, &network, now);
                        self.store_hsts(&parsed, &network, now);
                        match decision {
                            Lookup::Miss => {
                                if !storage_bypass {
                                    self.cache.insert_variant(
                                        key.clone(),
                                        &network,
                                        &request.headers,
                                        now,
                                    );
                                }
                                network
                            }
                            _ => match self.cache.revalidate_variant(
                                &key,
                                &request.headers,
                                &network,
                                now,
                            ) {
                                Some(result) => result.response,
                                None => {
                                    // Defensive: the entry vanished between lookup
                                    // and revalidation. Treat this as a plain miss
                                    // instead of dropping the response.
                                    if !storage_bypass {
                                        self.cache.insert_variant(
                                            key.clone(),
                                            &network,
                                            &request.headers,
                                            now,
                                        );
                                    }
                                    network
                                }
                            },
                        }
                    }
                }
            };

            if is_redirect(response.status) {
                if let Some((_, location)) = response
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                {
                    current = next_redirect(&current, location, redirects, self.redirect_limit)?;
                    redirects += 1;
                    // Redirect targets are authoritative: never re-apply the
                    // HTTPS-first upgrade policy to them. (The per-hop HSTS
                    // check above still applies to redirect targets.)
                    fallback_used = true;
                    suppress_hsts_upgrade = false;
                    continue;
                }
            }

            let headers = response
                .headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            return Ok(FetchResponse {
                status: response.status,
                headers,
                body: response.body,
                final_url: current,
            });
        }
    }

    fn send(&mut self, url: &ParsedUrl, request: &Request) -> Result<Response, FetchError> {
        if let Some(transport) = self.transport.as_mut() {
            return transport(url, request);
        }
        if let Some(factory) = self.h2_transport.as_mut() {
            let h2 = factory(url)?;
            if self.h2_preference.use_h2(h2.negotiated)? {
                let full_url = format!("{}://{}{}", url.scheme, url.host_header, url.target);
                let headers: Vec<(&str, &str)> = request.headers.iter().collect();
                let mut session = H2FetchSession::new(h2.stream, self.h2_preference, h2.negotiated);
                let response =
                    session.request(request.method.clone(), &full_url, &headers, &request.body)?;
                return Ok(h2_response_to_http(response));
            }
        }
        let resolved = match self.resolver.as_mut() {
            Some(hook) => Some(hook(&url.host)?),
            None => None,
        };
        send_request(url, request, resolved.as_deref())
    }

    /// The `Cookie:` header for one hop, with `SameSite` enforcement.
    ///
    /// Minimal session wiring: document navigations
    /// ([`ResourceType::Document`]) are top-level GETs and every other
    /// resource type is a non-top-level GET (this session only ever
    /// issues GET — see [`build_request`], so `method_is_get` is always
    /// `true` here). Cross-site is decided against `page_host` (the
    /// explicit override, or the original navigation host) using the
    /// registrable-domain approximation already used by the Privacy
    /// Shield in `gudea-privacy` — **not** the Public Suffix List;
    /// schemes and ports are ignored by that comparison.
    fn cookie_header_for(
        &self,
        url: &ParsedUrl,
        now: SystemTime,
        page_host: &str,
        resource_type: ResourceType,
    ) -> Option<String> {
        let context = SameSiteContext {
            cross_site: is_cross_site(page_host, &url.host),
            top_level: matches!(resource_type, ResourceType::Document),
            method_is_get: true,
        };
        self.cookies.cookie_header_in_context(
            url.scheme == "https",
            &url.host,
            request_path(&url.target),
            now,
            context,
        )
    }

    /// Feed every `Strict-Transport-Security` header of an HTTPS network
    /// response to the HSTS store. Headers over HTTP are ignored by
    /// [`HstsStore::observe`] itself; the scheme guard here just avoids
    /// the scan.
    fn store_hsts(&mut self, url: &ParsedUrl, response: &Response, now: SystemTime) {
        if url.scheme != "https" {
            return;
        }
        for value in response.headers.get_all("strict-transport-security") {
            self.hsts.observe(&url.host, value, true, now);
        }
    }

    fn store_cookies(&mut self, url: &ParsedUrl, response: &Response, now: SystemTime) {
        let secure_context = url.scheme == "https";
        for value in response.headers.get_all("set-cookie") {
            // RFC 6265 §5.2: a malformed Set-Cookie is ignored wholesale.
            let _ = self.cookies.store_set_cookie(
                &url.host,
                request_path(&url.target),
                secure_context,
                value,
                now,
            );
        }
    }
}

/// Convert a fetch-facing h2 response into the same message type the
/// HTTP/1.1 path produces, so cookies, cache insertion/revalidation, `Vary`
/// selection and redirects all keep using the existing code paths. The
/// `version` field has no HTTP/2 variant in this crate's message model and
/// is metadata only; pseudo-headers are dropped from the regular header list.
fn h2_response_to_http(h2: H2FetchResponse) -> Response {
    let mut response = Response::new(h2.status, h2.body);
    response.reason = reason_phrase(h2.status).to_string();
    response.headers = Headers::new();
    for (name, value) in h2.headers {
        if name.starts_with(':') {
            continue;
        }
        response.headers.append(name, value);
    }
    response
}

/// Whether `target_host` is cross-site with respect to `page_host`, for
/// `SameSite` purposes: their registrable domains (the `gudea-privacy`
/// last-two-labels approximation — no Public Suffix List) differ, ASCII
/// case-insensitively. An empty host on either side counts as cross-site
/// (conservative, mirroring `gudea_privacy::is_third_party`).
fn is_cross_site(page_host: &str, target_host: &str) -> bool {
    if page_host.is_empty() || target_host.is_empty() {
        return true;
    }
    !registrable_domain(page_host).eq_ignore_ascii_case(registrable_domain(target_host))
}

/// The path portion of an origin-form request target (query excluded).
fn request_path(target: &str) -> &str {
    let path = target.split('?').next().unwrap_or(target);
    if path.is_empty() {
        "/"
    } else {
        path
    }
}

/// A cache key for a GET navigation. Fragment is not part of the request.
fn cache_key(url: &str) -> CacheKey {
    CacheKey::new(&Method::Get, strip_fragment(url))
}

/// Rebuild a response from a stored cache entry (for a fresh hit).
fn stored_to_response(stored: &StoredResponse) -> Response {
    Response {
        version: HttpVersion::Http11,
        status: stored.status,
        reason: reason_phrase(stored.status).to_string(),
        headers: stored.headers.clone(),
        body: stored.body.clone(),
        trailers: Headers::new(),
    }
}

/// Fetch `url` with the default HTTPS-first (`Optional`) policy.
///
/// Remote `http://` URLs are attempted over HTTPS first and fall back to HTTP
/// only on a connection/handshake failure; loopback and explicit `https://`
/// URLs are used as given. Redirects are followed with a fixed limit. Each
/// call uses a fresh [`FetchSession`], so no state leaks between calls.
pub fn fetch_url(url: &str) -> Result<FetchResponse, FetchError> {
    FetchSession::new().fetch(url)
}

/// Like [`fetch_url`], with an explicit HTTPS-first policy mode.
pub fn fetch_url_with_mode(url: &str, mode: HttpsFirstMode) -> Result<FetchResponse, FetchError> {
    FetchSession::with_mode(mode).fetch(url)
}

/// Fetch `url` with an existing [`FetchSession`] (free-function form of
/// [`FetchSession::fetch`]).
pub fn fetch_url_in_session(
    session: &mut FetchSession,
    url: &str,
) -> Result<FetchResponse, FetchError> {
    session.fetch(url)
}

fn send_request(
    url: &ParsedUrl,
    request: &Request,
    resolved: Option<&[IpAddr]>,
) -> Result<Response, FetchError> {
    let wire = request
        .to_bytes()
        .map_err(|e| FetchError::Http(e.to_string()))?;
    if url.scheme == "https" {
        let name = server_name(&url.host)?;
        let config = tls_config()?;
        let socket = connect_tcp(url, resolved)?;
        let mut tls = StreamOwned::new(
            ClientConnection::new(config, name).map_err(|e| FetchError::Tls(e.to_string()))?,
            socket,
        );
        tls.write_all(&wire)?;
        read_response_from(&mut tls)
    } else {
        let mut socket = connect_tcp(url, resolved)?;
        socket.write_all(&wire)?;
        read_response_from(&mut socket)
    }
}

fn connect_tcp(url: &ParsedUrl, resolved: Option<&[IpAddr]>) -> Result<TcpStream, FetchError> {
    let addrs: Vec<SocketAddr> = match resolved {
        Some(addresses) => addresses
            .iter()
            .map(|address| SocketAddr::new(*address, url.port))
            .collect(),
        None => (url.host.as_str(), url.port).to_socket_addrs()?.collect(),
    };
    let mut last_error = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(IO_TIMEOUT))?;
                stream.set_write_timeout(Some(IO_TIMEOUT))?;
                return Ok(stream);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(FetchError::Io(last_error.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "no address to connect to")
    })))
}

/// Assemble one response from any `Read`, using the same framing logic and
/// parser as the connection layer. Works for plain TCP and TLS streams.
fn read_response_from<R: Read>(reader: &mut R) -> Result<Response, FetchError> {
    let mut buf: Vec<u8> = Vec::with_capacity(8 * 1024);
    let mut chunk = [0u8; 8 * 1024];
    loop {
        if buf.len() > connection::MAX_MESSAGE {
            return Err(FetchError::Http(format!(
                "message exceeded the {}-byte limit",
                connection::MAX_MESSAGE
            )));
        }
        match http::message_completeness(&buf, MessageKind::Response)
            .map_err(|e| FetchError::Http(e.to_string()))?
        {
            Completeness::Complete(n) => {
                return http::parse_response(&buf[..n])
                    .map_err(|e| FetchError::Http(e.to_string()));
            }
            Completeness::NeedsEof | Completeness::Incomplete => {}
        }
        if !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() > connection::MAX_HEAD {
            return Err(FetchError::Http(format!(
                "head exceeded the {}-byte limit",
                connection::MAX_HEAD
            )));
        }
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            return match http::message_completeness(&buf, MessageKind::Response)
                .map_err(|e| FetchError::Http(e.to_string()))?
            {
                Completeness::Complete(n) => {
                    Ok(http::parse_response(&buf[..n])
                        .map_err(|e| FetchError::Http(e.to_string()))?)
                }
                Completeness::NeedsEof => {
                    Ok(http::parse_response(&buf).map_err(|e| FetchError::Http(e.to_string()))?)
                }
                Completeness::Incomplete => Err(FetchError::Http(
                    "connection closed mid-message".to_string(),
                )),
            };
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod privacy_tests;

#[cfg(test)]
mod cache_integration_tests;

#[cfg(test)]
mod h2_integration_tests;

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;
    use crate::https_first::HttpsFirstMode;

    #[test]
    fn parses_http_url_with_default_port() {
        let url = parse_url("http://example.com/a").unwrap();
        assert_eq!(url.scheme, "http");
        assert_eq!(url.host, "example.com");
        assert_eq!(url.port, 80);
        assert_eq!(url.host_header, "example.com");
        assert_eq!(url.target, "/a");
    }

    #[test]
    fn parses_https_url_with_explicit_port() {
        let url = parse_url("https://example.test:8443/x").unwrap();
        assert_eq!(url.scheme, "https");
        assert_eq!(url.port, 8443);
        assert_eq!(url.host_header, "example.test:8443");
    }

    #[test]
    fn parses_query_and_strips_fragment() {
        let url = parse_url("https://example.test/p?q=1#frag").unwrap();
        assert_eq!(url.target, "/p?q=1");
        assert_eq!(url.host_header, "example.test");
        assert_eq!(
            parse_url("http://example.test?q=1").unwrap().target,
            "/?q=1"
        );
    }

    #[test]
    fn parses_userinfo_and_ipv6_authority() {
        let url = parse_url("http://user:pass@[::1]:8080/a").unwrap();
        assert_eq!(url.host, "::1");
        assert_eq!(url.port, 8080);
        assert_eq!(url.host_header, "[::1]:8080");
    }

    #[test]
    fn scheme_is_case_insensitive() {
        let url = parse_url("HTTP://Example.COM/A").unwrap();
        assert_eq!(url.scheme, "http");
        assert_eq!(url.host, "Example.COM");
    }

    #[test]
    fn rejects_unsupported_and_missing_schemes() {
        assert!(matches!(
            parse_url("ftp://example.com/a"),
            Err(FetchError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            parse_url("example.com/a"),
            Err(FetchError::InvalidUrl(_))
        ));
    }

    #[test]
    fn rejects_malformed_authorities() {
        for raw in [
            "http:///path",
            "http://host:99999/",
            "http://host:abc/",
            "http://bad host/",
            "http://host\r\nX: y/",
            "http://[::1/",
        ] {
            assert!(parse_url(raw).is_err(), "expected rejection: {raw:?}");
        }
    }

    #[test]
    fn builds_get_request_with_required_headers() {
        let url = parse_url("http://example.test/a?q=1").unwrap();
        let req = build_request(&url).unwrap();
        assert_eq!(req.method, Method::Get);
        assert_eq!(req.target, "/a?q=1");
        assert_eq!(req.headers.get("host"), Some("example.test"));
        assert_eq!(req.headers.get("user-agent"), Some(USER_AGENT));
        assert_eq!(req.headers.get("connection"), Some("close"));
    }

    #[test]
    fn host_header_omits_default_port_only() {
        assert_eq!(
            parse_url("https://a.test:443/x").unwrap().host_header,
            "a.test"
        );
        assert_eq!(
            parse_url("http://a.test:80/x").unwrap().host_header,
            "a.test"
        );
        assert_eq!(
            parse_url("http://a.test:81/x").unwrap().host_header,
            "a.test:81"
        );
    }

    #[test]
    fn resolves_absolute_and_scheme_relative_locations() {
        let base = "https://example.test/a/b/c?x=1#f";
        assert_eq!(
            resolve_location(base, "http://other.test/z").unwrap(),
            "http://other.test/z"
        );
        assert_eq!(
            resolve_location(base, "//other.test/z").unwrap(),
            "https://other.test/z"
        );
    }

    #[test]
    fn resolves_absolute_path_query_and_fragment_locations() {
        let base = "https://example.test/a/b/c?x=1#f";
        assert_eq!(
            resolve_location(base, "/z?y=2").unwrap(),
            "https://example.test/z?y=2"
        );
        assert_eq!(
            resolve_location(base, "?y=2").unwrap(),
            "https://example.test/a/b/c?y=2"
        );
        assert_eq!(
            resolve_location(base, "#g").unwrap(),
            "https://example.test/a/b/c?x=1#g"
        );
        assert_eq!(
            resolve_location(base, "").unwrap(),
            "https://example.test/a/b/c?x=1"
        );
    }

    #[test]
    fn resolves_relative_paths_with_dot_segments() {
        let base = "http://example.test/a/b/c?x=1#f";
        assert_eq!(
            resolve_location(base, "d").unwrap(),
            "http://example.test/a/b/d"
        );
        assert_eq!(
            resolve_location(base, "../d").unwrap(),
            "http://example.test/a/d"
        );
        assert_eq!(
            resolve_location(base, "./d/../e").unwrap(),
            "http://example.test/a/b/e"
        );
    }

    #[test]
    fn redirect_limit_is_enforced_before_resolution() {
        let err = next_redirect("http://a.test/x", "/y", 10, 10).unwrap_err();
        assert!(matches!(err, FetchError::RedirectLimit(10)));
        assert_eq!(
            next_redirect("http://a.test/x", "/y", 9, 10).unwrap(),
            "http://a.test/y"
        );
    }

    #[test]
    fn redirect_status_set_is_exact() {
        for code in [301, 302, 303, 307, 308] {
            assert!(is_redirect(code));
        }
        for code in [200, 204, 304, 400, 500] {
            assert!(!is_redirect(code));
        }
    }

    #[test]
    fn tls_config_loads_webpki_roots() {
        let config = tls_config().expect("TLS config must build");
        // The config is cached; repeated calls return the same audited setup.
        assert!(Arc::ptr_eq(&config, &tls_config().unwrap()));
        assert!(config.alpn_protocols.is_empty());
    }

    #[test]
    fn server_name_accepts_dns_and_ip_literals() {
        assert!(server_name("example.test").is_ok());
        assert!(server_name("::1").is_ok());
        assert!(server_name("[::1]").is_ok());
        assert!(server_name("127.0.0.1").is_ok());
    }

    #[test]
    fn server_name_rejects_invalid_hosts() {
        assert!(server_name("").is_err());
        assert!(server_name("bad host").is_err());
        assert!(server_name("bad\nname").is_err());
    }

    #[test]
    fn https_first_policy_upgrades_remote_and_exempts_loopback() {
        assert_eq!(
            choose_initial_url("http://example.test/a", HttpsFirstMode::Optional).unwrap(),
            "https://example.test/a"
        );
        assert_eq!(
            choose_initial_url("http://127.0.0.1/a", HttpsFirstMode::Optional).unwrap(),
            "http://127.0.0.1/a"
        );
        assert_eq!(
            choose_initial_url("http://example.test/a", HttpsFirstMode::Disabled).unwrap(),
            "http://example.test/a"
        );
        assert!(matches!(
            choose_initial_url("http://example.test/a", HttpsFirstMode::Always),
            Ok(ref u) if u == "https://example.test/a"
        ));
    }

    #[test]
    fn error_display_is_informative() {
        assert!(FetchError::UnsupportedScheme("ftp".into())
            .to_string()
            .contains("ftp"));
        assert!(FetchError::RedirectLimit(7)
            .to_string()
            .contains("redirect limit"));
    }

    fn serve_once(response: &'static [u8]) -> (String, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = Vec::new();
            let mut buf = [0u8; 1024];
            while !received.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).expect("server read");
                if n == 0 {
                    break;
                }
                received.extend_from_slice(&buf[..n]);
            }
            stream.write_all(response).expect("server write");
            stream.flush().ok();
            received
        });
        (format!("http://{addr}/page"), server)
    }

    #[test]
    fn fetches_from_loopback_http_server() {
        let (url, server) = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 12\r\n\r\n<h1>Hi!</h1>",
        );
        let result = fetch_url(&url).expect("fetch loopback");
        assert_eq!(result.status, 200);
        assert_eq!(result.headers[0].0, "Content-Type");
        assert_eq!(result.body, b"<h1>Hi!</h1>");
        assert_eq!(result.final_url, url);

        let request = server.join().expect("server thread");
        assert!(request.starts_with(b"GET /page HTTP/1.1\r\n"));
        assert!(request
            .windows(b"Connection: close\r\n".len())
            .any(|w| w == b"Connection: close\r\n"));
    }

    #[test]
    fn follows_relative_redirect_from_loopback_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().expect("accept first");
            let mut buf = [0u8; 1024];
            let _ = first.read(&mut buf).expect("read first");
            first
                .write_all(b"HTTP/1.1 302 Found\r\nLocation: /second\r\nContent-Length: 0\r\n\r\n")
                .expect("write redirect");
            first.flush().ok();
            let (mut second, _) = listener.accept().expect("accept second");
            let mut req = Vec::new();
            loop {
                let n = second.read(&mut buf).expect("read second");
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            second
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
                .expect("write final");
            second.flush().ok();
            req
        });
        let url = format!("http://{addr}/first");
        let result = fetch_url(&url).expect("fetch with redirect");
        assert_eq!(result.status, 200);
        assert_eq!(result.body, b"done");
        assert_eq!(result.final_url, format!("http://{addr}/second"));
        let request = server.join().expect("server thread");
        assert!(request.starts_with(b"GET /second HTTP/1.1\r\n"));
    }

    #[test]
    #[ignore = "requires live internet access"]
    fn fetches_example_https_page() {
        let response = fetch_url("https://example.com/").expect("live HTTPS fetch");
        assert_eq!(response.status, 200);
        assert!(!response.body.is_empty());
    }
}
