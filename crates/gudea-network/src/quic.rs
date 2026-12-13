//! QUIC (RFC 9000) packet/frame **data layer**, an injected transport seam,
//! and a deliberately non-interoperable HTTP/3 request client.
//!
//! **Status: Phase 1 (packet framing + deterministic algorithms) implemented
//! and tested.** This is the layer an HTTP/3 transport would sit on. It is
//! *not* an interoperable QUIC stack and it is *not* HTTP/3 on the wire; the
//! non-claims below are the contract.
//!
//! # Explicit non-claims (never faked)
//!
//! * **No UDP sockets.** [`QuicTransport`] is a seam. The only in-crate
//!   implementation is [`LoopbackQuic`], an in-memory queue pair used by
//!   tests. A real UDP transport is **Phase 2** and is not claimed.
//! * **No cryptography of any kind**: no TLS 1.3 handshake, no ALPN, no
//!   packet protection, no header protection, no key derivation, no AEAD and
//!   no stateless-reset-token verification. Packet numbers are sent in the
//!   clear, so a real QUIC peer cannot decode these packets and this code
//!   cannot decode real QUIC packets.
//! * **No congestion control, no flow-control enforcement, no loss recovery,
//!   no retransmission, no ACK generation, no timers, no connection
//!   migration and no connection-ID management.** `MAX_DATA`,
//!   `MAX_STREAM_DATA`, `DATA_BLOCKED` and `STREAM_DATA_BLOCKED` are codec
//!   data: receiving them changes no state. `NEW_CONNECTION_ID` and
//!   `RETIRE_CONNECTION_ID` are parsed as data (their field layout is
//!   validated); no connection ID is rotated, retired or used for routing.
//! * **No packet coalescing**: one datagram carries exactly one packet here.
//! * **The HTTP/3 client is not interoperable.** Its handshake is a
//!   documented *pseudo-handshake* ([`Http3Client`]), its QPACK subset is
//!   "literal field line with literal name" only (no static or dynamic table
//!   indices, no Huffman coding, no dynamic table, no encoder instructions,
//!   no field-section acknowledgements and no field-section prefix), and every
//!   HTTP/3 frame it does not need is ignored. Wire interoperability is
//!   **not** claimed.
//!
//! # What is implemented
//!
//! * **QUIC variable-length integers** — re-exported from [`crate::http3`]
//!   (RFC 9000 §16), so there is exactly one varint codec in this crate.
//! * **Packet numbers** (RFC 9000 §17.1 / Appendix A.3):
//!   [`encode_packet_number`] / [`encode_truncated_packet_number`],
//!   [`decode_packet_number`] (including the RFC's truncated-PN
//!   reconstruction with wrap-around) and [`packet_number_len`] (minimal
//!   unambiguous length given the largest acknowledged packet).
//! * **Long headers** ([`LongHeader`], RFC 9000 §17.2) for `Initial`,
//!   `0-RTT` and `Handshake`: version, DCID/SCID with validated 1..=20 byte
//!   lengths, the `Initial` token, the length field, a 1..=4 byte truncated
//!   packet number and the opaque payload. The fixed bit is required; the
//!   form bit must select a long header; reserved bits must be zero.
//!   `Retry` (long packet type 3) is rejected with
//!   [`QuicError::UnsupportedPacketType`] because it has no packet number or
//!   length field and is not needed by this slice.
//! * **Short headers** ([`ShortHeader`], RFC 9000 §17.3.1): spin bit, key
//!   phase bit, a caller-supplied DCID length (the short header carries no
//!   DCID length), a 1..=4 byte packet number and the rest of the datagram as
//!   payload. Reserved bits must be zero.
//! * **Frames** ([`Frame`]): `PADDING`, `PING`, `STREAM` (all eight
//!   OFF/LEN/FIN combinations decode; the encoder emits the canonical
//!   OFF-only-when-non-zero, LEN-always form), `MAX_DATA`,
//!   `MAX_STREAM_DATA`, `DATA_BLOCKED`, `STREAM_DATA_BLOCKED`,
//!   `CONNECTION_CLOSE` (transport and application variants, with a capped
//!   reason phrase) and `NEW_CONNECTION_ID` / `RETIRE_CONNECTION_ID` as data.
//!   Unknown frame types are a typed error, not a panic, and not silently
//!   skipped: this layer only carries frames it understands.
//! * **[`StreamAssembler`]** — out-of-order reassembly of `STREAM` payloads
//!   per stream id with duplicate/overlap detection against already-received
//!   bytes, a documented FIN policy, and per-stream buffer + tracked-stream
//!   count caps.
//! * **Transport seam** — [`QuicTransport`] / [`QuicConnection`]: a
//!   synchronous, std-only trait pair so a caller can inject any datagram
//!   transport. [`LoopbackQuic`] is the in-memory fake used by the tests.
//! * **Minimal HTTP/3 request encoding** — [`Http3Client`] drives a
//!   documented pseudo-handshake (client `SETTINGS` on the client control
//!   stream, then the peer's `SETTINGS` on the server control stream), sends
//!   `HEADERS` (a QPACK literal-field-line-with-literal-name block) and
//!   `DATA`, reassembles the response stream and returns [`Http3Response`].
//! * Deterministic tests only: no sockets, no clock, no randomness. The fuzz
//!   loop uses a locally defined SplitMix64 PRNG (the same shape as
//!   `gudea-tests`, duplicated here to avoid a dependency).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::http3::{
    decode_frame_header, decode_varint, encode_frame_header, encode_varint, FrameHeader, FrameType,
    H3Error,
};

/// Re-export of the crate's single QUIC varint codec (RFC 9000 §16).
pub use crate::http3::{decode_u64, encode_u64, MAX_VARINT_VALUE};

// ---------------------------------------------------------------------
// Sizes and protocol constants
// ---------------------------------------------------------------------

/// QUIC version 1 (RFC 9000 §15). The only version this layer encodes, and
/// the only version it decodes: anything else is
/// [`QuicError::UnsupportedVersion`].
pub const QUIC_VERSION_1: u32 = 0x0000_0001;

/// Shortest connection ID a packet may carry (RFC 9000 §17.2).
pub const MIN_CID_LEN: usize = 1;
/// Longest connection ID a packet may carry (RFC 9000 §17.2).
pub const MAX_CID_LEN: usize = 20;
/// Length of a `NEW_CONNECTION_ID` stateless reset token (RFC 9000 §19.15).
pub const STATELESS_RESET_TOKEN_LEN: usize = 16;
/// Shortest truncated packet number this layer encodes or decodes.
pub const MIN_PACKET_NUMBER_LEN: u8 = 1;
/// Longest truncated packet number this layer encodes or decodes.
pub const MAX_PACKET_NUMBER_LEN: u8 = 4;
/// Upper bound on a `CONNECTION_CLOSE` reason phrase (implementation limit).
pub const MAX_REASON_PHRASE_LEN: usize = 1024;
/// Default per-stream reassembly cap for [`StreamAssembler`].
pub const MAX_STREAM_BUFFER_PER_STREAM: usize = 256 * 1024;
/// Default cap on the number of streams tracked by [`StreamAssembler`].
pub const MAX_TRACKED_STREAMS: usize = 64;

/// Frame type `PADDING` (RFC 9000 §19.1).
pub const QUIC_FRAME_PADDING: u64 = 0x00;
/// Frame type `PING` (RFC 9000 §19.2).
pub const QUIC_FRAME_PING: u64 = 0x01;
/// Base frame type for `STREAM` (RFC 9000 §19.8); the low three bits are the
/// OFF (0x04), LEN (0x02) and FIN (0x01) flags.
pub const QUIC_FRAME_STREAM: u64 = 0x08;
/// Frame type `MAX_DATA` (RFC 9000 §19.9).
pub const QUIC_FRAME_MAX_DATA: u64 = 0x10;
/// Frame type `MAX_STREAM_DATA` (RFC 9000 §19.10).
pub const QUIC_FRAME_MAX_STREAM_DATA: u64 = 0x11;
/// Frame type `DATA_BLOCKED` (RFC 9000 §19.12).
pub const QUIC_FRAME_DATA_BLOCKED: u64 = 0x14;
/// Frame type `STREAM_DATA_BLOCKED` (RFC 9000 §19.13).
pub const QUIC_FRAME_STREAM_DATA_BLOCKED: u64 = 0x15;
/// Frame type `NEW_CONNECTION_ID` (RFC 9000 §19.15), data only.
pub const QUIC_FRAME_NEW_CONNECTION_ID: u64 = 0x18;
/// Frame type `RETIRE_CONNECTION_ID` (RFC 9000 §19.16), data only.
pub const QUIC_FRAME_RETIRE_CONNECTION_ID: u64 = 0x19;
/// Frame type `CONNECTION_CLOSE` for transport errors (RFC 9000 §19.19).
pub const QUIC_FRAME_CONNECTION_CLOSE_TRANSPORT: u64 = 0x1c;
/// Frame type `CONNECTION_CLOSE` for application errors (RFC 9000 §19.19).
pub const QUIC_FRAME_CONNECTION_CLOSE_APPLICATION: u64 = 0x1d;

/// Largest datagram the in-memory loopback transport accepts.
pub const MAX_LOOPBACK_DATAGRAM: usize = 65_535;
/// Largest number of queued datagrams per loopback direction.
pub const MAX_LOOPBACK_QUEUE: usize = 1024;

// ---------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------

/// Typed errors for the whole `quic` module, in the same style as
/// [`crate::h2::H2Error`]: every failure class is assertable in
/// deterministic tests and no input can make a decoder panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuicError {
    /// The shared varint codec (RFC 9000 §16) rejected the input.
    Varint(H3Error),
    /// Fewer bytes than a packet field needs. `needed` and `available` are
    /// relative to the field position, except for a truncated packet payload,
    /// which reports the total packet length and the datagram length.
    TruncatedPacket {
        /// Bytes the field or packet requires.
        needed: usize,
        /// Bytes actually available.
        available: usize,
    },
    /// A packet declared a length field larger than the datagram.
    PacketTooLong,
    /// A truncated packet number length outside 1..=4.
    InvalidPacketNumberLength(u8),
    /// A truncated packet number value does not fit in its declared length.
    PacketNumberOutOfRange {
        /// The truncated value read from the wire.
        value: u64,
        /// Declared packet number length in bytes (1..=4).
        len: u8,
    },
    /// The long header length field is smaller than its own packet number.
    InvalidPacketLength {
        /// Declared length value in bytes.
        length: usize,
        /// Declared packet number length in bytes.
        packet_number_len: u8,
    },
    /// The first byte of a long header has the form bit clear.
    NotALongHeader,
    /// The first byte of a short header has the form bit set.
    NotAShortHeader,
    /// The fixed bit (0x40) was zero, which RFC 9000 §17.2 forbids.
    FixedBitNotSet,
    /// Reserved header bits were non-zero; a receiver must treat this as a
    /// connection error (RFC 9000 §17.2 / §17.3.1).
    ReservedBitsSet,
    /// Long packet type 3 (`Retry`) or another unsupported type.
    UnsupportedPacketType(u8),
    /// A version other than [`QUIC_VERSION_1`].
    UnsupportedVersion(u32),
    /// A datagram held more than one packet (coalescing is unsupported) or
    /// trailing bytes after a packet.
    UnexpectedDatagramLength {
        /// Bytes consumed by the decoded packet.
        consumed: usize,
        /// Datagram length in bytes.
        len: usize,
    },
    /// The destination connection ID of a received packet is not this
    /// endpoint's source connection ID.
    UnexpectedConnectionId,
    /// A connection ID length outside 1..=20.
    InvalidCidLength {
        /// Which connection ID (for diagnostics).
        what: &'static str,
        /// The offending length.
        len: usize,
    },
    /// An `Initial` header was encoded without its (possibly empty) token.
    MissingToken,
    /// A token was supplied for a packet type that has no token field.
    UnexpectedToken,
    /// A frame was truncated in a named field; `needed` and `available` are
    /// relative to that field's position.
    TruncatedFrame {
        /// Frame name, e.g. `"STREAM"`.
        frame: &'static str,
        /// Bytes the field or frame requires.
        needed: usize,
        /// Bytes actually available.
        available: usize,
    },
    /// A frame type this slice does not implement.
    UnknownFrameType(u64),
    /// A frame field was inconsistent with the variant (e.g. an application
    /// `CONNECTION_CLOSE` carrying a transport `frame_type`).
    InvalidFrameField {
        /// Frame name.
        frame: &'static str,
        /// Field name.
        field: &'static str,
    },
    /// A `CONNECTION_CLOSE` reason phrase exceeded [`MAX_REASON_PHRASE_LEN`].
    ReasonTooLong {
        /// Supplied length in bytes.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// `NEW_CONNECTION_ID.retire_prior_to` was greater than its sequence
    /// number, which RFC 9000 §19.15 forbids.
    RetirePriorToExceedsSequence {
        /// The sequence number field.
        sequence: u64,
        /// The retire-prior-to field.
        retire_prior_to: u64,
    },
    /// A stream offset plus data length overflowed `u64`.
    StreamOffsetOverflow,
    /// A frame or header field was not legal for the operation.
    InvalidState(&'static str),
    /// The assembler is tracking its maximum number of streams.
    StreamLimitExceeded {
        /// The configured limit.
        limit: usize,
    },
    /// A stream's reassembly buffer would exceed its cap.
    StreamBufferLimitExceeded {
        /// Stream id.
        stream_id: u64,
        /// Bytes already buffered.
        buffered: usize,
        /// The configured cap.
        limit: usize,
    },
    /// Duplicated stream bytes disagreed with bytes already received.
    ConflictingStreamData {
        /// Stream id.
        stream_id: u64,
        /// Absolute offset where the disagreement starts.
        offset: u64,
    },
    /// A second FIN disagreed about where the stream ends.
    ConflictingFin {
        /// Stream id.
        stream_id: u64,
        /// The FIN offset already recorded.
        existing: u64,
        /// The FIN offset in this frame.
        received: u64,
    },
    /// A stream frame carried data at or beyond the recorded FIN offset.
    DataAfterFin {
        /// Stream id.
        stream_id: u64,
        /// Offset of the offending data.
        offset: u64,
        /// End offset of the offending data.
        end: u64,
        /// The recorded FIN offset.
        fin_offset: u64,
    },
    /// A FIN offset lay before bytes that had already been received.
    FinBeforeKnownData {
        /// Stream id.
        stream_id: u64,
        /// The FIN offset in this frame.
        fin_offset: u64,
        /// End offset of the bytes already buffered.
        data_end: u64,
    },
    /// A stream that already completed received more data.
    StreamAlreadyFinished(u64),
    /// The injected transport has no datagram queued (non-blocking fake).
    WouldBlock,
    /// The connection is closed, locally or by the peer.
    ConnectionClosed,
    /// The peer sent `CONNECTION_CLOSE`.
    ConnectionClosedByPeer {
        /// The peer's error code.
        error_code: u64,
        /// The peer's reason phrase, lossily decoded as UTF-8.
        reason: String,
    },
    /// A supplied receive buffer is smaller than the queued datagram.
    BufferTooSmall {
        /// Datagram length.
        len: usize,
        /// Buffer capacity.
        capacity: usize,
    },
    /// A datagram exceeded the loopback transport's size limit.
    DatagramTooLarge {
        /// Datagram length.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// The loopback queue is full.
    QueueFull {
        /// The configured limit.
        limit: usize,
    },
    /// `connect` was called twice on one transport handle.
    AlreadyConnected,
    /// An operation needs a connection that has not been opened.
    NotConnected,
    /// A transport-level failure reported by the injected implementation, or
    /// an internal invariant of the fake transport failed.
    Transport(String),
    /// The pseudo-handshake did not observe the peer's `SETTINGS`.
    HandshakePending {
        /// Datagrams examined before giving up.
        datagrams: usize,
    },
    /// The response did not complete within the datagram budget.
    ResponseTimeout {
        /// The request stream id.
        stream_id: u64,
        /// Datagrams examined before giving up.
        datagrams: usize,
    },
    /// The HTTP/3 packet payload exceeded the implementation limit.
    FramePayloadTooLarge {
        /// Payload length.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// A QPACK prefixed integer overflowed or ran past the cap.
    QpackIntegerOverflow,
    /// A QPACK string literal used Huffman coding (unsupported).
    QpackHuffmanUnsupported,
    /// A QPACK representation other than a literal field line with literal
    /// name (unsupported).
    QpackUnsupportedRepresentation(u8),
    /// A QPACK header block ended mid-representation.
    TruncatedHeaderBlock,
    /// A QPACK header field name was not a lowercase ASCII token.
    InvalidHeaderName(String),
    /// A QPACK header field value was not printable ASCII.
    InvalidHeaderValue(String),
    /// A header block exceeded the implementation limit.
    HeaderBlockTooLarge {
        /// Block length.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// A header block carried more fields than the implementation allows.
    TooManyHeaderFields {
        /// The configured limit.
        limit: usize,
    },
    /// A `:status` value was not a three-digit status code.
    InvalidStatus(String),
    /// The response headers contained no `:status`.
    MissingStatus,
    /// A second `SETTINGS` frame arrived on the control stream.
    DuplicateSettings,
    /// The control-stream reassembly buffer exceeded its cap.
    ControlStreamTooLarge {
        /// Buffered length.
        len: usize,
        /// The configured limit.
        limit: usize,
    },
    /// A `SETTINGS` payload carried more parameters than the implementation
    /// allows.
    TooManySettings {
        /// The configured limit.
        limit: usize,
    },
}

impl fmt::Display for QuicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QuicError::Varint(e) => write!(f, "varint error: {e}"),
            QuicError::TruncatedPacket { needed, available } => write!(
                f,
                "truncated QUIC packet: need {needed} byte(s), {available} available"
            ),
            QuicError::PacketTooLong => write!(f, "QUIC packet length overflows the datagram"),
            QuicError::InvalidPacketNumberLength(len) => {
                write!(f, "packet number length {len} is outside 1..=4")
            }
            QuicError::PacketNumberOutOfRange { value, len } => write!(
                f,
                "truncated packet number {value} does not fit in {len} byte(s)"
            ),
            QuicError::InvalidPacketLength {
                length,
                packet_number_len,
            } => write!(
                f,
                "packet length {length} is smaller than the {packet_number_len}-byte packet number"
            ),
            QuicError::NotALongHeader => write!(f, "first byte does not select a long header"),
            QuicError::NotAShortHeader => write!(f, "first byte does not select a short header"),
            QuicError::FixedBitNotSet => write!(f, "QUIC fixed bit is not set"),
            QuicError::ReservedBitsSet => write!(f, "QUIC reserved header bits are not zero"),
            QuicError::UnsupportedPacketType(ty) => {
                write!(
                    f,
                    "unsupported long packet type {ty} (Retry is not implemented)"
                )
            }
            QuicError::UnsupportedVersion(v) => write!(f, "unsupported QUIC version 0x{v:08x}"),
            QuicError::UnexpectedDatagramLength { consumed, len } => write!(
                f,
                "datagram has {len} byte(s) but one packet consumed {consumed}"
            ),
            QuicError::UnexpectedConnectionId => {
                write!(f, "packet destination connection ID does not match")
            }
            QuicError::InvalidCidLength { what, len } => {
                write!(f, "{what} connection ID length {len} is outside 1..=20")
            }
            QuicError::MissingToken => write!(f, "Initial packet has no token field value"),
            QuicError::UnexpectedToken => {
                write!(f, "only Initial packets carry a token field")
            }
            QuicError::TruncatedFrame {
                frame,
                needed,
                available,
            } => write!(
                f,
                "truncated {frame} frame: need {needed} byte(s), {available} available"
            ),
            QuicError::UnknownFrameType(ty) => write!(f, "unsupported QUIC frame type 0x{ty:x}"),
            QuicError::InvalidFrameField { frame, field } => {
                write!(f, "{frame} frame has an invalid {field} field")
            }
            QuicError::ReasonTooLong { len, limit } => {
                write!(f, "reason phrase is {len} bytes, limit {limit}")
            }
            QuicError::RetirePriorToExceedsSequence {
                sequence,
                retire_prior_to,
            } => write!(
                f,
                "NEW_CONNECTION_ID retire_prior_to {retire_prior_to} exceeds sequence {sequence}"
            ),
            QuicError::StreamOffsetOverflow => write!(f, "stream offset plus length overflowed"),
            QuicError::InvalidState(what) => write!(f, "operation not allowed: {what}"),
            QuicError::StreamLimitExceeded { limit } => {
                write!(f, "the assembler already tracks {limit} stream(s)")
            }
            QuicError::StreamBufferLimitExceeded {
                stream_id,
                buffered,
                limit,
            } => write!(
                f,
                "stream {stream_id} already buffers {buffered} byte(s), limit {limit}"
            ),
            QuicError::ConflictingStreamData { stream_id, offset } => write!(
                f,
                "stream {stream_id} duplicated offset {offset} with different bytes"
            ),
            QuicError::ConflictingFin {
                stream_id,
                existing,
                received,
            } => write!(
                f,
                "stream {stream_id} FIN offset {received} conflicts with the recorded {existing}"
            ),
            QuicError::DataAfterFin {
                stream_id,
                offset,
                end,
                fin_offset,
            } => write!(
                f,
                "stream {stream_id} data {offset}..{end} lies beyond FIN offset {fin_offset}"
            ),
            QuicError::FinBeforeKnownData {
                stream_id,
                fin_offset,
                data_end,
            } => write!(
                f,
                "stream {stream_id} FIN offset {fin_offset} precedes buffered data ending at {data_end}"
            ),
            QuicError::StreamAlreadyFinished(id) => {
                write!(f, "stream {id} already finished")
            }
            QuicError::WouldBlock => write!(f, "the transport has no datagram queued"),
            QuicError::ConnectionClosed => write!(f, "the QUIC connection is closed"),
            QuicError::ConnectionClosedByPeer { error_code, reason } => write!(
                f,
                "peer closed the connection with code {error_code}: {reason}"
            ),
            QuicError::BufferTooSmall { len, capacity } => write!(
                f,
                "receive buffer of {capacity} bytes cannot hold a {len}-byte datagram"
            ),
            QuicError::DatagramTooLarge { len, limit } => {
                write!(f, "datagram of {len} bytes exceeds the {limit}-byte limit")
            }
            QuicError::QueueFull { limit } => {
                write!(f, "transport queue is full ({limit} datagrams)")
            }
            QuicError::AlreadyConnected => write!(f, "the transport is already connected"),
            QuicError::NotConnected => write!(f, "the QUIC client is not connected"),
            QuicError::Transport(m) => write!(f, "transport error: {m}"),
            QuicError::HandshakePending { datagrams } => write!(
                f,
                "peer SETTINGS not received after {datagrams} datagram(s)"
            ),
            QuicError::ResponseTimeout {
                stream_id,
                datagrams,
            } => write!(
                f,
                "response on stream {stream_id} incomplete after {datagrams} datagram(s)"
            ),
            QuicError::FramePayloadTooLarge { len, limit } => {
                write!(
                    f,
                    "frame payload of {len} bytes exceeds the {limit}-byte limit"
                )
            }
            QuicError::QpackIntegerOverflow => write!(f, "QPACK integer overflow"),
            QuicError::QpackHuffmanUnsupported => {
                write!(f, "QPACK Huffman-coded strings are unsupported")
            }
            QuicError::QpackUnsupportedRepresentation(first) => write!(
                f,
                "QPACK representation 0x{first:02x} is unsupported (literal name only)"
            ),
            QuicError::TruncatedHeaderBlock => write!(f, "truncated QPACK header block"),
            QuicError::InvalidHeaderName(name) => {
                write!(f, "invalid QPACK header field name {name:?}")
            }
            QuicError::InvalidHeaderValue(value) => {
                write!(f, "invalid QPACK header field value {value:?}")
            }
            QuicError::HeaderBlockTooLarge { len, limit } => {
                write!(
                    f,
                    "header block of {len} bytes exceeds the {limit}-byte limit"
                )
            }
            QuicError::TooManyHeaderFields { limit } => {
                write!(f, "header block has more than {limit} fields")
            }
            QuicError::InvalidStatus(value) => {
                write!(f, "invalid HTTP/3 status value {value:?}")
            }
            QuicError::MissingStatus => write!(f, "response headers contained no :status"),
            QuicError::DuplicateSettings => {
                write!(f, "a second SETTINGS frame arrived on the control stream")
            }
            QuicError::ControlStreamTooLarge { len, limit } => write!(
                f,
                "control-stream buffer of {len} bytes exceeds the {limit}-byte limit"
            ),
            QuicError::TooManySettings { limit } => {
                write!(f, "SETTINGS payload has more than {limit} parameters")
            }
        }
    }
}

impl std::error::Error for QuicError {}

impl From<H3Error> for QuicError {
    fn from(e: H3Error) -> Self {
        QuicError::Varint(e)
    }
}

// ---------------------------------------------------------------------
// Packet numbers (RFC 9000 §17.1 and Appendix A.3)
// ---------------------------------------------------------------------

/// Validate a packet number length in bytes (`1..=4`).
fn check_packet_number_len(len: u8) -> Result<(), QuicError> {
    if (MIN_PACKET_NUMBER_LEN..=MAX_PACKET_NUMBER_LEN).contains(&len) {
        Ok(())
    } else {
        Err(QuicError::InvalidPacketNumberLength(len))
    }
}

/// Encode `pn` as a truncated packet number of exactly `len` bytes
/// (big-endian, low-order bytes).
///
/// This is the wire encoding only: the *receiver* must reconstruct the full
/// value with [`decode_packet_number`] relative to its largest received
/// packet number. [`packet_number_len`] chooses a length that makes that
/// reconstruction unambiguous.
pub fn encode_truncated_packet_number(pn: u64, len: u8) -> Result<Vec<u8>, QuicError> {
    check_packet_number_len(len)?;
    let n = usize::from(len);
    Ok(pn.to_be_bytes()[8 - n..].to_vec())
}

/// Reconstruct a full packet number from a truncated one, following the
/// pseudocode in RFC 9000 Appendix A.3.
///
/// `largest_received` is the largest packet number successfully received and
/// decoded on this packet number space so far (RFC 9000 §17.1: "the largest
/// packet number ... that has been successfully processed"), or `None` before
/// any packet. The algorithm picks the candidate closest to `expected =
/// largest_received + 1` in the circular window of the truncated width, which
/// is what makes wrap-around work: with `largest_received = 254`, a one-byte
/// `0xff` decodes to `255`, and the next one-byte `0x00` (with
/// `largest_received = 255`) decodes to `256`.
pub fn decode_packet_number(
    truncated: u64,
    len: u8,
    largest_received: Option<u64>,
) -> Result<u64, QuicError> {
    check_packet_number_len(len)?;
    let width = 1u64 << (8 * u32::from(len));
    if truncated >= width {
        return Err(QuicError::PacketNumberOutOfRange {
            value: truncated,
            len,
        });
    }
    if let Some(largest) = largest_received {
        if largest > MAX_VARINT_VALUE {
            return Err(QuicError::PacketNumberOutOfRange {
                value: largest,
                len,
            });
        }
    }
    let pn_win = 1u64 << (8 * u32::from(len));
    let pn_hwin = pn_win / 2;
    let pn_mask = pn_win - 1;
    let expected = largest_received.map_or(0, |largest| largest + 1);
    let mut candidate = (expected & !pn_mask) | truncated;
    if candidate + pn_hwin <= expected && candidate < MAX_VARINT_VALUE {
        candidate += pn_win;
    } else if candidate > expected + pn_hwin && candidate >= pn_win {
        candidate -= pn_win;
    }
    Ok(candidate)
}

/// Choose the shortest packet number length (1..=4 bytes) that lets a receiver
/// reconstruct `pn` given `largest_acked` (RFC 9000 §17.1: enough bits to
/// encode at least twice the number of outstanding packets).
///
/// `None` means "no packet has been acknowledged yet" and is treated as
/// `largest_acked = -1`, i.e. every packet sent so far is outstanding.
pub fn packet_number_len(pn: u64, largest_acked: Option<u64>) -> u8 {
    let num_unacked = match largest_acked {
        Some(largest) if pn > largest => pn - largest,
        Some(_) => 0,
        None => pn.saturating_add(1),
    };
    for len in MIN_PACKET_NUMBER_LEN..=MAX_PACKET_NUMBER_LEN {
        // `window > 2 * num_unacked` without an overflowing multiply: every
        // window is a power of two, so half of it is exact.
        if (1u64 << (8 * u32::from(len))) / 2 > num_unacked {
            return len;
        }
    }
    MAX_PACKET_NUMBER_LEN
}

/// Encode `pn` at the shortest length that is unambiguous given
/// `largest_acked`, returning `(bytes, len)`.
///
/// This is the send-side dual of [`decode_packet_number`]: the sender widens
/// the packet number only as far as the outstanding range requires, and the
/// receiver reconstructs the full value from its own `largest_received`.
pub fn encode_packet_number(
    pn: u64,
    largest_acked: Option<u64>,
) -> Result<(Vec<u8>, u8), QuicError> {
    let len = packet_number_len(pn, largest_acked);
    Ok((encode_truncated_packet_number(pn, len)?, len))
}

// ---------------------------------------------------------------------
// Packet headers
// ---------------------------------------------------------------------

/// A long header packet type (RFC 9000 §17.2): the two type bits `0b00`,
/// `0b01` and `0b10`. `0b11` (`Retry`) is not represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PacketType {
    /// `Initial` — carries the client's first flight and the token field.
    Initial,
    /// `0-RTT` — carries early data.
    ZeroRtt,
    /// `Handshake` — carries the TLS handshake.
    Handshake,
}

impl PacketType {
    /// Map the two type bits to a packet type. `3` (`Retry`) is not
    /// implemented and returns `None`.
    pub const fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            0 => Some(PacketType::Initial),
            1 => Some(PacketType::ZeroRtt),
            2 => Some(PacketType::Handshake),
            _ => None,
        }
    }

    /// The two type bits for this packet type.
    pub const fn as_bits(self) -> u8 {
        match self {
            PacketType::Initial => 0,
            PacketType::ZeroRtt => 1,
            PacketType::Handshake => 2,
        }
    }

    /// A short name for diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            PacketType::Initial => "Initial",
            PacketType::ZeroRtt => "0-RTT",
            PacketType::Handshake => "Handshake",
        }
    }
}

/// A little endian-free cursor over a byte slice with typed truncation errors.
/// Private: the packet and frame decoders share it.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], QuicError> {
        let available = self.remaining();
        if available < n {
            return Err(QuicError::TruncatedPacket {
                needed: n,
                available,
            });
        }
        let Some(end) = self.pos.checked_add(n) else {
            return Err(QuicError::TruncatedPacket {
                needed: usize::MAX,
                available,
            });
        };
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn take_varint(&mut self) -> Result<u64, QuicError> {
        let (value, consumed) = decode_varint(&self.data[self.pos..])?;
        self.pos += consumed;
        Ok(value)
    }
}

/// Read a big-endian unsigned integer of 1..=8 bytes.
fn be_uint(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte))
}

/// A decoded long header packet (RFC 9000 §17.2): `Initial`, `0-RTT` or
/// `Handshake`.
///
/// The payload is opaque bytes. This type performs no cryptography, so in a
/// real QUIC stack the payload would still be packet-protected; here it is
/// plain data (see the module non-claims).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongHeader {
    /// Which long packet type this is.
    pub packet_type: PacketType,
    /// Version field ([`QUIC_VERSION_1`] is the only supported value).
    pub version: u32,
    /// Destination connection ID (1..=20 bytes).
    pub dcid: Vec<u8>,
    /// Source connection ID (1..=20 bytes).
    pub scid: Vec<u8>,
    /// The token field: `Some` for `Initial` (possibly empty), `None`
    /// otherwise.
    pub token: Option<Vec<u8>>,
    /// Truncated packet number length in bytes (1..=4).
    pub packet_number_len: u8,
    /// Reconstructed packet number.
    pub packet_number: u64,
    /// Opaque payload after the packet number.
    pub payload: Vec<u8>,
}

impl LongHeader {
    /// Encode this header and payload. The length field is derived from the
    /// packet number length and payload; reserved bits are always zero.
    ///
    /// Errors: unsupported version, a CID length outside 1..=20, a packet
    /// number length outside 1..=4, an `Initial` without a token value or a
    /// non-`Initial` with one.
    pub fn encode(&self) -> Result<Vec<u8>, QuicError> {
        encode_long_header(self)
    }

    /// Decode a long header packet from the front of `input`, returning the
    /// header and the number of bytes consumed (the end of this packet).
    ///
    /// `largest_received` is used to reconstruct the truncated packet number.
    /// A short header, a clear fixed bit, non-zero reserved bits, an
    /// unsupported version or a truncated field is a typed error.
    pub fn decode(
        input: &[u8],
        largest_received: Option<u64>,
    ) -> Result<(LongHeader, usize), QuicError> {
        decode_long_header(input, largest_received)
    }
}

/// Encode a [`LongHeader`] packet (header + payload).
pub fn encode_long_header(header: &LongHeader) -> Result<Vec<u8>, QuicError> {
    check_packet_number_len(header.packet_number_len)?;
    if header.version != QUIC_VERSION_1 {
        return Err(QuicError::UnsupportedVersion(header.version));
    }
    if header.packet_type != PacketType::Initial && header.token.is_some() {
        return Err(QuicError::UnexpectedToken);
    }
    if header.packet_type == PacketType::Initial && header.token.is_none() {
        return Err(QuicError::MissingToken);
    }

    let mut out = Vec::with_capacity(64 + header.payload.len());
    let mut first = 0x80 | 0x40 | (header.packet_type.as_bits() << 4);
    first |= header.packet_number_len - 1;
    out.push(first);
    out.extend_from_slice(&header.version.to_be_bytes());
    write_cid(&mut out, &header.dcid, "destination")?;
    write_cid(&mut out, &header.scid, "source")?;
    if let Some(token) = &header.token {
        out.extend_from_slice(&encode_varint(token.len() as u64)?);
        out.extend_from_slice(token);
    }
    let payload_len = usize::from(header.packet_number_len) + header.payload.len();
    out.extend_from_slice(&encode_varint(payload_len as u64)?);
    out.extend_from_slice(&encode_truncated_packet_number(
        header.packet_number,
        header.packet_number_len,
    )?);
    out.extend_from_slice(&header.payload);
    Ok(out)
}

/// Decode a long header packet from the front of `input`.
pub fn decode_long_header(
    input: &[u8],
    largest_received: Option<u64>,
) -> Result<(LongHeader, usize), QuicError> {
    let mut reader = Reader::new(input);
    let first = reader.take(1)?[0];
    if first & 0x80 == 0 {
        return Err(QuicError::NotALongHeader);
    }
    if first & 0x40 == 0 {
        return Err(QuicError::FixedBitNotSet);
    }
    let type_bits = (first >> 4) & 0x03;
    let Some(packet_type) = PacketType::from_bits(type_bits) else {
        return Err(QuicError::UnsupportedPacketType(type_bits));
    };
    if first & 0x0c != 0 {
        return Err(QuicError::ReservedBitsSet);
    }
    let packet_number_len = (first & 0x03) + 1;

    let version_bytes = reader.take(4)?;
    let version = u32::from_be_bytes([
        version_bytes[0],
        version_bytes[1],
        version_bytes[2],
        version_bytes[3],
    ]);
    if version != QUIC_VERSION_1 {
        return Err(QuicError::UnsupportedVersion(version));
    }
    let dcid = read_cid(&mut reader, "destination")?;
    let scid = read_cid(&mut reader, "source")?;
    let token = if packet_type == PacketType::Initial {
        let token_len = reader.take_varint()?;
        let token_len = usize::try_from(token_len).map_err(|_| QuicError::PacketTooLong)?;
        Some(reader.take(token_len)?.to_vec())
    } else {
        None
    };
    let length = reader.take_varint()?;
    let length = usize::try_from(length).map_err(|_| QuicError::PacketTooLong)?;
    if length < usize::from(packet_number_len) {
        return Err(QuicError::InvalidPacketLength {
            length,
            packet_number_len,
        });
    }
    let packet_start = reader.pos;
    let Some(packet_end) = packet_start.checked_add(length) else {
        return Err(QuicError::PacketTooLong);
    };
    if packet_end > input.len() {
        return Err(QuicError::TruncatedPacket {
            needed: packet_end,
            available: input.len(),
        });
    }
    let pn_bytes = reader.take(usize::from(packet_number_len))?;
    let truncated = be_uint(pn_bytes);
    let packet_number = decode_packet_number(truncated, packet_number_len, largest_received)?;
    let payload = input[reader.pos..packet_end].to_vec();
    Ok((
        LongHeader {
            packet_type,
            version,
            dcid,
            scid,
            token,
            packet_number_len,
            packet_number,
            payload,
        },
        packet_end,
    ))
}

/// A decoded short header packet (RFC 9000 §17.3.1).
///
/// The short header has no connection ID length field, so the decoder is told
/// how many bytes the peer's destination CID occupies; the encoder validates
/// that this packet's `dcid` is 1..=20 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortHeader {
    /// The spin bit (latency signal; carried as data only).
    pub spin: bool,
    /// The key phase bit (carried as data only; no key update exists here).
    pub key_phase: bool,
    /// Destination connection ID (1..=20 bytes).
    pub dcid: Vec<u8>,
    /// Truncated packet number length in bytes (1..=4).
    pub packet_number_len: u8,
    /// Reconstructed packet number.
    pub packet_number: u64,
    /// The rest of the datagram (short headers have no length field).
    pub payload: Vec<u8>,
}

impl ShortHeader {
    /// Encode this header and payload (one datagram = one packet).
    pub fn encode(&self) -> Result<Vec<u8>, QuicError> {
        encode_short_header(self)
    }

    /// Decode a short header packet. `dcid_len` is the number of destination
    /// connection ID bytes the receiver expects (from connection state).
    pub fn decode(
        input: &[u8],
        dcid_len: usize,
        largest_received: Option<u64>,
    ) -> Result<(ShortHeader, usize), QuicError> {
        decode_short_header(input, dcid_len, largest_received)
    }
}

/// Encode a [`ShortHeader`] packet (header + payload).
pub fn encode_short_header(header: &ShortHeader) -> Result<Vec<u8>, QuicError> {
    check_packet_number_len(header.packet_number_len)?;
    if !(MIN_CID_LEN..=MAX_CID_LEN).contains(&header.dcid.len()) {
        return Err(QuicError::InvalidCidLength {
            what: "destination",
            len: header.dcid.len(),
        });
    }
    let mut first = 0x40 | (header.packet_number_len - 1);
    if header.spin {
        first |= 0x20;
    }
    if header.key_phase {
        first |= 0x04;
    }
    let mut out = Vec::with_capacity(1 + header.dcid.len() + 4 + header.payload.len());
    out.push(first);
    out.extend_from_slice(&header.dcid);
    out.extend_from_slice(&encode_truncated_packet_number(
        header.packet_number,
        header.packet_number_len,
    )?);
    out.extend_from_slice(&header.payload);
    Ok(out)
}

/// Decode a short header packet from the front of `input`.
pub fn decode_short_header(
    input: &[u8],
    dcid_len: usize,
    largest_received: Option<u64>,
) -> Result<(ShortHeader, usize), QuicError> {
    let mut reader = Reader::new(input);
    let first = reader.take(1)?[0];
    if first & 0x80 != 0 {
        return Err(QuicError::NotAShortHeader);
    }
    if first & 0x40 == 0 {
        return Err(QuicError::FixedBitNotSet);
    }
    if first & 0x18 != 0 {
        return Err(QuicError::ReservedBitsSet);
    }
    if !(MIN_CID_LEN..=MAX_CID_LEN).contains(&dcid_len) {
        return Err(QuicError::InvalidCidLength {
            what: "destination",
            len: dcid_len,
        });
    }
    let spin = first & 0x20 != 0;
    let key_phase = first & 0x04 != 0;
    let packet_number_len = (first & 0x03) + 1;
    let dcid = reader.take(dcid_len)?.to_vec();
    let pn_bytes = reader.take(usize::from(packet_number_len))?;
    let truncated = be_uint(pn_bytes);
    let packet_number = decode_packet_number(truncated, packet_number_len, largest_received)?;
    let payload = input[reader.pos..].to_vec();
    Ok((
        ShortHeader {
            spin,
            key_phase,
            dcid,
            packet_number_len,
            packet_number,
            payload,
        },
        input.len(),
    ))
}

/// Write a length-prefixed connection ID, validating 1..=20 bytes.
fn write_cid(out: &mut Vec<u8>, cid: &[u8], what: &'static str) -> Result<(), QuicError> {
    if !(MIN_CID_LEN..=MAX_CID_LEN).contains(&cid.len()) {
        return Err(QuicError::InvalidCidLength {
            what,
            len: cid.len(),
        });
    }
    out.push(cid.len() as u8);
    out.extend_from_slice(cid);
    Ok(())
}

/// Read a length-prefixed connection ID, validating 1..=20 bytes.
fn read_cid(reader: &mut Reader<'_>, what: &'static str) -> Result<Vec<u8>, QuicError> {
    let len = reader.take(1)?[0];
    let len = usize::from(len);
    if !(MIN_CID_LEN..=MAX_CID_LEN).contains(&len) {
        return Err(QuicError::InvalidCidLength { what, len });
    }
    Ok(reader.take(len)?.to_vec())
}

// ---------------------------------------------------------------------
// Frames (RFC 9000 §19)
// ---------------------------------------------------------------------

/// A decoded QUIC frame.
///
/// The flow-control and connection-ID variants are **data only**: receiving
/// one changes no state in this layer (no window accounting, no CID
/// rotation). `PADDING` is represented as a run of alignment bytes so that
/// `decode(encode(frame)) == frame` holds for every constructible value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// `PADDING` (0x00): `len` zero bytes of alignment. `len` must be at
    /// least 1 (a zero-length PADDING frame does not exist) and at most
    /// [`MAX_DATAGRAM_BYTES`] on encode.
    Padding {
        /// Number of alignment bytes.
        len: usize,
    },
    /// `PING` (0x01): no payload. The receiver is not obliged to respond in
    /// this layer (no ACK generation exists).
    Ping,
    /// `STREAM` (0x08..=0x0f): stream data at an absolute `offset`, with the
    /// FIN flag. The decoder accepts every OFF/LEN/FIN combination; the
    /// encoder always sets LEN and sets OFF only when `offset != 0`.
    Stream {
        /// Stream id (RFC 9000 §2.1: not interpreted here).
        stream_id: u64,
        /// Absolute byte offset of `data` within the stream.
        offset: u64,
        /// Whether this frame ends the stream at `offset + data.len()`.
        fin: bool,
        /// The stream bytes carried by this frame.
        data: Vec<u8>,
    },
    /// `MAX_DATA` (0x10): connection-level flow-control limit, as data.
    MaxData {
        /// The advertised maximum number of connection bytes.
        maximum: u64,
    },
    /// `MAX_STREAM_DATA` (0x11): per-stream flow-control limit, as data.
    MaxStreamData {
        /// The stream the limit applies to.
        stream_id: u64,
        /// The advertised maximum number of stream bytes.
        maximum: u64,
    },
    /// `DATA_BLOCKED` (0x14): connection-level blocked signal, as data.
    DataBlocked {
        /// The limit the sender is blocked at.
        limit: u64,
    },
    /// `STREAM_DATA_BLOCKED` (0x15): per-stream blocked signal, as data.
    StreamDataBlocked {
        /// The stream the sender is blocked on.
        stream_id: u64,
        /// The limit the sender is blocked at.
        limit: u64,
    },
    /// `CONNECTION_CLOSE` (transport 0x1c / application 0x1d).
    ConnectionClose {
        /// `true` for the application variant (0x1d).
        application: bool,
        /// The error code (transport or application namespace).
        error_code: u64,
        /// The transport variant's triggering frame type; `None` for the
        /// application variant, and required (`Some`) for the transport
        /// variant.
        frame_type: Option<u64>,
        /// The reason phrase bytes, capped at [`MAX_REASON_PHRASE_LEN`].
        reason: Vec<u8>,
    },
    /// `NEW_CONNECTION_ID` (0x18): parsed as data only. No connection ID is
    /// ever added, rotated or routed on.
    NewConnectionId {
        /// Sequence number of this connection ID.
        sequence: u64,
        /// The sender's retire-prior-to value (`<= sequence`).
        retire_prior_to: u64,
        /// The new connection ID (1..=20 bytes).
        connection_id: Vec<u8>,
        /// The 16-byte stateless reset token (never verified).
        stateless_reset_token: [u8; STATELESS_RESET_TOKEN_LEN],
    },
    /// `RETIRE_CONNECTION_ID` (0x19): parsed as data only.
    RetireConnectionId {
        /// Sequence number being retired.
        sequence: u64,
    },
}

impl Frame {
    /// The frame type code, including the `STREAM` flag bits.
    pub fn type_code(&self) -> u64 {
        match self {
            Frame::Padding { .. } => QUIC_FRAME_PADDING,
            Frame::Ping => QUIC_FRAME_PING,
            Frame::Stream { offset, fin, .. } => {
                let mut ty = QUIC_FRAME_STREAM;
                if *offset != 0 {
                    ty |= 0x04;
                }
                ty |= 0x02;
                if *fin {
                    ty |= 0x01;
                }
                ty
            }
            Frame::MaxData { .. } => QUIC_FRAME_MAX_DATA,
            Frame::MaxStreamData { .. } => QUIC_FRAME_MAX_STREAM_DATA,
            Frame::DataBlocked { .. } => QUIC_FRAME_DATA_BLOCKED,
            Frame::StreamDataBlocked { .. } => QUIC_FRAME_STREAM_DATA_BLOCKED,
            Frame::ConnectionClose { application, .. } => {
                if *application {
                    QUIC_FRAME_CONNECTION_CLOSE_APPLICATION
                } else {
                    QUIC_FRAME_CONNECTION_CLOSE_TRANSPORT
                }
            }
            Frame::NewConnectionId { .. } => QUIC_FRAME_NEW_CONNECTION_ID,
            Frame::RetireConnectionId { .. } => QUIC_FRAME_RETIRE_CONNECTION_ID,
        }
    }

    /// A short frame name for diagnostics and errors.
    pub fn name(&self) -> &'static str {
        match self {
            Frame::Padding { .. } => "PADDING",
            Frame::Ping => "PING",
            Frame::Stream { .. } => "STREAM",
            Frame::MaxData { .. } => "MAX_DATA",
            Frame::MaxStreamData { .. } => "MAX_STREAM_DATA",
            Frame::DataBlocked { .. } => "DATA_BLOCKED",
            Frame::StreamDataBlocked { .. } => "STREAM_DATA_BLOCKED",
            Frame::ConnectionClose { application, .. } => {
                if *application {
                    "CONNECTION_CLOSE (application)"
                } else {
                    "CONNECTION_CLOSE (transport)"
                }
            }
            Frame::NewConnectionId { .. } => "NEW_CONNECTION_ID",
            Frame::RetireConnectionId { .. } => "RETIRE_CONNECTION_ID",
        }
    }

    /// Encode this frame (type varint plus payload). See [`encode_frame`].
    pub fn encode(&self) -> Result<Vec<u8>, QuicError> {
        encode_frame(self)
    }
}

/// Encode one QUIC frame as `type varint ++ fields`.
///
/// `PADDING` with `len == 0` or `len > MAX_DATAGRAM_BYTES`, a transport
/// `CONNECTION_CLOSE` without a `frame_type`, an application
/// `CONNECTION_CLOSE` *with* one, a reason phrase over
/// [`MAX_REASON_PHRASE_LEN`], and a connection ID outside 1..=20 bytes are
/// typed errors.
pub fn encode_frame(frame: &Frame) -> Result<Vec<u8>, QuicError> {
    let mut out = Vec::new();
    match frame {
        Frame::Padding { len } => {
            // Alignment larger than a datagram is meaningless; cap it so a
            // caller-supplied length cannot request an unbounded allocation.
            if *len == 0 || *len > MAX_DATAGRAM_BYTES {
                return Err(QuicError::InvalidFrameField {
                    frame: "PADDING",
                    field: "len",
                });
            }
            out.resize(*len, 0);
        }
        Frame::Ping => out.extend_from_slice(&encode_varint(QUIC_FRAME_PING)?),
        Frame::Stream {
            stream_id,
            offset,
            fin,
            data,
        } => {
            let mut ty = QUIC_FRAME_STREAM | 0x02;
            if *offset != 0 {
                ty |= 0x04;
            }
            if *fin {
                ty |= 0x01;
            }
            out.extend_from_slice(&encode_varint(ty)?);
            out.extend_from_slice(&encode_varint(*stream_id)?);
            if *offset != 0 {
                out.extend_from_slice(&encode_varint(*offset)?);
            }
            out.extend_from_slice(&encode_varint(data.len() as u64)?);
            out.extend_from_slice(data);
        }
        Frame::MaxData { maximum } => {
            out.extend_from_slice(&encode_varint(QUIC_FRAME_MAX_DATA)?);
            out.extend_from_slice(&encode_varint(*maximum)?);
        }
        Frame::MaxStreamData { stream_id, maximum } => {
            out.extend_from_slice(&encode_varint(QUIC_FRAME_MAX_STREAM_DATA)?);
            out.extend_from_slice(&encode_varint(*stream_id)?);
            out.extend_from_slice(&encode_varint(*maximum)?);
        }
        Frame::DataBlocked { limit } => {
            out.extend_from_slice(&encode_varint(QUIC_FRAME_DATA_BLOCKED)?);
            out.extend_from_slice(&encode_varint(*limit)?);
        }
        Frame::StreamDataBlocked { stream_id, limit } => {
            out.extend_from_slice(&encode_varint(QUIC_FRAME_STREAM_DATA_BLOCKED)?);
            out.extend_from_slice(&encode_varint(*stream_id)?);
            out.extend_from_slice(&encode_varint(*limit)?);
        }
        Frame::ConnectionClose {
            application,
            error_code,
            frame_type,
            reason,
        } => {
            if reason.len() > MAX_REASON_PHRASE_LEN {
                return Err(QuicError::ReasonTooLong {
                    len: reason.len(),
                    limit: MAX_REASON_PHRASE_LEN,
                });
            }
            let ty = if *application {
                if frame_type.is_some() {
                    return Err(QuicError::InvalidFrameField {
                        frame: "CONNECTION_CLOSE",
                        field: "frame_type",
                    });
                }
                QUIC_FRAME_CONNECTION_CLOSE_APPLICATION
            } else {
                QUIC_FRAME_CONNECTION_CLOSE_TRANSPORT
            };
            out.extend_from_slice(&encode_varint(ty)?);
            out.extend_from_slice(&encode_varint(*error_code)?);
            if !*application {
                let Some(trigger) = frame_type else {
                    return Err(QuicError::InvalidFrameField {
                        frame: "CONNECTION_CLOSE",
                        field: "frame_type",
                    });
                };
                out.extend_from_slice(&encode_varint(*trigger)?);
            }
            out.extend_from_slice(&encode_varint(reason.len() as u64)?);
            out.extend_from_slice(reason);
        }
        Frame::NewConnectionId {
            sequence,
            retire_prior_to,
            connection_id,
            stateless_reset_token,
        } => {
            if retire_prior_to > sequence {
                return Err(QuicError::RetirePriorToExceedsSequence {
                    sequence: *sequence,
                    retire_prior_to: *retire_prior_to,
                });
            }
            out.extend_from_slice(&encode_varint(QUIC_FRAME_NEW_CONNECTION_ID)?);
            out.extend_from_slice(&encode_varint(*sequence)?);
            out.extend_from_slice(&encode_varint(*retire_prior_to)?);
            write_cid(&mut out, connection_id, "NEW_CONNECTION_ID")?;
            out.extend_from_slice(stateless_reset_token);
        }
        Frame::RetireConnectionId { sequence } => {
            out.extend_from_slice(&encode_varint(QUIC_FRAME_RETIRE_CONNECTION_ID)?);
            out.extend_from_slice(&encode_varint(*sequence)?);
        }
    }
    Ok(out)
}

/// Decode one QUIC frame from the front of `input`, returning the frame and
/// the number of bytes consumed.
///
/// Unknown frame types are [`QuicError::UnknownFrameType`]: this slice only
/// carries the frames it understands, so a caller cannot silently ignore
/// extension frames. Truncated fields are [`QuicError::TruncatedFrame`].
pub fn decode_frame(input: &[u8]) -> Result<(Frame, usize), QuicError> {
    // Canonical PADDING: each 0x00 is a one-byte frame; a run is reported as
    // one Padding value so that encode/decode round-trips losslessly.
    if input.first() == Some(&0) {
        let len = input.iter().take_while(|&&b| b == 0).count();
        return Ok((Frame::Padding { len }, len));
    }
    let mut reader = Reader::new(input);
    let ty = reader.take_varint()?;
    let frame = match ty {
        // Non-canonical encoding of the PADDING type (RFC 9000 §16 permits
        // non-minimal varints): treat the varint bytes as alignment.
        QUIC_FRAME_PADDING => Frame::Padding { len: reader.pos },
        QUIC_FRAME_PING => Frame::Ping,
        ty if (QUIC_FRAME_STREAM..QUIC_FRAME_STREAM + 8).contains(&ty) => {
            let stream_id = frame_varint(&mut reader, "STREAM")?;
            let offset = if ty & 0x04 != 0 {
                frame_varint(&mut reader, "STREAM")?
            } else {
                0
            };
            let data = if ty & 0x02 != 0 {
                let len = frame_varint(&mut reader, "STREAM")?;
                let len = usize::try_from(len).map_err(|_| QuicError::TruncatedFrame {
                    frame: "STREAM",
                    needed: usize::MAX,
                    available: reader.remaining(),
                })?;
                frame_take(&mut reader, len, "STREAM")?.to_vec()
            } else {
                let remaining = reader.remaining();
                frame_take(&mut reader, remaining, "STREAM")?.to_vec()
            };
            Frame::Stream {
                stream_id,
                offset,
                fin: ty & 0x01 != 0,
                data,
            }
        }
        QUIC_FRAME_MAX_DATA => Frame::MaxData {
            maximum: frame_varint(&mut reader, "MAX_DATA")?,
        },
        QUIC_FRAME_MAX_STREAM_DATA => Frame::MaxStreamData {
            stream_id: frame_varint(&mut reader, "MAX_STREAM_DATA")?,
            maximum: frame_varint(&mut reader, "MAX_STREAM_DATA")?,
        },
        QUIC_FRAME_DATA_BLOCKED => Frame::DataBlocked {
            limit: frame_varint(&mut reader, "DATA_BLOCKED")?,
        },
        QUIC_FRAME_STREAM_DATA_BLOCKED => Frame::StreamDataBlocked {
            stream_id: frame_varint(&mut reader, "STREAM_DATA_BLOCKED")?,
            limit: frame_varint(&mut reader, "STREAM_DATA_BLOCKED")?,
        },
        QUIC_FRAME_CONNECTION_CLOSE_TRANSPORT | QUIC_FRAME_CONNECTION_CLOSE_APPLICATION => {
            let application = ty == QUIC_FRAME_CONNECTION_CLOSE_APPLICATION;
            let error_code = frame_varint(&mut reader, "CONNECTION_CLOSE")?;
            let frame_type = if application {
                None
            } else {
                Some(frame_varint(&mut reader, "CONNECTION_CLOSE")?)
            };
            let reason = frame_reason(&mut reader)?;
            Frame::ConnectionClose {
                application,
                error_code,
                frame_type,
                reason,
            }
        }
        QUIC_FRAME_NEW_CONNECTION_ID => {
            let sequence = frame_varint(&mut reader, "NEW_CONNECTION_ID")?;
            let retire_prior_to = frame_varint(&mut reader, "NEW_CONNECTION_ID")?;
            if retire_prior_to > sequence {
                return Err(QuicError::RetirePriorToExceedsSequence {
                    sequence,
                    retire_prior_to,
                });
            }
            let cid_len = usize::from(frame_take(&mut reader, 1, "NEW_CONNECTION_ID")?[0]);
            if !(MIN_CID_LEN..=MAX_CID_LEN).contains(&cid_len) {
                return Err(QuicError::InvalidCidLength {
                    what: "NEW_CONNECTION_ID",
                    len: cid_len,
                });
            }
            let connection_id = frame_take(&mut reader, cid_len, "NEW_CONNECTION_ID")?.to_vec();
            let token = frame_take(&mut reader, STATELESS_RESET_TOKEN_LEN, "NEW_CONNECTION_ID")?;
            let mut stateless_reset_token = [0u8; STATELESS_RESET_TOKEN_LEN];
            stateless_reset_token.copy_from_slice(token);
            Frame::NewConnectionId {
                sequence,
                retire_prior_to,
                connection_id,
                stateless_reset_token,
            }
        }
        QUIC_FRAME_RETIRE_CONNECTION_ID => Frame::RetireConnectionId {
            sequence: frame_varint(&mut reader, "RETIRE_CONNECTION_ID")?,
        },
        other => return Err(QuicError::UnknownFrameType(other)),
    };
    Ok((frame, reader.pos))
}

/// Read a varint inside a frame, mapping truncation to a frame-typed error.
fn frame_varint(reader: &mut Reader<'_>, frame: &'static str) -> Result<u64, QuicError> {
    reader.take_varint().map_err(|e| match e {
        QuicError::Varint(H3Error::TruncatedVarint { needed, available })
        | QuicError::TruncatedPacket { needed, available } => QuicError::TruncatedFrame {
            frame,
            needed,
            available,
        },
        other => other,
    })
}

/// Take `n` bytes inside a frame, mapping truncation to a frame-typed error.
fn frame_take<'a>(
    reader: &mut Reader<'a>,
    n: usize,
    frame: &'static str,
) -> Result<&'a [u8], QuicError> {
    let available = reader.remaining();
    if available < n {
        return Err(QuicError::TruncatedFrame {
            frame,
            needed: n,
            available,
        });
    }
    reader.take(n).map_err(|e| match e {
        QuicError::TruncatedPacket { needed, available } => QuicError::TruncatedFrame {
            frame,
            needed,
            available,
        },
        other => other,
    })
}

/// Read a `CONNECTION_CLOSE` reason phrase, enforcing the length cap.
fn frame_reason(reader: &mut Reader<'_>) -> Result<Vec<u8>, QuicError> {
    let len = frame_varint(reader, "CONNECTION_CLOSE")?;
    let len = usize::try_from(len).map_err(|_| QuicError::TruncatedFrame {
        frame: "CONNECTION_CLOSE",
        needed: usize::MAX,
        available: reader.remaining(),
    })?;
    if len > MAX_REASON_PHRASE_LEN {
        return Err(QuicError::ReasonTooLong {
            len,
            limit: MAX_REASON_PHRASE_LEN,
        });
    }
    Ok(frame_take(reader, len, "CONNECTION_CLOSE")?.to_vec())
}

// ---------------------------------------------------------------------
// Stream reassembly
// ---------------------------------------------------------------------

/// Per-stream reassembly state.
///
/// Offsets are absolute. `consumed` is the absolute offset of the first byte
/// in `contiguous`, so callers can drain complete prefixes with
/// [`StreamAssembler::take_available`] without breaking later frames'
/// absolute offsets. `pending` stores segments that start beyond the
/// contiguous prefix, keyed by their absolute start offset.
#[derive(Debug, Default)]
struct StreamState {
    consumed: u64,
    contiguous: Vec<u8>,
    pending: BTreeMap<u64, Vec<u8>>,
    /// `contiguous.len()` plus the total length of `pending` segments.
    buffered: usize,
    fin_offset: Option<u64>,
}

impl StreamState {
    /// Absolute offset just past the contiguous prefix.
    fn available_end(&self) -> u64 {
        self.consumed + self.contiguous.len() as u64
    }
}

/// Reassembles out-of-order `STREAM` frame payloads into contiguous stream
/// bytes, one stream id at a time.
///
/// # Documented policy
///
/// * **FIN before a gap is accepted and waited for** (not an error): the FIN
///   offset is recorded and [`StreamAssembler::insert`] returns `None` until
///   the missing bytes arrive and the stream is contiguous up to that offset.
/// * Duplicated bytes are accepted when they match what was already received
///   and reported as [`QuicError::ConflictingStreamData`] when they do not.
/// * A second FIN at a different offset is [`QuicError::ConflictingFin`];
///   data at or beyond the recorded FIN offset is [`QuicError::DataAfterFin`].
/// * A stream that already completed is removed and marked finished; further
///   frames for it are [`QuicError::StreamAlreadyFinished`].
/// * The per-stream buffer cap covers *unconsumed* bytes. It is checked
///   before new bytes are stored, so an over-cap frame mutates nothing.
/// * The tracked-stream cap counts the streams currently being reassembled
///   plus the finished-stream ids retained to reject late duplicates. A
///   long-lived caller that completes many streams should release consumed
///   ids with [`StreamAssembler::forget_finished`] (as [`Http3Client`] does),
///   create a fresh assembler, or raise the cap via
///   [`StreamAssembler::with_limits`].
/// * Bytes already drained with [`StreamAssembler::take_available`] were
///   handed to the caller and can no longer be verified; a later frame whose
///   offset starts inside that drained prefix is trimmed and only its
///   not-yet-drained part is checked.
/// * A typed error means the peer violated the protocol or a cap was hit.
///   The affected stream's contents are then unspecified (a segment may have
///   been dropped), so a caller should discard the assembler; in QUIC terms
///   these errors are connection-fatal.
#[derive(Debug)]
pub struct StreamAssembler {
    max_streams: usize,
    max_stream_buffer: usize,
    streams: BTreeMap<u64, StreamState>,
    finished: BTreeSet<u64>,
}

impl Default for StreamAssembler {
    fn default() -> Self {
        StreamAssembler {
            max_streams: MAX_TRACKED_STREAMS,
            max_stream_buffer: MAX_STREAM_BUFFER_PER_STREAM,
            streams: BTreeMap::new(),
            finished: BTreeSet::new(),
        }
    }
}

impl StreamAssembler {
    /// A new assembler with the default caps
    /// ([`MAX_TRACKED_STREAMS`], [`MAX_STREAM_BUFFER_PER_STREAM`]).
    pub fn new() -> Self {
        StreamAssembler::default()
    }

    /// A new assembler with explicit caps.
    pub fn with_limits(max_streams: usize, max_stream_buffer_per_stream: usize) -> Self {
        StreamAssembler {
            max_streams,
            max_stream_buffer: max_stream_buffer_per_stream,
            streams: BTreeMap::new(),
            finished: BTreeSet::new(),
        }
    }

    /// Number of streams currently being reassembled (finished streams are
    /// not included).
    pub fn active_streams(&self) -> usize {
        self.streams.len()
    }

    /// Number of stream ids retained as finished.
    pub fn finished_streams(&self) -> usize {
        self.finished.len()
    }

    /// Unconsumed buffered bytes for `stream_id`, or `None` when the stream
    /// is not currently being reassembled.
    pub fn buffered_bytes(&self, stream_id: u64) -> Option<usize> {
        self.streams.get(&stream_id).map(|state| state.buffered)
    }

    /// Whether `stream_id` has completed and been removed.
    pub fn is_finished(&self, stream_id: u64) -> bool {
        self.finished.contains(&stream_id)
    }

    /// Forget that `stream_id` completed, freeing one slot of the
    /// tracked-stream cap. Returns whether the id was marked finished.
    ///
    /// Call this once the completed bytes have been consumed and late
    /// duplicates no longer matter; after it, a stray frame for that stream id
    /// is treated as a brand-new stream (which the peer must not send).
    pub fn forget_finished(&mut self, stream_id: u64) -> bool {
        self.finished.remove(&stream_id)
    }

    /// Feed one `STREAM` frame payload.
    ///
    /// Returns `Some(bytes)` exactly when this frame completes the stream,
    /// where `bytes` is every remaining unconsumed byte in order (all of the
    /// stream when [`StreamAssembler::take_available`] was never used).
    /// Returns `None` when the stream is still incomplete, including when a
    /// FIN has been seen but a gap remains.
    pub fn insert(
        &mut self,
        stream_id: u64,
        offset: u64,
        data: &[u8],
        fin: bool,
    ) -> Result<Option<Vec<u8>>, QuicError> {
        if self.finished.contains(&stream_id) {
            return Err(QuicError::StreamAlreadyFinished(stream_id));
        }
        if !self.streams.contains_key(&stream_id) {
            if self.streams.len() + self.finished.len() >= self.max_streams {
                return Err(QuicError::StreamLimitExceeded {
                    limit: self.max_streams,
                });
            }
            self.streams.insert(stream_id, StreamState::default());
        }
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or(QuicError::StreamOffsetOverflow)?;

        let Some(state) = self.streams.get_mut(&stream_id) else {
            return Err(QuicError::InvalidState("stream state disappeared"));
        };
        if let Some(fin_offset) = state.fin_offset {
            if fin && end != fin_offset {
                return Err(QuicError::ConflictingFin {
                    stream_id,
                    existing: fin_offset,
                    received: end,
                });
            }
            if end > fin_offset {
                return Err(QuicError::DataAfterFin {
                    stream_id,
                    offset,
                    end,
                    fin_offset,
                });
            }
        }
        // Enforce the per-stream cap before storing anything. The overlap with
        // the contiguous prefix is subtracted; duplicates in `pending` are
        // conservatively counted as new bytes.
        let available_end = state.available_end();
        let overlap = if offset < available_end {
            (available_end - offset).min(data.len() as u64)
        } else {
            0
        };
        let incoming = data.len() as u64 - overlap;
        if state.buffered as u64 + incoming > self.max_stream_buffer as u64 {
            return Err(QuicError::StreamBufferLimitExceeded {
                stream_id,
                buffered: state.buffered,
                limit: self.max_stream_buffer,
            });
        }
        if fin && state.fin_offset.is_none() {
            if end < available_end {
                return Err(QuicError::FinBeforeKnownData {
                    stream_id,
                    fin_offset: end,
                    data_end: available_end,
                });
            }
            if let Some((&start, segment)) = state.pending.last_key_value() {
                let pending_end = start + segment.len() as u64;
                if pending_end > end {
                    return Err(QuicError::DataAfterFin {
                        stream_id,
                        offset: start,
                        end: pending_end,
                        fin_offset: end,
                    });
                }
            }
            state.fin_offset = Some(end);
        }
        state.store(offset, data, stream_id)?;
        state.absorb(stream_id)?;

        let available_end = state.available_end();
        let fin_offset = state.fin_offset;
        if fin_offset == Some(available_end) {
            let Some(mut state) = self.streams.remove(&stream_id) else {
                return Err(QuicError::InvalidState("completed stream disappeared"));
            };
            self.finished.insert(stream_id);
            return Ok(Some(std::mem::take(&mut state.contiguous)));
        }
        if let Some(fin_offset) = fin_offset {
            if available_end > fin_offset {
                return Err(QuicError::DataAfterFin {
                    stream_id,
                    offset,
                    end: available_end,
                    fin_offset,
                });
            }
        }
        Ok(None)
    }

    /// Drain the contiguous prefix of `stream_id` while leaving the stream
    /// open. Returns `None` when nothing is available.
    ///
    /// This exists for streams that are never closed, such as the HTTP/3
    /// control stream, where frames are length-delimited and a FIN is not
    /// expected. If the FIN offset was already reached, the remaining bytes
    /// are returned here and the stream still completes through
    /// [`StreamAssembler::insert`] (with empty data) if more frames arrive.
    pub fn take_available(&mut self, stream_id: u64) -> Option<Vec<u8>> {
        let state = self.streams.get_mut(&stream_id)?;
        if state.contiguous.is_empty() {
            return None;
        }
        let drained = std::mem::take(&mut state.contiguous);
        state.consumed += drained.len() as u64;
        state.buffered -= drained.len();
        Some(drained)
    }
}

impl StreamState {
    /// Store a segment, trimming and verifying the part that overlaps bytes
    /// already held. Bytes before `consumed` have been handed to the caller
    /// and cannot be verified any more; they are skipped.
    fn store(&mut self, offset: u64, data: &[u8], stream_id: u64) -> Result<(), QuicError> {
        let mut pos = offset;
        let mut rest = data;
        if pos < self.consumed {
            let skip = (self.consumed - pos).min(rest.len() as u64) as usize;
            pos += skip as u64;
            rest = &rest[skip..];
        }
        let available_end = self.available_end();
        if pos < available_end {
            let index = (pos - self.consumed) as usize;
            let skip = ((available_end - pos) as usize).min(rest.len());
            if rest[..skip] != self.contiguous[index..index + skip] {
                return Err(QuicError::ConflictingStreamData {
                    stream_id,
                    offset: pos,
                });
            }
            pos += skip as u64;
            rest = &rest[skip..];
        }
        if rest.is_empty() {
            return Ok(());
        }
        match self.pending.get_mut(&pos) {
            Some(existing) => {
                let common = existing.len().min(rest.len());
                if existing[..common] != rest[..common] {
                    return Err(QuicError::ConflictingStreamData {
                        stream_id,
                        offset: pos,
                    });
                }
                if rest.len() > common {
                    existing.extend_from_slice(&rest[common..]);
                    self.buffered += rest.len() - common;
                }
            }
            None => {
                self.pending.insert(pos, rest.to_vec());
                self.buffered += rest.len();
            }
        }
        Ok(())
    }

    /// Append pending segments that have become contiguous, verifying any
    /// overlap against the bytes already in the contiguous prefix.
    fn absorb(&mut self, stream_id: u64) -> Result<(), QuicError> {
        while let Some((&start, _)) = self.pending.iter().next() {
            if start > self.available_end() {
                break;
            }
            let Some(segment) = self.pending.remove(&start) else {
                break;
            };
            self.buffered -= segment.len();
            let end = start + segment.len() as u64;
            let available_end = self.available_end();
            // Verify whatever part of the segment overlaps already-known
            // bytes. Bytes before `consumed` were handed to the caller and are
            // no longer verifiable.
            let compare_start = start.max(self.consumed);
            let compare_end = end.min(available_end);
            if compare_start < compare_end {
                let segment_offset = (compare_start - start) as usize;
                let contiguous_offset = (compare_start - self.consumed) as usize;
                let count = (compare_end - compare_start) as usize;
                if segment[segment_offset..segment_offset + count]
                    != self.contiguous[contiguous_offset..contiguous_offset + count]
                {
                    return Err(QuicError::ConflictingStreamData {
                        stream_id,
                        offset: compare_start,
                    });
                }
            }
            if end <= available_end {
                continue;
            }
            let skip = (available_end - start) as usize;
            self.contiguous.extend_from_slice(&segment[skip..]);
            self.buffered += segment.len() - skip;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------
// Injected transport seam
// ---------------------------------------------------------------------

/// The transport seam: an injected factory for QUIC connections.
///
/// The trait is **synchronous and std-only** on purpose. A real
/// implementation (UDP sockets + rustls + real QUIC crypto) is Phase 2 and is
/// not claimed; the only implementation in this crate is the in-memory
/// [`LoopbackQuic`] fake used by tests. Implementors own all I/O policy
/// (blocking, timeouts, retries).
pub trait QuicTransport {
    /// Open a connection to `host:port`.
    ///
    /// Implementations may ignore `host`/`port` (the loopback fake records
    /// them as data only) or resolve them; nothing in this module resolves
    /// names or opens sockets.
    fn connect(&mut self, host: &str, port: u16) -> Result<Box<dyn QuicConnection>, QuicError>;
}

/// One bidirectional stream of opaque datagrams.
///
/// The seam is datagram-oriented: each call carries exactly one QUIC packet
/// (no coalescing), and encryption, loss, reordering and duplication are the
/// implementation's business. The loopback fake preserves order and never
/// loses or duplicates, and it is non-blocking: [`QuicConnection::recv_datagram`]
/// returns [`QuicError::WouldBlock`] rather than waiting.
pub trait QuicConnection {
    /// Send one datagram (one QUIC packet).
    fn send_datagram(&mut self, bytes: &[u8]) -> Result<(), QuicError>;
    /// Receive one datagram into `buf`, returning its length.
    fn recv_datagram(&mut self, buf: &mut [u8]) -> Result<usize, QuicError>;
    /// Close the connection with an application code and reason phrase.
    fn close(&mut self, code: u64, reason: &str) -> Result<(), QuicError>;
}

/// Which end of a [`LoopbackQuic`] pair an endpoint is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Client,
    Server,
}

impl Side {
    const fn index(self) -> usize {
        match self {
            Side::Client => 0,
            Side::Server => 1,
        }
    }
}

/// State shared by the two ends of a loopback pair.
#[derive(Debug, Default)]
struct LoopbackShared {
    to_client: VecDeque<Vec<u8>>,
    to_server: VecDeque<Vec<u8>>,
    closed: [bool; 2],
    close_records: [Option<(u64, String)>; 2],
    connects: Vec<(String, u16)>,
}

/// Lock the shared loopback state, mapping poisoning to a typed error.
fn lock_loopback(
    shared: &Arc<Mutex<LoopbackShared>>,
) -> Result<std::sync::MutexGuard<'_, LoopbackShared>, QuicError> {
    shared
        .lock()
        .map_err(|_| QuicError::Transport("loopback state mutex poisoned".to_string()))
}

/// An in-memory loopback transport: a device under test and its fake peer,
/// connected by two ordered datagram queues.
///
/// [`LoopbackQuic::pair`] returns the two ends. The client end implements
/// [`QuicTransport`] and hands out [`LoopbackConnection`] endpoints; the peer
/// end exposes [`LoopbackQuic::endpoint`] directly. Sent datagrams are queued
/// for the other side, nothing is lost, duplicated, reordered or delayed, and
/// receiving from an empty queue is [`QuicError::WouldBlock`] rather than a
/// block, so tests are deterministic.
///
/// The fake is a test seam, not a network: it has no timing, no encryption
/// and no congestion behaviour, and `close` only records that the local side
/// closed (it does not put anything on the wire).
#[derive(Debug)]
pub struct LoopbackQuic {
    shared: Arc<Mutex<LoopbackShared>>,
    side: Side,
    connected: bool,
}

/// One endpoint over a [`LoopbackQuic`] pair.
#[derive(Debug)]
pub struct LoopbackConnection {
    shared: Arc<Mutex<LoopbackShared>>,
    side: Side,
}

impl LoopbackQuic {
    /// Create a connected pair: `(client, server)`.
    pub fn pair() -> (LoopbackQuic, LoopbackQuic) {
        let shared = Arc::new(Mutex::new(LoopbackShared::default()));
        let client = LoopbackQuic {
            shared: Arc::clone(&shared),
            side: Side::Client,
            connected: false,
        };
        let server = LoopbackQuic {
            shared,
            side: Side::Server,
            connected: false,
        };
        (client, server)
    }

    /// An endpoint on this side of the pair (the fake peer uses this).
    pub fn endpoint(&self) -> LoopbackConnection {
        LoopbackConnection {
            shared: Arc::clone(&self.shared),
            side: self.side,
        }
    }

    /// The `(host, port)` values recorded by [`QuicTransport::connect`] calls
    /// on either end of this pair, in call order. Data only: nothing was
    /// resolved and no socket exists.
    pub fn connect_records(&self) -> Result<Vec<(String, u16)>, QuicError> {
        let shared = lock_loopback(&self.shared)?;
        Ok(shared.connects.clone())
    }

    /// Whether this side has called `close`.
    pub fn is_closed(&self) -> Result<bool, QuicError> {
        let shared = lock_loopback(&self.shared)?;
        Ok(shared.closed[self.side.index()])
    }

    /// The `(code, reason)` recorded for the peer's close, if any.
    pub fn peer_close_record(&self) -> Result<Option<(u64, String)>, QuicError> {
        let shared = lock_loopback(&self.shared)?;
        Ok(shared.close_records[self.side.index() ^ 1].clone())
    }
}

impl QuicTransport for LoopbackQuic {
    fn connect(&mut self, host: &str, port: u16) -> Result<Box<dyn QuicConnection>, QuicError> {
        if self.connected {
            return Err(QuicError::AlreadyConnected);
        }
        self.connected = true;
        let mut shared = lock_loopback(&self.shared)?;
        shared.connects.push((host.to_string(), port));
        Ok(Box::new(self.endpoint()))
    }
}

impl QuicConnection for LoopbackConnection {
    fn send_datagram(&mut self, bytes: &[u8]) -> Result<(), QuicError> {
        if bytes.len() > MAX_LOOPBACK_DATAGRAM {
            return Err(QuicError::DatagramTooLarge {
                len: bytes.len(),
                limit: MAX_LOOPBACK_DATAGRAM,
            });
        }
        let mut shared = lock_loopback(&self.shared)?;
        if shared.closed[self.side.index()] {
            return Err(QuicError::ConnectionClosed);
        }
        if shared.closed[self.side.index() ^ 1] {
            return Err(QuicError::ConnectionClosed);
        }
        let queue = match self.side {
            Side::Client => &mut shared.to_server,
            Side::Server => &mut shared.to_client,
        };
        if queue.len() >= MAX_LOOPBACK_QUEUE {
            return Err(QuicError::QueueFull {
                limit: MAX_LOOPBACK_QUEUE,
            });
        }
        queue.push_back(bytes.to_vec());
        Ok(())
    }

    fn recv_datagram(&mut self, buf: &mut [u8]) -> Result<usize, QuicError> {
        let mut shared = lock_loopback(&self.shared)?;
        if shared.closed[self.side.index()] {
            return Err(QuicError::ConnectionClosed);
        }
        let peer_closed = shared.closed[self.side.index() ^ 1];
        let queue = match self.side {
            Side::Client => &mut shared.to_client,
            Side::Server => &mut shared.to_server,
        };
        let Some(datagram) = queue.pop_front() else {
            return if peer_closed {
                Err(QuicError::ConnectionClosed)
            } else {
                Err(QuicError::WouldBlock)
            };
        };
        let len = datagram.len();
        if len > buf.len() {
            queue.push_front(datagram);
            return Err(QuicError::BufferTooSmall {
                len,
                capacity: buf.len(),
            });
        }
        buf[..len].copy_from_slice(&datagram);
        Ok(len)
    }

    fn close(&mut self, code: u64, reason: &str) -> Result<(), QuicError> {
        let mut shared = lock_loopback(&self.shared)?;
        shared.closed[self.side.index()] = true;
        shared.close_records[self.side.index()] = Some((code, reason.to_string()));
        Ok(())
    }
}

// ---------------------------------------------------------------------
// Minimal QPACK: literal field line with literal name (RFC 9204 §4.5.6)
// ---------------------------------------------------------------------

/// The client control stream (first client-initiated unidirectional stream,
/// RFC 9114 §6.2.1).
pub const H3_CLIENT_CONTROL_STREAM: u64 = 0x02;
/// The server control stream (first server-initiated unidirectional stream).
pub const H3_SERVER_CONTROL_STREAM: u64 = 0x03;
/// The first client-initiated bidirectional stream (the request stream,
/// RFC 9114 §6.1). Client-initiated bidirectional stream ids step by 4.
pub const H3_CLIENT_REQUEST_STREAM_FIRST: u64 = 0x00;
/// Implementation cap on decoded header fields per block.
pub const MAX_QPACK_FIELDS: usize = 128;
/// Implementation cap on one QPACK name or value literal.
pub const MAX_QPACK_FIELD_BYTES: usize = 64 * 1024;
/// Implementation cap on one decoded QPACK header block.
pub const MAX_QPACK_BLOCK_BYTES: usize = 256 * 1024;
/// Implementation cap on an assembled HTTP/3 response body.
pub const MAX_HTTP3_BODY_BYTES: usize = 8 * 1024 * 1024;
/// Implementation cap on one HTTP/3 frame payload.
pub const MAX_HTTP3_FRAME_PAYLOAD: usize = 16 * 1024 * 1024;
/// Implementation cap on the buffered server control stream.
pub const MAX_CONTROL_STREAM_BYTES: usize = 64 * 1024;
/// Implementation cap on decoded `SETTINGS` parameters.
pub const MAX_SETTINGS_PARAMETERS: usize = 64;
/// Size of the client's receive buffer (one datagram).
pub const MAX_DATAGRAM_BYTES: usize = 65_535;
/// Pseudo-handshake datagram budget.
pub const MAX_HANDSHAKE_DATAGRAMS: usize = 8;
/// Response-receive datagram budget.
pub const MAX_RESPONSE_DATAGRAMS: usize = 16;
/// The client's fixed fake source connection ID (no CID generation exists).
pub const PSEUDO_CLIENT_CID: [u8; 8] = *b"gudea-cl";
/// The server's fixed fake source connection ID (no CID generation exists).
pub const PSEUDO_SERVER_CID: [u8; 8] = *b"gudea-sv";

/// Encode a QPACK prefixed integer (RFC 9204 §4.1.1, the HPACK integer
/// algorithm): `prefix_bits` bits of `flags` in the first octet and
/// continuation octets for larger values.
///
/// `prefix_bits` must be 1..=8; `flags` must leave the low `prefix_bits` bits
/// clear (they are OR-ed with the value).
pub fn encode_prefix_integer(value: u64, prefix_bits: u8, flags: u8) -> Result<Vec<u8>, QuicError> {
    if !(1..=8).contains(&prefix_bits) {
        return Err(QuicError::InvalidState("QPACK prefix width outside 1..=8"));
    }
    let max_prefix = ((1u16 << prefix_bits) - 1) as u8;
    let mut out = Vec::new();
    if value < u64::from(max_prefix) {
        out.push(flags | value as u8);
        return Ok(out);
    }
    out.push(flags | max_prefix);
    let mut remaining = value - u64::from(max_prefix);
    while remaining >= 128 {
        out.push(((remaining as u8) & 0x7f) | 0x80);
        remaining >>= 7;
    }
    out.push(remaining as u8);
    Ok(out)
}

/// Decode a QPACK prefixed integer, returning `(value, bytes_consumed)`.
///
/// Truncation is [`QuicError::TruncatedHeaderBlock`]; an integer wider than
/// ten octets or one that overflows `u64` is
/// [`QuicError::QpackIntegerOverflow`].
pub fn decode_prefix_integer(input: &[u8], prefix_bits: u8) -> Result<(u64, usize), QuicError> {
    if !(1..=8).contains(&prefix_bits) {
        return Err(QuicError::InvalidState("QPACK prefix width outside 1..=8"));
    }
    let mask = ((1u16 << prefix_bits) - 1) as u8;
    let Some(&first) = input.first() else {
        return Err(QuicError::TruncatedHeaderBlock);
    };
    let mut value = u64::from(first & mask);
    if value < u64::from(mask) {
        return Ok((value, 1));
    }
    let mut consumed = 1usize;
    let mut shift = 0u32;
    loop {
        let Some(&byte) = input.get(consumed) else {
            return Err(QuicError::TruncatedHeaderBlock);
        };
        consumed += 1;
        if consumed > 10 {
            return Err(QuicError::QpackIntegerOverflow);
        }
        let Some(add) = u64::from(byte & 0x7f).checked_shl(shift) else {
            return Err(QuicError::QpackIntegerOverflow);
        };
        value = value
            .checked_add(add)
            .ok_or(QuicError::QpackIntegerOverflow)?;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    Ok((value, consumed))
}

/// True when `name` is a legal QPACK/HTTP/3 field name for this subset: a
/// lowercase ASCII token, optionally starting with one `:` (pseudo-header).
fn is_valid_header_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let start = usize::from(bytes.first() == Some(&b':'));
    if start == bytes.len() {
        return false;
    }
    bytes[start..].iter().all(|byte| {
        byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    })
}

/// True when `value` is printable ASCII (plus tab), which is all this subset
/// supports. No obs-text or invalid UTF-8 is accepted.
fn is_valid_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
}

/// Encode a QPACK header block using **only** the "literal field line with
/// literal name" representation (RFC 9204 §4.5.6), with the never-indexed bit
/// clear and the Huffman bit clear.
///
/// This is deliberately minimal and **not interoperable**: no static-table
/// indices, no dynamic table, no Huffman coding, no encoder instructions and
/// no field-section acknowledgements. The RFC 9204 §4.5.1 field section
/// prefix is also omitted: with no dynamic table, Required Insert Count and
/// Delta Base would both be zero, and this slice documents their absence
/// instead of encoding redundant zero bytes. Names must be lowercase ASCII
/// tokens (pseudo-headers allowed) and values printable ASCII.
pub fn encode_header_block(fields: &[(&str, &str)]) -> Result<Vec<u8>, QuicError> {
    if fields.len() > MAX_QPACK_FIELDS {
        return Err(QuicError::TooManyHeaderFields {
            limit: MAX_QPACK_FIELDS,
        });
    }
    let mut out = Vec::new();
    for (name, value) in fields {
        if !is_valid_header_name(name) {
            return Err(QuicError::InvalidHeaderName((*name).to_string()));
        }
        if !is_valid_header_value(value) {
            return Err(QuicError::InvalidHeaderValue((*value).to_string()));
        }
        if name.len() > MAX_QPACK_FIELD_BYTES || value.len() > MAX_QPACK_FIELD_BYTES {
            return Err(QuicError::HeaderBlockTooLarge {
                len: name.len().max(value.len()),
                limit: MAX_QPACK_FIELD_BYTES,
            });
        }
        // 0b0010_0000 = literal field line with literal name, N=0, H=0.
        out.extend_from_slice(&encode_prefix_integer(name.len() as u64, 3, 0x20)?);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&encode_prefix_integer(value.len() as u64, 7, 0x00)?);
        out.extend_from_slice(value.as_bytes());
    }
    if out.len() > MAX_QPACK_BLOCK_BYTES {
        return Err(QuicError::HeaderBlockTooLarge {
            len: out.len(),
            limit: MAX_QPACK_BLOCK_BYTES,
        });
    }
    Ok(out)
}

/// Decode a QPACK header block produced by [`encode_header_block`].
///
/// Only the literal-field-line-with-literal-name representation is
/// understood. Every other representation (indexed field line, name
/// reference, post-base variants), Huffman-coded names or values, and
/// malformed lengths are typed errors, never panics and never guesses.
pub fn decode_header_block(input: &[u8]) -> Result<Vec<(String, String)>, QuicError> {
    if input.len() > MAX_QPACK_BLOCK_BYTES {
        return Err(QuicError::HeaderBlockTooLarge {
            len: input.len(),
            limit: MAX_QPACK_BLOCK_BYTES,
        });
    }
    let mut fields = Vec::new();
    let mut offset = 0usize;
    while offset < input.len() {
        if fields.len() >= MAX_QPACK_FIELDS {
            return Err(QuicError::TooManyHeaderFields {
                limit: MAX_QPACK_FIELDS,
            });
        }
        let first = input[offset];
        // 0b001xxxxx is the only representation this subset produces.
        if first & 0x20 == 0 {
            return Err(QuicError::QpackUnsupportedRepresentation(first));
        }
        if first & 0x08 != 0 {
            return Err(QuicError::QpackHuffmanUnsupported);
        }
        let (name_len, consumed) = decode_prefix_integer(&input[offset..], 3)?;
        offset += consumed;
        let name_len = usize::try_from(name_len).map_err(|_| QuicError::TruncatedHeaderBlock)?;
        if name_len > MAX_QPACK_FIELD_BYTES {
            return Err(QuicError::HeaderBlockTooLarge {
                len: name_len,
                limit: MAX_QPACK_FIELD_BYTES,
            });
        }
        let name_bytes = header_slice(input, offset, name_len)?;
        offset += name_len;
        let (value_len, consumed) = decode_prefix_integer(&input[offset..], 7)?;
        offset += consumed;
        let value_len = usize::try_from(value_len).map_err(|_| QuicError::TruncatedHeaderBlock)?;
        if value_len > MAX_QPACK_FIELD_BYTES {
            return Err(QuicError::HeaderBlockTooLarge {
                len: value_len,
                limit: MAX_QPACK_FIELD_BYTES,
            });
        }
        let value_bytes = header_slice(input, offset, value_len)?;
        offset += value_len;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| QuicError::InvalidHeaderName(lossy(name_bytes)))?;
        if !is_valid_header_name(name) {
            return Err(QuicError::InvalidHeaderName(name.to_string()));
        }
        let value = std::str::from_utf8(value_bytes)
            .map_err(|_| QuicError::InvalidHeaderValue(lossy(value_bytes)))?;
        if !is_valid_header_value(value) {
            return Err(QuicError::InvalidHeaderValue(value.to_string()));
        }
        fields.push((name.to_string(), value.to_string()));
    }
    Ok(fields)
}

/// Slice a QPACK literal out of a header block.
fn header_slice(input: &[u8], offset: usize, len: usize) -> Result<&[u8], QuicError> {
    let Some(end) = offset.checked_add(len) else {
        return Err(QuicError::TruncatedHeaderBlock);
    };
    input
        .get(offset..end)
        .ok_or(QuicError::TruncatedHeaderBlock)
}

/// Lossy UTF-8 for error messages only.
fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

// ---------------------------------------------------------------------
// HTTP/3 frames on QUIC streams (RFC 9114 §7)
// ---------------------------------------------------------------------

/// Encode a complete HTTP/3 frame (`type varint ++ length varint ++ payload`).
pub fn encode_http3_frame(ty: FrameType, payload: &[u8]) -> Result<Vec<u8>, QuicError> {
    if payload.len() > MAX_HTTP3_FRAME_PAYLOAD {
        return Err(QuicError::FramePayloadTooLarge {
            len: payload.len(),
            limit: MAX_HTTP3_FRAME_PAYLOAD,
        });
    }
    let header = FrameHeader {
        ty,
        len: payload.len() as u64,
    };
    let mut out = encode_frame_header(&header)?;
    out.extend_from_slice(payload);
    Ok(out)
}

/// Decode every complete HTTP/3 frame in `input`, in order.
///
/// A frame whose declared payload is not fully present is
/// [`QuicError::TruncatedFrame`] (this helper is for complete buffers, such
/// as a finished request stream; the client's control-stream pump parses
/// incrementally itself).
pub fn decode_http3_frames(input: &[u8]) -> Result<Vec<(FrameType, Vec<u8>)>, QuicError> {
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset < input.len() {
        let (header, consumed) = decode_frame_header(&input[offset..])?;
        if header.len > MAX_HTTP3_FRAME_PAYLOAD as u64 {
            return Err(QuicError::FramePayloadTooLarge {
                len: usize::try_from(header.len).unwrap_or(usize::MAX),
                limit: MAX_HTTP3_FRAME_PAYLOAD,
            });
        }
        let payload_len = header.len as usize;
        let Some(frame_end) = consumed.checked_add(payload_len) else {
            return Err(QuicError::TruncatedFrame {
                frame: "HTTP/3",
                needed: usize::MAX,
                available: input.len() - offset,
            });
        };
        let Some(payload) = input.get(offset + consumed..offset + frame_end) else {
            return Err(QuicError::TruncatedFrame {
                frame: "HTTP/3",
                needed: frame_end,
                available: input.len() - offset,
            });
        };
        frames.push((header.ty, payload.to_vec()));
        offset += frame_end;
    }
    Ok(frames)
}

/// Encode a complete HTTP/3 `SETTINGS` frame from `(identifier, value)`
/// pairs (RFC 9114 §7.2.4).
pub fn encode_settings_frame(settings: &[(u64, u64)]) -> Result<Vec<u8>, QuicError> {
    if settings.len() > MAX_SETTINGS_PARAMETERS {
        return Err(QuicError::TooManySettings {
            limit: MAX_SETTINGS_PARAMETERS,
        });
    }
    let mut payload = Vec::new();
    for (identifier, value) in settings {
        payload.extend_from_slice(&encode_varint(*identifier)?);
        payload.extend_from_slice(&encode_varint(*value)?);
    }
    encode_http3_frame(FrameType::Settings, &payload)
}

/// Decode a `SETTINGS` frame payload into `(identifier, value)` pairs.
///
/// A payload with an odd number of varints is
/// [`QuicError::TruncatedFrame`], since RFC 9114 §7.2.4 defines the payload
/// as pairs.
pub fn decode_settings(payload: &[u8]) -> Result<Vec<(u64, u64)>, QuicError> {
    let mut settings = Vec::new();
    let mut offset = 0usize;
    while offset < payload.len() {
        if settings.len() >= MAX_SETTINGS_PARAMETERS {
            return Err(QuicError::TooManySettings {
                limit: MAX_SETTINGS_PARAMETERS,
            });
        }
        let (identifier, consumed) = decode_varint(&payload[offset..])?;
        offset += consumed;
        let (value, consumed) =
            decode_varint(&payload[offset..]).map_err(|_| QuicError::TruncatedFrame {
                frame: "SETTINGS",
                needed: offset + 1,
                available: payload.len(),
            })?;
        offset += consumed;
        settings.push((identifier, value));
    }
    Ok(settings)
}

// ---------------------------------------------------------------------
// Minimal HTTP/3 client over the injected transport
// ---------------------------------------------------------------------

/// A typed HTTP/3 response assembled from a response stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Http3Response {
    /// The `:status` pseudo-header as a number.
    pub status: u16,
    /// Regular header fields in wire order, **excluding** `:status`.
    pub headers: Vec<(String, String)>,
    /// Concatenated `DATA` frame payloads.
    pub body: Vec<u8>,
}

impl Http3Response {
    /// Case-insensitive lookup of a regular response header.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(field, _)| field.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A minimal HTTP/3 request client over an injected [`QuicTransport`].
///
/// # Deliberate pseudo-handshake (not interoperable)
///
/// There is no TLS/ALPN and no QUIC cryptography, so there is no real
/// handshake. The documented sequence is:
///
/// 1. [`Http3Client::connect`] calls [`QuicTransport::connect`] and sends one
///    long-header `Initial` packet carrying a `STREAM` frame with an HTTP/3
///    `SETTINGS` frame on the client control stream (stream 2). The control
///    stream is **not** closed, because RFC 9114 §6.2.1 forbids it and
///    `SETTINGS` is length-delimited.
/// 2. [`Http3Client::await_server_settings`] pumps datagrams until the peer's
///    `SETTINGS` arrives on the server control stream (stream 3), or the
///    datagram budget is exhausted ([`QuicError::HandshakePending`]). This is
///    a separate call because the transport seam is synchronous and
///    non-blocking: the caller drives the fake peer in between.
/// 3. Each request sends `HEADERS` (QPACK literal-only block) and `DATA`
///    (possibly empty) as two `STREAM` frames on a client-initiated
///    bidirectional stream, with FIN on the second. Packets after the first
///    use short headers, which exercises both header formats.
/// 4. [`Http3Client::await_response`] reassembles the response stream with
///    [`StreamAssembler`], decodes `HEADERS` + `DATA` and returns an
///    [`Http3Response`], or [`QuicError::ResponseTimeout`].
///
/// `get`/`post` are the one-shot conveniences (`begin_request` +
/// `await_response`); they only succeed when the peer is driven concurrently
/// or already responded, which is why the split form exists.
///
/// # Not claimed
///
/// Wire interoperability, encryption, ALPN, connection IDs beyond fixed
/// constants, server push, QPACK dynamic tables/Huffman/static indices,
/// field-section acknowledgements, stream cancellation, GOAWAY handling and
/// flow-control enforcement are all out of scope (see the module docs).
pub struct Http3Client<T: QuicTransport> {
    transport: T,
    connection: Option<Box<dyn QuicConnection>>,
    host: String,
    port: u16,
    client_cid: Vec<u8>,
    server_cid: Vec<u8>,
    next_packet_number: u64,
    largest_received: Option<u64>,
    assembler: StreamAssembler,
    control_buffer: Vec<u8>,
    server_settings: Option<Vec<(u64, u64)>>,
    next_request_stream: u64,
    closed: bool,
}

impl<T: QuicTransport> Http3Client<T> {
    /// Wrap a transport. No connection is opened until [`Http3Client::connect`].
    pub fn new(transport: T) -> Self {
        Http3Client {
            transport,
            connection: None,
            host: String::new(),
            port: 0,
            client_cid: PSEUDO_CLIENT_CID.to_vec(),
            server_cid: PSEUDO_SERVER_CID.to_vec(),
            next_packet_number: 0,
            largest_received: None,
            assembler: StreamAssembler::new(),
            control_buffer: Vec::new(),
            server_settings: None,
            next_request_stream: H3_CLIENT_REQUEST_STREAM_FIRST,
            closed: false,
        }
    }

    /// The host passed to the last successful `connect`.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port passed to the last successful `connect`.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether a connection has been opened.
    pub fn is_connected(&self) -> bool {
        self.connection.is_some()
    }

    /// The peer's decoded `SETTINGS` parameters, once received.
    pub fn server_settings(&self) -> Option<&[(u64, u64)]> {
        self.server_settings.as_deref()
    }

    /// Open the connection and send the client control-stream `SETTINGS`.
    pub fn connect(&mut self, host: &str, port: u16) -> Result<(), QuicError> {
        if self.connection.is_some() {
            return Err(QuicError::AlreadyConnected);
        }
        self.host = host.to_string();
        self.port = port;
        let connection = self.transport.connect(host, port)?;
        self.connection = Some(connection);
        let settings = encode_settings_frame(&[])?;
        let frame = encode_frame(&Frame::Stream {
            stream_id: H3_CLIENT_CONTROL_STREAM,
            offset: 0,
            fin: false,
            data: settings,
        })?;
        self.send_packet(&frame, true)
    }

    /// Pump datagrams until the peer's `SETTINGS` has been decoded, returning
    /// a copy. This is the second half of the pseudo-handshake (the first half
    /// is the `SETTINGS` that [`Http3Client::connect`] sends).
    pub fn await_server_settings(&mut self) -> Result<Vec<(u64, u64)>, QuicError> {
        if let Some(settings) = &self.server_settings {
            return Ok(settings.clone());
        }
        if self.connection.is_none() {
            return Err(QuicError::NotConnected);
        }
        let mut examined = 0usize;
        while examined < MAX_HANDSHAKE_DATAGRAMS {
            examined += 1;
            match self.pump_once() {
                Ok(_) => {
                    if let Some(settings) = &self.server_settings {
                        return Ok(settings.clone());
                    }
                }
                Err(QuicError::WouldBlock) => break,
                Err(e) => return Err(e),
            }
        }
        Err(QuicError::HandshakePending {
            datagrams: examined,
        })
    }

    /// Send a request (HEADERS + DATA) and return the request stream id.
    ///
    /// The pseudo-handshake must already have completed (this method attempts
    /// [`Http3Client::await_server_settings`] once and surfaces
    /// [`QuicError::HandshakePending`] if the peer has not answered yet).
    pub fn begin_request(
        &mut self,
        method: &str,
        path: &str,
        authority: &str,
        body: &[u8],
    ) -> Result<u64, QuicError> {
        if self.closed {
            return Err(QuicError::ConnectionClosed);
        }
        if self.connection.is_none() {
            return Err(QuicError::NotConnected);
        }
        if self.server_settings.is_none() {
            self.await_server_settings()?;
        }
        let block = encode_header_block(&[
            (":method", method),
            (":scheme", "https"),
            (":path", path),
            (":authority", authority),
        ])?;
        let headers_frame = encode_http3_frame(FrameType::Headers, &block)?;
        let data_frame = encode_http3_frame(FrameType::Data, body)?;
        let stream_id = self.next_request_stream;
        self.next_request_stream += 4;
        let headers_len = headers_frame.len() as u64;
        let headers_packet = encode_frame(&Frame::Stream {
            stream_id,
            offset: 0,
            fin: false,
            data: headers_frame,
        })?;
        self.send_packet(&headers_packet, false)?;
        let data_packet = encode_frame(&Frame::Stream {
            stream_id,
            offset: headers_len,
            fin: true,
            data: data_frame,
        })?;
        self.send_packet(&data_packet, false)?;
        Ok(stream_id)
    }

    /// Pump datagrams until `stream_id` completes, then decode the response.
    pub fn await_response(&mut self, stream_id: u64) -> Result<Http3Response, QuicError> {
        let mut examined = 0usize;
        while examined < MAX_RESPONSE_DATAGRAMS {
            examined += 1;
            let completed = match self.pump_once() {
                Ok(completed) => completed,
                Err(QuicError::WouldBlock) => {
                    return Err(QuicError::ResponseTimeout {
                        stream_id,
                        datagrams: examined,
                    })
                }
                Err(e) => return Err(e),
            };
            for (completed_stream, bytes) in completed {
                if completed_stream == stream_id {
                    return parse_response_stream(&bytes);
                }
            }
        }
        Err(QuicError::ResponseTimeout {
            stream_id,
            datagrams: examined,
        })
    }

    /// One-shot GET: begin the request, then wait for the response.
    pub fn get(&mut self, path: &str, authority: &str) -> Result<Http3Response, QuicError> {
        let stream_id = self.begin_request("GET", path, authority, &[])?;
        self.await_response(stream_id)
    }

    /// One-shot POST with a body.
    pub fn post(
        &mut self,
        path: &str,
        authority: &str,
        body: &[u8],
    ) -> Result<Http3Response, QuicError> {
        let stream_id = self.begin_request("POST", path, authority, body)?;
        self.await_response(stream_id)
    }

    /// Send `CONNECTION_CLOSE` (application variant) and close the transport.
    pub fn close(&mut self, code: u64, reason: &str) -> Result<(), QuicError> {
        if self.closed {
            return Ok(());
        }
        if self.connection.is_none() {
            return Err(QuicError::NotConnected);
        }
        let frame = encode_frame(&Frame::ConnectionClose {
            application: true,
            error_code: code,
            frame_type: None,
            reason: reason.as_bytes().to_vec(),
        })?;
        self.send_packet(&frame, false)?;
        if let Some(connection) = self.connection.as_mut() {
            connection.close(code, reason)?;
        }
        self.closed = true;
        Ok(())
    }

    /// Receive and process one datagram, returning any non-control streams
    /// that completed. Exposed so a caller can drive the state machine
    /// explicitly instead of using [`Http3Client::get`].
    pub fn pump_once(&mut self) -> Result<Vec<(u64, Vec<u8>)>, QuicError> {
        let Some(connection) = self.connection.as_mut() else {
            return Err(QuicError::NotConnected);
        };
        let mut buffer = vec![0u8; MAX_DATAGRAM_BYTES];
        let len = connection.recv_datagram(&mut buffer)?;
        let payload = self.decode_packet_payload(&buffer[..len])?;
        let mut completed = Vec::new();
        let mut offset = 0usize;
        while offset < payload.len() {
            let (frame, consumed) = decode_frame(&payload[offset..])?;
            offset += consumed;
            match frame {
                Frame::Stream {
                    stream_id,
                    offset: stream_offset,
                    fin,
                    data,
                } => {
                    if let Some(bytes) =
                        self.assembler
                            .insert(stream_id, stream_offset, &data, fin)?
                    {
                        // The completed bytes are enough for the caller, so
                        // release the finished-stream id and keep the
                        // assembler's count cap meaningful for long-lived
                        // connections.
                        self.assembler.forget_finished(stream_id);
                        if stream_id == H3_SERVER_CONTROL_STREAM {
                            self.control_buffer.extend_from_slice(&bytes);
                            self.parse_control_frames()?;
                        } else {
                            completed.push((stream_id, bytes));
                        }
                    }
                }
                Frame::ConnectionClose {
                    error_code, reason, ..
                } => {
                    return Err(QuicError::ConnectionClosedByPeer {
                        error_code,
                        reason: lossy(&reason),
                    });
                }
                // PING, PADDING, flow-control and connection-ID frames are
                // accepted as data and change no state in this layer.
                _ => {}
            }
        }
        self.pump_control_stream()?;
        Ok(completed)
    }

    /// Send one packet carrying `payload`. The first packet of a connection
    /// uses a long `Initial` header; everything else uses a short header
    /// (documented pseudo-handshake behaviour, not real QUIC).
    fn send_packet(&mut self, payload: &[u8], long_header: bool) -> Result<(), QuicError> {
        let packet_number = self.next_packet_number;
        let packet_number_len = packet_number_len(packet_number, None);
        let packet = if long_header {
            LongHeader {
                packet_type: PacketType::Initial,
                version: QUIC_VERSION_1,
                dcid: self.server_cid.clone(),
                scid: self.client_cid.clone(),
                token: Some(Vec::new()),
                packet_number_len,
                packet_number,
                payload: payload.to_vec(),
            }
            .encode()?
        } else {
            ShortHeader {
                spin: false,
                key_phase: false,
                dcid: self.server_cid.clone(),
                packet_number_len,
                packet_number,
                payload: payload.to_vec(),
            }
            .encode()?
        };
        let Some(connection) = self.connection.as_mut() else {
            return Err(QuicError::NotConnected);
        };
        connection.send_datagram(&packet)?;
        self.next_packet_number += 1;
        Ok(())
    }

    /// Decode the packet in a datagram and return its payload, validating the
    /// destination connection ID and rejecting coalesced packets.
    fn decode_packet_payload(&mut self, datagram: &[u8]) -> Result<Vec<u8>, QuicError> {
        let Some(&first) = datagram.first() else {
            return Err(QuicError::TruncatedPacket {
                needed: 1,
                available: 0,
            });
        };
        let (payload, packet_number) = if first & 0x80 != 0 {
            let (header, consumed) = decode_long_header(datagram, self.largest_received)?;
            if consumed != datagram.len() {
                return Err(QuicError::UnexpectedDatagramLength {
                    consumed,
                    len: datagram.len(),
                });
            }
            if header.dcid != self.client_cid {
                return Err(QuicError::UnexpectedConnectionId);
            }
            (header.payload, header.packet_number)
        } else {
            let (header, consumed) =
                decode_short_header(datagram, self.client_cid.len(), self.largest_received)?;
            if consumed != datagram.len() {
                return Err(QuicError::UnexpectedDatagramLength {
                    consumed,
                    len: datagram.len(),
                });
            }
            if header.dcid != self.client_cid {
                return Err(QuicError::UnexpectedConnectionId);
            }
            (header.payload, header.packet_number)
        };
        self.largest_received = Some(
            self.largest_received
                .map_or(packet_number, |largest| largest.max(packet_number)),
        );
        Ok(payload)
    }

    /// Drain contiguous control-stream bytes and parse complete HTTP/3 frames.
    fn pump_control_stream(&mut self) -> Result<(), QuicError> {
        while let Some(chunk) = self.assembler.take_available(H3_SERVER_CONTROL_STREAM) {
            self.control_buffer.extend_from_slice(&chunk);
        }
        self.parse_control_frames()
    }

    /// Parse complete HTTP/3 frames from the buffered control stream,
    /// keeping any trailing partial frame for the next datagram.
    fn parse_control_frames(&mut self) -> Result<(), QuicError> {
        let mut offset = 0usize;
        loop {
            if offset >= self.control_buffer.len() {
                break;
            }
            let Ok((header, consumed)) = decode_frame_header(&self.control_buffer[offset..]) else {
                break; // not enough bytes yet
            };
            let payload_len = match usize::try_from(header.len) {
                Ok(len) => len,
                Err(_) => {
                    return Err(QuicError::FramePayloadTooLarge {
                        len: usize::MAX,
                        limit: MAX_HTTP3_FRAME_PAYLOAD,
                    })
                }
            };
            if payload_len > MAX_HTTP3_FRAME_PAYLOAD {
                return Err(QuicError::FramePayloadTooLarge {
                    len: payload_len,
                    limit: MAX_HTTP3_FRAME_PAYLOAD,
                });
            }
            let Some(frame_end) = consumed.checked_add(payload_len) else {
                return Err(QuicError::FramePayloadTooLarge {
                    len: usize::MAX,
                    limit: MAX_HTTP3_FRAME_PAYLOAD,
                });
            };
            if self.control_buffer.len() - offset < frame_end {
                break; // wait for the rest of this frame
            }
            let payload = self.control_buffer[offset + consumed..offset + frame_end].to_vec();
            offset += frame_end;
            if header.ty == FrameType::Settings {
                if self.server_settings.is_some() {
                    return Err(QuicError::DuplicateSettings);
                }
                self.server_settings = Some(decode_settings(&payload)?);
            }
            // Other control-stream frames are ignored as data.
        }
        if offset > 0 {
            self.control_buffer.drain(..offset);
        }
        if self.control_buffer.len() > MAX_CONTROL_STREAM_BYTES {
            return Err(QuicError::ControlStreamTooLarge {
                len: self.control_buffer.len(),
                limit: MAX_CONTROL_STREAM_BYTES,
            });
        }
        Ok(())
    }
}

/// Decode a completed response stream into an [`Http3Response`].
///
/// `HEADERS` payloads feed the QPACK literal-only decoder (`:status` becomes
/// the status; other pseudo-headers are dropped as data) and `DATA` payloads
/// are concatenated, capped at [`MAX_HTTP3_BODY_BYTES`]. Every other HTTP/3
/// frame type is ignored. A missing `:status` is
/// [`QuicError::MissingStatus`].
pub fn parse_response_stream(bytes: &[u8]) -> Result<Http3Response, QuicError> {
    let mut status: Option<u16> = None;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body: Vec<u8> = Vec::new();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let (header, consumed) = decode_frame_header(&bytes[offset..])?;
        let payload_len =
            usize::try_from(header.len).map_err(|_| QuicError::FramePayloadTooLarge {
                len: usize::MAX,
                limit: MAX_HTTP3_FRAME_PAYLOAD,
            })?;
        let Some(frame_end) = offset
            .checked_add(consumed)
            .and_then(|start| start.checked_add(payload_len))
        else {
            return Err(QuicError::FramePayloadTooLarge {
                len: usize::MAX,
                limit: MAX_HTTP3_FRAME_PAYLOAD,
            });
        };
        if frame_end > bytes.len() {
            return Err(QuicError::TruncatedFrame {
                frame: "HTTP/3",
                needed: frame_end,
                available: bytes.len() - offset,
            });
        }
        let payload = &bytes[offset + consumed..frame_end];
        match header.ty {
            FrameType::Headers => {
                for (name, value) in decode_header_block(payload)? {
                    if name == ":status" {
                        let code = parse_status(&value)?;
                        if status.is_none() {
                            status = Some(code);
                        }
                    } else if name.starts_with(':') {
                        // Other pseudo-headers are carried as data only.
                    } else {
                        headers.push((name, value));
                    }
                }
            }
            FrameType::Data => {
                if body.len() + payload.len() > MAX_HTTP3_BODY_BYTES {
                    return Err(QuicError::FramePayloadTooLarge {
                        len: body.len() + payload.len(),
                        limit: MAX_HTTP3_BODY_BYTES,
                    });
                }
                body.extend_from_slice(payload);
            }
            _ => {}
        }
        offset = frame_end;
    }
    let Some(status) = status else {
        return Err(QuicError::MissingStatus);
    };
    Ok(Http3Response {
        status,
        headers,
        body,
    })
}

/// Parse a `:status` value as a three-digit status code.
fn parse_status(value: &str) -> Result<u16, QuicError> {
    if value.len() != 3 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(QuicError::InvalidStatus(value.to_string()));
    }
    value
        .parse::<u16>()
        .map_err(|_| QuicError::InvalidStatus(value.to_string()))
}
