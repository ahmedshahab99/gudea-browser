//! Image output tests: checksum vectors, PPM bytes, PNG chunk structure
//! and a test-side re-parse of the stored-deflate IDAT payload (no decoder
//! needed — the encoding is verified byte by byte). The independent decoder
//! and round-trip tests live in `png_decode_tests`.

use std::path::PathBuf;

use gudea_engine::style::Color;

use crate::display_list::DisplayCommand;
use crate::image::{
    self, adler32, crc32, encode_png, encode_png_stored, encode_ppm, render_to_file,
};
use crate::raster::Canvas;
use gudea_layout::Rect;

use super::{rgb, rgba};

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join("gudea-renderer-tests").join(name)
}

/// Standard CRC-32 check vector ("123456789" → 0xCBF43926) plus empty.
#[test]
fn crc32_matches_reference_vectors() {
    assert_eq!(crc32(b"123456789"), 0xCBF43926);
    assert_eq!(crc32(b""), 0x0000_0000);
    assert_eq!(crc32(b"a"), 0xE8B7_BE43);
}

/// Adler-32 derived by hand from RFC 1950 (a = 1 + Σ bytes, b = Σ a).
#[test]
fn adler32_matches_reference_vectors() {
    assert_eq!(adler32(b""), 1);
    assert_eq!(adler32(b"a"), 0x0062_0062); // a=98, b=98
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
}

/// PPM P6: ASCII header then raw RGB (alpha dropped per the module docs).
#[test]
fn ppm_encoding_layout() {
    let mut canvas = Canvas::new(2, 1);
    canvas.set_pixel(0, 0, rgb(255, 0, 0));
    canvas.set_pixel(1, 0, rgba(0, 0, 255, 128));
    let bytes = encode_ppm(&canvas);
    assert_eq!(&bytes[..11], b"P6\n2 1\n255\n");
    assert_eq!(&bytes[11..], &[255, 0, 0, 0, 0, 255]);
}

/// write_ppm produces exactly the encoded bytes on disk.
#[test]
fn ppm_file_round_trip() {
    let mut canvas = Canvas::new(3, 2);
    canvas.clear(rgb(1, 2, 3));
    canvas.set_pixel(2, 1, rgb(9, 8, 7));
    let path = temp_path("round_trip.ppm");
    image::write_ppm(&canvas, &path).expect("write ppm");
    let on_disk = std::fs::read(&path).expect("read ppm");
    assert_eq!(on_disk, encode_ppm(&canvas));
    assert!(on_disk.len() > 3 * 2 * 3);
}

/// PNG structure: signature, IHDR, chunk CRCs, stored-deflate IDAT that
/// decodes back to the exact scanlines, Adler-32 trailer, IEND.
#[test]
fn png_structure_and_stored_deflate_round_trip() {
    let mut canvas = Canvas::new(2, 2);
    canvas.set_pixel(0, 0, rgb(255, 0, 0));
    canvas.set_pixel(1, 0, rgba(0, 255, 0, 128));
    canvas.set_pixel(0, 1, rgb(0, 0, 255));
    canvas.set_pixel(1, 1, rgb(255, 255, 255));
    let png = encode_png_stored(&canvas).expect("encode stored png");

    // Signature.
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    // Chunk walk with CRC verification.
    let mut i = 8usize;
    let mut kinds: Vec<[u8; 4]> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut ihdr: Vec<u8> = Vec::new();
    while i < png.len() {
        let len = u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]) as usize;
        let kind: [u8; 4] = png[i + 4..i + 8].try_into().expect("kind");
        let body = &png[i + 8..i + 8 + len];
        let stored_crc = u32::from_be_bytes([
            png[i + 8 + len],
            png[i + 9 + len],
            png[i + 10 + len],
            png[i + 11 + len],
        ]);
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(body);
        assert_eq!(crc32(&crc_input), stored_crc, "chunk CRC mismatch");
        kinds.push(kind);
        if &kind == b"IHDR" {
            ihdr = body.to_vec();
        }
        if &kind == b"IDAT" {
            idat.extend_from_slice(body);
        }
        i += 12 + len;
    }
    assert_eq!(kinds, vec![*b"IHDR", *b"IDAT", *b"IEND"]);
    assert_eq!(&ihdr[..8], &[0, 0, 0, 2, 0, 0, 0, 2], "2x2 IHDR dims");
    assert_eq!(&ihdr[8..], &[8, 6, 0, 0, 0], "8-bit RGBA, no interlace");

    // zlib stream: header, stored blocks, Adler-32 of the scanlines.
    assert_eq!(&idat[..2], &[0x78, 0x01], "zlib header");
    let mut raw = Vec::new();
    let mut p = 2usize;
    loop {
        let header = idat[p];
        assert_eq!((header >> 1) & 0b11, 0, "stored deflate block");
        let len = u16::from_le_bytes([idat[p + 1], idat[p + 2]]) as usize;
        let nlen = u16::from_le_bytes([idat[p + 3], idat[p + 4]]) as usize;
        assert_eq!(len ^ nlen, 0xFFFF, "NLEN is one's complement");
        p += 5;
        raw.extend_from_slice(&idat[p..p + len]);
        p += len;
        if header & 1 == 1 {
            break;
        }
    }
    let trailer = u32::from_be_bytes([idat[p], idat[p + 1], idat[p + 2], idat[p + 3]]);
    assert_eq!(p + 4, idat.len(), "no trailing garbage");
    assert_eq!(trailer, adler32(&raw), "zlib Adler-32 trailer");

    // Scanlines: filter byte 0 + RGBA rows.
    let expected: Vec<u8> = vec![
        0, 255, 0, 0, 255, 0, 255, 0, 128, //
        0, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    assert_eq!(raw, expected);
}

/// PNG rejects zero-sized canvases; render_to_file rejects unknown
/// extensions and writes both supported formats.
#[test]
fn render_to_file_dispatch_and_smoke() {
    let empty = Canvas::new(0, 0);
    assert!(encode_png(&empty).is_err(), "zero-size PNG rejected");

    let mut list = crate::display_list::DisplayList::new();
    list.push(DisplayCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 4.0, 4.0),
        color: rgb(10, 20, 30),
    });
    let bg: Option<Color> = Some(rgb(255, 255, 255));

    let bad = render_to_file(&list, 4, 4, bg, &temp_path("out.bmp"));
    assert_eq!(
        bad.expect_err("unknown extension").kind(),
        std::io::ErrorKind::InvalidInput
    );

    let ppm_path = temp_path("smoke.ppm");
    render_to_file(&list, 4, 4, bg, &ppm_path).expect("write ppm");
    let ppm_bytes = std::fs::read(&ppm_path).expect("read ppm");
    assert_eq!(&ppm_bytes[..2], b"P6");
    assert!(ppm_bytes.len() > 16);

    let png_path = temp_path("smoke.png");
    render_to_file(&list, 4, 4, bg, &png_path).expect("write png");
    let png_bytes = std::fs::read(&png_path).expect("read png");
    assert_eq!(png_bytes[..4], [0x89, b'P', b'N', b'G']);
    assert!(png_bytes.len() > 57, "signature + IHDR + IDAT + IEND");
}
