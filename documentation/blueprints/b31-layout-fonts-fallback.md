# B31 — Layout: Font Loading and Fallback Chains

Blueprint for font acquisition, family matching, and per-character fallback.

## 1. Purpose and scope

How GUDEA obtains fonts (system fonts, `@font-face` web fonts), matches CSS
`font-family` lists to faces per CSS Fonts 4, and picks a face per character
when preferred families lack coverage. Output: font runs (byte range -> face)
consumed by layout measurement and rendering. In scope: loading/caching,
family/weight/style/stretch matching, `unicode-range`, `font-display` timing,
fallback chains. Out of scope: shaping (GSUB/GPOS), rasterization, bidi
(UAX #9), line breaking (B24).

## 2. Current status

**Planned.** Verified in the workspace:

| Where | Exists | Gap |
| --- | --- | --- |
| `gudea-layout/src/text.rs` | `TextMeasurer` + `FixedWidthMeasurer` placeholder | no face-aware measurer |
| `gudea-engine` | computed `font-size`/`font-weight`/`line-height` | no `font-family` |
| `gudea-css` | `@font-face` kept as raw text | descriptors unparsed |
| `gudea-network` | HTTP/1.1 fetch | no font download path |

No sfnt parsing, provider, matching, or fallback code exists; below is design.

## 3. Proposed crate/module layout

- **New crate `gudea-fonts`** (engine layer, std-only leaf): `sfnt` (table
  directory), `tables` (head/hhea/hmtx/maxp/cmap/name/OS-2), `coverage`,
  `family`, `fallback`, `webfont` (`@font-face` model), `traits`
  (`FontProvider`, `FontFetcher`).
- **`gudea-platform`** (planned): `sysfonts` — OS enumeration implementing
  `FontProvider`.
- **`gudea-engine`**: `font_face` — parse the raw `@font-face` block;
  computed style -> `FontRequest`.
- **`gudea-layout`**: `text::FontMeasurer` — `TextMeasurer` over font runs.

Dependency direction per ADR 0001: `gudea-fonts` stays a leaf like
`gudea-css`; OS enumeration and network fetch arrive through its traits only,
implemented by `gudea-platform`, wired by `gudea-engine`.

## 4. Core data structures

```rust
pub enum FontSource { Path(PathBuf), Memory(u32), Url(String) }
pub struct FontKey { source: FontSource, face_index: u32 }
pub struct FaceMetrics { units_per_em: u16, ascender: i16, descender: i16,
                         line_gap: i16, cap_height: i16, x_height: i16 }
pub struct LoadedFace { key: FontKey, metrics: FaceMetrics, cmap: CmapCoverage,
    family: String, weight: u16, style: FontStyle, stretch: StretchClass,
    unicode_range: Option<UnicodeRange> }
pub struct FontRequest { families: Vec<FamilyName>, weight: u16,
    style: FontStyle, stretch: StretchClass, size_px: f32 }
pub struct FontDatabase { families: HashMap<String, Vec<Arc<LoadedFace>>>,
    cache: LruCache<FontKey, Arc<LoadedFace>>, provider: Box<dyn FontProvider> }
pub struct FallbackChain { ordered: Vec<Arc<LoadedFace>>,
                           last_resort: Arc<LoadedFace> }
pub struct FontRun { bytes: Range<usize>, face: Arc<LoadedFace>, size_px: f32 }
pub enum FaceState { Unloaded, Loading, Loaded, Failed } // CSS Font Loading L3
pub enum FontDisplay { Block, Swap, Fallback, Optional, Auto }
```

`FamilyName` is `Named(String)` or a generic (`serif`, `sans-serif`,
`monospace`, `cursive`, `fantasy`, `system-ui`). `CmapCoverage` exposes
`contains(char)` and `glyph_id(char)`; cmap formats 4/12 first.

## 5. Key algorithms

- **Family matching (CSS Fonts 4):** families in order; per family pick
  style, then stretch, then weight by the spec distance rules; generics via
  `FontProvider`. O(F) per family.
- **`unicode-range` pruning:** sorted ranges, binary search O(log R).
- **Per-character fallback:** matched face -> chain -> last resort; cmap
  lookup O(log T); splitting n chars is O(n*K*log T), K = chain length; runs
  are maximal and offset-monotone.
- **Loading/caching:** one parse per `FontKey`, O(file bytes) with a size cap;
  LRU by decoded bytes; `FontDisplay` periods take a clock trait so tests are
  deterministic.
- **Run integration:** layout measures runs via `TextMeasurer`; shaping slots
  behind the same seam later (B23/B24 depend on it).

Fallback cuts only at grapheme-cluster boundaries (UAX #29); clusters never
split across faces.

## 6. Interfaces to neighboring subsystems

| Direction | Party | Contract |
| --- | --- | --- |
| called by | `gudea-engine` | computed font props -> `FontRequest`; `@font-face` -> web faces |
| called by | `gudea-layout` | `FontRequest` + text -> `Vec<FontRun>`; runs via `TextMeasurer` |
| called by | `gudea-renderer`, `gudea-webapi` (planned) | face + glyph ids; CSS Font Loading API (`document.fonts`) state |
| calls | `gudea-platform` (`FontProvider`) | enumerate families, open face bytes |
| calls | `gudea-network` (`FontFetcher`, wired in `gudea-engine`) | fetch `@font-face` URLs (WHATWG URL Standard) |

## 7. Testing strategy

- **Unit:** synthetic sfnt fixtures built byte-by-byte (table directory,
  cmap 4/12, hhea/hmtx); no bundled third-party font binaries.
- **Conformance:** CSS Fonts 4 matching and `unicode-range` grammar
  (`U+0041-005A`, wildcards); CSS Font Loading Module Level 3 states
  (`unloaded/loading/loaded/failed`, `document.fonts.ready`); WOFF/WOFF 2.0
  (W3C) deferred with their codecs.
- **Property:** fallback partitions the input byte range; `contains` agrees
  with enumerated cmap entries; matching deterministic and idempotent; runs
  never cut mid-cluster. Harness per `dependencies.md`.
- **Integration:** `FontMeasurer` widths in `gudea-layout` tests; reftests
  arrive with the renderer.

## 8. Risks and open questions

1. WOFF 2.0 needs Brotli — breaks std-only; v1 targets plain sfnt (ISO/IEC
   14496-22), defers WOFF pending a `dependencies.md` decision.
2. Font files are hostile input parsed in content processes: bounds-checked
   parsing, fuzz target, size caps, worker threads.
3. Shaping seam: raw hmtx advances until GSUB/GPOS; cluster-safe splitting
   (UAX #29) must land before shaping.
4. Mixed-face line metrics (first face vs per-run max) affect line height and
   baselines (B23 `vertical-align` dependency) — unresolved.
5. Synthetic bold/oblique vs nearest face is open policy; variable fonts
   (`fvar`, `font-variation-settings`) deferred; test fonts stay synthetic.

## 9. Milestones to a first working version

| M | Deliverable |
| --- | --- |
| M1 | `gudea-fonts` skeleton: sfnt container, cmap 4/12, metrics tables, tests |
| M2 | `FontDatabase` + `FontProvider`; `gudea-platform::sysfonts`; matching |
| M3 | `@font-face` parsing, `FontFetcher` path, `FontDisplay` state machine |
| M4 | Fallback chains, cluster-safe run splitting, `FontMeasurer` in layout |
| M5 | Property/conformance tests, fuzz target; gaps in `documentation/status.md` |

Status: Planned
