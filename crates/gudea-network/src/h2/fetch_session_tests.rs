//! Deterministic tests for the fetch-facing HTTP/2 session. Every test uses
//! in-memory duplex streams: no sockets, no clock, no real network.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;

use crate::http::Method;

use super::frame::{data, decode_frame, go_away, headers, rst_stream, window_update, Frame};
use super::session::{H2FetchError, H2FetchSession, NegotiatedProtocol, ProtocolPreference};
use super::settings::{error_code, Setting};
use super::{decode_headers, H2Error, H2MultiplexerState, CLIENT_PREFACE};

// ---------------------------------------------------------------------------
// In-memory duplex pipe (same pattern as the multiplexer tests)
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

fn frames(bytes: &[u8]) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let (frame, used) = decode_frame(&bytes[pos..], 16_384).unwrap();
        out.push(frame);
        pos += used;
    }
    out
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

fn settings(entries: &[Setting]) -> Frame {
    Frame::Settings {
        entries: entries.to_vec(),
    }
}

/// A session whose preface/SETTINGS bytes have been written and drained, so
/// later assertions see only the frames produced by the operation under test.
fn client() -> (H2FetchSession<Duplex>, Duplex) {
    let (stream, mut server) = pair();
    let mut session =
        H2FetchSession::new(stream, ProtocolPreference::Auto, NegotiatedProtocol::Http2);
    session.handshake().unwrap();
    let _ = drain(&mut server);
    (session, server)
}

fn header_block(frame: &Frame) -> Vec<(String, String)> {
    match frame {
        Frame::Headers { payload, .. } => decode_headers(payload).unwrap(),
        other => panic!("expected HEADERS, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Protocol preference decisions (pure data)
// ---------------------------------------------------------------------------

#[test]
fn preference_auto_allows_negotiated_h2() {
    assert_eq!(
        ProtocolPreference::Auto.use_h2(NegotiatedProtocol::Http2),
        Ok(true)
    );
}

#[test]
fn preference_auto_allows_negotiated_h11() {
    assert_eq!(
        ProtocolPreference::Auto.use_h2(NegotiatedProtocol::Http11),
        Ok(false)
    );
}

#[test]
fn preference_h1_only_allows_h11_and_rejects_h2() {
    assert_eq!(
        ProtocolPreference::H1Only.use_h2(NegotiatedProtocol::Http11),
        Ok(false)
    );
    assert_eq!(
        ProtocolPreference::H1Only.use_h2(NegotiatedProtocol::Http2),
        Err(H2FetchError::PreferenceViolation {
            preference: ProtocolPreference::H1Only,
            negotiated: NegotiatedProtocol::Http2,
        })
    );
}

#[test]
fn preference_h2_only_allows_h2_and_rejects_h11() {
    assert_eq!(
        ProtocolPreference::H2Only.use_h2(NegotiatedProtocol::Http2),
        Ok(true)
    );
    assert_eq!(
        ProtocolPreference::H2Only.use_h2(NegotiatedProtocol::Http11),
        Err(H2FetchError::PreferenceViolation {
            preference: ProtocolPreference::H2Only,
            negotiated: NegotiatedProtocol::Http11,
        })
    );
}

#[test]
fn preference_error_is_data_and_displays_the_conflict() {
    let error = ProtocolPreference::H2Only
        .use_h2(NegotiatedProtocol::Http11)
        .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("H2Only"));
    assert!(text.contains("Http11"));
}

#[test]
fn session_records_preference_and_negotiation() {
    let (stream, _) = pair();
    let session = H2FetchSession::new(
        stream,
        ProtocolPreference::H2Only,
        NegotiatedProtocol::Http2,
    );
    assert_eq!(session.preference(), ProtocolPreference::H2Only);
    assert_eq!(session.negotiated(), NegotiatedProtocol::Http2);
    assert_eq!(session.state(), H2MultiplexerState::Fresh);
    assert_eq!(session.check_preference(), Ok(true));
}

#[test]
fn preference_violation_blocks_request_before_any_write() {
    let (stream, mut server) = pair();
    let mut session = H2FetchSession::new(
        stream,
        ProtocolPreference::H1Only,
        NegotiatedProtocol::Http2,
    );
    let error = session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap_err();
    assert!(matches!(error, H2FetchError::PreferenceViolation { .. }));
    assert!(drain(&mut server).is_empty(), "no bytes may be written");
}

// ---------------------------------------------------------------------------
// Handshake and request encoding
// ---------------------------------------------------------------------------

#[test]
fn handshake_writes_preface_and_settings_once() {
    let (stream, mut server) = pair();
    let mut session =
        H2FetchSession::new(stream, ProtocolPreference::Auto, NegotiatedProtocol::Http2);
    session.handshake().unwrap();
    session.handshake().unwrap();
    let written = drain(&mut server);
    let mut expected = CLIENT_PREFACE.to_vec();
    expected.extend_from_slice(&settings(&[]).encode().unwrap());
    assert_eq!(written, expected);
}

#[test]
fn get_assembles_headers_and_body() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            headers(
                1,
                response_headers(8, &[("content-type", "text/plain")]),
                false,
                true,
            ),
            data(1, b"hello".to_vec(), false),
            data(1, b" world".to_vec(), true),
        ],
    );
    let response = session
        .request(Method::Get, "https://example.test/a", &[], b"")
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello world");
    assert_eq!(
        response.headers[0],
        (":status".to_string(), "200".to_string())
    );
    assert_eq!(
        response.headers[1],
        ("content-type".to_string(), "text/plain".to_string())
    );
}

#[test]
fn get_with_single_end_stream_headers_frame() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(13, &[]), true, true)],
    );
    let response = session
        .request(Method::Get, "https://example.test/not-found", &[], b"")
        .unwrap();
    assert_eq!(response.status, 404);
    assert!(response.body.is_empty());
}

#[test]
fn response_status_outside_static_table_is_decoded() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, literal(":status", "201"), true, true)],
    );
    let response = session
        .request(Method::Get, "https://example.test/created", &[], b"")
        .unwrap();
    assert_eq!(response.status, 201);
}

#[test]
fn pseudo_headers_are_derived_from_method_and_url() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(Method::Get, "https://example.test:8443/a?q=1", &[], b"")
        .unwrap();
    let written = drain(&mut server);
    let written = frames(&written);
    let block = header_block(&written[0]);
    assert!(block.contains(&(":method".to_string(), "GET".to_string())));
    assert!(block.contains(&(":scheme".to_string(), "https".to_string())));
    assert!(block.contains(&(":path".to_string(), "/a?q=1".to_string())));
    assert!(block.contains(&(":authority".to_string(), "example.test:8443".to_string())));
}

#[test]
fn post_sends_body_as_data_and_ends_request() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(Method::Post, "https://example.test/submit", &[], b"abc")
        .unwrap();
    let written = frames(&drain(&mut server));
    assert_eq!(written.len(), 3);
    assert!(matches!(written[0], Frame::Headers { .. }));
    assert_eq!(
        written[1],
        data(1, b"abc".to_vec(), false),
        "body is a DATA frame without END_STREAM"
    );
    assert_eq!(
        written[2],
        data(1, Vec::new(), true),
        "request side ends with an empty DATA frame"
    );
}

#[test]
fn empty_body_get_still_sends_end_stream_data_frame() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap();
    let written = frames(&drain(&mut server));
    assert_eq!(written.len(), 2);
    assert_eq!(written[1], data(1, Vec::new(), true));
}

#[test]
fn post_body_is_chunked_by_max_frame_size() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            settings(&[Setting::MaxFrameSize(16_384)]),
            headers(1, response_headers(8, &[]), true, true),
        ],
    );
    let body = vec![b'x'; 20_000];
    session
        .request(Method::Post, "https://example.test/big", &[], &body)
        .unwrap();
    let written = frames(&drain(&mut server));
    let data_frames: Vec<&Frame> = written
        .iter()
        .filter(|f| matches!(f, Frame::Data { .. }))
        .collect();
    assert_eq!(data_frames.len(), 3); // two body chunks + final empty frame
    let lengths: Vec<usize> = data_frames
        .iter()
        .map(|f| match f {
            Frame::Data { payload, .. } => payload.len(),
            _ => 0,
        })
        .collect();
    assert_eq!(lengths, vec![16_384, 3_616, 0]);
}

#[test]
fn extra_headers_are_sent_as_lowercase_literals() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(
            Method::Get,
            "https://example.test/h",
            &[("Cookie", "sid=abc"), ("If-None-Match", "\"v1\"")],
            b"",
        )
        .unwrap();
    let written = frames(&drain(&mut server));
    let block = header_block(&written[0]);
    assert!(block.contains(&("cookie".to_string(), "sid=abc".to_string())));
    assert!(block.contains(&("if-none-match".to_string(), "\"v1\"".to_string())));
}

#[test]
fn accept_and_user_agent_use_the_strict_encoder() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(
            Method::Get,
            "https://example.test/h",
            &[("accept", "text/html"), ("user-agent", "GUDEA-test")],
            b"",
        )
        .unwrap();
    let written = frames(&drain(&mut server));
    let block = header_block(&written[0]);
    assert!(block.contains(&("accept".to_string(), "text/html".to_string())));
    assert!(block.contains(&("user-agent".to_string(), "GUDEA-test".to_string())));
}

#[test]
fn host_and_hop_by_hop_headers_are_not_sent() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(
            Method::Get,
            "https://example.test/h",
            &[
                ("host", "wrong.test"),
                ("connection", "close"),
                ("keep-alive", "timeout=5"),
                ("x-custom", "kept"),
            ],
            b"",
        )
        .unwrap();
    let written = frames(&drain(&mut server));
    let block = header_block(&written[0]);
    assert!(!block.iter().any(|(name, _)| name == "host"));
    assert!(!block.iter().any(|(name, _)| name == "connection"));
    assert!(!block.iter().any(|(name, _)| name == "keep-alive"));
    assert!(block.contains(&("x-custom".to_string(), "kept".to_string())));
}

#[test]
fn caller_supplied_pseudo_header_is_rejected() {
    let (mut session, _) = client();
    let error = session
        .request(
            Method::Get,
            "https://example.test/",
            &[(":method", "POST")],
            b"",
        )
        .unwrap_err();
    assert_eq!(error, H2FetchError::Header(":method".to_string()));
}

#[test]
fn header_value_with_crlf_is_rejected() {
    let (mut session, _) = client();
    let error = session
        .request(
            Method::Get,
            "https://example.test/",
            &[("x-test", "safe\r\ninjected: yes")],
            b"",
        )
        .unwrap_err();
    assert_eq!(error, H2FetchError::Header("x-test".to_string()));
}

#[test]
fn malformed_url_is_a_typed_error() {
    let (mut session, _) = client();
    let error = session
        .request(Method::Get, "not-a-url", &[], b"")
        .unwrap_err();
    assert!(matches!(error, H2FetchError::Url(_)));
}

#[test]
fn unsupported_url_scheme_is_a_typed_error() {
    let (mut session, _) = client();
    let error = session
        .request(Method::Get, "ftp://example.test/x", &[], b"")
        .unwrap_err();
    assert!(matches!(error, H2FetchError::Url(_)));
}

// ---------------------------------------------------------------------------
// Multiplexing, flow control and terminal conditions
// ---------------------------------------------------------------------------

#[test]
fn begin_request_allocates_odd_stream_ids() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    let a = session
        .begin_request(Method::Get, "https://example.test/a", &[], b"")
        .unwrap();
    let b = session
        .begin_request(Method::Get, "https://example.test/b", &[], b"")
        .unwrap();
    assert_eq!((a, b), (1, 3));
    assert_eq!(session.multiplexer().next_stream_id(), 5);
    let result = session.take_response(a);
    assert!(matches!(result, Err(H2FetchError::Protocol(_))));
}

#[test]
fn concurrent_requests_are_dispatched_to_the_right_streams() {
    let (mut session, mut server) = client();
    let a = session
        .begin_request(Method::Get, "https://example.test/a", &[], b"")
        .unwrap();
    let b = session
        .begin_request(
            Method::Post,
            "https://example.test/b",
            &[("accept", "text/plain")],
            b"x",
        )
        .unwrap();
    feed(
        &mut server,
        &[
            headers(3, response_headers(13, &[]), false, true),
            headers(1, response_headers(8, &[]), false, true),
            data(1, b"one".to_vec(), false),
            data(3, b"three".to_vec(), false),
            data(1, b"-two".to_vec(), true),
            data(3, b"-four".to_vec(), true),
        ],
    );
    let mut handled = 0;
    for _ in 0..8 {
        let n = session.pump().unwrap();
        handled += n;
        if n == 0 {
            break;
        }
    }
    assert_eq!(handled, 6);
    let first = session.take_response(a).unwrap();
    let second = session.take_response(b).unwrap();
    assert_eq!(first.body, b"one-two");
    assert_eq!(first.status, 200);
    assert_eq!(second.body, b"three-four");
    assert_eq!(second.status, 404);
}

#[test]
fn take_response_twice_is_an_error() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap();
    let error = session.take_response(1).unwrap_err();
    assert_eq!(
        error,
        H2FetchError::Protocol(H2Error::InvalidState("no such stream"))
    );
}

#[test]
fn response_without_end_stream_is_incomplete() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            data(1, b"partial".to_vec(), false),
        ],
    );
    let error = session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap_err();
    assert_eq!(error, H2FetchError::Protocol(H2Error::IncompleteResponse));
}

#[test]
fn goaway_is_surfaced_as_a_typed_error() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            go_away(0, error_code::NO_ERROR, Vec::new()),
        ],
    );
    let error = session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap_err();
    assert_eq!(
        error,
        H2FetchError::Protocol(H2Error::GoAway {
            last_stream_id: 0,
            error_code: 0,
        })
    );
}

#[test]
fn rst_stream_is_surfaced_as_a_typed_error() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            headers(1, response_headers(8, &[]), false, true),
            rst_stream(1, error_code::CANCEL),
        ],
    );
    let error = session
        .request(Method::Get, "https://example.test/", &[], b"")
        .unwrap_err();
    assert_eq!(
        error,
        H2FetchError::Protocol(H2Error::StreamReset {
            stream_id: 1,
            error_code: error_code::CANCEL,
        })
    );
}

#[test]
fn trailers_are_not_mixed_into_response_headers() {
    let (mut session, mut server) = client();
    feed(
        &mut server,
        &[
            headers(
                1,
                response_headers(8, &[("content-type", "text/plain")]),
                false,
                true,
            ),
            data(1, b"body".to_vec(), true),
            headers(1, literal("x-checksum", "ok"), true, true),
        ],
    );
    let response = session
        .request(Method::Get, "https://example.test/trailers", &[], b"")
        .unwrap();
    assert_eq!(response.body, b"body");
    assert!(!response
        .headers
        .iter()
        .any(|(name, _)| name == "x-checksum"));
}

#[test]
fn flow_control_window_limits_post_body() {
    let (mut session, mut server) = client();
    feed(&mut server, &[settings(&[Setting::InitialWindowSize(4)])]);
    assert_eq!(session.pump().unwrap(), 1);
    let error = session
        .begin_request(Method::Post, "https://example.test/body", &[], b"abcdef")
        .unwrap_err();
    assert!(matches!(
        error,
        H2FetchError::Protocol(H2Error::FlowControlViolation { .. })
    ));
}

#[test]
fn post_body_within_flow_control_window_succeeds() {
    let (mut session, mut server) = client();
    feed(&mut server, &[settings(&[Setting::InitialWindowSize(8)])]);
    assert_eq!(session.pump().unwrap(), 1);
    feed(
        &mut server,
        &[headers(1, response_headers(8, &[]), true, true)],
    );
    let response = session
        .request(Method::Post, "https://example.test/body", &[], b"abcdefgh")
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(
        session
            .multiplexer()
            .stream(1)
            .map(|s| s.send_window().available()),
        None,
        "the completed stream is taken on success"
    );
}

#[test]
fn server_window_update_grows_connection_send_window() {
    let (mut session, mut server) = client();
    let before = session.multiplexer().send_window().available();
    feed(&mut server, &[window_update(0, 100).unwrap()]);
    assert_eq!(session.pump().unwrap(), 1);
    assert_eq!(
        session.multiplexer().send_window().available(),
        before + 100
    );
}

#[test]
fn server_settings_are_applied_before_requests() {
    let (mut session, mut server) = client();
    feed(&mut server, &[settings(&[Setting::InitialWindowSize(10)])]);
    assert_eq!(session.pump().unwrap(), 1);
    assert_eq!(
        session.multiplexer().peer_settings().initial_window_size(),
        10
    );
    let id = session
        .begin_request(Method::Get, "https://example.test/", &[], b"")
        .unwrap();
    assert_eq!(
        session
            .multiplexer()
            .stream(id)
            .unwrap()
            .send_window()
            .available(),
        10
    );
}

#[test]
fn into_inner_exposes_the_multiplexer() {
    let (stream, _) = pair();
    let session = H2FetchSession::new(stream, ProtocolPreference::Auto, NegotiatedProtocol::Http2);
    let mux = session.into_inner();
    assert_eq!(mux.state(), H2MultiplexerState::Fresh);
    assert_eq!(mux.next_stream_id(), 1);
}
