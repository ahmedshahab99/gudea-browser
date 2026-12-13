//! PDF text extraction and document model (Phase 1: text only, no painting).
//!
//! [`extract_pdf_text`] turns the bytes of an **uncompressed, unencrypted,
//! classic-cross-reference PDF** into a [`PdfDocument`] of pages and
//! positioned text runs. [`pdf_text`] is the convenience form that lays the
//! runs out as plain text. Nothing here rasterizes, paints, writes files or
//! touches the network.
//!
//! # Supported subset (honest, byte-level)
//!
//! * `%PDF-` header within the first [`MAX_HEADER_SCAN`] bytes (leading junk
//!   before the header is tolerated, as the format allows); the version is
//!   the digit/`.` token after `%PDF-`, or `"unknown"` when absent.
//! * Classic `xref` tables reached from a `startxref` in the last
//!   [`MAX_STARTXREF_SCAN`] bytes, followed by one `trailer` dictionary.
//!   `/Root` (an indirect reference) is required; `/Size` and `/Info` are
//!   optional and ignored. Only one cross-reference section is read.
//! * Indirect objects of the simple form `N G obj … endobj`, including
//!   streams whose `/Length` is either a number or an indirect reference.
//! * The catalog → `/Pages` → `/Kids` page tree, walked in document order.
//!   `/Count` is **never trusted** (not even read): the traversal itself is
//!   the source of truth. `/Resources` and `/MediaBox` inherit down the tree
//!   per the specification (a node's own entry replaces the inherited one).
//! * Page content as one stream or an array of streams, concatenated with a
//!   newline between stream bodies.
//! * A small PDF-syntax tokenizer for content streams: literal strings with
//!   the `\n \r \t \b \f \( \) \\ \ddd` escapes and balanced parentheses,
//!   hex strings, names (with `#xx` escapes), numbers, arrays, dictionaries,
//!   `%` comments, and inline images (`ID … EI` bodies are skipped).
//! * Text operators `BT`, `ET`, `Tf`, `Td`, `TD`, `Tm`, `T*`, `TL`, `Tj`,
//!   `TJ`, `'` and `"`. Text position is tracked from the **translation
//!   only** of the text/line matrices (`Td`/`TD`/`Tm`/`T*`); rotation, skew
//!   and glyph advances are ignored, so runs are reported at the position
//!   of their show operator and consecutive shows do not move right.
//! * Text is decoded **byte by byte as Latin-1**: bytes `0x20..=0x7E` and
//!   `0xA0..=0xFF` map to the same Unicode code points; all other bytes (C0
//!   controls, DEL, C1 controls) are dropped. Font encodings are not read.
//! * Each page also records the `/Font` resource names it declares (keys of
//!   `/Resources /Font`); they are informational only — text decoding never
//!   uses them.
//!
//! # Explicitly unsupported (typed errors, never guesses)
//!
//! * **Compressed streams** — any `/Filter` (including `/FlateDecode`) is
//!   [`PdfError::UnsupportedFilter`]. This crate has no zlib inflate
//!   dependency and adding one is outside this milestone; only raw
//!   (unfiltered) streams are read.
//! * **Cross-reference streams** (`/Type /XRef`, `/XRefStm`, or a
//!   `startxref` that points at an indirect object) —
//!   [`PdfError::UnsupportedXrefStream`].
//! * **Incremental updates** (`/Prev` in the trailer) —
//!   [`PdfError::UnsupportedIncrementalUpdate`]. Earlier xref sections are
//!   never merged.
//! * **Object streams** (`/Type /ObjStm`, PDF 1.5+): an object stored there
//!   has no classic xref entry and is reported as
//!   [`PdfError::MissingObject`]; objects that carry a direct xref offset are
//!   still read normally.
//! * **Encryption**: a trailer `/Encrypt` entry (direct or indirect) is
//!   [`PdfError::Encrypted`].
//! * **Type0/CID fonts, `ToUnicode` CMaps, embedded font programs** — text
//!   is byte-level Latin-1 only; no glyph mapping or shaping happens.
//! * **Text placement fidelity**: rotation/skew (`Tm` a b c d), glyph
//!   advances, kerning adjustments inside `TJ`, word/character spacing,
//!   rendering modes, and text clipping do not influence the reported runs.
//!   `TJ` numeric adjustments are ignored (no spaces are synthesized).
//! * **Inheritance gaps**: `/CropBox`/`/Rotate` are ignored (`/MediaBox`
//!   decides the reported size); annotations, form XObjects, outlines and
//!   metadata are not read.
//!
//! # Limits (defensive, enforced before allocation)
//!
//! | Limit | Value | Constant |
//! | --- | --- | --- |
//! | pages per document | 512 | [`MAX_PAGES`] |
//! | page-tree depth | 64 | [`MAX_PAGE_TREE_DEPTH`] |
//! | bytes per stream | 8 MiB | [`MAX_STREAM_BYTES`] |
//! | stream bytes per document | 64 MiB | [`MAX_TOTAL_STREAM_BYTES`] |
//! | text runs per document | 100 000 | [`MAX_TEXT_RUNS`] |
//!
//! Cross-reference subsections, value nesting, array/dictionary sizes,
//! string lengths, reference chains and content-stream token counts are also
//! capped (private constants below). Exceeding any limit is a typed error;
//! hostile input never panics, loops or allocates without a bound.
//!
//! # Text layout rules for [`pdf_text`]
//!
//! 1. Runs are sorted by **descending `y`, then ascending `x`**
//!    (`f64::total_cmp`, stable sort, so runs sharing a position keep parse
//!    order).
//! 2. Two runs belong to the same line only when their `y` values are
//!    **bit-identical** (no epsilon is applied).
//! 3. Runs within a line are joined with exactly one space; empty runs are
//!    dropped.
//! 4. Lines are joined with `\n`; pages with no text contribute nothing.
//! 5. Distinct pages are separated by a **blank line** (`\n\n`), i.e. one
//!    empty line between page texts — never a form feed.
//! 6. The result ends with exactly one trailing `\n` when it is not empty;
//!    a document without text yields `""`.
//!
//! This is deterministic and documented, but it is *not* a page-image
//! layout: columns, tables and multi-column reading order are not
//! reconstructed.

use std::collections::HashSet;
use std::fmt;

/// Maximum number of pages collected from one document.
pub const MAX_PAGES: usize = 512;

/// Maximum depth of the page tree below the catalog's `/Pages` node.
pub const MAX_PAGE_TREE_DEPTH: usize = 64;

/// Maximum decoded bytes of a single stream.
pub const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

/// Maximum decoded stream bytes summed over one document.
pub const MAX_TOTAL_STREAM_BYTES: usize = 64 * 1024 * 1024;

/// Maximum number of text runs emitted for one document.
pub const MAX_TEXT_RUNS: usize = 100_000;

/// How far into the file the `%PDF-` header may appear.
const MAX_HEADER_SCAN: usize = 1024;

/// How far before the end of the file `startxref` may appear.
const MAX_STARTXREF_SCAN: usize = 2048;

/// Maximum nesting of dictionaries/arrays inside one value.
const MAX_VALUE_DEPTH: usize = 32;

/// Maximum chain of indirect references (`/Length 4 0 R` pointing at a ref).
const MAX_REF_CHAIN: usize = 8;

/// Maximum object number (and xref vector length) a document may address.
const MAX_XREF_OBJECTS: u64 = 262_144;

/// Maximum elements of one parsed array.
const MAX_ARRAY_ELEMENTS: usize = 65_536;

/// Maximum entries of one parsed dictionary.
const MAX_DICT_ENTRIES: usize = 4096;

/// Maximum decoded length of one literal or hex string.
const MAX_STRING_BYTES: usize = 1024 * 1024;

/// Maximum decoded length of one name.
const MAX_NAME_BYTES: usize = 1024;

/// Maximum length of one bare token (operator or keyword).
const MAX_KEYWORD_BYTES: usize = 64;

/// Maximum tokens parsed from one page content stream.
const MAX_CONTENT_TOKENS: usize = 1_000_000;

/// Maximum operands buffered between two content-stream operators.
const MAX_OPERANDS: usize = 4096;

/// Maximum font resource names recorded for one page.
const MAX_FONTS: usize = 256;

/// One positioned text run, exactly as the content stream placed it.
///
/// `x`/`y` are the translation of the text matrix at the moment of the show
/// operator, in PDF user-space units with the origin at the bottom-left of
/// the page (rotation and skew are ignored — see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfTextRun {
    /// Zero-based index of the page this run belongs to.
    pub page_index: usize,
    /// Horizontal position (text-matrix translation `e`).
    pub x: f64,
    /// Vertical position (text-matrix translation `f`).
    pub y: f64,
    /// Decoded text of the run (never empty; empty shows are dropped).
    pub text: String,
}

/// One page of the extracted document model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PdfPage {
    /// Text runs in content-stream emission order (unsorted; [`pdf_text`]
    /// sorts a copy for layout).
    pub runs: Vec<PdfTextRun>,
    /// `/MediaBox` width in user-space units, when a usable one was found.
    pub width: Option<f64>,
    /// `/MediaBox` height in user-space units, when a usable one was found.
    pub height: Option<f64>,
    /// Names declared under `/Resources /Font` (informational only).
    pub fonts: Vec<String>,
}

/// The extracted document model: the PDF version string plus every page in
/// document order.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfDocument {
    /// The `%PDF-` version token, e.g. `"1.4"`, or `"unknown"`.
    pub version: String,
    pages: Vec<PdfPage>,
}

impl PdfDocument {
    /// Number of pages collected from the page tree.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// All pages, in document order.
    pub fn pages(&self) -> &[PdfPage] {
        &self.pages
    }

    /// Lays the extracted runs out as plain text using the documented rules
    /// in the module docs (`-y`, then `x` ordering; blank line between
    /// pages; one trailing newline).
    pub fn text(&self) -> String {
        let mut page_texts: Vec<String> = Vec::new();
        for page in &self.pages {
            let text = page_text(page);
            if !text.is_empty() {
                page_texts.push(text);
            }
        }
        if page_texts.is_empty() {
            return String::new();
        }
        let mut text = page_texts.join("\n\n");
        text.push('\n');
        text
    }
}

/// Why a PDF could not be read.
///
/// Every variant is a *typed* refusal: this reader never guesses past a
/// feature it does not implement. The messages are meant to be printed
/// verbatim after a `gudea pdf: ` prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    /// No `%PDF-` header in the first [`MAX_HEADER_SCAN`] bytes.
    NotPdf,
    /// No usable `startxref` token near the end of the file.
    MissingStartXref,
    /// The `startxref` value points outside the file.
    BadStartXref { offset: u64 },
    /// A cross-reference stream (PDF 1.5+) was found; only classic tables
    /// are read.
    UnsupportedXrefStream,
    /// The trailer chains to an earlier section with `/Prev` (incremental
    /// update); sections are never merged.
    UnsupportedIncrementalUpdate,
    /// The cross-reference table ended without a `trailer` dictionary.
    MissingTrailer,
    /// The trailer has no `/Root` indirect reference.
    MissingRoot,
    /// A trailer `/Encrypt` entry is present; encrypted files are unsupported.
    Encrypted,
    /// The cross-reference table or its trailer is malformed.
    MalformedXref { detail: String },
    /// An object's cross-reference offset does not lead to that object.
    BadObjectOffset { object: u64, offset: u64 },
    /// The object has no usable cross-reference entry (free, absent, or
    /// stored in an unsupported object stream).
    MissingObject { object: u64, generation: u32 },
    /// An object body could not be parsed.
    MalformedObject { object: u64, detail: String },
    /// The trailer `/Root` is not a `/Type /Catalog` dictionary.
    InvalidCatalog,
    /// A page-tree node is malformed or inconsistent.
    MalformedPageTree { object: u64, detail: String },
    /// A page-tree node declares a `/Type` this reader does not understand.
    UnsupportedPageNode { object: u64, kind: String },
    /// The page tree is deeper than [`MAX_PAGE_TREE_DEPTH`].
    PageTreeTooDeep,
    /// The page tree contains a cycle.
    PageTreeCycle,
    /// The document has more than [`MAX_PAGES`] pages.
    TooManyPages { limit: usize },
    /// A stream uses `/Filter`; only raw, unfiltered streams are supported.
    UnsupportedFilter { filter: String },
    /// A stream (or a page's concatenated content) exceeds
    /// [`MAX_STREAM_BYTES`].
    StreamTooLarge { object: u64, length: u64 },
    /// Stream data over the whole document exceeds
    /// [`MAX_TOTAL_STREAM_BYTES`].
    TotalStreamBytesExceeded,
    /// A stream `/Length` is missing, negative or out of bounds.
    BadStreamLength { object: u64 },
    /// The document produces more than [`MAX_TEXT_RUNS`] text runs.
    TooManyTextRuns { limit: usize },
    /// A page content stream could not be tokenized.
    MalformedContent { page: usize, detail: String },
}

impl PdfError {
    /// The exact human-readable line for this error (no trailing newline).
    pub fn message(&self) -> String {
        match self {
            PdfError::NotPdf => {
                format!("not a PDF file (no %PDF- header in the first {MAX_HEADER_SCAN} bytes)")
            }
            PdfError::MissingStartXref => {
                format!("no usable startxref in the last {MAX_STARTXREF_SCAN} bytes")
            }
            PdfError::BadStartXref { offset } => {
                format!("startxref offset {offset} is outside the file")
            }
            PdfError::UnsupportedXrefStream => {
                "cross-reference streams (PDF 1.5+) are not supported".to_string()
            }
            PdfError::UnsupportedIncrementalUpdate => {
                "incremental updates (/Prev) are not supported".to_string()
            }
            PdfError::MissingTrailer => {
                "cross-reference table has no trailer dictionary".to_string()
            }
            PdfError::MissingRoot => {
                "trailer has no /Root indirect reference".to_string()
            }
            PdfError::Encrypted => "encrypted PDFs are not supported".to_string(),
            PdfError::MalformedXref { detail } => {
                format!("malformed cross-reference table: {detail}")
            }
            PdfError::BadObjectOffset { object, offset } => {
                format!("object {object} is not at its cross-reference offset {offset}")
            }
            PdfError::MissingObject {
                object,
                generation,
            } => format!(
                "object {object} {generation} R is missing or stored in an unsupported object stream"
            ),
            PdfError::MalformedObject { object, detail } => {
                format!("object {object}: {detail}")
            }
            PdfError::InvalidCatalog => {
                "trailer /Root is not a /Type /Catalog dictionary".to_string()
            }
            PdfError::MalformedPageTree { object, detail } => {
                format!("page tree object {object}: {detail}")
            }
            PdfError::UnsupportedPageNode { object, kind } => {
                format!("page tree object {object} has unsupported /Type /{kind}")
            }
            PdfError::PageTreeTooDeep => {
                format!("page tree is deeper than {MAX_PAGE_TREE_DEPTH} levels")
            }
            PdfError::PageTreeCycle => "page tree contains a cycle".to_string(),
            PdfError::TooManyPages { limit } => {
                format!("the document has more than {limit} pages")
            }
            PdfError::UnsupportedFilter { filter } => format!(
                "stream filter /{filter} is not supported (only uncompressed streams are read)"
            ),
            PdfError::StreamTooLarge { object, length } => format!(
                "stream data of object {object} is {length} bytes, over the {MAX_STREAM_BYTES}-byte per-stream cap"
            ),
            PdfError::TotalStreamBytesExceeded => format!(
                "document stream data exceeds the {MAX_TOTAL_STREAM_BYTES}-byte total cap"
            ),
            PdfError::BadStreamLength { object } => {
                format!("stream object {object} has an unusable /Length")
            }
            PdfError::TooManyTextRuns { limit } => {
                format!("the document produces more than {limit} text runs")
            }
            PdfError::MalformedContent { page, detail } => {
                format!("page {page}: malformed content stream: {detail}")
            }
        }
    }
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for PdfError {}

/// Extracts the document model from PDF bytes.
///
/// See the module docs for the supported subset, the explicit unsupported
/// features (each one a typed [`PdfError`]) and the enforced limits.
pub fn extract_pdf_text(bytes: &[u8]) -> Result<PdfDocument, PdfError> {
    let version = locate_header(bytes)?;
    let xref_offset = find_startxref(bytes)?;
    let (xref, trailer) = parse_xref(bytes, xref_offset)?;

    if trailer.get("Encrypt").is_some() {
        return Err(PdfError::Encrypted);
    }
    if trailer.get("XRefStm").is_some() {
        return Err(PdfError::UnsupportedXrefStream);
    }
    if trailer.get("Prev").is_some() {
        return Err(PdfError::UnsupportedIncrementalUpdate);
    }
    let Some(Obj::Ref(root_number, root_generation)) = trailer.get("Root") else {
        return Err(PdfError::MissingRoot);
    };
    let (root_number, root_generation) = (*root_number, *root_generation);

    let mut parser = PdfParser {
        data: bytes,
        xref,
        stream_bytes: 0,
    };
    let root = parser.object(root_number, root_generation, 0)?;
    let Some(catalog) = root.as_dict() else {
        return Err(PdfError::InvalidCatalog);
    };
    match catalog.get("Type") {
        None => {}
        Some(Obj::Name(kind)) if kind == "Catalog" => {}
        _ => return Err(PdfError::InvalidCatalog),
    }
    let Some(pages) = catalog.get("Pages") else {
        return Err(PdfError::InvalidCatalog);
    };
    let resolved = parser.resolve(pages, 0)?;
    let Some(pages_dict) = resolved.value.as_dict() else {
        return Err(PdfError::MalformedPageTree {
            object: resolved.number,
            detail: "/Pages is not a dictionary".to_string(),
        });
    };
    let mut collector = PageCollector::default();
    collector.visit(
        &mut parser,
        resolved.number,
        pages_dict,
        Inherited::default(),
        0,
    )?;
    Ok(PdfDocument {
        version,
        pages: collector.pages,
    })
}

/// Extracts PDF text and lays it out with the module's documented rules.
///
/// Equivalent to `extract_pdf_text(bytes)?.text()`.
pub fn pdf_text(bytes: &[u8]) -> Result<String, PdfError> {
    Ok(extract_pdf_text(bytes)?.text())
}

// ---------------------------------------------------------------------------
// header and startxref
// ---------------------------------------------------------------------------

/// Finds `%PDF-` (allowing leading junk) and returns the version token.
fn locate_header(data: &[u8]) -> Result<String, PdfError> {
    let scan = data.get(..data.len().min(MAX_HEADER_SCAN)).unwrap_or(data);
    let Some(index) = find_subsequence(scan, b"%PDF-") else {
        return Err(PdfError::NotPdf);
    };
    let mut version = String::new();
    let mut cursor = index + b"%PDF-".len();
    while version.len() < 8 {
        match data.get(cursor) {
            Some(&byte) if byte.is_ascii_digit() || byte == b'.' => {
                version.push(byte as char);
                cursor += 1;
            }
            _ => break,
        }
    }
    if version.is_empty() {
        version.push_str("unknown");
    }
    Ok(version)
}

/// Finds the last `startxref` near the end of the file and returns the
/// offset it names, validated to point inside the file.
fn find_startxref(data: &[u8]) -> Result<usize, PdfError> {
    let window_start = data.len().saturating_sub(MAX_STARTXREF_SCAN);
    let Some(window) = data.get(window_start..) else {
        return Err(PdfError::MissingStartXref);
    };
    let Some(index) = rfind_subsequence(window, b"startxref") else {
        return Err(PdfError::MissingStartXref);
    };
    let mut lexer = Lexer::new(data, window_start + index + b"startxref".len());
    lexer.skip_ws();
    let offset = lexer.parse_uint().map_err(|_| PdfError::MissingStartXref)?;
    let offset = usize::try_from(offset).map_err(|_| PdfError::BadStartXref { offset })?;
    if offset >= data.len() {
        return Err(PdfError::BadStartXref {
            offset: offset as u64,
        });
    }
    Ok(offset)
}

// ---------------------------------------------------------------------------
// cross-reference table
// ---------------------------------------------------------------------------

/// One in-use cross-reference entry.
#[derive(Debug, Clone, Copy)]
struct XrefEntry {
    offset: u64,
    generation: u32,
}

/// Parses the classic `xref` table at `offset` plus its trailer dictionary.
fn parse_xref(data: &[u8], offset: usize) -> Result<(Vec<Option<XrefEntry>>, Dict), PdfError> {
    let mut lexer = Lexer::new(data, offset);
    lexer.skip_ws();
    if !lexer.at_keyword("xref") {
        // A PDF 1.5+ cross-reference stream is an indirect object here.
        if matches!(lexer.peek(), Some(b'0'..=b'9')) {
            return Err(PdfError::UnsupportedXrefStream);
        }
        return Err(PdfError::MalformedXref {
            detail: "startxref does not point at an 'xref' keyword".to_string(),
        });
    }
    lexer.pos += b"xref".len();

    let mut entries: Vec<Option<XrefEntry>> = Vec::new();
    loop {
        lexer.skip_ws();
        if lexer.eof() {
            return Err(PdfError::MalformedXref {
                detail: "cross-reference table ends without a trailer".to_string(),
            });
        }
        if lexer.at_keyword("trailer") {
            lexer.pos += b"trailer".len();
            let trailer = lexer
                .parse_value(0)
                .map_err(|error| PdfError::MalformedXref {
                    detail: error.message().to_string(),
                })?;
            let Obj::Dict(trailer) = trailer else {
                return Err(PdfError::MissingTrailer);
            };
            return Ok((entries, trailer));
        }

        let start = lexer.parse_uint().map_err(|_| PdfError::MalformedXref {
            detail: "bad cross-reference subsection header".to_string(),
        })?;
        lexer.skip_ws();
        let count = lexer.parse_uint().map_err(|_| PdfError::MalformedXref {
            detail: "bad cross-reference subsection count".to_string(),
        })?;
        let end = start
            .checked_add(count)
            .ok_or_else(|| PdfError::MalformedXref {
                detail: "cross-reference subsection overflows".to_string(),
            })?;
        if end > MAX_XREF_OBJECTS {
            return Err(PdfError::MalformedXref {
                detail: format!(
                    "cross-reference subsection reaches object {end}, over the {MAX_XREF_OBJECTS} cap"
                ),
            });
        }
        let size = usize::try_from(end).map_err(|_| PdfError::MalformedXref {
            detail: "cross-reference subsection is too large for this platform".to_string(),
        })?;
        if entries.len() < size {
            entries.resize(size, None);
        }
        for index in 0..count {
            lexer.skip_ws();
            let entry_offset = lexer.parse_uint().map_err(|_| PdfError::MalformedXref {
                detail: "bad cross-reference entry offset".to_string(),
            })?;
            lexer.skip_ws();
            let generation = lexer.parse_uint().map_err(|_| PdfError::MalformedXref {
                detail: "bad cross-reference entry generation".to_string(),
            })?;
            lexer.skip_ws();
            let Some(kind) = lexer.advance() else {
                return Err(PdfError::MalformedXref {
                    detail: "cross-reference entry ends early".to_string(),
                });
            };
            let object = start + index;
            let Some(slot) = usize::try_from(object)
                .ok()
                .and_then(|index| entries.get_mut(index))
            else {
                return Err(PdfError::MalformedXref {
                    detail: "cross-reference entry is out of range".to_string(),
                });
            };
            match kind {
                b'n' => {
                    let generation =
                        u32::try_from(generation).map_err(|_| PdfError::MalformedXref {
                            detail: "object generation is out of range".to_string(),
                        })?;
                    *slot = Some(XrefEntry {
                        offset: entry_offset,
                        generation,
                    });
                }
                b'f' => *slot = None,
                _ => {
                    return Err(PdfError::MalformedXref {
                        detail: "cross-reference entry type is neither 'n' nor 'f'".to_string(),
                    })
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// indirect objects
// ---------------------------------------------------------------------------

/// An indirect object resolved to its owning object number (`0` when the
/// value was direct).
struct Resolved {
    number: u64,
    value: Obj,
}

/// Reads indirect objects through the cross-reference table.
struct PdfParser<'a> {
    data: &'a [u8],
    xref: Vec<Option<XrefEntry>>,
    stream_bytes: usize,
}

impl<'a> PdfParser<'a> {
    /// Parses object `number` at its cross-reference offset.
    fn object(&mut self, number: u64, generation: u32, depth: usize) -> Result<Obj, PdfError> {
        if depth > MAX_REF_CHAIN {
            return Err(PdfError::MalformedObject {
                object: number,
                detail: "reference chain is too deep".to_string(),
            });
        }
        let index = usize::try_from(number).map_err(|_| PdfError::MissingObject {
            object: number,
            generation,
        })?;
        let Some(entry) = self.xref.get(index).copied().flatten() else {
            return Err(PdfError::MissingObject {
                object: number,
                generation,
            });
        };
        if entry.generation != generation {
            return Err(PdfError::MissingObject {
                object: number,
                generation,
            });
        }
        let offset = usize::try_from(entry.offset).map_err(|_| PdfError::BadObjectOffset {
            object: number,
            offset: entry.offset,
        })?;
        if offset >= self.data.len() {
            return Err(PdfError::BadObjectOffset {
                object: number,
                offset: entry.offset,
            });
        }

        let mut lexer = Lexer::new(self.data, offset);
        lexer.skip_ws();
        let bad_offset = PdfError::BadObjectOffset {
            object: number,
            offset: entry.offset,
        };
        let header_number = lexer.parse_uint().map_err(|_| bad_offset.clone())?;
        lexer.skip_ws();
        let header_generation = lexer.parse_uint().map_err(|_| bad_offset.clone())?;
        lexer.skip_ws();
        if header_number != number
            || header_generation != u64::from(generation)
            || !lexer.at_keyword("obj")
        {
            return Err(bad_offset);
        }
        lexer.pos += b"obj".len();

        let value = lexer
            .parse_value(0)
            .map_err(|error| PdfError::MalformedObject {
                object: number,
                detail: error.message().to_string(),
            })?;
        lexer.skip_ws();
        if lexer.at_keyword("stream") {
            let Obj::Dict(dict) = value else {
                return Err(PdfError::MalformedObject {
                    object: number,
                    detail: "stream keyword after a non-dictionary object".to_string(),
                });
            };
            let data = self.read_stream(&mut lexer, number, &dict, depth)?;
            return Ok(Obj::Stream { dict, data });
        }
        Ok(value)
    }

    /// Reads the raw (unfiltered) body of a stream object.
    fn read_stream(
        &mut self,
        lexer: &mut Lexer<'_>,
        object: u64,
        dict: &Dict,
        depth: usize,
    ) -> Result<Vec<u8>, PdfError> {
        lexer.pos += b"stream".len();
        match lexer.peek() {
            Some(b'\r') => {
                lexer.pos += 1;
                if lexer.peek() == Some(b'\n') {
                    lexer.pos += 1;
                }
            }
            Some(b'\n') => lexer.pos += 1,
            _ => {}
        }
        let start = lexer.pos;
        let length = match dict.get("Length") {
            Some(Obj::Number(value)) => Some(*value),
            Some(Obj::Ref(number, generation)) => {
                let resolved = self.object(*number, *generation, depth + 1)?;
                match resolved {
                    Obj::Number(value) => Some(value),
                    _ => return Err(PdfError::BadStreamLength { object }),
                }
            }
            _ => None,
        };
        let data = match length {
            Some(value) if value.is_finite() && value >= 0.0 => {
                if value > MAX_STREAM_BYTES as f64 {
                    return Err(PdfError::StreamTooLarge {
                        object,
                        length: value as u64,
                    });
                }
                let length = value as usize;
                let Some(end) = start.checked_add(length) else {
                    return Err(PdfError::BadStreamLength { object });
                };
                let Some(data) = self.data.get(start..end) else {
                    return Err(PdfError::BadStreamLength { object });
                };
                data.to_vec()
            }
            Some(_) => return Err(PdfError::BadStreamLength { object }),
            None => {
                // A missing /Length is recoverable only by finding endstream
                // within the per-stream cap; otherwise it is a typed error.
                let haystack = self.data.get(start..).unwrap_or(&[]);
                let Some(window) = haystack.get(..haystack.len().min(MAX_STREAM_BYTES)) else {
                    return Err(PdfError::BadStreamLength { object });
                };
                let Some(index) = find_subsequence(window, b"endstream") else {
                    return Err(PdfError::BadStreamLength { object });
                };
                let Some(data) = window.get(..index) else {
                    return Err(PdfError::BadStreamLength { object });
                };
                data.to_vec()
            }
        };
        self.stream_bytes = self.stream_bytes.saturating_add(data.len());
        if self.stream_bytes > MAX_TOTAL_STREAM_BYTES {
            return Err(PdfError::TotalStreamBytesExceeded);
        }
        Ok(data)
    }

    /// Resolves an indirect reference, leaving direct values untouched.
    fn resolve(&mut self, value: &Obj, depth: usize) -> Result<Resolved, PdfError> {
        match value {
            Obj::Ref(number, generation) => {
                if depth > MAX_REF_CHAIN {
                    return Err(PdfError::MalformedObject {
                        object: *number,
                        detail: "reference chain is too deep".to_string(),
                    });
                }
                let value = self.object(*number, *generation, depth)?;
                Ok(Resolved {
                    number: *number,
                    value,
                })
            }
            other => Ok(Resolved {
                number: 0,
                value: other.clone(),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// page tree
// ---------------------------------------------------------------------------

/// Inheritable page-tree attributes (`/Resources`, `/MediaBox`).
#[derive(Default, Clone)]
struct Inherited {
    resources: Option<Obj>,
    media_box: Option<Obj>,
}

/// Walks the page tree in document order and collects [`PdfPage`]s.
#[derive(Default)]
struct PageCollector {
    pages: Vec<PdfPage>,
    visiting: HashSet<u64>,
    runs: usize,
}

impl PageCollector {
    /// Visits one resolved page-tree node, guarding depth and cycles.
    fn visit(
        &mut self,
        parser: &mut PdfParser<'_>,
        number: u64,
        dict: &Dict,
        inherited: Inherited,
        depth: usize,
    ) -> Result<(), PdfError> {
        if depth > MAX_PAGE_TREE_DEPTH {
            return Err(PdfError::PageTreeTooDeep);
        }
        if number != 0 && !self.visiting.insert(number) {
            return Err(PdfError::PageTreeCycle);
        }
        let result = self.visit_node(parser, number, dict, inherited, depth);
        if number != 0 {
            self.visiting.remove(&number);
        }
        result
    }

    fn visit_node(
        &mut self,
        parser: &mut PdfParser<'_>,
        number: u64,
        dict: &Dict,
        inherited: Inherited,
        depth: usize,
    ) -> Result<(), PdfError> {
        match dict.get("Type") {
            Some(Obj::Name(kind)) if kind == "Pages" => {
                self.visit_pages(parser, number, dict, inherited, depth)
            }
            Some(Obj::Name(kind)) if kind == "Page" => {
                self.visit_page(parser, number, dict, inherited, depth)
            }
            Some(Obj::Name(kind)) => Err(PdfError::UnsupportedPageNode {
                object: number,
                kind: kind.clone(),
            }),
            Some(_) => Err(PdfError::MalformedPageTree {
                object: number,
                detail: "/Type is not a name".to_string(),
            }),
            // A /Kids array is the only marker a lenient reader can use when
            // /Type is missing; everything else is treated as a page.
            None if dict.get("Kids").is_some() => {
                self.visit_pages(parser, number, dict, inherited, depth)
            }
            None => self.visit_page(parser, number, dict, inherited, depth),
        }
    }

    fn visit_pages(
        &mut self,
        parser: &mut PdfParser<'_>,
        number: u64,
        dict: &Dict,
        inherited: Inherited,
        depth: usize,
    ) -> Result<(), PdfError> {
        let Some(kids) = dict.get("Kids") else {
            return Err(PdfError::MalformedPageTree {
                object: number,
                detail: "/Pages node has no /Kids array".to_string(),
            });
        };
        let kids = parser.resolve(kids, 0)?.value;
        let Obj::Array(kids) = kids else {
            return Err(PdfError::MalformedPageTree {
                object: number,
                detail: "/Kids is not an array".to_string(),
            });
        };
        for kid in &kids {
            let resolved = parser.resolve(kid, 0)?;
            let Some(kid_dict) = resolved.value.as_dict() else {
                return Err(PdfError::MalformedPageTree {
                    object: number,
                    detail: "a /Kids entry is not a dictionary".to_string(),
                });
            };
            let child_inherited = Inherited {
                resources: kid_dict
                    .get("Resources")
                    .cloned()
                    .or_else(|| inherited.resources.clone()),
                media_box: kid_dict
                    .get("MediaBox")
                    .cloned()
                    .or_else(|| inherited.media_box.clone()),
            };
            self.visit(
                parser,
                resolved.number,
                kid_dict,
                child_inherited,
                depth + 1,
            )?;
        }
        Ok(())
    }

    fn visit_page(
        &mut self,
        parser: &mut PdfParser<'_>,
        number: u64,
        dict: &Dict,
        inherited: Inherited,
        _depth: usize,
    ) -> Result<(), PdfError> {
        if self.pages.len() >= MAX_PAGES {
            return Err(PdfError::TooManyPages { limit: MAX_PAGES });
        }
        let page_index = self.pages.len();

        let resources = match dict.get("Resources") {
            Some(value) => Some(parser.resolve(value, 0)?.value),
            None => inherited.resources,
        };
        let mut fonts = Vec::new();
        if let Some(resources) = resources.as_ref().and_then(Obj::as_dict) {
            if let Some(font) = resources.get("Font") {
                let font = parser.resolve(font, 0)?.value;
                if let Some(font_dict) = font.as_dict() {
                    for key in font_dict.keys() {
                        if fonts.len() >= MAX_FONTS {
                            break;
                        }
                        fonts.push(key.to_string());
                    }
                }
            }
        }

        let media_box = match dict.get("MediaBox") {
            Some(value) => Some(value.clone()),
            None => inherited.media_box,
        };
        let mut width = None;
        let mut height = None;
        if let Some(media_box) = media_box.as_ref() {
            let media_box = parser.resolve(media_box, 0)?.value;
            if let Obj::Array(values) = &media_box {
                let coordinates: Option<Vec<f64>> =
                    values.iter().take(4).map(Obj::as_number).collect();
                if let Some([x0, y0, x1, y1]) = coordinates.as_deref() {
                    let box_width = x1 - x0;
                    let box_height = y1 - y0;
                    if box_width.is_finite() && box_width > 0.0 {
                        width = Some(box_width);
                    }
                    if box_height.is_finite() && box_height > 0.0 {
                        height = Some(box_height);
                    }
                }
            }
        }

        let mut content: Vec<u8> = Vec::new();
        if let Some(contents) = dict.get("Contents") {
            let resolved = parser.resolve(contents, 0)?;
            let streams = match resolved.value {
                Obj::Array(items) => {
                    let mut streams = Vec::with_capacity(items.len());
                    for item in &items {
                        streams.push(parser.resolve(item, 0)?);
                    }
                    streams
                }
                other => vec![Resolved {
                    number: resolved.number,
                    value: other,
                }],
            };
            for stream in streams {
                let Obj::Stream { dict, data } = stream.value else {
                    return Err(PdfError::MalformedPageTree {
                        object: number,
                        detail: "/Contents does not reference a stream".to_string(),
                    });
                };
                if let Some(filter) = dict.get("Filter") {
                    return Err(PdfError::UnsupportedFilter {
                        filter: filter_name(filter),
                    });
                }
                if !content.is_empty() {
                    content.push(b'\n');
                }
                content.extend_from_slice(&data);
                if content.len() > MAX_STREAM_BYTES {
                    return Err(PdfError::StreamTooLarge {
                        object: number,
                        length: content.len() as u64,
                    });
                }
            }
        }

        let runs = self.extract_runs(&content, page_index)?;
        self.pages.push(PdfPage {
            runs,
            width,
            height,
            fonts,
        });
        Ok(())
    }

    /// Tokenizes one page's concatenated content and applies the text
    /// operators, emitting positioned runs.
    fn extract_runs(
        &mut self,
        content: &[u8],
        page_index: usize,
    ) -> Result<Vec<PdfTextRun>, PdfError> {
        let mut runs = Vec::new();
        let mut lexer = Lexer::new(content, 0);
        let mut state = TextState::default();
        let mut operands: Vec<Obj> = Vec::new();
        let mut tokens = 0usize;
        loop {
            lexer.skip_ws();
            if lexer.eof() {
                break;
            }
            tokens += 1;
            if tokens > MAX_CONTENT_TOKENS {
                return Err(PdfError::MalformedContent {
                    page: page_index,
                    detail: format!("more than {MAX_CONTENT_TOKENS} tokens"),
                });
            }
            let token = lexer
                .next_content_token()
                .map_err(|error| PdfError::MalformedContent {
                    page: page_index,
                    detail: error.message().to_string(),
                })?;
            match token {
                ContentToken::Operand(value) => {
                    if operands.len() >= MAX_OPERANDS {
                        return Err(PdfError::MalformedContent {
                            page: page_index,
                            detail: "too many operands without an operator".to_string(),
                        });
                    }
                    operands.push(value);
                }
                ContentToken::Operator(operator) => {
                    if operator == "ID" {
                        lexer.skip_inline_image();
                        operands.clear();
                        continue;
                    }
                    self.apply_operator(&operator, &operands, &mut state, page_index, &mut runs)?;
                    operands.clear();
                }
            }
        }
        Ok(runs)
    }

    /// Applies one text operator; unknown operators are ignored by design.
    fn apply_operator(
        &mut self,
        operator: &str,
        operands: &[Obj],
        state: &mut TextState,
        page_index: usize,
        runs: &mut Vec<PdfTextRun>,
    ) -> Result<(), PdfError> {
        match operator {
            "BT" => {
                *state = TextState {
                    in_text: true,
                    ..TextState::default()
                };
            }
            "ET" => state.in_text = false,
            // Font selection is byte-level only: the name and size change
            // nothing about the extracted text.
            "Tf" => {}
            "Td" => {
                if let Some(values) = trailing_numbers(operands, 2) {
                    state.line_x += values[0];
                    state.line_y += values[1];
                    state.x = state.line_x;
                    state.y = state.line_y;
                }
            }
            "TD" => {
                if let Some(values) = trailing_numbers(operands, 2) {
                    state.leading = -values[1];
                    state.line_x += values[0];
                    state.line_y += values[1];
                    state.x = state.line_x;
                    state.y = state.line_y;
                }
            }
            "Tm" => {
                if let Some(values) = trailing_numbers(operands, 6) {
                    // Only the translation (e, f) is tracked; a, b, c, d
                    // (rotation/skew/scale) are deliberately ignored.
                    state.line_x = values[4];
                    state.line_y = values[5];
                    state.x = state.line_x;
                    state.y = state.line_y;
                }
            }
            "T*" => next_line(state),
            "TL" => {
                if let Some(values) = trailing_numbers(operands, 1) {
                    state.leading = values[0];
                }
            }
            "Tj" => {
                if state.in_text {
                    if let Some(bytes) = last_string(operands) {
                        self.show(bytes, page_index, state, runs)?;
                    }
                }
            }
            "TJ" => {
                if state.in_text {
                    if let Some(items) = last_array(operands) {
                        let mut bytes = Vec::new();
                        for item in items {
                            if let Obj::Str(part) = item {
                                bytes.extend_from_slice(part);
                            }
                        }
                        self.show(&bytes, page_index, state, runs)?;
                    }
                }
            }
            "'" => {
                if state.in_text {
                    next_line(state);
                    if let Some(bytes) = last_string(operands) {
                        self.show(bytes, page_index, state, runs)?;
                    }
                }
            }
            "\"" => {
                // aw ac string " — spacing operands are ignored; the line
                // move and the show are what matters for text extraction.
                if state.in_text {
                    next_line(state);
                    if let Some(bytes) = last_string(operands) {
                        self.show(bytes, page_index, state, runs)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Emits one run for `bytes` at the current text position.
    fn show(
        &mut self,
        bytes: &[u8],
        page_index: usize,
        state: &TextState,
        runs: &mut Vec<PdfTextRun>,
    ) -> Result<(), PdfError> {
        let text = decode_latin1(bytes);
        if text.is_empty() {
            return Ok(());
        }
        if self.runs >= MAX_TEXT_RUNS {
            return Err(PdfError::TooManyTextRuns {
                limit: MAX_TEXT_RUNS,
            });
        }
        self.runs += 1;
        runs.push(PdfTextRun {
            page_index,
            x: state.x,
            y: state.y,
            text,
        });
        Ok(())
    }
}

/// Translation-only text state (text matrix and text line matrix).
#[derive(Debug, Clone, Copy, Default)]
struct TextState {
    in_text: bool,
    x: f64,
    y: f64,
    line_x: f64,
    line_y: f64,
    leading: f64,
}

fn next_line(state: &mut TextState) {
    state.line_y -= state.leading;
    state.x = state.line_x;
    state.y = state.line_y;
}

/// The last `count` operands, when they are all numbers.
fn trailing_numbers(operands: &[Obj], count: usize) -> Option<Vec<f64>> {
    let start = operands.len().checked_sub(count)?;
    let values: Option<Vec<f64>> = operands.get(start..)?.iter().map(Obj::as_number).collect();
    values
}

fn last_string(operands: &[Obj]) -> Option<&[u8]> {
    match operands.last() {
        Some(Obj::Str(bytes)) => Some(bytes),
        _ => None,
    }
}

fn last_array(operands: &[Obj]) -> Option<&[Obj]> {
    match operands.last() {
        Some(Obj::Array(items)) => Some(items),
        _ => None,
    }
}

/// Printable-byte Latin-1 decoding: `0x20..=0x7E` and `0xA0..=0xFF` map to
/// the same Unicode code points; C0/C1 controls and DEL are dropped.
fn decode_latin1(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for &byte in bytes {
        let character = match byte {
            0x20..=0x7e | 0xa0..=0xff => byte as char,
            _ => continue,
        };
        text.push(character);
    }
    text
}

/// Renders one page's runs as text (sorted by `-y`, then `x`, grouped by
/// bit-identical `y`, space-joined within a line, newline between lines).
fn page_text(page: &PdfPage) -> String {
    let mut runs: Vec<&PdfTextRun> = page
        .runs
        .iter()
        .filter(|run| !run.text.is_empty())
        .collect();
    runs.sort_by(|left, right| {
        right
            .y
            .total_cmp(&left.y)
            .then_with(|| left.x.total_cmp(&right.x))
    });
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut line_y: Option<f64> = None;
    for run in runs {
        let same_line = line_y.is_some_and(|y| y.to_bits() == run.y.to_bits());
        if !same_line {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            line_y = Some(run.y);
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&run.text);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines.join("\n")
}

/// The `/Filter` value rendered for error messages (`a`, `a,b`, …).
fn filter_name(filter: &Obj) -> String {
    match filter {
        Obj::Name(name) => name.clone(),
        Obj::Array(names) => {
            let mut parts = Vec::with_capacity(names.len());
            for name in names {
                parts.push(match name {
                    Obj::Name(name) => name.clone(),
                    _ => "?".to_string(),
                });
            }
            parts.join(",")
        }
        _ => "unknown".to_string(),
    }
}

// ---------------------------------------------------------------------------
// PDF syntax tokenizer
// ---------------------------------------------------------------------------

/// A parsed PDF value (dictionary entries, arrays, operands).
#[derive(Debug, Clone)]
enum Obj {
    Null,
    /// The `true`/`false` keywords are recognized so they do not derail
    /// parsing, but their value is never needed by this reader.
    Bool,
    Number(f64),
    Name(String),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u64, u32),
    /// A dictionary followed by a `stream … endstream` body.
    Stream {
        dict: Dict,
        data: Vec<u8>,
    },
}

impl Obj {
    fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(dict) | Obj::Stream { dict, .. } => Some(dict),
            _ => None,
        }
    }

    fn as_number(&self) -> Option<f64> {
        match self {
            Obj::Number(value) => Some(*value),
            _ => None,
        }
    }
}

/// An insertion-ordered PDF dictionary. Duplicate keys resolve to the last
/// occurrence (later definitions win, as in the specification).
#[derive(Debug, Clone, Default)]
struct Dict {
    entries: Vec<(String, Obj)>,
}

impl Dict {
    fn get(&self, key: &str) -> Option<&Obj> {
        self.entries
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn keys(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries.iter().map(|(name, _)| name.as_str())
    }
}

/// One content-stream token: an operand value or a bare operator word.
enum ContentToken {
    Operand(Obj),
    Operator(String),
}

/// Why tokenization failed (mapped to a typed [`PdfError`] by the caller).
#[derive(Debug, Clone, Copy)]
enum LexError {
    UnexpectedEof,
    UnexpectedToken,
    NestingTooDeep,
    BadNumber,
    TokenTooLong,
}

impl LexError {
    fn message(self) -> &'static str {
        match self {
            LexError::UnexpectedEof => "unexpected end of data",
            LexError::UnexpectedToken => "unexpected token",
            LexError::NestingTooDeep => "value nesting is too deep",
            LexError::BadNumber => "malformed number",
            LexError::TokenTooLong => "token exceeds its size cap",
        }
    }
}

/// Byte cursor over PDF syntax. It never indexes out of bounds and never
/// allocates without a cap.
struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos: pos.min(data.len()),
        }
    }

    fn eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.data.get(self.pos.checked_add(offset)?).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    /// Skips whitespace, NULs and `%` comments.
    fn skip_ws(&mut self) {
        while let Some(byte) = self.peek() {
            match byte {
                b'\0' | b'\t' | b'\n' | b'\r' | b'\x0c' | b' ' => self.pos += 1,
                b'%' => {
                    self.pos += 1;
                    while let Some(byte) = self.advance() {
                        if byte == b'\n' || byte == b'\r' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    /// True when the bytes at the cursor are exactly `keyword`, followed by
    /// a delimiter (or end of data).
    fn at_keyword(&self, keyword: &str) -> bool {
        let bytes = keyword.as_bytes();
        let Some(end) = self.pos.checked_add(bytes.len()) else {
            return false;
        };
        self.data.get(self.pos..end) == Some(bytes)
            && self.data.get(end).is_none_or(|&byte| is_delimiter(byte))
    }

    fn parse_uint(&mut self) -> Result<u64, LexError> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let Some(digits) = self.data.get(start..self.pos) else {
            return Err(LexError::BadNumber);
        };
        if digits.is_empty() || digits.len() > 20 {
            return Err(LexError::BadNumber);
        }
        let mut value: u64 = 0;
        for &digit in digits {
            value = value
                .checked_mul(10)
                .and_then(|value| value.checked_add(u64::from(digit - b'0')))
                .ok_or(LexError::BadNumber)?;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<f64, LexError> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.pos += 1;
        }
        let integer_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let integer_digits = self.pos - integer_start;
        let mut fraction_digits = 0;
        if matches!(self.peek(), Some(b'.')) {
            self.pos += 1;
            let fraction_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            fraction_digits = self.pos - fraction_start;
        }
        if integer_digits == 0 && fraction_digits == 0 {
            self.pos = start;
            return Err(LexError::BadNumber);
        }
        if self.pos - start > 32 {
            self.pos = start;
            return Err(LexError::BadNumber);
        }
        let Some(raw) = self.data.get(start..self.pos) else {
            self.pos = start;
            return Err(LexError::BadNumber);
        };
        // Rust's float parser wants a digit on both sides of '.', so
        // normalize ".5" -> "0.5" and "4." -> "4.0".
        let mut normalized = String::with_capacity(raw.len() + 2);
        let mut index = 0;
        if matches!(raw.first(), Some(b'+') | Some(b'-')) {
            normalized.push(raw[0] as char);
            index = 1;
        }
        if raw.get(index) == Some(&b'.') {
            normalized.push('0');
        }
        for &byte in raw.get(index..).unwrap_or(&[]) {
            normalized.push(byte as char);
        }
        if normalized.ends_with('.') {
            normalized.push('0');
        }
        normalized.parse::<f64>().map_err(|_| LexError::BadNumber)
    }

    fn parse_name(&mut self) -> Result<String, LexError> {
        if self.peek() != Some(b'/') {
            return Err(LexError::UnexpectedToken);
        }
        self.pos += 1;
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if is_delimiter(byte) {
                break;
            }
            self.pos += 1;
        }
        let Some(raw) = self.data.get(start..self.pos) else {
            return Err(LexError::UnexpectedToken);
        };
        if raw.len() > MAX_NAME_BYTES {
            return Err(LexError::TokenTooLong);
        }
        let mut name = String::with_capacity(raw.len());
        let mut index = 0;
        while index < raw.len() {
            if raw[index] == b'#' {
                let high = raw.get(index + 1).copied().and_then(hex_value);
                let low = raw.get(index + 2).copied().and_then(hex_value);
                if let (Some(high), Some(low)) = (high, low) {
                    name.push((high * 16 + low) as char);
                    index += 3;
                    continue;
                }
            }
            name.push(raw[index] as char);
            index += 1;
        }
        Ok(name)
    }

    fn parse_literal_string(&mut self) -> Result<Vec<u8>, LexError> {
        if self.peek() != Some(b'(') {
            return Err(LexError::UnexpectedToken);
        }
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        loop {
            let Some(byte) = self.advance() else {
                return Err(LexError::UnexpectedEof);
            };
            match byte {
                b'\\' => {
                    let Some(escaped) = self.advance() else {
                        return Err(LexError::UnexpectedEof);
                    };
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'(' => out.push(b'('),
                        b')' => out.push(b')'),
                        b'\\' => out.push(b'\\'),
                        // Backslash before an end-of-line is a continuation.
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut value = u32::from(escaped - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(digit @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(digit - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((value & 0xff) as u8);
                        }
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(b'(');
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b')');
                }
                other => out.push(other),
            }
            if out.len() > MAX_STRING_BYTES {
                return Err(LexError::TokenTooLong);
            }
        }
        Ok(out)
    }

    fn parse_hex_string(&mut self) -> Result<Vec<u8>, LexError> {
        if self.peek() != Some(b'<') {
            return Err(LexError::UnexpectedToken);
        }
        self.pos += 1;
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        loop {
            let Some(byte) = self.advance() else {
                return Err(LexError::UnexpectedEof);
            };
            if byte == b'>' {
                break;
            }
            if is_whitespace(byte) {
                continue;
            }
            let Some(value) = hex_value(byte) else {
                return Err(LexError::UnexpectedToken);
            };
            match high.take() {
                Some(high) => out.push(high * 16 + value),
                None => high = Some(value),
            }
            if out.len() > MAX_STRING_BYTES {
                return Err(LexError::TokenTooLong);
            }
        }
        if let Some(high) = high {
            out.push(high * 16);
        }
        Ok(out)
    }

    /// Reads one bare token (operator or unknown keyword).
    fn parse_keyword(&mut self) -> Result<String, LexError> {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if is_delimiter(byte) {
                break;
            }
            self.pos += 1;
        }
        let Some(raw) = self.data.get(start..self.pos) else {
            return Err(LexError::UnexpectedToken);
        };
        if raw.is_empty() {
            return Err(LexError::UnexpectedToken);
        }
        if raw.len() > MAX_KEYWORD_BYTES {
            return Err(LexError::TokenTooLong);
        }
        Ok(raw.iter().map(|&byte| byte as char).collect())
    }

    fn parse_value(&mut self, depth: usize) -> Result<Obj, LexError> {
        if depth > MAX_VALUE_DEPTH {
            return Err(LexError::NestingTooDeep);
        }
        self.skip_ws();
        match self.peek() {
            Some(b'/') => Ok(Obj::Name(self.parse_name()?)),
            Some(b'(') => Ok(Obj::Str(self.parse_literal_string()?)),
            Some(b'<') if self.peek_at(1) == Some(b'<') => self.parse_dict(depth),
            Some(b'<') => Ok(Obj::Str(self.parse_hex_string()?)),
            Some(b'[') => self.parse_array(depth),
            Some(b't') if self.at_keyword("true") => {
                self.pos += b"true".len();
                Ok(Obj::Bool)
            }
            Some(b'f') if self.at_keyword("false") => {
                self.pos += b"false".len();
                Ok(Obj::Bool)
            }
            Some(b'n') if self.at_keyword("null") => {
                self.pos += b"null".len();
                Ok(Obj::Null)
            }
            Some(byte) if is_number_start(byte) => {
                let number = self.parse_number()?;
                self.try_reference(number)
            }
            Some(_) => Err(LexError::UnexpectedToken),
            None => Err(LexError::UnexpectedEof),
        }
    }

    /// Detects the `N G R` indirect-object form after a number.
    fn try_reference(&mut self, number: f64) -> Result<Obj, LexError> {
        if !(number >= 0.0 && number.fract() == 0.0 && number <= u64::MAX as f64) {
            return Ok(Obj::Number(number));
        }
        let saved = self.pos;
        self.skip_ws();
        let Ok(generation) = self.parse_uint() else {
            self.pos = saved;
            return Ok(Obj::Number(number));
        };
        self.skip_ws();
        if !self.at_keyword("R") {
            self.pos = saved;
            return Ok(Obj::Number(number));
        }
        self.pos += b"R".len();
        let generation = u32::try_from(generation).map_err(|_| LexError::BadNumber)?;
        Ok(Obj::Ref(number as u64, generation))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Obj, LexError> {
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Obj::Array(items));
                }
                None => return Err(LexError::UnexpectedEof),
                Some(_) => {
                    if items.len() >= MAX_ARRAY_ELEMENTS {
                        return Err(LexError::TokenTooLong);
                    }
                    items.push(self.parse_value(depth + 1)?);
                }
            }
        }
    }

    fn parse_dict(&mut self, depth: usize) -> Result<Obj, LexError> {
        self.pos += 2;
        let mut entries = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'>') => {
                    if self.peek_at(1) == Some(b'>') {
                        self.pos += 2;
                        return Ok(Obj::Dict(Dict { entries }));
                    }
                    return Err(LexError::UnexpectedToken);
                }
                None => return Err(LexError::UnexpectedEof),
                Some(b'/') => {
                    if entries.len() >= MAX_DICT_ENTRIES {
                        return Err(LexError::TokenTooLong);
                    }
                    let key = self.parse_name()?;
                    let value = self.parse_value(depth + 1)?;
                    entries.push((key, value));
                }
                Some(_) => return Err(LexError::UnexpectedToken),
            }
        }
    }

    /// Next content-stream token: an operand value or an operator word.
    fn next_content_token(&mut self) -> Result<ContentToken, LexError> {
        self.skip_ws();
        match self.peek() {
            Some(b'/') => Ok(ContentToken::Operand(Obj::Name(self.parse_name()?))),
            Some(b'(') => Ok(ContentToken::Operand(Obj::Str(
                self.parse_literal_string()?,
            ))),
            Some(b'<') if self.peek_at(1) == Some(b'<') => {
                Ok(ContentToken::Operand(self.parse_dict(0)?))
            }
            Some(b'<') => Ok(ContentToken::Operand(Obj::Str(self.parse_hex_string()?))),
            Some(b'[') => Ok(ContentToken::Operand(self.parse_array(0)?)),
            Some(byte) if is_number_start(byte) => {
                let number = self.parse_number()?;
                Ok(ContentToken::Operand(self.try_reference(number)?))
            }
            Some(_) => Ok(ContentToken::Operator(self.parse_keyword()?)),
            None => Err(LexError::UnexpectedEof),
        }
    }

    /// Skips the binary body of an inline image (`ID … EI`).
    fn skip_inline_image(&mut self) {
        let mut index = self.pos;
        while index + 1 < self.data.len() {
            let is_end = self.data[index] == b'E'
                && self.data[index + 1] == b'I'
                && index > 0
                && is_whitespace(self.data[index - 1])
                && self
                    .data
                    .get(index + 2)
                    .is_none_or(|&byte| is_whitespace(byte));
            if is_end {
                self.pos = index + 2;
                return;
            }
            index += 1;
        }
        self.pos = self.data.len();
    }
}

fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | b'\r' | b'\x0c' | b' ')
}

fn is_delimiter(byte: u8) -> bool {
    is_whitespace(byte)
        || matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

fn is_number_start(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.')
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn rfind_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}
