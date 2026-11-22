//! System font discovery, face metadata and face selection.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use read_fonts::model::attribute::Style as FontStyle;
use read_fonts::model::name::Names;
use read_fonts::types::NameId;

use crate::cache::{quantize_size, GlyphCache};
use crate::mask;
use crate::shape::{self, ShapedGlyph};

/// Maximum recursion depth while walking a font directory.
const MAX_WALK_DEPTH: usize = 4;
/// Upper bound on files considered during one discovery pass.
const MAX_FILES: usize = 4096;
/// Upper bound on faces taken from a single font collection file.
const MAX_FACES_PER_FILE: usize = 16;
/// Default glyph mask cache capacity.
pub const DEFAULT_CACHE_CAPACITY: usize = 512;

/// Why a font file or request could not be satisfied.
#[derive(Debug)]
pub enum FontError {
    /// The file could not be read.
    Io(std::io::Error),
    /// The data is not a supported OpenType font.
    Parse(String),
    /// The file contains no usable face.
    NoFaces,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::Io(e) => write!(f, "font file I/O error: {e}"),
            FontError::Parse(s) => write!(f, "font parse error: {s}"),
            FontError::NoFaces => write!(f, "font file contains no usable face"),
        }
    }
}

impl std::error::Error for FontError {}

impl From<std::io::Error> for FontError {
    fn from(e: std::io::Error) -> FontError {
        FontError::Io(e)
    }
}

/// Metadata for one face of a discovered font file.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceInfo {
    /// Source file (a synthetic label for byte-added faces).
    pub path: PathBuf,
    /// Face index inside a collection (`0` for a standalone font).
    pub face_index: u32,
    /// Family name from the OpenType `name` table.
    pub family: String,
    /// Subfamily/style name from the `name` table.
    pub style: String,
    /// OS/2 weight class (1–1000).
    pub weight: u16,
    /// Italic or oblique style.
    pub italic: bool,
    /// Units per em, for converting metrics to pixels.
    pub units_per_em: u16,
    /// Ascender in font units.
    pub ascender: f32,
    /// Descender in font units (negative below the baseline).
    pub descender: f32,
    /// Stable identity used as the glyph-cache key component.
    pub face_id: u64,
}

impl FaceInfo {
    /// Ascender in CSS pixels at `ppem`.
    pub fn ascender_px(&self, ppem: f32) -> f32 {
        self.ascender / self.units_per_em.max(1) as f32 * ppem
    }

    /// Descender in CSS pixels at `ppem` (negative).
    pub fn descender_px(&self, ppem: f32) -> f32 {
        self.descender / self.units_per_em.max(1) as f32 * ppem
    }
}

/// A selected face: the metadata plus the parsed `skrifa` font and the bytes
/// needed for `rustybuzz` shaping. Cloning is cheap (all shared/cached).
#[derive(Clone)]
pub struct UsedFace {
    info: Arc<FaceInfo>,
    data: Arc<[u8]>,
    font: skrifa::Font,
    size: f32,
}

impl UsedFace {
    /// Metadata of this face.
    pub fn info(&self) -> &FaceInfo {
        &self.info
    }

    /// Requested size in CSS pixels.
    pub fn size(&self) -> f32 {
        self.size
    }

    /// Resolves `c` to a glyph id via the font's cmap (`0` when unmapped).
    pub fn glyph_id(&self, c: char) -> u32 {
        self.font
            .charmap()
            .map_unicode(c)
            .map(|g| g.to_u32())
            .unwrap_or(0)
    }

    /// Number of glyphs in the face.
    pub fn glyph_count(&self) -> u32 {
        self.font.num_glyphs()
    }
}

fn face_id(path: &Path, index: u32) -> u64 {
    // FNV-1a over the path bytes and the face index: deterministic across
    // runs and independent of HashMap's random state.
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in path.to_string_lossy().bytes().chain(index.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Platform font directories required by the task.
///
/// Windows: `C:\Windows\Fonts`; Linux: `/usr/share/fonts` and `~/.fonts`;
/// macOS: `/System/Library/Fonts` and `~/Library/Fonts`.
pub fn system_font_directories() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[allow(unused_variables)]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        if let Some(home) = home.as_ref() {
            dirs.push(PathBuf::from(home).join(".fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        if let Some(home) = home.as_ref() {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    let _ = home;
    dirs
}

fn is_font_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ttf" | "otf" | "ttc" | "otc"
    )
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if out.len() >= MAX_FILES || depth > MAX_WALK_DEPTH {
        return;
    }
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return,
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        if path.is_dir() {
            collect_files(&path, out, depth + 1);
        } else if is_font_file(&path) {
            out.push(path);
        }
    }
}

fn name_string(names: Names<'_>, id: NameId) -> Option<String> {
    names
        .get(id)
        .and_then(|n| n.english_or_first())
        .map(|l| l.name().to_string())
        .filter(|s| !s.trim().is_empty())
}

/// A discoverable collection of font faces with a bounded glyph-mask cache.
pub struct FontBook {
    faces: Vec<Arc<FaceInfo>>,
    fonts: Vec<skrifa::Font>,
    data: Vec<Arc<[u8]>>,
    cache: GlyphCache,
    files_seen: usize,
    files_rejected: usize,
}

impl Default for FontBook {
    fn default() -> FontBook {
        FontBook::new()
    }
}

impl FontBook {
    /// An empty book. Call [`Self::discover_system`] or [`Self::add_file`].
    pub fn new() -> FontBook {
        FontBook::with_cache_capacity(DEFAULT_CACHE_CAPACITY)
    }

    /// An empty book with a custom cache capacity (minimum 1).
    pub fn with_cache_capacity(capacity: usize) -> FontBook {
        FontBook {
            faces: Vec::new(),
            fonts: Vec::new(),
            data: Vec::new(),
            cache: GlyphCache::new(capacity),
            files_seen: 0,
            files_rejected: 0,
        }
    }

    /// Discovers fonts in [`system_font_directories`]. Unreadable directories
    /// and malformed files are counted, never fatal.
    pub fn discover_system() -> FontBook {
        let mut book = FontBook::new();
        book.discover_paths(&system_font_directories());
        book
    }

    /// Discovers fonts under `roots` (recursively, depth- and count-bounded).
    pub fn discover_paths(&mut self, roots: &[PathBuf]) {
        for root in roots {
            let mut files = Vec::new();
            collect_files(root, &mut files, 0);
            for path in files {
                self.files_seen += 1;
                if self.add_file(&path).is_err() {
                    self.files_rejected += 1;
                }
            }
        }
    }

    /// Adds every usable face in a font file, returning how many were added.
    pub fn add_file(&mut self, path: &Path) -> Result<usize, FontError> {
        let bytes = fs::read(path)?;
        self.add_bytes(bytes, path)
    }

    /// Adds faces from in-memory TTF/OTF bytes under a synthetic label.
    pub fn add_bytes(&mut self, bytes: Vec<u8>, label: &Path) -> Result<usize, FontError> {
        let file = read_fonts::FileRef::new(&bytes)
            .map_err(|e| FontError::Parse(format!("{label:?}: {e}")))?;
        let face_count = file.fonts().count().min(MAX_FACES_PER_FILE);
        if face_count == 0 {
            return Err(FontError::NoFaces);
        }
        let shared: Arc<[u8]> = Arc::from(bytes);
        let mut added = 0usize;
        for index in 0..face_count as u32 {
            // skrifa owns a copy of the bytes (Vec<u8> → Blob); rustybuzz
            // borrows the shared Arc<[u8]> for shaping. Copies are bounded by
            // the number of faces (at most 16 per file).
            let font = match skrifa::Font::new(shared.to_vec(), index) {
                Some(f) => f,
                None => continue,
            };
            let rb = match rustybuzz::Face::from_slice(&shared, index) {
                Some(f) => f,
                None => continue,
            };
            let names = font.names();
            let family = name_string(names, NameId::FAMILY_NAME)
                .unwrap_or_else(|| format!("{} #{index}", label.display()));
            let style =
                name_string(names, NameId::SUBFAMILY_NAME).unwrap_or_else(|| "Regular".to_string());
            let italic = matches!(
                font.default_attributes().style,
                FontStyle::Italic | FontStyle::Oblique(_)
            ) || rb.is_italic()
                || rb.is_oblique();
            let info = Arc::new(FaceInfo {
                path: label.to_path_buf(),
                face_index: index,
                family,
                style,
                weight: rb.weight().to_number(),
                italic,
                units_per_em: rb.units_per_em() as u16,
                ascender: rb.ascender() as f32,
                descender: rb.descender() as f32,
                face_id: face_id(label, index),
            });
            self.faces.push(info);
            self.fonts.push(font);
            self.data.push(shared.clone());
            added += 1;
        }
        if added == 0 {
            Err(FontError::NoFaces)
        } else {
            Ok(added)
        }
    }

    /// All discovered faces, in discovery order (files, then face index).
    pub fn faces(&self) -> &[Arc<FaceInfo>] {
        &self.faces
    }

    /// Number of discovered faces.
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    /// `true` when no faces were discovered.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// Number of font files considered during discovery.
    pub fn files_seen(&self) -> usize {
        self.files_seen
    }

    /// Number of font files that could not be parsed.
    pub fn files_rejected(&self) -> usize {
        self.files_rejected
    }

    /// The glyph-mask cache.
    pub fn cache(&self) -> &GlyphCache {
        &self.cache
    }

    /// Unique family names, sorted.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .faces
            .iter()
            .map(|f| f.family.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        names.sort();
        names
    }

    /// Unique style names for faces whose family matches `family`
    /// (case-insensitive), sorted.
    pub fn styles(&self, family: &str) -> Vec<String> {
        let needle = family.trim().to_ascii_lowercase();
        let mut names: Vec<String> = self
            .faces
            .iter()
            .filter(|f| {
                let name = f.family.to_ascii_lowercase();
                name == needle || name.starts_with(&needle)
            })
            .map(|f| f.style.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        names.sort();
        names
    }

    /// Selects a face for `(family, size, weight, italic)`.
    ///
    /// Exact family matches win, then weight/italic closeness. An unknown or
    /// generic family falls back to a preferred real family and finally to the
    /// first discovered face. `None` only when the book has no faces or the
    /// size is not finite and positive.
    pub fn select(&self, family: &str, size: f32, weight: u16, italic: bool) -> Option<UsedFace> {
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let idx = select_index(&self.faces, family, weight, italic)?;
        Some(UsedFace {
            info: self.faces[idx].clone(),
            data: self.data[idx].clone(),
            font: self.fonts[idx].clone(),
            size,
        })
    }

    /// Shapes `text` with `face`.
    pub fn shape(&self, face: &UsedFace, text: &str) -> Vec<ShapedGlyph> {
        match rustybuzz::Face::from_slice(&face.data, face.info.face_index) {
            Some(rb) => shape::shape(&rb, text, face.size),
            None => Vec::new(),
        }
    }

    /// Returns a cached or freshly rasterized coverage mask for `glyph_id`.
    pub fn glyph_mask(
        &self,
        face: &UsedFace,
        glyph_id: u32,
        ppem: f32,
    ) -> Option<Arc<crate::CoverageMask>> {
        let key = (face.info.face_id, quantize_size(ppem), glyph_id);
        if let Some(mask) = self.cache.get(&key) {
            return Some(mask);
        }
        let mask = mask::rasterize_glyph(&face.font, glyph_id, ppem)?;
        self.cache.insert(key, mask.clone());
        Some(mask)
    }
}

/// Preferred concrete families for the three CSS generic names.
pub fn generic_preferences(generic: &str) -> &'static [&'static str] {
    match generic.to_ascii_lowercase().trim() {
        "sans-serif" => &[
            "Arial",
            "Segoe UI",
            "DejaVu Sans",
            "Liberation Sans",
            "Helvetica",
            "Noto Sans",
            "Calibri",
        ],
        "serif" => &[
            "Times New Roman",
            "DejaVu Serif",
            "Liberation Serif",
            "Georgia",
            "Noto Serif",
        ],
        "monospace" => &[
            "Consolas",
            "Courier New",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Menlo",
            "Noto Sans Mono",
        ],
        _ => &[],
    }
}

fn family_score(family: &str, requested: &str) -> i32 {
    let name = family.trim().to_ascii_lowercase();
    let req = requested.trim().to_ascii_lowercase();
    if req.is_empty() {
        return 0;
    }
    let preferences = generic_preferences(&req);
    if !preferences.is_empty() {
        for (i, preferred) in preferences.iter().enumerate() {
            if name == preferred.to_ascii_lowercase() {
                return 100 - (i as i32) * 10;
            }
        }
        for (i, preferred) in preferences.iter().enumerate() {
            if name.contains(&preferred.to_ascii_lowercase()) {
                return 25 - (i as i32);
            }
        }
        return 0;
    }
    if name == req {
        100
    } else if name.starts_with(&req) {
        75
    } else if name.contains(&req) {
        50
    } else {
        0
    }
}

/// Pure selection logic. Returns an index into `faces`.
pub(crate) fn select_index(
    faces: &[Arc<FaceInfo>],
    family: &str,
    weight: u16,
    italic: bool,
) -> Option<usize> {
    if faces.is_empty() {
        return None;
    }
    // Reverse the index so that ties prefer the first discovered face.
    let mut best: Option<(i32, i32, i32, usize)> = None;
    for (i, face) in faces.iter().enumerate() {
        let score = family_score(&face.family, family);
        let italic_penalty = if face.italic == italic { 0 } else { 500 };
        let weight_dist = (face.weight as i32 - weight as i32).abs().min(1000);
        let candidate = (score, -italic_penalty, -weight_dist, usize::MAX - i);
        if best.map_or(true, |b| candidate > b) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, _, rev)| usize::MAX - rev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn info(family: &str, style: &str, weight: u16, italic: bool, seed: u32) -> Arc<FaceInfo> {
        Arc::new(FaceInfo {
            path: PathBuf::from(format!("/test/{seed}.ttf")),
            face_index: 0,
            family: family.to_string(),
            style: style.to_string(),
            weight,
            italic,
            units_per_em: 1000,
            ascender: 800.0,
            descender: -200.0,
            face_id: seed as u64,
        })
    }

    #[test]
    fn system_directories_are_platform_specific() {
        let dirs = system_font_directories();
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
        assert!(!dirs.is_empty(), "supported platform must list font dirs");
        #[cfg(target_os = "windows")]
        assert!(dirs.iter().any(|p| p == Path::new(r"C:\Windows\Fonts")));
        #[cfg(target_os = "linux")]
        {
            assert!(dirs.iter().any(|p| p == Path::new("/usr/share/fonts")));
            assert!(dirs.iter().any(|p| p.ends_with(".fonts")));
        }
        #[cfg(target_os = "macos")]
        {
            assert!(dirs.iter().any(|p| p == Path::new("/System/Library/Fonts")));
            assert!(dirs
                .iter()
                .any(|p| p.ends_with("Fonts") && p.to_string_lossy().contains("Library")));
        }
    }

    #[test]
    fn selection_prefers_exact_family_then_weight_then_italic() {
        let faces = vec![
            info("Arial", "Regular", 400, false, 1),
            info("Arial", "Bold", 700, false, 2),
            info("Arial", "Italic", 400, true, 3),
            info("DejaVu Sans", "Regular", 400, false, 4),
        ];
        let idx = select_index(&faces, "Arial", 400, false).unwrap();
        assert_eq!(faces[idx].style, "Regular");
        let idx = select_index(&faces, "Arial", 700, false).unwrap();
        assert_eq!(faces[idx].style, "Bold");
        let idx = select_index(&faces, "Arial", 400, true).unwrap();
        assert_eq!(faces[idx].style, "Italic");
        let idx = select_index(&faces, "aria", 400, false).unwrap();
        assert_eq!(faces[idx].style, "Regular", "case-insensitive exact match");
    }

    #[test]
    fn generic_family_maps_to_preferred_real_family() {
        let faces = vec![
            info("DejaVu Sans", "Regular", 400, false, 1),
            info("Liberation Sans", "Regular", 400, false, 2),
        ];
        let idx = select_index(&faces, "sans-serif", 400, false).unwrap();
        assert_eq!(faces[idx].family, "DejaVu Sans");
        assert!(!generic_preferences("serif").is_empty());
        assert!(generic_preferences("nonsense").is_empty());
    }

    #[test]
    fn unknown_family_falls_back_to_first_face() {
        let faces = vec![
            info("First", "Regular", 400, false, 1),
            info("Second", "Regular", 400, false, 2),
        ];
        let idx = select_index(&faces, "No Such Font", 400, false).unwrap();
        assert_eq!(faces[idx].family, "First");
        let idx = select_index(&faces, "", 400, false).unwrap();
        assert_eq!(faces[idx].family, "First");
    }

    #[test]
    fn empty_book_selects_nothing() {
        let book = FontBook::new();
        assert!(book.is_empty());
        assert!(book.select("Arial", 16.0, 400, false).is_none());
        assert!(book.select("Arial", 0.0, 400, false).is_none());
        assert!(book.select("Arial", f32::NAN, 400, false).is_none());
    }

    #[test]
    fn family_and_style_listing_is_sorted_and_deduplicated() {
        let mut book = FontBook::new();
        book.faces.push(info("Zeta", "Bold", 700, false, 1));
        book.faces.push(info("Alpha", "Regular", 400, false, 2));
        book.faces.push(info("Alpha", "Italic", 400, true, 3));
        book.faces.push(info("alpha", "Regular", 400, false, 4));
        assert_eq!(book.families(), vec!["Alpha", "Zeta", "alpha"]);
        assert_eq!(book.styles("alpha"), vec!["Italic", "Regular"]);
        assert_eq!(book.styles("Alpha"), book.styles("alpha"));
    }

    /// Requires real font data. Ignored by default; run with
    /// `cargo test --manifest-path crates/gudea-font/Cargo.toml -- --ignored`
    /// on a machine with system fonts to exercise the full path.
    #[test]
    #[ignore = "requires a system font file; not available in every test environment"]
    fn system_font_selection_shaping_and_mask_cache() {
        let book = FontBook::discover_system();
        assert!(!book.is_empty(), "no system fonts were discovered");
        assert!(book.files_seen() > 0);
        let face = book
            .select("sans-serif", 24.0, 400, false)
            .expect("no usable face");
        assert!(face.info().units_per_em >= 16);
        assert!(face.glyph_id('A') != 0 || face.glyph_count() > 0);

        let shaped = book.shape(&face, "AVAVA");
        assert!(!shaped.is_empty());
        assert!(shaped.iter().all(|g| g.x_advance.is_finite()));
        // Kerning/placement: the five glyphs must occupy positive width.
        let width: f32 = shaped.iter().map(|g| g.x_advance).sum();
        assert!(width > 0.0);

        let gid = face.glyph_id('A');
        let a = book.glyph_mask(&face, gid, 24.0).expect("no mask for 'A'");
        assert!(a.width > 0 && a.height > 0);
        assert!(a.data.iter().any(|&v| v > 0), "empty 'A' mask");
        assert_eq!(book.cache().len(), 1);
        let b = book.glyph_mask(&face, gid, 24.0).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "second lookup must hit the cache");
        assert_eq!(book.cache().len(), 1);
    }

    /// Requires real font data. Ignored for the same reason as above.
    #[test]
    #[ignore = "requires a system font file; not available in every test environment"]
    fn system_font_mask_is_8_bit_and_offsets_are_integer_pixels() {
        let book = FontBook::discover_system();
        let face = match book.select("sans-serif", 32.0, 400, false) {
            Some(f) => f,
            None => return,
        };
        for c in ['H', 'g', 'W'] {
            let gid = face.glyph_id(c);
            let mask = book.glyph_mask(&face, gid, 32.0).unwrap();
            assert_eq!(mask.data.len(), mask.width * mask.height);
            assert_eq!(mask.left, mask.left.trunc());
            assert_eq!(mask.top, mask.top.trunc());
        }
    }
}
