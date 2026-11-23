//! Deterministic integration tests for the opt-in HTTP/2 path of
//! [`super::FetchSession`]. Cache, cookie, redirect and Privacy Shield
//! decisions must be identical to the HTTP/1.1 path; only the network hop
//! uses h2 frames. No sockets and no wall clock.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use gudea_privacy::{ResourceType, RuleSet};

use super::*;
use crate::h2::CLIENT_PREFACE;
use crate::h2::{decode_frame, decode_headers, Frame, NegotiatedProtocol, ProtocolPreference};
use crate::https_first::HttpsFirstMode;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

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

#[derive(Clone, Debug)]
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

fn feed(server: &mut Duplex, frames: &[Frame]) {
    for frame in frames {
        server.write_all(&frame.encode().unwrap()).unwrap();
    }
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

fn literal(name: &str, value: &str) -> Vec<u8> {
    assert!(name.len() < 128 && value.len() < 128);
    let mut out = vec![0x00, name.len() as u8];
    out.extend_from_slice(name.as_bytes());
    out.push(value.len() as u8);
    out.extend_from_slice(value.as_bytes());
    out
}

fn indexed_headers(status_index: u8, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = vec![0x80 | status_index];
    for (name, value) in extra {
        out.extend_from_slice(&literal(name, value));
    }
    out
}

fn literal_headers(status: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = literal(":status", status);
    for (name, value) in extra {
        out.extend_from_slice(&literal(name, value));
    }
    out
}

/// One scripted response on stream id 1 (each hop creates a fresh session).
fn response(block: Vec<u8>, body: &[u8]) -> Vec<Frame> {
    if body.is_empty() {
        vec![Frame::Headers {
            stream_id: 1,
            end_stream: true,
            end_headers: true,
            payload: block,
        }]
    } else {
        vec![
            Frame::Headers {
                stream_id: 1,
                end_stream: false,
                end_headers: true,
                payload: block,
            },
            Frame::Data {
                stream_id: 1,
                end_stream: true,
                payload: body.to_vec(),
            },
        ]
    }
}

fn ok(extra: &[(&str, &str)], body: &[u8]) -> Vec<Frame> {
    response(indexed_headers(8, extra), body)
}

fn request_header_blocks(bytes: &[u8]) -> Vec<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        // Each hop opens a fresh h2 session, so a new preface may appear.
        if bytes[pos..].starts_with(CLIENT_PREFACE) {
            pos += CLIENT_PREFACE.len();
            continue;
        }
        let (frame, used) = decode_frame(&bytes[pos..], 16_384).unwrap();
        if let Frame::Headers { payload, .. } = frame {
            out.push(decode_headers(&payload).unwrap());
        }
        pos += used;
    }
    out
}

type Calls = Rc<Cell<usize>>;
type Script = Rc<RefCell<VecDeque<Vec<Frame>>>>;

/// Each factory invocation feeds exactly the next scripted response before
/// handing the client half of the duplex to a fresh h2 session. This avoids
/// frames for hop N+1 being consumed as trailers of hop N.
fn scripted_factory(
    client: Duplex,
    mut server: Duplex,
    script: Script,
    negotiated: NegotiatedProtocol,
    calls: Calls,
) -> impl FnMut(&ParsedUrl) -> Result<H2Transport, FetchError> {
    move |_url| {
        calls.set(calls.get() + 1);
        if let Some(frames) = script.borrow_mut().pop_front() {
            feed(&mut server, &frames);
        }
        Ok(H2Transport {
            negotiated,
            stream: Box::new(client.clone()),
        })
    }
}

fn session(
    client: Duplex,
    server: Duplex,
    script: Script,
    negotiated: NegotiatedProtocol,
    preference: ProtocolPreference,
) -> (FetchSession, Calls) {
    let calls: Calls = Rc::new(Cell::new(0));
    let mut session = FetchSession::with_now(at(1_000)).with_h2_transport(
        scripted_factory(client, server, script, negotiated, Rc::clone(&calls)),
        preference,
    );
    session.set_mode(HttpsFirstMode::Disabled);
    (session, calls)
}

fn script_of(responses: Vec<Vec<Frame>>) -> Script {
    Rc::new(RefCell::new(responses.into_iter().collect()))
}

// ---------------------------------------------------------------------------
// Configuration and opt-in behaviour
// ---------------------------------------------------------------------------

#[test]
fn default_session_is_http11_only() {
    let session = FetchSession::new();
    assert!(!session.has_h2_transport());
    assert_eq!(session.protocol_preference(), ProtocolPreference::Auto);
}

#[test]
fn attaching_and_clearing_the_h2_factory_is_explicit() {
    let (client, _) = pair();
    let calls: Calls = Rc::new(Cell::new(0));
    let mut session = FetchSession::new();
    assert!(!session.has_h2_transport());
    session.set_h2_transport(
        scripted_factory(
            client,
            pair().1,
            script_of(Vec::new()),
            NegotiatedProtocol::Http2,
            Rc::clone(&calls),
        ),
        ProtocolPreference::H2Only,
    );
    assert!(session.has_h2_transport());
    assert_eq!(session.protocol_preference(), ProtocolPreference::H2Only);
    session.set_protocol_preference(ProtocolPreference::Auto);
    assert_eq!(session.protocol_preference(), ProtocolPreference::Auto);
    session.clear_h2_transport();
    assert!(!session.has_h2_transport());
}

#[test]
fn injected_http11_transport_takes_precedence_over_h2() {
    let (client, _) = pair();
    let calls: Calls = Rc::new(Cell::new(0));
    let h1_calls: Calls = Rc::new(Cell::new(0));
    let sink = Rc::clone(&h1_calls);
    let mut session = FetchSession::with_now(at(1_000))
        .with_transport(move |_url, _request| {
            sink.set(sink.get() + 1);
            let mut response = Response::new(200, b"h1".to_vec());
            response.headers.insert("Cache-Control", "no-store");
            Ok(response)
        })
        .with_h2_transport(
            scripted_factory(
                client,
                pair().1,
                script_of(Vec::new()),
                NegotiatedProtocol::Http2,
                Rc::clone(&calls),
            ),
            ProtocolPreference::Auto,
        );
    session.set_mode(HttpsFirstMode::Disabled);
    assert_eq!(session.fetch("https://example.test/").unwrap().body, b"h1");
    assert_eq!(h1_calls.get(), 1);
    assert_eq!(calls.get(), 0);
}

#[test]
fn factory_error_is_propagated_as_fetch_error() {
    let mut session = FetchSession::with_now(at(1_000)).with_h2_transport(
        |_url| Err(FetchError::Tls("alpn rejected".to_string())),
        ProtocolPreference::Auto,
    );
    session.set_mode(HttpsFirstMode::Disabled);
    assert!(matches!(
        session.fetch("https://example.test/"),
        Err(FetchError::Tls(_))
    ));
}

#[test]
fn preference_conflict_is_a_typed_fetch_error() {
    let (client, server) = pair();
    let (mut session, calls) = session(
        client,
        server,
        script_of(Vec::new()),
        NegotiatedProtocol::Http11,
        ProtocolPreference::H2Only,
    );
    assert_eq!(calls.get(), 0);
    let error = session.fetch("https://example.test/").unwrap_err();
    assert!(matches!(error, FetchError::Http(_)));
    assert!(error.to_string().contains("H2Only"));
    assert_eq!(
        calls.get(),
        1,
        "the factory was consulted, but no h2 was used"
    );
}

// ---------------------------------------------------------------------------
// Cache and cookie decisions on h2 responses
// ---------------------------------------------------------------------------

#[test]
fn h2_response_is_cached_and_second_fetch_makes_no_request() {
    let (client, server) = pair();
    let script = script_of(vec![ok(&[("Cache-Control", "max-age=100")], b"from h2")]);
    let (mut session, calls) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session.fetch("https://example.test/cached").unwrap().body,
        b"from h2"
    );
    assert_eq!(
        session.fetch("https://example.test/cached").unwrap().body,
        b"from h2"
    );
    assert_eq!(calls.get(), 1, "the fresh h2 entry must be a cache hit");
    assert_eq!(session.cache().len(), 1);
}

#[test]
fn h2_set_cookie_is_stored_and_attached_to_the_next_request() {
    let (client, mut server) = pair();
    let script = script_of(vec![
        ok(
            &[
                ("Cache-Control", "no-store"),
                ("Set-Cookie", "sid=abc; Path=/"),
            ],
            b"first",
        ),
        ok(&[("Cache-Control", "no-store")], b"second"),
    ]);
    let (mut session, calls) = session(
        client,
        server.clone(),
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session.fetch("https://example.test/c").unwrap().body,
        b"first"
    );
    assert!(session
        .cookie_jar()
        .cookie_header(false, "example.test", "/", at(1_000))
        .unwrap()
        .contains("sid=abc"));

    assert_eq!(
        session.fetch("https://example.test/c").unwrap().body,
        b"second"
    );
    assert_eq!(calls.get(), 2);
    let blocks = request_header_blocks(&drain(&mut server));
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[0].iter().any(|(name, _)| name == "cookie"));
    assert!(blocks[1].contains(&("cookie".to_string(), "sid=abc".to_string())));
}

#[test]
fn h2_conditional_headers_are_sent_on_revalidation() {
    let (client, mut server) = pair();
    let script = script_of(vec![
        ok(
            &[("Cache-Control", "no-cache"), ("ETag", "\"v1\"")],
            b"cached body",
        ),
        response(indexed_headers(11, &[("ETag", "\"v1\"")]), b""),
    ]);
    let (mut session, calls) = session(
        client,
        server.clone(),
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session
            .fetch("https://example.test/revalidate")
            .unwrap()
            .body,
        b"cached body"
    );
    session.set_now(at(2_000));
    assert_eq!(
        session
            .fetch("https://example.test/revalidate")
            .unwrap()
            .body,
        b"cached body"
    );
    assert_eq!(calls.get(), 2);
    let blocks = request_header_blocks(&drain(&mut server));
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[0].iter().any(|(name, _)| name == "if-none-match"));
    assert!(blocks[1].contains(&("if-none-match".to_string(), "\"v1\"".to_string())));
}

#[test]
fn h2_vary_cookie_creates_distinct_variants() {
    let (client, server) = pair();
    let script = script_of(vec![
        ok(
            &[
                ("Cache-Control", "max-age=100"),
                ("Vary", "Cookie"),
                ("Set-Cookie", "sid=abc; Path=/"),
            ],
            b"anonymous",
        ),
        ok(
            &[("Cache-Control", "max-age=100"), ("Vary", "Cookie")],
            b"authenticated",
        ),
    ]);
    let (mut session, calls) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session.fetch("https://example.test/vary").unwrap().body,
        b"anonymous"
    );
    assert_eq!(
        session.fetch("https://example.test/vary").unwrap().body,
        b"authenticated"
    );
    assert_eq!(
        session.fetch("https://example.test/vary").unwrap().body,
        b"authenticated"
    );
    assert_eq!(
        calls.get(),
        2,
        "the third fetch selects the authenticated variant"
    );
}

// ---------------------------------------------------------------------------
// Redirects, privacy and response data
// ---------------------------------------------------------------------------

#[test]
fn h2_redirect_chain_is_followed_over_h2() {
    let (client, server) = pair();
    let script = script_of(vec![
        response(
            literal_headers(
                "302",
                &[("Location", "/final"), ("Cache-Control", "no-store")],
            ),
            b"",
        ),
        ok(&[("Cache-Control", "no-store")], b"final body"),
    ]);
    let (mut session, calls) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    let result = session.fetch("https://example.test/start").unwrap();
    assert_eq!(result.status, 200);
    assert_eq!(result.body, b"final body");
    assert_eq!(result.final_url, "https://example.test/final");
    assert_eq!(calls.get(), 2);
}

#[test]
fn h2_response_status_headers_and_url_reach_fetch_response() {
    let (client, server) = pair();
    let script = script_of(vec![ok(
        &[
            ("Cache-Control", "no-store"),
            ("content-type", "text/plain"),
        ],
        b"payload",
    )]);
    let (mut session, _) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    let result = session.fetch("https://example.test:8443/data?q=1").unwrap();
    assert_eq!(result.status, 200);
    assert_eq!(result.body, b"payload");
    assert_eq!(result.final_url, "https://example.test:8443/data?q=1");
    assert!(result
        .headers
        .iter()
        .any(|(name, value)| name == "content-type" && value == "text/plain"));
    assert!(!result.headers.iter().any(|(name, _)| name.starts_with(':')));
}

#[test]
fn h2_404_status_is_preserved() {
    let (client, server) = pair();
    let script = script_of(vec![response(
        indexed_headers(13, &[("Cache-Control", "no-store")]),
        b"missing",
    )]);
    let (mut session, _) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session
            .fetch("https://example.test/missing")
            .unwrap()
            .status,
        404
    );
}

#[test]
fn privacy_block_prevents_the_h2_factory_call() {
    let (client, _) = pair();
    let calls: Calls = Rc::new(Cell::new(0));
    let sink = Rc::clone(&calls);
    let mut session = FetchSession::with_now(at(1_000))
        .with_h2_transport(
            scripted_factory(
                client,
                pair().1,
                script_of(Vec::new()),
                NegotiatedProtocol::Http2,
                sink,
            ),
            ProtocolPreference::Auto,
        )
        .with_privacy(RuleSet::from_text("||tracker.test^\n").0);
    session.set_mode(HttpsFirstMode::Disabled);
    let error = session
        .fetch_with_type("https://tracker.test/pixel", ResourceType::Image)
        .unwrap_err();
    assert!(matches!(error, FetchError::Blocked { .. }));
    assert_eq!(
        calls.get(),
        0,
        "no transport may be produced for a blocked URL"
    );
    assert_eq!(session.privacy_decisions().len(), 1);
}

#[test]
fn h2_response_body_is_assembled_from_multiple_data_frames() {
    let (client, server) = pair();
    let script = script_of(vec![vec![
        Frame::Headers {
            stream_id: 1,
            end_stream: false,
            end_headers: true,
            payload: indexed_headers(8, &[("Cache-Control", "no-store")]),
        },
        Frame::Data {
            stream_id: 1,
            end_stream: false,
            payload: b"abc".to_vec(),
        },
        Frame::Data {
            stream_id: 1,
            end_stream: false,
            payload: b"def".to_vec(),
        },
        Frame::Data {
            stream_id: 1,
            end_stream: true,
            payload: b"ghi".to_vec(),
        },
    ]]);
    let (mut session, calls) = session(
        client,
        server,
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session.fetch("https://example.test/body").unwrap().body,
        b"abcdefghi"
    );
    assert_eq!(calls.get(), 1);
}

#[test]
fn h2_fetch_issues_get_with_end_stream_data_frame() {
    let (client, mut server) = pair();
    let script = script_of(vec![ok(&[("Cache-Control", "no-store")], b"ok")]);
    let (mut session, _) = session(
        client,
        server.clone(),
        script,
        NegotiatedProtocol::Http2,
        ProtocolPreference::Auto,
    );
    assert_eq!(
        session.fetch("https://example.test/get").unwrap().body,
        b"ok"
    );
    let blocks = request_header_blocks(&drain(&mut server));
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].contains(&(":method".to_string(), "GET".to_string())));
}
