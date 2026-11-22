//! RFC 6455 §5 frame model and strict wire codec.
//!
//! **Status: Implemented and tested.** Client frames are always masked with
//! an injected [`MaskSource`] (never with randomness from this crate);
//! server frames are decoded with the MASK bit required to be clear. All
//! protocol violations are typed [`WebSocketError`] values, never panics.

use super::WebSocketError;

/// Opcode nibbles from RFC 6455 §5.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpCode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl OpCode {
    /// Parse an opcode nibble, rejecting the reserved values with a typed
    /// error (RFC 6455 §5.2: 0x3–0x7 and 0xb–0xf are reserved).
    pub fn from_u8(b: u8) -> Result<Self, WebSocketError> {
        Ok(match b & 0x0f {
            0x0 => OpCode::Continuation,
            0x1 => OpCode::Text,
            0x2 => OpCode::Binary,
            0x8 => OpCode::Close,
            0x9 => OpCode::Ping,
            0xa => OpCode::Pong,
            _ => return Err(WebSocketError::ReservedOpcode(b & 0x0f)),
        })
    }

    /// The wire nibble.
    pub const fn as_u8(self) -> u8 {
        match self {
            OpCode::Continuation => 0x0,
            OpCode::Text => 0x1,
            OpCode::Binary => 0x2,
            OpCode::Close => 0x8,
            OpCode::Ping => 0x9,
            OpCode::Pong => 0xa,
        }
    }

    /// Control frames (close, ping, pong): must have FIN set and a payload
    /// of at most 125 bytes, and may not be fragmented.
    pub const fn is_control(self) -> bool {
        matches!(self, OpCode::Close | OpCode::Ping | OpCode::Pong)
    }

    /// A short name for diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            OpCode::Continuation => "continuation",
            OpCode::Text => "text",
            OpCode::Binary => "binary",
            OpCode::Close => "close",
            OpCode::Ping => "ping",
            OpCode::Pong => "pong",
        }
    }
}

/// A decoded (or to-be-encoded) WebSocket frame. Semantic fields are stored
/// instead of raw bits, so an encoded frame is always self-consistent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// FIN bit: the final fragment of a message.
    pub fin: bool,
    /// Opcode nibble.
    pub opcode: OpCode,
    /// Application payload (already unmasked after decoding).
    pub payload: Vec<u8>,
}

impl Frame {
    /// Construct a frame.
    pub fn new(fin: bool, opcode: OpCode, payload: impl Into<Vec<u8>>) -> Self {
        Frame {
            fin,
            opcode,
            payload: payload.into(),
        }
    }

    /// A final text frame.
    pub fn text(payload: impl Into<Vec<u8>>) -> Self {
        Frame::new(true, OpCode::Text, payload)
    }

    /// A final binary frame.
    pub fn binary(payload: impl Into<Vec<u8>>) -> Self {
        Frame::new(true, OpCode::Binary, payload)
    }

    /// A ping frame.
    pub fn ping(payload: impl Into<Vec<u8>>) -> Self {
        Frame::new(true, OpCode::Ping, payload)
    }

    /// A pong frame.
    pub fn pong(payload: impl Into<Vec<u8>>) -> Self {
        Frame::new(true, OpCode::Pong, payload)
    }

    /// A close frame.
    pub fn close(payload: impl Into<Vec<u8>>) -> Self {
        Frame::new(true, OpCode::Close, payload)
    }
}

/// Deterministic source of the 4-byte client masking key.
///
/// The crate never reads an RNG: production callers can inject a CSPRNG-backed
/// source, and tests inject a fixed or sequenced one.
pub trait MaskSource {
    /// Return the next masking key.
    fn next_mask(&mut self) -> [u8; 4];
}

/// A mask source that repeats one key. Useful for byte-exact tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedMask(pub [u8; 4]);

impl Default for FixedMask {
    /// A deterministic, documented default (test-friendly, **not** a
    /// security-grade random mask). Inject a real source for production use.
    fn default() -> Self {
        FixedMask([0x12, 0x34, 0x56, 0x78])
    }
}

impl MaskSource for FixedMask {
    fn next_mask(&mut self) -> [u8; 4] {
        self.0
    }
}

/// A mask source that walks a fixed sequence, wrapping at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceMask {
    masks: Vec<[u8; 4]>,
    index: usize,
}

impl SequenceMask {
    /// Build a sequenced source. An empty sequence falls back to
    /// [`FixedMask::default`] so masking is always well-defined.
    pub fn new(masks: Vec<[u8; 4]>) -> Self {
        SequenceMask { masks, index: 0 }
    }

    /// Number of keys emitted so far.
    pub fn emitted(&self) -> usize {
        self.index
    }
}

impl MaskSource for SequenceMask {
    fn next_mask(&mut self) -> [u8; 4] {
        let mask = if self.masks.is_empty() {
            FixedMask::default().0
        } else {
            let mask = self.masks[self.index % self.masks.len()];
            self.index += 1;
            mask
        };
        mask
    }
}

impl<F: FnMut() -> [u8; 4]> MaskSource for F {
    fn next_mask(&mut self) -> [u8; 4] {
        self()
    }
}

/// Which side of the connection a frame came from; drives the MASK-bit rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskPolicy {
    /// Server-to-client: the MASK bit MUST be clear (RFC 6455 §5.1).
    ServerToClient,
    /// Client-to-server: the MASK bit MUST be set.
    ClientToServer,
}

/// Encode a frame as sent by a server (MASK bit clear).
pub fn encode_server_frame(frame: &Frame) -> Result<Vec<u8>, WebSocketError> {
    encode_frame(frame, None)
}

/// Encode a frame as sent by a client, masking with the injected source.
pub fn encode_client_frame<M: MaskSource + ?Sized>(
    frame: &Frame,
    mask_source: &mut M,
) -> Result<Vec<u8>, WebSocketError> {
    let mask = mask_source.next_mask();
    encode_frame(frame, Some(mask))
}

fn encode_frame(frame: &Frame, mask: Option<[u8; 4]>) -> Result<Vec<u8>, WebSocketError> {
    validate_outgoing(frame)?;
    let len = frame.payload.len();
    let mut out = Vec::with_capacity(FRAME_HEADER_MIN + len + 4);
    let mut first = if frame.fin { 0x80 } else { 0x00 };
    first |= frame.opcode.as_u8();
    out.push(first);
    let masked = mask.is_some();
    if len <= 125 {
        out.push((len as u8) | if masked { 0x80 } else { 0 });
    } else if len <= u16::MAX as usize {
        out.push(126 | if masked { 0x80 } else { 0 });
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127 | if masked { 0x80 } else { 0 });
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if let Some(key) = mask {
        out.extend_from_slice(&key);
        out.extend(
            frame
                .payload
                .iter()
                .enumerate()
                .map(|(i, &b)| b ^ key[i % 4]),
        );
    } else {
        out.extend_from_slice(&frame.payload);
    }
    Ok(out)
}

fn validate_outgoing(frame: &Frame) -> Result<(), WebSocketError> {
    if frame.opcode.is_control() && !frame.fin {
        return Err(WebSocketError::FragmentedControl);
    }
    if frame.opcode.is_control() && frame.payload.len() > 125 {
        return Err(WebSocketError::ControlPayloadTooLarge {
            len: frame.payload.len(),
        });
    }
    Ok(())
}

/// Minimum frame header: FIN/opcode and payload-length byte.
pub const FRAME_HEADER_MIN: usize = 2;

/// Number of wire bytes needed for the frame whose header starts in `buf`.
///
/// This lets a streaming reader allocate and read the exact frame size before
/// decoding, and enforces `cap` before any allocation based on peer input.
pub fn required_frame_bytes(buf: &[u8], cap: u64) -> Result<usize, WebSocketError> {
    if buf.len() < FRAME_HEADER_MIN {
        return Err(WebSocketError::TruncatedFrameHeader {
            available: buf.len(),
        });
    }
    let marker = buf[1] & 0x7f;
    let (offset, len) = match marker {
        0..=125 => (2usize, marker as u64),
        126 => {
            if buf.len() < 4 {
                return Err(WebSocketError::TruncatedFrameHeader {
                    available: buf.len(),
                });
            }
            (4usize, u16::from_be_bytes([buf[2], buf[3]]) as u64)
        }
        _ => {
            if buf.len() < 10 {
                return Err(WebSocketError::TruncatedFrameHeader {
                    available: buf.len(),
                });
            }
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&buf[2..10]);
            (10usize, u64::from_be_bytes(bytes))
        }
    };
    if len > cap {
        return Err(WebSocketError::FrameTooLarge { len, cap });
    }
    if len & 0x8000_0000_0000_0000 != 0 {
        return Err(WebSocketError::InvalidFrameLength);
    }
    let payload = usize::try_from(len).map_err(|_| WebSocketError::FrameTooLarge { len, cap })?;
    offset
        .checked_add(if buf[1] & 0x80 != 0 { 4 } else { 0 })
        .and_then(|n| n.checked_add(payload))
        .ok_or(WebSocketError::InvalidFrameLength)
}

/// Decode one frame from the front of `buf`.
///
/// Returns the frame and the exact number of bytes consumed, so a caller with
/// a larger buffer can continue with the remaining bytes. Server frames are
/// expected (MASK clear); use [`decode_frame_with_policy`] for client frames.
pub fn decode_frame(buf: &[u8], cap: u64) -> Result<(Frame, usize), WebSocketError> {
    decode_frame_with_policy(buf, cap, MaskPolicy::ServerToClient)
}

/// Decode one frame under an explicit mask policy.
pub fn decode_frame_with_policy(
    buf: &[u8],
    cap: u64,
    policy: MaskPolicy,
) -> Result<(Frame, usize), WebSocketError> {
    if buf.len() < FRAME_HEADER_MIN {
        return Err(WebSocketError::TruncatedFrameHeader {
            available: buf.len(),
        });
    }
    let first = buf[0];
    let fin = first & 0x80 != 0;
    let rsv = first & 0x70;
    if rsv != 0 {
        return Err(WebSocketError::ReservedBitsSet(rsv));
    }
    let opcode = OpCode::from_u8(first)?;
    let second = buf[1];
    let masked = second & 0x80 != 0;
    match policy {
        MaskPolicy::ServerToClient if masked => {
            return Err(WebSocketError::MaskBitMismatch { expected: false });
        }
        MaskPolicy::ClientToServer if !masked => {
            return Err(WebSocketError::MaskBitMismatch { expected: true });
        }
        _ => {}
    }

    let marker = second & 0x7f;
    let mut offset = FRAME_HEADER_MIN;
    let len: u64 = match marker {
        0..=125 => marker as u64,
        126 => {
            if buf.len() < offset + 2 {
                return Err(WebSocketError::TruncatedFrameHeader {
                    available: buf.len(),
                });
            }
            let n = u16::from_be_bytes([buf[offset], buf[offset + 1]]) as u64;
            offset += 2;
            if n <= 125 {
                return Err(WebSocketError::NonMinimalLength);
            }
            n
        }
        127 => {
            if buf.len() < offset + 8 {
                return Err(WebSocketError::TruncatedFrameHeader {
                    available: buf.len(),
                });
            }
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&buf[offset..offset + 8]);
            offset += 8;
            let n = u64::from_be_bytes(bytes);
            if n & 0x8000_0000_0000_0000 != 0 {
                return Err(WebSocketError::InvalidFrameLength);
            }
            if n <= u16::MAX as u64 {
                return Err(WebSocketError::NonMinimalLength);
            }
            n
        }
        _ => unreachable!("marker is 7 bits"),
    };
    if len > cap {
        return Err(WebSocketError::FrameTooLarge { len, cap });
    }
    let key = if masked {
        if buf.len() < offset + 4 {
            return Err(WebSocketError::TruncatedFrameHeader {
                available: buf.len(),
            });
        }
        let mut k = [0u8; 4];
        k.copy_from_slice(&buf[offset..offset + 4]);
        offset += 4;
        Some(k)
    } else {
        None
    };
    let payload_len =
        usize::try_from(len).map_err(|_| WebSocketError::FrameTooLarge { len, cap })?;
    let total = offset
        .checked_add(payload_len)
        .ok_or(WebSocketError::InvalidFrameLength)?;
    if buf.len() < total {
        return Err(WebSocketError::TruncatedFramePayload {
            expected: total,
            available: buf.len(),
        });
    }
    if opcode.is_control() {
        if !fin {
            return Err(WebSocketError::FragmentedControl);
        }
        if payload_len > 125 {
            return Err(WebSocketError::ControlPayloadTooLarge { len: payload_len });
        }
    }
    let mut payload = buf[offset..total].to_vec();
    if let Some(k) = key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= k[i % 4];
        }
    }
    Ok((
        Frame {
            fin,
            opcode,
            payload,
        },
        total,
    ))
}
