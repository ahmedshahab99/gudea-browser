//! Single-stream HTTP/2 connection state machine over an injected stream.
//!
//! **Status: Implemented and tested** with in-memory `Read + Write` streams;
//! no sockets are opened here. The caller owns transport setup (including
//! any future TLS/ALPN layer — see the module-level non-goals).
//!
//! The lifecycle is:
//!
//! 1. [`H2Connection::handshake`] writes the client preface + SETTINGS.
//! 2. [`H2Connection::await_settings`] reads the server SETTINGS, applies the
//!    capped limits and writes a SETTINGS ACK. PINGs are acknowledged here
//!    as well, and WINDOW_UPDATEs are recorded.
//! 3. [`H2Connection::send_get`] writes a HEADERS frame with END_STREAM on a
//!    new odd stream id.
//! 4. [`H2Connection::receive_response`] consumes HEADERS + DATA frames,
//!    returns a [`H2FetchResponse`], and converts GOAWAY / RST_STREAM into
//!    typed errors.
//!
//! [`H2Connection::get`] runs all four steps in sequence. Only one exchange
//! is active at a time: multiplexing is a documented non-goal.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use super::frame::{decode_frame, window_update, Frame};
use super::hpack::{decode_headers, encode_request_headers};
use super::settings::{error_code, settings_ack, PeerSettings, WindowState};
use super::{H2Error, DEFAULT_INITIAL_WINDOW_SIZE, MAX_INITIAL_WINDOW_SIZE};

/// Upper bound on an assembled response body (32 MiB).
pub const MAX_RESPONSE_BODY: usize = 32 * 1024 * 1024;

/// Observable connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H2ConnectionState {
    /// Nothing has been written.
    Fresh,
    /// Preface + SETTINGS written; waiting for the server's SETTINGS.
    HandshakeSent,
    /// Settings exchanged; requests may be sent.
    Ready,
    /// The peer sent GOAWAY; no further streams may be opened.
    GoAway {
        last_stream_id: u32,
        error_code: u32,
    },
    /// The peer reset a stream.
    Reset { stream_id: u32, error_code: u32 },
}

/// HTTP/2 analogue of `fetch::FetchResponse`, assembled from HEADERS + DATA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H2FetchResponse {
    /// Numeric `:status` from the response header block.
    pub status: u16,
    /// Decoded response header fields in wire order (`:status` included).
    pub headers: Vec<(String, String)>,
    /// Concatenated DATA payloads.
    pub body: Vec<u8>,
}

/// A blocking HTTP/2 connection over any `Read + Write` stream.
///
/// The stream is injected, so tests can use a deterministic in-memory
/// double. All framing decisions use the peer-advertised limits, and every
/// failure is a typed [`H2Error`].
#[derive(Debug)]
pub struct H2Connection<S> {
    stream: S,
    state: H2ConnectionState,
    peer: PeerSettings,
    /// Connection-level window for bytes we send.
    send_window: WindowState,
    /// Connection-level window for bytes the peer sends to us.
    recv_window: WindowState,
    /// Per-stream windows (recorded for bookkeeping; we never send DATA).
    stream_windows: BTreeMap<u32, WindowState>,
    next_stream_id: u32,
    active_stream: Option<u32>,
}

impl<S: Read + Write> H2Connection<S> {
    /// Wrap an existing byte stream. Starts in [`H2ConnectionState::Fresh`]
    /// with RFC default limits.
    pub fn new(stream: S) -> Self {
        H2Connection {
            stream,
            state: H2ConnectionState::Fresh,
            peer: PeerSettings::new(),
            send_window: WindowState::new(DEFAULT_INITIAL_WINDOW_SIZE),
            recv_window: WindowState::new(DEFAULT_INITIAL_WINDOW_SIZE),
            stream_windows: BTreeMap::new(),
            next_stream_id: 1,
            active_stream: None,
        }
    }

    /// Current state.
    pub fn state(&self) -> H2ConnectionState {
        self.state
    }

    /// The peer's currently applied SETTINGS.
    pub fn peer_settings(&self) -> &PeerSettings {
        &self.peer
    }

    /// Connection-level send window (bytes we may still write).
    pub fn send_window(&self) -> WindowState {
        self.send_window
    }

    /// Connection-level receive window (bytes the peer may still write).
    pub fn recv_window(&self) -> WindowState {
        self.recv_window
    }

    /// Recorded per-stream send windows.
    pub fn stream_window(&self, stream_id: u32) -> Option<WindowState> {
        self.stream_windows.get(&stream_id).copied()
    }

    /// Identifier that the next request stream will use.
    pub fn next_stream_id(&self) -> u32 {
        self.next_stream_id
    }

    /// Write the 24-byte client preface followed by an empty SETTINGS frame.
    ///
    /// Does not read. A second call is a state error.
    pub fn handshake(&mut self) -> Result<(), H2Error> {
        if self.state != H2ConnectionState::Fresh {
            return Err(H2Error::InvalidState("handshake already started"));
        }
        let bytes = super::settings::client_preface_with_settings(&[])?;
        self.stream.write_all(&bytes)?;
        self.state = H2ConnectionState::HandshakeSent;
        Ok(())
    }

    /// Read frames until the server's SETTINGS has been applied and ACKed.
    ///
    /// PINGs are acknowledged, WINDOW_UPDATEs recorded, and unknown frames
    /// ignored. GOAWAY / RST_STREAM become typed errors.
    pub fn await_settings(&mut self) -> Result<(), H2Error> {
        self.ensure_open()?;
        while self.state == H2ConnectionState::HandshakeSent {
            let frame = self.receive_frame()?;
            match frame {
                Frame::Settings { .. } => {
                    // `receive_frame` already applied limits and sent the ACK.
                }
                Frame::Ping { .. } | Frame::PingAck { .. } => {}
                Frame::WindowUpdate { .. } | Frame::Unknown { .. } => {}
                Frame::GoAway { .. } | Frame::RstStream { .. } => {
                    return Err(self.terminal_error());
                }
                other => {
                    return Err(H2Error::UnexpectedFrame(match other {
                        Frame::Headers { .. } => "HEADERS before SETTINGS",
                        Frame::Data { .. } => "DATA before SETTINGS",
                        _ => "frame before SETTINGS",
                    }));
                }
            }
        }
        Ok(())
    }

    /// Read exactly one frame, handling connection-level control frames
    /// internally and returning the frame for the caller otherwise.
    pub fn receive_frame(&mut self) -> Result<Frame, H2Error> {
        self.ensure_open()?;
        let mut header = [0u8; 9];
        self.read_into(&mut header, |filled| H2Error::TruncatedFrameHeader {
            available: filled,
        })?;
        let declared = u32::from_be_bytes([0, header[0], header[1], header[2]]) as usize;
        let limit = self.peer.max_frame_size();
        if declared > limit as usize {
            return Err(H2Error::PayloadTooLarge {
                len: declared,
                limit,
            });
        }
        let mut wire = Vec::with_capacity(9 + declared);
        wire.extend_from_slice(&header);
        let mut payload = vec![0u8; declared];
        if declared > 0 {
            self.read_into(&mut payload, |filled| H2Error::TruncatedFramePayload {
                expected: declared,
                available: filled,
            })?;
        }
        wire.extend_from_slice(&payload);
        let (frame, _) = decode_frame(&wire, limit)?;

        match &frame {
            Frame::Settings { entries } => {
                let old_initial = self.peer.initial_window_size();
                self.peer.apply(entries)?;
                let new_initial = self.peer.initial_window_size();
                if new_initial != old_initial {
                    self.send_window.apply_initial_window_change(new_initial)?;
                    for window in self.stream_windows.values_mut() {
                        window.apply_initial_window_change(new_initial)?;
                    }
                }
                self.write_frame(&settings_ack())?;
                if self.state == H2ConnectionState::HandshakeSent {
                    self.state = H2ConnectionState::Ready;
                }
            }
            Frame::SettingsAck => {
                if self.state == H2ConnectionState::HandshakeSent {
                    return Err(H2Error::UnexpectedFrame("SETTINGS ACK before SETTINGS"));
                }
            }
            Frame::Ping { opaque } => {
                self.write_frame(&super::frame::ping_ack(*opaque))?;
            }
            Frame::WindowUpdate {
                stream_id,
                increment,
            } => {
                if *stream_id == 0 {
                    self.send_window.on_window_update(*increment)?;
                } else if let Some(window) = self.stream_windows.get_mut(stream_id) {
                    window.on_window_update(*increment)?;
                }
            }
            Frame::GoAway {
                last_stream_id,
                error_code,
                ..
            } => {
                self.state = H2ConnectionState::GoAway {
                    last_stream_id: *last_stream_id,
                    error_code: *error_code,
                };
            }
            Frame::RstStream {
                stream_id,
                error_code,
            } => {
                self.state = H2ConnectionState::Reset {
                    stream_id: *stream_id,
                    error_code: *error_code,
                };
            }
            Frame::Headers { .. } | Frame::Data { .. } => {
                if self.state == H2ConnectionState::HandshakeSent {
                    return Err(H2Error::UnexpectedFrame("HEADERS/DATA before SETTINGS"));
                }
            }
            Frame::Unknown { .. } | Frame::PingAck { .. } | Frame::Priority { .. } => {}
        }
        Ok(frame)
    }

    /// Send a GET on the next odd stream id and return that id.
    ///
    /// Uses `:scheme https`; [`H2Connection::send_get_with_scheme`] allows an
    /// explicit scheme. No request body is sent, so HEADERS carries both
    /// END_HEADERS and END_STREAM.
    pub fn send_get(&mut self, authority: &str, path: &str) -> Result<u32, H2Error> {
        self.send_get_with_scheme("https", authority, path)
    }

    /// Send a GET with an explicit `:scheme` (`http` or `https`).
    pub fn send_get_with_scheme(
        &mut self,
        scheme: &str,
        authority: &str,
        path: &str,
    ) -> Result<u32, H2Error> {
        if self.state != H2ConnectionState::Ready {
            return Err(H2Error::InvalidState("settings not applied"));
        }
        if scheme != "http" && scheme != "https" {
            return Err(H2Error::UnsupportedHeader(scheme.to_string()));
        }
        let stream_id = self.next_stream_id;
        if stream_id == 0 || stream_id > 0x7fff_ffff {
            return Err(H2Error::InvalidStreamId(stream_id));
        }
        let ua = crate::fetch::USER_AGENT;
        let encoded = encode_request_headers(&[
            (":method", "GET"),
            (":scheme", scheme),
            (":path", path),
            (":authority", authority),
            ("accept", "*/*"),
            ("user-agent", ua),
        ])?;
        let frame = super::frame::headers(stream_id, encoded, true, true);
        self.write_frame(&frame)?;
        self.next_stream_id = self.next_stream_id.wrapping_add(2);
        self.active_stream = Some(stream_id);
        self.stream_windows
            .insert(stream_id, WindowState::new(self.peer.initial_window_size()));
        Ok(stream_id)
    }

    /// Emit a connection-level WINDOW_UPDATE if the receive window has
    /// dropped to at most half. Returns the increment actually sent.
    pub fn maybe_send_window_update(&mut self) -> Result<Option<u32>, H2Error> {
        if let Some(increment) = self.recv_window.maybe_send_update() {
            self.write_frame(&window_update(0, increment)?)?;
            Ok(Some(increment))
        } else {
            Ok(None)
        }
    }

    /// Receive HEADERS + DATA for `stream_id` until END_STREAM and assemble
    /// an [`H2FetchResponse`]. Frames for other streams are ignored (there is
    /// no multiplexing). GOAWAY and RST_STREAM become typed errors.
    pub fn receive_response(&mut self, stream_id: u32) -> Result<H2FetchResponse, H2Error> {
        if self.active_stream != Some(stream_id) {
            return Err(H2Error::InvalidState("no such active stream"));
        }
        let mut headers: Option<Vec<(String, String)>> = None;
        let mut body = Vec::new();
        loop {
            let frame = self.receive_frame()?;
            match frame {
                Frame::GoAway { .. } | Frame::RstStream { .. } => {
                    return Err(self.terminal_error());
                }
                Frame::Headers {
                    stream_id: sid,
                    end_stream,
                    end_headers,
                    payload,
                } => {
                    if sid != stream_id {
                        continue;
                    }
                    if !end_headers {
                        return Err(H2Error::ContinuationUnsupported);
                    }
                    headers = Some(decode_headers(&payload)?);
                    if end_stream {
                        break;
                    }
                }
                Frame::Data {
                    stream_id: sid,
                    end_stream,
                    payload,
                } => {
                    if sid != stream_id {
                        continue;
                    }
                    if body.len() + payload.len() > MAX_RESPONSE_BODY {
                        return Err(H2Error::ResponseBodyTooLarge {
                            limit: MAX_RESPONSE_BODY,
                        });
                    }
                    let n = payload.len() as u32;
                    self.recv_window.on_data_received(n)?;
                    if let Some(window) = self.stream_windows.get_mut(&stream_id) {
                        window.on_data_received(n)?;
                    }
                    body.extend_from_slice(&payload);
                    self.maybe_send_window_update()?;
                    if end_stream {
                        break;
                    }
                }
                _ => {}
            }
        }
        let headers = headers.ok_or(H2Error::IncompleteResponse)?;
        let status = headers
            .iter()
            .find(|(name, _)| name == ":status")
            .and_then(|(_, value)| value.parse::<u16>().ok())
            .ok_or(H2Error::UnexpectedFrame("HEADERS without numeric :status"))?;
        self.active_stream = None;
        Ok(H2FetchResponse {
            status,
            headers,
            body,
        })
    }

    /// Convenience sequence: handshake, settings, GET, response.
    pub fn get(&mut self, authority: &str, path: &str) -> Result<H2FetchResponse, H2Error> {
        self.handshake()?;
        self.await_settings()?;
        let stream_id = self.send_get(authority, path)?;
        self.receive_response(stream_id)
    }

    /// Encode and write a frame using the peer's current frame-size limit.
    fn write_frame(&mut self, frame: &Frame) -> Result<(), H2Error> {
        let bytes = frame.encode_with_limit(self.peer.effective_send_frame_size())?;
        self.stream.write_all(&bytes)?;
        Ok(())
    }

    /// Read into `buf`, reporting a typed error with the number of bytes
    /// received when the peer closes early.
    fn read_into<F>(&mut self, buf: &mut [u8], eof: F) -> Result<(), H2Error>
    where
        F: FnOnce(usize) -> H2Error,
    {
        let mut filled = 0usize;
        while filled < buf.len() {
            match self.stream.read(&mut buf[filled..]) {
                Ok(0) => return Err(eof(filled)),
                Ok(n) => filled += n,
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(H2Error::Io(e.to_string())),
            }
        }
        Ok(())
    }

    fn ensure_open(&self) -> Result<(), H2Error> {
        match self.state {
            H2ConnectionState::GoAway { .. } | H2ConnectionState::Reset { .. } => {
                Err(H2Error::InvalidState("connection is closed"))
            }
            _ => Ok(()),
        }
    }

    fn terminal_error(&self) -> H2Error {
        match self.state {
            H2ConnectionState::GoAway {
                last_stream_id,
                error_code,
            } => H2Error::GoAway {
                last_stream_id,
                error_code,
            },
            H2ConnectionState::Reset {
                stream_id,
                error_code,
            } => H2Error::StreamReset {
                stream_id,
                error_code,
            },
            _ => H2Error::InvalidState("no terminal condition"),
        }
    }
}

/// Test-only accessors for deterministic in-memory stream doubles.
#[cfg(test)]
impl<S: Read + Write> H2Connection<S> {
    pub(crate) fn stream_ref(&self) -> &S {
        &self.stream
    }

    pub(crate) fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    pub(crate) fn set_recv_window(&mut self, window: WindowState) {
        self.recv_window = window;
    }
}

// These constants are re-exported through the module root; keeping local
// aliases makes their protocol role explicit at the point of use.
const _: u32 = DEFAULT_INITIAL_WINDOW_SIZE;
const _: u32 = MAX_INITIAL_WINDOW_SIZE;
const _: u32 = error_code::NO_ERROR;
