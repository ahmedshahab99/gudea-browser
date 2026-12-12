//! End-to-end pipeline tests for `gudea render`: HTML file in, image file
//! out. Everything runs against real files in a real temp directory, and
//! the assertions re-parse the written bytes (PNG signature + IHDR chunk,
//! PPM header + pixel scan) — no mocked results.

use std::fs;
use std::path::PathBuf;

use gudea_browser::{render_html_file, RenderError};

/// The shared workspace fixture (`tests/fixtures/sample.html` at the
/// workspace root), located via the manifest dir so the test is independent
/// of the process working directory.
fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("sample.html")
}

/// A unique per-test scratch directory under the system temp dir.
fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gudea-browser-pipeline-{}-{test}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Asserts the 8-byte PNG signature and returns the (width, height) from
/// the IHDR chunk.
fn png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert!(
        bytes.len() >= 24,
        "PNG too short for a signature and IHDR: {} bytes",
        bytes.len()
    );
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "missing 8-byte PNG signature"
    );
    assert_eq!(&bytes[12..16], b"IHDR", "first chunk must be IHDR");
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (width, height)
}

/// Parses a PPM P6 file (`P6\n<w> <h>\n255\n` + RGB data) into its
/// dimensions and pixel bytes.
fn parse_ppm(bytes: &[u8]) -> (usize, usize, &[u8]) {
    let mut header: Vec<&[u8]> = Vec::new();
    let mut start = 0usize;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            header.push(&bytes[start..i]);
            start = i + 1;
            if header.len() == 3 {
                break;
            }
        }
    }
    assert_eq!(header.len(), 3, "PPM header must have three lines");
    assert_eq!(header[0], b"P6", "PPM magic");
    assert_eq!(header[2], b"255", "PPM max value");
    let mut dims = std::str::from_utf8(header[1]).unwrap().split_whitespace();
    let width: usize = dims.next().unwrap().parse().unwrap();
    let height: usize = dims.next().unwrap().parse().unwrap();
    let pixels = &bytes[start..];
    assert_eq!(pixels.len(), width * height * 3, "PPM pixel data size");
    (width, height, pixels)
}

#[test]
fn render_sample_html_to_png() {
    let dir = temp_dir("png");
    let out = dir.join("sample.png");
    let width = 640u32;

    let summary = render_html_file(&fixture_path(), &out, width).expect("render to png");

    let bytes = fs::read(&out).expect("read png");
    assert!(
        bytes.len() > 1024,
        "PNG should exceed 1KB, got {}",
        bytes.len()
    );

    let (png_w, png_h) = png_dimensions(&bytes);
    assert_eq!(png_w, width, "IHDR width must be the viewport width");
    assert!(png_h > 0, "IHDR height must be nonzero");

    // The summary must report the same real numbers as the file on disk.
    assert_eq!(summary.output_bytes, bytes.len() as u64);
    assert_eq!(summary.image_width, png_w);
    assert_eq!(summary.image_height, png_h);
    assert_eq!(summary.viewport_width, width);
    assert!(summary.elements > 0, "some elements must be laid out");
    assert!(summary.content_height > 0, "content must have height");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn render_sample_html_to_ppm_has_non_white_pixels() {
    let dir = temp_dir("ppm");
    let out = dir.join("sample.ppm");
    let width = 640u32;

    let summary = render_html_file(&fixture_path(), &out, width).expect("render to ppm");

    let bytes = fs::read(&out).expect("read ppm");
    let (ppm_w, ppm_h, pixels) = parse_ppm(&bytes);
    assert_eq!(ppm_w as u32, width, "PPM width must be the viewport width");
    assert_eq!(ppm_h, summary.image_height as usize);
    assert!(ppm_h > 0, "PPM height must be nonzero");

    // Simplest real check that content was painted: at least one pixel
    // differs from the opaque white background.
    let non_white = pixels
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|px| px[0] != 255 || px[1] != 255 || px[2] != 255)
        .count();
    assert!(
        non_white > 0,
        "expected at least one non-white pixel in the rendered page"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn render_uses_the_requested_width() {
    let dir = temp_dir("width");
    let out = dir.join("narrow.ppm");
    render_html_file(&fixture_path(), &out, 320).expect("render at 320px");
    let bytes = fs::read(&out).expect("read ppm");
    let (ppm_w, ppm_h, _) = parse_ppm(&bytes);
    assert_eq!(ppm_w, 320, "--width must set the viewport/image width");
    assert!(ppm_h > 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unknown_output_extension_is_rejected() {
    let dir = temp_dir("badext");
    let out = dir.join("sample.bmp");
    let err = render_html_file(&fixture_path(), &out, 640).unwrap_err();
    assert!(
        matches!(err, RenderError::UnsupportedExtension { .. }),
        "expected UnsupportedExtension, got {err:?}"
    );
    assert!(err.message().contains("use .png or .ppm"));
    assert!(!out.exists(), "no file may be written on error");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_input_file_is_reported() {
    let dir = temp_dir("missing");
    let input = dir.join("does-not-exist.html");
    let out = dir.join("out.png");
    let err = render_html_file(&input, &out, 640).unwrap_err();
    assert!(
        matches!(err, RenderError::ReadInput { .. }),
        "expected ReadInput, got {err:?}"
    );
    assert!(err.message().contains("cannot read"));
    assert!(!out.exists(), "no file may be written on error");
    let _ = fs::remove_dir_all(&dir);
}
