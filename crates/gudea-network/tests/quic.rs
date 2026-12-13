//! Deterministic tests for the `gudea-network` QUIC data layer
//! (`crates/gudea-network/src/quic.rs`) and its minimal HTTP/3 client.
//!
//! Everything here is in-memory and deterministic: no sockets, no clock, no
//! OS randomness. The only "randomness" is a local SplitMix64 PRNG used by the
//! fuzz loop, so every failure is reproducible from its seed and index.
//!
//! The tests cover:
//! * truncated packet number encode/decode for 1..=4 byte lengths, including
//!   wrap-around and length selection;
//! * long/short header round trips, reserved/fixed bit validation, CID length
//!   validation and truncation errors;
//! * every implemented frame's round trip plus malformed-length typed errors;
//! * `StreamAssembler` out-of-order/duplicate/FIN/cap behaviour;
//! * the in-memory loopback transport;
//! * QPACK prefixed integers and the literal-only header block;
//! * a full `Http3Client` request/response exchange over the loopback fake;
//! * a fuzz loop feeding random and truncated bytes to every decoder.

#![forbid(unsafe_code)]

use std::panic::{catch_unwind, AssertUnwindSafe};

use gudea_network::http3::FrameType;
use gudea_network::quic::{
    decode_frame, decode_header_block, decode_http3_frames, decode_long_header,
    decode_packet_number, decode_prefix_integer, decode_settings, decode_short_header,
    encode_frame, encode_header_block, encode_http3_frame, encode_packet_number,
    encode_prefix_integer, encode_settings_frame, encode_truncated_packet_number,
    packet_number_len, parse_response_stream, Frame, Http3Client, LongHeader, LoopbackConnection,
    LoopbackQuic, PacketType, QuicConnection, QuicError, QuicTransport, ShortHeader,
    StreamAssembler, H3_CLIENT_CONTROL_STREAM, H3_SERVER_CONTROL_STREAM, MAX_DATAGRAM_BYTES,
    MAX_LOOPBACK_DATAGRAM, MAX_LOOPBACK_QUEUE, MAX_QPACK_BLOCK_BYTES, MAX_QPACK_FIELDS,
    MAX_REASON_PHRASE_LEN, MAX_STREAM_BUFFER_PER_STREAM, MAX_TRACKED_STREAMS, PSEUDO_CLIENT_CID,
    PSEUDO_SERVER_CID, QUIC_FRAME_DATA_BLOCKED, QUIC_FRAME_MAX_DATA, QUIC_FRAME_MAX_STREAM_DATA,
    QUIC_FRAME_NEW_CONNECTION_ID, QUIC_FRAME_PING, QUIC_FRAME_RETIRE_CONNECTION_ID,
    QUIC_FRAME_STREAM_DATA_BLOCKED, QUIC_VERSION_1, STATELESS_RESET_TOKEN_LEN,
};

// ---------------------------------------------------------------------
// Local deterministic PRNG (SplitMix64), the same shape as gudea-tests.
// ---------------------------------------------------------------------

/// SplitMix64: 64-bit state, deterministic, no unsafe, no dependencies.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() & 0xff) as u8
    }
}

// ---------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------

fn initial_header(packet_number: u64, payload: &[u8]) -> LongHeader {
    LongHeader {
        packet_type: PacketType::Initial,
        version: QUIC_VERSION_1,
        dcid: PSEUDO_SERVER_CID.to_vec(),
        scid: PSEUDO_CLIENT_CID.to_vec(),
        token: Some(Vec::new()),
        packet_number_len: packet_number_len(packet_number, None),
        packet_number,
        payload: payload.to_vec(),
    }
}

fn short_header(packet_number: u64, payload: &[u8]) -> ShortHeader {
    ShortHeader {
        spin: false,
        key_phase: false,
        dcid: PSEUDO_CLIENT_CID.to_vec(),
        packet_number_len: packet_number_len(packet_number, None),
        packet_number,
        payload: payload.to_vec(),
    }
}

fn recv(conn: &mut dyn QuicConnection) -> Vec<u8> {
    let mut buffer = vec![0u8; 65_535];
    let len = conn
        .recv_datagram(&mut buffer)
        .expect("a datagram is queued");
    buffer.truncate(len);
    buffer
}

// ---------------------------------------------------------------------
// Packet numbers (RFC 9000 §17.1 / Appendix A.3)
// ---------------------------------------------------------------------

#[test]
fn truncated_packet_number_round_trips_for_every_length() {
    for len in 1u8..=4 {
        let width = 1u64 << (8 * u32::from(len));
        for pn in [0u64, 1, 7, 63, 127, 128, 255, 256, 65_535, 65_536, 1 << 20] {
            if pn >= width {
                continue; // not representable in this width at all
            }
            let largest_acked = pn.checked_sub(1);
            let encoded = encode_truncated_packet_number(pn, len).expect("encodes");
            assert_eq!(encoded.len(), usize::from(len));
            let truncated = encoded
                .iter()
                .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte));
            assert_eq!(truncated, pn & (width - 1));
            assert_eq!(
                decode_packet_number(truncated, len, largest_acked),
                Ok(pn),
                "len {len} pn {pn}"
            );
        }
    }
}

#[test]
fn packet_number_length_selection_is_minimal_unambiguous() {
    // With no ACK, every packet sent so far is outstanding.
    assert_eq!(packet_number_len(0, None), 1);
    assert_eq!(packet_number_len(1, None), 1);
    assert_eq!(packet_number_len(126, None), 1);
    // pn 127 is the 128th unacked packet: 2 * 128 = 256 no longer fits in one
    // byte, so the encoder must widen.
    assert_eq!(packet_number_len(127, None), 2);
    assert_eq!(packet_number_len(128, None), 2);
    // Acknowledged packets shrink the window back down.
    assert_eq!(packet_number_len(1000, Some(999)), 1);
    assert_eq!(packet_number_len(1000, Some(900)), 1);
    assert_eq!(packet_number_len(1000, Some(800)), 2);
    assert_eq!(packet_number_len(u32::MAX as u64 + 1, None), 4);
    // A huge packet number must not overflow the length selection.
    assert_eq!(packet_number_len(u64::MAX, None), 4);
    assert_eq!(packet_number_len(u64::MAX, Some(u64::MAX - 1)), 1);
    // Round trip through the chosen length always reconstructs the number.
    for pn in [
        0u64,
        1,
        127,
        128,
        255,
        256,
        65_534,
        1 << 17,
        u32::MAX as u64 + 5,
    ] {
        for largest_acked in [None, pn.checked_sub(1), pn.checked_sub(100)] {
            let base = largest_acked.map_or(0, |largest| largest.saturating_add(1));
            if pn.saturating_sub(base) >= (1u64 << 31) {
                // RFC 9000 §17.1: even a four-byte packet number cannot
                // represent more than twice the outstanding range, so a
                // sender with this many packets in flight is out of spec.
                continue;
            }
            let len = packet_number_len(pn, largest_acked);
            let encoded = encode_truncated_packet_number(pn, len).expect("encodes");
            let truncated = encoded
                .iter()
                .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte));
            assert_eq!(
                decode_packet_number(truncated, len, largest_acked),
                Ok(pn),
                "pn {pn} largest {largest_acked:?} len {len}"
            );
        }
    }
}

#[test]
fn packet_number_decode_handles_wrap_around() {
    // One-byte packet numbers: 254, 255, 256, 257 in sequence.
    let mut largest: Option<u64> = None;
    for pn in 254u64..=257 {
        let encoded = encode_truncated_packet_number(pn, 1).expect("encodes");
        let truncated = u64::from(encoded[0]);
        let decoded = decode_packet_number(truncated, 1, largest).expect("decodes");
        assert_eq!(decoded, pn, "wrap-around at {pn}");
        largest = Some(decoded);
    }
    // A large jump backwards (retransmission-style reordering) still lands on
    // the closest candidate within the window.
    assert_eq!(
        decode_packet_number(0xff, 1, Some(255)),
        Ok(255),
        "0xff near 255 stays 255"
    );
    assert_eq!(decode_packet_number(0x00, 1, Some(255)), Ok(256));
    assert_eq!(decode_packet_number(0x01, 1, Some(256)), Ok(257));
    // Two-byte wrap.
    assert_eq!(decode_packet_number(0x0000, 2, Some(65_535)), Ok(65_536));
    assert_eq!(decode_packet_number(0xffff, 2, Some(65_534)), Ok(65_535));
}

#[test]
fn packet_number_decode_rejects_malformed_input() {
    assert_eq!(
        decode_packet_number(0, 0, None),
        Err(QuicError::InvalidPacketNumberLength(0))
    );
    assert_eq!(
        decode_packet_number(0, 5, None),
        Err(QuicError::InvalidPacketNumberLength(5))
    );
    assert_eq!(
        encode_truncated_packet_number(0, 5),
        Err(QuicError::InvalidPacketNumberLength(5))
    );
    // A truncated value must fit in its declared width.
    assert_eq!(
        decode_packet_number(256, 1, None),
        Err(QuicError::PacketNumberOutOfRange { value: 256, len: 1 })
    );
    assert_eq!(
        decode_packet_number(1 << 16, 2, None),
        Err(QuicError::PacketNumberOutOfRange {
            value: 1 << 16,
            len: 2
        })
    );
    // Four-byte values are range checked too (a four-byte PN holds 32 bits).
    assert!(decode_packet_number(u32::MAX as u64, 4, None).is_ok());
    assert_eq!(
        decode_packet_number(1 << 32, 4, None),
        Err(QuicError::PacketNumberOutOfRange {
            value: 1 << 32,
            len: 4
        })
    );
}

#[test]
fn packet_number_encode_truncates_to_low_bytes() {
    assert_eq!(
        encode_truncated_packet_number(0x0102_0304, 2),
        Ok(vec![0x03, 0x04])
    );
    assert_eq!(
        encode_truncated_packet_number(0x0102_0304, 4),
        Ok(vec![0x01, 0x02, 0x03, 0x04])
    );
    assert_eq!(encode_truncated_packet_number(0xff, 1), Ok(vec![0xff]));
    // The send-side convenience widens only as far as the ACK base requires.
    assert_eq!(encode_packet_number(255, Some(254)), Ok((vec![0xff], 1)));
    assert_eq!(encode_packet_number(256, Some(255)), Ok((vec![0x00], 1)));
    assert_eq!(encode_packet_number(300, None), Ok((vec![0x01, 0x2c], 2)));
    let (bytes, len) = encode_packet_number(256, Some(255)).expect("encodes");
    let truncated = bytes
        .iter()
        .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte));
    assert_eq!(decode_packet_number(truncated, len, Some(255)), Ok(256));
}

// ---------------------------------------------------------------------
// Long headers
// ---------------------------------------------------------------------

#[test]
fn long_header_round_trips_for_every_type() {
    for packet_type in [
        PacketType::Initial,
        PacketType::ZeroRtt,
        PacketType::Handshake,
    ] {
        let token = if packet_type == PacketType::Initial {
            Some(b"server-token".to_vec())
        } else {
            None
        };
        let packet_number = 0x0123u64;
        let header = LongHeader {
            packet_type,
            version: QUIC_VERSION_1,
            dcid: vec![0xaa; 8],
            scid: vec![0xbb; 12],
            token,
            packet_number_len: 2,
            packet_number,
            payload: b"payload bytes".to_vec(),
        };
        let bytes = header.encode().expect("encodes");
        let (decoded, consumed) = decode_long_header(&bytes, Some(0x0122)).expect("decodes");
        assert_eq!(consumed, bytes.len());
        assert_eq!(decoded, header);
    }
}

#[test]
fn long_header_uses_the_length_field_and_leaves_trailing_bytes() {
    let header = initial_header(5, &[1, 2, 3]);
    let mut bytes = header.encode().expect("encodes");
    let packet_len = bytes.len();
    bytes.push(0xff); // trailing byte is not part of this packet
    let (decoded, consumed) = decode_long_header(&bytes, Some(4)).expect("decodes");
    assert_eq!(consumed, packet_len);
    assert_eq!(decoded.payload, vec![1, 2, 3]);
    assert_eq!(decoded.packet_number, 5);
}

#[test]
fn long_header_rejects_invalid_connection_id_lengths() {
    let mut header = initial_header(0, &[]);
    header.dcid = Vec::new();
    assert_eq!(
        header.encode(),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 0
        })
    );
    let mut header = initial_header(0, &[]);
    header.scid = vec![0; 21];
    assert_eq!(
        header.encode(),
        Err(QuicError::InvalidCidLength {
            what: "source",
            len: 21
        })
    );

    // Over-long DCID length byte on the wire.
    let mut bytes = initial_header(0, &[]).encode().expect("encodes");
    bytes[5] = 21; // 1 first byte + 4 version bytes, then the DCID length
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 21
        })
    );
    let mut bytes = initial_header(0, &[]).encode().expect("encodes");
    bytes[5] = 0;
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 0
        })
    );
}

#[test]
fn long_header_validates_form_fixed_reserved_bits() {
    // Form bit clear: a short header.
    assert_eq!(
        decode_long_header(&[0x40, 0, 0, 0, 1], None),
        Err(QuicError::NotALongHeader)
    );
    // Fixed bit clear.
    assert_eq!(
        decode_long_header(&[0x80, 0, 0, 0, 1], None),
        Err(QuicError::FixedBitNotSet)
    );
    let mut bytes = initial_header(0, &[]).encode().expect("encodes");
    bytes[0] |= 0x0c; // both reserved bits
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::ReservedBitsSet)
    );
    // Packet type 3 is Retry, which this slice does not implement.
    let mut bytes = initial_header(0, &[]).encode().expect("encodes");
    bytes[0] = (bytes[0] & !0x30) | 0x30;
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::UnsupportedPacketType(3))
    );
}

#[test]
fn long_header_validates_version_token_and_truncation() {
    let mut header = initial_header(0, &[]);
    header.version = 2;
    assert_eq!(header.encode(), Err(QuicError::UnsupportedVersion(2)));
    let mut bytes = initial_header(0, &[]).encode().expect("encodes");
    bytes[1..5].copy_from_slice(&0xff00_0020u32.to_be_bytes());
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::UnsupportedVersion(0xff00_0020))
    );

    let mut handshake = initial_header(0, &[]);
    handshake.packet_type = PacketType::Handshake;
    handshake.token = Some(Vec::new());
    assert_eq!(handshake.encode(), Err(QuicError::UnexpectedToken));
    let mut initial_without_token = initial_header(0, &[]);
    initial_without_token.token = None;
    assert_eq!(initial_without_token.encode(), Err(QuicError::MissingToken));

    assert_eq!(
        decode_long_header(&[], None),
        Err(QuicError::TruncatedPacket {
            needed: 1,
            available: 0
        })
    );
    assert_eq!(
        decode_long_header(&[0xc0, 0, 0], None),
        Err(QuicError::TruncatedPacket {
            needed: 4,
            available: 2
        })
    );
    // Declared packet length larger than the datagram.
    let bytes = initial_header(0, b"payload").encode().expect("encodes");
    let truncated = &bytes[..bytes.len() - 1];
    assert_eq!(
        decode_long_header(truncated, None),
        Err(QuicError::TruncatedPacket {
            needed: bytes.len(),
            available: bytes.len() - 1
        })
    );
}

#[test]
fn long_header_length_field_must_cover_the_packet_number() {
    // Hand-build an Initial with length 0 (smaller than the one-byte PN).
    let mut bytes = vec![
        0xc0, // long, fixed, Initial, reserved 0, PN len 1
        0x00, 0x00, 0x00, 0x01, // version 1
        0x08, // DCID length 8
    ];
    bytes.extend_from_slice(&PSEUDO_SERVER_CID);
    bytes.push(0x08); // SCID length 8
    bytes.extend_from_slice(&PSEUDO_CLIENT_CID);
    bytes.push(0x00); // token length 0
    bytes.push(0x00); // length 0
    assert_eq!(
        decode_long_header(&bytes, None),
        Err(QuicError::InvalidPacketLength {
            length: 0,
            packet_number_len: 1
        })
    );
}

// ---------------------------------------------------------------------
// Short headers
// ---------------------------------------------------------------------

#[test]
fn short_header_round_trips() {
    for (spin, key_phase) in [(false, false), (true, false), (false, true), (true, true)] {
        let header = ShortHeader {
            spin,
            key_phase,
            dcid: vec![0x42; 8],
            packet_number_len: 2,
            packet_number: 300,
            payload: b"short payload".to_vec(),
        };
        let bytes = header.encode().expect("encodes");
        let (decoded, consumed) = decode_short_header(&bytes, 8, Some(299)).expect("decodes");
        assert_eq!(consumed, bytes.len());
        assert_eq!(decoded, header);
    }
}

#[test]
fn short_header_validates_bits_and_connection_id_length() {
    assert_eq!(
        decode_short_header(&[0x80], 8, None),
        Err(QuicError::NotAShortHeader)
    );
    assert_eq!(
        decode_short_header(&[0x00], 8, None),
        Err(QuicError::FixedBitNotSet)
    );
    let mut bytes = short_header(0, b"x").encode().expect("encodes");
    bytes[0] |= 0x18;
    assert_eq!(
        decode_short_header(&bytes, 8, None),
        Err(QuicError::ReservedBitsSet)
    );
    assert_eq!(
        decode_short_header(&[0x40, 0, 0], 0, None),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 0
        })
    );
    assert_eq!(
        decode_short_header(&[0x40, 0, 0], 21, None),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 21
        })
    );
    let mut header = short_header(0, b"");
    header.dcid = Vec::new();
    assert_eq!(
        header.encode(),
        Err(QuicError::InvalidCidLength {
            what: "destination",
            len: 0
        })
    );
}

#[test]
fn short_header_truncation_is_typed() {
    assert_eq!(
        decode_short_header(&[], 8, None),
        Err(QuicError::TruncatedPacket {
            needed: 1,
            available: 0
        })
    );
    // Two CID bytes available where eight are expected.
    assert_eq!(
        decode_short_header(&[0x40, 0xaa, 0xbb], 8, None),
        Err(QuicError::TruncatedPacket {
            needed: 8,
            available: 2
        })
    );
}

// ---------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------

fn all_frames() -> Vec<Frame> {
    vec![
        Frame::Padding { len: 3 },
        Frame::Ping,
        Frame::Stream {
            stream_id: 0,
            offset: 0,
            fin: false,
            data: b"hello".to_vec(),
        },
        Frame::Stream {
            stream_id: 4,
            offset: 7,
            fin: true,
            data: Vec::new(),
        },
        Frame::Stream {
            stream_id: 1 << 40,
            offset: 1_000_000,
            fin: true,
            data: vec![0xab; 32],
        },
        Frame::MaxData { maximum: 1 << 32 },
        Frame::MaxStreamData {
            stream_id: 8,
            maximum: 4096,
        },
        Frame::DataBlocked { limit: 1024 },
        Frame::StreamDataBlocked {
            stream_id: 12,
            limit: 2048,
        },
        Frame::ConnectionClose {
            application: false,
            error_code: 0x0a,
            frame_type: Some(QUIC_FRAME_MAX_DATA),
            reason: b"transport failure".to_vec(),
        },
        Frame::ConnectionClose {
            application: true,
            error_code: 0x100,
            frame_type: None,
            reason: Vec::new(),
        },
        Frame::NewConnectionId {
            sequence: 3,
            retire_prior_to: 1,
            connection_id: vec![0xcd; 20],
            stateless_reset_token: [0x5a; STATELESS_RESET_TOKEN_LEN],
        },
        Frame::RetireConnectionId { sequence: 2 },
    ]
}

#[test]
fn every_frame_round_trips() {
    for frame in all_frames() {
        let bytes = encode_frame(&frame).expect("encodes");
        let (decoded, consumed) = decode_frame(&bytes).expect("decodes");
        assert_eq!(consumed, bytes.len(), "frame {frame:?}");
        assert_eq!(decoded, frame);
        assert_eq!(decoded.type_code(), frame.type_code());
        assert_eq!(decoded.name(), frame.name());
    }
}

#[test]
fn frame_type_codes_and_names() {
    assert_eq!(QUIC_FRAME_PING, 0x01);
    assert_eq!(QUIC_FRAME_MAX_DATA, 0x10);
    assert_eq!(QUIC_FRAME_MAX_STREAM_DATA, 0x11);
    assert_eq!(QUIC_FRAME_DATA_BLOCKED, 0x14);
    assert_eq!(QUIC_FRAME_STREAM_DATA_BLOCKED, 0x15);
    assert_eq!(QUIC_FRAME_NEW_CONNECTION_ID, 0x18);
    assert_eq!(QUIC_FRAME_RETIRE_CONNECTION_ID, 0x19);
    assert_eq!(Frame::Ping.type_code(), QUIC_FRAME_PING);
    assert_eq!(Frame::Ping.name(), "PING");
    let stream = Frame::Stream {
        stream_id: 0,
        offset: 4,
        fin: true,
        data: Vec::new(),
    };
    assert_eq!(stream.type_code(), 0x0f);
    assert_eq!(stream.name(), "STREAM");
}

#[test]
fn stream_frame_decodes_every_flag_combination() {
    // SID 3, offset 5, payload "ab".
    let cases: [(u64, Vec<u8>, Frame); 4] = [
        // Type 0x08: no OFF, no LEN, no FIN. Data runs to the end.
        (
            0x08,
            vec![0x03, b'a', b'b'],
            Frame::Stream {
                stream_id: 3,
                offset: 0,
                fin: false,
                data: b"ab".to_vec(),
            },
        ),
        // Type 0x0a: LEN, no OFF.
        (
            0x0a,
            vec![0x03, 0x02, b'a', b'b'],
            Frame::Stream {
                stream_id: 3,
                offset: 0,
                fin: false,
                data: b"ab".to_vec(),
            },
        ),
        // Type 0x0c: OFF, no LEN. Data runs to the end.
        (
            0x0c,
            vec![0x03, 0x05, b'a', b'b'],
            Frame::Stream {
                stream_id: 3,
                offset: 5,
                fin: false,
                data: b"ab".to_vec(),
            },
        ),
        // Type 0x0f: OFF, LEN, FIN.
        (
            0x0f,
            vec![0x03, 0x05, 0x02, b'a', b'b'],
            Frame::Stream {
                stream_id: 3,
                offset: 5,
                fin: true,
                data: b"ab".to_vec(),
            },
        ),
    ];
    for (ty, body, expected) in cases {
        let mut bytes = vec![ty as u8];
        bytes.extend_from_slice(&body);
        let (frame, consumed) = decode_frame(&bytes).expect("decodes");
        assert_eq!(consumed, bytes.len(), "type {ty:#x}");
        assert_eq!(frame, expected, "type {ty:#x}");
    }
    // The canonical encoder only sets OFF when the offset is non-zero and
    // always sets LEN, so these decodings re-encode to the type 0x0a/0x0f
    // forms.
    assert_eq!(
        encode_frame(&Frame::Stream {
            stream_id: 3,
            offset: 0,
            fin: false,
            data: b"ab".to_vec()
        })
        .expect("encodes"),
        vec![0x0a, 0x03, 0x02, b'a', b'b']
    );
}

#[test]
fn frame_lengths_are_validated_strictly() {
    // STREAM with LEN 5 but only 2 payload bytes.
    assert_eq!(
        decode_frame(&[0x0a, 0x00, 0x05, b'a', b'b']),
        Err(QuicError::TruncatedFrame {
            frame: "STREAM",
            needed: 5,
            available: 2
        })
    );
    // STREAM with no stream id byte.
    assert_eq!(
        decode_frame(&[0x0a]),
        Err(QuicError::TruncatedFrame {
            frame: "STREAM",
            needed: 1,
            available: 0
        })
    );
    // MAX_DATA missing its value.
    assert_eq!(
        decode_frame(&[0x10]),
        Err(QuicError::TruncatedFrame {
            frame: "MAX_DATA",
            needed: 1,
            available: 0
        })
    );
    // MAX_STREAM_DATA missing its second field.
    assert_eq!(
        decode_frame(&[0x11, 0x00]),
        Err(QuicError::TruncatedFrame {
            frame: "MAX_STREAM_DATA",
            needed: 1,
            available: 0
        })
    );
    // CONNECTION_CLOSE truncated reason.
    assert_eq!(
        decode_frame(&[0x1d, 0x00, 0x05, b'a']),
        Err(QuicError::TruncatedFrame {
            frame: "CONNECTION_CLOSE",
            needed: 5,
            available: 1
        })
    );
    // NEW_CONNECTION_ID truncated stateless reset token.
    let frame = Frame::NewConnectionId {
        sequence: 0,
        retire_prior_to: 0,
        connection_id: vec![0; 8],
        stateless_reset_token: [0; STATELESS_RESET_TOKEN_LEN],
    };
    let mut bytes = encode_frame(&frame).expect("encodes");
    bytes.truncate(bytes.len() - 1);
    assert_eq!(
        decode_frame(&bytes),
        Err(QuicError::TruncatedFrame {
            frame: "NEW_CONNECTION_ID",
            needed: STATELESS_RESET_TOKEN_LEN,
            available: STATELESS_RESET_TOKEN_LEN - 1
        })
    );
}

#[test]
fn frame_encode_rejects_inconsistent_values() {
    assert_eq!(
        encode_frame(&Frame::Padding { len: 0 }),
        Err(QuicError::InvalidFrameField {
            frame: "PADDING",
            field: "len"
        })
    );
    assert_eq!(
        encode_frame(&Frame::Padding {
            len: MAX_DATAGRAM_BYTES + 1
        }),
        Err(QuicError::InvalidFrameField {
            frame: "PADDING",
            field: "len"
        })
    );
    assert_eq!(
        encode_frame(&Frame::ConnectionClose {
            application: false,
            error_code: 0,
            frame_type: None,
            reason: Vec::new()
        }),
        Err(QuicError::InvalidFrameField {
            frame: "CONNECTION_CLOSE",
            field: "frame_type"
        })
    );
    assert_eq!(
        encode_frame(&Frame::ConnectionClose {
            application: true,
            error_code: 0,
            frame_type: Some(0x01),
            reason: Vec::new()
        }),
        Err(QuicError::InvalidFrameField {
            frame: "CONNECTION_CLOSE",
            field: "frame_type"
        })
    );
    assert_eq!(
        encode_frame(&Frame::ConnectionClose {
            application: true,
            error_code: 0,
            frame_type: None,
            reason: vec![b'x'; MAX_REASON_PHRASE_LEN + 1]
        }),
        Err(QuicError::ReasonTooLong {
            len: MAX_REASON_PHRASE_LEN + 1,
            limit: MAX_REASON_PHRASE_LEN
        })
    );
    assert_eq!(
        encode_frame(&Frame::NewConnectionId {
            sequence: 4,
            retire_prior_to: 5,
            connection_id: vec![0; 8],
            stateless_reset_token: [0; STATELESS_RESET_TOKEN_LEN]
        }),
        Err(QuicError::RetirePriorToExceedsSequence {
            sequence: 4,
            retire_prior_to: 5
        })
    );
    assert_eq!(
        encode_frame(&Frame::NewConnectionId {
            sequence: 0,
            retire_prior_to: 0,
            connection_id: Vec::new(),
            stateless_reset_token: [0; STATELESS_RESET_TOKEN_LEN]
        }),
        Err(QuicError::InvalidCidLength {
            what: "NEW_CONNECTION_ID",
            len: 0
        })
    );
}

#[test]
fn frame_decode_rejects_invalid_values() {
    // Unknown frame type: ACK is 0x02, which this slice does not implement.
    assert_eq!(
        decode_frame(&[0x02]),
        Err(QuicError::UnknownFrameType(0x02))
    );
    // Over-long declared reason phrase is rejected before allocating it.
    let mut close = vec![0x1d, 0x00];
    close.extend_from_slice(
        &gudea_network::encode_varint(MAX_REASON_PHRASE_LEN as u64 + 1).expect("encodes"),
    );
    assert_eq!(
        decode_frame(&close),
        Err(QuicError::ReasonTooLong {
            len: MAX_REASON_PHRASE_LEN + 1,
            limit: MAX_REASON_PHRASE_LEN
        })
    );
    // NEW_CONNECTION_ID with retire_prior_to > sequence.
    let bytes = vec![
        0x18, 0x01, 0x02, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(
        decode_frame(&bytes),
        Err(QuicError::RetirePriorToExceedsSequence {
            sequence: 1,
            retire_prior_to: 2
        })
    );
    // NEW_CONNECTION_ID with a zero-length connection ID.
    let bytes = vec![0x18, 0x00, 0x00, 0x00];
    assert_eq!(
        decode_frame(&bytes),
        Err(QuicError::InvalidCidLength {
            what: "NEW_CONNECTION_ID",
            len: 0
        })
    );
}

#[test]
fn frames_decode_sequentially_from_one_payload() {
    let mut payload = encode_frame(&Frame::Ping).expect("encodes");
    payload.extend_from_slice(&encode_frame(&Frame::MaxData { maximum: 9 }).expect("encodes"));
    payload.extend_from_slice(
        &encode_frame(&Frame::Stream {
            stream_id: 4,
            offset: 0,
            fin: true,
            data: b"x".to_vec(),
        })
        .expect("encodes"),
    );
    let (first, consumed) = decode_frame(&payload).expect("decodes");
    assert_eq!(first, Frame::Ping);
    let (second, more) = decode_frame(&payload[consumed..]).expect("decodes");
    assert_eq!(second, Frame::MaxData { maximum: 9 });
    let (third, _) = decode_frame(&payload[consumed + more..]).expect("decodes");
    assert!(matches!(third, Frame::Stream { fin: true, .. }));
}

#[test]
fn padding_is_position_independent_and_round_trips() {
    let bytes = [0x00, 0x00, 0x00, 0x01];
    let (frame, consumed) = decode_frame(&bytes).expect("decodes");
    assert_eq!(frame, Frame::Padding { len: 3 });
    assert_eq!(consumed, 3);
    // The PING after the padding is the next frame.
    let (next, _) = decode_frame(&bytes[consumed..]).expect("decodes");
    assert_eq!(next, Frame::Ping);
    // A non-canonical PADDING type varint is accepted as alignment data.
    let (frame, consumed) = decode_frame(&[0x40, 0x00]).expect("decodes");
    assert_eq!(frame, Frame::Padding { len: 2 });
    assert_eq!(consumed, 2);
}

// ---------------------------------------------------------------------
// StreamAssembler
// ---------------------------------------------------------------------

#[test]
fn assembler_reassembles_in_order_stream_with_fin() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(
        assembler.insert(0, 0, b"hello", true),
        Ok(Some(b"hello".to_vec()))
    );
    assert!(assembler.is_finished(0));
    assert_eq!(assembler.active_streams(), 0);
    assert_eq!(assembler.finished_streams(), 1);
    assert_eq!(assembler.buffered_bytes(0), None);
}

#[test]
fn assembler_reassembles_out_of_order_segments() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 5, b" world", false), Ok(None));
    assert_eq!(assembler.buffered_bytes(0), Some(6));
    assert_eq!(assembler.insert(0, 0, b"hello", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 11, b"!", true),
        Ok(Some(b"hello world!".to_vec()))
    );
}

#[test]
fn assembler_accepts_matching_duplicates() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 0, b"hello", false), Ok(None));
    // A fully duplicated frame changes nothing.
    assert_eq!(assembler.insert(0, 0, b"hel", false), Ok(None));
    // A partially overlapping frame is trimmed against the known prefix.
    assert_eq!(assembler.insert(0, 3, b"lo world", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 0, b"hello world", true),
        Ok(Some(b"hello world".to_vec()))
    );
}

#[test]
fn assembler_rejects_conflicting_duplicates() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 0, b"hello", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 0, b"HELLO", false),
        Err(QuicError::ConflictingStreamData {
            stream_id: 0,
            offset: 0
        })
    );
    assert_eq!(
        assembler.insert(0, 3, b"XX", false),
        Err(QuicError::ConflictingStreamData {
            stream_id: 0,
            offset: 3
        })
    );
}

#[test]
fn assembler_detects_conflicts_between_pending_segments() {
    let mut assembler = StreamAssembler::new();
    // Two out-of-order segments that overlap each other inconsistently.
    assert_eq!(assembler.insert(0, 10, b"xxxxx", false), Ok(None));
    assert_eq!(assembler.insert(0, 12, b"yyyy", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 0, b"0123456789", false),
        Err(QuicError::ConflictingStreamData {
            stream_id: 0,
            offset: 12
        })
    );
}

#[test]
fn assembler_accepts_and_waits_for_fin_before_a_gap() {
    let mut assembler = StreamAssembler::new();
    // FIN arrives before the bytes it covers (documented policy: wait).
    assert_eq!(assembler.insert(2, 5, b"abcde", true), Ok(None));
    // Filling the gap completes the stream, in order.
    assert_eq!(
        assembler.insert(2, 0, b"01234", false),
        Ok(Some(b"01234abcde".to_vec()))
    );
}

#[test]
fn assembler_rejects_conflicting_fin_and_data_after_fin() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 0, b"abc", false), Ok(None));
    // Establish FIN at absolute offset 6.
    assert_eq!(assembler.insert(0, 5, b"x", true), Ok(None));
    assert_eq!(
        assembler.insert(0, 3, b"de", true),
        Err(QuicError::ConflictingFin {
            stream_id: 0,
            existing: 6,
            received: 5
        })
    );
    // Data at or beyond the FIN offset is a typed error.
    assert_eq!(
        assembler.insert(0, 6, b"z", false),
        Err(QuicError::DataAfterFin {
            stream_id: 0,
            offset: 6,
            end: 7,
            fin_offset: 6
        })
    );

    // A FIN that lands before bytes already received is also an error.
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 0, b"abcdef", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 5, b"", true),
        Err(QuicError::FinBeforeKnownData {
            stream_id: 0,
            fin_offset: 5,
            data_end: 6
        })
    );

    // A stream that already completed rejects further frames.
    let mut assembler = StreamAssembler::new();
    assert_eq!(
        assembler.insert(0, 0, b"abc", true),
        Ok(Some(b"abc".to_vec()))
    );
    assert_eq!(
        assembler.insert(0, 3, b"d", true),
        Err(QuicError::StreamAlreadyFinished(0))
    );
}

#[test]
fn assembler_enforces_stream_buffer_cap_before_storing() {
    let mut assembler = StreamAssembler::with_limits(4, 4);
    assert_eq!(
        assembler.insert(0, 0, b"hello", false),
        Err(QuicError::StreamBufferLimitExceeded {
            stream_id: 0,
            buffered: 0,
            limit: 4
        })
    );
    assert_eq!(assembler.insert(0, 0, b"abcd", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 4, b"e", false),
        Err(QuicError::StreamBufferLimitExceeded {
            stream_id: 0,
            buffered: 4,
            limit: 4
        })
    );
    // Duplicated bytes do not count against the cap.
    assert_eq!(assembler.insert(0, 0, b"abcd", false), Ok(None));
}

#[test]
fn assembler_enforces_stream_count_cap() {
    let mut assembler = StreamAssembler::with_limits(2, 64);
    assert_eq!(assembler.insert(0, 0, b"a", false), Ok(None));
    assert_eq!(assembler.insert(4, 0, b"b", false), Ok(None));
    assert_eq!(
        assembler.insert(8, 0, b"c", false),
        Err(QuicError::StreamLimitExceeded { limit: 2 })
    );
    // Completing a stream frees an active slot, but its id is retained to
    // reject late duplicate frames, so it still counts against the cap.
    assert_eq!(assembler.insert(0, 1, b"", true), Ok(Some(b"a".to_vec())));
    assert_eq!(assembler.active_streams(), 1);
    assert_eq!(assembler.finished_streams(), 1);
    assert_eq!(
        assembler.insert(8, 0, b"c", false),
        Err(QuicError::StreamLimitExceeded { limit: 2 })
    );
}

#[test]
fn assembler_forget_finished_releases_a_slot() {
    let mut assembler = StreamAssembler::with_limits(1, 64);
    assert_eq!(
        assembler.insert(0, 0, b"done", true),
        Ok(Some(b"done".to_vec()))
    );
    assert!(assembler.is_finished(0));
    assert_eq!(
        assembler.insert(4, 0, b"next", false),
        Err(QuicError::StreamLimitExceeded { limit: 1 })
    );
    assert!(assembler.forget_finished(0));
    assert!(!assembler.is_finished(0));
    assert!(!assembler.forget_finished(0));
    assert_eq!(assembler.insert(4, 0, b"next", false), Ok(None));
}

#[test]
fn assembler_default_caps_are_the_documented_constants() {
    let mut assembler = StreamAssembler::new();
    let too_much = vec![0u8; MAX_STREAM_BUFFER_PER_STREAM + 1];
    assert_eq!(
        assembler.insert(0, 0, &too_much, false),
        Err(QuicError::StreamBufferLimitExceeded {
            stream_id: 0,
            buffered: 0,
            limit: MAX_STREAM_BUFFER_PER_STREAM
        })
    );
    for stream_id in 0..MAX_TRACKED_STREAMS as u64 {
        assert_eq!(assembler.insert(stream_id, 0, b"x", false), Ok(None));
    }
    assert_eq!(
        assembler.insert(999, 0, b"x", false),
        Err(QuicError::StreamLimitExceeded {
            limit: MAX_TRACKED_STREAMS
        })
    );
}

#[test]
fn assembler_take_available_drains_prefixes_of_open_streams() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(2, 0, b"GET / HTTP/3", false), Ok(None));
    assert_eq!(assembler.take_available(2), Some(b"GET / HTTP/3".to_vec()));
    assert_eq!(assembler.take_available(2), None);
    assert_eq!(assembler.buffered_bytes(2), Some(0));
    assert_eq!(assembler.take_available(999), None);
    // Absolute offsets keep working after a drain.
    assert_eq!(assembler.insert(2, 12, b"!", true), Ok(Some(b"!".to_vec())));
}

#[test]
fn assembler_keeps_streams_independent() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(assembler.insert(0, 0, b"re", false), Ok(None));
    assert_eq!(assembler.insert(4, 0, b"zz", false), Ok(None));
    assert_eq!(
        assembler.insert(0, 2, b"q", true),
        Ok(Some(b"req".to_vec()))
    );
    assert_eq!(
        assembler.insert(4, 2, b"y", true),
        Ok(Some(b"zzy".to_vec()))
    );
}

#[test]
fn assembler_offset_overflow_is_typed() {
    let mut assembler = StreamAssembler::new();
    assert_eq!(
        assembler.insert(0, u64::MAX, b"x", false),
        Err(QuicError::StreamOffsetOverflow)
    );
}

// ---------------------------------------------------------------------
// Loopback transport
// ---------------------------------------------------------------------

#[test]
fn loopback_pairs_two_endpoints() {
    let (mut client, server) = LoopbackQuic::pair();
    assert_eq!(client.connect_records(), Ok(Vec::new()));
    let mut connection = client.connect("example.test", 443).expect("connects");
    assert_eq!(
        client.connect_records(),
        Ok(vec![("example.test".to_string(), 443)])
    );
    let mut peer = server.endpoint();
    connection.send_datagram(b"ping").expect("sends");
    assert_eq!(recv(&mut peer), b"ping".to_vec());
    peer.send_datagram(b"pong").expect("sends");
    assert_eq!(recv(connection.as_mut()), b"pong".to_vec());
    assert_eq!(
        peer.recv_datagram(&mut [0u8; 8]),
        Err(QuicError::WouldBlock)
    );
    assert_eq!(
        client.connect("example.test", 443).err(),
        Some(QuicError::AlreadyConnected)
    );
}

#[test]
fn loopback_buffer_and_size_limits_are_typed() {
    let (mut client, server) = LoopbackQuic::pair();
    let mut connection = client.connect("h", 1).expect("connects");
    let mut peer = server.endpoint();
    connection.send_datagram(b"1234567890").expect("sends");
    assert_eq!(
        peer.recv_datagram(&mut [0u8; 4]),
        Err(QuicError::BufferTooSmall {
            len: 10,
            capacity: 4
        })
    );
    // The over-large datagram is still queued and readable afterwards.
    assert_eq!(recv(&mut peer), b"1234567890".to_vec());
    let big = vec![0u8; MAX_LOOPBACK_DATAGRAM + 1];
    assert_eq!(
        connection.send_datagram(&big),
        Err(QuicError::DatagramTooLarge {
            len: big.len(),
            limit: MAX_LOOPBACK_DATAGRAM
        })
    );
}

#[test]
fn loopback_queue_cap_is_enforced() {
    let (mut client, server) = LoopbackQuic::pair();
    let mut connection = client.connect("h", 1).expect("connects");
    let _peer = server.endpoint();
    for _ in 0..MAX_LOOPBACK_QUEUE {
        connection.send_datagram(b"x").expect("queues");
    }
    assert_eq!(
        connection.send_datagram(b"x"),
        Err(QuicError::QueueFull {
            limit: MAX_LOOPBACK_QUEUE
        })
    );
}

#[test]
fn loopback_close_is_recorded_and_blocks_io() {
    let (mut client, server) = LoopbackQuic::pair();
    let mut connection = client.connect("h", 1).expect("connects");
    let mut peer = server.endpoint();
    connection.close(0x100, "done").expect("closes");
    assert_eq!(client.is_closed(), Ok(true));
    assert_eq!(
        server.peer_close_record(),
        Ok(Some((0x100, "done".to_string())))
    );
    assert_eq!(
        connection.send_datagram(b"x"),
        Err(QuicError::ConnectionClosed)
    );
    assert_eq!(
        peer.recv_datagram(&mut [0u8; 8]),
        Err(QuicError::ConnectionClosed)
    );
}

// ---------------------------------------------------------------------
// QPACK prefixed integers and literal-only header blocks
// ---------------------------------------------------------------------

#[test]
fn prefix_integers_round_trip() {
    for prefix_bits in [3u8, 7, 8] {
        for value in [
            0u64,
            1,
            5,
            6,
            7,
            8,
            126,
            127,
            128,
            255,
            16_383,
            16_384,
            1 << 40,
        ] {
            let bytes = encode_prefix_integer(value, prefix_bits, 0).expect("encodes");
            assert_eq!(
                decode_prefix_integer(&bytes, prefix_bits),
                Ok((value, bytes.len())),
                "prefix {prefix_bits} value {value}"
            );
        }
    }
    // Flags occupy the high bits only; the value stays in the prefix bits.
    let bytes = encode_prefix_integer(0, 3, 0x20).expect("encodes");
    assert_eq!(bytes, vec![0x20]);
    assert_eq!(decode_prefix_integer(&bytes, 3), Ok((0, 1)));
    assert_eq!(encode_prefix_integer(7, 3, 0x20), Ok(vec![0x27, 0x00]));
}

#[test]
fn prefix_integer_decoding_is_strict() {
    assert_eq!(
        decode_prefix_integer(&[], 3),
        Err(QuicError::TruncatedHeaderBlock)
    );
    // The prefix is all ones, so a continuation octet is required.
    assert_eq!(
        decode_prefix_integer(&[0x07], 3),
        Err(QuicError::TruncatedHeaderBlock)
    );
    assert_eq!(
        decode_prefix_integer(&[0xff, 0x80], 8),
        Err(QuicError::TruncatedHeaderBlock)
    );
    // More than ten octets is an overflow by policy.
    let mut bytes = vec![0x3f];
    bytes.extend_from_slice(&[0xff; 12]);
    assert_eq!(
        decode_prefix_integer(&bytes, 6),
        Err(QuicError::QpackIntegerOverflow)
    );
    assert_eq!(
        decode_prefix_integer(&[0x00], 0),
        Err(QuicError::InvalidState("QPACK prefix width outside 1..=8"))
    );
    assert_eq!(
        encode_prefix_integer(0, 9, 0),
        Err(QuicError::InvalidState("QPACK prefix width outside 1..=8"))
    );
}

#[test]
fn header_block_round_trips_literals() {
    let fields = [
        (":method", "GET"),
        (":scheme", "https"),
        (":path", "/"),
        (":authority", "example.test"),
        ("user-agent", "GUDEA/0.1"),
        ("x-empty-value", ""),
    ];
    let bytes = encode_header_block(&fields).expect("encodes");
    let decoded = decode_header_block(&bytes).expect("decodes");
    let expected: Vec<(String, String)> = fields
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    assert_eq!(decoded, expected);
    // Re-encoding the decoded fields reproduces the same bytes.
    let refs: Vec<(&str, &str)> = decoded
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(encode_header_block(&refs).expect("encodes"), bytes);
}

#[test]
fn header_block_rejects_unsupported_representations() {
    for first in [0x80u8, 0x40, 0x10, 0x00, 0x0f] {
        assert_eq!(
            decode_header_block(&[first, 0x00]),
            Err(QuicError::QpackUnsupportedRepresentation(first)),
            "first byte {first:#04x}"
        );
    }
    // 0x28 sets the literal-name Huffman bit.
    assert_eq!(
        decode_header_block(&[0x28, 0x00]),
        Err(QuicError::QpackHuffmanUnsupported)
    );
}

#[test]
fn header_block_validation_is_strict() {
    assert_eq!(
        encode_header_block(&[("X-Bad", "value")]),
        Err(QuicError::InvalidHeaderName("X-Bad".to_string()))
    );
    assert_eq!(
        encode_header_block(&[("x", "bad\nvalue")]),
        Err(QuicError::InvalidHeaderValue("bad\nvalue".to_string()))
    );
    // Decoded names must be lowercase tokens: name length 1, byte 'A'.
    assert_eq!(
        decode_header_block(&[0x21, b'A', 0x00]),
        Err(QuicError::InvalidHeaderName("A".to_string()))
    );
    // A control character in the value is rejected.
    assert_eq!(
        decode_header_block(&[0x21, b'a', 0x01, 0x07]),
        Err(QuicError::InvalidHeaderValue("\u{7}".to_string()))
    );
    // Truncated name and truncated value are typed.
    assert_eq!(
        decode_header_block(&[0x21]),
        Err(QuicError::TruncatedHeaderBlock)
    );
    assert_eq!(
        decode_header_block(&[0x21, b'a']),
        Err(QuicError::TruncatedHeaderBlock)
    );
    // Field-count and block-size caps.
    let many: Vec<(&str, &str)> = (0..=MAX_QPACK_FIELDS).map(|_| ("x", "y")).collect();
    assert_eq!(
        encode_header_block(&many),
        Err(QuicError::TooManyHeaderFields {
            limit: MAX_QPACK_FIELDS
        })
    );
    let oversized = vec![0u8; MAX_QPACK_BLOCK_BYTES + 1];
    assert_eq!(
        decode_header_block(&oversized),
        Err(QuicError::HeaderBlockTooLarge {
            len: MAX_QPACK_BLOCK_BYTES + 1,
            limit: MAX_QPACK_BLOCK_BYTES
        })
    );
}

// ---------------------------------------------------------------------
// HTTP/3 frame helpers
// ---------------------------------------------------------------------

#[test]
fn settings_frames_round_trip() {
    let frame = encode_settings_frame(&[(0x01, 0), (0x06, 65_536)]).expect("encodes");
    let frames = decode_http3_frames(&frame).expect("decodes");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].0, FrameType::Settings);
    assert_eq!(
        decode_settings(&frames[0].1),
        Ok(vec![(0x01, 0), (0x06, 65_536)])
    );
    // An empty SETTINGS payload is legal.
    let empty = encode_settings_frame(&[]).expect("encodes");
    let frames = decode_http3_frames(&empty).expect("decodes");
    assert_eq!(frames.len(), 1);
    assert!(frames[0].1.is_empty());
    // An odd number of varints is not a valid SETTINGS payload.
    assert!(matches!(
        decode_settings(&[0x01]),
        Err(QuicError::TruncatedFrame { .. })
    ));
}

#[test]
fn http3_frames_decode_sequentially_and_validate_lengths() {
    let mut bytes = encode_http3_frame(FrameType::Headers, b"block").expect("encodes");
    bytes.extend_from_slice(&encode_http3_frame(FrameType::Data, b"body").expect("encodes"));
    assert_eq!(
        decode_http3_frames(&bytes),
        Ok(vec![
            (FrameType::Headers, b"block".to_vec()),
            (FrameType::Data, b"body".to_vec()),
        ])
    );
    let truncated = &bytes[..bytes.len() - 1];
    assert!(matches!(
        decode_http3_frames(truncated),
        Err(QuicError::TruncatedFrame { .. })
    ));
}

// ---------------------------------------------------------------------
// Http3Client over the loopback transport
// ---------------------------------------------------------------------

/// The fake peer end used by the HTTP/3 tests. It decodes client packets with
/// the same public codec the client uses, so both directions are exercised.
struct Peer {
    endpoint: LoopbackConnection,
    largest_received: Option<u64>,
    next_packet_number: u64,
}

impl Peer {
    fn new(endpoint: LoopbackConnection) -> Self {
        Peer {
            endpoint,
            largest_received: None,
            next_packet_number: 0,
        }
    }

    fn recv_datagram(&mut self) -> Vec<u8> {
        recv(&mut self.endpoint)
    }

    fn decode_payload(&mut self, datagram: &[u8]) -> Vec<u8> {
        let Some(&first) = datagram.first() else {
            panic!("empty datagram");
        };
        let (payload, packet_number) = if first & 0x80 != 0 {
            let (header, consumed) =
                decode_long_header(datagram, self.largest_received).expect("long header");
            assert_eq!(consumed, datagram.len());
            (header.payload, header.packet_number)
        } else {
            let (header, consumed) =
                decode_short_header(datagram, PSEUDO_SERVER_CID.len(), self.largest_received)
                    .expect("short header");
            assert_eq!(consumed, datagram.len());
            assert_eq!(header.dcid, PSEUDO_SERVER_CID);
            (header.payload, header.packet_number)
        };
        self.largest_received = Some(
            self.largest_received
                .map_or(packet_number, |largest| largest.max(packet_number)),
        );
        payload
    }

    fn frames(&mut self) -> Vec<Frame> {
        let datagram = self.recv_datagram();
        let payload = self.decode_payload(&datagram);
        let mut frames = Vec::new();
        let mut offset = 0usize;
        while offset < payload.len() {
            let (frame, consumed) = decode_frame(&payload[offset..]).expect("frame");
            offset += consumed;
            frames.push(frame);
        }
        frames
    }

    fn recv_initial(&mut self) -> LongHeader {
        let datagram = self.recv_datagram();
        let (header, consumed) =
            decode_long_header(&datagram, self.largest_received).expect("initial");
        assert_eq!(consumed, datagram.len());
        self.largest_received = Some(
            self.largest_received
                .map_or(header.packet_number, |largest| {
                    largest.max(header.packet_number)
                }),
        );
        header
    }

    fn send_long(&mut self, payload: &[u8]) {
        let packet = LongHeader {
            packet_type: PacketType::Initial,
            version: QUIC_VERSION_1,
            dcid: PSEUDO_CLIENT_CID.to_vec(),
            scid: PSEUDO_SERVER_CID.to_vec(),
            token: Some(Vec::new()),
            packet_number_len: packet_number_len(self.next_packet_number, None),
            packet_number: self.next_packet_number,
            payload: payload.to_vec(),
        }
        .encode()
        .expect("encodes");
        self.next_packet_number += 1;
        self.endpoint.send_datagram(&packet).expect("sends");
    }

    fn send_short(&mut self, payload: &[u8]) {
        let packet = ShortHeader {
            spin: false,
            key_phase: false,
            dcid: PSEUDO_CLIENT_CID.to_vec(),
            packet_number_len: packet_number_len(self.next_packet_number, None),
            packet_number: self.next_packet_number,
            payload: payload.to_vec(),
        }
        .encode()
        .expect("encodes");
        self.next_packet_number += 1;
        self.endpoint.send_datagram(&packet).expect("sends");
    }

    /// Read client packets until `stream_id` completes, then return its bytes.
    fn read_request_stream(&mut self, stream_id: u64) -> Vec<u8> {
        let mut assembler = StreamAssembler::new();
        loop {
            for frame in self.frames() {
                match frame {
                    Frame::Stream {
                        stream_id: sid,
                        offset,
                        fin,
                        data,
                    } => {
                        assert_eq!(sid, stream_id);
                        if let Some(bytes) = assembler
                            .insert(sid, offset, &data, fin)
                            .expect("assembles")
                        {
                            return bytes;
                        }
                    }
                    other => panic!("expected a request STREAM frame, got {other:?}"),
                }
            }
        }
    }
}

/// Consume the client's control-stream `SETTINGS` and answer with the server's.
fn complete_handshake(client: &mut Http3Client<LoopbackQuic>, peer: &mut Peer) {
    let header = peer.recv_initial();
    assert_eq!(header.packet_type, PacketType::Initial);
    assert_eq!(header.version, QUIC_VERSION_1);
    assert_eq!(header.packet_number, 0);
    assert_eq!(header.dcid, PSEUDO_SERVER_CID);
    assert_eq!(header.scid, PSEUDO_CLIENT_CID);
    assert_eq!(header.token, Some(Vec::new()));
    let (frame, consumed) = decode_frame(&header.payload).expect("frame");
    assert_eq!(consumed, header.payload.len());
    match frame {
        Frame::Stream {
            stream_id,
            offset,
            fin,
            data,
        } => {
            assert_eq!(stream_id, H3_CLIENT_CONTROL_STREAM);
            assert_eq!(offset, 0);
            assert!(!fin, "the HTTP/3 control stream must not be closed");
            let frames = decode_http3_frames(&data).expect("HTTP/3 frames");
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].0, FrameType::Settings);
            assert!(frames[0].1.is_empty());
        }
        other => panic!("expected the client control SETTINGS, got {other:?}"),
    }
    let settings = encode_settings_frame(&[(0x01, 0x00)]).expect("settings");
    let frame = encode_frame(&Frame::Stream {
        stream_id: H3_SERVER_CONTROL_STREAM,
        offset: 0,
        fin: false,
        data: settings,
    })
    .expect("frame");
    peer.send_long(&frame);
    let received = client.await_server_settings().expect("server settings");
    assert_eq!(received, vec![(0x01, 0x00)]);
}

fn connected_client(host: &str, port: u16) -> (Http3Client<LoopbackQuic>, Peer, LoopbackQuic) {
    let (client_transport, server_transport) = LoopbackQuic::pair();
    let mut client = Http3Client::new(client_transport);
    client.connect(host, port).expect("connects");
    let peer = Peer::new(server_transport.endpoint());
    (client, peer, server_transport)
}

fn send_response(peer: &mut Peer, stream_id: u64, block: &[u8], body: &[u8]) {
    let mut response = encode_http3_frame(FrameType::Headers, block).expect("headers");
    response.extend_from_slice(&encode_http3_frame(FrameType::Data, body).expect("data"));
    let frame = encode_frame(&Frame::Stream {
        stream_id,
        offset: 0,
        fin: true,
        data: response,
    })
    .expect("frame");
    peer.send_short(&frame);
}

#[test]
fn loopback_http3_client_get_produces_status_and_body() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    assert_eq!(client.host(), "example.test");
    assert_eq!(client.port(), 443);
    assert!(client.is_connected());
    assert_eq!(client.server_settings(), None);
    complete_handshake(&mut client, &mut peer);
    assert_eq!(client.server_settings(), Some(&[(1u64, 0u64)][..]));

    let stream_id = client
        .begin_request("GET", "/index.html", "example.test", &[])
        .expect("request");
    assert_eq!(stream_id, 0);
    let request = peer.read_request_stream(stream_id);
    let frames = decode_http3_frames(&request).expect("request frames");
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].0, FrameType::Headers);
    let fields = decode_header_block(&frames[0].1).expect("QPACK block");
    assert!(fields.contains(&(":method".to_string(), "GET".to_string())));
    assert!(fields.contains(&(":scheme".to_string(), "https".to_string())));
    assert!(fields.contains(&(":path".to_string(), "/index.html".to_string())));
    assert!(fields.contains(&(":authority".to_string(), "example.test".to_string())));
    assert_eq!(frames[1].0, FrameType::Data);
    assert!(frames[1].1.is_empty());

    let block =
        encode_header_block(&[(":status", "200"), ("content-type", "text/plain")]).expect("block");
    send_response(&mut peer, stream_id, &block, b"hello quic");
    let response = client.await_response(stream_id).expect("response");
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("text/plain"));
    assert_eq!(response.body, b"hello quic");
    assert_eq!(
        response.headers.len(),
        1,
        "the :status pseudo-header is not repeated as a regular field"
    );
}

#[test]
fn loopback_http3_client_post_sends_body_and_increments_stream_ids() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    let stream_id = client
        .begin_request("POST", "/submit", "example.test", b"payload")
        .expect("request");
    assert_eq!(stream_id, 0);
    let request = peer.read_request_stream(stream_id);
    let frames = decode_http3_frames(&request).expect("request frames");
    assert_eq!(frames[0].0, FrameType::Headers);
    assert_eq!(frames[1].0, FrameType::Data);
    assert_eq!(frames[1].1, b"payload");
    let block = encode_header_block(&[(":status", "204")]).expect("block");
    send_response(&mut peer, stream_id, &block, b"");
    let response = client.await_response(stream_id).expect("response");
    assert_eq!(response.status, 204);
    assert!(response.body.is_empty());
    // Client-initiated bidirectional stream ids step by 4.
    let second = client
        .begin_request("GET", "/next", "example.test", &[])
        .expect("request");
    assert_eq!(second, 4);
}

#[test]
fn http3_client_state_errors_are_typed() {
    let (client_transport, _server_transport) = LoopbackQuic::pair();
    let mut client = Http3Client::new(client_transport);
    assert_eq!(
        client.get("/", "example.test").err(),
        Some(QuicError::NotConnected)
    );
    client.connect("example.test", 443).expect("connects");
    assert_eq!(
        client.connect("example.test", 443).err(),
        Some(QuicError::AlreadyConnected)
    );
    // The peer has not answered the pseudo-handshake yet.
    assert_eq!(
        client.begin_request("GET", "/", "example.test", &[]).err(),
        Some(QuicError::HandshakePending { datagrams: 1 })
    );
}

#[test]
fn loopback_http3_client_supports_many_sequential_requests() {
    // More requests than the default tracked-stream cap: the client must
    // release completed stream ids, otherwise the 64-stream limit would fail
    // this around request 64.
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    for index in 0..70u64 {
        let stream_id = client
            .begin_request("GET", "/", "example.test", &[])
            .expect("request");
        assert_eq!(stream_id, index * 4);
        let _ = peer.read_request_stream(stream_id);
        let block = encode_header_block(&[(":status", "200")]).expect("block");
        send_response(&mut peer, stream_id, &block, b"ok");
        let response = client.await_response(stream_id).expect("response");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"ok");
    }
}

#[test]
fn http3_client_one_shot_get_times_out_without_a_response() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    assert_eq!(
        client.get("/", "example.test").err(),
        Some(QuicError::ResponseTimeout {
            stream_id: 0,
            datagrams: 1
        })
    );
}

#[test]
fn loopback_http3_client_one_shot_get_uses_a_pipelined_response() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    // The fake peer answers stream 0 up front. That is only possible because
    // both ends are in memory and the first request stream id is
    // deterministic; it exists to exercise the one-shot `get` wrapper, which
    // cannot be driven from a single thread otherwise.
    let block = encode_header_block(&[(":status", "200"), ("x-mode", "pipelined")]).expect("block");
    send_response(&mut peer, 0, &block, b"one-shot");
    let response = client.get("/pipelined", "example.test").expect("response");
    assert_eq!(response.status, 200);
    assert_eq!(response.header("x-mode"), Some("pipelined"));
    assert_eq!(response.body, b"one-shot");
    // The request itself was still sent; the peer can read it afterwards.
    let request = peer.read_request_stream(0);
    let frames = decode_http3_frames(&request).expect("frames");
    assert_eq!(frames[0].0, FrameType::Headers);
    assert_eq!(frames[1].0, FrameType::Data);
}

#[test]
fn http3_client_close_sends_an_application_close() {
    let (mut client, mut peer, server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    client.close(0x100, "done").expect("closes");
    assert_eq!(client.close(0x100, "done"), Ok(()));
    let frames = peer.frames();
    assert_eq!(frames.len(), 1);
    assert_eq!(
        frames[0],
        Frame::ConnectionClose {
            application: true,
            error_code: 0x100,
            frame_type: None,
            reason: b"done".to_vec(),
        }
    );
    assert_eq!(
        server_transport.peer_close_record(),
        Ok(Some((0x100, "done".to_string())))
    );
    assert_eq!(
        client.begin_request("GET", "/", "example.test", &[]).err(),
        Some(QuicError::ConnectionClosed)
    );
}

#[test]
fn peer_connection_close_is_surfaced() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    let frame = encode_frame(&Frame::ConnectionClose {
        application: true,
        error_code: 0x1234,
        frame_type: None,
        reason: b"bye".to_vec(),
    })
    .expect("frame");
    peer.send_short(&frame);
    assert_eq!(
        client.pump_once().err(),
        Some(QuicError::ConnectionClosedByPeer {
            error_code: 0x1234,
            reason: "bye".to_string()
        })
    );
}

#[test]
fn unexpected_connection_id_and_datagram_length_are_typed() {
    let (client_transport, server_transport) = LoopbackQuic::pair();
    let mut client = Http3Client::new(client_transport);
    client.connect("example.test", 443).expect("connects");
    let mut peer = Peer::new(server_transport.endpoint());

    // A short-header packet addressed to a different connection ID.
    let packet = ShortHeader {
        spin: false,
        key_phase: false,
        dcid: b"wrongcid".to_vec(),
        packet_number_len: 1,
        packet_number: 0,
        payload: Vec::new(),
    }
    .encode()
    .expect("encodes");
    peer.endpoint.send_datagram(&packet).expect("sends");
    assert_eq!(
        client.pump_once().err(),
        Some(QuicError::UnexpectedConnectionId)
    );

    // A long-header packet with a trailing byte is a coalescing attempt, which
    // this layer rejects rather than guessing.
    let mut packet = LongHeader {
        packet_type: PacketType::Initial,
        version: QUIC_VERSION_1,
        dcid: PSEUDO_CLIENT_CID.to_vec(),
        scid: PSEUDO_SERVER_CID.to_vec(),
        token: Some(Vec::new()),
        packet_number_len: 1,
        packet_number: 1,
        payload: Vec::new(),
    }
    .encode()
    .expect("encodes");
    let len = packet.len();
    packet.push(0xff);
    peer.endpoint.send_datagram(&packet).expect("sends");
    assert_eq!(
        client.pump_once().err(),
        Some(QuicError::UnexpectedDatagramLength {
            consumed: len,
            len: len + 1
        })
    );
}

#[test]
fn malformed_response_streams_are_typed() {
    // Missing :status.
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    let stream_id = client
        .begin_request("GET", "/", "example.test", &[])
        .expect("request");
    let _ = peer.read_request_stream(stream_id);
    let block = encode_header_block(&[("content-type", "text/plain")]).expect("block");
    send_response(&mut peer, stream_id, &block, b"body");
    assert_eq!(
        client.await_response(stream_id).err(),
        Some(QuicError::MissingStatus)
    );
}

#[test]
fn invalid_status_and_unsupported_qpack_are_typed() {
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    let stream_id = client
        .begin_request("GET", "/", "example.test", &[])
        .expect("request");
    let _ = peer.read_request_stream(stream_id);
    let block = encode_header_block(&[(":status", "abc")]).expect("block");
    send_response(&mut peer, stream_id, &block, b"");
    assert_eq!(
        client.await_response(stream_id).err(),
        Some(QuicError::InvalidStatus("abc".to_string()))
    );

    // A response block using an indexed representation is unsupported.
    let (mut client, mut peer, _server_transport) = connected_client("example.test", 443);
    complete_handshake(&mut client, &mut peer);
    let stream_id = client
        .begin_request("GET", "/", "example.test", &[])
        .expect("request");
    let _ = peer.read_request_stream(stream_id);
    send_response(&mut peer, stream_id, &[0x80], b"");
    assert_eq!(
        client.await_response(stream_id).err(),
        Some(QuicError::QpackUnsupportedRepresentation(0x80))
    );
}

// ---------------------------------------------------------------------
// Fuzz / robustness: no decoder may panic, ever.
// ---------------------------------------------------------------------

#[test]
fn fuzz_decoders_never_panic() {
    const SEED: u64 = 0x5eed_cafe_f00d_1234;
    let mut rng = Rng::new(SEED);
    for index in 0..800usize {
        let len = rng.below(48) as usize;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(rng.byte());
        }
        let pn_value = rng.next_u64();
        let pn_len = rng.below(6) as u8;
        let prefix_bits = match rng.below(3) {
            0 => 3u8,
            1 => 7,
            _ => 8,
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let _ = decode_long_header(&bytes, None);
            let _ = decode_long_header(&bytes, Some(pn_value & 0xffff));
            let _ = decode_short_header(&bytes, 8, None);
            let _ = decode_short_header(&bytes, 0, None);
            let _ = decode_short_header(&bytes, 21, None);
            let _ = decode_frame(&bytes);
            let _ = decode_header_block(&bytes);
            let _ = decode_prefix_integer(&bytes, prefix_bits);
            let _ = decode_settings(&bytes);
            let _ = decode_http3_frames(&bytes);
            let _ = parse_response_stream(&bytes);
            let _ = decode_packet_number(pn_value, pn_len, None);
            let _ = decode_packet_number(pn_value & 0xff, 1, Some(pn_value & 0xffff));
            for prefix in 0..bytes.len() {
                let slice = &bytes[..prefix];
                let _ = decode_long_header(slice, None);
                let _ = decode_short_header(slice, 8, None);
                let _ = decode_frame(slice);
                let _ = decode_header_block(slice);
                let _ = decode_settings(slice);
                let _ = decode_http3_frames(slice);
            }
        }));
        assert!(
            outcome.is_ok(),
            "decoder panicked for seed {SEED:#x} index {index}: {bytes:02x?}"
        );
    }
}

#[test]
fn every_prefix_of_a_valid_encoding_is_panic_free() {
    let samples: Vec<Vec<u8>> = vec![
        initial_header(0, b"data").encode().expect("encodes"),
        short_header(1, b"data").encode().expect("encodes"),
        encode_frame(&Frame::Stream {
            stream_id: 4,
            offset: 9,
            fin: true,
            data: vec![0xab; 16],
        })
        .expect("encodes"),
        encode_frame(&Frame::ConnectionClose {
            application: false,
            error_code: 0,
            frame_type: Some(0x01),
            reason: b"why".to_vec(),
        })
        .expect("encodes"),
        encode_frame(&Frame::NewConnectionId {
            sequence: 2,
            retire_prior_to: 1,
            connection_id: vec![0xcd; 12],
            stateless_reset_token: [0x5a; STATELESS_RESET_TOKEN_LEN],
        })
        .expect("encodes"),
        encode_header_block(&[(":status", "200"), ("content-type", "text/plain")])
            .expect("encodes"),
        encode_settings_frame(&[(0x01, 0), (0x06, 65_536)]).expect("encodes"),
        encode_http3_frame(FrameType::Data, b"body").expect("encodes"),
    ];
    for (sample_index, sample) in samples.iter().enumerate() {
        for prefix in 0..=sample.len() {
            let slice = &sample[..prefix];
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                let _ = decode_long_header(slice, None);
                let _ = decode_short_header(slice, 8, None);
                let _ = decode_frame(slice);
                let _ = decode_header_block(slice);
                let _ = decode_prefix_integer(slice, 7);
                let _ = decode_settings(slice);
                let _ = decode_http3_frames(slice);
                let _ = parse_response_stream(slice);
            }));
            assert!(
                outcome.is_ok(),
                "decoder panicked on sample {sample_index} prefix {prefix}"
            );
        }
    }
}
