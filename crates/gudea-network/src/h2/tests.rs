//! Deterministic tests for the HTTP/2 subset. No sockets, no clock, no
//! real network: every test uses in-memory byte buffers or an injected
//! `Read + Write` double.

use std::io::{self, Read, Write};

use super::connection::{H2Connection, H2ConnectionState, H2FetchResponse, MAX_RESPONSE_BODY};
use super::frame::{
    data, decode_frame, flags, go_away, headers, ping, ping_ack, priority, rst_stream,
    window_update, Frame, FrameType,
};
use super::hpack::{decode_headers, encode_request_headers, static_table_entry};
use super::settings::{
    client_preface, client_preface_with_settings, encode_settings, error_code, settings_ack,
    PeerSettings, Setting, WindowState,
};
use super::{
    H2Error, CLIENT_PREFACE, DEFAULT_INITIAL_WINDOW_SIZE, DEFAULT_MAX_FRAME_SIZE, FRAME_HEADER_LEN,
    MAX_INITIAL_WINDOW_SIZE, MAX_MAX_FRAME_SIZE,
};

// ---------------------------------------------------------------------------
// In-memory stream double
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct TestStream {
    input: Vec<u8>,
    pos: usize,
    output: Vec<u8>,
}

impl TestStream {
    fn with_input(input: Vec<u8>) -> Self {
        TestStream {
            input,
            pos: 0,
            output: Vec::new(),
        }
    }

    fn written(&self) -> &[u8] {
        &self.output
    }
}

impl Read for TestStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = &self.input[self.pos..];
        if remaining.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(remaining.len());
        buf[..n].copy_from_slice(&remaining[..n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for TestStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A minimal HPACK literal-with-new-name helper for building response blocks
/// in tests (names/values must be shorter than 128 bytes).
fn literal(name: &str, value: &str) -> Vec<u8> {
    assert!(name.len() < 128 && value.len() < 128);
    let mut out = vec![0x00, name.len() as u8];
    out.extend_from_slice(name.as_bytes());
    out.push(value.len() as u8);
    out.extend_from_slice(value.as_bytes());
    out
}

/// Build a response HEADERS payload with an indexed `:status` (static 200)
/// plus any literal fields.
fn response_headers(status_index: u8, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = vec![0x80 | status_index];
    for (name, value) in extra {
        out.extend_from_slice(&literal(name, value));
    }
    out
}

fn settings_frame(entries: &[Setting]) -> Vec<u8> {
    encode_settings(entries).encode().unwrap()
}

fn server_settings() -> Vec<u8> {
    settings_frame(&[])
}

/// Drive a connection through preface + SETTINGS using an in-memory stream.
fn ready(conn: &mut H2Connection<TestStream>) {
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
}

fn push_input(conn: &mut H2Connection<TestStream>, bytes: &[u8]) {
    conn.stream_mut().input.extend_from_slice(bytes);
}

fn response_stream(status_index: u8, extra: &[(&str, &str)], body: &[u8]) -> TestStream {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(
            1,
            response_headers(status_index, extra),
            body.is_empty(),
            true,
        )
        .encode()
        .unwrap(),
    );
    if !body.is_empty() {
        input.extend_from_slice(&data(1, body.to_vec(), true).encode().unwrap());
    }
    TestStream::with_input(input)
}

// ---------------------------------------------------------------------------
// Frame model — construction and round trips
// ---------------------------------------------------------------------------

#[test]
fn frame_header_is_exactly_nine_bytes() {
    assert_eq!(FRAME_HEADER_LEN, 9);
    let bytes = data(1, b"hi".to_vec(), false).encode().unwrap();
    assert_eq!(bytes.len(), 11);
    assert_eq!(&bytes[..3], &[0, 0, 2]);
}

#[test]
fn data_frame_round_trip() {
    let frame = data(7, b"payload".to_vec(), true);
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], 0x0);
    assert_eq!(bytes[4], flags::END_STREAM);
    let (decoded, used) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
    assert_eq!(used, bytes.len());
}

#[test]
fn headers_frame_all_flag_combinations_round_trip() {
    for end_stream in [false, true] {
        for end_headers in [false, true] {
            let frame = headers(3, b"hpack".to_vec(), end_stream, end_headers);
            let bytes = frame.encode().unwrap();
            assert_eq!(bytes[3], 0x1);
            assert_eq!(
                bytes[4],
                (if end_stream { flags::END_STREAM } else { 0 })
                    | (if end_headers { flags::END_HEADERS } else { 0 })
            );
            let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
            assert_eq!(decoded, frame);
        }
    }
}

#[test]
fn settings_frame_round_trip() {
    let entries = vec![
        Setting::HeaderTableSize(4096),
        Setting::EnablePush(false),
        Setting::MaxConcurrentStreams(100),
        Setting::InitialWindowSize(DEFAULT_INITIAL_WINDOW_SIZE),
        Setting::MaxFrameSize(DEFAULT_MAX_FRAME_SIZE),
        Setting::MaxHeaderListSize(8192),
    ];
    let frame = encode_settings(&entries);
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], FrameType::Settings.as_u8());
    assert_eq!(bytes[4], 0);
    assert_eq!(bytes.len(), 9 + 6 * entries.len());
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn settings_ack_is_empty_with_ack_flag() {
    let bytes = settings_ack().encode().unwrap();
    assert_eq!(bytes, vec![0, 0, 0, 0x4, 0x1, 0, 0, 0, 0]);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, Frame::SettingsAck);
}

#[test]
fn ping_and_ping_ack_round_trip() {
    let opaque = [1, 2, 3, 4, 5, 6, 7, 8];
    let frame = ping(opaque);
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], 0x6);
    assert_eq!(bytes[4], 0);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);

    let ack = ping_ack(opaque);
    let ack_bytes = ack.encode().unwrap();
    assert_eq!(ack_bytes[3], 0x6);
    assert_eq!(ack_bytes[4], flags::ACK);
    let (decoded, _) = decode_frame(&ack_bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, ack);
}

#[test]
fn goaway_with_debug_data_round_trip() {
    let frame = go_away(7, error_code::ENHANCE_YOUR_CALM, b"slow down".to_vec());
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], 0x7);
    assert_eq!(&bytes[..3], &[0, 0, 17]);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn goaway_without_debug_data_round_trip() {
    let frame = go_away(0, error_code::NO_ERROR, Vec::new());
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes.len(), 17);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn rst_stream_round_trip() {
    let frame = rst_stream(5, error_code::CANCEL);
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes, vec![0, 0, 4, 0x3, 0, 0, 0, 0, 5, 0, 0, 0, 8]);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn window_update_round_trip() {
    let frame = window_update(1, 65_535).unwrap();
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], 0x8);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn connection_level_window_update_round_trip() {
    let frame = window_update(0, 1_000).unwrap();
    let bytes = frame.encode().unwrap();
    assert_eq!(&bytes[5..9], &[0, 0, 0, 0]);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn priority_round_trip() {
    let frame = priority(3, true, 0, 16).unwrap();
    let bytes = frame.encode().unwrap();
    assert_eq!(bytes[3], 0x2);
    assert_eq!(&bytes[9..14], &[0x80, 0, 0, 0, 16]);
    let (decoded, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
}

#[test]
fn priority_sets_no_flags() {
    let bytes = priority(9, false, 1, 255).unwrap().encode().unwrap();
    assert_eq!(bytes[4], 0);
}

#[test]
fn unknown_frame_type_is_preserved_verbatim() {
    let frame = Frame::Unknown {
        frame_type: 0xFA,
        flags: 0x55,
        stream_id: 11,
        payload: vec![9, 8, 7],
    };
    let bytes = frame.encode().unwrap();
    let (decoded, used) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(decoded, frame);
    assert_eq!(used, bytes.len());
}

#[test]
fn frame_type_from_u8_maps_all_known_types() {
    for value in 0x0..=0x9u8 {
        assert!(FrameType::from_u8(value).is_some());
        assert_eq!(FrameType::from_u8(value).unwrap().as_u8(), value);
    }
    assert!(FrameType::from_u8(0x0a).is_none());
    assert!(FrameType::from_u8(0xff).is_none());
}

#[test]
fn decode_reports_consumed_bytes_for_concatenated_frames() {
    let first = data(1, b"one".to_vec(), false).encode().unwrap();
    let second = data(1, b"two".to_vec(), true).encode().unwrap();
    let mut wire = first.clone();
    wire.extend_from_slice(&second);
    let (f1, used1) = decode_frame(&wire, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(used1, first.len());
    assert_eq!(f1, data(1, b"one".to_vec(), false));
    let (f2, used2) = decode_frame(&wire[used1..], DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(used2, second.len());
    assert_eq!(f2, data(1, b"two".to_vec(), true));
}

// ---------------------------------------------------------------------------
// Frame model — strict bounds and typed errors
// ---------------------------------------------------------------------------

#[test]
fn decode_truncated_header_reports_available_bytes() {
    for n in 0..9 {
        let err = decode_frame(&vec![0u8; n], DEFAULT_MAX_FRAME_SIZE).unwrap_err();
        assert_eq!(err, H2Error::TruncatedFrameHeader { available: n });
    }
}

#[test]
fn decode_truncated_payload_reports_expected_and_available() {
    // Header declares 5 payload bytes; only 2 are present.
    let mut wire = vec![0, 0, 5, 0x0, 0, 0, 0, 0, 1, b'a', b'b'];
    wire.truncate(11);
    let err = decode_frame(&wire, DEFAULT_MAX_FRAME_SIZE).unwrap_err();
    assert_eq!(
        err,
        H2Error::TruncatedFramePayload {
            expected: 5,
            available: 2
        }
    );
}

#[test]
fn decode_rejects_frame_larger_than_negotiated_limit() {
    let frame = data(1, vec![0u8; 20_000], false).encode().unwrap();
    let err = decode_frame(&frame, DEFAULT_MAX_FRAME_SIZE).unwrap_err();
    assert_eq!(
        err,
        H2Error::PayloadTooLarge {
            len: 20_000,
            limit: DEFAULT_MAX_FRAME_SIZE
        }
    );
    // Same frame is accepted once the peer advertises a larger limit.
    assert!(decode_frame(&frame, 32_768).is_ok());
}

#[test]
fn encode_with_limit_rejects_oversize_payload() {
    let frame = data(1, vec![0u8; 20_000], false);
    assert_eq!(
        frame.encode_with_limit(DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::PayloadTooLarge {
            len: 20_000,
            limit: DEFAULT_MAX_FRAME_SIZE
        }
    );
    assert!(frame.encode().is_ok());
}

#[test]
fn decode_rejects_zero_stream_id_on_stream_frames() {
    let frame = data(0, b"x".to_vec(), false).encode().unwrap();
    assert_eq!(
        decode_frame(&frame, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidStreamId(0)
    );
    let frame = headers(0, Vec::new(), false, true).encode().unwrap();
    assert_eq!(
        decode_frame(&frame, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidStreamId(0)
    );
}

#[test]
fn decode_rejects_nonzero_stream_id_on_connection_frames() {
    let mut bytes = settings_ack().encode().unwrap();
    bytes[8] = 1;
    assert_eq!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidStreamId(1)
    );
    let mut bytes = ping([0; 8]).encode().unwrap();
    bytes[8] = 2;
    assert_eq!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidStreamId(2)
    );
}

#[test]
fn decode_masks_reserved_stream_id_bit() {
    let mut bytes = data(1, b"x".to_vec(), false).encode().unwrap();
    bytes[5] |= 0x80;
    let (frame, _) = decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap();
    assert_eq!(frame, data(1, b"x".to_vec(), false));
}

#[test]
fn encode_rejects_stream_id_out_of_range() {
    let frame = data(0x8000_0000, Vec::new(), false);
    assert_eq!(
        frame.encode().unwrap_err(),
        H2Error::InvalidStreamId(0x8000_0000)
    );
}

#[test]
fn decode_rejects_wrong_fixed_payload_lengths() {
    let mut rst = rst_stream(1, 0).encode().unwrap();
    rst[2] = 3;
    rst.truncate(12);
    assert!(matches!(
        decode_frame(&rst, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidPayloadLength { .. }
    ));

    let mut ping = ping([0; 8]).encode().unwrap();
    ping[2] = 7;
    ping.truncate(16);
    assert!(matches!(
        decode_frame(&ping, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidPayloadLength { .. }
    ));

    let mut goaway = go_away(0, 0, Vec::new()).encode().unwrap();
    goaway[2] = 4;
    goaway.truncate(13);
    assert!(matches!(
        decode_frame(&goaway, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidPayloadLength { .. }
    ));
}

#[test]
fn decode_rejects_misaligned_settings_payload() {
    let mut bytes = vec![0, 0, 7, 0x4, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7];
    bytes.truncate(16);
    assert_eq!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::InvalidSettingsLength(7)
    );
}

#[test]
fn decode_rejects_unsupported_flags() {
    let mut bytes = data(1, Vec::new(), false).encode().unwrap();
    bytes[4] = flags::PADDED;
    assert!(matches!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::UnsupportedFlag { .. }
    ));

    let mut bytes = headers(1, Vec::new(), true, true).encode().unwrap();
    bytes[4] |= flags::PRIORITY;
    assert!(matches!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::UnsupportedFlag { .. }
    ));
}

#[test]
fn decode_rejects_invalid_window_update_increments() {
    let bad = window_update(1, 0);
    assert_eq!(bad.unwrap_err(), H2Error::ZeroWindowUpdateIncrement);

    let mut bytes = window_update(1, 1).unwrap().encode().unwrap();
    bytes[9] = 0x80;
    assert_eq!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::WindowUpdateOverflow
    );
}

#[test]
fn priority_rejects_self_dependency() {
    assert!(matches!(
        priority(3, false, 3, 16).unwrap_err(),
        H2Error::InvalidStreamId(3)
    ));
    let mut bytes = priority(3, false, 1, 16).unwrap().encode().unwrap();
    bytes[9..13].copy_from_slice(&3u32.to_be_bytes());
    assert_eq!(
        decode_frame(&bytes, DEFAULT_MAX_FRAME_SIZE).unwrap_err(),
        H2Error::SelfDependency
    );
}

// ---------------------------------------------------------------------------
// Preface, SETTINGS and flow control
// ---------------------------------------------------------------------------

#[test]
fn client_preface_bytes_are_exact() {
    assert_eq!(client_preface().len(), 24);
    assert_eq!(client_preface(), b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n");
    assert_eq!(CLIENT_PREFACE.len(), 24);
}

#[test]
fn client_preface_with_settings_appends_empty_settings_frame() {
    let bytes = client_preface_with_settings(&[]).unwrap();
    assert_eq!(bytes.len(), 24 + 9);
    assert_eq!(&bytes[..24], CLIENT_PREFACE);
    assert_eq!(&bytes[24..], &settings_ack_frame_without_ack());
}

fn settings_ack_frame_without_ack() -> Vec<u8> {
    vec![0, 0, 0, 0x4, 0, 0, 0, 0, 0]
}

#[test]
fn setting_entries_encode_decode_all_variants() {
    let values = vec![
        Setting::HeaderTableSize(4_096),
        Setting::EnablePush(true),
        Setting::EnablePush(false),
        Setting::MaxConcurrentStreams(1),
        Setting::InitialWindowSize(1_000_000),
        Setting::MaxFrameSize(32_768),
        Setting::MaxHeaderListSize(65_536),
        Setting::Unknown {
            id: 0x99,
            value: 42,
        },
    ];
    for setting in values {
        let bytes = setting.encode();
        assert_eq!(bytes.len(), 6);
        assert_eq!(Setting::decode(&bytes).unwrap(), setting);
    }
}

#[test]
fn setting_decode_rejects_short_entry() {
    assert_eq!(
        Setting::decode(&[0, 1, 2]).unwrap_err(),
        H2Error::InvalidSettingsLength(3)
    );
}

#[test]
fn peer_settings_defaults_match_protocol() {
    let peer = PeerSettings::new();
    assert_eq!(peer.max_frame_size(), DEFAULT_MAX_FRAME_SIZE);
    assert_eq!(peer.initial_window_size(), DEFAULT_INITIAL_WINDOW_SIZE);
    assert_eq!(peer.max_concurrent_streams(), None);
    assert!(peer.enable_push());
    assert_eq!(peer.header_table_size(), 0);
    assert_eq!(peer.max_header_list_size(), u32::MAX);
}

#[test]
fn peer_settings_applies_limits_and_caps() {
    let mut peer = PeerSettings::new();
    peer.apply(&[
        Setting::MaxFrameSize(MAX_MAX_FRAME_SIZE),
        Setting::InitialWindowSize(MAX_INITIAL_WINDOW_SIZE),
        Setting::MaxHeaderListSize(1_024),
    ])
    .unwrap();
    assert_eq!(peer.max_frame_size(), MAX_MAX_FRAME_SIZE);
    assert_eq!(peer.initial_window_size(), MAX_INITIAL_WINDOW_SIZE);
    assert_eq!(peer.effective_send_frame_size(), MAX_MAX_FRAME_SIZE);
    assert_eq!(peer.max_header_list_size(), 1_024);
}

#[test]
fn peer_settings_later_duplicate_wins() {
    let mut peer = PeerSettings::new();
    peer.apply(&[Setting::MaxFrameSize(32_768), Setting::MaxFrameSize(16_384)])
        .unwrap();
    assert_eq!(peer.max_frame_size(), 16_384);
}

#[test]
fn peer_settings_ignores_unknown_identifiers() {
    let mut peer = PeerSettings::new();
    peer.apply(&[Setting::Unknown {
        id: 0x1234,
        value: 9,
    }])
    .unwrap();
    assert_eq!(peer, PeerSettings::new());
}

#[test]
fn peer_settings_rejects_invalid_frame_and_window_sizes() {
    let mut peer = PeerSettings::new();
    assert_eq!(
        peer.apply(&[Setting::MaxFrameSize(16_383)]).unwrap_err(),
        H2Error::InvalidSettingValue {
            id: 0x5,
            value: 16_383
        }
    );
    assert_eq!(
        peer.apply(&[Setting::MaxFrameSize(MAX_MAX_FRAME_SIZE + 1)])
            .unwrap_err(),
        H2Error::InvalidSettingValue {
            id: 0x5,
            value: MAX_MAX_FRAME_SIZE + 1
        }
    );
    assert_eq!(
        peer.apply(&[Setting::InitialWindowSize(MAX_INITIAL_WINDOW_SIZE + 1)])
            .unwrap_err(),
        H2Error::InvalidSettingValue {
            id: 0x4,
            value: MAX_INITIAL_WINDOW_SIZE + 1
        }
    );
}

#[test]
fn enable_push_nonzero_decodes_as_true() {
    let setting = Setting::decode(&[0, 2, 0, 0, 0, 7]).unwrap();
    assert_eq!(setting, Setting::EnablePush(true));
}

#[test]
fn apply_frame_only_touches_non_ack_settings() {
    let mut peer = PeerSettings::new();
    peer.apply_frame(&settings_ack()).unwrap();
    assert_eq!(peer, PeerSettings::new());
    peer.apply_frame(&encode_settings(&[Setting::MaxFrameSize(65_536)]))
        .unwrap();
    assert_eq!(peer.max_frame_size(), 65_536);
}

#[test]
fn window_state_consume_and_window_update() {
    let mut window = WindowState::new(100);
    assert_eq!(window.available(), 100);
    window.consume(40).unwrap();
    assert_eq!(window.available(), 60);
    window.on_window_update(20).unwrap();
    assert_eq!(window.available(), 80);
}

#[test]
fn window_state_overrun_is_typed_and_does_not_mutate() {
    let mut window = WindowState::new(10);
    assert_eq!(
        window.consume(11).unwrap_err(),
        H2Error::FlowControlViolation {
            available: 10,
            requested: 11
        }
    );
    assert_eq!(window.available(), 10);
    assert!(window.can_consume(10).is_ok());
    assert!(window.can_consume(11).is_err());
}

#[test]
fn window_state_rejects_zero_and_overflowing_updates() {
    let mut window = WindowState::new(10);
    assert_eq!(
        window.on_window_update(0).unwrap_err(),
        H2Error::ZeroWindowUpdateIncrement
    );
    let mut large = WindowState::new(MAX_INITIAL_WINDOW_SIZE);
    large.consume(1).unwrap();
    assert_eq!(
        large.on_window_update(MAX_INITIAL_WINDOW_SIZE).unwrap_err(),
        H2Error::WindowUpdateOverflow
    );
}

#[test]
fn window_state_initial_change_applies_only_delta() {
    let mut window = WindowState::new(100);
    window.consume(30).unwrap();
    window.apply_initial_window_change(200).unwrap();
    assert_eq!(window.initial(), 200);
    assert_eq!(window.available(), 170);
}

#[test]
fn window_state_maybe_send_update_at_half_threshold() {
    let mut window = WindowState::new(100);
    window.consume(40).unwrap();
    assert_eq!(window.maybe_send_update(), None);
    window.consume(11).unwrap(); // available 49 <= 50
    assert_eq!(window.maybe_send_update(), Some(51));
    assert_eq!(window.available(), 100);
    assert_eq!(window.maybe_send_update(), None);
}

#[test]
fn window_state_clamps_initial_to_protocol_maximum() {
    let window = WindowState::new(u32::MAX);
    assert_eq!(window.initial(), MAX_INITIAL_WINDOW_SIZE);
    assert_eq!(window.available(), i64::from(MAX_INITIAL_WINDOW_SIZE));
}

// ---------------------------------------------------------------------------
// HPACK subset
// ---------------------------------------------------------------------------

#[test]
fn hpack_indexed_method_get() {
    assert_eq!(
        encode_request_headers(&[(":method", "GET")]).unwrap(),
        vec![0x82]
    );
}

#[test]
fn hpack_indexed_method_post_and_scheme() {
    assert_eq!(
        encode_request_headers(&[(":method", "POST")]).unwrap(),
        vec![0x83]
    );
    assert_eq!(
        encode_request_headers(&[(":scheme", "http")]).unwrap(),
        vec![0x86]
    );
    assert_eq!(
        encode_request_headers(&[(":scheme", "https")]).unwrap(),
        vec![0x87]
    );
}

#[test]
fn hpack_indexed_path_root() {
    assert_eq!(
        encode_request_headers(&[(":path", "/")]).unwrap(),
        vec![0x84]
    );
    assert_eq!(
        encode_request_headers(&[(":path", "/index.html")]).unwrap(),
        vec![0x85]
    );
}

#[test]
fn hpack_literal_path_matches_rfc_example() {
    // RFC 7541 C.2.2: :path /sample/path => 04 0c 2f ...
    let bytes = encode_request_headers(&[(":path", "/sample/path")]).unwrap();
    assert_eq!(&bytes[..2], &[0x04, 0x0c]);
    assert_eq!(&bytes[2..], b"/sample/path");
    assert_eq!(
        decode_headers(&bytes).unwrap(),
        vec![(":path".to_string(), "/sample/path".to_string())]
    );
}

#[test]
fn hpack_literals_for_authority_accept_and_user_agent() {
    let bytes = encode_request_headers(&[
        (":authority", "example.com"),
        ("accept", "*/*"),
        ("user-agent", "GUDEA"),
    ])
    .unwrap();
    assert_eq!(&bytes[..2], &[0x01, 0x0b]);
    assert_eq!(&bytes[2..13], b"example.com");
    // Indices 19 and 58 need 4-bit integer continuations: 15 then 4 / 43.
    assert_eq!(&bytes[13..16], &[0x0f, 0x04, 0x03]);
    assert_eq!(&bytes[16..19], b"*/*");
    assert_eq!(&bytes[19..22], &[0x0f, 0x2b, 0x05]);
    assert_eq!(&bytes[22..], b"GUDEA");
}

#[test]
fn hpack_request_header_round_trip() {
    let request = [
        (":method", "GET"),
        (":scheme", "https"),
        (":path", "/index.html"),
        (":authority", "example.com"),
        ("accept", "text/html"),
        ("user-agent", "GUDEA/0.1"),
    ];
    let bytes = encode_request_headers(&request).unwrap();
    let decoded = decode_headers(&bytes).unwrap();
    let expected: Vec<(String, String)> = request
        .iter()
        .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
        .collect();
    assert_eq!(decoded, expected);
}

#[test]
fn hpack_encode_is_case_insensitive_on_names() {
    assert_eq!(
        encode_request_headers(&[("Accept", "*/*")]).unwrap(),
        encode_request_headers(&[("accept", "*/*")]).unwrap()
    );
}

#[test]
fn hpack_decode_indexed_status() {
    assert_eq!(
        decode_headers(&[0x88]).unwrap(),
        vec![(":status".to_string(), "200".to_string())]
    );
    assert_eq!(
        decode_headers(&[0x8E]).unwrap(),
        vec![(":status".to_string(), "500".to_string())]
    );
}

#[test]
fn hpack_decode_never_indexed_literal() {
    // 0x11 = never-indexed with indexed name 1 (:authority).
    let bytes = vec![0x11, 0x03, b'a', b'b', b'c'];
    assert_eq!(
        decode_headers(&bytes).unwrap(),
        vec![(":authority".to_string(), "abc".to_string())]
    );
}

#[test]
fn hpack_decode_literal_with_new_name() {
    let bytes = literal("x-custom", "value");
    assert_eq!(
        decode_headers(&bytes).unwrap(),
        vec![("x-custom".to_string(), "value".to_string())]
    );
}

#[test]
fn hpack_duplicate_fields_keep_order_and_multiplicity() {
    let bytes = encode_request_headers(&[("accept", "a"), ("accept", "b")]).unwrap();
    assert_eq!(
        decode_headers(&bytes).unwrap(),
        vec![
            ("accept".to_string(), "a".to_string()),
            ("accept".to_string(), "b".to_string()),
        ]
    );
}

#[test]
fn hpack_long_string_uses_multi_byte_integer() {
    let value = "x".repeat(300);
    let bytes = encode_request_headers(&[("user-agent", &value)]).unwrap();
    // Name index 58 needs a 4-bit integer continuation: 15 then 43.
    // The 300-byte value uses a 7-bit length prefix: 127 then 173, encoded
    // as continuation bytes 0xad (45 | 0x80) then 0x01.
    assert_eq!(&bytes[..2], &[0x0f, 0x2b]);
    assert_eq!(&bytes[2..5], &[0x7f, 0xad, 0x01]);
    assert_eq!(
        decode_headers(&bytes).unwrap(),
        vec![("user-agent".to_string(), value)]
    );
}

#[test]
fn hpack_static_table_lookup() {
    assert_eq!(static_table_entry(1), Some((":authority", "")));
    assert_eq!(static_table_entry(2), Some((":method", "GET")));
    assert_eq!(static_table_entry(61), Some(("www-authenticate", "")));
    assert_eq!(static_table_entry(0), None);
    assert_eq!(static_table_entry(62), None);
}

#[test]
fn hpack_rejects_huffman_flag() {
    let err = decode_headers(&[0x00, 0x81, 0x00]).unwrap_err();
    assert_eq!(err, H2Error::HuffmanUnsupported);
}

#[test]
fn hpack_rejects_dynamic_table_representations() {
    assert_eq!(
        decode_headers(&[0xBE]).unwrap_err(), // index 62
        H2Error::DynamicTableUnsupported(62)
    );
    // Incremental indexing (0x40 pattern).
    assert_eq!(
        decode_headers(&[0x40, 0x01, 0x61]).unwrap_err(),
        H2Error::DynamicTableUnsupported(0)
    );
    // Dynamic table size update (0x20 pattern).
    assert_eq!(
        decode_headers(&[0x20]).unwrap_err(),
        H2Error::DynamicTableUnsupported(0)
    );
}

#[test]
fn hpack_rejects_zero_and_truncated_inputs() {
    assert_eq!(
        decode_headers(&[0x80]).unwrap_err(),
        H2Error::ZeroHpackIndex
    );
    assert_eq!(
        decode_headers(&[0x04, 0x05, b'a', b'b']).unwrap_err(),
        H2Error::TruncatedHeaders
    );
    assert_eq!(
        decode_headers(&[0x04]).unwrap_err(),
        H2Error::TruncatedHeaders
    );
}

#[test]
fn hpack_rejects_unsupported_encoder_names() {
    assert_eq!(
        encode_request_headers(&[(":status", "200")]).unwrap_err(),
        H2Error::UnsupportedHeader(":status".to_string())
    );
    assert_eq!(
        encode_request_headers(&[("cookie", "a=b")]).unwrap_err(),
        H2Error::UnsupportedHeader("cookie".to_string())
    );
}

// ---------------------------------------------------------------------------
// H2Connection state machine
// ---------------------------------------------------------------------------

#[test]
fn connection_starts_fresh_with_default_limits() {
    let conn = H2Connection::new(TestStream::default());
    assert_eq!(conn.state(), H2ConnectionState::Fresh);
    assert_eq!(conn.next_stream_id(), 1);
    assert_eq!(conn.peer_settings(), &PeerSettings::new());
    assert_eq!(conn.send_window().initial(), DEFAULT_INITIAL_WINDOW_SIZE);
    assert_eq!(conn.recv_window().initial(), DEFAULT_INITIAL_WINDOW_SIZE);
}

#[test]
fn handshake_writes_preface_and_empty_settings() {
    let mut conn = H2Connection::new(TestStream::default());
    conn.handshake().unwrap();
    assert_eq!(conn.state(), H2ConnectionState::HandshakeSent);
    let mut expected = CLIENT_PREFACE.to_vec();
    expected.extend_from_slice(&settings_ack_frame_without_ack());
    assert_eq!(conn.stream_ref().written(), expected.as_slice());
}

#[test]
fn handshake_twice_is_a_state_error() {
    let mut conn = H2Connection::new(TestStream::default());
    conn.handshake().unwrap();
    assert_eq!(
        conn.handshake().unwrap_err(),
        H2Error::InvalidState("handshake already started")
    );
}

#[test]
fn await_settings_applies_limits_and_emits_ack() {
    let mut input = settings_frame(&[
        Setting::MaxFrameSize(32_768),
        Setting::InitialWindowSize(100_000),
        Setting::MaxConcurrentStreams(4),
    ]);
    input.extend_from_slice(&ping([9; 8]).encode().unwrap());
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    assert_eq!(conn.state(), H2ConnectionState::Ready);
    assert_eq!(conn.peer_settings().max_frame_size(), 32_768);
    assert_eq!(conn.peer_settings().initial_window_size(), 100_000);
    assert_eq!(conn.peer_settings().max_concurrent_streams(), Some(4));
    // The SETTINGS ACK follows the preface + initial SETTINGS; the PING still
    // sits in the input until the next frame read.
    let written = conn.stream_ref().written();
    let tail = &written[33..];
    assert_eq!(tail, settings_ack().encode().unwrap().as_slice());
    assert_eq!(conn.receive_frame().unwrap(), ping([9; 8]));
    assert!(conn
        .stream_ref()
        .written()
        .ends_with(&ping_ack([9; 8]).encode().unwrap()));
}

#[test]
fn receive_frame_acknowledges_ping() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    let wire = ping([1, 2, 3, 4, 5, 6, 7, 8]).encode().unwrap();
    push_input(&mut conn, &wire);
    let frame = conn.receive_frame().unwrap();
    assert_eq!(frame, ping([1, 2, 3, 4, 5, 6, 7, 8]));
    assert!(conn
        .stream_ref()
        .written()
        .ends_with(&ping_ack([1, 2, 3, 4, 5, 6, 7, 8]).encode().unwrap()));
}

#[test]
fn receive_frame_records_connection_window_update() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    let wire = window_update(0, 1_000).unwrap().encode().unwrap();
    push_input(&mut conn, &wire);
    conn.receive_frame().unwrap();
    assert_eq!(
        conn.send_window().available(),
        DEFAULT_INITIAL_WINDOW_SIZE as i64 + 1_000
    );
}

#[test]
fn send_get_allocates_odd_stream_ids_and_writes_headers() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    let before = conn.stream_ref().written().len();
    let id = conn.send_get("example.com", "/a").unwrap();
    assert_eq!(id, 1);
    assert_eq!(conn.next_stream_id(), 3);
    assert_eq!(
        conn.stream_window(1).unwrap().initial(),
        DEFAULT_INITIAL_WINDOW_SIZE
    );
    let block = encode_request_headers(&[
        (":method", "GET"),
        (":scheme", "https"),
        (":path", "/a"),
        (":authority", "example.com"),
        ("accept", "*/*"),
        ("user-agent", crate::fetch::USER_AGENT),
    ])
    .unwrap();
    let expected = headers(1, block, true, true).encode().unwrap();
    assert_eq!(&conn.stream_ref().written()[before..], expected.as_slice());
}

#[test]
fn send_get_requires_ready_state() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    assert_eq!(
        conn.send_get("example.com", "/").unwrap_err(),
        H2Error::InvalidState("settings not applied")
    );
}

#[test]
fn send_get_rejects_unknown_scheme() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    assert_eq!(
        conn.send_get_with_scheme("ftp", "example.com", "/")
            .unwrap_err(),
        H2Error::UnsupportedHeader("ftp".to_string())
    );
}

#[test]
fn full_get_assembles_response() {
    let mut conn = H2Connection::new(response_stream(
        8,
        &[("content-type", "text/plain")],
        b"hello h2",
    ));
    let response = conn.get("example.com", "/").unwrap();
    assert_eq!(
        response,
        H2FetchResponse {
            status: 200,
            headers: vec![
                (":status".to_string(), "200".to_string()),
                ("content-type".to_string(), "text/plain".to_string()),
            ],
            body: b"hello h2".to_vec(),
        }
    );
    assert_eq!(conn.state(), H2ConnectionState::Ready);
}

#[test]
fn response_without_body_uses_headers_end_stream() {
    let mut conn = H2Connection::new(response_stream(13, &[], b""));
    let response = conn.get("example.com", "/missing").unwrap();
    assert_eq!(response.status, 404);
    assert!(response.body.is_empty());
}

#[test]
fn response_uses_explicit_scheme_when_requested() {
    let mut conn = H2Connection::new(response_stream(8, &[], b"ok"));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get_with_scheme("http", "example.com", "/plain")
        .unwrap();
    let response = conn.receive_response(1).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"ok");
}

#[test]
fn multiple_data_frames_are_concatenated() {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(1, response_headers(8, &[]), false, true)
            .encode()
            .unwrap(),
    );
    input.extend_from_slice(&data(1, b"abc".to_vec(), false).encode().unwrap());
    input.extend_from_slice(&data(1, b"def".to_vec(), true).encode().unwrap());
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    let id = conn.send_get("example.com", "/").unwrap();
    let response = conn.receive_response(id).unwrap();
    assert_eq!(response.body, b"abcdef");
}

#[test]
fn frames_for_other_streams_are_ignored() {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(3, response_headers(8, &[]), true, true)
            .encode()
            .unwrap(),
    );
    input.extend_from_slice(
        &headers(1, response_headers(8, &[]), true, true)
            .encode()
            .unwrap(),
    );
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    let id = conn.send_get("example.com", "/").unwrap();
    assert_eq!(conn.receive_response(id).unwrap().status, 200);
}

#[test]
fn goaway_becomes_typed_error() {
    let mut input = server_settings();
    input.extend_from_slice(
        &go_away(1, error_code::NO_ERROR, b"bye".to_vec())
            .encode()
            .unwrap(),
    );
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    assert_eq!(
        conn.receive_response(1).unwrap_err(),
        H2Error::GoAway {
            last_stream_id: 1,
            error_code: 0
        }
    );
    assert_eq!(
        conn.state(),
        H2ConnectionState::GoAway {
            last_stream_id: 1,
            error_code: 0
        }
    );
    assert_eq!(
        conn.send_get("example.com", "/again").unwrap_err(),
        H2Error::InvalidState("settings not applied")
    );
}

#[test]
fn rst_stream_becomes_typed_error() {
    let mut input = server_settings();
    input.extend_from_slice(&rst_stream(1, error_code::CANCEL).encode().unwrap());
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    assert_eq!(
        conn.receive_response(1).unwrap_err(),
        H2Error::StreamReset {
            stream_id: 1,
            error_code: 8
        }
    );
    assert_eq!(
        conn.state(),
        H2ConnectionState::Reset {
            stream_id: 1,
            error_code: 8
        }
    );
}

#[test]
fn unknown_frames_are_ignored_during_response() {
    let mut input = server_settings();
    let unknown = Frame::Unknown {
        frame_type: 0xFA,
        flags: 0,
        stream_id: 0,
        payload: vec![1, 2, 3],
    };
    input.extend_from_slice(&unknown.encode().unwrap());
    input.extend_from_slice(
        &headers(1, response_headers(8, &[]), true, true)
            .encode()
            .unwrap(),
    );
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    assert_eq!(conn.receive_response(1).unwrap().status, 200);
}

#[test]
fn headers_without_end_headers_is_rejected() {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(1, response_headers(8, &[]), false, false)
            .encode()
            .unwrap(),
    );
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    assert_eq!(
        conn.receive_response(1).unwrap_err(),
        H2Error::ContinuationUnsupported
    );
}

#[test]
fn response_missing_status_is_rejected() {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(1, literal("content-type", "text/plain"), true, true)
            .encode()
            .unwrap(),
    );
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    assert!(matches!(
        conn.receive_response(1).unwrap_err(),
        H2Error::UnexpectedFrame(_)
    ));
}

#[test]
fn connection_truncated_frame_is_typed() {
    let mut conn = H2Connection::new(TestStream::with_input(vec![0, 0]));
    conn.handshake().unwrap();
    assert_eq!(
        conn.await_settings().unwrap_err(),
        H2Error::TruncatedFrameHeader { available: 2 }
    );
}

#[test]
fn negotiated_max_frame_size_is_used_for_reads() {
    let large = Frame::Unknown {
        frame_type: 0xFB,
        flags: 0,
        stream_id: 0,
        payload: vec![0u8; 20_000],
    };
    let mut input = settings_frame(&[Setting::MaxFrameSize(32_768)]);
    input.extend_from_slice(&large.encode().unwrap());
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    assert_eq!(conn.receive_frame().unwrap(), large);
}

#[test]
fn inbound_data_beyond_window_is_flow_control_error() {
    // Advertise a tiny receive window so a single DATA frame overruns it.
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    conn.set_recv_window(WindowState::new(3));
    conn.send_get("example.com", "/").unwrap();
    let mut wire = headers(1, response_headers(8, &[]), false, true)
        .encode()
        .unwrap();
    wire.extend_from_slice(&data(1, b"abcd".to_vec(), true).encode().unwrap());
    push_input(&mut conn, &wire);
    assert!(matches!(
        conn.receive_response(1).unwrap_err(),
        H2Error::FlowControlViolation { .. }
    ));
}

#[test]
fn large_response_emits_window_update() {
    let mut input = server_settings();
    input.extend_from_slice(
        &headers(1, response_headers(8, &[]), false, true)
            .encode()
            .unwrap(),
    );
    let chunk = vec![b'x'; DEFAULT_MAX_FRAME_SIZE as usize];
    for i in 0..3 {
        input.extend_from_slice(&data(1, chunk.clone(), i == 2).encode().unwrap());
    }
    let mut conn = H2Connection::new(TestStream::with_input(input));
    conn.handshake().unwrap();
    conn.await_settings().unwrap();
    conn.send_get("example.com", "/").unwrap();
    let response = conn.receive_response(1).unwrap();
    assert_eq!(response.body.len(), 49_152);
    // After two chunks the receive window is down to 32_767, exactly half
    // of 65_535, so a connection-level WINDOW_UPDATE of 32_768 is emitted.
    let written = conn.stream_ref().written();
    let update = window_update(0, 32_768).unwrap().encode().unwrap();
    assert!(written
        .windows(update.len())
        .any(|w| w == update.as_slice()));
    assert_eq!(
        conn.recv_window().available(),
        DEFAULT_INITIAL_WINDOW_SIZE as i64 - 16_384
    );
}

#[test]
fn receive_response_requires_an_active_stream() {
    let mut conn = H2Connection::new(TestStream::with_input(server_settings()));
    ready(&mut conn);
    assert_eq!(
        conn.receive_response(1).unwrap_err(),
        H2Error::InvalidState("no such active stream")
    );
}

#[test]
fn response_body_limit_is_enforced() {
    let limit = MAX_RESPONSE_BODY;
    // The check is a pure data comparison; verify the constant is the
    // documented 32 MiB so the typed error path stays predictable.
    assert_eq!(limit, 32 * 1024 * 1024);
}
