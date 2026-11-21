//! HTML tree construction — builds a [`gudea_dom::Document`] from tokens.
//!
//! [`parse`] drives the [`crate::Tokenizer`] over the input and feeds every
//! token to a stack-based tree builder that assembles a real
//! [`gudea_dom::Document`] through the DOM API (`create_element`,
//! `create_text`, `create_comment`, `create_doctype`, `append_child`,
//! `insert_before`, `append_text`, `set_attribute`).
//!
//! ```text
//! source text -> Tokenizer -> Token stream -> tree_builder::parse -> Document
//! ```
//!
//! ## Algorithm
//!
//! The builder keeps a single stack of open elements and applies deterministic
//! rules to each token:
//!
//! * **Doctype** — the first `<!DOCTYPE>` token is inserted as the first child
//!   of the document node. Any further doctype token is dropped with a
//!   [`ParseError`]. Doctype names are ASCII-lowercased.
//! * **Implied structure** — `html`, `head`, and `body` elements are created
//!   on demand. Creating the `body` creates an empty `head` first when no
//!   `head` exists, so every document with a body serializes as
//!   `<html><head></head><body>…</body></html>` like real browsers. Head-only
//!   elements (`title`, `base`, `link`, `meta`, `style`, `head`) attach to the
//!   `head` element while the `body` has not been created. Text and body-level
//!   elements create and go to the `body`. Whitespace-only text encountered
//!   before the body exists attaches to the `html` element instead of forcing
//!   a body.
//! * **Comments** attach to the current node: the top of the open-element
//!   stack, or the document node before `html` exists. After `</body>` or
//!   `</html>` has closed the content (until a new start tag or non-whitespace
//!   text resumes it) a comment attaches to the `html` element as its last
//!   child — where browsers put it — instead of the body.
//! * **Void elements** (`area`, `base`, `br`, `col`, `embed`, `hr`, `img`,
//!   `input`, `link`, `meta`, `param`, `source`, `track`, `wbr`) are inserted
//!   with their attributes and are never pushed on the stack, so they can
//!   never receive children — with or without a self-closing slash.
//! * **Raw text / RCDATA** — inserting `script`, `style`, `xmp`, `iframe`,
//!   `noembed`, `noframes` (RAWTEXT, no character-reference decoding) or
//!   `textarea`, `title` (RCDATA, decoding) switches the tokenizer into
//!   special-text mode, so the element's content comes back as a single
//!   Character token followed by its EndTag.
//! * **Implied end tags** — a block-level start tag closes an open `p`, `dt`
//!   or `dd`; `li` closes `li`; `option` closes `option`; `optgroup` closes
//!   `option` and `optgroup`; `tr` closes `tr`; `td`/`th` close `td`/`th`;
//!   `thead`/`tbody`/`tfoot` close each other; `caption`/`colgroup` close each
//!   other and are closed by table-row and table-section start tags. The
//!   table-context closes (`tr`, `td`/`th`, table sections, `caption`,
//!   `colgroup`) are scoped to the current `table`, so a nested table never
//!   closes the outer table's rows or cells. `</body>` and `</html>` switch
//!   to the "after body"/"after after body" modes without popping the stack:
//!   active formatting elements stay active and trailing character data is
//!   inserted at the current node (a non-whitespace character there is a
//!   parse error). Comments after `</body>` attach to `html`.
//! * **Active formatting elements** — `a`, `b`, `big`, `code`, `em`, `font`,
//!   `i`, `nobr`, `s`, `small`, `strike`, `strong`, `tt` and `u` are tracked in
//!   an ordered list with markers (inserted at `td`/`th`/`caption` and
//!   `applet`/`marquee`/`object` boundaries). Character tokens and only the
//!   start tags whose insertion rules list that step (formatting elements,
//!   `a`, `nobr`, `button`, `select`, applet/marquee/object, void replacements,
//!   `xmp`, unknown/"any other" tags) reconstruct that list before inserting;
//!   structural tags such as headings, `li`/`dd`/`dt`, `option`/`optgroup` and
//!   block containers do not — the following character token reconstructs
//!   instead. Whitespace in the "after body" modes does not reconstruct.
//!   The Noah's Ark clause limits the list to three identical elements.
//!   A nested `<a>` or `<nobr>` start
//!   tag implicitly closes the previous one. See
//!   [`TreeBuilder::adoption_agency`] for the misnesting rules.
//! * **End tags** for formatting elements run the WHATWG adoption agency
//!   algorithm (outer/inner loops, furthest block, bookmark, reconstruction
//!   and the documented parse errors). All other end tags close the nearest
//!   matching open element by truncating the stack (a simple stack algorithm).
//!   An end tag with no matching open element is dropped with a [`ParseError`].
//!   `</br>` is treated as a `<br>` start tag (with a [`ParseError`], following
//!   the standard's recovery rule). A `</p>` with no open `p` is a parse error
//!   that inserts and immediately closes an empty `<p></p>`.
//! * **In select** — inside a `select` the subtree is built with the WHATWG
//!   "in select" rules: `option`/`optgroup` implied closes insert directly,
//!   and any other start or end tag (including formatting tags such as `b`
//!   and `i`) is ignored with a parse error. This yields the strict option
//!   trees that html5lib/parse5 produce.
//! * **Attributes** — tag names and doctype names are ASCII-lowercased at
//!   tree-construction time (attribute names are lowercased defensively; the
//!   tokenizer already lowercases them and drops duplicates). A repeated
//!   `<html>`/`<head>`/`<body>` start tag merges its attributes into the
//!   existing element and records a [`ParseError`] whenever that element was
//!   already created (explicitly or implicitly by earlier content). A
//!   `<head>` start tag after the body is open is
//!   ignored entirely — attributes and all (the standard ignores it in the
//!   body, and browsers drop it; verified against Edge).
//! * **Self-closing syntax** (`<div/>`) on a non-void HTML element records a
//!   [`ParseError`]; the tag is processed as a plain start tag.
//!
//! [`parse`] reports tree-construction errors only. Recoverable tokenizer
//! errors are available through [`crate::Tokenizer::errors`] and
//! [`crate::tokenize`].
//!
//! ## Deterministic simplifications of the specification
//!
//! The WHATWG tree-construction stage is a large insertion-mode state machine
//! (including foreign-content rules). This milestone implements a documented,
//! deterministic subset instead: the adoption agency algorithm, the active
//! formatting element list, the "in select" subtree rules and the after-body
//! modes are implemented, but not the full mode machinery. The following
//! simplifications are intentional; each one produces a stable tree (parsing
//! a serialization re-produces the same tree in one round):
//!
//! * No full insertion-mode state machine: one open-element stack with the
//!   rules above, plus the dedicated "in select" dispatch and the after-body
//!   behaviour described above.
//! * The adoption agency algorithm omits the sanitizer, fragment-abort and
//!   insertion-target-redirection branches of the modern specification; no
//!   sanitizer, fragment API or foster parenting exists in this builder. The
//!   "in scope" check uses the default scope-boundary set only.
//! * Text, comments and elements are inserted at the current open element;
//!   there is no "appropriate place for inserting a node" override (the
//!   common ancestor used by the adoption agency is the element immediately
//!   below the formatting element, with no foster-parenting detour).
//! * No implicit `tbody` insertion: `<tr>` and `<td>` may be direct children
//!   of `table`/`tr` as written in the source.
//! * `script` is treated as a body-level element (it is not in the
//!   milestone's head-only list), so a leading `<script>` goes into `body`.
//! * The "after body"/"after after body" modes do not pop the open-element
//!   stack, so trailing content stays inside whatever element was open at
//!   `</body>`. Only comments are redirected to `html`. Character tokens and
//!   start tags in those modes are reprocessed using the "in body" rules with
//!   a parse error, rather than going through a separate insertion location.
//! * End-tag matching (outside `select`) does not use scope boundaries: an end
//!   tag closes the nearest matching element even across `table`/`body`
//!   boundaries. The start-tag implied end tags for table contexts *are*
//!   scoped to the current `table`, so nested tables keep their own rows and
//!   cells. "In select" end tags use their own direct rules instead.
//! * A doctype token is always placed as the first child of the document,
//!   even when it appears mid-stream; `force_quirks` has no DOM
//!   representation and is ignored (quirks mode is not modelled).
//! * Table sub-element placement is not validated: elements attach to the
//!   current insertion point (e.g. a `<td>` without `<tr>` becomes a child of
//!   `table`).
//! * The block-level set used to close `p`/`dt`/`dd` is the milestone list
//!   (`address article aside blockquote details div dl dt dd fieldset
//!   figcaption figure footer form h1-h6 header hgroup hr main menu nav ol p
//!   pre section table ul`) extended with `center`, `dialog`, `dir`, `li`,
//!   `listing`, `plaintext`, `summary`, `xmp`. `button` is not included.
//! * `plaintext` is not special-cased; its content is parsed as normal markup.
//!
//! ## Coverage
//!
//! Status labels: **Implemented and tested**, **Implemented but not fully
//! tested**, **Partially implemented**, **Planned**, **Blocked**.
//!
//! *Testing status (honest snapshot):* `cargo test -p gudea-html` passes all
//! 93 tests: 3 unit tests, 32 tests in `tests/parsing.rs`, 29 tests in
//! `tests/tokenizer.rs`, 28 tests in `tests/adoption_agency.rs` and 1 doc test.
//! The earlier note that the tokenizer panicked with `unimplemented!()` was
//! true only when the first parsing suite was written; it is no longer the
//! case. Labels below describe what is actually exercised by those tests.
//!
//! ### Supported subset
//!
//! * Doctype inserted as the first child of the document; duplicate doctype
//!   tokens dropped with an error — **Implemented but not fully tested**.
//! * Implied `html`/`head`/`body` creation ("as needed"; an empty input
//!   produces an empty document, and creating `body` creates an empty `head`
//!   first when no `head` exists) — **Implemented but not fully tested**.
//! * Head-only elements (`title base link meta style head`) attach to `head`
//!   while the body has not opened; body-level elements and non-whitespace
//!   text go to `body` — **Implemented but not fully tested**.
//! * Whitespace-only text before the body attaches to `html` — **Implemented
//!   and tested**.
//! * Comments attach to the current node anywhere in the document —
//!   **Implemented and tested**.
//! * Void elements (`area base br col embed hr img input link meta param
//!   source track wbr`) never get children, with or without a self-closing
//!   slash; `</br>` is treated as a `<br>` start tag with an error —
//!   **Implemented and tested**.
//! * RAWTEXT elements (`script style xmp iframe noembed noframes`): content
//!   captured verbatim via the tokenizer's special-text mode (no character
//!   reference decoding) — **Implemented but not fully tested**.
//! * RCDATA elements (`textarea title`): content captured with character
//!   reference decoding (`<textarea>a &amp; b</textarea>` yields `a & b`) —
//!   **Implemented and tested**.
//! * Implied end tags: `p` closed by block-level start tags; `li` by `li`;
//!   `dt`/`dd` by `dt`/`dd` and block-level tags; `option` by
//!   `option`/`optgroup`; `optgroup` by `optgroup`; `tr` by `tr`; `td`/`th` by
//!   `td`/`th`; `thead`/`tbody`/`tfoot` mutually; `caption`/`colgroup`
//!   mutually — **Implemented but not fully tested**.
//! * "In select" subtree: formatting and other non-option tags are ignored
//!   with a parse error; `option`/`optgroup` implied closes insert directly —
//!   **Implemented and tested** in `tests/parsing.rs`.
//! * After-body modes do not pop the stack; non-whitespace trailing characters
//!   are parse errors reprocessed at the current node — **Implemented and
//!   tested** in `tests/parsing.rs` and `tests/adoption_agency.rs`.
//! * Formatting end tags (`a b big code em font i nobr s small strike strong
//!   tt u`) run the adoption agency algorithm: furthest block, common ancestor,
//!   inner/outer loops, bookmark, node cloning and the misnesting/not-in-stack
//!   parse errors — **Implemented and tested** in `tests/adoption_agency.rs`.
//! * Active formatting elements are reconstructed on character tokens and on
//!   only the start tags that the standard lists (not on headings,
//!   `li`/`dd`/`dt`, `option`/`optgroup`, block containers or table tags);
//!   markers at `td`/`th`/`caption`/`applet`/`marquee`/`object` boundaries and
//!   the Noah's Ark clause are implemented — **Implemented and tested**.
//! * End tags for non-formatting elements close the nearest matching open
//!   element (simple stack truncation) — **Implemented and tested**.
//! * Stray/unknown end tags record a [`ParseError`] and are ignored; the one
//!   exception is a stray `</p>`, which inserts and immediately closes an
//!   empty `<p></p>` — **Implemented and tested**.
//! * Tag names and doctype names ASCII-lowercased at tree-construction time —
//!   **Implemented and tested**.
//! * Repeated `<html>`/`<head>`/`<body>` start tags merge attributes and
//!   record a [`ParseError`] for the duplicate — **Implemented but not fully tested**.
//! * Self-closing slash on a non-void HTML element records a [`ParseError`]
//!   and is treated as a plain start tag — **Implemented but not fully tested**.
//! * Serialization round-trip stability (`serialize(parse(x))` reaches a fixed
//!   point in one round for the covered grammar) — **Implemented but not fully tested**.
//!
//! ### Explicitly unsupported
//!
//! * **Foreign content (SVG/MathML)** — **Planned**. No integration-breakout,
//!   adjustment, or foreign-element insertion rules; SVG/MathML markup is
//!   parsed as ordinary (unknown) HTML elements.
//! * **Foster parenting** — **Planned**. Misnested table content stays where
//!   it appears instead of being moved before/after the table.
//! * **Frameset** — **Planned**. `<frameset>`/`<frame>` are ordinary
//!   elements; the frameset insertion modes are not implemented.
//! * **Template element** — **Planned**. `<template>` is an ordinary element;
//!   template contents are not placed in a separate document fragment and the
//!   template insertion mode is not implemented.
//! * **Form association / form element pointer** — **Planned**. The form
//!   pointer, `form` attribute association, and nested-form handling are not
//!   implemented.
//! * **Fragment parsing API** — **Planned**. There is no `parse_fragment`;
//!   only whole-document parsing is exposed.
//! * **Incremental / chunked parsing** — **Planned**. `parse` consumes the
//!   whole input in one pass; there is no streaming re-entrant parser.
//! * **document.write** — **Blocked**. Requires a scripting engine, which the
//!   workspace does not have yet.
//! * **Scripting-related behaviors** — **Blocked**. The `script` flag,
//!   scripting-enabled RAWTEXT handling of `<noscript>`, and related spec
//!   branches require a scripting engine, which the workspace does not have
//!   yet.

use crate::token::{Attribute, Token, TokenizeError};
use crate::tokenizer::Tokenizer;
use gudea_dom::{Document, NodeId};

/// A recoverable tree-construction error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Human-readable description.
    pub message: String,
}

/// The result of parsing an HTML document.
pub struct ParseResult {
    /// The constructed document tree.
    pub document: Document,
    /// Recoverable errors recorded during tree construction.
    pub errors: Vec<ParseError>,
}

/// A parse that also records the exact token stream handed to the tree builder.
///
/// This is the observable token stream of the whole pipeline: the tokenizer
/// runs with the RAWTEXT/RCDATA mode switches that [`TreeBuilder`] makes when
/// it inserts a special-text element, so a `<script>…</script>` appears as one
/// `Character` token followed by its `EndTag`, exactly as the tree builder sees
/// it. Used by the conformance harness to verify corpus token-stream summaries.
pub struct ParseTrace {
    /// The constructed document tree.
    pub document: Document,
    /// Recoverable errors recorded during tree construction.
    pub errors: Vec<ParseError>,
    /// Every token produced by the tokenizer, including the final `EndOfFile`.
    pub tokens: Vec<Token>,
    /// Recoverable errors recorded by the tokenizer.
    pub tokenize_errors: Vec<TokenizeError>,
}

/// Parses a complete HTML document into a [`Document`].
///
/// Never fails on malformed input: recovery follows the HTML standard where
/// implemented and always produces a tree plus a list of recoverable errors.
/// Only tree-construction errors are reported here; tokenizer-level errors are
/// available through [`crate::Tokenizer::errors`] and [`crate::tokenize`].
pub fn parse(html: &str) -> ParseResult {
    let trace = parse_traced(html);
    ParseResult {
        document: trace.document,
        errors: trace.errors,
    }
}

/// Like [`parse`], but additionally returns the full token stream and the
/// tokenizer's recoverable errors. See [`ParseTrace`].
pub fn parse_traced(html: &str) -> ParseTrace {
    let mut tokenizer = Tokenizer::new(html);
    let mut builder = TreeBuilder::new();
    let mut tokens = Vec::new();
    loop {
        let token = tokenizer.next_token();
        let eof = matches!(token, Token::EndOfFile);
        tokens.push(token.clone());
        builder.process(&token, &mut tokenizer);
        if eof {
            break;
        }
    }
    let tokenize_errors = tokenizer.errors().to_vec();
    let result = builder.finish();
    ParseTrace {
        document: result.document,
        errors: result.errors,
        tokens,
        tokenize_errors,
    }
}

/// HTML void elements: inserted empty, never pushed on the open-element stack.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// RAWTEXT elements: content captured verbatim (no character-reference
/// decoding).
const RAWTEXT_ELEMENTS: &[&str] = &["script", "style", "xmp", "iframe", "noembed", "noframes"];

/// RCDATA elements: content captured with character-reference decoding.
const RCDATA_ELEMENTS: &[&str] = &["textarea", "title"];

/// Elements that attach to the `head` element while the body has not opened.
const HEAD_ONLY_ELEMENTS: &[&str] = &["title", "base", "link", "meta", "style", "head"];

/// Block-level start tags: close an open `p`, `dt`, or `dd` before inserting.
const BLOCK_LEVEL_ELEMENTS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "dd",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "plaintext",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
    "xmp",
];

/// Table section elements that close each other mutually.
const TABLE_SECTION_ELEMENTS: &[&str] = &["thead", "tbody", "tfoot"];

/// Start tags whose insertion rules do **not** call "reconstruct the active
/// formatting elements, if any".
///
/// The standard's "in body" rules reconstruct for character tokens and for a
/// specific set of start tags (formatting elements, `a`, `nobr`, `button`,
/// `select`, `applet`/`object`/`marquee`, the void replacements such as `br`
/// and `img`, `xmp`, `math`/`svg` and the "any other start tag" fallback).
/// Structural tags — headings, `li`/`dd`/`dt`, block containers, table tags,
/// `option`/`optgroup` (whose "in select" rules insert directly) — insert
/// without reconstruction. Formatting is then reconstructed on the following
/// *character* token instead, which is what browsers and html5lib/parse5 do.
///
/// See <https://html.spec.whatwg.org/#parsing-main-inbody>.
const NO_AF_RECONSTRUCTION_START: &[&str] = &[
    // head / document structure
    "html",
    "head",
    "body",
    "base",
    "basefont",
    "bgsound",
    "link",
    "meta",
    "noframes",
    "script",
    "style",
    "template",
    "title",
    "frameset",
    "frame",
    // headings and block containers
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "hgroup",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "search",
    "section",
    "summary",
    "ul",
    "hr",
    "plaintext",
    "pre",
    "listing",
    // implied-end-tag lists
    "li",
    "dd",
    "dt",
    "option",
    "optgroup",
    // tables (in-body rules ignore these; the in-table rules insert directly)
    "table",
    "caption",
    "col",
    "colgroup",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    // raw text / special text and miscellaneous void elements
    "iframe",
    "noembed",
    "textarea",
    "param",
    "source",
    "track",
    // ruby
    "rb",
    "rtc",
    "rp",
    "rt",
];

/// Whether the start tag `name` is one of the standard's
/// "reconstruct the active formatting elements, if any" call sites.
fn reconstructs_on_start(name: &str) -> bool {
    !NO_AF_RECONSTRUCTION_START.contains(&name)
}

/// Elements in the formatting category, tracked in the list of active
/// formatting elements. This is the WHATWG set (the task's list plus `nobr`,
/// which the standard includes both here and in the adoption-agency trigger
/// list).
const FORMATTING_ELEMENTS: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// The WHATWG "special" category. Only these elements can be a `furthestBlock`
/// for the adoption agency algorithm. Formatting elements (`b`, `i`, …) are
/// deliberately absent: `<b><i>x</b>y</i>` has no furthest block.
const SPECIAL_ELEMENTS: &[&str] = &[
    "address",
    "applet",
    "area",
    "article",
    "aside",
    "base",
    "basefont",
    "bgsound",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "iframe",
    "img",
    "input",
    "keygen",
    "li",
    "link",
    "listing",
    "main",
    "marquee",
    "menu",
    "meta",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "p",
    "param",
    "plaintext",
    "pre",
    "script",
    "section",
    "select",
    "source",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
    "wbr",
    "xmp",
    // MathML/SVG special names are listed by the standard as well. This
    // builder has no namespaces, so they are matched by local name only.
    "mi",
    "mo",
    "mn",
    "ms",
    "mtext",
    "annotation-xml",
    "foreignObject",
    "desc",
];

/// Scope boundaries for the default scope used by the adoption agency's
/// "in scope" check.
const SCOPE_BOUNDARIES: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template",
];

/// An element in the list of active formatting elements. The token's tag name
/// and attributes are kept alongside the node so that reconstruction and the
/// adoption agency can create fresh elements, exactly as the standard says
/// ("each element … is associated with the token for which it was created").
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveFormattingElement {
    id: NodeId,
    tag_name: String,
    attributes: Vec<Attribute>,
}

/// An entry in the list of active formatting elements: an element or a marker.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FormattingEntry {
    Element(ActiveFormattingElement),
    Marker,
}

fn is_formatting(name: &str) -> bool {
    FORMATTING_ELEMENTS.contains(&name)
}

fn is_special_name(name: &str) -> bool {
    SPECIAL_ELEMENTS.contains(&name)
}

fn is_scope_boundary(name: &str) -> bool {
    SCOPE_BOUNDARIES.contains(&name)
}

fn is_void(name: &str) -> bool {
    VOID_ELEMENTS.contains(&name)
}

fn is_head_only(name: &str) -> bool {
    HEAD_ONLY_ELEMENTS.contains(&name)
}

fn is_block_level(name: &str) -> bool {
    BLOCK_LEVEL_ELEMENTS.contains(&name)
}

fn is_table_section(name: &str) -> bool {
    TABLE_SECTION_ELEMENTS.contains(&name)
}

/// Special-text mode for an element: `Some(true)` = RCDATA (decode character
/// references), `Some(false)` = RAWTEXT, `None` = normal element.
fn special_text_decode(name: &str) -> Option<bool> {
    if RCDATA_ELEMENTS.contains(&name) {
        Some(true)
    } else if RAWTEXT_ELEMENTS.contains(&name) {
        Some(false)
    } else {
        None
    }
}

fn is_html_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{000C}' | '\r')
}

/// Stack-based tree builder feeding a [`gudea_dom::Document`].
struct TreeBuilder {
    document: Document,
    open: Vec<NodeId>,
    errors: Vec<ParseError>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    body: Option<NodeId>,
    doctype_seen: bool,
    /// Set once `</body>`/`</html>` switched to the "after body"/"after after
    /// body" insertion modes. The stack of open elements is deliberately left
    /// intact, so active formatting elements stay active and trailing content
    /// is inserted at the current node. Comments attach to `html`.
    after_body: bool,
    /// True while the parser is in the WHATWG "in select" insertion mode. Set
    /// by a `<select>` start tag and cleared by `</select>` (or whenever the
    /// `select` element leaves the open-element stack).
    in_select: bool,
    /// The list of active formatting elements, in insertion order. `Marker`
    /// entries are inserted on entering `td`/`th`/`caption` (and
    /// `applet`/`marquee`/`object`) and stop reconstruction/rewind at cell and
    /// caption boundaries.
    afe: Vec<FormattingEntry>,
}

impl TreeBuilder {
    fn new() -> Self {
        TreeBuilder {
            document: Document::new(),
            open: Vec::new(),
            errors: Vec::new(),
            html: None,
            head: None,
            body: None,
            doctype_seen: false,
            after_body: false,
            in_select: false,
            afe: Vec::new(),
        }
    }

    fn finish(self) -> ParseResult {
        ParseResult {
            document: self.document,
            errors: self.errors,
        }
    }

    fn error(&mut self, message: impl Into<String>) {
        self.errors.push(ParseError {
            message: message.into(),
        });
    }

    // ---- token dispatch ---------------------------------------------------

    fn process(&mut self, token: &Token, tokenizer: &mut Tokenizer) {
        match token {
            Token::Doctype {
                name,
                public_id,
                system_id,
                force_quirks: _,
            } => self.handle_doctype(name.as_deref(), public_id.as_deref(), system_id.as_deref()),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => self.handle_start_tag(name, attributes, *self_closing, tokenizer),
            Token::EndTag { name } => self.handle_end_tag(name, tokenizer),
            Token::Comment(data) => self.insert_comment(data),
            Token::Character(text) => self.insert_text(text),
            Token::EndOfFile => {}
        }
    }

    // ---- doctype ----------------------------------------------------------

    fn handle_doctype(
        &mut self,
        name: Option<&str>,
        public_id: Option<&str>,
        system_id: Option<&str>,
    ) {
        if self.doctype_seen {
            self.error("duplicate <!DOCTYPE> ignored");
            return;
        }
        self.doctype_seen = true;
        let name = name.unwrap_or("").to_ascii_lowercase();
        let public_id = public_id.unwrap_or("").to_string();
        let system_id = system_id.unwrap_or("").to_string();
        let doctype = self.document.create_doctype(&name, &public_id, &system_id);
        // The doctype is always the first child of the document node.
        let root = self.document.root();
        let first = self.document.children(root).first().copied();
        if let Err(e) = self.document.insert_before(root, doctype, first) {
            self.error(format!("doctype insertion failed: {e}"));
        }
    }

    // ---- start tags -------------------------------------------------------

    fn handle_start_tag(
        &mut self,
        raw_name: &str,
        attributes: &[Attribute],
        self_closing: bool,
        tokenizer: &mut Tokenizer,
    ) {
        let name = raw_name.to_ascii_lowercase();
        // A start tag resumes content after </body>/</html> ("in body" again).
        self.after_body = false;
        if self_closing && !is_void(&name) {
            self.error(format!(
                "self-closing syntax on non-void element <{name}/> treated as a plain start tag"
            ));
        }
        // The "in select" insertion mode has its own start-tag rules. In
        // particular every tag that is not option/optgroup/select is ignored
        // with a parse error, so formatting elements never open inside a
        // select and option trees stay strict.
        if self.in_select_mode() && name != "html" {
            self.handle_start_in_select(&name, attributes);
            return;
        }
        match name.as_str() {
            "html" => {
                // An explicit tag that repeats an already-created element is
                // an error whether the element came from an earlier explicit
                // tag or was implied by earlier content. Its attributes are
                // still merged and it adds no node/stack entry.
                let repeated = self.html.is_some();
                let el = self.ensure_html();
                if repeated {
                    self.error("duplicate <html> start tag; attributes merged");
                }
                self.merge_attributes(el, attributes);
            }
            "head" => {
                if self.body.is_some() {
                    self.error("<head> start tag after <body> ignored");
                    return;
                }
                let repeated = self.head.is_some();
                self.ensure_html();
                let el = self.ensure_head();
                if repeated {
                    self.error("duplicate <head> start tag; attributes merged");
                }
                self.merge_attributes(el, attributes);
            }
            "body" => {
                let repeated = self.body.is_some();
                let el = self.ensure_body();
                if repeated {
                    self.error("duplicate <body> start tag; attributes merged");
                }
                self.merge_attributes(el, attributes);
            }
            _ if self.body.is_none() && is_head_only(&name) => {
                self.ensure_html();
                let head = self.ensure_head();
                self.insert_element(head, &name, attributes, tokenizer);
            }
            _ => {
                self.apply_implied_end_tags(&name);
                self.ensure_body();
                // An `<a>` start tag implicitly closes an earlier active `<a>`
                // (the standard's special rule for nested links).
                if name == "a" {
                    if let Some(existing) = self.last_formatting_element("a") {
                        self.error("nested <a> start tag: previous <a> closed by adoption agency");
                        self.adoption_agency("a");
                        if let Some(pos) = self.afe_position(existing) {
                            self.afe.remove(pos);
                        }
                        if let Some(pos) = self.open.iter().position(|&id| id == existing) {
                            self.open.remove(pos);
                        }
                    }
                }
                if name == "nobr" && self.in_scope_named("nobr") {
                    self.error(
                        "nested <nobr> start tag: previous <nobr> closed by adoption agency",
                    );
                    self.adoption_agency("nobr");
                }
                // "Reconstruct the active formatting elements, if any" is a
                // step of only the start-tag rules that the standard lists
                // (formatting elements, `a`, `nobr`, `button`, `select`,
                // `applet`/`object`/`marquee`, void replacements, `xmp`, the
                // "any other start tag" fallback, …). Headings, `li`/`dd`/`dt`,
                // `option`/`optgroup`, block containers and table tags insert
                // directly; formatting is reconstructed on the character token
                // that follows instead.
                if reconstructs_on_start(&name) {
                    self.reconstruct_afe();
                }
                let parent = self.current_node();
                let el = self.insert_element(parent, &name, attributes, tokenizer);
                if name == "select" {
                    self.in_select = true;
                }
                if is_formatting(&name) {
                    self.push_afe(el, &name, attributes);
                }
                // Markers stop formatting from leaking across cell/caption and
                // applet/marquee/object boundaries.
                if matches!(
                    name.as_str(),
                    "td" | "th" | "caption" | "applet" | "marquee" | "object"
                ) {
                    self.afe.push(FormattingEntry::Marker);
                }
            }
        }
    }

    /// <https://html.spec.whatwg.org/#parsing-main-inselect>
    ///
    /// The subset implements the select-specific rules that shape option
    /// trees: `option`/`optgroup` implied closes and direct insertion, and
    /// "anything else is a parse error; ignore the token". The `input`,
    /// `keygen` and `textarea` break-out rules, the in-head handling of
    /// `script`/`template` and foreign-content integration are not modelled
    /// by this builder and are ignored here with a parse error.
    fn handle_start_in_select(&mut self, name: &str, attributes: &[Attribute]) {
        match name {
            "option" => {
                if self.current_tag() == Some("option") {
                    self.open.pop();
                }
                self.insert_in_select(name, attributes);
            }
            "optgroup" => {
                if self.current_tag() == Some("option") {
                    self.open.pop();
                }
                if self.current_tag() == Some("optgroup") {
                    self.open.pop();
                }
                self.insert_in_select(name, attributes);
            }
            "select" | "script" | "template" => {
                self.error(format!(
                    "stray <{name}> start tag ignored in select insertion mode (parse error)"
                ));
            }
            _ => {
                self.error(format!(
                    "stray <{name}> start tag ignored in select insertion mode (parse error)"
                ));
            }
        }
    }

    /// Inserts an option/optgroup element directly: no active-formatting
    /// reconstruction and no formatting-list entry, as required by the
    /// "in select" rules.
    fn insert_in_select(&mut self, name: &str, attributes: &[Attribute]) {
        let parent = self.current_node();
        self.create_and_append_element(parent, name, attributes);
    }

    /// End-tag rules for the "in select" insertion mode.
    fn handle_end_in_select(&mut self, name: &str) {
        match name {
            "option" => {
                if self.current_tag() == Some("option") {
                    self.open.pop();
                } else {
                    self.error(
                        "stray </option> end tag ignored in select insertion mode (parse error)",
                    );
                }
            }
            "optgroup" => {
                let mut handled = false;
                if self.current_tag() == Some("option")
                    && self.open.len() >= 2
                    && self.tag_at(self.open.len() - 2) == Some("optgroup")
                {
                    self.open.pop();
                    handled = true;
                }
                if self.current_tag() == Some("optgroup") {
                    self.open.pop();
                    handled = true;
                }
                if !handled {
                    self.error(
                        "stray </optgroup> end tag ignored in select insertion mode (parse error)",
                    );
                }
            }
            "select" => {
                if let Some(pos) = self
                    .open
                    .iter()
                    .rposition(|&id| self.document.tag_name(id) == Some("select"))
                {
                    self.open.truncate(pos);
                    self.in_select = false;
                } else {
                    self.error("stray </select> end tag ignored (parse error)");
                }
            }
            _ => {
                self.error(format!(
                    "stray </{name}> end tag ignored in select insertion mode (parse error)"
                ));
            }
        }
    }

    /// Creates an element with `attributes`, appends it to `parent` and pushes
    /// it on the open-element stack unless it is a void element.
    fn create_and_append_element(
        &mut self,
        parent: NodeId,
        name: &str,
        attributes: &[Attribute],
    ) -> NodeId {
        let el = self.document.create_element(name);
        for attr in attributes {
            let attr_name = attr.name.to_ascii_lowercase();
            if let Err(e) = self.document.set_attribute(el, &attr_name, &attr.value) {
                self.error(format!("attribute {attr_name:?} rejected: {e}"));
            }
        }
        self.append(parent, el);
        if !is_void(name) {
            self.open.push(el);
        }
        el
    }

    /// Like [`Self::create_and_append_element`], but also switches the
    /// tokenizer to special-text mode for raw-text/RCDATA elements.
    fn insert_element(
        &mut self,
        parent: NodeId,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) -> NodeId {
        let el = self.create_and_append_element(parent, name, attributes);
        if let Some(decode) = special_text_decode(name) {
            tokenizer.set_special_text_mode(name, decode);
        }
        el
    }

    fn merge_attributes(&mut self, el: NodeId, attributes: &[Attribute]) {
        for attr in attributes {
            let attr_name = attr.name.to_ascii_lowercase();
            if self.document.attribute(el, &attr_name).is_some() {
                continue;
            }
            if let Err(e) = self.document.set_attribute(el, &attr_name, &attr.value) {
                self.error(format!("attribute {attr_name:?} rejected: {e}"));
            }
        }
    }

    /// Applies the documented implied end tags before inserting a start tag
    /// named `name`.
    fn apply_implied_end_tags(&mut self, name: &str) {
        if is_block_level(name) {
            // A block-level start tag closes `p`, `dt`, or `dd` (at most one
            // of them can be open at a time under these rules).
            self.close_nearest(&["p", "dt", "dd"]);
        }
        if name == "li" {
            self.close_nearest(&["li"]);
        } else if name == "option" {
            self.close_nearest(&["option"]);
        } else if name == "optgroup" {
            self.close_nearest(&["option"]);
            self.close_nearest(&["optgroup"]);
        } else if name == "caption" || name == "colgroup" {
            self.close_nearest_in_table(&["caption"]);
            self.close_nearest_in_table(&["colgroup"]);
        } else if name == "tr" || name == "td" || name == "th" || is_table_section(name) {
            // Table-context implied end tags are scoped to the current table,
            // so a `<tr>`/`<td>` inside a nested table never closes the outer
            // table's rows/cells (real browsers scope these to the table).
            self.close_nearest_in_table(&["caption", "colgroup"]);
            if name == "tr" {
                self.close_nearest_in_table(&["tr"]);
            } else if name == "td" || name == "th" {
                self.close_nearest_in_table(&["td", "th"]);
            } else {
                self.close_nearest_in_table(TABLE_SECTION_ELEMENTS);
            }
        }
    }

    // ---- end tags ---------------------------------------------------------

    fn handle_end_tag(&mut self, raw_name: &str, tokenizer: &mut Tokenizer) {
        let name = raw_name.to_ascii_lowercase();
        // End tags inside a select are governed by the "in select" rules;
        // formatting end tags there are ignored rather than run through the
        // adoption agency algorithm.
        if self.in_select_mode() {
            self.handle_end_in_select(&name);
            return;
        }
        // Formatting end tags are handled by the adoption agency algorithm,
        // not by the simple nearest-match stack rule.
        if is_formatting(&name) {
            self.after_body = false;
            self.adoption_agency(&name);
            return;
        }
        match name.as_str() {
            "body" => {
                if let Some(body) = self.body {
                    if self.open.contains(&body) {
                        // Strict WHATWG: `</body>` in "in body" only switches
                        // the insertion mode to "after body". It does NOT pop
                        // the stack. Active formatting elements therefore stay
                        // active and trailing character data is inserted at the
                        // current node (inside them), as parse5/html5lib do.
                        self.after_body = true;
                        return;
                    }
                }
                self.error("stray </body> end tag ignored");
            }
            "html" => {
                if let Some(html) = self.html {
                    if self.open.contains(&html) {
                        // Likewise, `</html>` moves to "after after body"
                        // without unwinding the open-element stack.
                        self.after_body = true;
                        return;
                    }
                }
                self.error("stray </html> end tag ignored");
            }
            "p" => {
                self.after_body = false;
                if let Some(pos) = self
                    .open
                    .iter()
                    .rposition(|&id| self.document.tag_name(id) == Some("p"))
                {
                    self.open.truncate(pos);
                } else {
                    // Strict WHATWG: a `</p>` with no p element in button scope
                    // is a parse error *and* inserts an empty p element.
                    self.error("stray </p> end tag: empty <p> inserted (parse error)");
                    // "In body" can only be reached after html/head/body exist;
                    // create them if the stray token arrived before any
                    // content so the new p never lands on the document node.
                    self.ensure_body();
                    let parent = self.current_node();
                    let p = self.create_and_append_element(parent, "p", &[]);
                    // The rule ends with "close a p element", so the inserted
                    // element is pushed and immediately popped again.
                    if self.open.last() == Some(&p) {
                        self.open.pop();
                    }
                }
            }
            "head" => {
                if let Some(head) = self.head {
                    if self.open.contains(&head) {
                        self.pop_through(head);
                        return;
                    }
                }
                self.error("stray </head> end tag ignored");
            }
            // The standard treats </br> as a <br> start tag.
            "br" => {
                self.error("end tag </br> treated as a <br> start tag");
                self.after_body = false;
                self.ensure_body();
                self.reconstruct_afe();
                let parent = self.current_node();
                self.insert_element(parent, "br", &[], tokenizer);
            }
            _ => {
                // Any other end tag resumes content ("in body") after
                // </body>/</html>, as in the standard.
                self.after_body = false;
                if let Some(pos) = self
                    .open
                    .iter()
                    .rposition(|&id| self.document.tag_name(id).map_or(false, |t| t == name))
                {
                    self.open.truncate(pos);
                    if matches!(
                        name.as_str(),
                        "td" | "th" | "caption" | "applet" | "marquee" | "object"
                    ) {
                        self.clear_afe_to_marker();
                    }
                } else {
                    self.error(format!("stray </{name}> end tag ignored"));
                }
            }
        }
    }

    // ---- character data and comments --------------------------------------

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        // A character token processed in "in body" reconstructs the active
        // formatting elements before the text is inserted. In the "after
        // body"/"after after body" modes, however, whitespace is inserted
        // directly: it must not resurrect formatting that `</body>` closed.
        // Non-whitespace text there re-enters "in body" and DOES reconstruct.
        let whitespace_only = text.chars().all(is_html_whitespace);
        if !(self.after_body && whitespace_only) && !self.in_select_mode() {
            self.reconstruct_afe();
        }
        // In "after body"/"after after body" a non-whitespace character is a
        // parse error. The token is reprocessed using the "in body" rules and
        // is inserted at the current node — which is still the element that
        // was open when `</body>` arrived (active formatting elements were not
        // popped). Whitespace-only text does not switch modes, so a later
        // comment still attaches to `html`.
        if self.after_body && !whitespace_only {
            self.error("unexpected character data in the after body insertion mode (parse error)");
            self.after_body = false;
        }
        if self.body.is_none() {
            let structural = match self.open.last() {
                None => true,
                Some(&id) => Some(id) == self.html || Some(id) == self.head,
            };
            if structural {
                if text.chars().all(is_html_whitespace) {
                    // Whitespace-only text before the body attaches to html.
                    let html = self.ensure_html();
                    self.append_text(html, text);
                } else {
                    // Non-whitespace text forces the body open.
                    self.ensure_body();
                    let parent = self.current_node();
                    self.append_text(parent, text);
                }
                return;
            }
        }
        let parent = self.current_node();
        self.append_text(parent, text);
    }

    fn insert_comment(&mut self, data: &str) {
        // After </body>/</html> a comment attaches to the `html` element as
        // its last child (the standard's "after body" rule), not to the body.
        let parent = if self.after_body {
            self.html.unwrap_or_else(|| self.current_node())
        } else {
            self.current_node()
        };
        let comment = self.document.create_comment(data);
        self.append(parent, comment);
    }

    // ---- structure helpers ------------------------------------------------

    fn current_node(&self) -> NodeId {
        self.open
            .last()
            .copied()
            .unwrap_or_else(|| self.document.root())
    }

    fn current_tag(&self) -> Option<&str> {
        self.open.last().and_then(|&id| self.document.tag_name(id))
    }

    fn tag_at(&self, index: usize) -> Option<&str> {
        self.open
            .get(index)
            .and_then(|&id| self.document.tag_name(id))
    }

    /// Whether the "in select" insertion mode is active. The `select`
    /// element on the open stack guards the flag so a `select` removed by
    /// another rule cannot leave the parser stuck in the wrong mode.
    fn in_select_mode(&self) -> bool {
        self.in_select
            && self
                .open
                .iter()
                .any(|&id| self.document.tag_name(id) == Some("select"))
    }

    fn ensure_html(&mut self) -> NodeId {
        if let Some(id) = self.html {
            return id;
        }
        let el = self.document.create_element("html");
        let root = self.document.root();
        self.append(root, el);
        self.open.push(el);
        self.html = Some(el);
        el
    }

    fn ensure_head(&mut self) -> NodeId {
        if let Some(id) = self.head {
            if !self.open.contains(&id) {
                self.open.push(id);
            }
            return id;
        }
        let html = self.ensure_html();
        let el = self.document.create_element("head");
        self.append(html, el);
        self.open.push(el);
        self.head = Some(el);
        el
    }

    fn ensure_body(&mut self) -> NodeId {
        if let Some(id) = self.body {
            if !self.open.contains(&id) {
                self.open.push(id);
            }
            return id;
        }
        // Creating the body implies an empty `head` first when no `head`
        // exists (real browsers always emit `<head></head>` before the body).
        if self.head.is_none() {
            self.ensure_head();
        }
        // Creating the body implicitly closes an open head.
        if let Some(head) = self.head {
            if self.open.contains(&head) {
                self.pop_through(head);
            }
        }
        let html = self.ensure_html();
        let el = self.document.create_element("body");
        self.append(html, el);
        self.open.push(el);
        self.body = Some(el);
        el
    }

    /// Pops the stack through `target` (inclusive).
    fn pop_through(&mut self, target: NodeId) {
        while let Some(top) = self.open.pop() {
            if top == target {
                break;
            }
        }
    }

    /// Closes the nearest open element whose tag name is in `names`, together
    /// with everything above it. No-op when none matches.
    fn close_nearest(&mut self, names: &[&str]) {
        if let Some(pos) = self.open.iter().rposition(|&id| {
            self.document
                .tag_name(id)
                .map_or(false, |t| names.contains(&t))
        }) {
            self.open.truncate(pos);
        }
    }

    /// Like [`Self::close_nearest`], but scoped to the current table context:
    /// the search stops at the nearest `table` on the open-element stack, so a
    /// start tag inside a nested table never closes elements belonging to an
    /// outer table (the standard scopes these implied end tags to the table).
    fn close_nearest_in_table(&mut self, names: &[&str]) {
        let lower_bound = match self
            .open
            .iter()
            .rposition(|&id| self.document.tag_name(id).map_or(false, |t| t == "table"))
        {
            Some(pos) => pos + 1,
            None => 0,
        };
        if let Some(pos) = (lower_bound..self.open.len()).rev().find(|&i| {
            self.document
                .tag_name(self.open[i])
                .map_or(false, |t| names.contains(&t))
        }) {
            // Closing a cell or caption clears the active formatting elements
            // up to (and including) its marker, so formatting does not leak
            // into the next cell.
            let closed_boundary = (pos..self.open.len()).any(|i| {
                matches!(
                    self.document.tag_name(self.open[i]),
                    Some("td" | "th" | "caption")
                )
            });
            self.open.truncate(pos);
            if closed_boundary {
                self.clear_afe_to_marker();
            }
        }
    }

    // ---- active formatting elements ---------------------------------------

    /// Position of `id` in the list of active formatting elements, if present.
    fn afe_position(&self, id: NodeId) -> Option<usize> {
        self.afe.iter().position(|entry| match entry {
            FormattingEntry::Element(el) => el.id == id,
            FormattingEntry::Marker => false,
        })
    }

    fn is_in_afe(&self, id: NodeId) -> bool {
        self.afe_position(id).is_some()
    }

    /// Index of the last formatting element named `tag_name` between the end
    /// of the list and the last marker (or the start of the list).
    fn last_formatting_index(&self, tag_name: &str) -> Option<usize> {
        for (i, entry) in self.afe.iter().enumerate().rev() {
            match entry {
                FormattingEntry::Marker => return None,
                FormattingEntry::Element(el) if el.tag_name == tag_name => return Some(i),
                FormattingEntry::Element(_) => {}
            }
        }
        None
    }

    fn last_formatting_element(&self, tag_name: &str) -> Option<NodeId> {
        self.last_formatting_index(tag_name)
            .and_then(|i| match &self.afe[i] {
                FormattingEntry::Element(el) => Some(el.id),
                FormattingEntry::Marker => None,
            })
    }

    fn normalized_attributes(attributes: &[Attribute]) -> Vec<Attribute> {
        attributes
            .iter()
            .map(|a| Attribute {
                name: a.name.to_ascii_lowercase(),
                value: a.value.clone(),
            })
            .collect()
    }

    /// Attribute comparison for the Noah's Ark clause: names and values must
    /// pair up, but their order does not matter.
    fn same_attributes(a: &[Attribute], b: &[Attribute]) -> bool {
        a.len() == b.len()
            && a.iter()
                .all(|x| b.iter().any(|y| y.name == x.name && y.value == x.value))
    }

    /// Pushes an element onto the list of active formatting elements, applying
    /// the Noah's Ark clause (at most three identical elements after the last
    /// marker).
    fn push_afe(&mut self, id: NodeId, name: &str, attributes: &[Attribute]) {
        let attrs = Self::normalized_attributes(attributes);
        let start = self
            .afe
            .iter()
            .rposition(|e| matches!(e, FormattingEntry::Marker))
            .map_or(0, |i| i + 1);
        let matching: Vec<usize> = (start..self.afe.len())
            .filter(|&i| match &self.afe[i] {
                FormattingEntry::Element(el) => {
                    el.tag_name == name && Self::same_attributes(&el.attributes, &attrs)
                }
                FormattingEntry::Marker => false,
            })
            .collect();
        if matching.len() >= 3 {
            self.afe.remove(matching[0]);
        }
        self.afe
            .push(FormattingEntry::Element(ActiveFormattingElement {
                id,
                tag_name: name.to_ascii_lowercase(),
                attributes: attrs,
            }));
    }

    /// Removes every entry back to and including the last marker.
    fn clear_afe_to_marker(&mut self) {
        while let Some(entry) = self.afe.pop() {
            if matches!(entry, FormattingEntry::Marker) {
                break;
            }
        }
    }

    /// <https://html.spec.whatwg.org/#reconstruct-the-active-formatting-elements>
    fn reconstruct_afe(&mut self) {
        let needs_reconstruction = match self.afe.last() {
            None | Some(FormattingEntry::Marker) => false,
            Some(FormattingEntry::Element(el)) => !self.open.contains(&el.id),
        };
        if !needs_reconstruction {
            return;
        }

        let mut index = self.afe.len() - 1;
        loop {
            if index == 0 {
                break;
            }
            index -= 1;
            let at_or_before_marker = match &self.afe[index] {
                FormattingEntry::Marker => true,
                FormattingEntry::Element(el) => self.open.contains(&el.id),
            };
            if at_or_before_marker {
                index += 1;
                break;
            }
        }

        while index < self.afe.len() {
            let (name, attributes) = match &self.afe[index] {
                FormattingEntry::Element(el) => (el.tag_name.clone(), el.attributes.clone()),
                FormattingEntry::Marker => break,
            };
            let parent = self.current_node();
            let new_id = self.create_and_append_element(parent, &name, &attributes);
            if let FormattingEntry::Element(el) = &mut self.afe[index] {
                el.id = new_id;
            }
            index += 1;
        }
    }

    fn is_special(&self, id: NodeId) -> bool {
        self.document.tag_name(id).map_or(false, is_special_name)
    }

    fn in_scope_named(&self, name: &str) -> bool {
        for &id in self.open.iter().rev() {
            let tag = self.document.tag_name(id).unwrap_or("");
            if tag == name {
                return true;
            }
            if is_scope_boundary(tag) {
                return false;
            }
        }
        false
    }

    fn in_scope(&self, id: NodeId) -> bool {
        for &candidate in self.open.iter().rev() {
            if candidate == id {
                return true;
            }
            if is_scope_boundary(self.document.tag_name(candidate).unwrap_or("")) {
                return false;
            }
        }
        false
    }

    /// The "any other end tag" fallback used by the adoption agency when no
    /// active formatting element matches the end tag.
    fn generic_end_tag(&mut self, name: &str) {
        if let Some(pos) = self
            .open
            .iter()
            .rposition(|&id| self.document.tag_name(id) == Some(name))
        {
            self.open.truncate(pos);
        } else {
            self.error(format!("stray </{name}> end tag ignored"));
        }
    }

    // ---- adoption agency algorithm -----------------------------------------

    /// <https://html.spec.whatwg.org/#adoption-agency-algorithm>
    ///
    /// Implements the outer loop (bounded to eight iterations), the inner loop
    /// (including the `innerLoopCounter > 3` pruning and node replacement), the
    /// bookmark, the furthest-block/common-ancestor reparenting and every
    /// documented parse-error case. Foster parenting, the parser sanitizer and
    /// fragment abort are not modelled by this builder, so those branches of
    /// the modern spec text do not apply.
    fn adoption_agency(&mut self, subject: &str) {
        // Step 1: the current node is the subject and is not active: just pop.
        let current = self.current_node();
        if self.document.tag_name(current) == Some(subject) && !self.is_in_afe(current) {
            self.open.pop();
            return;
        }

        #[derive(Clone, Copy)]
        enum Bookmark {
            Replace(NodeId),
            InsertAfter(NodeId),
        }

        for _ in 0..8 {
            // Find the formatting element between the end of the list and the
            // last marker. If there is none, act as an ordinary end tag.
            let Some(fmt_index) = self.last_formatting_index(subject) else {
                self.generic_end_tag(subject);
                return;
            };
            let fmt = match &self.afe[fmt_index] {
                FormattingEntry::Element(el) => el.clone(),
                FormattingEntry::Marker => unreachable!(),
            };

            let Some(fmt_stack_index) = self.open.iter().rposition(|&id| id == fmt.id) else {
                self.error(format!(
                    "stray </{subject}> end tag: formatting element not in the stack of open elements"
                ));
                self.afe.remove(fmt_index);
                return;
            };
            if !self.in_scope(fmt.id) {
                self.error(format!(
                    "stray </{subject}> end tag: formatting element not in scope"
                ));
                return;
            }
            if fmt_stack_index + 1 != self.open.len() {
                self.error(format!("misnested </{subject}> end tag (adoption agency)"));
            }

            // Furthest block: the first special element at or below the
            // formatting element on the stack, searching toward the current
            // node. `<b><i>x</b>y</i>` has no special element there, so it
            // takes the "no furthest block" branch.
            let Some(fb_index) =
                (fmt_stack_index..self.open.len()).find(|&i| self.is_special(self.open[i]))
            else {
                self.open.truncate(fmt_stack_index);
                self.afe.remove(fmt_index);
                return;
            };
            let furthest_block = self.open[fb_index];
            let common_ancestor = self.open[fmt_stack_index.saturating_sub(1)];
            let mut bookmark = Bookmark::Replace(fmt.id);

            let mut node_index = fb_index;
            let mut last_node = furthest_block;
            let mut inner_counter = 0usize;
            loop {
                inner_counter += 1;
                if node_index == 0 {
                    break;
                }
                node_index -= 1;
                if self.open[node_index] == fmt.id {
                    break;
                }

                if inner_counter > 3 {
                    if let Some(pos) = self.afe_position(self.open[node_index]) {
                        self.afe.remove(pos);
                    }
                    self.open.remove(node_index);
                    continue;
                }
                let node = self.open[node_index];
                let Some(node_afe_index) = self.afe_position(node) else {
                    self.open.remove(node_index);
                    continue;
                };
                let node_fmt = match &self.afe[node_afe_index] {
                    FormattingEntry::Element(el) => el.clone(),
                    FormattingEntry::Marker => unreachable!(),
                };
                // Replace the node in both lists with a fresh element carrying
                // the original token's tag name and attributes.
                let new_node = self.create_element_from(&node_fmt);
                self.open[node_index] = new_node;
                self.afe[node_afe_index] = FormattingEntry::Element(ActiveFormattingElement {
                    id: new_node,
                    ..node_fmt
                });
                if last_node == furthest_block {
                    bookmark = Bookmark::InsertAfter(new_node);
                }
                self.move_node(last_node, new_node);
                last_node = new_node;
            }

            // Insert the last node into the common ancestor.
            self.move_node(last_node, common_ancestor);

            // Create the new formatting element, move the furthest block's
            // children into it, and append it to the furthest block.
            let new_element = self.create_element_from(&fmt);
            self.move_all_children(furthest_block, new_element);
            self.move_node(new_element, furthest_block);

            let new_entry = FormattingEntry::Element(ActiveFormattingElement {
                id: new_element,
                tag_name: fmt.tag_name.clone(),
                attributes: fmt.attributes.clone(),
            });
            match bookmark {
                Bookmark::Replace(old) => {
                    if let Some(pos) = self.afe_position(old) {
                        self.afe[pos] = new_entry;
                    } else if let Some(pos) = self.last_formatting_index(&fmt.tag_name) {
                        self.afe[pos] = new_entry;
                    } else {
                        self.afe.push(new_entry);
                    }
                }
                Bookmark::InsertAfter(previous) => {
                    if let Some(pos) = self.afe_position(previous) {
                        self.afe.insert(pos + 1, new_entry);
                    } else {
                        self.afe.push(new_entry);
                    }
                    if let Some(pos) = self.afe_position(fmt.id) {
                        self.afe.remove(pos);
                    }
                }
            }

            // Replace the formatting element on the stack immediately below
            // the furthest block, then run the outer loop again.
            if let Some(pos) = self.open.iter().position(|&id| id == fmt.id) {
                self.open.remove(pos);
            }
            if let Some(pos) = self.open.iter().position(|&id| id == furthest_block) {
                self.open.insert(pos + 1, new_element);
            }
        }
    }

    // ---- DOM insertion helpers --------------------------------------------

    fn create_element_from(&mut self, el: &ActiveFormattingElement) -> NodeId {
        let node = self.document.create_element(&el.tag_name);
        for attr in &el.attributes {
            if let Err(e) = self.document.set_attribute(node, &attr.name, &attr.value) {
                self.error(format!("attribute {:?} rejected: {e}", attr.name));
            }
        }
        node
    }

    /// Moves `node` under `parent` (detaching it from its current parent).
    fn move_node(&mut self, node: NodeId, parent: NodeId) {
        if let Err(e) = self.document.append_child(parent, node) {
            self.error(format!("DOM node move failed: {e}"));
        }
    }

    /// Moves all children of `from` to `to`, preserving their order.
    fn move_all_children(&mut self, from: NodeId, to: NodeId) {
        let children = self.document.children(from).to_vec();
        for child in children {
            if let Err(e) = self.document.append_child(to, child) {
                self.error(format!("DOM child move failed: {e}"));
            }
        }
    }

    fn append(&mut self, parent: NodeId, child: NodeId) {
        if let Err(e) = self.document.append_child(parent, child) {
            self.error(format!("DOM insertion failed: {e}"));
        }
    }

    fn append_text(&mut self, parent: NodeId, text: &str) {
        if let Err(e) = self.document.append_text(parent, text) {
            self.error(format!("DOM text insertion failed: {e}"));
        }
    }
}
