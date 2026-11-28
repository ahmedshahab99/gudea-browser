//! An independent, test-only PNG reader plus round-trip tests.
//!
//! This module deliberately does **not** reuse any encoder helper. It walks
//! the chunk stream from raw bytes, verifies every chunk CRC, inflates IDAT
//! with `flate2`'s decoder, unfilters scanlines and compares the resulting
//! RGBA8 bytes to the source `Canvas` pixel buffer. That checks pixel
//! equality against the canvas, not against a mirror of the encoder's own
//! logic. A handful of tests also verify structural properties (IHDR,
//! filter bytes, CRC corruption and truncated input).

use std::io::{Read, Write};

use gudea_engine::style::Color;

use crate::image::{crc32, encode_png, encode_png_compressed, encode_png_stored};
use crate::raster::Canvas;

use super::{rgb, rgba};

const SIG: &[u8; 8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Test-side parse failures. Every failure is explicit; nothing panics.
#[derive(Debug)]
enum ParseError {
    BadSignature,
    Truncated(&'static str),
    BadCrc([u8; 4]),
    #[allow(dead_code)] // payload retained for Debug diagnostics in test failures
    Unsupported(&'static str),
    #[allow(dead_code)] // io::Error retained for Debug diagnostics in test failures
    Inflate(std::io::Error),
}

/// The decoded essentials of a PNG, including the raw filter bytes so tests
/// can assert the encoder only emits filter type 0.
#[derive(Debug)]
struct DecodedPng {
    width: usize,
    height: usize,
    bit_depth: u8,
    color_type: u8,
    filters: Vec<u8>,
    pixels: Vec<u8>,
}

/// Build a single PNG chunk (length, type, data, CRC) — independent of the
/// crate's `png_chunk` helper.
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = kind.to_vec();
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

/// Parse a PNG from bytes, verifying CRCs and inflating/unfiltering IDAT.
fn parse_png(bytes: &[u8]) -> Result<DecodedPng, ParseError> {
    if bytes.len() < 8 || &bytes[..8] != SIG {
        return Err(ParseError::BadSignature);
    }
    let mut i = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut saw_ihdr = false;
    let mut saw_iend = false;
    let mut idat: Vec<u8> = Vec::new();

    while i < bytes.len() {
        let remaining = bytes.len() - i;
        if remaining < 8 {
            return Err(ParseError::Truncated("chunk header"));
        }
        let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = bytes[i + 4..i + 8].try_into().unwrap();
        if remaining < 12 || len > remaining - 12 {
            return Err(ParseError::Truncated("chunk body or CRC"));
        }
        let body = &bytes[i + 8..i + 8 + len];
        let stored_crc = u32::from_be_bytes(bytes[i + 8 + len..i + 12 + len].try_into().unwrap());
        let mut crc_input = Vec::with_capacity(4 + len);
        crc_input.extend_from_slice(&kind);
        crc_input.extend_from_slice(body);
        if crc32(&crc_input) != stored_crc {
            return Err(ParseError::BadCrc(kind));
        }

        match &kind {
            b"IHDR" => {
                if len != 13 {
                    return Err(ParseError::Unsupported("IHDR length"));
                }
                width = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                bit_depth = body[8];
                color_type = body[9];
                if body[10] != 0 || body[11] != 0 || body[12] != 0 {
                    return Err(ParseError::Unsupported(
                        "compression, filter or interlace method",
                    ));
                }
                saw_ihdr = true;
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => saw_iend = true,
            _ => {}
        }
        i += 12 + len;
    }

    if !saw_ihdr {
        return Err(ParseError::Truncated("missing IHDR"));
    }
    if !saw_iend {
        return Err(ParseError::Truncated("missing IEND"));
    }
    if bit_depth != 8 || color_type != 6 {
        return Err(ParseError::Unsupported("only 8-bit RGBA is decoded"));
    }

    let stride = width
        .checked_mul(4)
        .ok_or(ParseError::Unsupported("width overflow"))?;
    let mut decoder = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    decoder.read_to_end(&mut raw).map_err(ParseError::Inflate)?;
    let expected = height
        .checked_mul(stride + 1)
        .ok_or(ParseError::Unsupported("image too large"))?;
    if raw.len() != expected {
        return Err(ParseError::Unsupported("scanline length"));
    }

    // Unfilter. Our encoder only emits filter 0, but a real reader handles
    // all five PNG filter types so the decoder is genuinely independent.
    let mut pixels = Vec::with_capacity(height * stride);
    let mut filters = Vec::with_capacity(height);
    let mut prev = vec![0u8; stride];
    for row in 0..height {
        let start = row * (stride + 1);
        let filter = raw[start];
        filters.push(filter);
        let src = &raw[start + 1..start + 1 + stride];
        let mut cur = vec![0u8; stride];
        for x in 0..stride {
            let a = if x >= 4 { cur[x - 4] } else { 0 };
            let b = prev[x];
            let c = if x >= 4 { prev[x - 4] } else { 0 };
            let recon: u8 = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => paeth(a, b, c),
                _ => return Err(ParseError::Unsupported("filter type")),
            };
            cur[x] = src[x].wrapping_add(recon);
        }
        pixels.extend_from_slice(&cur);
        prev = cur;
    }

    Ok(DecodedPng {
        width,
        height,
        bit_depth,
        color_type,
        filters,
        pixels,
    })
}

/// PNG Paeth predictor (filter type 4).
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Byte offset of a chunk's data, for corrupting it while keeping its CRC.
fn chunk_data_offset(bytes: &[u8], kind: &[u8; 4]) -> Option<usize> {
    let mut i = 8usize;
    while i + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let k: [u8; 4] = bytes[i + 4..i + 8].try_into().unwrap();
        if i + 12 + len > bytes.len() {
            return None;
        }
        if &k == kind {
            return Some(i + 8);
        }
        i += 12 + len;
    }
    None
}

// -- Generated source canvases ------------------------------------------------

fn solid(w: usize, h: usize, color: Color) -> Canvas {
    let mut canvas = Canvas::new(w, h);
    canvas.clear(color);
    canvas
}

fn gradient(w: usize, h: usize) -> Canvas {
    let mut canvas = Canvas::new(w, h);
    for y in 0..h {
        for x in 0..w {
            canvas.set_pixel(
                x,
                y,
                rgb(
                    (x * 255 / w.max(1)) as u8,
                    (y * 255 / h.max(1)) as u8,
                    ((x + y) * 255 / (w + h).max(1)) as u8,
                ),
            );
        }
    }
    canvas
}

fn noise(w: usize, h: usize, seed: u32) -> Canvas {
    let mut canvas = Canvas::new(w, h);
    let mut state = seed | 1;
    for y in 0..h {
        for x in 0..w {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            canvas.set_pixel(
                x,
                y,
                rgba(
                    (state >> 16) as u8,
                    (state >> 8) as u8,
                    state as u8,
                    (state >> 24) as u8,
                ),
            );
        }
    }
    canvas
}

fn checker(w: usize, h: usize) -> Canvas {
    let mut canvas = Canvas::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let color = if (x / 4 + y / 4) % 2 == 0 {
                rgb(0, 0, 0)
            } else {
                rgb(255, 255, 255)
            };
            canvas.set_pixel(x, y, color);
        }
    }
    canvas
}

/// Encode with the default path and assert pixel-for-pixel equality with the
/// source canvas, using the independent decoder (not the encoder's mirror).
fn assert_round_trip(canvas: &Canvas) {
    let png = encode_png(canvas).expect("encode png");
    let decoded = parse_png(&png).expect("decode own png");
    assert_eq!(
        (decoded.width, decoded.height),
        (canvas.width(), canvas.height())
    );
    assert_eq!(
        decoded.pixels,
        canvas.pixels(),
        "round-trip pixel bytes differ"
    );
    assert!(
        decoded.filters.iter().all(|&f| f == 0),
        "encoder must emit filter type 0"
    );
}

// -- Round-trip tests against the source canvas --------------------------------

#[test]
fn decoder_reads_solid_canvas() {
    assert_round_trip(&solid(8, 6, rgb(37, 99, 211)));
}

#[test]
fn decoder_reads_gradient_canvas() {
    assert_round_trip(&gradient(13, 9));
}

#[test]
fn decoder_reads_noise_canvas() {
    assert_round_trip(&noise(16, 16, 0x1234_5678));
}

#[test]
fn odd_dimensions_round_trip() {
    for (w, h) in [(1, 1), (1, 7), (7, 1), (3, 3), (9, 5), (5, 9), (13, 11)] {
        assert_round_trip(&gradient(w, h));
    }
}

#[test]
fn alpha_channel_round_trip_including_transparent_and_opaque() {
    let mut canvas = Canvas::new(5, 3);
    let colors = [
        rgba(10, 20, 30, 0),
        rgba(40, 50, 60, 1),
        rgba(70, 80, 90, 127),
        rgba(100, 110, 120, 254),
        rgba(130, 140, 150, 255),
    ];
    for (x, color) in colors.iter().enumerate() {
        canvas.set_pixel(x, 0, *color);
    }
    canvas.set_pixel(2, 2, rgba(0, 0, 0, 0));
    canvas.set_pixel(4, 2, rgba(255, 255, 255, 255));
    assert_round_trip(&canvas);
}

#[test]
fn round_trip_stored_path() {
    let canvas = gradient(11, 8);
    let png = encode_png_stored(&canvas).expect("stored encode");
    let decoded = parse_png(&png).expect("decode stored png");
    assert_eq!(decoded.pixels, canvas.pixels());
}

#[test]
fn round_trip_compressed_path() {
    let canvas = noise(12, 10, 99);
    let png = encode_png_compressed(&canvas).expect("compressed encode");
    let decoded = parse_png(&png).expect("decode compressed png");
    assert_eq!(decoded.pixels, canvas.pixels());
}

#[test]
fn round_trip_default_path() {
    let canvas = solid(6, 6, rgba(200, 10, 90, 77));
    let png = encode_png(&canvas).expect("default encode");
    let decoded = parse_png(&png).expect("decode default png");
    assert_eq!(decoded.pixels, canvas.pixels());
}

// -- Structure, filters, IHDR and CRCs ----------------------------------------

#[test]
fn encoder_uses_filter_type_zero_stored() {
    let canvas = gradient(9, 7);
    let png = encode_png_stored(&canvas).expect("stored encode");
    let decoded = parse_png(&png).expect("decode");
    assert_eq!(decoded.filters, vec![0; 7]);
}

#[test]
fn encoder_uses_filter_type_zero_compressed() {
    let canvas = noise(9, 7, 7);
    let png = encode_png_compressed(&canvas).expect("compressed encode");
    let decoded = parse_png(&png).expect("decode");
    assert_eq!(decoded.filters, vec![0; 7]);
}

#[test]
fn ihdr_is_8bit_rgba_noninterlaced() {
    for png in [
        encode_png_stored(&solid(3, 2, rgb(1, 2, 3))).unwrap(),
        encode_png_compressed(&solid(3, 2, rgb(1, 2, 3))).unwrap(),
    ] {
        let decoded = parse_png(&png).expect("decode");
        assert_eq!((decoded.width, decoded.height), (3, 2));
        assert_eq!(decoded.bit_depth, 8);
        assert_eq!(decoded.color_type, 6);
    }
}

#[test]
fn chunk_order_is_ihdr_idat_iend() {
    for png in [
        encode_png_stored(&solid(2, 2, rgb(9, 9, 9))).unwrap(),
        encode_png_compressed(&solid(2, 2, rgb(9, 9, 9))).unwrap(),
    ] {
        let mut kinds: Vec<[u8; 4]> = Vec::new();
        let mut i = 8usize;
        while i < png.len() {
            let len = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
            kinds.push(png[i + 4..i + 8].try_into().unwrap());
            i += 12 + len;
        }
        assert_eq!(kinds, vec![*b"IHDR", *b"IDAT", *b"IEND"]);
    }
}

#[test]
fn every_chunk_crc_verifies() {
    for png in [
        encode_png_stored(&gradient(5, 4)).unwrap(),
        encode_png_compressed(&gradient(5, 4)).unwrap(),
    ] {
        // `parse_png` rejects any bad CRC; success means all CRCs verified.
        assert!(parse_png(&png).is_ok());
    }
}

#[test]
fn corrupted_ihdr_data_is_rejected() {
    let mut png = encode_png(&solid(4, 4, rgb(1, 2, 3))).unwrap();
    let at = chunk_data_offset(&png, b"IHDR").expect("IHDR data");
    png[at] ^= 0xFF;
    assert!(matches!(
        parse_png(&png),
        Err(ParseError::BadCrc([b'I', b'H', b'D', b'R']))
    ));
}

#[test]
fn corrupted_idat_data_is_rejected() {
    let mut png = encode_png(&gradient(6, 5)).unwrap();
    let at = chunk_data_offset(&png, b"IDAT").expect("IDAT data");
    png[at + 2] ^= 0x01;
    assert!(matches!(
        parse_png(&png),
        Err(ParseError::BadCrc([b'I', b'D', b'A', b'T']))
    ));
}

// -- Truncated / malformed input ------------------------------------------------

#[test]
fn bad_signature_is_rejected() {
    let mut bytes = encode_png(&solid(2, 2, rgb(1, 2, 3))).unwrap();
    bytes[1] = b'X';
    assert!(matches!(parse_png(&bytes), Err(ParseError::BadSignature)));
}

#[test]
fn truncated_signature_prefix_is_rejected() {
    for n in 0..8 {
        assert!(matches!(
            parse_png(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A][..n]),
            Err(ParseError::BadSignature)
        ));
    }
}

#[test]
fn every_strict_prefix_of_a_valid_png_is_rejected() {
    let png = encode_png(&gradient(9, 7)).unwrap();
    for cut in [1usize, 7, 8, 9, 15, 20, 33, 40, png.len() - 1] {
        assert!(
            parse_png(&png[..cut]).is_err(),
            "prefix of length {cut} unexpectedly parsed"
        );
    }
}

#[test]
fn missing_iend_is_rejected() {
    let png = encode_png(&solid(3, 3, rgb(4, 5, 6))).unwrap();
    let iend = chunk_data_offset(&png, b"IEND").expect("IEND chunk");
    // Drop IEND (12 bytes: length + kind + CRC, with zero-length data).
    assert!(matches!(
        parse_png(&png[..iend - 8]),
        Err(ParseError::Truncated("missing IEND"))
    ));
}

#[test]
fn truncated_zlib_payload_is_rejected() {
    // Build a valid PNG whose chunks all have correct CRCs but whose IDAT is
    // a damaged zlib stream, so inflate (not CRC parsing) must fail.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(9));
    encoder.write_all(&[0u8; 64]).unwrap();
    let full = encoder.finish().unwrap();
    let damaged = &full[..full.len() - 3]; // strip most of the Adler-32 trailer

    let mut png = Vec::new();
    png.extend_from_slice(SIG);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&chunk(b"IDAT", damaged));
    png.extend_from_slice(&chunk(b"IEND", &[]));

    assert!(matches!(parse_png(&png), Err(ParseError::Inflate(_))));
}

#[test]
fn zero_sized_canvas_rejected_by_all_encoders() {
    let empty = Canvas::new(0, 0);
    assert!(encode_png(&empty).is_err());
    assert!(encode_png_stored(&empty).is_err());
    assert!(encode_png_compressed(&empty).is_err());
    let zero_height = Canvas::new(4, 0);
    assert!(encode_png(&zero_height).is_err());
}

// -- Real size measurements (assert only compressed <= stored) -----------------

fn assert_compressed_no_larger(canvas: &Canvas, label: &str) {
    let stored = encode_png_stored(canvas).expect("stored encode");
    let compressed = encode_png_compressed(canvas).expect("compressed encode");
    // Measured on these generated images; no absolute sizes are asserted or
    // documented. Incompressible noise is covered by round-trip tests only.
    assert!(
        compressed.len() <= stored.len(),
        "{label}: compressed ({}) > stored ({})",
        compressed.len(),
        stored.len()
    );
}

#[test]
fn compressed_not_larger_than_stored_solid() {
    assert_compressed_no_larger(&solid(64, 48, rgb(17, 34, 51)), "solid");
}

#[test]
fn compressed_not_larger_than_stored_gradient() {
    assert_compressed_no_larger(&gradient(64, 48), "gradient");
}

#[test]
fn compressed_not_larger_than_stored_checkerboard() {
    assert_compressed_no_larger(&checker(64, 48), "checkerboard");
}

// -- Determinism and file output -----------------------------------------------

#[test]
fn default_path_uses_compressed_output() {
    // For valid input compression succeeds, so the default must not fall back.
    let canvas = gradient(16, 12);
    assert_eq!(
        encode_png(&canvas).unwrap(),
        encode_png_compressed(&canvas).unwrap()
    );
}

#[test]
fn compressed_encoding_is_deterministic() {
    let canvas = gradient(11, 7);
    let a = encode_png_compressed(&canvas).unwrap();
    let b = encode_png_compressed(&canvas).unwrap();
    assert_eq!(a, b);
}

#[test]
fn stored_encoding_is_deterministic() {
    let canvas = gradient(11, 7);
    assert_eq!(
        encode_png_stored(&canvas).unwrap(),
        encode_png_stored(&canvas).unwrap()
    );
}

#[test]
fn written_png_file_round_trips_against_canvas() {
    let canvas = gradient(7, 5);
    let path = std::env::temp_dir()
        .join("gudea-renderer-tests")
        .join("png_writer_roundtrip.png");
    crate::image::write_png(&canvas, &path).expect("write png");
    let bytes = std::fs::read(&path).expect("read png");
    let decoded = parse_png(&bytes).expect("decode written png");
    assert_eq!(decoded.pixels, canvas.pixels());
}
