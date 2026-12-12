//! End-to-end `<img>` tests: first-party base64, data URLs, local files,
//! broken/unsupported sources and the documented placeholder behavior.
//! PNG fixtures are generated in memory with gudea-renderer's PNG writer.

use std::fs;
use std::path::PathBuf;

use gudea_browser::{
    base64_decode, collect_images, render_html_source, resolve_src, Base64Error, ImageSourceError,
};
use gudea_renderer::image::encode_png;
use gudea_renderer::{Canvas, Color};

const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Test-side standard base64 encoder (the decoder under test is first-party
/// in gudea-browser; this encoder is deliberately independent).
fn b64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let a = chunk[0];
        let b = *chunk.get(1).unwrap_or(&0);
        let c = *chunk.get(2).unwrap_or(&0);
        out.push(T[(a >> 2) as usize] as char);
        out.push(T[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn png(color: Color) -> Vec<u8> {
    let mut canvas = Canvas::new(4, 4);
    canvas.clear(color);
    encode_png(&canvas).expect("encode png fixture")
}

fn green() -> Color {
    Color {
        r: 0,
        g: 200,
        b: 0,
        a: 255,
    }
}

fn temp_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gudea-browser-images-{}-{test}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn has_color(page: &gudea_browser::RenderedPage, c: Color) -> bool {
    page.canvas
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] == c.r && p[1] == c.g && p[2] == c.b && p[3] == c.a)
}

#[test]
fn base64_decodes_standard_vectors() {
    assert_eq!(base64_decode("").unwrap(), b"");
    assert_eq!(base64_decode("TQ==").unwrap(), b"M");
    assert_eq!(base64_decode("TWE=").unwrap(), b"Ma");
    assert_eq!(base64_decode("TWFu").unwrap(), b"Man");
    assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
    assert_eq!(base64_decode("/w==").unwrap(), &[0xFF]);
}

#[test]
fn base64_ignores_whitespace_and_accepts_unpadded_tail() {
    assert_eq!(base64_decode("T\n Q = \t=").unwrap(), b"M");
    assert_eq!(base64_decode("TQ").unwrap(), b"M");
    assert_eq!(base64_decode("TWE").unwrap(), b"Ma");
    assert_eq!(base64_decode("Zm9v YmFy").unwrap(), b"foobar");
}

#[test]
fn base64_rejects_malformed_input() {
    assert!(matches!(
        base64_decode("TQ=!"),
        Err(Base64Error::InvalidByte(b'!'))
    ));
    assert!(matches!(base64_decode("T"), Err(Base64Error::Truncated)));
    assert!(matches!(
        base64_decode("T=Q="),
        Err(Base64Error::MisplacedPadding)
    ));
    assert!(matches!(
        base64_decode("TQ==A"),
        Err(Base64Error::MisplacedPadding)
    ));
    assert!(matches!(base64_decode("===="), Err(Base64Error::Truncated)));
}

#[test]
fn resolve_src_never_uses_the_network() {
    assert!(matches!(
        resolve_src("https://example.com/a.png", None),
        Err(ImageSourceError::NetworkUnsupported)
    ));
    assert!(matches!(
        resolve_src("http://example.com/a.png", None),
        Err(ImageSourceError::NetworkUnsupported)
    ));
    assert!(matches!(
        resolve_src("//example.com/a.png", None),
        Err(ImageSourceError::NetworkUnsupported)
    ));
    assert!(matches!(
        resolve_src("", None),
        Err(ImageSourceError::MissingSrc)
    ));
}

#[test]
fn resolve_src_rejects_other_data_url_media_types() {
    assert!(matches!(
        resolve_src("data:image/gif;base64,R0lGODlh", None),
        Err(ImageSourceError::UnsupportedDataUrl)
    ));
    assert!(matches!(
        resolve_src("data:text/plain;base64,aGk=", None),
        Err(ImageSourceError::UnsupportedDataUrl)
    ));
}

#[test]
fn resolve_src_reads_local_files_only() {
    let dir = temp_dir("resolve");
    let path = dir.join("a.png");
    let bytes = png(green());
    fs::write(&path, &bytes).unwrap();
    assert_eq!(resolve_src("a.png", Some(&dir)).unwrap(), bytes);
    assert!(matches!(
        resolve_src("missing.png", Some(&dir)),
        Err(ImageSourceError::Io(_))
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn data_url_png_renders_decoded_pixels() {
    let url = format!("data:image/png;base64,{}", b64(&png(green())));
    let html = format!("<html><body><img src=\"{url}\" width=\"16\" height=\"16\"></body></html>");
    let page = render_html_source(&html, 100).expect("render data url");
    assert!(
        has_color(&page, green()),
        "decoded green pixels must appear"
    );
}

#[test]
fn jpeg_data_url_prefix_is_recognized() {
    // Invalid base64 under a recognized JPEG prefix must become a placeholder
    // (not be mistaken for an unsupported data URL or panic).
    let html = "<html><body><img src=\"data:image/jpeg;base64,@@@\" width=\"8\" height=\"8\"></body></html>";
    let page = render_html_source(html, 100).expect("render broken jpeg data url");
    assert!(!has_color(&page, green()));
    assert!(page.content_height > 0, "placeholder box has height");
}

#[test]
fn local_relative_file_renders_decoded_pixels() {
    let dir = temp_dir("local");
    fs::write(dir.join("pic.png"), png(green())).unwrap();
    let html = "<html><body><img src=\"pic.png\" width=\"16\" height=\"16\"></body></html>";
    fs::write(dir.join("index.html"), html).unwrap();
    let out = dir.join("out.ppm");
    let summary = gudea_browser::render_html_file(&dir.join("index.html"), &out, 100)
        .expect("render local image");
    assert!(summary.content_height > 0);
    let bytes = fs::read(&out).expect("read ppm");
    // Skip the three header lines, then look for the exact green RGB triple.
    let mut start = 0;
    let mut lines = 0;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            start = i + 1;
            lines += 1;
            if lines == 3 {
                break;
            }
        }
    }
    let pixels = &bytes[start..];
    assert!(
        pixels.as_chunks::<3>().0.iter().any(|p| p == &[0, 200, 0]),
        "decoded local image pixels must appear in the PPM"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn broken_sources_never_panic_and_render_placeholders() {
    let sources = [
        "https://example.com/a.png",
        "data:image/png;base64,%%%",
        "missing-file.png",
        "",
    ];
    for src in sources {
        let html =
            format!("<html><body><img src=\"{src}\" width=\"12\" height=\"12\"></body></html>");
        let page = render_html_source(&html, 100)
            .unwrap_or_else(|e| panic!("render must survive {src:?}: {e}"));
        assert!(
            page.content_height > 0,
            "placeholder has height for {src:?}"
        );
    }
}

#[test]
fn collect_images_fills_cache_for_every_img() {
    let url = format!("data:image/png;base64,{}", b64(&png(green())));
    let html = format!(
        "<html><body><img src=\"{url}\"><img src=\"http://example.com/x.png\"></body></html>"
    );
    let doc = gudea_html::parse(&html).document;
    let cache = collect_images(&doc, None);
    assert_eq!(cache.len(), 2, "one entry per <img> element");
    assert!(cache.get(&url).is_some_and(|c| !c.broken));
    assert!(cache
        .get("http://example.com/x.png")
        .is_some_and(|c| c.broken));
}

#[test]
fn script_painted_canvas_is_blitted_into_the_render() {
    // Inline script paints the canvas; the pipeline runs scripts before
    // layout, rasterizes the recording, and the renderer must blit it.
    let html = "<html><head><script>\
        var c = document.getElementsByTagName('canvas')[0];\
        </script></head><body>\
        <canvas id=\"cv\" width=\"20\" height=\"10\"></canvas>\
        <script>\
        var ctx = document.getElementById('cv').getContext('2d');\
        ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 20, 10);\
        </script></body></html>";
    let page = render_html_source(html, 100).expect("render canvas page");
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    assert!(
        has_color(&page, red),
        "script-painted canvas pixels must reach the page raster"
    );
}

#[test]
fn unpainted_canvas_stays_transparent_not_placeholder() {
    // A canvas with no context and no painting: the page must contain no
    // broken-image placeholder red-cross pixels — only the white page
    // background where the (transparent) canvas box sits.
    let html = "<html><body><canvas width=\"20\" height=\"10\"></canvas></body></html>";
    let page = render_html_source(html, 100).expect("render bare canvas");
    let placeholder_red = Color {
        r: 224,
        g: 224,
        b: 224,
        a: 255,
    };
    assert!(
        !has_color(&page, placeholder_red),
        "bare canvas must not paint the broken-image placeholder"
    );
    assert!(
        page.content_height >= 10,
        "canvas box still occupies its intrinsic height, got {}",
        page.content_height
    );
}

#[test]
fn explicit_size_changes_content_height() {
    let url = format!("data:image/png;base64,{}", b64(&png(green())));
    let small = render_html_source(
        &format!("<html><body><img src=\"{url}\" width=\"8\" height=\"8\"></body></html>"),
        100,
    )
    .unwrap();
    let large = render_html_source(
        &format!("<html><body><img src=\"{url}\" width=\"40\" height=\"40\"></body></html>"),
        100,
    )
    .unwrap();
    assert!(
        large.content_height > small.content_height,
        "attribute sizing must affect laid-out content height ({} vs {})",
        large.content_height,
        small.content_height
    );
}
