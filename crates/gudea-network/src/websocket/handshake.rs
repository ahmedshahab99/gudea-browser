//! RFC 6455 §4 opening handshake: URL validation, request construction and
//! strict validation of the `101 Switching Protocols` response.
//!
//! **Status: Implemented and tested.** The URL parser reuses the crate's
//! first-party HTTP URL parser by translating `ws:`/`wss:` to `http:`/`https:`;
//! the key and `Sec-WebSocket-Accept` use the first-party helpers in
//! [`super::crypto`]. No network I/O happens here.

use crate::fetch::parse_url;
use crate::http::{self, HttpVersion};

use super::crypto::{base64_decode, base64_encode, websocket_accept};
use super::WebSocketError;

/// Maximum bytes accepted for the handshake response head.
pub const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;

/// Source of the 16-byte nonce carried in `Sec-WebSocket-Key`.
///
/// Deterministic injectors make tests independent of randomness; production
/// callers can back this with a CSPRNG of their choosing (this crate does not
/// bundle one).
pub trait KeySource {
    /// Fill `key` with the next nonce.
    fn next_key(&mut self, key: &mut [u8; 16]);
}

/// A key source that always returns the same bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedKey(pub [u8; 16]);

impl KeySource for FixedKey {
    fn next_key(&mut self, key: &mut [u8; 16]) {
        *key = self.0;
    }
}

impl<F: FnMut(&mut [u8; 16])> KeySource for F {
    fn next_key(&mut self, key: &mut [u8; 16]) {
        self(key)
    }
}

/// A validated `ws://` or `wss://` URL, reduced to the parts the handshake
/// needs. Fragments are not legal in a WebSocket URI and are rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSocketUrl {
    /// True for `wss://`.
    pub secure: bool,
    /// Host without userinfo/port, as parsed by the HTTP URL parser.
    pub host: String,
    /// Exact `Host` header value.
    pub host_header: String,
    /// Origin-form request target (path and query).
    pub target: String,
    /// The original URL.
    pub original: String,
}

/// Parse an absolute WebSocket URL.
///
/// Only `ws` and `wss` are accepted; `http`/`https` are deliberately rejected
/// so a caller cannot silently open the wrong kind of transport. Userinfo,
/// IPv6 literals, explicit ports and query strings are supported by the
/// underlying HTTP parser.
pub fn parse_websocket_url(url: &str) -> Result<WebSocketUrl, WebSocketError> {
    if url.contains('#') {
        return Err(WebSocketError::InvalidUrl(url.to_string()));
    }
    let (secure, rest) = if let Some(rest) = strip_prefix_ci(url, "wss://") {
        (true, rest)
    } else if let Some(rest) = strip_prefix_ci(url, "ws://") {
        (false, rest)
    } else if strip_prefix_ci(url, "http://").is_some()
        || strip_prefix_ci(url, "https://").is_some()
    {
        return Err(WebSocketError::UnsupportedScheme(
            url.split("://").next().unwrap_or("").to_lowercase(),
        ));
    } else {
        return Err(WebSocketError::InvalidUrl(url.to_string()));
    };
    let normalized = format!("{}://{}", if secure { "https" } else { "http" }, rest);
    let parsed = parse_url(&normalized).map_err(|_| WebSocketError::InvalidUrl(url.to_string()))?;
    Ok(WebSocketUrl {
        secure,
        host: parsed.host,
        host_header: parsed.host_header,
        target: parsed.target,
        original: url.to_string(),
    })
}

/// Optional handshake headers: client subprotocols and origin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandshakeOptions {
    /// Subprotocol tokens offered in preference order.
    pub subprotocols: Vec<String>,
    /// Value of the `Origin` header, when present.
    pub origin: Option<String>,
}

fn valid_field_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b > 0x20 && b != 0x7f && b != b'\r' && b != b'\n')
}

/// Build the exact GET upgrade request bytes (CRLF line endings, blank final
/// line). Header order is fixed and asserted by tests.
pub fn build_request(
    url: &WebSocketUrl,
    key: &[u8; 16],
    options: &HandshakeOptions,
) -> Result<Vec<u8>, WebSocketError> {
    for protocol in &options.subprotocols {
        if protocol.is_empty() || !protocol.bytes().all(crate::http::parse::is_tchar) {
            return Err(WebSocketError::InvalidHeader {
                name: "Sec-WebSocket-Protocol",
                detail: protocol.clone(),
            });
        }
    }
    if let Some(origin) = &options.origin {
        if !valid_field_value(origin) {
            return Err(WebSocketError::InvalidHeader {
                name: "Origin",
                detail: origin.clone(),
            });
        }
    }
    let key = base64_encode(key);
    let mut out = Vec::new();
    out.extend_from_slice(b"GET ");
    out.extend_from_slice(url.target.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    out.extend_from_slice(url.host_header.as_bytes());
    out.extend_from_slice(b"\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ");
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(b"\r\nSec-WebSocket-Version: 13\r\n");
    if let Some(origin) = &options.origin {
        out.extend_from_slice(b"Origin: ");
        out.extend_from_slice(origin.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if !options.subprotocols.is_empty() {
        out.extend_from_slice(b"Sec-WebSocket-Protocol: ");
        out.extend_from_slice(options.subprotocols.join(", ").as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    Ok(out)
}

/// Find the end of an HTTP head in `buf`.
pub fn head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|at| at + 4)
}

/// Validate a parsed `101` response against the request that produced it.
///
/// Checks: status and HTTP version, `Upgrade`/`Connection` tokens, exactly one
/// `Sec-WebSocket-Accept` whose decoded bytes equal SHA-1(key || GUID), the
/// version header (if sent), the negotiated subprotocol, and the absence of
/// extensions (this subset does not negotiate any).
///
/// Returns the server's selected subprotocol, if any.
pub fn validate_response(
    response: &http::Response,
    key: &[u8; 16],
    options: &HandshakeOptions,
) -> Result<Option<String>, WebSocketError> {
    if response.version != HttpVersion::Http11 {
        return Err(WebSocketError::InvalidHeader {
            name: "HTTP version",
            detail: response.version.as_str().to_string(),
        });
    }
    if response.status != 101 {
        return Err(WebSocketError::HandshakeNot101 {
            status: response.status,
        });
    }
    if !has_token(&response.headers, "upgrade", "websocket") {
        return Err(WebSocketError::MissingHeader("Upgrade: websocket"));
    }
    if !has_token(&response.headers, "connection", "upgrade") {
        return Err(WebSocketError::MissingHeader("Connection: Upgrade"));
    }
    if let Some(version) = response.headers.get("sec-websocket-version") {
        if version.trim() != "13" {
            return Err(WebSocketError::UnsupportedVersion(
                version.trim().to_string(),
            ));
        }
    }

    let accept_values = response.headers.get_all("sec-websocket-accept");
    if accept_values.len() != 1 {
        return Err(WebSocketError::MissingHeader("Sec-WebSocket-Accept"));
    }
    let expected = websocket_accept(&base64_encode(key));
    let received = accept_values[0].trim();
    let decoded = base64_decode(received)?;
    if decoded != super::crypto::sha1_with_key(key) {
        // `expected` is retained for diagnostics below; byte equality avoids
        // string-format sensitivity (e.g. whitespace already trimmed).
        return Err(WebSocketError::AcceptMismatch {
            expected,
            received: received.to_string(),
        });
    }

    if let Some(extensions) = response.headers.get("sec-websocket-extensions") {
        if !extensions.trim().is_empty() {
            return Err(WebSocketError::UnsupportedExtension(
                extensions.trim().to_string(),
            ));
        }
    }
    let selected = match response.headers.get("sec-websocket-protocol") {
        Some(value) => {
            let selected = value.trim().to_string();
            if !options
                .subprotocols
                .iter()
                .any(|offered| offered == &selected)
            {
                return Err(WebSocketError::UnexpectedSubprotocol(selected));
            }
            Some(selected)
        }
        None => None,
    };
    Ok(selected)
}

fn strip_prefix_ci<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if value.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        Some(&value[prefix.len()..])
    } else {
        None
    }
}

fn has_token(headers: &http::Headers, name: &'static str, token: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .flat_map(|value| value.split(','))
        .any(|value| value.trim().eq_ignore_ascii_case(token))
}
