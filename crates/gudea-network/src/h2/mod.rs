//! HTTP/2 (RFC 9113 / RFC 7541) subset: framing, SETTINGS, HPACK and a
//! single-stream connection state machine.
//!
//! **Status: Partially implemented (documented subset).** Everything here is
//! first-party Rust with **no `unsafe`** and no third-party dependencies. The
//! HTTP/1.1 and fetch code in this crate is untouched.
//!
//! # What is implemented
//!
//! * [`frame`] — the 9-byte frame header and the eight frame types required
//!   for a simple GET: `HEADERS`, `DATA`, `SETTINGS`, `WINDOW_UPDATE`, `PING`,
//!   `GOAWAY`, `RST_STREAM` and `PRIORITY`, plus `Unknown` for forward
//!   compatibility. Encoding and decoding are strict: truncated headers,
//!   truncated payloads, over-large lengths and wrong fixed sizes produce
//!   typed [`H2Error`] values, never panics.
//! * [`settings`] — the client connection preface, SETTINGS construction and
//!   parsing, capped application of `INITIAL_WINDOW_SIZE` / `MAX_FRAME_SIZE`,
//!   SETTINGS/PING ACKs as pure data, and a flow-control `WindowState`.
//! * [`hpack`] — a stateless HPACK subset: static-table indexed fields and
//!   literal fields (without indexing / never indexed) for the conventional
//!   request headers. [`encode_request_headers`] and [`decode_headers`] are
//!   the public pair.
//! * [`connection`] — [`H2Connection`] over any injected `Read + Write`
//!   stream. It performs the handshake, sends a simple GET, receives
//!   `HEADERS` + `DATA`, assembles [`H2FetchResponse`], and turns `GOAWAY` and
//!   `RST_STREAM` into typed errors. No real network is used by the tests.
//! * [`multiplex`] — [`H2Multiplexer`] adds concurrent streams over one
//!   injected `Read + Write` transport: a four-state [`H2Stream`] machine with
//!   per-stream flow-control windows, `HEADERS`/`DATA`/trailers assembly,
//!   `RST_STREAM`/`GOAWAY` recorded as data, and per-stream error isolation.
//!   `pump()` decodes every available frame and dispatches it to the right
//!   stream. The single-stream [`H2Connection`] remains unchanged.
//! * [`session`] — [`H2FetchSession`] is the fetch-facing wrapper over
//!   [`H2Multiplexer`]. `request(method, url, headers, body)` assembles a
//!   typed [`H2FetchResponse`] from HEADERS + DATA; `begin_request`/`pump`/
//!   `take_response` expose concurrent streams. [`ProtocolPreference`]
//!   (`Auto`/`H1Only`/`H2Only`) is policy data checked against the
//!   caller-supplied [`NegotiatedProtocol`]; no ALPN is performed here.
//!   [`crate::fetch::FetchSession`] can opt into h2 through an optional
//!   transport factory; the default path is still HTTP/1.1.
//!
//! # Explicit non-goals (never faked)
//!
//! * **No Huffman coding.** A string literal with the `H` bit set is rejected
//!   with [`H2Error::HuffmanUnsupported`].
//! * **No dynamic HPACK table.** Incremental-indexing representations,
//!   dynamic-table size updates and indices greater than 61 are rejected
//!   with [`H2Error::DynamicTableUnsupported`]. Decoding is stateless.
//! * **No server push** (`PUSH_PROMISE` and `CONTINUATION` are preserved as
//!   opaque `Unknown`/rejected frames; they are not implemented).
//! * **No TLS/ALPN automation.** The injected stream is expected to already
//!   be a trusted byte transport (for example a rustls stream); this module
//!   does not negotiate ALPN or open sockets. The caller reports the
//!   negotiated protocol as data and a [`ProtocolPreference`] decides whether
//!   to use it. No h2c upgrade either.
//! * **No server push.** `PUSH_PROMISE` is preserved as an opaque `Unknown`
//!   frame and never opens a stream.
//! * **No priority tree or scheduling.** `PRIORITY` is encoded/decoded as data
//!   only. No connection migration. [`H2Connection`] itself still handles one
//!   exchange at a time; use [`H2Multiplexer`] for concurrency.
//!
//! # Coverage
//!
//! * Frame model and wire round trips — **Implemented and tested.**
//! * Preface and SETTINGS negotiation, capped limits, ACKs, window
//!   bookkeeping — **Implemented and tested.**
//! * HPACK static-table / literal subset — **Implemented and tested.**
//! * Single-stream GET connection state machine — **Implemented and tested.**
//! * Multiplexed streams, per-stream flow control, trailers, error isolation —
//!   **Implemented and tested.**
//! * Fetch-facing GET/POST session, typed response assembly, protocol
//!   preference decisions, cache/cookie integration — **Implemented and
//!   tested.**
//! * Huffman, dynamic table, push, priority scheduling, TLS/ALPN automation,
//!   h2c upgrade, HTTP/3 — **Planned / non-goals** (see above).

use std::fmt;

pub mod connection;
pub mod frame;
pub mod hpack;
pub mod multiplex;
pub mod session;
pub mod settings;

#[cfg(test)]
mod fetch_session_tests;
#[cfg(test)]
mod multiplex_tests;
#[cfg(test)]
mod tests;

pub use connection::{H2Connection, H2ConnectionState, H2FetchResponse};
pub use frame::{
    data, decode_frame, go_away, headers, ping, ping_ack, priority, rst_stream, window_update,
    Frame, FrameType,
};
pub use hpack::{decode_headers, encode_extra_request_headers, encode_request_headers, HeaderList};
pub use multiplex::{
    H2Multiplexer, H2MultiplexerState, H2Stream, H2StreamError, H2StreamResponse, H2StreamState,
    MAX_STREAM_BODY,
};
pub use session::{H2FetchError, H2FetchSession, NegotiatedProtocol, ProtocolPreference};
pub use settings::{
    client_preface, encode_settings, error_code, settings_ack, PeerSettings, Setting, WindowState,
};

/// The 24-byte HTTP/2 client connection preface (RFC 9113 §3.4).
pub const CLIENT_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// Size of an HTTP/2 frame header: length(3) + type(1) + flags(1) + stream(4).
pub const FRAME_HEADER_LEN: usize = 9;
/// Default and minimum permitted `SETTINGS_MAX_FRAME_SIZE` (RFC 9113 §6.5.2).
pub const DEFAULT_MAX_FRAME_SIZE: u32 = 16_384;
pub const MIN_MAX_FRAME_SIZE: u32 = DEFAULT_MAX_FRAME_SIZE;
/// Largest value `SETTINGS_MAX_FRAME_SIZE` may take (2^24 - 1).
pub const MAX_MAX_FRAME_SIZE: u32 = 16_777_215;
/// Default `SETTINGS_INITIAL_WINDOW_SIZE` (RFC 9113 §6.5.2).
pub const DEFAULT_INITIAL_WINDOW_SIZE: u32 = 65_535;
/// Largest permitted flow-control window (2^31 - 1).
pub const MAX_INITIAL_WINDOW_SIZE: u32 = 2_147_483_647;
/// Upper bound on one decoded HPACK string literal (implementation limit).
pub const MAX_HPACK_STRING_LEN: usize = 64 * 1024;
/// Upper bound on the number of decoded header fields (implementation limit).
pub const MAX_HEADER_FIELDS: usize = 128;
/// Upper bound on the accumulated bytes of header names and values.
pub const MAX_HEADER_LIST_BYTES: usize = 256 * 1024;
/// Upper bound on HPACK integer continuation octets (implementation limit).
pub const MAX_HPACK_INTEGER_OCTETS: usize = 10;

/// Typed errors for the whole `h2` module. I/O failures keep their message
/// (not the `io::Error` itself) so this type stays `PartialEq`/`Eq` and every
/// failure class is assertable in deterministic tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum H2Error {
    /// I/O failure on the injected stream (message preserved).
    Io(String),
    /// Fewer than 9 bytes are available for a frame header.
    TruncatedFrameHeader { available: usize },
    /// The payload is shorter than the length declared in the frame header.
    TruncatedFramePayload { expected: usize, available: usize },
    /// The declared payload length exceeds the permitted maximum.
    PayloadTooLarge { len: usize, limit: u32 },
    /// A frame type with a structured payload got a different size.
    InvalidPayloadLength {
        kind: &'static str,
        len: usize,
        expected: &'static str,
    },
    /// A SETTINGS payload is not a whole number of 6-byte entries.
    InvalidSettingsLength(usize),
    /// The stream identifier is invalid for this frame type.
    InvalidStreamId(u32),
    /// A SETTINGS value lies outside its protocol-defined range.
    InvalidSettingValue { id: u16, value: u32 },
    /// A flag is deliberately unsupported by this subset.
    UnsupportedFlag { frame_type: u8, flag: u8 },
    /// A WINDOW_UPDATE increment was zero (a stream error, RFC 9113 §6.9).
    ZeroWindowUpdateIncrement,
    /// A WINDOW_UPDATE increment had its reserved high bit set.
    WindowUpdateOverflow,
    /// A PRIORITY frame made a stream depend on itself.
    SelfDependency,
    /// Sending/accepting this many octets would overrun a flow-control window.
    FlowControlViolation { available: i64, requested: u32 },
    /// An HPACK block ended in the middle of a representation.
    TruncatedHeaders,
    /// An HPACK integer was malformed or too long.
    InvalidHpackInteger,
    /// HPACK index 0 is invalid for an indexed header field.
    ZeroHpackIndex,
    /// An HPACK index refers to the unsupported dynamic table.
    DynamicTableUnsupported(u64),
    /// An HPACK string literal used Huffman coding (unsupported).
    HuffmanUnsupported,
    /// A header field or block exceeded an implementation limit.
    HeaderLimitExceeded { kind: &'static str, limit: usize },
    /// An encoder input name is outside the supported request subset.
    UnsupportedHeader(String),
    /// A HEADERS frame lacked END_HEADERS (CONTINUATION is unsupported).
    ContinuationUnsupported,
    /// The received client/server preface bytes did not match.
    InvalidPreface,
    /// A frame is not permitted in the current connection state.
    UnexpectedFrame(&'static str),
    /// The peer sent GOAWAY.
    GoAway {
        last_stream_id: u32,
        error_code: u32,
    },
    /// The peer reset a stream with RST_STREAM.
    StreamReset { stream_id: u32, error_code: u32 },
    /// The stream ended before END_STREAM was observed.
    IncompleteResponse,
    /// An assembled response body exceeded the implementation limit.
    ResponseBodyTooLarge { limit: usize },
    /// The requested operation is not legal in the current state.
    InvalidState(&'static str),
}

impl fmt::Display for H2Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            H2Error::Io(m) => write!(f, "I/O error: {m}"),
            H2Error::TruncatedFrameHeader { available } => {
                write!(f, "truncated frame header: {available} of 9 bytes")
            }
            H2Error::TruncatedFramePayload {
                expected,
                available,
            } => write!(
                f,
                "truncated frame payload: expected {expected} bytes, {available} available"
            ),
            H2Error::PayloadTooLarge { len, limit } => {
                write!(f, "frame payload {len} exceeds the {limit}-byte limit")
            }
            H2Error::InvalidPayloadLength {
                kind,
                len,
                expected,
            } => write!(
                f,
                "{kind} frame payload is {len} bytes, expected {expected}"
            ),
            H2Error::InvalidSettingsLength(n) => {
                write!(f, "SETTINGS payload length {n} is not a multiple of 6")
            }
            H2Error::InvalidStreamId(id) => write!(f, "invalid stream identifier {id}"),
            H2Error::InvalidSettingValue { id, value } => {
                write!(f, "invalid value {value} for SETTINGS parameter {id}")
            }
            H2Error::UnsupportedFlag { frame_type, flag } => {
                write!(
                    f,
                    "unsupported flag 0x{flag:02x} on frame type {frame_type}"
                )
            }
            H2Error::ZeroWindowUpdateIncrement => {
                write!(f, "WINDOW_UPDATE increment must not be zero")
            }
            H2Error::WindowUpdateOverflow => {
                write!(f, "WINDOW_UPDATE increment exceeds 2^31-1")
            }
            H2Error::SelfDependency => write!(f, "PRIORITY stream depends on itself"),
            H2Error::FlowControlViolation {
                available,
                requested,
            } => write!(
                f,
                "flow-control window has {available} bytes, {requested} requested"
            ),
            H2Error::TruncatedHeaders => write!(f, "truncated HPACK header block"),
            H2Error::InvalidHpackInteger => write!(f, "invalid HPACK integer encoding"),
            H2Error::ZeroHpackIndex => write!(f, "HPACK index 0 is not a valid field index"),
            H2Error::DynamicTableUnsupported(i) => {
                write!(f, "HPACK dynamic-table index {i} is unsupported")
            }
            H2Error::HuffmanUnsupported => write!(f, "HPACK Huffman coding is unsupported"),
            H2Error::HeaderLimitExceeded { kind, limit } => {
                write!(f, "header {kind} exceeds the {limit}-byte/count limit")
            }
            H2Error::UnsupportedHeader(n) => write!(f, "unsupported header name {n:?}"),
            H2Error::ContinuationUnsupported => {
                write!(
                    f,
                    "CONTINUATION frames (split header blocks) are unsupported"
                )
            }
            H2Error::InvalidPreface => write!(f, "invalid HTTP/2 connection preface"),
            H2Error::UnexpectedFrame(kind) => write!(f, "unexpected {kind} frame"),
            H2Error::GoAway {
                last_stream_id,
                error_code,
            } => write!(
                f,
                "GOAWAY received (last stream {last_stream_id}, error {error_code})"
            ),
            H2Error::StreamReset {
                stream_id,
                error_code,
            } => write!(f, "stream {stream_id} reset with error {error_code}"),
            H2Error::IncompleteResponse => write!(f, "response ended before END_STREAM"),
            H2Error::ResponseBodyTooLarge { limit } => {
                write!(f, "response body exceeds the {limit}-byte limit")
            }
            H2Error::InvalidState(what) => write!(f, "operation not allowed: {what}"),
        }
    }
}

impl std::error::Error for H2Error {}

impl From<std::io::Error> for H2Error {
    fn from(e: std::io::Error) -> Self {
        H2Error::Io(e.to_string())
    }
}
