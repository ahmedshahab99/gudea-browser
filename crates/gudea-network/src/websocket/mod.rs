//! RFC 6455 WebSocket client subset: handshake, frames and a state machine.
//!
//! **Status: Partially implemented (documented subset).** Everything here is
//! first-party Rust with **no `unsafe`** and no new dependencies. The HTTP/1.1,
//! fetch, h2 and other networking code is untouched.
//!
//! # What is implemented
//!
//! * [`crypto`] — first-party, padded Base64 and SHA-1 (no dependency), and
//!   the RFC 6455 `Sec-WebSocket-Accept` derivation.
//! * [`handshake`] — `ws://`/`wss://` URL validation, the GET upgrade request
//!   (`Upgrade`/`Connection`/key/version, optional subprotocols and origin)
//!   and strict validation of the `101` response, including the accept hash,
//!   `Upgrade`/`Connection` tokens, version, subprotocol and extensions.
//! * [`frame`] — FIN/opcode/RSV bits, 7/16/64-bit lengths, deterministic
//!   client masking through an injected [`MaskSource`], strict decoding of
//!   text/binary/ping/pong/close/continuation frames, and typed protocol
//!   errors (bad mask bit, reserved opcode/bits, non-minimal length,
//!   configurable frame cap).
//! * [`connection`] — [`WebSocket`] over any injected `Read + Write` stream:
//!   [`WebSocket::connect`], [`WebSocket::send_text`],
//!   [`WebSocket::send_binary`], [`WebSocket::recv`] returning typed
//!   [`Event`]s, automatic pong replies, fragmentation reassembly, close
//!   handshake and close-status validation.
//!
//! # Explicit non-goals (never faked)
//!
//! * **No TLS wrapper here.** For `wss://`, the caller supplies an already
//!   connected TLS stream (e.g. rustls). This module does no DNS, socket or
//!   certificate work.
//! * **No `permessage-deflate` or any extension negotiation.** A server that
//!   returns `Sec-WebSocket-Extensions` is rejected with
//!   [`WebSocketError::UnsupportedExtension`]; RSV bits must be zero.
//! * **No server role, no HTTP proxying, no multiplexing, no random mask.**
//!   Masks and keys come from injected deterministic sources; a CSPRNG-backed
//!   source should be supplied for production use.
//!
//! # Coverage
//!
//! Handshake, frames, fragmentation, pong replies and close handshake —
//! **Implemented and tested** (deterministic in-memory streams, no network).
//! TLS, compression extensions and server-side roles — **Planned** (see
//! above).

use std::fmt;

pub mod connection;
pub mod crypto;
pub mod frame;
pub mod handshake;

#[cfg(test)]
mod tests;

pub use connection::{
    is_valid_close_code, ClientConfig, Close, Event, Message, Ping, Pong, WebSocket,
    WebSocketState, DEFAULT_MAX_FRAME_LEN, DEFAULT_MAX_MESSAGE_LEN,
};
pub use crypto::{base64_decode, base64_encode, sha1, websocket_accept, websocket_accept_from_key};
pub use frame::{
    decode_frame, decode_frame_with_policy, encode_client_frame, encode_server_frame,
    required_frame_bytes, FixedMask, Frame, MaskPolicy, MaskSource, OpCode, SequenceMask,
};
pub use handshake::{
    build_request, head_end, parse_websocket_url, validate_response, FixedKey, HandshakeOptions,
    KeySource, WebSocketUrl, MAX_HANDSHAKE_BYTES,
};

/// Typed errors for the whole `websocket` module. I/O errors keep their
/// message (not the `io::Error`) so this type stays `PartialEq`/`Eq` and all
/// failure classes remain assertable in deterministic tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebSocketError {
    /// I/O failure on the injected stream (message preserved).
    Io(String),
    /// Lower-level HTTP parse/serialization failure.
    Http(crate::http::HttpError),
    /// The URL is not a valid absolute WebSocket URL.
    InvalidUrl(String),
    /// A non-`ws`/`wss` scheme was supplied.
    UnsupportedScheme(String),
    /// A generated header value is illegal (e.g. CRLF injection).
    InvalidHeader {
        /// Field name.
        name: &'static str,
        /// Rejected value.
        detail: String,
    },
    /// Malformed Base64 input (`Sec-WebSocket-Accept`).
    InvalidBase64(String),
    /// The response status was not `101 Switching Protocols`.
    HandshakeNot101 {
        /// Status actually received.
        status: u16,
    },
    /// A required handshake header (or token) is missing.
    MissingHeader(&'static str),
    /// The response advertised a version other than 13.
    UnsupportedVersion(String),
    /// `Sec-WebSocket-Accept` did not match the expected digest.
    AcceptMismatch {
        /// Expected Base64 value.
        expected: String,
        /// Value received from the server.
        received: String,
    },
    /// The server selected a subprotocol that was not offered.
    UnexpectedSubprotocol(String),
    /// The server requested an extension this subset does not implement.
    UnsupportedExtension(String),
    /// The handshake head exceeded the configured cap.
    HandshakeTooLarge {
        /// Cap in bytes.
        cap: usize,
    },
    /// The stream ended before the handshake head was complete.
    HandshakeTruncated,
    /// Fewer than two bytes were available for a frame header.
    TruncatedFrameHeader {
        /// Bytes available.
        available: usize,
    },
    /// Fewer bytes were available than the frame length requires.
    TruncatedFramePayload {
        /// Total bytes expected.
        expected: usize,
        /// Bytes available.
        available: usize,
    },
    /// RSV1/RSV2/RSV3 were set (extensions are not negotiated).
    ReservedBitsSet(u8),
    /// A reserved opcode nibble was used.
    ReservedOpcode(u8),
    /// The MASK bit did not match the frame's direction.
    MaskBitMismatch {
        /// Required value of the MASK bit.
        expected: bool,
    },
    /// The declared payload length exceeds the configured cap.
    FrameTooLarge {
        /// Declared length.
        len: u64,
        /// Configured cap.
        cap: u64,
    },
    /// A 16/64-bit length form was used where the 7-bit form would fit.
    NonMinimalLength,
    /// A length field was structurally invalid (e.g. 64-bit high bit set).
    InvalidFrameLength,
    /// A control frame was fragmented (FIN clear).
    FragmentedControl,
    /// A control frame payload exceeded 125 bytes.
    ControlPayloadTooLarge {
        /// Payload size.
        len: usize,
    },
    /// A continuation frame arrived with no message in progress.
    UnexpectedContinuation,
    /// A new data frame arrived while a message was still fragmented.
    UnexpectedDataDuringFragmentation,
    /// A text message (possibly reassembled) was not valid UTF-8.
    InvalidUtf8,
    /// A close status code is reserved or out of range.
    InvalidCloseCode(u16),
    /// A close payload was exactly one byte (no valid status code).
    InvalidClosePayload,
    /// Close reason was not valid UTF-8.
    InvalidCloseReason,
    /// A message exceeded the configured reassembly/send cap.
    MessageTooLarge {
        /// Message size.
        len: usize,
        /// Configured cap.
        cap: usize,
    },
    /// The operation is not legal in the current state.
    InvalidState(&'static str),
}

impl fmt::Display for WebSocketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebSocketError::Io(m) => write!(f, "I/O error: {m}"),
            WebSocketError::Http(e) => write!(f, "HTTP error: {e}"),
            WebSocketError::InvalidUrl(u) => write!(f, "invalid WebSocket URL: {u}"),
            WebSocketError::UnsupportedScheme(s) => write!(f, "unsupported scheme: {s}"),
            WebSocketError::InvalidHeader { name, detail } => {
                write!(f, "invalid {name} header value: {detail}")
            }
            WebSocketError::InvalidBase64(s) => write!(f, "invalid Base64: {s}"),
            WebSocketError::HandshakeNot101 { status } => {
                write!(f, "handshake returned HTTP {status}, expected 101")
            }
            WebSocketError::MissingHeader(name) => write!(f, "missing handshake header: {name}"),
            WebSocketError::UnsupportedVersion(v) => {
                write!(f, "unsupported WebSocket version: {v}")
            }
            WebSocketError::AcceptMismatch { expected, received } => {
                write!(
                    f,
                    "Sec-WebSocket-Accept mismatch: expected {expected}, got {received}"
                )
            }
            WebSocketError::UnexpectedSubprotocol(p) => {
                write!(f, "server selected unoffered subprotocol: {p}")
            }
            WebSocketError::UnsupportedExtension(e) => {
                write!(f, "unsupported WebSocket extension: {e}")
            }
            WebSocketError::HandshakeTooLarge { cap } => {
                write!(f, "handshake head exceeds {cap} bytes")
            }
            WebSocketError::HandshakeTruncated => write!(f, "truncated handshake response"),
            WebSocketError::TruncatedFrameHeader { available } => {
                write!(f, "truncated frame header: {available} of 2 bytes")
            }
            WebSocketError::TruncatedFramePayload {
                expected,
                available,
            } => write!(
                f,
                "truncated frame payload: expected {expected} bytes, {available} available"
            ),
            WebSocketError::ReservedBitsSet(bits) => {
                write!(f, "reserved frame bits set: 0x{bits:02x}")
            }
            WebSocketError::ReservedOpcode(op) => write!(f, "reserved opcode: 0x{op:01x}"),
            WebSocketError::MaskBitMismatch { expected } => {
                write!(f, "MASK bit must be {expected}")
            }
            WebSocketError::FrameTooLarge { len, cap } => {
                write!(f, "frame payload {len} exceeds the {cap}-byte cap")
            }
            WebSocketError::NonMinimalLength => write!(f, "non-minimal frame length encoding"),
            WebSocketError::InvalidFrameLength => write!(f, "invalid frame length field"),
            WebSocketError::FragmentedControl => write!(f, "control frame must not be fragmented"),
            WebSocketError::ControlPayloadTooLarge { len } => {
                write!(f, "control payload {len} exceeds 125 bytes")
            }
            WebSocketError::UnexpectedContinuation => {
                write!(f, "continuation frame without a fragmented message")
            }
            WebSocketError::UnexpectedDataDuringFragmentation => {
                write!(f, "new data frame during a fragmented message")
            }
            WebSocketError::InvalidUtf8 => write!(f, "text payload is not valid UTF-8"),
            WebSocketError::InvalidCloseCode(code) => write!(f, "invalid close code: {code}"),
            WebSocketError::InvalidClosePayload => {
                write!(f, "close payload must be empty or at least 2 bytes")
            }
            WebSocketError::InvalidCloseReason => write!(f, "close reason is not valid UTF-8"),
            WebSocketError::MessageTooLarge { len, cap } => {
                write!(f, "message {len} exceeds the {cap}-byte cap")
            }
            WebSocketError::InvalidState(what) => write!(f, "invalid state: {what}"),
        }
    }
}

impl std::error::Error for WebSocketError {}

impl From<std::io::Error> for WebSocketError {
    fn from(e: std::io::Error) -> Self {
        WebSocketError::Io(e.to_string())
    }
}

impl From<crate::http::HttpError> for WebSocketError {
    fn from(e: crate::http::HttpError) -> Self {
        WebSocketError::Http(e)
    }
}
