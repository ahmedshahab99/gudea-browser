//! Image decoding (PNG/JPEG/GIF/WebP), image output (PPM (P6) and PNG
//! writers), plus the `render_to_file` convenience for the future CLI.
//!
//! Decoding uses the approved `image` crate with decode-only features
//! (`png`, `jpeg`, `gif`, `webp`; no default features). Output writers remain
//! hand-written and std-only (see below).
//!
//! * **PPM (P6)** — binary Netpbm. PPM has no alpha channel, so the stored
//!   bytes are the straight (non-premultiplied) RGB channels and alpha is
//!   dropped; document this whenever PPM output feeds a consumer that
//!   cares. [`encode_ppm`] produces the file bytes, [`write_ppm`] writes
//!   them.
//! * **PNG** — RGBA (colour type 6, 8-bit), written by hand: signature,
//!   `IHDR`, one `IDAT` zlib stream, `IEND`. Every chunk CRC is a
//!   hand-written CRC-32 (IEEE, reflected `0xEDB88320`). Filter type 0
//!   (None) is used for every scanline. [`encode_png_compressed`] uses the
//!   approved `flate2` crate at a fixed, deterministic compression level;
//!   the default [`encode_png`] tries that path and falls back to
//!   [`encode_png_stored`] (a std-only zlib stream of uncompressed DEFLATE
//!   blocks) if compression fails. Stored output is fully standards-compliant
//!   — every PNG decoder accepts it — it is just larger.
//!
//! **Implemented and tested** (see `src/tests/`): PPM encode/write, PNG
//! encode/write (compressed with a stored fallback) with verified chunk CRCs
//! and a test-side **real decoder** (chunk walk + CRC check + zlib inflate +
//! unfilter) that asserts round-trip pixel equality against the source
//! canvas, `render_to_file` dispatch by extension (`ppm`/`pnm` → PPM,
//! `png` → PNG, anything else → `InvalidInput`), format sniffing + decoding
//! of PNG/JPEG/GIF/WebP bytes to straight RGBA8, and the deterministic
//! broken-image placeholder generator.
//! **Planned**: filtering heuristics (filter 0 only today), colour
//! management, animated GIF/WebP (first frame only is decoded today).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use gudea_engine::style::Color;

use crate::display_list::DisplayList;
use crate::raster::{Canvas, Rasterizer};

/// The straight-alpha RGBA8 pixel buffer used by [`DisplayCommand::DrawImage`].
///
/// This is the `image` crate's `RgbaImage`, re-exported so callers never need
/// to depend on `image` themselves.
///
/// [`DisplayCommand::DrawImage`]: crate::DisplayCommand::DrawImage
pub type RgbaImage = image::RgbaImage;

/// A decoded image: intrinsic dimensions in pixels plus the RGBA8 pixels,
/// shared behind an [`Arc`] so display lists are cheap to clone.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedImage {
    /// Intrinsic width in pixels.
    pub width: u32,
    /// Intrinsic height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA pixels, `width * height * 4` bytes, row-major.
    pub pixels: Arc<RgbaImage>,
}

impl DecodedImage {
    /// The shared pixel buffer, ready to be attached to a draw command.
    pub fn image(&self) -> Arc<RgbaImage> {
        Arc::clone(&self.pixels)
    }

    /// Consumes this value and returns the shared pixel buffer.
    pub fn into_image(self) -> Arc<RgbaImage> {
        self.pixels
    }
}

/// Why decoding an image failed. Never panics: every failure is data.
#[derive(Debug)]
pub enum ImageError {
    /// The byte slice was empty, so no format could be sniffed.
    Empty,
    /// The `image` crate rejected the bytes or an unsupported format.
    Decode(image::ImageError),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageError::Empty => f.write_str("gudea-renderer: empty image data"),
            ImageError::Decode(e) => write!(f, "gudea-renderer: image decode failed: {e}"),
        }
    }
}

impl std::error::Error for ImageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImageError::Decode(e) => Some(e),
            ImageError::Empty => None,
        }
    }
}

/// Decodes image bytes to straight RGBA8, sniffing the format from the magic
/// bytes. PNG, JPEG, GIF and WebP are supported (the `image` crate's decode
/// features enabled for this crate); other formats return
/// [`ImageError::Decode`]. For animated formats only the first frame is used.
pub fn decode_image(bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    if bytes.is_empty() {
        return Err(ImageError::Empty);
    }
    let decoded = image::load_from_memory(bytes).map_err(ImageError::Decode)?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(DecodedImage {
        width,
        height,
        pixels: Arc::new(rgba),
    })
}

/// A deterministic broken-image placeholder: a light-gray field with a red
/// diagonal cross and a 1-pixel red frame. Generated at the exact destination
/// size so the rasterizer's sampling is trivial. This is the documented
/// placeholder used when an `<img>` cannot be resolved or decoded.
pub fn placeholder_image(width: u32, height: u32) -> Arc<RgbaImage> {
    let w = width.max(1);
    let h = height.max(1);
    let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([224, 224, 224, 255]));
    for y in 0..h {
        for x in 0..w {
            let border = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            let diag = (x as i64 * h as i64 - y as i64 * w as i64).abs() <= w as i64
                || (x as i64 * h as i64 + y as i64 * w as i64 - w as i64 * h as i64).abs()
                    <= w as i64;
            if border || (w > 3 && h > 3 && diag) {
                img.put_pixel(x, y, image::Rgba([176, 32, 32, 255]));
            }
        }
    }
    Arc::new(img)
}

/// Renders `list` at `width` × `height` onto a canvas; `background` (when
/// `Some`) is applied first as an opaque clear.
pub fn render_to_canvas(
    list: &DisplayList,
    width: usize,
    height: usize,
    background: Option<Color>,
) -> Canvas {
    let mut rasterizer = match background {
        Some(color) => Rasterizer::with_background(width, height, color),
        None => Rasterizer::new(width, height),
    };
    rasterizer.execute(list);
    rasterizer.into_canvas()
}

/// Renders `list` and writes it to `path`; the format is chosen by file
/// extension (case-insensitive): `ppm`/`pnm` → PPM P6, `png` → PNG.
/// Any other extension returns `io::ErrorKind::InvalidInput`.
pub fn render_to_file(
    list: &DisplayList,
    width: usize,
    height: usize,
    background: Option<Color>,
    path: &Path,
) -> io::Result<()> {
    let canvas = render_to_canvas(list, width, height, background);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "ppm" | "pnm" => write_ppm(&canvas, path),
        "png" => write_png(&canvas, path),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "gudea-renderer: unsupported image extension (use .ppm or .png)",
        )),
    }
}

/// The PPM (P6) file bytes for `canvas` (alpha dropped, see module docs).
pub fn encode_ppm(canvas: &Canvas) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + canvas.width() * canvas.height() * 3);
    write!(
        &mut out,
        "P6\n{} {}\n255\n",
        canvas.width(),
        canvas.height()
    )
    .unwrap();
    for px in canvas.pixels().as_chunks::<4>().0 {
        out.push(px[0]);
        out.push(px[1]);
        out.push(px[2]);
    }
    out
}

/// Writes `canvas` as a PPM (P6) file.
pub fn write_ppm(canvas: &Canvas, path: &Path) -> io::Result<()> {
    write_bytes(path, &encode_ppm(canvas))
}

/// Fixed, deterministic zlib compression level for PNG IDAT. A constant
/// level (rather than an input-dependent heuristic) keeps output
/// reproducible, and the `flate2` dependency is built with only its pure-Rust
/// backend so no runtime backend selection is involved.
const PNG_ZLIB_LEVEL: u32 = 9;

/// Rejects canvases PNG cannot represent (zero-sized dimensions).
fn validate_png_canvas(canvas: &Canvas) -> io::Result<()> {
    if canvas.width() == 0 || canvas.height() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "gudea-renderer: PNG requires non-zero dimensions",
        ));
    }
    Ok(())
}

/// Signature + IHDR: width, height, bit depth 8, colour type 6 (RGBA),
/// compression 0, filter 0, interlace 0.
fn png_header(out: &mut Vec<u8>, canvas: &Canvas) {
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(canvas.width() as u32).to_be_bytes());
    ihdr.extend_from_slice(&(canvas.height() as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
}

/// Raw scanlines shared by both encoders: filter byte 0 (None) followed by
/// each straight-RGBA row, row-major.
fn png_raw_scanlines(canvas: &Canvas) -> Vec<u8> {
    let w = canvas.width();
    let mut raw = Vec::with_capacity(canvas.height() * (1 + w * 4));
    for row in canvas.pixels().chunks_exact(w * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    raw
}

/// Appends the IDAT chunk and the IEND chunk (both CRCs hand-written).
fn png_finish(out: &mut Vec<u8>, idat: &[u8]) {
    out.extend_from_slice(&png_chunk(b"IDAT", idat));
    out.extend_from_slice(&png_chunk(b"IEND", &[]));
}

/// The PNG file bytes for `canvas` using real zlib/DEFLATE compression from
/// the approved `flate2` crate at a fixed, deterministic level. Every
/// scanline uses filter type 0 (None). Returns an `io::Error` if compression
/// fails; most callers should prefer [`encode_png`], which falls back to
/// [`encode_png_stored`] on any error.
pub fn encode_png_compressed(canvas: &Canvas) -> io::Result<Vec<u8>> {
    validate_png_canvas(canvas)?;
    let raw = png_raw_scanlines(canvas);
    let mut out = Vec::new();
    png_header(&mut out, canvas);

    // Flate2's ZlibEncoder emits a complete RFC 1950 stream (header +
    // DEFLATE payload + Adler-32 trailer) — exactly what PNG IDAT requires.
    let mut encoder =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(PNG_ZLIB_LEVEL));
    encoder.write_all(&raw)?;
    let idat = encoder.finish()?;
    png_finish(&mut out, &idat);
    Ok(out)
}

/// The PNG file bytes for `canvas` using a std-only zlib stream of
/// **stored** (uncompressed) DEFLATE blocks. Always valid, never compressed.
/// Kept as the dependency-free fallback for [`encode_png`] and for callers
/// that need trivially decodable, byte-stable output.
pub fn encode_png_stored(canvas: &Canvas) -> io::Result<Vec<u8>> {
    validate_png_canvas(canvas)?;
    let raw = png_raw_scanlines(canvas);
    let mut out = Vec::new();
    png_header(&mut out, canvas);
    png_finish(&mut out, &zlib_store(&raw));
    Ok(out)
}

/// The PNG file bytes for `canvas` (see module docs for the exact
/// encoding). Zero-sized canvases are rejected (PNG requires non-zero
/// dimensions). Compression is attempted first at a fixed deterministic
/// level; if it fails for any reason, the stored-DEFLATE path is used.
pub fn encode_png(canvas: &Canvas) -> io::Result<Vec<u8>> {
    encode_png_compressed(canvas).or_else(|_| encode_png_stored(canvas))
}

/// Writes `canvas` as a PNG file.
pub fn write_png(canvas: &Canvas, path: &Path) -> io::Result<()> {
    write_bytes(path, &encode_png(canvas)?)
}

fn write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let mut file = BufWriter::new(File::create(path)?);
    file.write_all(bytes)?;
    file.flush()
}

/// One PNG chunk: length (BE u32), kind, data, CRC-32 of kind + data.
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

/// A zlib stream wrapping `raw` in stored (BTYPE=00) deflate blocks —
/// no compression, fully valid per RFC 1950/1951.
fn zlib_store(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    out.push(0x78); // CMF: deflate, 32K window
    out.push(0x01); // FLG: no dict, check bits valid (0x7801 % 31 == 0)
    if raw.is_empty() {
        out.push(0x01); // one empty final stored block
        out.extend_from_slice(&[0x00, 0x00, 0xFF, 0xFF]);
    } else {
        for (i, block) in raw.chunks(65535).enumerate() {
            let last = (i + 1) * 65535 >= raw.len();
            out.push(if last { 0x01 } else { 0x00 }); // BFINAL + BTYPE=00
            let len = block.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(block);
        }
    }
    out.extend_from_slice(&adler32(raw).to_be_bytes());
    out
}

/// CRC-32 (ISO-HDLC / PNG polynomial, reflected `0xEDB88320`).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Adler-32 checksum (RFC 1950).
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}
