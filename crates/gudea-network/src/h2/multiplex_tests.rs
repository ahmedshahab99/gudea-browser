//! Deterministic tests for multiplexed HTTP/2 streams. Every test uses
//! in-memory duplex streams (no sockets, no clock, no real network).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;

use super::frame::{
    data, decode_frame, flags, go_away, headers, ping, ping_ack, rst_stream, window_update, Frame,
    FrameType,
};
use super::hpack::encode_request_headers;
use super::multiplex::{
    H2Multiplexer, H2MultiplexerState, H2Stream, H2StreamError, H2StreamState, MAX_STREAM_BODY,
};
use super::settings::{error_code, Setting};
use super::{decode_headers, H2Error, CLIENT_PREFACE, DEFAULT_INITIAL_WINDOW_SIZE};

// ---------------------------------------------------------------------------
// In-memory duplex pipe
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Channel(Rc<RefCell<VecDeque<u8>>>);

impl Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut queue = self.0.borrow_mut();
        let n = buf.len().min(queue.len());
        for slot in buf[..n].iter_mut() {
            *slot = queue.pop_front().expect("n <= queue.len()");
        }
        Ok(n)
    }
}

impl Write for Channel {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend(buf.iter().copied());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
struct Duplex {
    read: Channel,
    write: Channel,
}

impl Read for Duplex {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read.read(buf)
    }
}

impl Write for Duplex {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn pair() -> (Duplex, Duplex) {
    let a = Rc::new(RefCell::new(VecDeque::new()));
    let b = Rc::new(RefCell::new(VecDeque::new()));
    (
        Duplex {
            read: Channel(a.clone()),
            write: Channel(b.clone()),
        },
        Duplex {
            read: Channel(b),
            write: Channel(a),
        },
    )
}

fn drain<R: Read>(reader: &mut R) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    out
}

fn feed(server: &mut Duplex, frames: &[Frame]) {
    for frame in frames {
        server.write_all(&frame.encode().unwrap()).unwrap();
    }
}

/// A multiplexer that has written its preface + SETTINGS; the server-side
/// bytes from the handshake are drained so later assertions see only the
/// frames produced by the operation under test.
fn client_pair() -> (H2Multiplexer<Duplex>, Duplex) {
    let (client, mut server) = pair();
    let mut mux = H2Multiplexer::new(client);
    mux.handshake().unwrap();
    let _ = drain(&mut server);
    (mux, server)
}

fn literal(name: &str, value: &str) -> Vec<u8> {
    assert!(name.len() < 128 && value.len() < 128);
    let mut out = vec![0x00, name.len() as u8];
    out.extend_from_slice(name.as_bytes());
    out.push(value.len() as u8);
    out.extend_from_slice(value.as_bytes());
    out
}

fn response_headers(status_index: u8, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = vec![0x80 | status_index];
    for (name, value) in extra {
        out.extend_from_slice(&literal(name, value));
    }
    out
}

fn req(path: &'static str) -> [(&'static str, &'static str); 3] {
    [
        (":method", "GET"),
        (":path", path),
        (":authority", "example.com"),
    ]
}

fn settings(entries: &[Setting]) -> Frame {
    Frame::Settings {
        entries: entries.to_vec(),
    }
}

// ---------------------------------------------------------------------------
// H2Stream state machine
// ---------------------------------------------------------------------------

#[test]
fn stream_starts_idle_with_windows() {
    let stream = H2Stream::new(1, 100);
    assert_eq!(stream.stream_id(), 1);
    assert_eq!(stream.state(), H2StreamState::Idle);
    assert_eq!(stream.send_window().available(), 100);
    assert_eq!(stream.recv_window().available(), 100);
    assert!(stream.headers().is_none());
    assert!(stream.body().is_empty());
    assert!(stream.trailers().is_none());
    assert!(stream.error().is_none());
    assert!(!stream.end_stream());
    assert!(!stream.is_closed());
}

#[test]
fn stream_headers_without_end_stream_opens_stream() {
    let mut stream = H2Stream::new(1, 100);
    stream
        .on_headers(&response_headers(8, &[]), false, true)
        .unwrap();
    assert_eq!(stream.state(), H2StreamState::Open);
    let headers = stream.headers().unwrap();
    assert_eq!(headers[0], (":status".to_string(), "200".to_string()));
    assert!(!stream.end_stream());
}

#[test]
fn stream_data_without_end_stream_keeps_open_state() {
    let mut stream = H2Stream::new(1, 100);
    stream
        .on_headers(&response_headers(8, &[]), false, true)
        .unwrap();
    stream.on_data(b"ab", false).unwrap();
    assert_eq!(stream.state(), H2StreamState::Open);
    assert_eq!(stream.body(), b"ab");
    assert_eq!(stream.recv_window().available(), 98);
}

#[test]
fn stream_data_end_stream_half_closes() {
    let mut stream = H2Stream::new(1, 100);
    stream
        .on_headers(&response_headers(8, &[]), false, true)
        .unwrap();
    stream.on_data(b"ab", true).unwrap();
    assert_eq!(stream.state(), H2StreamState::HalfClosed);
    assert!(stream.end_stream());
    assert!(!stream.is_closed());
}

#[test]
fn stream_trailers_close_after_half_closed() {
    let mut stream = H2Stream::new(1, 100);
    stream
        .on_headers(&response_headers(8, &[]), false, true)
        .unwrap();
    stream.on_data(b"x", true).unwrap();
    assert_eq!(stream.state(), H2StreamState::HalfClosed);
    let trailers = literal("x-checksum", "ok");
    stream.on_headers(&trailers, true, true).unwrap();
    assert_eq!(stream.state(), H2StreamState::Closed);
    assert_eq!(
        stream.trailers().unwrap()[0],
        ("x-checksum".to_string(), "ok".to_string())
    );
}

#[test]
fn stream_headers_end_stream_half_closes() {
    let mut stream = H2Stream::new(1, 100);
    stream
        .on_headers(&response_headers(13, &[]), true, true)
        .unwrap();
    assert_eq!(stream.state(), H2StreamState::HalfClosed);
    assert!(stream.end_stream());
    assert!(stream.body().is_empty());
}

#[test]
fn stream_reset_closes_and_records_error() {
    let mut stream = H2Stream::new(1, 100);
    stream.on_rst_stream(error_code::CANCEL);
    assert_eq!(stream.state(), H2StreamState::Closed);
    assert_eq!(
        stream.error(),
        Some(&H2StreamError::Reset {
            error_code: error_code::CANCEL
        })
    );
}

#[test]
fn stream_goaway_closes_and_records_error() {
    let mut stream = H2Stream::new(3, 100);
    stream.on_goaway(1, error_code::NO_ERROR);
    assert_eq!(stream.state(), H2StreamState::Closed);
    assert_eq!(
        stream.error(),
        Some(&H2StreamError::GoAway {
            last_stream_id: 1,
            error_code: 0
        })
    );
}

#[test]
fn stream_flow_control_exhaustion_is_isolated_error() {
    let mut stream = H2Stream::new(1, 3);
    let err = stream.on_data(b"abcd", false).unwrap_err();
    assert!(matches!(err, H2Error::FlowControlViolation { .. }));
    assert_eq!(stream.state(), H2StreamState::Closed);
    assert!(matches!(
        stream.error(),
        Some(H2StreamError::FlowControl(_))
    ));
}

#[test]
fn stream_malformed_hpack_is_per_stream_error() {
    let mut stream = H2Stream::new(1, 100);
    // Huffman-coded literal: the `H` bit is a documented non-goal.
    let err = stream
        .on_headers(&[0x00, 0x81, 0x00], false, true)
        .unwrap_err();
    assert_eq!(err, H2StreamError::Header(H2Error::HuffmanUnsupported));
    assert_eq!(stream.state(), H2StreamState::Closed);
    assert_eq!(
        stream.error(),
        Some(&H2StreamError::Header(H2Error::HuffmanUnsupported))
    );
}

#[test]
fn stream_split_headers_is_a_per_stream_error() {
    let mut stream = H2Stream::new(1, 100);
    let err = stream
        .on_headers(&response_headers(8, &[]), false, false)
        .unwrap_err();
    assert_eq!(err, H2StreamError::Protocol("HEADERS without END_HEADERS"));
    assert!(stream.is_closed());
}

#[test]
fn stream_late_frames_after_close_are_ignored() {
    let mut stream = H2Stream::new(1, 100);
    stream.on_rst_stream(error_code::CANCEL);
    stream
        .on_headers(&response_headers(8, &[]), false, true)
        .unwrap();
    stream.on_data(b"late", true).unwrap();
    assert!(stream.headers().is_none());
    assert!(stream.body().is_empty());
    assert!(stream.trailers().is_none());
    assert_eq!(
        stream.error(),
        Some(&H2StreamError::Reset {
            error_code: error_code::CANCEL
        })
    );
}

#[test]
fn stream_window_update_grows_send_window() {
    let mut stream = H2Stream::new(1, 100);
    stream.on_window_update(50).unwrap();
    assert_eq!(stream.send_window().available(), 150);
}

#[test]
fn stream_push_data_consumes_send_window() {
    let mut stream = H2Stream::new(1, 100);
    stream.consume_send(40).unwrap();
    assert_eq!(stream.send_window().available(), 60);
    assert!(stream.can_send(60).is_ok());
    assert!(stream.can_send(61).is_err());
}

#[test]
fn stream_push_data_beyond_window_is_error() {
    let mut stream = H2Stream::new(1, 3);
    assert_eq!(
        stream.consume_send(4).unwrap_err(),
        H2Error::FlowControlViolation {
            available: 3,
            requested: 4
        }
    );
    assert_eq!(stream.send_window().available(), 3);
}

#[test]
fn stream_body_limit_constant_is_documented() {
    assert_eq!(MAX_STREAM_BODY, 32 * 1024 * 1024);
    let mut stream = H2Stream::new(1, 100);
    stream.on_data(b"small", false).unwrap();
    assert_eq!(stream.body(), b"small");
}

// ---------------------------------------------------------------------------
// H2Multiplexer — handshake, settings, control frames
// ---------------------------------------------------------------------------

#[test]
fn multiplexer_starts_fresh() {
    let (client, _) = pair();
    let mux = H2Multiplexer::new(client);
    assert_eq!(mux.state(), H2MultiplexerState::Fresh);
    assert_eq!(mux.next_stream_id(), 1);
    assert_eq!(mux.send_window().initial(), DEFAULT_INITIAL_WINDOW_SIZE);
    assert_eq!(mux.recv_window().initial(), DEFAULT_INITIAL_WINDOW_SIZE);
    assert_eq!(mux.buffered_bytes(), 0);
    assert_eq!(mux.malformed_frames_skipped(), 0);
    assert!(mux.goaway().is_none());
}

#[test]
fn handshake_writes_preface_and_settings() {
    let (client, mut server) = pair();
    let mut mux = H2Multiplexer::new(client);
    mux.handshake().unwrap();
    assert_eq!(mux.state(), H2MultiplexerState::Ready);
    let mut expected = CLIENT_PREFACE.to_vec();
    expected.extend_from_slice(
        &super::frame::Frame::Settings { entries: vec![] }
            .encode()
            .unwrap(),
    );
    assert_eq!(drain(&mut server), expected);
}

#[test]
fn handshake_twice_is_state_error() {
    let (mut mux, _) = client_pair();
    assert_eq!(
        mux.handshake().unwrap_err(),
        H2Error::InvalidState("handshake already started")
    );
}

#[test]
fn pump_applies_server_settings_and_acks() {
    let (mut mux, mut server) = client_pair();
    feed(
        &mut server,
        &[settings(&[
            Setting::MaxFrameSize(32_768),
            Setting::InitialWindowSize(100_000),
        ])],
    );
    assert_eq!(mux.pump().unwrap(), 1);
    assert_eq!(mux.peer_settings().max_frame_size(), 32_768);
    assert_eq!(mux.peer_settings().initial_window_size(), 100_000);
    assert_eq!(mux.send_window().initial(), 100_000);
    let id = mux.open_request(&req("/settings")).unwrap();
    assert_eq!(mux.stream(id).unwrap().send_window().initial(), 100_000);
    let written = drain(&mut server);
    assert!(written
        .windows(9)
        .any(|w| w == super::settings::settings_ack().encode().unwrap().as_slice()));
}

#[test]
fn pump_acknowledges_ping() {
    let (mut mux, mut server) = client_pair();
    let opaque = [1, 2, 3, 4, 5, 6, 7, 8];
    feed(&mut server, &[ping(opaque)]);
    assert_eq!(mux.pump().unwrap(), 1);
    assert_eq!(drain(&mut server), ping_ack(opaque).encode().unwrap());
}

// ---------------------------------------------------------------------------
// H2Multiplexer — requests, responses, interleaving
// ---------------------------------------------------------------------------

#[test]
fn open_request_requires_handshake() {
    let (client, _) = pair();
    let mut mux = H2Multiplexer::new(client);
    assert_eq!(
        mux.open_request(&req("/")).unwrap_err(),
        H2Error::InvalidState("handshake not sent")
    );
}

#[test]
fn open_request_allocates_odd_ids_and_writes_headers() {
    let (mut mux, mut server) = client_pair();
    assert_eq!(mux.open_request(&req("/a")).unwrap(), 1);
    assert_eq!(mux.open_request(&req("/b")).unwrap(), 3);
    assert_eq!(mux.next_stream_id(), 5);
    assert_eq!(mux.stream(1).unwrap().state(), H2StreamState::Idle);
    assert_eq!(mux.stream(3).unwrap().state(), H2StreamState::Idle);

    let written = drain(&mut server);
    let (first, used) = decode_frame(&written, 16_384).unwrap();
    assert_eq!(first.frame_type(), FrameType::Headers.as_u8());
    assert_eq!(first.stream_id(), 1);
    assert_eq!(first.flags(), 0x04); // END_HEADERS, no END_STREAM
    let (second, _) = decode_frame(&written[used..], 16_384).unwrap();
    assert_eq!(second.stream_id(), 3);

    let block = encode_request_headers(&req("/a")).unwrap();
    assert!(match first {
        Frame::Headers { payload, .. } => payload == block,
        _ => false,
    });
}

#[test]
fn two_concurrent_requests_are_open_before_responses() {
    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[])]);
    assert_eq!(mux.pump().unwrap(), 1);
    let a = mux.open_request(&req("/a")).unwrap();
    let b = mux.open_request(&req("/b")).unwrap();
    assert_eq!((a, b), (1, 3));
    assert_eq!(mux.streams().count(), 2);
    assert!(mux.stream(a).unwrap().headers().is_none());
    assert!(mux.stream(b).unwrap().headers().is_none());
}

#[test]
fn pump_dispatches_interleaved_responses_to_correct_streams() {
    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[])]);
    mux.open_request(&req("/a")).unwrap();
    mux.open_request(&req("/b")).unwrap();

    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            headers(3, response_headers(13, &[]), false, true),
            data(3, b"ccc".to_vec(), false),
            data(1, b"aaa".to_vec(), false),
            data(3, b"ddd".to_vec(), true),
            data(1, b"bbb".to_vec(), true),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 7);

    assert_eq!(mux.stream(1).unwrap().state(), H2StreamState::HalfClosed);
    assert_eq!(mux.stream(3).unwrap().state(), H2StreamState::HalfClosed);
    let a = mux.take_response(1).unwrap();
    let b = mux.take_response(3).unwrap();
    assert_eq!(a.stream_id, 1);
    assert_eq!(a.status, 200);
    assert_eq!(a.body, b"aaabbb");
    assert_eq!(b.stream_id, 3);
    assert_eq!(b.status, 404);
    assert_eq!(b.body, b"cccddd");
    assert!(a.trailers.is_empty());
}

#[test]
fn pump_assembles_trailers() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/trailers")).unwrap();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            data(1, b"body".to_vec(), true),
            headers(1, literal("x-status", "done"), true, true),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 3);
    assert_eq!(mux.stream(1).unwrap().state(), H2StreamState::Closed);
    let response = mux.take_response(1).unwrap();
    assert_eq!(response.body, b"body");
    assert_eq!(
        response.trailers,
        vec![("x-status".to_string(), "done".to_string())]
    );
}

#[test]
fn take_response_returns_status_headers_body() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/status")).unwrap();
    feed(
        &mut server,
        &[
            headers(
                1,
                response_headers(8, &[("content-type", "text/plain")]),
                false,
                true,
            ),
            data(1, b"hi".to_vec(), true),
        ],
    );
    mux.pump().unwrap();
    let response = mux.take_response(1).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(
        response.headers,
        decode_headers(&response_headers(8, &[("content-type", "text/plain")])).unwrap()
    );
    assert_eq!(response.body, b"hi");
}

#[test]
fn take_response_twice_fails() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/")).unwrap();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    mux.pump().unwrap();
    assert!(mux.take_response(1).is_ok());
    assert_eq!(
        mux.take_response(1).unwrap_err(),
        H2Error::InvalidState("no such stream")
    );
}

#[test]
fn take_response_on_open_stream_is_incomplete() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/")).unwrap();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), false, true)],
    );
    mux.pump().unwrap();
    assert_eq!(
        mux.take_response(1).unwrap_err(),
        H2Error::IncompleteResponse
    );
}

#[test]
fn pump_handles_partial_frame_across_calls() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/")).unwrap();
    let frame = headers(1, response_headers(8, &[]), true, true)
        .encode()
        .unwrap();
    server.write_all(&frame[..5]).unwrap();
    assert_eq!(mux.pump().unwrap(), 0);
    assert_eq!(mux.buffered_bytes(), 5);
    assert!(mux.stream(1).unwrap().headers().is_none());

    server.write_all(&frame[5..]).unwrap();
    assert_eq!(mux.pump().unwrap(), 1);
    assert_eq!(mux.buffered_bytes(), 0);
    assert_eq!(mux.take_response(1).unwrap().status, 200);
}

#[test]
fn pump_returns_zero_when_no_data() {
    let (mut mux, _) = client_pair();
    mux.open_request(&req("/")).unwrap();
    assert_eq!(mux.pump().unwrap(), 0);
}

// ---------------------------------------------------------------------------
// Flow control
// ---------------------------------------------------------------------------

#[test]
fn flow_control_exhaustion_on_push_data_then_window_update() {
    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[Setting::InitialWindowSize(10)])]);
    mux.pump().unwrap();
    let id = mux.open_request(&req("/body")).unwrap();
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 10);

    assert!(matches!(
        mux.push_data(id, b"12345678901"),
        Err(H2Error::FlowControlViolation { .. })
    ));
    // The rejected write consumed no window capacity.
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 10);
    assert_eq!(mux.send_window().available(), 10);

    feed(
        &mut server,
        &[
            window_update(0, 20).unwrap(),
            window_update(id, 20).unwrap(),
        ],
    );
    mux.pump().unwrap();
    mux.push_data(id, b"12345678901").unwrap();
    mux.end_request(id).unwrap();
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 19);
    assert_eq!(mux.send_window().available(), 19);
}

#[test]
fn connection_window_update_restores_send_capacity() {
    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[Setting::InitialWindowSize(5)])]);
    mux.pump().unwrap();
    let id = mux.open_request(&req("/body")).unwrap();
    // Only the connection window is replenished: the stream window still
    // blocks an oversized write.
    feed(&mut server, &[window_update(0, 100).unwrap()]);
    mux.pump().unwrap();
    assert!(matches!(
        mux.push_data(id, b"123456"),
        Err(H2Error::FlowControlViolation { .. })
    ));
    feed(&mut server, &[window_update(id, 100).unwrap()]);
    mux.pump().unwrap();
    mux.push_data(id, b"123456").unwrap();
    assert_eq!(mux.send_window().available(), 99);
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 99);
}

#[test]
fn pump_applies_initial_window_change_to_existing_streams() {
    let (mut mux, mut server) = client_pair();
    let id = mux.open_request(&req("/")).unwrap();
    assert_eq!(mux.stream(id).unwrap().send_window().initial(), 65_535);
    feed(
        &mut server,
        &[settings(&[Setting::InitialWindowSize(1_000)])],
    );
    mux.pump().unwrap();
    assert_eq!(mux.stream(id).unwrap().send_window().initial(), 1_000);
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 1_000);
    assert_eq!(mux.send_window().initial(), 1_000);
}

#[test]
fn window_update_for_unknown_stream_is_ignored() {
    let (mut mux, mut server) = client_pair();
    let id = mux.open_request(&req("/")).unwrap();
    let before = mux.stream(id).unwrap().send_window().available();
    feed(&mut server, &[window_update(99, 100).unwrap()]);
    assert_eq!(mux.pump().unwrap(), 1);
    assert_eq!(mux.stream(id).unwrap().send_window().available(), before);
}

#[test]
fn max_frame_size_limits_decoding_in_pump() {
    let big = Frame::Unknown {
        frame_type: 0xFA,
        flags: 0,
        stream_id: 0,
        payload: vec![0u8; 20_000],
    };
    let (client, mut server) = pair();
    let mut mux = H2Multiplexer::new(client);
    mux.handshake().unwrap();
    let _ = drain(&mut server);
    server.write_all(&big.encode().unwrap()).unwrap();
    assert!(matches!(
        mux.pump().unwrap_err(),
        H2Error::PayloadTooLarge { .. }
    ));

    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[Setting::MaxFrameSize(32_768)])]);
    server.write_all(&big.encode().unwrap()).unwrap();
    assert_eq!(mux.pump().unwrap(), 2);
    assert_eq!(mux.peer_settings().max_frame_size(), 32_768);
}

// ---------------------------------------------------------------------------
// Per-stream error isolation
// ---------------------------------------------------------------------------

#[test]
fn rst_stream_on_one_stream_while_other_completes() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/reset")).unwrap();
    mux.open_request(&req("/ok")).unwrap();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            headers(3, response_headers(8, &[]), false, true),
            data(1, b"partial".to_vec(), false),
            rst_stream(1, error_code::CANCEL),
            data(3, b"complete".to_vec(), true),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 5);
    assert_eq!(mux.stream(1).unwrap().state(), H2StreamState::Closed);
    assert_eq!(mux.stream(3).unwrap().state(), H2StreamState::HalfClosed);

    assert_eq!(
        mux.take_response(1).unwrap_err(),
        H2Error::StreamReset {
            stream_id: 1,
            error_code: error_code::CANCEL
        }
    );
    let good = mux.take_response(3).unwrap();
    assert_eq!(good.status, 200);
    assert_eq!(good.body, b"complete");
}

#[test]
fn goaway_closes_streams_above_last_id_but_keeps_earlier() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/early")).unwrap();
    mux.open_request(&req("/late")).unwrap();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            data(1, b"done".to_vec(), true),
            headers(3, response_headers(8, &[]), false, true),
            go_away(1, error_code::NO_ERROR, Vec::new()),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 4);
    assert_eq!(
        mux.state(),
        H2MultiplexerState::GoAway {
            last_stream_id: 1,
            error_code: 0
        }
    );
    assert_eq!(mux.goaway(), Some((1, 0)));
    assert!(mux.stream(1).unwrap().error().is_none());
    assert_eq!(
        mux.stream(3).unwrap().error(),
        Some(&H2StreamError::GoAway {
            last_stream_id: 1,
            error_code: 0
        })
    );

    assert_eq!(mux.take_response(1).unwrap().body, b"done");
    assert_eq!(
        mux.take_response(3).unwrap_err(),
        H2Error::GoAway {
            last_stream_id: 1,
            error_code: 0
        }
    );
    assert_eq!(
        mux.open_request(&req("/new")).unwrap_err(),
        H2Error::InvalidState("connection is closing")
    );
}

#[test]
fn malformed_hpack_on_one_stream_does_not_poison_other() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/bad")).unwrap();
    mux.open_request(&req("/good")).unwrap();
    let bad = headers(1, vec![0x00, 0x81, 0x00], false, true)
        .encode()
        .unwrap();
    server.write_all(&bad).unwrap();
    feed(
        &mut server,
        &[
            headers(3, response_headers(8, &[]), false, true),
            data(3, b"healthy".to_vec(), true),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 3);
    assert_eq!(mux.stream(1).unwrap().state(), H2StreamState::Closed);
    assert_eq!(
        mux.take_response(1).unwrap_err(),
        H2Error::HuffmanUnsupported
    );
    let good = mux.take_response(3).unwrap();
    assert_eq!(good.status, 200);
    assert_eq!(good.body, b"healthy");
    // The connection itself is still usable.
    assert_eq!(mux.state(), H2MultiplexerState::Ready);
}

#[test]
fn malformed_framing_on_one_stream_is_skipped_and_other_survives() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/bad")).unwrap();
    mux.open_request(&req("/good")).unwrap();
    // A DATA frame with the unsupported PADDED flag fails frame decoding.
    let mut bad = data(1, b"xx".to_vec(), false).encode().unwrap();
    bad[4] = flags::PADDED;
    server.write_all(&bad).unwrap();
    feed(
        &mut server,
        &[
            headers(3, response_headers(8, &[]), false, true),
            data(3, b"ok".to_vec(), true),
        ],
    );
    assert_eq!(mux.pump().unwrap(), 2);
    assert_eq!(mux.malformed_frames_skipped(), 1);
    assert_eq!(
        mux.stream(1).unwrap().error(),
        Some(&H2StreamError::Protocol("malformed frame"))
    );
    assert!(matches!(
        mux.take_response(1).unwrap_err(),
        H2Error::UnexpectedFrame("malformed frame")
    ));
    assert_eq!(mux.take_response(3).unwrap().body, b"ok");
}

#[test]
fn rst_stream_for_unknown_stream_is_ignored() {
    let (mut mux, mut server) = client_pair();
    mux.open_request(&req("/")).unwrap();
    feed(&mut server, &[rst_stream(99, error_code::CANCEL)]);
    assert_eq!(mux.pump().unwrap(), 1);
    assert!(mux.stream(1).unwrap().error().is_none());
    assert_eq!(mux.state(), H2MultiplexerState::Ready);
}

#[test]
fn write_frame_respects_peer_max_frame_size() {
    let (mut mux, mut server) = client_pair();
    feed(&mut server, &[settings(&[Setting::MaxFrameSize(16_384)])]);
    mux.pump().unwrap();
    let id = mux.open_request(&req("/")).unwrap();
    assert_eq!(
        mux.push_data(id, &vec![0u8; 20_000]).unwrap_err(),
        H2Error::PayloadTooLarge {
            len: 20_000,
            limit: 16_384
        }
    );
    // The refused write left both windows untouched.
    assert_eq!(mux.stream(id).unwrap().send_window().available(), 65_535);
}
