//! `<img>` replaced-element layout tests: intrinsic sizing, presentational
//! attributes, aspect ratio, block/inline participation and the LRU cache.

use std::sync::Arc;

use gudea_dom::{Document, NodeId};
use gudea_engine::style::{BoxSizing, ComputedStyle, DisplayMode, SizeValue};

use super::{approx, block_style, find};
use crate::{
    layout_document_with_images, parse_length_attr, BoxKind, CachedImage, FixedWidthMeasurer,
    ImageCache, ImageSize, LayoutResult, StyleMap, BROKEN_IMAGE_SIZE, DEFAULT_IMAGE_CACHE_CAP,
};

fn run_images(
    doc: &Document,
    root: NodeId,
    styles: &StyleMap,
    width: f32,
    cache: &ImageCache,
) -> LayoutResult {
    layout_document_with_images(
        doc,
        root,
        styles,
        &FixedWidthMeasurer::new(),
        width,
        1000.0,
        cache,
    )
    .expect("layout")
}

fn decoded(w: u32, h: u32) -> CachedImage {
    CachedImage::decoded(ImageSize::new(w, h), Arc::new(0u8))
}

/// A document whose only content is one `<img>`; returns (doc, root, img).
fn one_image(src: &str, attrs: &[(&str, &str)]) -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.create_element("r");
    doc.append_child(doc.root(), root).unwrap();
    let img = doc.create_element("img");
    doc.set_attribute(img, "src", src).unwrap();
    for (k, v) in attrs {
        doc.set_attribute(img, k, v).unwrap();
    }
    doc.append_child(root, img).unwrap();
    (doc, root, img)
}

#[test]
fn image_box_kind_and_cached_data_are_attached() {
    let (doc, root, img) = one_image("p.png", &[]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    assert_eq!(b.kind, BoxKind::Image);
    let data = b.image.as_ref().expect("image data");
    assert_eq!(data.src, "p.png");
    assert_eq!(data.intrinsic, ImageSize::new(40, 20));
    assert!(data.handle.is_some());
    assert!(!data.broken);
    assert!(b.is_inline_level(), "default <img> is an atomic inline box");
}

#[test]
fn intrinsic_sizing_uses_decoded_dimensions() {
    let (doc, root, img) = one_image("p.png", &[]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.border_box.width, 40.0);
    approx(b.border_box.height, 20.0);
}

#[test]
fn html_width_and_height_attributes_size_the_image() {
    let (doc, root, img) = one_image("p.png", &[("width", "30"), ("height", "15")]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.border_box.width, 30.0);
    approx(b.border_box.height, 15.0);
}

#[test]
fn width_attribute_preserves_intrinsic_aspect_ratio() {
    let (doc, root, img) = one_image("p.png", &[("width", "20")]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.border_box.width, 20.0);
    approx(b.border_box.height, 10.0);
}

#[test]
fn height_attribute_preserves_intrinsic_aspect_ratio() {
    let (doc, root, img) = one_image("p.png", &[("height", "10")]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.border_box.width, 20.0);
    approx(b.border_box.height, 10.0);
}

#[test]
fn css_width_overrides_presentational_attribute() {
    let (doc, root, img) = one_image("p.png", &[("width", "30"), ("height", "15")]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let img_style = ComputedStyle {
        width: SizeValue::Px(25.0),
        ..ComputedStyle::default()
    };
    styles.insert(img, img_style);
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.content_box.width, 25.0);
    approx(b.content_box.height, 15.0);
}

#[test]
fn css_width_preserves_aspect_ratio_without_attributes() {
    let (doc, root, img) = one_image("p.png", &[]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let img_style = ComputedStyle {
        width: SizeValue::Px(30.0),
        ..ComputedStyle::default()
    };
    styles.insert(img, img_style);
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.content_box.width, 30.0);
    approx(b.content_box.height, 15.0);
}

#[test]
fn border_box_sizing_subtracts_padding_from_attribute() {
    let (doc, root, img) = one_image("p.png", &[("width", "40"), ("height", "20")]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let mut img_style = ComputedStyle {
        box_sizing: BoxSizing::BorderBox,
        ..ComputedStyle::default()
    };
    img_style.padding.top = 5.0;
    img_style.padding.right = 5.0;
    img_style.padding.bottom = 5.0;
    img_style.padding.left = 5.0;
    styles.insert(img, img_style);
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    approx(b.border_box.width, 40.0);
    approx(b.content_box.width, 30.0);
    approx(b.border_box.height, 20.0);
    approx(b.content_box.height, 10.0);
}

#[test]
fn broken_image_uses_documented_placeholder_size() {
    let (doc, root, img) = one_image("missing.png", &[]);
    let cache = ImageCache::new(); // cache miss → broken entry
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    assert!(b.image.as_ref().unwrap().broken);
    assert!(b.image.as_ref().unwrap().handle.is_none());
    approx(b.border_box.width, BROKEN_IMAGE_SIZE.width as f32);
    approx(b.border_box.height, BROKEN_IMAGE_SIZE.height as f32);
}

#[test]
fn missing_src_is_a_broken_image_without_panicking() {
    let (doc, root, img) = one_image("", &[]);
    let mut cache = ImageCache::new();
    cache.insert("", CachedImage::broken());
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    assert!(find(&res, img).image.as_ref().unwrap().broken);
}

#[test]
fn image_is_atomic_inline_in_a_text_line() {
    let mut doc = Document::new();
    let root = doc.create_element("r");
    doc.append_child(doc.root(), root).unwrap();
    let before = doc.create_text("hi");
    let img = doc.create_element("img");
    doc.set_attribute(img, "src", "p.png").unwrap();
    let after = doc.create_text("x");
    doc.append_child(root, before).unwrap();
    doc.append_child(root, img).unwrap();
    doc.append_child(root, after).unwrap();

    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let ib = find(&res, img);
    assert_eq!(res.root.lines.len(), 1, "text + image share one line box");
    approx(ib.border_box.width, 40.0);
    assert!(
        ib.border_box.y < 20.0 && ib.border_box.x > 0.0,
        "image is placed inline after the text run: {:?}",
        ib.border_box
    );
}

#[test]
fn block_display_image_participates_in_block_formatting() {
    let (doc, root, img) = one_image("p.png", &[]);
    let mut cache = ImageCache::new();
    cache.insert("p.png", decoded(40, 20));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let img_style = ComputedStyle {
        display: DisplayMode::Block,
        ..ComputedStyle::default()
    };
    styles.insert(img, img_style);
    let res = run_images(&doc, root, &styles, 200.0, &cache);
    let b = find(&res, img);
    assert_eq!(b.kind, BoxKind::Image);
    assert!(b.is_block_level());
    approx(b.border_box.width, 40.0);
    approx(b.border_box.x, find(&res, root).content_box.x);
}

#[test]
fn image_cache_evicts_least_recently_used_entry() {
    let mut cache = ImageCache::with_cap(2);
    assert_eq!(cache.cap(), 2);
    cache.insert("a", decoded(1, 1));
    cache.insert("b", decoded(2, 2));
    assert!(cache.get_recent("a").is_some(), "refresh recency of a");
    cache.insert("c", decoded(3, 3));
    assert!(cache.contains_key("a"));
    assert!(!cache.contains_key("b"), "b was least recently used");
    assert!(cache.contains_key("c"));
    assert_eq!(cache.len(), 2);
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn image_cache_default_cap_is_documented() {
    assert_eq!(ImageCache::new().cap(), DEFAULT_IMAGE_CACHE_CAP);
    assert_eq!(DEFAULT_IMAGE_CACHE_CAP, 64);
    assert_eq!(ImageCache::with_cap(0).cap(), 1);
}

/// A document whose only content is one `<canvas>`; returns (doc, root, canvas).
fn one_canvas(attrs: &[(&str, &str)]) -> (Document, NodeId, NodeId) {
    let mut doc = Document::new();
    let root = doc.create_element("r");
    doc.append_child(doc.root(), root).unwrap();
    let canvas = doc.create_element("canvas");
    for (k, v) in attrs {
        doc.set_attribute(canvas, k, v).unwrap();
    }
    doc.append_child(root, canvas).unwrap();
    (doc, root, canvas)
}

#[test]
fn canvas_is_a_replaced_image_box_with_spec_default_intrinsic() {
    let (doc, root, canvas) = one_canvas(&[]);
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    // Empty cache: layout-only path must still give the 300x150 default.
    let res = run_images(&doc, root, &styles, 800.0, &ImageCache::new());
    let b = find(&res, canvas);
    assert_eq!(b.kind, BoxKind::Image);
    let data = b.image.as_ref().expect("canvas image data");
    assert!(data.src.starts_with(crate::CANVAS_CACHE_KEY_PREFIX));
    assert_eq!(data.intrinsic, ImageSize::new(300, 150));
    assert!(data.handle.is_none());
    assert!(!data.broken, "a bare canvas is not a broken image");
    approx(b.border_box.width, 300.0);
    approx(b.border_box.height, 150.0);
}

#[test]
fn canvas_attributes_drive_intrinsic_size() {
    let (doc, root, canvas) = one_canvas(&[("width", "120"), ("height", "40")]);
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 800.0, &ImageCache::new());
    let b = find(&res, canvas);
    let data = b.image.as_ref().expect("canvas image data");
    assert_eq!(data.intrinsic, ImageSize::new(120, 40));
    approx(b.border_box.width, 120.0);
    approx(b.border_box.height, 40.0);
}

#[test]
fn canvas_cache_entry_supplies_bitmap_handle_and_size() {
    let (doc, root, canvas) = one_canvas(&[("width", "10"), ("height", "5")]);
    let mut cache = ImageCache::new();
    cache.insert(crate::canvas_cache_key(canvas), decoded(10, 5));
    let mut styles = StyleMap::new();
    styles.insert(root, block_style());
    let res = run_images(&doc, root, &styles, 800.0, &cache);
    let b = find(&res, canvas);
    let data = b.image.as_ref().expect("canvas image data");
    assert_eq!(data.intrinsic, ImageSize::new(10, 5));
    assert!(data.handle.is_some(), "cached bitmap handle flows through");
    approx(b.border_box.width, 10.0);
    approx(b.border_box.height, 5.0);
}

#[test]
fn canvas_cache_key_is_stable_and_prefixed() {
    let (_doc, _root, canvas) = one_canvas(&[]);
    let key = crate::canvas_cache_key(canvas);
    assert!(key.starts_with(crate::CANVAS_CACHE_KEY_PREFIX));
    assert_eq!(key, crate::canvas_cache_key(canvas));
}

#[test]
fn parse_length_attr_accepts_only_positive_integers() {
    assert_eq!(parse_length_attr(Some(" 30 ")), Some(30));
    assert_eq!(parse_length_attr(Some("1")), Some(1));
    assert_eq!(parse_length_attr(Some("0")), None);
    assert_eq!(parse_length_attr(Some("-5")), None);
    assert_eq!(parse_length_attr(Some("50%")), None);
    assert_eq!(parse_length_attr(Some("abc")), None);
    assert_eq!(parse_length_attr(None), None);
}
