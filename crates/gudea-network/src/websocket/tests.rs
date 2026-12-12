//! Deterministic RFC 6455 tests: only `Cursor` and in-memory duplex streams,
//! no sockets, no clock and no randomness.

use super::*;
use crate::http;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Cursor, Read, Write};
use std::rc::Rc;

const KEY: [u8; 16] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
];
const KEY_B64: &str = "AAECAwQFBgcICQoLDA0ODw==";

fn accept() -> String {
    websocket_accept_from_key(&KEY)
}

fn response_with(extra: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n{}\r\n",
        accept(),
        extra
    )
    .into_bytes()
}

fn expected_request(extra: &str) -> Vec<u8> {
    format!(
        "GET /chat HTTP/1.1\r\nHost: example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {KEY_B64}\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n"
    )
    .into_bytes()
}

/// Strip the upgrade request that `connect` wrote to the same in-memory
/// stream, leaving only the WebSocket frames produced by a test.
fn sent_frames(output: &[u8]) -> &[u8] {
    let prefix = expected_request("").len();
    assert!(output.len() >= prefix, "handshake request missing");
    &output[prefix..]
}

fn parsed_response(bytes: &[u8]) -> http::Response {
    let end = head_end(bytes).expect("complete head");
    http::parse_response(&bytes[..end]).expect("valid response")
}

fn open_with(input: Vec<u8>) -> WebSocket<Scripted, FixedMask> {
    WebSocket::connect_with_config(
        Scripted::new(input),
        "ws://example.com/chat",
        FixedKey(KEY),
        ClientConfig::default(),
    )
    .expect("connect")
}

fn client_bytes(frame: &Frame, mask: [u8; 4]) -> Vec<u8> {
    encode_client_frame(frame, &mut FixedMask(mask)).expect("encode")
}

/// A `Read + Write` stream backed by a cursor for input and a `Vec` for output.
struct Scripted {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}

impl Scripted {
    fn new(input: Vec<u8>) -> Self {
        Scripted {
            input: Cursor::new(input),
            output: Vec::new(),
        }
    }
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.input.read(buf)
    }
}

impl Write for Scripted {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct Channel(Rc<RefCell<VecDeque<u8>>>);

impl Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut queue = self.0.borrow_mut();
        let n = queue.len().min(buf.len());
        for slot in buf.iter_mut().take(n) {
            *slot = queue.pop_front().expect("checked");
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

/// Two ends of an in-memory byte pipe. Writes on one end are readable on the
/// other; there is no OS socket involved.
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

// ----------------------------------------------------------------- crypto --

#[test]
fn base64_known_vectors() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
    assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
    assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64_encode(&KEY), KEY_B64);
}

#[test]
fn base64_decode_roundtrip_for_all_short_lengths() {
    for len in 0..=40usize {
        let data: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(37)).collect();
        let encoded = base64_encode(&data);
        assert_eq!(base64_decode(&encoded).unwrap(), data, "len {len}");
    }
}

#[test]
fn base64_decode_rejects_malformed_input() {
    assert_eq!(base64_decode("").unwrap(), Vec::<u8>::new());
    assert!(base64_decode("Zg=").is_err());
    assert!(base64_decode("Zg====").is_err());
    assert!(base64_decode("Zg!\r").is_err());
    // Low unused bits must be zero ("Zh==" has a non-zero pad bit).
    assert!(base64_decode("Zh==").is_err());
    assert!(base64_decode("Zm9v=").is_err());
}

#[test]
fn sha1_matches_standard_vectors() {
    fn hex(data: &[u8]) -> String {
        sha1(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .concat()
    }
    assert_eq!(hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
}

#[test]
fn accept_matches_rfc6455_example() {
    assert_eq!(
        websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
    assert_eq!(
        websocket_accept_from_key(b"the sample nonce"),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

// --------------------------------------------------------------- handshake --

#[test]
fn parse_url_accepts_ws_and_wss_with_ports_and_queries() {
    let ws = parse_websocket_url("ws://example.com:8080/chat?x=1").unwrap();
    assert!(!ws.secure);
    assert_eq!(ws.host, "example.com");
    assert_eq!(ws.host_header, "example.com:8080");
    assert_eq!(ws.target, "/chat?x=1");
    let wss = parse_websocket_url("wss://user@example.com/a/b").unwrap();
    assert!(wss.secure);
    assert_eq!(wss.target, "/a/b");
    assert_eq!(wss.host_header, "example.com");
}

#[test]
fn scheme_is_case_insensitive() {
    let ws = parse_websocket_url("WS://EXAMPLE.COM/Path").unwrap();
    assert!(!ws.secure);
    assert_eq!(ws.target, "/Path");
    assert_eq!(ws.host_header, "EXAMPLE.COM");
    let wss = parse_websocket_url("WSS://example.com").unwrap();
    assert!(wss.secure);
    assert_eq!(wss.target, "/");
}

#[test]
fn parse_url_rejects_http_ftp_fragment_and_empty_authority() {
    assert_eq!(
        parse_websocket_url("http://example.com"),
        Err(WebSocketError::UnsupportedScheme("http".into()))
    );
    assert!(parse_websocket_url("ftp://example.com").is_err());
    assert!(parse_websocket_url("ws://example.com/#frag").is_err());
    assert!(parse_websocket_url("ws://").is_err());
    assert!(parse_websocket_url("/relative").is_err());
}

#[test]
fn build_request_has_exact_wire_bytes() {
    let url = parse_websocket_url("ws://example.com/chat").unwrap();
    let request = build_request(&url, &KEY, &HandshakeOptions::default()).unwrap();
    assert_eq!(request, expected_request(""));
    assert!(String::from_utf8(request).unwrap().ends_with("\r\n\r\n"));
}

#[test]
fn build_request_includes_origin_and_subprotocols_in_order() {
    let url = parse_websocket_url("ws://example.com/chat").unwrap();
    let options = HandshakeOptions {
        subprotocols: vec!["chat".into(), "superchat".into()],
        origin: Some("https://example.org".into()),
    };
    let request = String::from_utf8(build_request(&url, &KEY, &options).unwrap()).unwrap();
    assert!(request.contains("Origin: https://example.org\r\n"));
    assert!(request.contains("Sec-WebSocket-Protocol: chat, superchat\r\n"));
    assert!(request.find("Origin:").unwrap() < request.find("Sec-WebSocket-Protocol:").unwrap());
}

#[test]
fn build_request_rejects_header_injection_and_bad_tokens() {
    let url = parse_websocket_url("ws://example.com/chat").unwrap();
    let options = HandshakeOptions {
        subprotocols: Vec::new(),
        origin: Some("http://a\r\nX: y".into()),
    };
    assert_eq!(
        build_request(&url, &KEY, &options),
        Err(WebSocketError::InvalidHeader {
            name: "Origin",
            detail: "http://a\r\nX: y".into(),
        })
    );
    let options = HandshakeOptions {
        subprotocols: vec!["bad token".into()],
        origin: None,
    };
    assert!(matches!(
        build_request(&url, &KEY, &options),
        Err(WebSocketError::InvalidHeader {
            name: "Sec-WebSocket-Protocol",
            ..
        })
    ));
}

#[test]
fn validate_101_accepts_good_response() {
    let response = parsed_response(&response_with(""));
    assert_eq!(
        validate_response(&response, &KEY, &HandshakeOptions::default()),
        Ok(None)
    );
}

#[test]
fn validate_101_rejects_wrong_accept() {
    let bytes = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n"
        .to_string()
        .into_bytes();
    assert!(matches!(
        validate_response(&parsed_response(&bytes), &KEY, &HandshakeOptions::default()),
        Err(WebSocketError::AcceptMismatch { .. })
    ));
}

#[test]
fn validate_101_rejects_non_101_and_http10() {
    let bad = format!(
        "HTTP/1.1 400 Bad Request\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept()
    )
    .into_bytes();
    assert_eq!(
        validate_response(&parsed_response(&bad), &KEY, &HandshakeOptions::default()),
        Err(WebSocketError::HandshakeNot101 { status: 400 })
    );
    let old = format!(
        "HTTP/1.0 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept()
    )
    .into_bytes();
    assert!(matches!(
        validate_response(&parsed_response(&old), &KEY, &HandshakeOptions::default()),
        Err(WebSocketError::InvalidHeader { .. })
    ));
}

#[test]
fn validate_101_requires_upgrade_and_connection_tokens() {
    let no_upgrade = format!(
        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept()
    )
    .into_bytes();
    assert_eq!(
        validate_response(
            &parsed_response(&no_upgrade),
            &KEY,
            &HandshakeOptions::default()
        ),
        Err(WebSocketError::MissingHeader("Upgrade: websocket"))
    );
    let no_connection = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept()
    )
    .into_bytes();
    assert_eq!(
        validate_response(
            &parsed_response(&no_connection),
            &KEY,
            &HandshakeOptions::default()
        ),
        Err(WebSocketError::MissingHeader("Connection: Upgrade"))
    );
}

#[test]
fn validate_101_requires_exactly_one_accept_header() {
    let bytes = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\nsec-websocket-accept: {}\r\n\r\n",
        accept(),
        accept()
    )
    .into_bytes();
    assert_eq!(
        validate_response(&parsed_response(&bytes), &KEY, &HandshakeOptions::default()),
        Err(WebSocketError::MissingHeader("Sec-WebSocket-Accept"))
    );
}

#[test]
fn validate_101_checks_version_subprotocol_and_extensions() {
    let bad_version = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\nSec-WebSocket-Version: 8\r\n\r\n",
        accept()
    )
    .into_bytes();
    assert_eq!(
        validate_response(
            &parsed_response(&bad_version),
            &KEY,
            &HandshakeOptions::default()
        ),
        Err(WebSocketError::UnsupportedVersion("8".into()))
    );

    let with_extension = response_with("Sec-WebSocket-Extensions: permessage-deflate\r\n");
    assert!(matches!(
        validate_response(
            &parsed_response(&with_extension),
            &KEY,
            &HandshakeOptions::default()
        ),
        Err(WebSocketError::UnsupportedExtension(_))
    ));

    let options = HandshakeOptions {
        subprotocols: vec!["chat".into()],
        origin: None,
    };
    let negotiated = response_with("Sec-WebSocket-Protocol: chat\r\n");
    assert_eq!(
        validate_response(&parsed_response(&negotiated), &KEY, &options),
        Ok(Some("chat".into()))
    );
    let unoffered = response_with("Sec-WebSocket-Protocol: other\r\n");
    assert_eq!(
        validate_response(&parsed_response(&unoffered), &KEY, &options),
        Err(WebSocketError::UnexpectedSubprotocol("other".into()))
    );
}

// ------------------------------------------------------------------ frames --

#[test]
fn client_frame_is_masked_with_the_injected_key() {
    let bytes = client_bytes(&Frame::text(b"Hello"), [0x12, 0x34, 0x56, 0x78]);
    assert_eq!(
        bytes,
        vec![0x81, 0x85, 0x12, 0x34, 0x56, 0x78, 0x5a, 0x51, 0x3a, 0x14, 0x7d]
    );
    let (decoded, used) = decode_frame_with_policy(&bytes, 64, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(decoded, Frame::text(b"Hello"));
}

#[test]
fn server_frame_is_unmasked() {
    let bytes = encode_server_frame(&Frame::text(b"Hello")).unwrap();
    assert_eq!(&bytes[..2], &[0x81, 0x05]);
    assert_eq!(bytes[1] & 0x80, 0);
    assert_eq!(&bytes[2..], b"Hello");
    let (decoded, used) = decode_frame(&bytes, 64).unwrap();
    assert_eq!(used, bytes.len());
    assert_eq!(decoded, Frame::text(b"Hello"));
}

#[test]
fn length_forms_use_7_16_and_64_bit_minimally() {
    let len125 = encode_server_frame(&Frame::binary(vec![0u8; 125])).unwrap();
    assert_eq!(&len125[..2], &[0x82, 125]);
    let len126 = encode_server_frame(&Frame::binary(vec![0u8; 126])).unwrap();
    assert_eq!(&len126[..4], &[0x82, 126, 0x00, 0x7e]);
    let len65536 = encode_server_frame(&Frame::binary(vec![0u8; 65_536])).unwrap();
    assert_eq!(&len65536[..10], &[0x82, 127, 0, 0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(len65536.len(), 65_546);
}

#[test]
fn all_known_opcodes_roundtrip() {
    for (opcode, payload) in [
        (OpCode::Text, vec![b'a']),
        (OpCode::Binary, vec![0, 1, 2]),
        (OpCode::Ping, vec![]),
        (OpCode::Pong, vec![9]),
        (OpCode::Close, vec![3, 232]),
        (OpCode::Continuation, vec![7]),
    ] {
        let fin = opcode.is_control();
        let bytes = encode_server_frame(&Frame::new(fin, opcode, payload.clone())).unwrap();
        let (frame, used) = decode_frame(&bytes, 128).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(frame.opcode, opcode);
        assert_eq!(frame.fin, fin);
        assert_eq!(frame.payload, payload);
    }
}

#[test]
fn decode_rejects_mask_bit_for_server_frame() {
    let bytes = client_bytes(&Frame::text(b"x"), [1, 2, 3, 4]);
    assert_eq!(
        decode_frame(&bytes, 64),
        Err(WebSocketError::MaskBitMismatch { expected: false })
    );
}

#[test]
fn decode_rejects_unmasked_client_frame() {
    let bytes = encode_server_frame(&Frame::text(b"x")).unwrap();
    assert_eq!(
        decode_frame_with_policy(&bytes, 64, MaskPolicy::ClientToServer),
        Err(WebSocketError::MaskBitMismatch { expected: true })
    );
}

#[test]
fn decode_rejects_reserved_opcodes_and_rsv_bits() {
    let mut reserved = encode_server_frame(&Frame::text(b"x")).unwrap();
    reserved[0] = 0x83;
    assert_eq!(
        decode_frame(&reserved, 64),
        Err(WebSocketError::ReservedOpcode(3))
    );
    let mut rsv = encode_server_frame(&Frame::text(b"x")).unwrap();
    rsv[0] |= 0x40;
    assert_eq!(
        decode_frame(&rsv, 64),
        Err(WebSocketError::ReservedBitsSet(0x40))
    );
}

#[test]
fn decode_enforces_configurable_frame_cap() {
    let bytes = encode_server_frame(&Frame::text(b"12345")).unwrap();
    assert_eq!(
        decode_frame(&bytes, 4),
        Err(WebSocketError::FrameTooLarge { len: 5, cap: 4 })
    );
    assert_eq!(
        required_frame_bytes(&bytes, 4),
        Err(WebSocketError::FrameTooLarge { len: 5, cap: 4 })
    );
}

#[test]
fn decode_rejects_nonminimal_lengths_and_invalid_high_bit() {
    let nonminimal16 = vec![0x82, 126, 0, 5, b'a', b'b', b'c', b'd', b'e'];
    assert_eq!(
        decode_frame(&nonminimal16, 64),
        Err(WebSocketError::NonMinimalLength)
    );
    let nonminimal64 = [
        0x82, 127, 0, 0, 0, 0, 0, 0, 0, 5, b'a', b'b', b'c', b'd', b'e',
    ];
    assert_eq!(
        decode_frame(&nonminimal64, 64),
        Err(WebSocketError::NonMinimalLength)
    );
    let mut high_bit = vec![0x82, 127];
    high_bit.extend_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(
        decode_frame(&high_bit, u64::MAX),
        Err(WebSocketError::InvalidFrameLength)
    );
}

#[test]
fn decode_rejects_fragmented_and_oversized_control_frames() {
    // Raw bytes are needed here: the encoder refuses to create illegal frames.
    let fragmented = [0x09, 0x01, b'x'];
    assert_eq!(
        decode_frame(&fragmented, 64),
        Err(WebSocketError::FragmentedControl)
    );
    let mut too_big = vec![0x89, 126, 0x00, 0x7e];
    too_big.extend(std::iter::repeat_n(0u8, 126));
    assert_eq!(
        decode_frame(&too_big, 1024),
        Err(WebSocketError::ControlPayloadTooLarge { len: 126 })
    );
}

#[test]
fn decode_rejects_truncated_headers_and_payloads() {
    assert_eq!(
        decode_frame(&[0x81], 64),
        Err(WebSocketError::TruncatedFrameHeader { available: 1 })
    );
    assert_eq!(
        decode_frame(&[0x81, 126, 0], 64),
        Err(WebSocketError::TruncatedFrameHeader { available: 3 })
    );
    assert_eq!(
        decode_frame(&[0x81, 5, b'a'], 64),
        Err(WebSocketError::TruncatedFramePayload {
            expected: 7,
            available: 3
        })
    );
}

#[test]
fn mask_sources_are_deterministic_and_sequenced() {
    let mut fixed = FixedMask([1, 2, 3, 4]);
    assert_eq!(fixed.next_mask(), [1, 2, 3, 4]);
    let mut sequence = SequenceMask::new(vec![[1, 1, 1, 1], [2, 2, 2, 2]]);
    assert_eq!(sequence.next_mask(), [1, 1, 1, 1]);
    assert_eq!(sequence.next_mask(), [2, 2, 2, 2]);
    assert_eq!(sequence.next_mask(), [1, 1, 1, 1]);
    assert_eq!(sequence.emitted(), 3);
    let mut counter = 0u8;
    let mut closure = || {
        counter += 1;
        [counter, 0, 0, 0]
    };
    assert_eq!(closure.next_mask(), [1, 0, 0, 0]);
    assert_eq!(closure.next_mask(), [2, 0, 0, 0]);
}

// -------------------------------------------------------------- connection --

#[test]
fn connect_writes_request_and_validates_response_over_duplex() {
    let (client, mut server) = pair();
    server
        .write_all(&response_with("Sec-WebSocket-Protocol: chat\r\n"))
        .unwrap();
    let config = ClientConfig {
        subprotocols: vec!["chat".into()],
        ..ClientConfig::default()
    };
    let ws = WebSocket::connect_with_config(client, "ws://example.com/chat", FixedKey(KEY), config)
        .unwrap();
    assert_eq!(ws.state(), WebSocketState::Open);
    assert_eq!(ws.selected_subprotocol(), Some("chat"));
    assert_eq!(ws.url().target, "/chat");
    assert_eq!(ws.url().host_header, "example.com");
    let mut request = Vec::new();
    server.read_to_end(&mut request).unwrap();
    assert_eq!(
        request,
        expected_request("Sec-WebSocket-Protocol: chat\r\n")
    );
}

#[test]
fn connect_rejects_bad_accept_over_stream() {
    let bad = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n";
    assert!(matches!(
        WebSocket::connect(
            Scripted::new(bad.to_vec()),
            "ws://example.com/chat",
            FixedKey(KEY)
        ),
        Err(WebSocketError::AcceptMismatch { .. })
    ));
}

#[test]
fn connect_rejects_truncated_handshake() {
    let head = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n";
    assert!(matches!(
        WebSocket::connect(
            Scripted::new(head.to_vec()),
            "ws://example.com",
            FixedKey(KEY)
        ),
        Err(WebSocketError::HandshakeTruncated)
    ));
}

#[test]
fn send_text_writes_a_single_masked_frame() {
    let mut ws = open_with(response_with(""));
    ws.send_text("héllo").unwrap();
    let stream = ws.into_inner();
    let frame = client_bytes(&Frame::text("héllo".as_bytes()), FixedMask::default().0);
    assert_eq!(sent_frames(&stream.output), frame);
    let (decoded, _) = decode_frame_with_policy(
        sent_frames(&stream.output),
        1024,
        MaskPolicy::ClientToServer,
    )
    .unwrap();
    assert_eq!(decoded, Frame::text("héllo".as_bytes()));
}

#[test]
fn send_binary_writes_a_single_masked_frame() {
    let mut ws = open_with(response_with(""));
    ws.send_binary(&[0, 1, 2, 255]).unwrap();
    let stream = ws.into_inner();
    let frames = sent_frames(&stream.output);
    let (decoded, used) =
        decode_frame_with_policy(frames, 1024, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, frames.len());
    assert_eq!(decoded, Frame::binary(vec![0, 1, 2, 255]));
}

#[test]
fn recv_returns_text_and_binary_messages() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::text(b"hello")).unwrap());
    input.extend(encode_server_frame(&Frame::binary(vec![0, 255])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Message(Message::Text("hello".into()))
    );
    assert_eq!(
        ws.recv().unwrap(),
        Event::Message(Message::Binary(vec![0, 255]))
    );
}

#[test]
fn fragmented_text_is_reassembled_and_utf8_validated_as_a_whole() {
    let mut input = response_with("");
    // A multi-byte UTF-8 character split across two fragments is valid.
    let bytes = "é".as_bytes();
    input.extend(encode_server_frame(&Frame::new(false, OpCode::Text, vec![bytes[0]])).unwrap());
    input.extend(
        encode_server_frame(&Frame::new(true, OpCode::Continuation, vec![bytes[1]])).unwrap(),
    );
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Message(Message::Text("é".into()))
    );
}

#[test]
fn fragmented_binary_is_reassembled() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::new(false, OpCode::Binary, vec![1, 2])).unwrap());
    input.extend(encode_server_frame(&Frame::new(false, OpCode::Continuation, vec![3])).unwrap());
    input.extend(encode_server_frame(&Frame::new(true, OpCode::Continuation, vec![4])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Message(Message::Binary(vec![1, 2, 3, 4]))
    );
}

#[test]
fn ping_interleaved_with_fragments_gets_an_automatic_pong() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::new(false, OpCode::Text, vec![b'a'])).unwrap());
    input.extend(encode_server_frame(&Frame::ping(b"probe")).unwrap());
    input.extend(encode_server_frame(&Frame::new(true, OpCode::Continuation, vec![b'b'])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Ping(Ping {
            payload: b"probe".to_vec()
        })
    );
    assert_eq!(
        ws.recv().unwrap(),
        Event::Message(Message::Text("ab".into()))
    );
    let stream = ws.into_inner();
    let frames = sent_frames(&stream.output);
    let (pong, used) = decode_frame_with_policy(frames, 1024, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, frames.len());
    assert_eq!(pong, Frame::pong(b"probe"));
}

#[test]
fn pong_event_is_returned_without_a_reply() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::pong(b"ack")).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Pong(Pong {
            payload: b"ack".to_vec()
        })
    );
    assert_eq!(ws.into_inner().output, expected_request(""));
}

#[test]
fn incoming_close_is_echoed_and_closes_the_connection() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![3, 232])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Close(Close {
            code: Some(1000),
            reason: String::new()
        })
    );
    assert_eq!(ws.state(), WebSocketState::Closed);
    let stream = ws.into_inner();
    let frames = sent_frames(&stream.output);
    let (echo, used) = decode_frame_with_policy(frames, 1024, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, frames.len());
    assert_eq!(echo, Frame::close(vec![3, 232]));
}

#[test]
fn initiated_close_waits_for_the_peer_and_closes() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![3, 233])).unwrap());
    let mut ws = open_with(input);
    ws.send_close(1001, "going away").unwrap();
    assert_eq!(ws.state(), WebSocketState::Closing { code: 1001 });
    assert_eq!(
        ws.recv().unwrap(),
        Event::Close(Close {
            code: Some(1001),
            reason: String::new()
        })
    );
    assert_eq!(ws.state(), WebSocketState::Closed);
    let stream = ws.into_inner();
    let frames = sent_frames(&stream.output);
    let (sent, used) = decode_frame_with_policy(frames, 1024, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, frames.len());
    assert_eq!(
        sent,
        Frame::close(vec![
            3, 233, b'g', b'o', b'i', b'n', b'g', b' ', b'a', b'w', b'a', b'y'
        ])
    );
}

#[test]
fn recv_rejects_invalid_utf8_text() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::text(vec![0xff])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(ws.recv(), Err(WebSocketError::InvalidUtf8));
}

#[test]
fn recv_rejects_stray_continuation_and_data_during_fragmentation() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::new(true, OpCode::Continuation, vec![1])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(ws.recv(), Err(WebSocketError::UnexpectedContinuation));

    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::new(false, OpCode::Text, vec![b'a'])).unwrap());
    input.extend(encode_server_frame(&Frame::text(b"b")).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv(),
        Err(WebSocketError::UnexpectedDataDuringFragmentation)
    );
}

#[test]
fn recv_enforces_message_and_frame_caps() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::text(b"12345")).unwrap());
    let config = ClientConfig {
        max_message_len: 4,
        ..Default::default()
    };
    let mut ws = WebSocket::connect_with_config(
        Scripted::new(input),
        "ws://example.com/chat",
        FixedKey(KEY),
        config,
    )
    .unwrap();
    assert_eq!(
        ws.recv(),
        Err(WebSocketError::MessageTooLarge { len: 5, cap: 4 })
    );

    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::text(b"12345")).unwrap());
    let config = ClientConfig {
        max_frame_len: 4,
        ..Default::default()
    };
    let mut ws = WebSocket::connect_with_config(
        Scripted::new(input),
        "ws://example.com/chat",
        FixedKey(KEY),
        config,
    )
    .unwrap();
    assert_eq!(
        ws.recv(),
        Err(WebSocketError::FrameTooLarge { len: 5, cap: 4 })
    );
}

#[test]
fn send_enforces_message_cap() {
    let config = ClientConfig {
        max_message_len: 3,
        ..Default::default()
    };
    let mut ws = WebSocket::connect_with_config(
        Scripted::new(response_with("")),
        "ws://example.com/chat",
        FixedKey(KEY),
        config,
    )
    .unwrap();
    assert_eq!(
        ws.send_text("abcd"),
        Err(WebSocketError::MessageTooLarge { len: 4, cap: 3 })
    );
}

#[test]
fn operations_after_close_are_rejected() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![3, 232])).unwrap());
    let mut ws = open_with(input);
    ws.recv().unwrap();
    assert_eq!(
        ws.send_text("x"),
        Err(WebSocketError::InvalidState("connection is not open"))
    );
    assert_eq!(
        ws.recv(),
        Err(WebSocketError::InvalidState("connection is closed"))
    );
}

#[test]
fn close_code_validation_is_exact() {
    for code in [1000, 1001, 1002, 1003, 1007, 1014, 3000, 4999] {
        assert!(is_valid_close_code(code), "{code}");
    }
    for code in [0, 999, 1004, 1005, 1006, 1015, 2000, 5000, u16::MAX] {
        assert!(!is_valid_close_code(code), "{code}");
    }
}

#[test]
fn close_payload_variants_are_validated() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![0x03, 0xe9, b'b', b'y'])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(
        ws.recv().unwrap(),
        Event::Close(Close {
            code: Some(1001),
            reason: "by".into()
        })
    );

    // 1005 is reserved and must not appear on the wire.
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![0x03, 0xed])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(ws.recv(), Err(WebSocketError::InvalidCloseCode(1005)));

    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![0x03])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(ws.recv(), Err(WebSocketError::InvalidClosePayload));

    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::close(vec![3, 232, 0xff])).unwrap());
    let mut ws = open_with(input);
    assert_eq!(ws.recv(), Err(WebSocketError::InvalidCloseReason));
}

#[test]
fn connect_uses_injected_key_and_mask_for_the_whole_session() {
    let mut input = response_with("");
    input.extend(encode_server_frame(&Frame::ping(b"p")).unwrap());
    let mut ws = WebSocket::connect_with_mask(
        Scripted::new(input),
        "ws://example.com/chat",
        FixedKey(KEY),
        ClientConfig::default(),
        SequenceMask::new(vec![[9, 9, 9, 9], [8, 8, 8, 8]]),
    )
    .unwrap();
    // First frame uses the first mask, the automatic pong the second.
    ws.send_text("x").unwrap();
    ws.recv().unwrap();
    let stream = ws.into_inner();
    let frames = sent_frames(&stream.output);
    assert_eq!(frames.len(), 14);
    let (text, used) =
        decode_frame_with_policy(&frames[..7], 64, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, 7);
    assert_eq!(text, Frame::text(b"x"));
    let (pong, used) =
        decode_frame_with_policy(&frames[7..], 64, MaskPolicy::ClientToServer).unwrap();
    assert_eq!(used, 7);
    assert_eq!(pong, Frame::pong(b"p"));
}
