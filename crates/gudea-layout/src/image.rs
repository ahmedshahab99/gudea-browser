//! Image boxes and the decoded-image cache.
//!
//! `<img>` is a replaced element: its used size comes from its intrinsic
//! dimensions and its HTML `width`/`height` presentational attributes (CSS
//! `width`/`height` win over both). gudea-layout never decodes image bytes —
//! the browser decodes them through gudea-renderer and fills this cache. This
//! crate only needs the intrinsic size for layout; the decoded pixel buffer
//! travels as an opaque, cloneable handle that the renderer downcasts when
//! building the display list.
//!
//! ## Cache cap (documented)
//!
//! [`ImageCache`] is a tiny least-recently-used cache keyed by the exact
//! `src` string. The default cap is [`DEFAULT_IMAGE_CACHE_CAP`] = **64**
//! entries; constructing with `ImageCache::with_cap(n)` uses `max(1, n)`.
//! Inserting beyond the cap evicts the least recently used entry. A cache hit
//! through [`ImageCache::get_recent`] refreshes recency. This bounds memory
//! for hostile documents with many distinct image URLs; decoded pixel data
//! is shared behind `Arc` handles.

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// Default LRU cap for [`ImageCache`] (number of distinct `src` strings).
pub const DEFAULT_IMAGE_CACHE_CAP: usize = 64;

/// Intrinsic size used for a broken/unsupported image (see
/// [`crate::layout_document_with_images`]). The renderer paints a gray box
/// with a red cross at this size.
pub const BROKEN_IMAGE_SIZE: ImageSize = ImageSize {
    width: 16,
    height: 16,
};

/// Intrinsic pixel dimensions of a decoded image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

impl ImageSize {
    /// Creates an intrinsic size.
    pub fn new(width: u32, height: u32) -> Self {
        ImageSize { width, height }
    }

    /// `height / width`, or `0.0` for a zero-width image (never panics).
    pub fn aspect_ratio(self) -> f32 {
        if self.width == 0 {
            0.0
        } else {
            self.height as f32 / self.width as f32
        }
    }
}

/// An opaque, cloneable handle to decoded pixels. The renderer downcasts it
/// to `Arc<gudea_renderer::RgbaImage>`; layout never inspects it.
pub type ImageHandle = Arc<dyn Any + Send + Sync>;

/// Debug view of an optional opaque handle (the handle itself is not Debug).
fn debug_handle(handle: &Option<ImageHandle>) -> &'static str {
    if handle.is_some() {
        "Some(decoded pixels)"
    } else {
        "None"
    }
}

/// One cache entry: the intrinsic size, an optional paint handle and whether
/// the source failed to resolve/decode (a placeholder box is used then).
#[derive(Clone)]
pub struct CachedImage {
    pub size: ImageSize,
    pub handle: Option<ImageHandle>,
    pub broken: bool,
}

impl std::fmt::Debug for CachedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedImage")
            .field("size", &self.size)
            .field("handle", &debug_handle(&self.handle))
            .field("broken", &self.broken)
            .finish()
    }
}

impl CachedImage {
    /// A successfully decoded image.
    pub fn decoded(size: ImageSize, handle: ImageHandle) -> Self {
        CachedImage {
            size,
            handle: Some(handle),
            broken: false,
        }
    }

    /// A broken/unsupported image: no handle, placeholder size.
    pub fn broken() -> Self {
        CachedImage {
            size: BROKEN_IMAGE_SIZE,
            handle: None,
            broken: true,
        }
    }
}

/// A small LRU cache of decoded images keyed by the exact `src` string.
/// See the module docs for the documented cap (64 by default).
pub struct ImageCache {
    entries: HashMap<String, CachedImage>,
    /// Front = most recently used, back = least recently used.
    order: VecDeque<String>,
    cap: usize,
}

impl ImageCache {
    /// A cache with the documented default cap of 64 entries.
    pub fn new() -> Self {
        Self::with_cap(DEFAULT_IMAGE_CACHE_CAP)
    }

    /// A cache with an explicit cap (at least one entry).
    pub fn with_cap(cap: usize) -> Self {
        ImageCache {
            entries: HashMap::new(),
            order: VecDeque::new(),
            cap: cap.max(1),
        }
    }

    /// The maximum number of entries retained.
    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Number of cached entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Inserts `image` under `src`, marking it most recently used. Replacing
    /// an existing key does not grow the cache.
    pub fn insert(&mut self, src: impl Into<String>, image: CachedImage) {
        let src = src.into();
        if self.entries.contains_key(&src) {
            self.touch(&src);
        } else {
            self.order.push_front(src.clone());
        }
        self.entries.insert(src, image);
        while self.order.len() > self.cap {
            if let Some(old) = self.order.pop_back() {
                self.entries.remove(&old);
            }
        }
    }

    /// Looks up `src` without changing recency.
    pub fn get(&self, src: &str) -> Option<&CachedImage> {
        self.entries.get(src)
    }

    /// Looks up `src` and marks it most recently used.
    pub fn get_recent(&mut self, src: &str) -> Option<&CachedImage> {
        if self.entries.contains_key(src) {
            self.touch(src);
        }
        self.entries.get(src)
    }

    /// `true` when `src` is cached.
    pub fn contains_key(&self, src: &str) -> bool {
        self.entries.contains_key(src)
    }

    /// Removes every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    fn touch(&mut self, src: &str) {
        if let Some(pos) = self.order.iter().position(|s| s == src) {
            if let Some(key) = self.order.remove(pos) {
                self.order.push_front(key);
            }
        }
    }
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Image-specific data carried by an [`crate::LayoutBox`].
#[derive(Clone)]
pub struct ImageBox {
    /// The exact `src` string, for diagnostics and cache correlation.
    pub src: String,
    /// Intrinsic dimensions from the decoded image (or the placeholder).
    pub intrinsic: ImageSize,
    /// HTML `width` attribute, when present and a positive integer.
    pub attr_width: Option<u32>,
    /// HTML `height` attribute, when present and a positive integer.
    pub attr_height: Option<u32>,
    /// The decoded pixels, or `None` for a broken image.
    pub handle: Option<ImageHandle>,
    /// `true` when the source could not be resolved or decoded.
    pub broken: bool,
}

impl std::fmt::Debug for ImageBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageBox")
            .field("src", &self.src)
            .field("intrinsic", &self.intrinsic)
            .field("attr_width", &self.attr_width)
            .field("attr_height", &self.attr_height)
            .field("handle", &debug_handle(&self.handle))
            .field("broken", &self.broken)
            .finish()
    }
}

impl ImageBox {
    /// Builds image-box data from a cache lookup and the HTML attributes.
    pub fn from_cached(
        src: &str,
        cached: &CachedImage,
        attr_width: Option<u32>,
        attr_height: Option<u32>,
    ) -> Self {
        ImageBox {
            src: src.to_string(),
            intrinsic: cached.size,
            attr_width,
            attr_height,
            handle: cached.handle.clone(),
            broken: cached.broken,
        }
    }
}

/// Parses an HTML `width`/`height` presentational hint: a positive decimal
/// integer number of CSS pixels. Anything else (including `0`, negatives,
/// percentages and junk) is ignored, matching the documented subset.
pub fn parse_length_attr(value: Option<&str>) -> Option<u32> {
    let v = value?.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u32>().ok().filter(|&n| n > 0)
}

/// The used content-box width/height of a replaced image element.
///
/// CSS `width`/`height` (already resolved to content pixels by the caller)
/// win over the HTML attributes; the attributes win over intrinsic size. When
/// only one axis is specified, the other preserves the intrinsic aspect
/// ratio. When neither is specified both intrinsic dimensions are used. The
/// `box-sizing` adjustment for attribute/intrinsic lengths mirrors
/// `specified_content_width`/`specified_content_height`.
pub(crate) fn image_content_size(
    image: &ImageBox,
    css_width: Option<f32>,
    css_height: Option<f32>,
    border_pad_h: f32,
    border_pad_v: f32,
    border_box_sizing: bool,
) -> (Option<f32>, Option<f32>) {
    let adjust = |raw: f32, pad: f32| -> f32 {
        if border_box_sizing {
            (raw - pad).max(0.0)
        } else {
            raw.max(0.0)
        }
    };
    let attr_w = image.attr_width.map(|v| adjust(v as f32, border_pad_h));
    let attr_h = image.attr_height.map(|v| adjust(v as f32, border_pad_v));
    let intr_w = adjust(image.intrinsic.width as f32, border_pad_h);
    let intr_h = adjust(image.intrinsic.height as f32, border_pad_v);
    let ratio = image.intrinsic.aspect_ratio();

    let w = css_width.or(attr_w);
    let h = css_height.or(attr_h);
    let (w, h) = match (w, h) {
        (Some(w), Some(h)) => (Some(w), Some(h)),
        (Some(w), None) if ratio.is_finite() && ratio > 0.0 => {
            (Some(w), Some((w * ratio).max(0.0)))
        }
        (None, Some(h)) if ratio.is_finite() && ratio > 0.0 => {
            (Some((h / ratio).max(0.0)), Some(h))
        }
        (None, None) => (Some(intr_w), Some(intr_h)),
        // Degenerate intrinsic ratio (zero width): no aspect derivation.
        (Some(w), None) => (Some(w), Some(intr_h)),
        (None, Some(h)) => (Some(intr_w), Some(h)),
    };
    (w, h)
}
