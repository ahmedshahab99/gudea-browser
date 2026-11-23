//! Multiplexed HTTP/2 streams over one injected `Read + Write` transport.
//!
//! **Status: Implemented and tested** with in-memory duplex streams; no
//! sockets are opened here. [`H2Connection`](super::H2Connection) keeps its
//! simple single-stream behaviour; this module adds many concurrent streams
//! on the same byte pipe.
//!
//! # Model
//!
//! * [`H2Stream`] is a per-stream state machine
//!   `Idle → Open → HalfClosed → Closed`. It owns two 31-bit flow-control
//!   windows, an assembled header list, a body, optional trailers and an
//!   optional terminal error. `RST_STREAM` and `GOAWAY` are *data*: they are
//!   recorded on the affected stream instead of unwinding the caller.
//! * [`H2Multiplexer`] owns the transport, the negotiated
//!   [`PeerSettings`], connection-level windows and a map of streams.
//!   [`H2Multiplexer::pump`] drains every frame currently available on the
//!   transport and dispatches each to its stream; a malformed header block
//!   or a bad stream frame only fails that one stream.
//!
//! Requests use HEADERS (without `END_STREAM`) followed by zero or more DATA
//! frames from [`H2Multiplexer::push_data`]; [`H2Multiplexer::end_request`]
//! sends the final empty DATA frame. Responses are collected with
//! [`H2Multiplexer::take_response`] once `END_STREAM` has been observed.
//!
//! # Explicit non-goals (unchanged from the `h2` module)
//!
//! No server push, no HPACK dynamic table or Huffman coding, no priority
//! tree/scheduling, no connection migration and no real TLS integration —
//! the caller supplies an already-trusted byte transport.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};

use super::frame::{data, decode_frame, headers as headers_frame, ping_ack, Frame};
use super::hpack::{decode_headers, encode_request_headers, HeaderList};
use super::settings::{client_preface_with_settings, settings_ack, PeerSettings, WindowState};
use super::{H2Error, FRAME_HEADER_LEN};

/// Upper bound on the body assembled for one stream (32 MiB).
pub use super::connection::MAX_RESPONSE_BODY as MAX_STREAM_BODY;

/// Observable lifecycle of one HTTP/2 stream.
///
/// The normal path is `Idle → Open → HalfClosed → Closed`. `RST_STREAM` and
/// `GOAWAY` move a stream directly to `Closed` with an error recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H2StreamState {
    /// The request HEADERS have been sent; no response frame yet.
    Idle,
    /// Response HEADERS arrived; the body may still be growing.
    Open,
    /// `END_STREAM` was seen; only trailing HEADERS may still arrive.
    HalfClosed,
    /// Terminal: response taken, trailers received, reset or GOAWAY.
    Closed,
}

/// A per-stream terminal condition, kept as data so one bad stream cannot
/// poison the others on the same connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum H2StreamError {
    /// The peer sent `RST_STREAM`.
    Reset { error_code: u32 },
    /// The peer sent `GOAWAY` covering this stream.
    GoAway {
        last_stream_id: u32,
        error_code: u32,
    },
    /// A flow-control or window error on this stream.
    FlowControl(H2Error),
    /// A structural protocol error on this stream's frames.
    Protocol(&'static str),
    /// The header block could not be decoded with the supported HPACK subset.
    Header(H2Error),
    /// The assembled body exceeded [`MAX_STREAM_BODY`].
    BodyTooLarge { limit: usize },
}

/// A single stream's assembled state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H2Stream {
    stream_id: u32,
    state: H2StreamState,
    /// Bytes we may still send on this stream (peer's receive window).
    send_window: WindowState,
    /// Bytes the peer may still send to us on this stream.
    recv_window: WindowState,
    headers: Option<HeaderList>,
    body: Vec<u8>,
    trailers: Option<HeaderList>,
    error: Option<H2StreamError>,
    end_stream: bool,
}

impl H2Stream {
    /// Create a stream in [`H2StreamState::Idle`] with both windows seeded
    /// from the peer's `SETTINGS_INITIAL_WINDOW_SIZE`.
    pub fn new(stream_id: u32, initial_window: u32) -> Self {
        H2Stream {
            stream_id,
            state: H2StreamState::Idle,
            send_window: WindowState::new(initial_window),
            recv_window: WindowState::new(initial_window),
            headers: None,
            body: Vec::new(),
            trailers: None,
            error: None,
            end_stream: false,
        }
    }

    pub fn stream_id(&self) -> u32 {
        self.stream_id
    }

    pub fn state(&self) -> H2StreamState {
        self.state
    }

    pub fn send_window(&self) -> WindowState {
        self.send_window
    }

    pub fn recv_window(&self) -> WindowState {
        self.recv_window
    }

    pub fn headers(&self) -> Option<&HeaderList> {
        self.headers.as_ref()
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn trailers(&self) -> Option<&HeaderList> {
        self.trailers.as_ref()
    }

    pub fn error(&self) -> Option<&H2StreamError> {
        self.error.as_ref()
    }

    pub fn end_stream(&self) -> bool {
        self.end_stream
    }

    pub fn is_closed(&self) -> bool {
        self.state == H2StreamState::Closed
    }

    /// Check whether `n` bytes may be sent without mutating either window.
    pub fn can_send(&self, n: u32) -> Result<(), H2Error> {
        self.send_window.can_consume(n)
    }

    /// Account for `n` bytes we send on this stream.
    pub fn consume_send(&mut self, n: u32) -> Result<(), H2Error> {
        self.send_window.consume(n)
    }

    /// Apply a peer WINDOW_UPDATE to this stream's send window.
    pub fn on_window_update(&mut self, increment: u32) -> Result<(), H2Error> {
        match self.send_window.on_window_update(increment) {
            Ok(()) => Ok(()),
            Err(e) => {
                self.fail_with(H2StreamError::FlowControl(e.clone()));
                Err(e)
            }
        }
    }

    /// Apply a `SETTINGS_INITIAL_WINDOW_SIZE` delta to our send window.
    pub fn apply_initial_window_change(&mut self, new_initial: u32) -> Result<(), H2Error> {
        self.send_window.apply_initial_window_change(new_initial)
    }

    /// Ingest a response HEADERS frame. The first block is the response
    /// headers; any later block is stored as trailers. A malformed or split
    /// block is recorded on this stream only.
    pub fn on_headers(
        &mut self,
        payload: &[u8],
        end_stream: bool,
        end_headers: bool,
    ) -> Result<(), H2StreamError> {
        if self.state == H2StreamState::Closed {
            return Ok(());
        }
        if !end_headers {
            return Err(self.fail_with(H2StreamError::Protocol("HEADERS without END_HEADERS")));
        }
        let block =
            decode_headers(payload).map_err(|e| self.fail_with(H2StreamError::Header(e)))?;
        if self.headers.is_none() {
            self.headers = Some(block);
            if self.state == H2StreamState::Idle {
                self.state = H2StreamState::Open;
            }
        } else {
            self.trailers = Some(block);
        }
        if end_stream {
            self.end_stream = true;
            self.state = if self.trailers.is_some() {
                H2StreamState::Closed
            } else {
                H2StreamState::HalfClosed
            };
        }
        Ok(())
    }

    /// Ingest a response DATA frame, enforcing both the per-stream and the
    /// (caller-checked) connection receive windows and the body-size cap.
    pub fn on_data(&mut self, payload: &[u8], end_stream: bool) -> Result<(), H2Error> {
        if self.state == H2StreamState::Closed {
            return Ok(());
        }
        let n = payload.len() as u32;
        if let Err(e) = self.recv_window.on_data_received(n) {
            self.fail_with(H2StreamError::FlowControl(e.clone()));
            return Err(e);
        }
        if self.body.len() + payload.len() > MAX_STREAM_BODY {
            let e = H2Error::ResponseBodyTooLarge {
                limit: MAX_STREAM_BODY,
            };
            self.fail_with(H2StreamError::BodyTooLarge {
                limit: MAX_STREAM_BODY,
            });
            return Err(e);
        }
        self.body.extend_from_slice(payload);
        if self.state == H2StreamState::Idle {
            self.state = H2StreamState::Open;
        }
        if end_stream {
            self.end_stream = true;
            self.state = H2StreamState::HalfClosed;
        }
        Ok(())
    }

    /// Record an `RST_STREAM` as data and close the stream.
    pub fn on_rst_stream(&mut self, error_code: u32) {
        if self.state != H2StreamState::Closed {
            self.fail_with(H2StreamError::Reset { error_code });
        }
    }

    /// Record a `GOAWAY` as data and close the stream.
    pub fn on_goaway(&mut self, last_stream_id: u32, error_code: u32) {
        if self.state != H2StreamState::Closed {
            self.fail_with(H2StreamError::GoAway {
                last_stream_id,
                error_code,
            });
        }
    }

    /// Finalize a stream that has seen `END_STREAM` but no trailing HEADERS.
    pub fn finalize(&mut self) {
        if self.state == H2StreamState::HalfClosed {
            self.state = H2StreamState::Closed;
        }
    }

    /// Force a terminal error onto this stream (used for malformed frames).
    pub fn fail_with(&mut self, error: H2StreamError) -> H2StreamError {
        if self.state != H2StreamState::Closed {
            self.error = Some(error.clone());
            self.state = H2StreamState::Closed;
        }
        error
    }
}

/// An assembled response, including trailers (empty when none were sent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H2StreamResponse {
    pub stream_id: u32,
    pub status: u16,
    pub headers: HeaderList,
    pub body: Vec<u8>,
    pub trailers: HeaderList,
}

/// Connection state of the multiplexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H2MultiplexerState {
    /// Nothing has been written yet.
    Fresh,
    /// The client preface and SETTINGS have been written; streams may open.
    Ready,
    /// GOAWAY received; no new streams may be opened.
    GoAway {
        last_stream_id: u32,
        error_code: u32,
    },
}

/// A multiplexed HTTP/2 client over an injected `Read + Write` stream.
#[derive(Debug)]
pub struct H2Multiplexer<S> {
    stream: S,
    state: H2MultiplexerState,
    peer: PeerSettings,
    /// Connection-level window for bytes we send.
    send_window: WindowState,
    /// Connection-level window for bytes the peer sends.
    recv_window: WindowState,
    streams: BTreeMap<u32, H2Stream>,
    next_stream_id: u32,
    /// Bytes read but not yet forming a complete frame.
    read_buffer: Vec<u8>,
    /// Number of malformed, stream-scoped frames that were skipped.
    malformed_frames_skipped: usize,
}

impl<S: Read + Write> H2Multiplexer<S> {
    /// Wrap an existing byte stream with RFC default settings.
    pub fn new(stream: S) -> Self {
        H2Multiplexer {
            stream,
            state: H2MultiplexerState::Fresh,
            peer: PeerSettings::new(),
            send_window: WindowState::new(super::DEFAULT_INITIAL_WINDOW_SIZE),
            recv_window: WindowState::new(super::DEFAULT_INITIAL_WINDOW_SIZE),
            streams: BTreeMap::new(),
            next_stream_id: 1,
            read_buffer: Vec::new(),
            malformed_frames_skipped: 0,
        }
    }

    pub fn state(&self) -> H2MultiplexerState {
        self.state
    }

    pub fn peer_settings(&self) -> &PeerSettings {
        &self.peer
    }

    pub fn send_window(&self) -> WindowState {
        self.send_window
    }

    pub fn recv_window(&self) -> WindowState {
        self.recv_window
    }

    pub fn next_stream_id(&self) -> u32 {
        self.next_stream_id
    }

    pub fn goaway(&self) -> Option<(u32, u32)> {
        match self.state {
            H2MultiplexerState::GoAway {
                last_stream_id,
                error_code,
            } => Some((last_stream_id, error_code)),
            _ => None,
        }
    }

    pub fn malformed_frames_skipped(&self) -> usize {
        self.malformed_frames_skipped
    }

    pub fn buffered_bytes(&self) -> usize {
        self.read_buffer.len()
    }

    pub fn stream(&self, stream_id: u32) -> Option<&H2Stream> {
        self.streams.get(&stream_id)
    }

    pub fn streams(&self) -> impl Iterator<Item = &H2Stream> {
        self.streams.values()
    }

    /// Write the client preface followed by an empty SETTINGS frame.
    pub fn handshake(&mut self) -> Result<(), H2Error> {
        if self.state != H2MultiplexerState::Fresh {
            return Err(H2Error::InvalidState("handshake already started"));
        }
        let bytes = client_preface_with_settings(&[])?;
        self.stream.write_all(&bytes)?;
        self.state = H2MultiplexerState::Ready;
        Ok(())
    }

    /// Open a request stream and write its HEADERS frame.
    ///
    /// HEADERS carries `END_HEADERS` but not `END_STREAM`, because a request
    /// body may follow via [`H2Multiplexer::push_data`]. Call
    /// [`H2Multiplexer::end_request`] when the body is complete.
    pub fn open_request(&mut self, headers: &[(&str, &str)]) -> Result<u32, H2Error> {
        let block = encode_request_headers(headers)?;
        self.open_request_with_block(block)
    }

    /// Like [`H2Multiplexer::open_request`], but takes an already-encoded
    /// HPACK block. This lets callers append extra literal fields (see
    /// [`super::hpack::encode_extra_request_headers`]) to the block produced
    /// by the strict six-name request encoder without a second encoding pass.
    pub fn open_request_with_block(&mut self, block: Vec<u8>) -> Result<u32, H2Error> {
        if self.state == H2MultiplexerState::Fresh {
            return Err(H2Error::InvalidState("handshake not sent"));
        }
        if let H2MultiplexerState::GoAway { .. } = self.state {
            return Err(H2Error::InvalidState("connection is closing"));
        }
        let stream_id = self.next_stream_id;
        if stream_id == 0 || stream_id > 0x7fff_ffff {
            return Err(H2Error::InvalidStreamId(stream_id));
        }
        self.write_frame(&headers_frame(stream_id, block, false, true))?;
        self.next_stream_id += 2;
        self.streams.insert(
            stream_id,
            H2Stream::new(stream_id, self.peer.initial_window_size()),
        );
        Ok(stream_id)
    }

    /// Send a DATA frame for `stream_id`, respecting both the connection and
    /// per-stream send windows. Returns a typed error without mutating any
    /// window when the transfer would overrun them.
    pub fn push_data(&mut self, stream_id: u32, bytes: &[u8]) -> Result<(), H2Error> {
        let n = bytes.len() as u32;
        {
            let stream = self
                .streams
                .get(&stream_id)
                .ok_or(H2Error::InvalidState("no such stream"))?;
            if stream.is_closed() {
                return Err(H2Error::InvalidState("stream closed"));
            }
            self.send_window.can_consume(n)?;
            stream.can_send(n)?;
        }
        let frame = data(stream_id, bytes.to_vec(), false);
        // Encode/write first, so a frame-size error leaves the windows intact.
        self.write_frame(&frame)?;
        self.streams
            .get_mut(&stream_id)
            .expect("stream was checked above")
            .consume_send(n)?;
        self.send_window.consume(n)?;
        Ok(())
    }

    /// Send the final empty DATA frame, ending the request side.
    pub fn end_request(&mut self, stream_id: u32) -> Result<(), H2Error> {
        if !self.streams.contains_key(&stream_id) {
            return Err(H2Error::InvalidState("no such stream"));
        }
        self.write_frame(&data(stream_id, Vec::new(), true))
    }

    /// Emit a connection-level WINDOW_UPDATE if the receive window has
    /// dropped to at most half. Returns the increment actually sent.
    pub fn maybe_send_window_update(&mut self) -> Result<Option<u32>, H2Error> {
        if let Some(increment) = self.recv_window.maybe_send_update() {
            self.write_frame(&super::frame::window_update(0, increment)?)?;
            Ok(Some(increment))
        } else {
            Ok(None)
        }
    }

    /// Read every currently available frame and dispatch it to its stream.
    ///
    /// Returns the number of complete frames handled. Partial frames stay in
    /// the internal buffer for the next `pump` call. A structurally bad frame
    /// aimed at a known non-zero stream is recorded on that stream and
    /// skipped; connection-level corruption is returned to the caller.
    pub fn pump(&mut self) -> Result<usize, H2Error> {
        self.read_available()?;
        let mut offset = 0usize;
        let mut handled = 0usize;
        let result = self.decode_available(&mut offset, &mut handled);
        if offset > 0 {
            self.read_buffer.drain(..offset);
        }
        result.map(|()| handled)
    }

    /// Remove a completed stream and return its assembled response.
    ///
    /// Terminal stream data (`RST_STREAM`, `GOAWAY`, flow-control and header
    /// errors) is surfaced as the corresponding typed [`H2Error`]; removing
    /// the stream means a second call for the same id fails.
    pub fn take_response(&mut self, stream_id: u32) -> Result<H2StreamResponse, H2Error> {
        let stream = self
            .streams
            .remove(&stream_id)
            .ok_or(H2Error::InvalidState("no such stream"))?;
        if let Some(error) = stream.error() {
            return Err(stream_error_to_h2(stream_id, error));
        }
        if !stream.end_stream() {
            return Err(H2Error::IncompleteResponse);
        }
        let headers = stream
            .headers()
            .cloned()
            .ok_or(H2Error::IncompleteResponse)?;
        let status = parse_status(&headers)?;
        Ok(H2StreamResponse {
            stream_id,
            status,
            headers,
            body: stream.body().to_vec(),
            trailers: stream.trailers().cloned().unwrap_or_default(),
        })
    }

    // -- internals ---------------------------------------------------------

    fn decode_available(&mut self, offset: &mut usize, handled: &mut usize) -> Result<(), H2Error> {
        loop {
            if *offset >= self.read_buffer.len() {
                break;
            }
            let slice = &self.read_buffer[*offset..];
            let limit = self.peer.max_frame_size();
            match decode_frame(slice, limit) {
                Ok((frame, used)) => {
                    *offset += used;
                    *handled += 1;
                    self.dispatch(frame)?;
                }
                Err(H2Error::TruncatedFrameHeader { .. })
                | Err(H2Error::TruncatedFramePayload { .. }) => break,
                Err(err) => {
                    // Structural error. If the frame names a stream we know
                    // and its declared payload is present, quarantine just
                    // that stream and skip the frame so later streams still
                    // get their data.
                    let declared = if slice.len() >= FRAME_HEADER_LEN {
                        Some(u32::from_be_bytes([0, slice[0], slice[1], slice[2]]) as usize)
                    } else {
                        None
                    };
                    if let Some(declared) = declared {
                        let sid =
                            u32::from_be_bytes([slice[5] & 0x7f, slice[6], slice[7], slice[8]]);
                        let total = FRAME_HEADER_LEN + declared;
                        if sid != 0 && self.streams.contains_key(&sid) && total <= slice.len() {
                            self.streams
                                .get_mut(&sid)
                                .expect("checked above")
                                .fail_with(H2StreamError::Protocol("malformed frame"));
                            self.malformed_frames_skipped += 1;
                            *offset += total;
                            continue;
                        }
                    }
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    fn dispatch(&mut self, frame: Frame) -> Result<(), H2Error> {
        match frame {
            Frame::Settings { entries } => {
                let old_initial = self.peer.initial_window_size();
                self.peer.apply(&entries)?;
                let new_initial = self.peer.initial_window_size();
                if new_initial != old_initial {
                    self.send_window.apply_initial_window_change(new_initial)?;
                    for stream in self.streams.values_mut() {
                        stream.apply_initial_window_change(new_initial)?;
                    }
                }
                self.write_frame(&settings_ack())?;
            }
            Frame::SettingsAck => {}
            Frame::Ping { opaque } => self.write_frame(&ping_ack(opaque))?,
            Frame::PingAck { .. } | Frame::Priority { .. } | Frame::Unknown { .. } => {}
            Frame::WindowUpdate {
                stream_id,
                increment,
            } => {
                if stream_id == 0 {
                    self.send_window.on_window_update(increment)?;
                } else if let Some(stream) = self.streams.get_mut(&stream_id) {
                    let _ = stream.on_window_update(increment);
                }
            }
            Frame::GoAway {
                last_stream_id,
                error_code,
                ..
            } => {
                self.state = H2MultiplexerState::GoAway {
                    last_stream_id,
                    error_code,
                };
                // Streams above the last processed id may still be retried;
                // everything else is closed with the GOAWAY recorded as data.
                let ids: Vec<u32> = self.streams.keys().copied().collect();
                for id in ids {
                    if id > last_stream_id {
                        if let Some(stream) = self.streams.get_mut(&id) {
                            stream.on_goaway(last_stream_id, error_code);
                        }
                    }
                }
            }
            Frame::RstStream {
                stream_id,
                error_code,
            } => {
                if let Some(stream) = self.streams.get_mut(&stream_id) {
                    stream.on_rst_stream(error_code);
                }
            }
            Frame::Headers {
                stream_id,
                end_stream,
                end_headers,
                payload,
            } => {
                if let Some(stream) = self.streams.get_mut(&stream_id) {
                    let _ = stream.on_headers(&payload, end_stream, end_headers);
                }
            }
            Frame::Data {
                stream_id,
                end_stream,
                payload,
            } => {
                self.recv_window.on_data_received(payload.len() as u32)?;
                if let Some(stream) = self.streams.get_mut(&stream_id) {
                    let _ = stream.on_data(&payload, end_stream);
                }
            }
        }
        Ok(())
    }

    fn read_available(&mut self) -> Result<(), H2Error> {
        let mut buf = [0u8; 8192];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => self.read_buffer.extend_from_slice(&buf[..n]),
                Err(ref e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(H2Error::Io(e.to_string())),
            }
        }
        Ok(())
    }

    fn write_frame(&mut self, frame: &Frame) -> Result<(), H2Error> {
        let bytes = frame.encode_with_limit(self.peer.effective_send_frame_size())?;
        self.stream.write_all(&bytes)?;
        Ok(())
    }
}

fn parse_status(headers: &HeaderList) -> Result<u16, H2Error> {
    headers
        .iter()
        .find(|(name, _)| name == ":status")
        .and_then(|(_, value)| value.parse::<u16>().ok())
        .ok_or(H2Error::UnexpectedFrame("HEADERS without numeric :status"))
}

fn stream_error_to_h2(stream_id: u32, error: &H2StreamError) -> H2Error {
    match error {
        H2StreamError::Reset { error_code } => H2Error::StreamReset {
            stream_id,
            error_code: *error_code,
        },
        H2StreamError::GoAway {
            last_stream_id,
            error_code,
        } => H2Error::GoAway {
            last_stream_id: *last_stream_id,
            error_code: *error_code,
        },
        H2StreamError::FlowControl(e) | H2StreamError::Header(e) => e.clone(),
        H2StreamError::Protocol(what) => H2Error::UnexpectedFrame(what),
        H2StreamError::BodyTooLarge { limit } => H2Error::ResponseBodyTooLarge { limit: *limit },
    }
}
