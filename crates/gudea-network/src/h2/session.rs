//! Fetch-facing HTTP/2 session over an injected, already-trusted transport.
//!
//! **Status: Implemented and tested** with in-memory duplex streams. This
//! module opens no sockets and performs no TLS/ALPN negotiation: the caller
//! supplies a byte transport it has already authenticated, plus the protocol
//! it negotiated, as data. [`H2FetchSession`] speaks HTTP/2 frames on that
//! transport and assembles a typed [`H2FetchResponse`] from HEADERS + DATA.
//!
//! The request header list is split in two: the pseudo-headers plus `accept`
//! and `user-agent` go through the existing strict HPACK-lite
//! [`encode_request_headers`], and any other regular field is emitted as an
//! extra literal-without-indexing block by
//! [`encode_extra_request_headers`]. `host` and hop-by-hop fields are dropped
//! because HTTP/2 uses `:authority` and forbids them (RFC 9113 §8.2.2).
//!
//! Explicit non-goals: ALPN automation, server push, h2c upgrade, HTTP/3,
//! HPACK Huffman/dynamic table and priority scheduling. One session may carry
//! many concurrent streams; [`H2FetchSession::request`] is the blocking
//! one-shot convenience, while [`H2FetchSession::begin_request`],
//! [`H2FetchSession::pump`] and [`H2FetchSession::take_response`] expose the
//! multiplexing explicitly.

use std::fmt;
use std::io::{Read, Write};

use super::{
    encode_extra_request_headers, encode_request_headers, H2Error, H2FetchResponse, H2Multiplexer,
    H2MultiplexerState,
};
use crate::fetch::parse_url;
use crate::http::Method;

/// A caller-supplied policy limiting which protocol may be used.
///
/// This is **policy data only**. Nothing here negotiates ALPN or opens a
/// socket; the caller reports what it negotiated through
/// [`NegotiatedProtocol`] and [`ProtocolPreference::use_h2`] decides whether
/// that result is acceptable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolPreference {
    /// Use whichever protocol the caller negotiated.
    Auto,
    /// HTTP/1.1 only: an h2 transport is a policy violation.
    H1Only,
    /// HTTP/2 only: an HTTP/1.1 transport is a policy violation.
    H2Only,
}

/// The protocol selected out-of-band (for example by ALPN), reported by the
/// caller as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NegotiatedProtocol {
    Http11,
    Http2,
}

/// Typed failures of [`H2FetchSession`]. Every variant is data-only and
/// `PartialEq`/`Eq` so decisions can be asserted in deterministic tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum H2FetchError {
    /// The URL could not be parsed as an `http(s)` URL.
    Url(String),
    /// A caller-supplied field is illegal on this HTTP/2 request path.
    Header(String),
    /// The negotiated protocol conflicts with the configured policy.
    PreferenceViolation {
        preference: ProtocolPreference,
        negotiated: NegotiatedProtocol,
    },
    /// A framing, HPACK, flow-control or I/O failure on the transport.
    Protocol(H2Error),
}

impl fmt::Display for H2FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            H2FetchError::Url(u) => write!(f, "invalid HTTP/2 request URL {u:?}"),
            H2FetchError::Header(h) => write!(f, "invalid HTTP/2 request header {h:?}"),
            H2FetchError::PreferenceViolation {
                preference,
                negotiated,
            } => write!(
                f,
                "protocol preference {preference:?} forbids negotiated {negotiated:?}"
            ),
            H2FetchError::Protocol(e) => write!(f, "HTTP/2 protocol error: {e}"),
        }
    }
}

impl std::error::Error for H2FetchError {}

impl From<H2Error> for H2FetchError {
    fn from(e: H2Error) -> Self {
        H2FetchError::Protocol(e)
    }
}

impl ProtocolPreference {
    /// Decide whether this policy permits an h2 exchange with the reported
    /// negotiated protocol. `Ok(true)` means use HTTP/2, `Ok(false)` means
    /// use HTTP/1.1; a conflict is a typed error, never a silent downgrade.
    pub fn use_h2(self, negotiated: NegotiatedProtocol) -> Result<bool, H2FetchError> {
        match (self, negotiated) {
            (ProtocolPreference::Auto, NegotiatedProtocol::Http2) => Ok(true),
            (ProtocolPreference::Auto, NegotiatedProtocol::Http11) => Ok(false),
            (ProtocolPreference::H1Only, NegotiatedProtocol::Http11) => Ok(false),
            (ProtocolPreference::H2Only, NegotiatedProtocol::Http2) => Ok(true),
            (preference, negotiated) => Err(H2FetchError::PreferenceViolation {
                preference,
                negotiated,
            }),
        }
    }
}

/// Hop-by-hop fields forbidden on an HTTP/2 request (RFC 9113 §8.2.2).
const HOP_BY_HOP: [&str; 4] = ["connection", "keep-alive", "proxy-connection", "upgrade"];

/// A fetch-style HTTP/2 client over one injected `Read + Write` stream.
///
/// It owns an [`H2Multiplexer`], so several requests can be in flight at the
/// same time. The transport is supplied by the caller and is expected to be
/// already trusted and already connected.
#[derive(Debug)]
pub struct H2FetchSession<S> {
    mux: H2Multiplexer<S>,
    preference: ProtocolPreference,
    negotiated: NegotiatedProtocol,
}

impl<S: Read + Write> H2FetchSession<S> {
    /// Wrap a trusted byte transport with a policy and the protocol the
    /// caller already negotiated.
    pub fn new(stream: S, preference: ProtocolPreference, negotiated: NegotiatedProtocol) -> Self {
        H2FetchSession {
            mux: H2Multiplexer::new(stream),
            preference,
            negotiated,
        }
    }

    /// The policy attached to this session.
    pub fn preference(&self) -> ProtocolPreference {
        self.preference
    }

    /// The protocol the caller reported as negotiated.
    pub fn negotiated(&self) -> NegotiatedProtocol {
        self.negotiated
    }

    /// The underlying multiplexer (for state/window inspection).
    pub fn multiplexer(&self) -> &H2Multiplexer<S> {
        &self.mux
    }

    /// Mutable access to the underlying multiplexer.
    pub fn multiplexer_mut(&mut self) -> &mut H2Multiplexer<S> {
        &mut self.mux
    }

    /// The multiplexer's connection state.
    pub fn state(&self) -> H2MultiplexerState {
        self.mux.state()
    }

    /// Consume this session and return its multiplexer.
    pub fn into_inner(self) -> H2Multiplexer<S> {
        self.mux
    }

    /// Check the policy against the reported negotiation. Called by the
    /// other public methods so a forbidden protocol can never be used.
    pub fn check_preference(&self) -> Result<bool, H2FetchError> {
        self.preference.use_h2(self.negotiated)
    }

    /// Write the client preface and SETTINGS if they have not been written.
    /// Idempotent; it never reads from the transport.
    pub fn handshake(&mut self) -> Result<(), H2FetchError> {
        self.check_preference()?;
        if self.mux.state() == H2MultiplexerState::Fresh {
            self.mux.handshake()?;
        }
        Ok(())
    }

    /// Read all currently available frames and dispatch them. Returns the
    /// number of complete frames handled.
    pub fn pump(&mut self) -> Result<usize, H2Error> {
        self.mux.pump()
    }

    /// Open a request stream, encode and send its headers and body, and end
    /// the request side. Returns the stream id for a later
    /// [`H2FetchSession::take_response`].
    ///
    /// `headers` may contain any regular field. Pseudo-headers are derived
    /// from `method` and `url` and must not be supplied by the caller;
    /// `host` and hop-by-hop fields are ignored.
    pub fn begin_request(
        &mut self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<u32, H2FetchError> {
        self.check_preference()?;
        self.handshake()?;
        let parsed = parse_url(url).map_err(|e| H2FetchError::Url(e.to_string()))?;

        let mut core: Vec<(&str, &str)> = vec![
            (":method", method.as_str()),
            (":scheme", parsed.scheme.as_str()),
            (":path", parsed.target.as_str()),
            (":authority", parsed.host_header.as_str()),
        ];
        let mut extra: Vec<(String, String)> = Vec::new();
        for (name, value) in headers {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with(':') {
                return Err(H2FetchError::Header(name.to_string()));
            }
            if lower == "host" || HOP_BY_HOP.contains(&lower.as_str()) {
                continue;
            }
            if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                return Err(H2FetchError::Header(name.to_string()));
            }
            if lower == "accept" || lower == "user-agent" {
                core.push((name, value));
            } else {
                extra.push((lower, value.to_string()));
            }
        }
        let extra_refs: Vec<(&str, &str)> = extra
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();

        let mut block = encode_request_headers(&core)?;
        block.extend_from_slice(&encode_extra_request_headers(&extra_refs)?);
        let stream_id = self.mux.open_request_with_block(block)?;

        if !body.is_empty() {
            let max_frame = self.mux.peer_settings().effective_send_frame_size() as usize;
            let stream_available = self
                .mux
                .stream(stream_id)
                .map(|s| s.send_window().available())
                .unwrap_or(0);
            let available = self.mux.send_window().available().min(stream_available);
            if available <= 0 {
                return Err(H2Error::FlowControlViolation {
                    available,
                    requested: body.len() as u32,
                }
                .into());
            }
            let chunk = max_frame.max(1).min(available as usize);
            for part in body.chunks(chunk) {
                self.mux.push_data(stream_id, part)?;
            }
        }
        self.mux.end_request(stream_id)?;
        Ok(stream_id)
    }

    /// Take a completed response, converting the multiplexer's assembled
    /// [`super::H2StreamResponse`] into the fetch-facing [`H2FetchResponse`].
    /// A second take for the same stream id is a typed error.
    pub fn take_response(&mut self, stream_id: u32) -> Result<H2FetchResponse, H2FetchError> {
        let response = self.mux.take_response(stream_id)?;
        Ok(H2FetchResponse {
            status: response.status,
            headers: response.headers,
            body: response.body,
        })
    }

    /// Issue one complete request/response exchange. Convenience wrapper over
    /// [`H2FetchSession::begin_request`], [`H2FetchSession::pump`] and
    /// [`H2FetchSession::take_response`].
    pub fn request(
        &mut self,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<H2FetchResponse, H2FetchError> {
        let stream_id = self.begin_request(method, url, headers, body)?;
        self.await_complete(stream_id)?;
        self.take_response(stream_id)
    }

    fn await_complete(&mut self, stream_id: u32) -> Result<(), H2FetchError> {
        for _ in 0..256 {
            let handled = self.pump()?;
            let done = self
                .mux
                .stream(stream_id)
                .map_or(false, |s| s.end_stream() || s.is_closed());
            if done {
                return Ok(());
            }
            if handled == 0 {
                break;
            }
        }
        Err(H2Error::IncompleteResponse.into())
    }
}
