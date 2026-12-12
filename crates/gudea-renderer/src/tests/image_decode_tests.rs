//! Image decoding, image display commands and image rasterization tests.
//! All fixtures are generated in memory at test time (no checked-in binaries).

use std::io::Cursor;
use std::sync::Arc;

use gudea_engine::style::ComputedStyle;
use gudea_layout::{BoxKind, ImageBox, ImageSize, Rect};

use crate::display_list::{DisplayCommand, DisplayList, ImageFilter};
use crate::image::{
    decode_image, encode_png, placeholder_image, DecodedImage, ImageError, RgbaImage,
};
use crate::raster::Canvas;
use crate::DisplayListBuilder;

use super::{make_box, raster, rgb, rgba};

fn rgba_img(w: u32, h: u32, px: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, ::image::Rgba(px))
}

fn red() -> [u8; 4] {
    [255, 0, 0, 255]
}

/// Generate an encoded fixture with the `image` crate's encoders.
fn encode(img: &RgbaImage, format: ::image::ImageFormat) -> Vec<u8> {
    let dynamic = ::image::DynamicImage::ImageRgba8(img.clone());
    let mut bytes = Cursor::new(Vec::new());
    dynamic
        .write_to(&mut bytes, format)
        .expect("encode fixture");
    bytes.into_inner()
}

#[test]
fn decode_generated_png_fixture() {
    let mut canvas = Canvas::new(2, 2);
    canvas.set_pixel(0, 0, rgb(255, 0, 0));
    canvas.set_pixel(1, 0, rgba(0, 255, 0, 128));
    canvas.set_pixel(0, 1, rgb(0, 0, 255));
    canvas.set_pixel(1, 1, rgb(255, 255, 255));
    let bytes = encode_png(&canvas).expect("png fixture");

    let decoded = decode_image(&bytes).expect("decode png");
    assert_eq!((decoded.width, decoded.height), (2, 2));
    let img = decoded.image();
    assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(1, 0).0, [0, 255, 0, 128]);
    assert_eq!(img.get_pixel(0, 1).0, [0, 0, 255, 255]);
    assert_eq!(img.get_pixel(1, 1).0, [255, 255, 255, 255]);
}

#[test]
fn decode_generated_jpeg_gif_webp() {
    let img = rgba_img(3, 2, [10, 120, 200, 255]);
    for format in [
        ::image::ImageFormat::Jpeg,
        ::image::ImageFormat::Gif,
        ::image::ImageFormat::WebP,
    ] {
        let bytes = encode(&img, format);
        let decoded = decode_image(&bytes).unwrap_or_else(|e| panic!("decode {format:?}: {e}"));
        assert_eq!((decoded.width, decoded.height), (3, 2), "{format:?}");
        let p = decoded.image().get_pixel(1, 1).0;
        assert_eq!(p[3], 255, "{format:?} must be opaque");
    }
}

#[test]
fn decode_rejects_empty_and_garbage() {
    assert!(matches!(decode_image(&[]), Err(ImageError::Empty)));
    assert!(matches!(
        decode_image(b"not an image"),
        Err(ImageError::Decode(_))
    ));
    assert!(decode_image(&[0x89, b'P', b'N', b'G']).is_err());
}

#[test]
fn decoded_image_shares_pixels() {
    let decoded = DecodedImage {
        width: 1,
        height: 1,
        pixels: Arc::new(rgba_img(1, 1, red())),
    };
    let a = decoded.image();
    let b = decoded.clone().into_image();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(a.get_pixel(0, 0).0, red());
}

#[test]
fn placeholder_is_sized_deterministic_and_marked() {
    let a = placeholder_image(8, 6);
    let b = placeholder_image(8, 6);
    assert_eq!(a.dimensions(), (8, 6));
    assert_eq!(a.as_raw(), b.as_raw(), "placeholder is deterministic");
    assert_eq!(a.get_pixel(0, 0).0, [176, 32, 32, 255], "red frame");
    assert_eq!(a.get_pixel(7, 5).0, [176, 32, 32, 255]);
    // Zero dimensions are clamped so the rasterizer never divides by zero.
    assert_eq!(placeholder_image(0, 0).dimensions(), (1, 1));
}

fn image_box(pixels: Arc<RgbaImage>, w: u32, h: u32, broken: bool) -> ImageBox {
    ImageBox {
        src: "fixture".to_string(),
        intrinsic: ImageSize::new(w, h),
        attr_width: None,
        attr_height: None,
        // The dynamic value must be the Arc itself so the renderer can
        // downcast to `Arc<RgbaImage>` and share the same allocation.
        handle: Some(Arc::new(pixels)),
        broken,
    }
}

#[test]
fn builder_emits_draw_image_with_shared_handle() {
    let pixels: Arc<RgbaImage> = Arc::new(rgba_img(2, 2, red()));
    let mut b = make_box(
        BoxKind::Image,
        ComputedStyle::default(),
        Rect::new(1.0, 2.0, 16.0, 14.0),
    );
    b.image = Some(image_box(pixels.clone(), 2, 2, false));
    let list = DisplayListBuilder::build(&b);
    assert_eq!(list.len(), 1, "only the image command is emitted");
    match &list.commands()[0] {
        DisplayCommand::DrawImage {
            rect,
            image,
            opacity,
            filter,
        } => {
            assert_eq!(*rect, b.content_box);
            assert!(Arc::ptr_eq(image, &pixels));
            assert_eq!(*opacity, 1.0);
            assert_eq!(*filter, ImageFilter::Bilinear);
        }
        other => panic!("expected DrawImage, got {other:?}"),
    }
}

#[test]
fn builder_emits_draw_image_for_canvas_handle() {
    // A `<canvas>` box carries its bitmap under the layout synthetic key;
    // with a handle present it blits exactly like an `<img>`.
    let pixels: Arc<RgbaImage> = Arc::new(rgba_img(3, 2, [0, 200, 0, 255]));
    let mut b = make_box(
        BoxKind::Image,
        ComputedStyle::default(),
        Rect::new(0.0, 0.0, 3.0, 2.0),
    );
    let mut img = image_box(pixels.clone(), 3, 2, false);
    img.src = format!("{}7", gudea_layout::CANVAS_CACHE_KEY_PREFIX);
    b.image = Some(img);
    let list = DisplayListBuilder::build(&b);
    match &list.commands()[0] {
        DisplayCommand::DrawImage { image, .. } => {
            assert!(
                Arc::ptr_eq(image, &pixels),
                "canvas bitmap is shared, not copied"
            );
        }
        other => panic!("expected DrawImage for canvas, got {other:?}"),
    }
}

#[test]
fn builder_paints_nothing_for_handle_less_canvas() {
    // An unpainted canvas (no context / oversize backing store) must be
    // transparent — never the broken-image placeholder.
    let mut b = make_box(
        BoxKind::Image,
        ComputedStyle::default(),
        Rect::new(0.0, 0.0, 300.0, 150.0),
    );
    let mut img = image_box(Arc::new(rgba_img(1, 1, red())), 300, 150, false);
    img.handle = None;
    img.src = format!("{}7", gudea_layout::CANVAS_CACHE_KEY_PREFIX);
    b.image = Some(img);
    let list = DisplayListBuilder::build(&b);
    assert_eq!(list.len(), 0, "handle-less canvas emits no paint command");
}

#[test]
fn builder_emits_placeholder_for_missing_handle() {
    let mut b = make_box(
        BoxKind::Image,
        ComputedStyle::default(),
        Rect::new(0.0, 0.0, 12.0, 11.0),
    );
    let mut img = image_box(Arc::new(rgba_img(1, 1, red())), 1, 1, true);
    img.handle = None;
    b.image = Some(img);
    let list = DisplayListBuilder::build(&b);
    match &list.commands()[0] {
        DisplayCommand::DrawImage { image, .. } => assert_eq!(image.dimensions(), (4, 3)),
        other => panic!("expected DrawImage placeholder, got {other:?}"),
    }
}

#[test]
fn draw_image_nearest_one_to_one_exact_pixels() {
    let mut img = RgbaImage::new(2, 2);
    img.put_pixel(0, 0, ::image::Rgba(red()));
    img.put_pixel(1, 0, ::image::Rgba([0, 255, 0, 255]));
    img.put_pixel(0, 1, ::image::Rgba([0, 0, 255, 255]));
    img.put_pixel(1, 1, ::image::Rgba([255, 255, 255, 255]));

    let canvas = raster(
        vec![DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 2.0, 2.0),
            image: Arc::new(img),
            opacity: 1.0,
            filter: ImageFilter::Nearest,
        }],
        2,
        2,
        None,
    );

    assert_eq!(canvas.pixel(0, 0), Some(rgb(255, 0, 0)));
    assert_eq!(canvas.pixel(1, 0), Some(rgb(0, 255, 0)));
    assert_eq!(canvas.pixel(0, 1), Some(rgb(0, 0, 255)));
    assert_eq!(canvas.pixel(1, 1), Some(rgb(255, 255, 255)));
}

#[test]
fn draw_image_nearest_upscale_repeats_texels() {
    let mut img = RgbaImage::new(2, 2);
    img.put_pixel(0, 0, ::image::Rgba(red()));
    img.put_pixel(1, 0, ::image::Rgba([0, 0, 255, 255]));
    img.put_pixel(0, 1, ::image::Rgba([0, 0, 255, 255]));
    img.put_pixel(1, 1, ::image::Rgba(red()));

    let mut canvas = Canvas::new(4, 4);
    canvas.draw_image(
        Rect::new(0.0, 0.0, 4.0, 4.0),
        &img,
        1.0,
        ImageFilter::Nearest,
        None,
    );
    for y in 0..4 {
        for x in 0..4 {
            let expect = if (x < 2) == (y < 2) {
                rgb(255, 0, 0)
            } else {
                rgb(0, 0, 255)
            };
            assert_eq!(canvas.pixel(x, y), Some(expect), "at ({x},{y})");
        }
    }
}

#[test]
fn draw_image_bilinear_interpolates_center() {
    let mut img = RgbaImage::new(2, 2);
    img.put_pixel(0, 0, ::image::Rgba([0, 0, 0, 255]));
    img.put_pixel(1, 0, ::image::Rgba([255, 255, 255, 255]));
    img.put_pixel(0, 1, ::image::Rgba([255, 255, 255, 255]));
    img.put_pixel(1, 1, ::image::Rgba([0, 0, 0, 255]));

    let canvas = raster(
        vec![DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 3.0, 3.0),
            image: Arc::new(img),
            opacity: 1.0,
            filter: ImageFilter::Bilinear,
        }],
        3,
        3,
        None,
    );
    assert_eq!(canvas.pixel(1, 1), Some(rgb(128, 128, 128)));
    assert_eq!(canvas.pixel(0, 0), Some(rgb(0, 0, 0)));
    assert_eq!(canvas.pixel(2, 2), Some(rgb(0, 0, 0)));
}

#[test]
fn draw_image_opacity_uses_src_over_on_white() {
    let img = rgba_img(1, 1, red());
    let canvas = raster(
        vec![DisplayCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 1.0, 1.0),
            image: Arc::new(img),
            opacity: 0.5,
            filter: ImageFilter::Nearest,
        }],
        1,
        1,
        Some(rgb(255, 255, 255)),
    );
    assert_eq!(canvas.pixel(0, 0), Some(rgb(255, 128, 128)));
}

#[test]
fn draw_image_respects_clip_stack() {
    let img = rgba_img(4, 4, [0, 200, 0, 255]);
    let canvas = raster(
        vec![
            DisplayCommand::PushClip {
                rect: Rect::new(2.0, 0.0, 2.0, 4.0),
            },
            DisplayCommand::DrawImage {
                rect: Rect::new(0.0, 0.0, 4.0, 4.0),
                image: Arc::new(img),
                opacity: 1.0,
                filter: ImageFilter::Nearest,
            },
            DisplayCommand::PopClip,
        ],
        4,
        4,
        Some(rgb(255, 255, 255)),
    );
    assert_eq!(canvas.pixel(0, 0), Some(rgb(255, 255, 255)));
    assert_eq!(canvas.pixel(1, 3), Some(rgb(255, 255, 255)));
    assert_eq!(canvas.pixel(2, 0), Some(rgb(0, 200, 0)));
    assert_eq!(canvas.pixel(3, 3), Some(rgb(0, 200, 0)));
}

#[test]
fn draw_image_zero_size_and_transparent_are_no_ops() {
    let mut canvas = Canvas::new(2, 2);
    canvas.clear(rgb(255, 255, 255));
    let img = rgba_img(1, 1, red());
    canvas.draw_image(
        Rect::new(0.0, 0.0, 0.0, 2.0),
        &img,
        1.0,
        ImageFilter::Nearest,
        None,
    );
    canvas.draw_image(
        Rect::new(0.0, 0.0, 2.0, 2.0),
        &img,
        0.0,
        ImageFilter::Nearest,
        None,
    );
    for y in 0..2 {
        for x in 0..2 {
            assert_eq!(canvas.pixel(x, y), Some(rgb(255, 255, 255)));
        }
    }
}

#[test]
fn display_list_draw_image_is_cloneable_and_comparable() {
    let img = Arc::new(rgba_img(1, 1, red()));
    let a = DisplayCommand::DrawImage {
        rect: Rect::new(0.0, 0.0, 1.0, 1.0),
        image: img.clone(),
        opacity: 1.0,
        filter: ImageFilter::Nearest,
    };
    let list = DisplayList::from(vec![a.clone()]);
    assert_eq!(list.commands()[0], a);
    assert_eq!(list.clone(), list);
}
