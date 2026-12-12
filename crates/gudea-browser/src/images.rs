//! `<img>` source resolution for the render pipeline.
//!
//! Only two source forms are supported (no network, ever):
//! * `data:image/png;base64,...` and `data:image/jpeg;base64,...` — decoded
//!   with the first-party base64 decoder below, then handed to
//!   `gudea_renderer::decode_image`.
//! * A relative local file path — resolved against the input document's
//!   directory and read from disk.
//!
//! Anything else (http(s), `//host/...`, other `data:` media types, missing
//! files, undecodable bytes, malformed base64) inserts a documented broken
//! entry into the [`ImageCache`] so layout produces a placeholder box. This
//! module never panics on hostile input and never performs I/O over a network.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gudea_dom::Document;
use gudea_layout::{CachedImage, ImageCache, ImageSize};
use gudea_renderer::decode_image;

/// A first-party base64 decoder error (no crate, no unsafe).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base64Error {
    /// A byte outside the standard base64 alphabet (whitespace is ignored).
    InvalidByte(u8),
    /// `=` appeared somewhere other than the final quantum.
    MisplacedPadding,
    /// A quantum had only one data character before `=`/end.
    Truncated,
}

impl std::fmt::Display for Base64Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Base64Error::InvalidByte(b) => write!(f, "invalid base64 byte 0x{b:02X}"),
            Base64Error::MisplacedPadding => f.write_str("misplaced base64 padding"),
            Base64Error::Truncated => f.write_str("truncated base64 input"),
        }
    }
}

impl std::error::Error for Base64Error {}

fn sextet(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decodes standard base64 (RFC 4648), ignoring ASCII whitespace and
/// accepting both padded (`TQ==`) and unpadded (`TQ`) final quanta.
/// Rejects invalid bytes, misplaced padding and one-character quanta.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, Base64Error> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !matches!(*b, b' ' | b'\t' | b'\r' | b'\n'))
        .collect();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut quantum: Vec<u8> = Vec::with_capacity(4);
    let mut seen_padding = false;
    for &b in &bytes {
        if seen_padding {
            return Err(Base64Error::MisplacedPadding);
        }
        if b == b'=' {
            quantum.push(b'=');
            continue;
        }
        let _ = sextet(b).ok_or(Base64Error::InvalidByte(b))?;
        // Keep raw ASCII in the quantum; `emit_quantum` decodes once.
        quantum.push(b);
        if quantum.len() == 4 {
            seen_padding = quantum.contains(&b'=');
            emit_quantum(&quantum, &mut out)?;
            quantum.clear();
        }
    }
    if !quantum.is_empty() {
        emit_quantum(&quantum, &mut out)?;
    }
    Ok(out)
}

fn emit_quantum(q: &[u8], out: &mut Vec<u8>) -> Result<(), Base64Error> {
    let val = |b: u8| sextet(b).ok_or(Base64Error::InvalidByte(b));
    if q.len() < 2 {
        return Err(Base64Error::Truncated);
    }
    // A '=' is only legal in the final quantum's last one or two positions.
    let padding = q.iter().filter(|&&b| b == b'=').count();
    let data_len = q.len() - padding;
    if q.iter().take(data_len).any(|&b| b == b'=') {
        return Err(Base64Error::MisplacedPadding);
    }
    if padding == 1 && !(q.last() == Some(&b'=') && q.len() == 4) {
        return Err(Base64Error::MisplacedPadding);
    }
    if padding == 2 && !(q.len() == 4 && q[2] == b'=' && q[3] == b'=') {
        return Err(Base64Error::MisplacedPadding);
    }
    if padding > 2 || data_len < 1 || (q.len() < 4 && padding > 0) {
        return Err(Base64Error::Truncated);
    }
    let a = val(q[0])?;
    match data_len {
        1 => out.push(a << 2),
        2 => {
            let b = val(q[1])?;
            out.push((a << 2) | (b >> 4));
            // Two data chars encode one byte; only an unpadded three-char
            // quantum (two data + one high-bit carrier) encodes two bytes.
            if q.len() == 3 {
                out.push((b << 4) & 0xF0);
            }
        }
        3 => {
            let b = val(q[1])?;
            let c = val(q[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        }
        4 => {
            let b = val(q[1])?;
            let c = val(q[2])?;
            let d = val(q[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
        _ => return Err(Base64Error::Truncated),
    }
    Ok(())
}

/// Why an `<img src>` could not be turned into pixels.
#[derive(Debug)]
pub enum ImageSourceError {
    MissingSrc,
    NetworkUnsupported,
    UnsupportedDataUrl,
    MalformedBase64(Base64Error),
    Io(std::io::Error),
    Decode(gudea_renderer::ImageError),
}

impl std::fmt::Display for ImageSourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageSourceError::MissingSrc => f.write_str("missing src"),
            ImageSourceError::NetworkUnsupported => f.write_str("network images are not supported"),
            ImageSourceError::UnsupportedDataUrl => f.write_str("unsupported data URL"),
            ImageSourceError::MalformedBase64(e) => write!(f, "malformed base64: {e}"),
            ImageSourceError::Io(e) => write!(f, "file read failed: {e}"),
            ImageSourceError::Decode(e) => write!(f, "decode failed: {e}"),
        }
    }
}

/// Resolves a source string to raw image bytes without any network access.
pub fn resolve_src(src: &str, base_dir: Option<&Path>) -> Result<Vec<u8>, ImageSourceError> {
    let src = src.trim();
    if src.is_empty() {
        return Err(ImageSourceError::MissingSrc);
    }
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("data:") {
        for (prefix, _) in [
            ("data:image/png;base64,", 0),
            ("data:image/jpeg;base64,", 0),
            ("data:image/jpg;base64,", 0),
        ] {
            if lower.starts_with(prefix) {
                let payload = &src[prefix.len()..];
                return base64_decode(payload).map_err(ImageSourceError::MalformedBase64);
            }
        }
        return Err(ImageSourceError::UnsupportedDataUrl);
    }
    if lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("//") {
        return Err(ImageSourceError::NetworkUnsupported);
    }
    let path = PathBuf::from(src);
    let path = match base_dir {
        Some(dir) if !path.is_absolute() => dir.join(path),
        _ => path,
    };
    std::fs::read(&path).map_err(ImageSourceError::Io)
}

/// Decodes a source string to an intrinsic size plus an opaque pixel handle.
pub fn load_image(
    src: &str,
    base_dir: Option<&Path>,
) -> Result<(ImageSize, Arc<dyn std::any::Any + Send + Sync>), ImageSourceError> {
    let bytes = resolve_src(src, base_dir)?;
    let decoded = decode_image(&bytes).map_err(ImageSourceError::Decode)?;
    let size = ImageSize::new(decoded.width, decoded.height);
    // Store the Arc as the dynamic value: the renderer downcasts the opaque
    // handle to `Arc<RgbaImage>` so display lists share one pixel buffer.
    let handle: gudea_layout::ImageHandle = Arc::new(decoded.into_image());
    Ok((size, handle))
}

/// Rasterizes every `<canvas>` that has a 2d context into the image cache
/// under gudea-layout's synthetic per-node key, so layout produces a
/// replaced box at the canvas's intrinsic size and the renderer blits the
/// bitmap. Canvases without a context get a handle-less entry at their
/// attribute/default size (painted transparent, never a placeholder);
/// canvases whose backing store exceeds the rasterizer's pixel cap fall
/// back to the same handle-less entry. Must run **after** page scripts
/// (the recording lives in the webapi runtime that executed them); the
/// render pipeline calls it between script execution and layout.
pub fn collect_canvases(runtime: &gudea_webapi::Runtime, doc: &Document, cache: &mut ImageCache) {
    use gudea_renderer::RgbaImage;
    for id in doc.walk(doc.root()) {
        if !doc
            .tag_name(id)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("canvas"))
        {
            continue;
        }
        let key = gudea_layout::canvas_cache_key(id);
        // Intrinsic size mirrors layout's own fallback (attr or 300×150).
        let dim = |attr: &str, default: u32| -> u32 {
            doc.attribute(id, attr)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .map(|v| if v > 0 { v as u32 } else { 0 })
                .unwrap_or(default)
        };
        let fallback = CachedImage {
            size: ImageSize::new(dim("width", 300), dim("height", 150)),
            handle: None,
            broken: false,
        };
        match runtime.canvas_rgba_for_test(id) {
            Some((w, h, rgba)) if w > 0 && h > 0 => match RgbaImage::from_raw(w, h, rgba) {
                Some(img) => {
                    let handle: gudea_layout::ImageHandle = Arc::new(Arc::new(img));
                    cache.insert(key, CachedImage::decoded(ImageSize::new(w, h), handle));
                }
                None => cache.insert(key, fallback),
            },
            _ => cache.insert(key, fallback),
        }
    }
}

/// Walks the DOM in document order and fills an [`ImageCache`] with every
/// `<img src>` found. Broken/unsupported sources are inserted as documented
/// placeholder entries (intrinsic size [`BROKEN_IMAGE_SIZE`], no handle).
/// The cache's documented LRU cap bounds the number of distinct sources kept.
pub fn collect_images(doc: &Document, base_dir: Option<&Path>) -> ImageCache {
    let mut cache = ImageCache::new();
    for id in doc.walk(doc.root()) {
        if !doc
            .tag_name(id)
            .is_some_and(|tag| tag.eq_ignore_ascii_case("img"))
        {
            continue;
        }
        let src = doc.attribute(id, "src").unwrap_or("").to_string();
        // Normalize the empty-src case to the empty key; layout does the same.
        match load_image(&src, base_dir) {
            Ok((size, handle)) => {
                cache.insert(src, CachedImage::decoded(size, handle));
            }
            Err(_) => {
                cache.insert(src, CachedImage::broken());
            }
        }
    }
    cache
}
