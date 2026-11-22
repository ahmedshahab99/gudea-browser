//! RFC 6455 client state machine over an injected `Read + Write` stream.
//!
//! **Status: Implemented and tested** with in-memory duplex streams; no
//! sockets and no randomness are used here. The caller owns transport setup,
//! including TLS: pass in an already-connected rustls stream for `wss://`.
//!
//! Lifecycle: [`WebSocket::connect`] writes the upgrade request and validates
//! the `101` response; [`WebSocket::send_text`] / [`WebSocket::send_binary`]
//! write masked frames; [`WebSocket::recv`] reassembles fragments, replies to
//! pings automatically and performs the close handshake.

use std::io::{Read, Write};

use crate::http;

use super::frame::{
    decode_frame, encode_client_frame, required_frame_bytes, FixedMask, Frame, MaskSource, OpCode,
};
use super::handshake::{
    build_request, head_end, parse_websocket_url, validate_response, HandshakeOptions, KeySource,
    WebSocketUrl, MAX_HANDSHAKE_BYTES,
};
use super::WebSocketError;

/// Default cap on one incoming frame payload (16 MiB).
pub const DEFAULT_MAX_FRAME_LEN: u64 = 16 * 1024 * 1024;
/// Default cap on one reassembled message (64 MiB).
pub const DEFAULT_MAX_MESSAGE_LEN: usize = 64 * 1024 * 1024;

/// Tunable limits and handshake headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    /// Subprotocols offered to the server, in preference order.
    pub subprotocols: Vec<String>,
    /// Optional `Origin` header value.
    pub origin: Option<String>,
    /// Largest accepted single-frame payload.
    pub max_frame_len: u64,
    /// Largest accepted reassembled text/binary message.
    pub max_message_len: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        ClientConfig {
            subprotocols: Vec::new(),
            origin: None,
            max_frame_len: DEFAULT_MAX_FRAME_LEN,
            max_message_len: DEFAULT_MAX_MESSAGE_LEN,
        }
    }
}

impl ClientConfig {
    fn handshake_options(&self) -> HandshakeOptions {
        HandshakeOptions {
            subprotocols: self.subprotocols.clone(),
            origin: self.origin.clone(),
        }
    }
}

/// Observable connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSocketState {
    /// The handshake is in progress (only visible through errors).
    Connecting,
    /// Open: frames may be sent and received.
    Open,
    /// A close frame was sent; waiting for the peer's close.
    Closing { code: u16 },
    /// The close handshake completed.
    Closed,
}

/// A text or binary application message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// A UTF-8 text message (validated after full reassembly).
    Text(String),
    /// An opaque binary message.
    Binary(Vec<u8>),
}

/// A ping payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping {
    /// Application bytes echoed by the automatic pong.
    pub payload: Vec<u8>,
}

/// A pong payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong {
    /// Application bytes from the peer.
    pub payload: Vec<u8>,
}

/// A close frame with a validated status code and UTF-8 reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Close {
    /// `None` when the peer omitted a status code (RFC 6455 §5.5.1).
    pub code: Option<u16>,
    /// Reason text, empty when absent.
    pub reason: String,
}

/// Typed events returned by [`WebSocket::recv`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A complete text/binary message.
    Message(Message),
    /// A ping; a pong has already been written to the stream.
    Ping(Ping),
    /// An unsolicited or solicited pong.
    Pong(Pong),
    /// A close frame; the handshake has completed and the state is closed.
    Close(Close),
}

#[derive(Debug)]
struct Reassembly {
    opcode: OpCode,
    data: Vec<u8>,
}

/// A blocking RFC 6455 client over any injected `Read + Write` byte stream.
#[derive(Debug)]
pub struct WebSocket<S, M = FixedMask> {
    stream: S,
    mask: M,
    url: WebSocketUrl,
    state: WebSocketState,
    config: ClientConfig,
    selected_subprotocol: Option<String>,
    reassembly: Option<Reassembly>,
}

impl<S: Read + Write> WebSocket<S, FixedMask> {
    /// Connect with the default config and a deterministic fixed mask.
    ///
    /// `key_source` supplies the 16-byte nonce; no randomness is read here.
    /// For production use prefer [`WebSocket::connect_with_mask`] with a
    /// CSPRNG-backed key and mask source.
    pub fn connect<K: KeySource>(
        stream: S,
        url: &str,
        key_source: K,
    ) -> Result<Self, WebSocketError> {
        Self::connect_with_config(stream, url, key_source, ClientConfig::default())
    }

    /// Connect with custom limits/headers and the default mask source.
    pub fn connect_with_config<K: KeySource>(
        stream: S,
        url: &str,
        key_source: K,
        config: ClientConfig,
    ) -> Result<Self, WebSocketError> {
        Self::connect_with_mask(stream, url, key_source, config, FixedMask::default())
    }
}

impl<S: Read + Write, M: MaskSource> WebSocket<S, M> {
    /// Connect with explicit key and mask sources. The mask source is used
    /// for every outgoing frame, including automatic pongs and close frames.
    pub fn connect_with_mask<K: KeySource>(
        mut stream: S,
        url: &str,
        mut key_source: K,
        config: ClientConfig,
        mask: M,
    ) -> Result<Self, WebSocketError> {
        let parsed = parse_websocket_url(url)?;
        let mut key = [0u8; 16];
        key_source.next_key(&mut key);
        let request = build_request(&parsed, &key, &config.handshake_options())?;
        stream.write_all(&request)?;

        let mut head = Vec::new();
        loop {
            if let Some(end) = head_end(&head) {
                let response = http::parse_response(&head[..end])?;
                let selected = validate_response(&response, &key, &config.handshake_options())?;
                break Ok(Self {
                    stream,
                    mask,
                    url: parsed,
                    state: WebSocketState::Open,
                    config,
                    selected_subprotocol: selected,
                    reassembly: None,
                });
            }
            if head.len() >= MAX_HANDSHAKE_BYTES {
                return Err(WebSocketError::HandshakeTooLarge {
                    cap: MAX_HANDSHAKE_BYTES,
                });
            }
            let mut byte = [0u8; 1];
            match stream.read(&mut byte) {
                Ok(0) => return Err(WebSocketError::HandshakeTruncated),
                Ok(_) => head.push(byte[0]),
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(WebSocketError::Io(e.to_string())),
            }
        }
    }

    /// Current connection state.
    pub fn state(&self) -> WebSocketState {
        self.state
    }

    /// Parsed URL used for the handshake.
    pub fn url(&self) -> &WebSocketUrl {
        &self.url
    }

    /// Subprotocol selected by the server, if any.
    pub fn selected_subprotocol(&self) -> Option<&str> {
        self.selected_subprotocol.as_deref()
    }

    /// Current configuration.
    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    /// Borrow the underlying stream (useful for timeouts).
    pub fn stream(&self) -> &S {
        &self.stream
    }

    /// Mutably borrow the underlying stream.
    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    /// Consume the client and return the stream. A live connection is left
    /// open; the caller owns its shutdown.
    pub fn into_inner(self) -> S {
        self.stream
    }

    /// Send a final text frame.
    pub fn send_text(&mut self, text: &str) -> Result<(), WebSocketError> {
        self.send_data(OpCode::Text, text.as_bytes())
    }

    /// Send a final binary frame.
    pub fn send_binary(&mut self, data: &[u8]) -> Result<(), WebSocketError> {
        self.send_data(OpCode::Binary, data)
    }

    /// Send a ping. The matching pong, if any, arrives through [`Self::recv`].
    pub fn send_ping(&mut self, payload: &[u8]) -> Result<(), WebSocketError> {
        self.ensure_open()?;
        self.write_frame(&Frame::ping(payload))
    }

    /// Send a close frame and enter [`WebSocketState::Closing`].
    ///
    /// Call [`Self::recv`] afterwards to consume the peer's close and reach
    /// [`WebSocketState::Closed`].
    pub fn send_close(&mut self, code: u16, reason: &str) -> Result<(), WebSocketError> {
        self.ensure_open()?;
        validate_close_code(code)?;
        self.write_frame(&close_frame(Some(code), reason))?;
        self.state = WebSocketState::Closing { code };
        Ok(())
    }

    /// Read frames until one complete application/control event is ready.
    ///
    /// Ping frames are answered with a pong before the event is returned.
    /// Control frames may interleave a fragmented message.
    pub fn recv(&mut self) -> Result<Event, WebSocketError> {
        loop {
            if self.state == WebSocketState::Closed {
                return Err(WebSocketError::InvalidState("connection is closed"));
            }
            let frame = self.read_frame()?;
            match frame.opcode {
                OpCode::Ping => {
                    let payload = frame.payload;
                    self.write_frame(&Frame::pong(payload.clone()))?;
                    return Ok(Event::Ping(Ping { payload }));
                }
                OpCode::Pong => {
                    return Ok(Event::Pong(Pong {
                        payload: frame.payload,
                    }))
                }
                OpCode::Close => {
                    let close = parse_close(&frame.payload)?;
                    if self.state == WebSocketState::Open {
                        self.write_frame(&close_frame(close.code, ""))?;
                    }
                    self.state = WebSocketState::Closed;
                    self.reassembly = None;
                    return Ok(Event::Close(close));
                }
                OpCode::Text | OpCode::Binary => {
                    if self.reassembly.is_some() {
                        return Err(WebSocketError::UnexpectedDataDuringFragmentation);
                    }
                    if frame.fin {
                        let message = self.message_from(frame.opcode, frame.payload)?;
                        return Ok(Event::Message(message));
                    }
                    self.reassembly = Some(Reassembly {
                        opcode: frame.opcode,
                        data: frame.payload,
                    });
                }
                OpCode::Continuation => {
                    let active = self
                        .reassembly
                        .as_mut()
                        .ok_or(WebSocketError::UnexpectedContinuation)?;
                    let combined = active.data.len().checked_add(frame.payload.len()).ok_or(
                        WebSocketError::MessageTooLarge {
                            len: usize::MAX,
                            cap: self.config.max_message_len,
                        },
                    )?;
                    if combined > self.config.max_message_len {
                        return Err(WebSocketError::MessageTooLarge {
                            len: combined,
                            cap: self.config.max_message_len,
                        });
                    }
                    active.data.extend_from_slice(&frame.payload);
                    if frame.fin {
                        let done = self.reassembly.take().expect("checked above");
                        let message = self.message_from(done.opcode, done.data)?;
                        return Ok(Event::Message(message));
                    }
                }
            }
        }
    }

    fn send_data(&mut self, opcode: OpCode, data: &[u8]) -> Result<(), WebSocketError> {
        self.ensure_open()?;
        if data.len() > self.config.max_message_len {
            return Err(WebSocketError::MessageTooLarge {
                len: data.len(),
                cap: self.config.max_message_len,
            });
        }
        self.write_frame(&Frame::new(true, opcode, data))
    }

    fn write_frame(&mut self, frame: &Frame) -> Result<(), WebSocketError> {
        let bytes = encode_client_frame(frame, &mut self.mask)?;
        self.stream.write_all(&bytes)?;
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Frame, WebSocketError> {
        let mut prefix = [0u8; 2];
        read_exact(&mut self.stream, &mut prefix)?;
        let total = required_frame_bytes(&prefix, self.config.max_frame_len)?;
        let mut wire = Vec::with_capacity(total);
        wire.extend_from_slice(&prefix);
        wire.resize(total, 0);
        read_exact(&mut self.stream, &mut wire[2..])?;
        let (frame, _) = decode_frame(&wire, self.config.max_frame_len)?;
        Ok(frame)
    }

    fn message_from(&self, opcode: OpCode, payload: Vec<u8>) -> Result<Message, WebSocketError> {
        if payload.len() > self.config.max_message_len {
            return Err(WebSocketError::MessageTooLarge {
                len: payload.len(),
                cap: self.config.max_message_len,
            });
        }
        Ok(match opcode {
            OpCode::Text => {
                Message::Text(String::from_utf8(payload).map_err(|_| WebSocketError::InvalidUtf8)?)
            }
            OpCode::Binary => Message::Binary(payload),
            _ => return Err(WebSocketError::InvalidState("not a data opcode")),
        })
    }

    fn ensure_open(&self) -> Result<(), WebSocketError> {
        if self.state != WebSocketState::Open {
            Err(WebSocketError::InvalidState("connection is not open"))
        } else {
            Ok(())
        }
    }
}

/// Validate a RFC 6455 close status code for wire use.
pub fn is_valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

fn validate_close_code(code: u16) -> Result<(), WebSocketError> {
    if is_valid_close_code(code) {
        Ok(())
    } else {
        Err(WebSocketError::InvalidCloseCode(code))
    }
}

fn parse_close(payload: &[u8]) -> Result<Close, WebSocketError> {
    if payload.is_empty() {
        return Ok(Close {
            code: None,
            reason: String::new(),
        });
    }
    if payload.len() == 1 {
        return Err(WebSocketError::InvalidClosePayload);
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    validate_close_code(code)?;
    let reason =
        String::from_utf8(payload[2..].to_vec()).map_err(|_| WebSocketError::InvalidCloseReason)?;
    Ok(Close {
        code: Some(code),
        reason,
    })
}

fn close_frame(code: Option<u16>, reason: &str) -> Frame {
    let mut payload = Vec::with_capacity(reason.len() + 2);
    if let Some(code) = code {
        payload.extend_from_slice(&code.to_be_bytes());
    }
    payload.extend_from_slice(reason.as_bytes());
    Frame::close(payload)
}

fn read_exact<S: Read>(stream: &mut S, buf: &mut [u8]) -> Result<(), WebSocketError> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match stream.read(&mut buf[filled..]) {
            Ok(0) => {
                return Err(WebSocketError::TruncatedFramePayload {
                    expected: buf.len(),
                    available: filled,
                });
            }
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(WebSocketError::Io(e.to_string())),
        }
    }
    Ok(())
}
