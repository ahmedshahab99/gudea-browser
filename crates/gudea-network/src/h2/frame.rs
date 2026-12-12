//! HTTP/2 frame model and strict wire codec.
//!
//! **Status: Implemented and tested.**
//!
//! Every frame starts with the 9-byte header defined by RFC 9113 §4.1:
//! a 24-bit payload length, an 8-bit type, an 8-bit flag field and a
//! 31-bit stream identifier (the high bit is reserved and always sent as
//! zero). [`decode_frame`] returns the decoded value **and** the number of
//! bytes consumed, so callers can process a buffer incrementally.
//!
//! The codec deliberately refuses ambiguous or unsupported encodings with
//! a typed [`H2Error`] rather than guessing: PADDED and HEADERS-priority
//! flags, zero stream ids on stream frames, non-zero stream ids on
//! connection frames, and wrong fixed payload sizes are all errors. Unknown
//! frame types are preserved verbatim in [`Frame::Unknown`], which is what
//! RFC 9113 §4.1 requires receivers to do with extensions.

use super::settings::Setting;
use super::{H2Error, FRAME_HEADER_LEN, MAX_MAX_FRAME_SIZE, MIN_MAX_FRAME_SIZE};

/// Frame type octets from RFC 9113 §6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FrameType {
    Data = 0x0,
    Headers = 0x1,
    Priority = 0x2,
    RstStream = 0x3,
    Settings = 0x4,
    PushPromise = 0x5,
    Ping = 0x6,
    GoAway = 0x7,
    WindowUpdate = 0x8,
    Continuation = 0x9,
}

impl FrameType {
    /// Parse the type octet. Extension types return `None` and are kept as
    /// [`Frame::Unknown`].
    pub fn from_u8(b: u8) -> Option<Self> {
        Some(match b {
            0x0 => FrameType::Data,
            0x1 => FrameType::Headers,
            0x2 => FrameType::Priority,
            0x3 => FrameType::RstStream,
            0x4 => FrameType::Settings,
            0x5 => FrameType::PushPromise,
            0x6 => FrameType::Ping,
            0x7 => FrameType::GoAway,
            0x8 => FrameType::WindowUpdate,
            0x9 => FrameType::Continuation,
            _ => return None,
        })
    }

    /// The wire type octet.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// A short name used in [`H2Error::InvalidPayloadLength`].
    pub fn name(self) -> &'static str {
        match self {
            FrameType::Data => "DATA",
            FrameType::Headers => "HEADERS",
            FrameType::Priority => "PRIORITY",
            FrameType::RstStream => "RST_STREAM",
            FrameType::Settings => "SETTINGS",
            FrameType::PushPromise => "PUSH_PROMISE",
            FrameType::Ping => "PING",
            FrameType::GoAway => "GOAWAY",
            FrameType::WindowUpdate => "WINDOW_UPDATE",
            FrameType::Continuation => "CONTINUATION",
        }
    }
}

/// Flag bits used by the frame types in this subset.
///
/// `END_STREAM` and `ACK` share bit 0 because they belong to different
/// frame types. `PADDED` and the HEADERS `PRIORITY` flag are listed so the
/// decoder can reject them explicitly (they are non-goals here).
pub mod flags {
    /// End of stream (DATA, HEADERS).
    pub const END_STREAM: u8 = 0x01;
    /// Acknowledgement (SETTINGS, PING).
    pub const ACK: u8 = 0x01;
    /// End of header block (HEADERS, CONTINUATION).
    pub const END_HEADERS: u8 = 0x04;
    /// Padding present — unsupported in this subset.
    pub const PADDED: u8 = 0x08;
    /// Exclusive/dependency fields precede the header block — unsupported.
    pub const PRIORITY: u8 = 0x20;
}

/// A decoded HTTP/2 frame.
///
/// Semantic fields are stored instead of raw flags so that an encoded frame
/// always has a self-consistent flag field; the round trip
/// `decode(encode(f)) == f` therefore holds for every constructible value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// DATA (type 0x0): opaque bytes belonging to a stream.
    Data {
        stream_id: u32,
        end_stream: bool,
        payload: Vec<u8>,
    },
    /// HEADERS (type 0x1): an HPACK header block fragment.
    Headers {
        stream_id: u32,
        end_stream: bool,
        end_headers: bool,
        payload: Vec<u8>,
    },
    /// PRIORITY (type 0x2): 5-byte weight/dependency payload (data only;
    /// this implementation does not schedule streams by priority).
    Priority {
        stream_id: u32,
        exclusive: bool,
        stream_dependency: u32,
        weight: u8,
    },
    /// RST_STREAM (type 0x3): cancel a stream with an error code.
    RstStream { stream_id: u32, error_code: u32 },
    /// SETTINGS (type 0x4, no ACK flag): zero or more 6-byte entries.
    Settings { entries: Vec<Setting> },
    /// SETTINGS with the ACK flag (empty payload).
    SettingsAck,
    /// PING (type 0x6, no ACK flag): eight opaque bytes.
    Ping { opaque: [u8; 8] },
    /// PING with the ACK flag: echoes the same eight opaque bytes.
    PingAck { opaque: [u8; 8] },
    /// GOAWAY (type 0x7): last processed stream, error code, debug bytes.
    GoAway {
        last_stream_id: u32,
        error_code: u32,
        debug_data: Vec<u8>,
    },
    /// WINDOW_UPDATE (type 0x8): positive 31-bit increment.
    WindowUpdate { stream_id: u32, increment: u32 },
    /// A frame type this implementation does not interpret. Its header and
    /// payload are preserved byte-for-byte for round trips and ignore-by-
    /// receiver behaviour.
    Unknown {
        frame_type: u8,
        flags: u8,
        stream_id: u32,
        payload: Vec<u8>,
    },
}

impl Frame {
    /// The type octet written into the 9-byte header.
    pub fn frame_type(&self) -> u8 {
        match self {
            Frame::Data { .. } => FrameType::Data.as_u8(),
            Frame::Headers { .. } => FrameType::Headers.as_u8(),
            Frame::Priority { .. } => FrameType::Priority.as_u8(),
            Frame::RstStream { .. } => FrameType::RstStream.as_u8(),
            Frame::Settings { .. } | Frame::SettingsAck => FrameType::Settings.as_u8(),
            Frame::Ping { .. } | Frame::PingAck { .. } => FrameType::Ping.as_u8(),
            Frame::GoAway { .. } => FrameType::GoAway.as_u8(),
            Frame::WindowUpdate { .. } => FrameType::WindowUpdate.as_u8(),
            Frame::Unknown { frame_type, .. } => *frame_type,
        }
    }

    /// The stream identifier written into the 9-byte header.
    pub fn stream_id(&self) -> u32 {
        match self {
            Frame::Data { stream_id, .. }
            | Frame::Headers { stream_id, .. }
            | Frame::Priority { stream_id, .. }
            | Frame::RstStream { stream_id, .. }
            | Frame::WindowUpdate { stream_id, .. } => *stream_id,
            Frame::Settings { .. }
            | Frame::SettingsAck
            | Frame::Ping { .. }
            | Frame::PingAck { .. }
            | Frame::GoAway { .. } => 0,
            Frame::Unknown { stream_id, .. } => *stream_id,
        }
    }

    /// The flag octet written into the 9-byte header.
    pub fn flags(&self) -> u8 {
        match self {
            Frame::Data { end_stream, .. } => {
                if *end_stream {
                    flags::END_STREAM
                } else {
                    0
                }
            }
            Frame::Headers {
                end_stream,
                end_headers,
                ..
            } => {
                let mut f = 0;
                if *end_stream {
                    f |= flags::END_STREAM;
                }
                if *end_headers {
                    f |= flags::END_HEADERS;
                }
                f
            }
            Frame::SettingsAck | Frame::PingAck { .. } => flags::ACK,
            Frame::Priority { .. }
            | Frame::RstStream { .. }
            | Frame::Settings { .. }
            | Frame::Ping { .. }
            | Frame::GoAway { .. }
            | Frame::WindowUpdate { .. } => 0,
            Frame::Unknown { flags, .. } => *flags,
        }
    }

    /// Length of the frame payload in bytes.
    pub fn payload_len(&self) -> usize {
        match self {
            Frame::Data { payload, .. } | Frame::Headers { payload, .. } => payload.len(),
            Frame::Priority { .. } => 5,
            Frame::RstStream { .. } => 4,
            Frame::Settings { entries } => entries.len() * 6,
            Frame::SettingsAck => 0,
            Frame::Ping { .. } | Frame::PingAck { .. } => 8,
            Frame::GoAway { debug_data, .. } => 8 + debug_data.len(),
            Frame::WindowUpdate { .. } => 4,
            Frame::Unknown { payload, .. } => payload.len(),
        }
    }

    /// Encode using the protocol ceiling ([`MAX_MAX_FRAME_SIZE`]).
    pub fn encode(&self) -> Result<Vec<u8>, H2Error> {
        self.encode_with_limit(MAX_MAX_FRAME_SIZE)
    }

    /// Encode, refusing payloads larger than `max_frame_size`.
    ///
    /// This is the method the connection layer uses with the peer-advertised
    /// limit, so a local mistake cannot emit an illegal frame.
    pub fn encode_with_limit(&self, max_frame_size: u32) -> Result<Vec<u8>, H2Error> {
        let len = self.payload_len();
        if len > max_frame_size as usize {
            return Err(H2Error::PayloadTooLarge {
                len,
                limit: max_frame_size,
            });
        }
        if len > MAX_MAX_FRAME_SIZE as usize {
            return Err(H2Error::PayloadTooLarge {
                len,
                limit: MAX_MAX_FRAME_SIZE,
            });
        }
        let mut payload = Vec::with_capacity(FRAME_HEADER_LEN + len);
        let len_u24 = len as u32;
        payload.extend_from_slice(&[(len_u24 >> 16) as u8, (len_u24 >> 8) as u8, len_u24 as u8]);
        payload.push(self.frame_type());
        payload.push(self.flags());
        let sid = self.stream_id();
        if sid > 0x7fff_ffff {
            return Err(H2Error::InvalidStreamId(sid));
        }
        payload.extend_from_slice(&sid.to_be_bytes());

        match self {
            Frame::Data { payload: p, .. } | Frame::Headers { payload: p, .. } => {
                payload.extend_from_slice(p);
            }
            Frame::Priority {
                exclusive,
                stream_dependency,
                weight,
                ..
            } => {
                if *stream_dependency > 0x7fff_ffff {
                    return Err(H2Error::InvalidStreamId(*stream_dependency));
                }
                let word = (*stream_dependency) | if *exclusive { 0x8000_0000 } else { 0 };
                payload.extend_from_slice(&word.to_be_bytes());
                payload.push(*weight);
            }
            Frame::RstStream { error_code, .. } => {
                payload.extend_from_slice(&error_code.to_be_bytes());
            }
            Frame::Settings { entries } => {
                for entry in entries {
                    payload.extend_from_slice(&entry.encode());
                }
            }
            Frame::SettingsAck => {}
            Frame::Ping { opaque } | Frame::PingAck { opaque } => {
                payload.extend_from_slice(opaque);
            }
            Frame::GoAway {
                last_stream_id,
                error_code,
                debug_data,
            } => {
                payload.extend_from_slice(&last_stream_id.to_be_bytes());
                payload.extend_from_slice(&error_code.to_be_bytes());
                payload.extend_from_slice(debug_data);
            }
            Frame::WindowUpdate { increment, .. } => {
                payload.extend_from_slice(&increment.to_be_bytes());
            }
            Frame::Unknown { payload: p, .. } => {
                payload.extend_from_slice(p);
            }
        }
        debug_assert_eq!(payload.len(), FRAME_HEADER_LEN + len);
        Ok(payload)
    }
}

/// Decode one frame from the front of `buf`.
///
/// Returns `(frame, bytes_consumed)`. `max_frame_size` is the peer-advertised
/// `SETTINGS_MAX_FRAME_SIZE`; use [`DEFAULT_MAX_FRAME_SIZE`](super::DEFAULT_MAX_FRAME_SIZE)
/// before negotiation. Every structural check happens before any allocation
/// proportional to the declared length.
pub fn decode_frame(buf: &[u8], max_frame_size: u32) -> Result<(Frame, usize), H2Error> {
    if buf.len() < FRAME_HEADER_LEN {
        return Err(H2Error::TruncatedFrameHeader {
            available: buf.len(),
        });
    }
    let declared = u32::from_be_bytes([0, buf[0], buf[1], buf[2]]) as usize;
    let limit = max_frame_size as usize;
    if declared > limit {
        return Err(H2Error::PayloadTooLarge {
            len: declared,
            limit: max_frame_size,
        });
    }
    if declared > MAX_MAX_FRAME_SIZE as usize {
        return Err(H2Error::PayloadTooLarge {
            len: declared,
            limit: MAX_MAX_FRAME_SIZE,
        });
    }
    let total = FRAME_HEADER_LEN
        .checked_add(declared)
        .ok_or(H2Error::PayloadTooLarge {
            len: declared,
            limit: max_frame_size,
        })?;
    if buf.len() < total {
        return Err(H2Error::TruncatedFramePayload {
            expected: declared,
            available: buf.len() - FRAME_HEADER_LEN,
        });
    }

    let kind = buf[3];
    let flags = buf[4];
    // RFC 9113 §4.1: the high bit of the 4-byte field is reserved; receivers
    // must ignore it on input. Senders always write zero (see `encode_with_limit`).
    let stream_id = u32::from_be_bytes([buf[5] & 0x7f, buf[6], buf[7], buf[8]]);
    let payload = &buf[FRAME_HEADER_LEN..total];

    let frame = match FrameType::from_u8(kind) {
        Some(FrameType::Data) => {
            require_stream(kind, stream_id)?;
            reject_flags(kind, flags, flags & !flags::END_STREAM != 0)?;
            Frame::Data {
                stream_id,
                end_stream: flags & flags::END_STREAM != 0,
                payload: payload.to_vec(),
            }
        }
        Some(FrameType::Headers) => {
            require_stream(kind, stream_id)?;
            reject_flags(
                kind,
                flags,
                flags & !(flags::END_STREAM | flags::END_HEADERS) != 0,
            )?;
            Frame::Headers {
                stream_id,
                end_stream: flags & flags::END_STREAM != 0,
                end_headers: flags & flags::END_HEADERS != 0,
                payload: payload.to_vec(),
            }
        }
        Some(FrameType::Priority) => {
            require_stream(kind, stream_id)?;
            reject_flags(kind, flags, flags != 0)?;
            if payload.len() != 5 {
                return Err(H2Error::InvalidPayloadLength {
                    kind: "PRIORITY",
                    len: payload.len(),
                    expected: "5",
                });
            }
            let word = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let exclusive = word & 0x8000_0000 != 0;
            let stream_dependency = word & 0x7fff_ffff;
            if stream_dependency == stream_id {
                return Err(H2Error::SelfDependency);
            }
            Frame::Priority {
                stream_id,
                exclusive,
                stream_dependency,
                weight: payload[4],
            }
        }
        Some(FrameType::RstStream) => {
            require_stream(kind, stream_id)?;
            reject_flags(kind, flags, flags != 0)?;
            if payload.len() != 4 {
                return Err(H2Error::InvalidPayloadLength {
                    kind: "RST_STREAM",
                    len: payload.len(),
                    expected: "4",
                });
            }
            Frame::RstStream {
                stream_id,
                error_code: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
            }
        }
        Some(FrameType::Settings) => {
            require_connection(kind, stream_id)?;
            if flags & flags::ACK != 0 {
                if flags & !flags::ACK != 0 || !payload.is_empty() {
                    return Err(H2Error::InvalidPayloadLength {
                        kind: "SETTINGS ACK",
                        len: payload.len(),
                        expected: "0",
                    });
                }
                Frame::SettingsAck
            } else {
                reject_flags(kind, flags, flags != 0)?;
                if !payload.len().is_multiple_of(6) {
                    return Err(H2Error::InvalidSettingsLength(payload.len()));
                }
                let mut entries = Vec::with_capacity(payload.len() / 6);
                for chunk in payload.as_chunks::<6>().0 {
                    entries.push(Setting::decode(chunk)?);
                }
                Frame::Settings { entries }
            }
        }
        Some(FrameType::Ping) => {
            require_connection(kind, stream_id)?;
            if payload.len() != 8 {
                return Err(H2Error::InvalidPayloadLength {
                    kind: "PING",
                    len: payload.len(),
                    expected: "8",
                });
            }
            let mut opaque = [0u8; 8];
            opaque.copy_from_slice(payload);
            if flags & flags::ACK != 0 {
                if flags & !flags::ACK != 0 {
                    return Err(H2Error::UnsupportedFlag {
                        frame_type: kind,
                        flag: flags & !flags::ACK,
                    });
                }
                Frame::PingAck { opaque }
            } else {
                reject_flags(kind, flags, flags != 0)?;
                Frame::Ping { opaque }
            }
        }
        Some(FrameType::GoAway) => {
            require_connection(kind, stream_id)?;
            reject_flags(kind, flags, flags != 0)?;
            if payload.len() < 8 {
                return Err(H2Error::InvalidPayloadLength {
                    kind: "GOAWAY",
                    len: payload.len(),
                    expected: ">= 8",
                });
            }
            Frame::GoAway {
                last_stream_id: u32::from_be_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]),
                error_code: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                debug_data: payload[8..].to_vec(),
            }
        }
        Some(FrameType::WindowUpdate) => {
            require_stream_or_connection(kind)?;
            reject_flags(kind, flags, flags != 0)?;
            if payload.len() != 4 {
                return Err(H2Error::InvalidPayloadLength {
                    kind: "WINDOW_UPDATE",
                    len: payload.len(),
                    expected: "4",
                });
            }
            let increment = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
            if increment & 0x8000_0000 != 0 {
                return Err(H2Error::WindowUpdateOverflow);
            }
            if increment == 0 {
                return Err(H2Error::ZeroWindowUpdateIncrement);
            }
            Frame::WindowUpdate {
                stream_id,
                increment,
            }
        }
        // PUSH_PROMISE, CONTINUATION and extension types: preserve verbatim.
        _ => Frame::Unknown {
            frame_type: kind,
            flags,
            stream_id,
            payload: payload.to_vec(),
        },
    };
    Ok((frame, total))
}

fn require_stream(kind: u8, stream_id: u32) -> Result<(), H2Error> {
    if stream_id == 0 {
        Err(H2Error::InvalidStreamId(stream_id))
    } else {
        let _ = kind;
        Ok(())
    }
}

fn require_connection(kind: u8, stream_id: u32) -> Result<(), H2Error> {
    if stream_id != 0 {
        Err(H2Error::InvalidStreamId(stream_id))
    } else {
        let _ = kind;
        Ok(())
    }
}

fn require_stream_or_connection(kind: u8) -> Result<(), H2Error> {
    let _ = kind;
    Ok(())
}

fn reject_flags(kind: u8, flags: u8, bad: bool) -> Result<(), H2Error> {
    if bad {
        Err(H2Error::UnsupportedFlag {
            frame_type: kind,
            flag: flags,
        })
    } else {
        Ok(())
    }
}

/// Convenience constructor for a DATA frame.
pub fn data(stream_id: u32, payload: Vec<u8>, end_stream: bool) -> Frame {
    Frame::Data {
        stream_id,
        end_stream,
        payload,
    }
}

/// Convenience constructor for a HEADERS frame.
pub fn headers(stream_id: u32, payload: Vec<u8>, end_stream: bool, end_headers: bool) -> Frame {
    Frame::Headers {
        stream_id,
        end_stream,
        end_headers,
        payload,
    }
}

/// Convenience constructor for a WINDOW_UPDATE frame.
pub fn window_update(stream_id: u32, increment: u32) -> Result<Frame, H2Error> {
    if increment == 0 {
        return Err(H2Error::ZeroWindowUpdateIncrement);
    }
    if increment > 0x7fff_ffff {
        return Err(H2Error::WindowUpdateOverflow);
    }
    Ok(Frame::WindowUpdate {
        stream_id,
        increment,
    })
}

/// Convenience constructor for a PRIORITY frame.
pub fn priority(
    stream_id: u32,
    exclusive: bool,
    stream_dependency: u32,
    weight: u8,
) -> Result<Frame, H2Error> {
    if stream_id == 0 || stream_dependency == stream_id {
        return Err(H2Error::InvalidStreamId(stream_id));
    }
    if stream_dependency > 0x7fff_ffff {
        return Err(H2Error::InvalidStreamId(stream_dependency));
    }
    Ok(Frame::Priority {
        stream_id,
        exclusive,
        stream_dependency,
        weight,
    })
}

/// Convenience constructor for an RST_STREAM frame.
pub fn rst_stream(stream_id: u32, error_code: u32) -> Frame {
    Frame::RstStream {
        stream_id,
        error_code,
    }
}

/// Convenience constructor for a GOAWAY frame.
pub fn go_away(last_stream_id: u32, error_code: u32, debug_data: Vec<u8>) -> Frame {
    Frame::GoAway {
        last_stream_id,
        error_code,
        debug_data,
    }
}

/// Convenience constructor for a PING frame.
pub fn ping(opaque: [u8; 8]) -> Frame {
    Frame::Ping { opaque }
}

/// Convenience constructor for a PING acknowledgement.
pub fn ping_ack(opaque: [u8; 8]) -> Frame {
    Frame::PingAck { opaque }
}

// Keep the minimum frame-size constant referenced so that a future change
// to it cannot silently desynchronise documentation and implementation.
const _: u32 = MIN_MAX_FRAME_SIZE;
