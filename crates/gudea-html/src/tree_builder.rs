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
//! * **Table-family insertion modes** — the WHATWG `in table`, `in table
//!   text`, `in caption`, `in column group`, `in table body`, `in row` and
//!   `in cell` modes are implemented as a stack of modes. A bare `<tr>` (or
//!   `<td>`/`<th>`) in a table gets an implied `tbody` (and an implied `tr` for
//!   a bare cell); explicit sections, captions and column groups stay direct
//!   children of the table and are closed by the following structural token.
//! * **Foster parenting** — in the table-family modes, misplaced character
//!   data and start tags are inserted before the innermost table (in the
//!   table's parent) instead of at the current node. Whitespace-only text in
//!   `in table`/`in table text` stays in the table, and content inside a cell
//!   or caption follows the ordinary in-body rules and is not foster-parented.
//! * **Implied end tags** — a block-level start tag closes an open `p`, `dt`
//!   or `dd`; `li` closes `li`; `option` closes `option`; `optgroup` closes
//!   `option` and `optgroup`. Within tables the insertion modes above apply
//!   the corresponding implied closes. `</body>` and `</html>` switch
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
//!   formatting and other non-option tags are ignored with a parse error, and
//!   `input`/`textarea`/`keygen` break out of the select and are reprocessed in
//!   "in body". This yields the strict option trees that html5lib/parse5
//!   produce.
//! * **Form insertion** — the form element pointer ignores a nested `<form>`
//!   start tag with a parse error, `</form>` clears the pointer, a new
//!   `<button>` implicitly closes a button in scope, and `<textarea>` applies
//!   the "ignore one leading LF" RCDATA rule. Form *association* of controls
//!   is computed by nearest ancestor `form` in `gudea-dom`.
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
//!   [`ParseError`]; the tag is processed as a plain start tag. In foreign
//!   content the slash is acknowledged: `<circle/>` creates an empty element
//!   that is not pushed on the open-element stack.
//! * **Foreign content (SVG/MathML)** — `<svg>` and `<math>` insert elements
//!   in the SVG and MathML namespaces (recorded as [`Namespace`] data on
//!   `NodeData::Element`). Descendants inherit that namespace, adjusted tag
//!   and attribute names are applied from the documented tables, and a
//!   self-closing slash closes the element. `foreignObject`/`desc`/`title`
//!   in SVG and `annotation-xml` with an HTML `encoding` are HTML integration
//!   points whose children use the HTML rules. HTML breakout tags close
//!   foreign content, and `</svg>`/`</math>` pop back to HTML. See
//!   `tests/foreign_content.rs`.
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
//!   sanitizer exists in this builder. The "in scope" check uses the default
//!   scope-boundary set only, except for the table-family modes' dedicated
//!   "in table scope" check.
//! * Foster parenting uses the table's parent when the table has one; the
//!   fallback "insert into the element below the table on the stack" branch
//!   is only reached in fragment parsing with a parentless scaffold table,
//!   which the fragment seed stack prevents in practice (the scaffold table
//!   always has the scaffold `html` as its parent). The adoption agency
//!   itself still uses the element immediately below the formatting element
//!   as its common ancestor.
//! * Table sub-elements placed by the table-family modes follow the standard
//!   implied `tbody`/`tr` rules; frameset is still outside this builder's
//!   subset (template is implemented, with its contents in a separate
//!   document fragment).
//! * Foreign content is a documented subset (see below), not the full
//!   insertion-mode machinery: there are no SVG `script`/`style` elements, no
//!   full MathML token/operator dictionary, and no CSS or
//!   presentation-attribute integration. End-tag matching is ASCII
//!   case-insensitive so an end tag can close a case-adjusted element such as
//!   `foreignObject`. Foreign content is not combined with the table-family
//!   modes: a `<svg>` token dispatches before table dispatch.
//! * `script` is treated as a body-level element (it is not in the
//!   milestone's head-only list), so a leading `<script>` goes into `body`.
//! * The "after body"/"after after body" modes do not pop the open-element
//!   stack, so trailing content stays inside whatever element was open at
//!   `</body>`. Only comments are redirected to `html`. Character tokens and
//!   start tags in those modes are reprocessed using the "in body" rules with
//!   a parse error, rather than going through a separate insertion location.
//! * End-tag matching outside `select` and the table-family modes does not
//!   use scope boundaries: an end tag closes the nearest matching element
//!   even across `table`/`body` boundaries. Inside tables the dedicated
//!   insertion-mode rules use "in table scope", so nested tables keep their
//!   own rows and cells. "In select" end tags use their own direct rules.
//! * A doctype token is always placed as the first child of the document,
//!   even when it appears mid-stream; `force_quirks` has no DOM
//!   representation and is ignored (quirks mode is not modelled).
//! * Table sub-element placement follows the insertion modes rather than the
//!   literal source nesting; only the documented subset of each mode's token
//!   dispatch is implemented (see "Explicitly unsupported" below).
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
//! 221 tests: 3 unit tests, 43 tests in `tests/foreign_content.rs`, 42 tests
//! in `tests/table_modes.rs`, 32 tests in `tests/parsing.rs`, 29 tests in
//! `tests/tokenizer.rs`, 28 tests in `tests/adoption_agency.rs`, 23 tests in
//! `tests/fragment.rs`, 20 tests in `tests/forms.rs` and 1 doc test.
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
//!   reference decoding); `</nameX` does not terminate — **Implemented and
//!   tested** in `tests/tokenizer.rs` and `tests/forms.rs`.
//! * RCDATA elements (`textarea title`): content captured with character
//!   reference decoding (`<textarea>a &amp; b</textarea>` yields `a & b`);
//!   `<textarea>` ignores one leading LF — **Implemented and tested**.
//! * Implied end tags: `p` closed by block-level start tags; `li` by `li`;
//!   `dt`/`dd` by `dt`/`dd` and block-level tags; `option` by
//!   `option`/`optgroup`; `optgroup` by `optgroup` — **Implemented and tested**.
//! * Table-family insertion modes with implied `tbody`/`tr`, caption, column
//!   group and row/cell implied closes — **Implemented and tested** in
//!   `tests/table_modes.rs`, `tests/parsing.rs` and `tests/adoption_agency.rs`.
//! * Foster parenting of misplaced text/formatting before a table, with
//!   whitespace-only text retained by `in table text` — **Implemented and
//!   tested** in `tests/table_modes.rs`.
//! * "In select" subtree: formatting and other non-option tags are ignored
//!   with a parse error; `option`/`optgroup` implied closes insert directly;
//!   `input`/`textarea`/`keygen` break out — **Implemented and tested** in
//!   `tests/parsing.rs` and `tests/forms.rs`.
//! * Form insertion: nested `<form>` ignored with a parse error, `</form>`
//!   clears the form pointer, nested `<button>` implicitly closes the previous
//!   one, `textarea` strips one leading LF from RCDATA — **Implemented and
//!   tested** in `tests/forms.rs`. The same "ignore one leading LF" rule is
//!   applied to `pre` and `listing` (the flag is cancelled by any token other
//!   than the immediately following character data), which also keeps
//!   parse → serialize → parse a fixed point for those elements —
//!   **Implemented and tested** in `tests/conformance_states.rs`.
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
//! * SVG foreign content: `<svg>` roots, nested `svg`/`g`/shapes, the SVG
//!   tag-name and attribute case-adjustment tables, `xlink`/`xml` qualified
//!   attributes, acknowledged self-closing syntax, `foreignObject`/`desc`/
//!   `title` HTML integration points, HTML breakout tags and `</svg>` exit —
//!   **Implemented and tested** in `tests/foreign_content.rs`.
//! * MathML foreign content: `<math>` roots, `mi`/`mo`/`mn`/`ms`/`mtext`
//!   token text, `definitionURL` adjustment and `annotation-xml` with an HTML
//!   `encoding` as an HTML integration point — **Implemented and tested** in
//!   `tests/foreign_content.rs`.
//! * Foreign serialization: adjusted attribute case, camelCase tag names and
//!   self-closing form for childless foreign elements; parse-serialize-parse
//!   fixed points for the supported subset — **Implemented and tested** in
//!   `tests/foreign_content.rs`.
//!
//! ### Explicitly unsupported
//!
//! * **Full foreign content** — **Partially implemented**. Only the
//!   documented SVG/MathML subset above exists. There are no SVG `script` or
//!   `style` elements, no full MathML token/operator support, no
//!   presentation-attribute or CSS integration, and no foreign-content
//!   interaction with the table-family modes. Unsupported foreign markup is
//!   still inserted deterministically as an element in the current foreign
//!   namespace rather than being faked.
//! * **Full foster-parenting coverage** — **Partially implemented**. Text,
//!   comments (at the current node, as specified) and misplaced start/end tags
//!   are handled by the table-family modes; the template foster target (a
//!   template opened below the innermost table receives the node) is
//!   implemented, while the fragment-only "insert into the element below the
//!   table" fallback is out of scope.
//! * **Frameset** — **Planned**. `<frameset>`/`<frame>` are ordinary
//!   elements; the frameset insertion modes are not implemented.
//! * **Template element** — **Implemented but not fully tested** (documented
//!   subset, Wave 18). A `<template>` start tag inserts the element, pushes
//!   the "in template" insertion mode and an active-formatting marker; its
//!   children are placed in a separate template contents document fragment
//!   (the `HTMLTemplateElement.content` equivalent, stored by `gudea-dom` on
//!   the template node and serialized as the element's content).
//!   `</template>` pops through the template, clears formatting to its marker
//!   and restores the table-mode stack; EOF inside a template closes it with
//!   a parse error. Table-family start tags inside a template switch its
//!   insertion mode exactly as the standard describes, and foster parenting
//!   prefers a template opened below the innermost table. Foreign
//!   (SVG/MathML) `template` elements are ordinary foreign elements with no
//!   template contents.
//! * **`form="id"` association** — **Planned**. The form element pointer and
//!   nested-form handling are implemented; the `form` attribute override is
//!   not. Controls associate with their nearest ancestor `form`.
//! * **Fragment parsing API** — **Implemented (documented subset)**.
//!   [`parse_fragment`] parses content as the children of a context element
//!   ([`FragmentContext`]) with the same insertion rules as documents, but
//!   without creating implied `html`/`head`/`body` elements: a hidden
//!   scaffold stack seeds the context's insertion mode(s) (for example
//!   "in table" for a `table` context, so a bare `<tr>` implies a `tbody`;
//!   RCDATA for `title`/`;extarea`; RAWTEXT for `script`/`style`; "in
//!   select" for `select`, "in template" for `template`) and is spliced out
//!   of the finished tree. The returned `Document`'s document node is the
//!   detached fragment container: its children are the fragment's top-level
//!   nodes (`gudea-dom` has a `DocumentFragment` node type, used for template
//!   contents, but fragment parsing keeps returning a whole `Document` for
//!   the container). Unsupported contexts fall back to the generic in-body
//!   context. `html`/`head`/`body` start tags and doctypes inside a fragment
//!   are ignored with a parse error. One representation limit: a top-level
//!   text node produced by a RAWTEXT context has no raw-text parent in the
//!   container, so the DOM serializer escapes it like ordinary text;
//!   RAWTEXT fragment round-trips are therefore not fixed points (RCDATA
//!   contexts are, because character references decode on reparse).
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
use gudea_dom::{Document, Namespace, NodeId};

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

/// The context element for fragment parsing: the element whose children the
/// fragment source is parsed as if it were the content of.
///
/// Only the contexts listedto [`FragmentContext::Generic`]; see the variant
///, which is out of scope) to
/// [`FragmentContext::Generic`]; see the variant docs for the exact rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FragmentContext {
    /// Generic in-body context: content parsed as if inside a `div`/`body`
    /// (or any other ordinary element). This is also the documented fallback
    /// for every unsupported context element name.
    #[default]
    Generic,
    /// Context element `table` ("in table" insertion mode). A bare `<tr>` or
    /// cell in the fragment gets an implied `tbody` (and row), exactly as in
    /// a document table, and misplaced content is foster-parented before the
    /// (scaffold) table, which surfaces as fragment siblings.
    Table,
    /// Context element `tbody`, `thead` or `tfoot` ("in table body" mode),
    /// represented by a scaffold `tbody` element.
    TableBody,
    /// Context element `tr` ("in row" mode): a bare cell stays a cell.
    TableRow,
    /// Context element `td` or `th` ("in cell" mode), represented by a
    /// scaffold `td` element. Flow content follows the in-body rules.
    TableCell,
    /// Context element `select` ("in select" mode): only `option`/`optgroup`
    /// structure is built; other tags are ignored with a parse error, as in
    /// documents.
    Select,
    /// Context element `title` (RCDATA): the whole fragment is character
    /// data with character references decoded; markup such as `<b>` stays
    /// literal text up to a matching `</title>`.
    Title,
    /// Context element `textarea` (RCDATA). Unlike a real `<textarea>` start
    /// tag in a document, no leading LF is stripped: the context element is
    /// not a token, so the fragment is taken verbatim (with RCDATA decoding).
    Textarea,
    /// Context element `script` (RAWTEXT): fragment text is taken verbatim
    /// with no character-reference decoding, up to a matching `</script>`.
    Script,
    /// Context element `style` (RAWTEXT), like [`FragmentContext::Script`].
    Style,
    /// Context element `template`: content is parsed as template contents
    /// with the "in template" insertion mode, as if it were the children of a
    /// `<template>` element. Template content fragments are returned as
    /// ordinary fragment children (the returned document's node is the
    /// fragment container).
    Template,
}

impl FragmentContext {
    /// Maps a context element tag name to a fragment context.
    ///
    /// The name is ASCII-lowercased and trimmed. Recognised names are
    /// `table`, `tbody`/`thead`/`tfoot`, `tr`, `td`/`th`, `select`, `title`,
    /// `textarea`, `script`, `style` and `template`. Every other name —
    /// including `html`, `head`, `body`, unknown names and the empty
    /// string — falls back to [`FragmentContext::Generic`].
    pub fn from_tag_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "table" => FragmentContext::Table,
            "tbody" | "thead" | "tfoot" => FragmentContext::TableBody,
            "tr" => FragmentContext::TableRow,
            "td" | "th" => FragmentContext::TableCell,
            "select" => FragmentContext::Select,
            "title" => FragmentContext::Title,
            "textarea" => FragmentContext::Textarea,
            "script" => FragmentContext::Script,
            "style" => FragmentContext::Style,
            "template" => FragmentContext::Template,
            _ => FragmentContext::Generic,
        }
    }

    /// The representative context tag name for this context.
    ///
    /// [`FragmentContext::Generic`] reports `"body"`; `TableBody` reports
    /// `"tbody"` and `TableCell` reports `"td"` (the scaffold element names).
    pub fn tag_name(self) -> &'static str {
        match self {
            FragmentContext::Generic => "body",
            FragmentContext::Table => "table",
            FragmentContext::TableBody => "tbody",
            FragmentContext::TableRow => "tr",
            FragmentContext::TableCell => "td",
            FragmentContext::Select => "select",
            FragmentContext::Title => "title",
            FragmentContext::Textarea => "textarea",
            FragmentContext::Script => "script",
            FragmentContext::Style => "style",
            FragmentContext::Template => "template",
        }
    }
}

/// The result of parsing an HTML fragment.
///
/// The fragment is represented by the returned [`Document`] itself: the
/// document node is a detached container whose children are the fragment's
/// top-level nodes, in order, with no implied `html`/`head`/`body` wrappers
/// and no context element. `root` is always `document.root()`; serializing it
/// with [`Document::serialize`] yields the fragment serialization (the
/// `innerHTML` equivalent). Node ids are only meaningful in this document's
/// arena.
pub struct FragmentParseResult {
    /// The document whose node is the detached fragment container.
    pub document: Document,
    /// The fragment container node (`document.root()`), whose children are
    /// the fragment's top-level nodes.
    pub root: NodeId,
    /// Recoverable errors recorded during tree construction.
    pub errors: Vec<ParseError>,
}

/// Parses `source` as the children of a context element named by `context`,
/// without creating implied `html`/`head`/`body` elements.
///
/// The builder runs the same insertion rules as [`parse`], seeded with a
/// hidden scaffold stack for the context element (see [`FragmentContext`]);
/// the scaffold elements are spliced out of the finished tree, so only the
/// fragment's own nodes remain, as children of [`FragmentParseResult::root`].
/// `html`/`head`/`body` start tags and doctypes in the fragment are ignored
/// with a parse error. Like [`parse`], this never fails on malformed input;
/// only tree-construction errors are reported here.
pub fn parse_fragment(source: &str, context: FragmentContext) -> FragmentParseResult {
    let mut tokenizer = Tokenizer::new(source);
    let mut builder = TreeBuilder::new_fragment(context, &mut tokenizer);
    loop {
        let token = tokenizer.next_token();
        let eof = matches!(token, Token::EndOfFile);
        builder.process(&token, &mut tokenizer);
        if eof {
            break;
        }
    }
    builder.finish_fragment()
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

/// The WHATWG table-family insertion modes.
///
/// The modes form a stack because a table can be nested inside a cell of an
/// outer table. Each `<table>` pushes `Table`; a table section pushes
/// `TableBody`, a row pushes `Row`, and a cell pushes `Cell`. Closing the
/// corresponding element pops back to the enclosing mode. `TableText` is a
/// transient state used while character tokens in `Table` are collected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableMode {
    Table,
    TableText,
    Caption,
    ColumnGroup,
    TableBody,
    Row,
    Cell,
    /// The WHATWG "in template" insertion mode. Pushed onto the separate
    /// template-mode stack by a `<template>` start tag.
    Template,
}

/// One entry of the WHATWG "stack of template insertion modes".
///
/// The standard stores the current template insertion mode; this builder
/// instead keeps the real insertion mode on the table-family stack (pushing
/// [`TableMode::Template`] when a template opens and the appropriate table
/// mode when the template contents open one), so an entry only needs to
/// remember how deep the table-mode stack was when the template opened.
/// `</template>` then restores exactly the modes from before the template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TemplateEntry {
    /// `self.table_modes.len()` when the template was opened.
    table_depth: usize,
}

/// Elements that end a table-context when a structural token is reprocessed.
const TABLE_CONTEXT_ELEMENTS: &[&str] = &["table", "tbody", "thead", "tfoot", "tr"];

/// End tags the "in table" mode ignores with a parse error.
const IN_TABLE_IGNORED_END: &[&str] = &[
    "body", "caption", "col", "colgroup", "html", "tbody", "td", "tfoot", "th", "thead", "tr",
];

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

/// Whether an `<input>` token has `type=hidden` (ASCII case-insensitive).
fn is_hidden_input(attributes: &[Attribute]) -> bool {
    attributes
        .iter()
        .any(|a| a.name.eq_ignore_ascii_case("type") && a.value.eq_ignore_ascii_case("hidden"))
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

// ---- foreign content (SVG / MathML) ---------------------------------------

/// HTML start tags that break out of foreign content (the WHATWG "in foreign
/// content" breakout list). A `<font>` breaks out only when it carries a
/// `color`, `face` or `size` attribute in the standard; here `font` is always
/// a breakout tag — a documented, deterministic simplification.
const FOREIGN_BREAKOUT_ELEMENTS: &[&str] = &[
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "i",
    "img",
    "li",
    "listing",
    "menu",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "ruby",
    "s",
    "small",
    "span",
    "strong",
    "strike",
    "sub",
    "sup",
    "table",
    "tt",
    "u",
    "ul",
    "var",
];

/// SVG tag-name adjustments (WHATWG "adjust SVG tag names"). The tokenizer
/// lowercases tag names, so the left column is the lowercase form it emits.
const SVG_TAG_NAME_ADJUSTMENTS: &[(&str, &str)] = &[
    ("altglyph", "altGlyph"),
    ("altglyphdef", "altGlyphDef"),
    ("altglyphitem", "altGlyphItem"),
    ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
    ("clippath", "clipPath"),
    ("feblend", "feBlend"),
    ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"),
    ("fecomposite", "feComposite"),
    ("feconvolvematrix", "feConvolveMatrix"),
    ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"),
    ("fedistantlight", "feDistantLight"),
    ("fedropshadow", "feDropShadow"),
    ("feflood", "feFlood"),
    ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"),
    ("fefuncg", "feFuncG"),
    ("fefuncr", "feFuncR"),
    ("fegaussianblur", "feGaussianBlur"),
    ("feimage", "feImage"),
    ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"),
    ("femorphology", "feMorphology"),
    ("feoffset", "feOffset"),
    ("fepointlight", "fePointLight"),
    ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"),
    ("fetile", "feTile"),
    ("feturbulence", "feTurbulence"),
    ("foreignobject", "foreignObject"),
    ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"),
    ("radialgradient", "radialGradient"),
    ("textpath", "textPath"),
];

/// SVG attribute case adjustments (WHATWG "adjust SVG attributes"). The
/// tokenizer emits lowercase attribute names, so the left column is the
/// lowercase spelling and the right column is the adjusted camelCase spelling
/// stored on the DOM node and emitted by the serializer.
const SVG_ATTRIBUTE_ADJUSTMENTS: &[(&str, &str)] = &[
    ("attributename", "attributeName"),
    ("attributetype", "attributeType"),
    ("basefrequency", "baseFrequency"),
    ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"),
    ("clippathunits", "clipPathUnits"),
    ("diffuseconstant", "diffuseConstant"),
    ("edgemode", "edgeMode"),
    ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"),
    ("gradienttransform", "gradientTransform"),
    ("gradientunits", "gradientUnits"),
    ("kernelmatrix", "kernelMatrix"),
    ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"),
    ("keysplines", "keySplines"),
    ("keytimes", "keyTimes"),
    ("lengthadjust", "lengthAdjust"),
    ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"),
    ("markerunits", "markerUnits"),
    ("markerwidth", "markerWidth"),
    ("maskcontentunits", "maskContentUnits"),
    ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"),
    ("pathlength", "pathLength"),
    ("patterncontentunits", "patternContentUnits"),
    ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"),
    ("pointsatx", "pointsAtX"),
    ("pointsaty", "pointsAtY"),
    ("pointsatz", "pointsAtZ"),
    ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"),
    ("primitiveunits", "primitiveUnits"),
    ("refx", "refX"),
    ("refy", "refY"),
    ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"),
    ("requiredextensions", "requiredExtensions"),
    ("requiredfeatures", "requiredFeatures"),
    ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"),
    ("spreadmethod", "spreadMethod"),
    ("startoffset", "startOffset"),
    ("stddeviation", "stdDeviation"),
    ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"),
    ("systemlanguage", "systemLanguage"),
    ("tablevalues", "tableValues"),
    ("targetx", "targetX"),
    ("targety", "targetY"),
    ("textlength", "textLength"),
    ("viewbox", "viewBox"),
    ("viewtarget", "viewTarget"),
    ("xchannelselector", "xChannelSelector"),
    ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan"),
];

/// Foreign attributes with a prefix/namespace (WHATWG "adjust foreign
/// attributes"). Attribute namespaces are not modelled separately; the
/// qualified name is stored verbatim on the element.
const FOREIGN_ATTRIBUTE_ADJUSTMENTS: &[(&str, &str)] = &[
    ("xlink:actuate", "xlink:actuate"),
    ("xlink:arcrole", "xlink:arcrole"),
    ("xlink:href", "xlink:href"),
    ("xlink:role", "xlink:role"),
    ("xlink:show", "xlink:show"),
    ("xlink:title", "xlink:title"),
    ("xlink:type", "xlink:type"),
    ("xml:base", "xml:base"),
    ("xml:lang", "xml:lang"),
    ("xml:space", "xml:space"),
    ("xmlns", "xmlns"),
    ("xmlns:xlink", "xmlns:xlink"),
];

/// MathML attribute adjustments (WHATWG "adjust MathML attributes").
const MATHML_ATTRIBUTE_ADJUSTMENTS: &[(&str, &str)] = &[("definitionurl", "definitionURL")];

/// MathML text integration points: character data is inserted directly and
/// is not subject to active-formatting reconstruction.
const MATHML_TEXT_INTEGRATION_ELEMENTS: &[&str] = &["mi", "mo", "mn", "ms", "mtext"];

/// SVG elements whose children are parsed as HTML (HTML integration points).
const SVG_HTML_INTEGRATION_ELEMENTS: &[&str] = &["foreignobject", "desc", "title"];

/// Applies the SVG tag-name adjustment table to a lowercased tag name.
fn adjust_svg_tag_name(name: &str) -> String {
    SVG_TAG_NAME_ADJUSTMENTS
        .iter()
        .find(|(from, _)| *from == name)
        .map_or_else(|| name.to_string(), |(_, to)| (*to).to_string())
}

/// Applies the foreign-attribute adjustment tables to a token's attributes.
/// HTML attributes are lowercased as usual; foreign attributes keep the case
/// prescribed by the relevant adjustment table.
fn adjust_foreign_attributes(namespace: Namespace, attributes: &[Attribute]) -> Vec<Attribute> {
    attributes
        .iter()
        .map(|attr| {
            let lower = attr.name.to_ascii_lowercase();
            let name = if let Some((_, adjusted)) = FOREIGN_ATTRIBUTE_ADJUSTMENTS
                .iter()
                .find(|(from, _)| *from == lower)
            {
                (*adjusted).to_string()
            } else {
                let table = match namespace {
                    Namespace::Svg => SVG_ATTRIBUTE_ADJUSTMENTS,
                    Namespace::MathMl => MATHML_ATTRIBUTE_ADJUSTMENTS,
                    Namespace::Html => &[],
                };
                table
                    .iter()
                    .find(|(from, _)| *from == lower)
                    .map_or(lower.clone(), |(_, to)| (*to).to_string())
            };
            Attribute {
                name,
                value: attr.value.clone(),
            }
        })
        .collect()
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
    /// Stack of active table-family insertion modes. Empty means the parser is
    /// in "in body" (or one of the after-body modes) with no table open.
    table_modes: Vec<TableMode>,
    /// Character data collected while in the transient "in table text" mode.
    /// Flushed on the next non-character token: whitespace is inserted into
    /// the table, non-whitespace is foster-parented before the table.
    pending_table_text: String,
    /// Set while a token is processed with foster parenting enabled. Nodes are
    /// inserted before the table (in the table's parent) instead of at the
    /// current node, while still being pushed on the open-element stack.
    foster_parenting: bool,
    /// The list of active formatting elements, in insertion order. `Marker`
    /// entries are inserted on entering `td`/`th`/`caption` (and
    /// `applet`/`marquee`/`object`) and stop reconstruction/rewind at cell and
    /// caption boundaries.
    afe: Vec<FormattingEntry>,
    /// The "form element pointer": the most recently opened `form` element.
    /// A second `<form>` start tag is ignored with a parse error while this
    /// pointer still refers to an element on the open-element stack. Form
    /// *association* of controls is computed by nearest ancestor form in the
    /// DOM data model; this pointer exists only to enforce the nested-form
    /// parse rule.
    form_element: Option<NodeId>,
    /// Set when an element for which the HTML "ignore one leading LF" rule
    /// applies is inserted: `textarea` (RCDATA) plus `pre` and `listing`.
    /// The rule strips one U+000A from the *immediately following* character
    /// token, which is why any other token clears the flag (see
    /// [`TreeBuilder::process`]).
    pending_leading_lf: bool,
    /// Fragment parsing (see [`parse_fragment`]): when set, no
    /// `html`/`head`/`body` elements are created for the content, `ensure_*`
    /// helpers are no-ops returning the current node, and the scaffold stack
    /// recorded in `scaffolds` is spliced out of the finished tree.
    fragment: bool,
    /// Scaffold elements created to seed a fragment parse's insertion mode,
    /// in stack order (shallowest first). Empty for document parses.
    scaffolds: Vec<NodeId>,
    /// The WHATWG "stack of template insertion modes". A `<template>` start
    /// tag pushes [`TableMode::Template`]; `</template>` pops to the mode
    /// below, and EOF pops remaining template modes with a parse error. Its
    /// depth also marks the "template" entries in the active formatting list.
    template_modes: Vec<TemplateEntry>,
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
            table_modes: Vec::new(),
            pending_table_text: String::new(),
            foster_parenting: false,
            afe: Vec::new(),
            form_element: None,
            pending_leading_lf: false,
            fragment: false,
            scaffolds: Vec::new(),
            template_modes: Vec::new(),
        }
    }

    /// Seeds a fragment parse for `context`.
    ///
    /// A scaffold `html` element is placed on the open-element stack (as in
    /// the standard's fragment algorithm; it also gives the adoption agency
    /// a common ancestor below any top-level formatting element). The
    /// context element itself is then built by feeding synthetic start-tag
    /// tokens through the ordinary dispatch, so insertion-mode stacks,
    /// active-formatting markers and the tokenizer's RAWTEXT/RCDATA switch
    /// are exactly what the same markup would produce in a document — e.g.
    /// the `tr` scaffold implies a `tbody` and switches to "in row". The
    /// resulting open stack is recorded as the scaffold list; the elements
    /// are removed from the tree again by [`Self::finish_fragment`].
    fn new_fragment(context: FragmentContext, tokenizer: &mut Tokenizer) -> Self {
        let mut builder = TreeBuilder::new();
        builder.fragment = true;
        let html = builder.document.create_element("html");
        let root = builder.document.root();
        builder.append(root, html);
        builder.open.push(html);
        builder.html = Some(html);
        let chain: &[&str] = match context {
            FragmentContext::Generic => &[],
            FragmentContext::Table => &["table"],
            FragmentContext::TableBody => &["table", "tbody"],
            FragmentContext::TableRow => &["table", "tr"],
            FragmentContext::TableCell => &["table", "tr", "td"],
            FragmentContext::Select => &["select"],
            FragmentContext::Title => &["title"],
            FragmentContext::Textarea => &["textarea"],
            FragmentContext::Script => &["script"],
            FragmentContext::Style => &["style"],
            FragmentContext::Template => &["template"],
        };
        for &tag in chain {
            let token = Token::StartTag {
                name: tag.to_string(),
                attributes: Vec::new(),
                self_closing: false,
            };
            builder.process(&token, tokenizer);
        }
        // The context element is not a start-tag token in the source, so the
        // "ignore one leading LF" rule for a real <textarea> must not eat
        // the fragment's first character.
        builder.pending_leading_lf = false;
        builder.scaffolds = builder.open.clone();
        builder
    }

    /// Finishes a fragment parse by splicing every scaffold element out of
    /// the tree: each scaffold's children take its place in its parent, in
    /// order, and the scaffold node is detached. Deepest scaffolds first, so
    /// children promoted into a parent scaffold are promoted again when that
    /// scaffold is spliced. Siblings foster-parented next to a scaffold (for
    /// example text before a scaffold table) keep their position.
    fn finish_fragment(mut self) -> FragmentParseResult {
        let root = self.document.root();
        while let Some(scaffold) = self.scaffolds.pop() {
            // A template scaffold's children live in its template contents
            // fragment (detached, not linked into the tree): promote those
            // children to the scaffold's parent before splicing it out.
            if let Some(contents) = self.document.template_contents_of(scaffold) {
                let children = self.document.children(contents).to_vec();
                let parent = self.document.parent(scaffold).unwrap_or(root);
                for child in children {
                    if let Err(e) = self.document.insert_before(parent, child, Some(scaffold)) {
                        self.error(format!("fragment scaffold splice failed: {e}"));
                    }
                }
            }
            match self.document.parent(scaffold) {
                Some(parent) => {
                    let children = self.document.children(scaffold).to_vec();
                    for child in children {
                        if let Err(e) = self.document.insert_before(parent, child, Some(scaffold)) {
                            self.error(format!("fragment scaffold splice failed: {e}"));
                        }
                    }
                    if let Err(e) = self.document.remove_child(parent, scaffold) {
                        self.error(format!("fragment scaffold removal failed: {e}"));
                    }
                }
                None => {
                    // A scaffold detached by an exotic reparenting keeps its
                    // children reachable at the fragment root.
                    let children = self.document.children(scaffold).to_vec();
                    for child in children {
                        if let Err(e) = self.document.append_child(root, child) {
                            self.error(format!("fragment scaffold splice failed: {e}"));
                        }
                    }
                }
            }
        }
        FragmentParseResult {
            document: self.document,
            root,
            errors: self.errors,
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

    // ---- foreign content helpers ------------------------------------------

    /// Whether `id` is an HTML integration point: its children are parsed with
    /// the ordinary HTML rules even though the element itself is foreign.
    fn is_html_integration_point(&self, id: NodeId) -> bool {
        let tag = self.document.tag_name(id).unwrap_or("");
        match self.document.namespace(id) {
            Namespace::Svg => SVG_HTML_INTEGRATION_ELEMENTS
                .iter()
                .any(|name| tag.eq_ignore_ascii_case(name)),
            Namespace::MathMl => {
                tag.eq_ignore_ascii_case("annotation-xml")
                    && self
                        .document
                        .attribute(id, "encoding")
                        .is_some_and(|value| {
                            value.eq_ignore_ascii_case("text/html")
                                || value.eq_ignore_ascii_case("application/xhtml+xml")
                        })
            }
            Namespace::Html => false,
        }
    }

    /// Whether `id` is a MathML text integration point (`mi`, `mo`, `mn`,
    /// `ms`, `mtext`). Their character data is inserted directly at the
    /// current node instead of going through the HTML formatting rules.
    fn is_mathml_text_integration_point(&self, id: NodeId) -> bool {
        self.document.namespace(id) == Namespace::MathMl
            && self.document.tag_name(id).is_some_and(|tag| {
                MATHML_TEXT_INTEGRATION_ELEMENTS
                    .iter()
                    .any(|name| tag.eq_ignore_ascii_case(name))
            })
    }

    /// Whether character data at the current insertion location is inserted
    /// directly, with no active-formatting reconstruction. This is true in
    /// all foreign content, including the MathML text integration points.
    fn text_is_foreign(&self) -> bool {
        let current = self.current_node();
        self.foreign_content_namespace().is_some() || self.is_mathml_text_integration_point(current)
    }

    /// The namespace in which a token at the current insertion location is
    /// processed. `None` means the HTML insertion rules apply: either the
    /// current node is an HTML element, or it is an HTML integration point.
    /// MathML text integration points (`mi`, `mo`, …) stay foreign for
    /// start-tag namespace purposes, as in the standard.
    fn foreign_content_namespace(&self) -> Option<Namespace> {
        let current = self.current_node();
        let namespace = self.document.namespace(current);
        if namespace == Namespace::Html || self.is_html_integration_point(current) {
            None
        } else {
            Some(namespace)
        }
    }

    /// Inserts a foreign element in `namespace`, applying the case-adjustment
    /// tables. The element is appended at the current insertion location
    /// (honouring foster parenting when active) but is not pushed on the open
    /// stack here; callers decide whether the token was self-closing.
    fn insert_foreign_element(
        &mut self,
        tag_name: &str,
        attributes: &[Attribute],
        namespace: Namespace,
    ) -> NodeId {
        let mut adjusted = adjust_foreign_attributes(namespace, attributes);
        // The standard lowercases the `encoding` value on MathML
        // `annotation-xml` so the HTML-integration-point test is stable.
        if namespace == Namespace::MathMl && tag_name.eq_ignore_ascii_case("annotation-xml") {
            for attr in &mut adjusted {
                if attr.name.eq_ignore_ascii_case("encoding") {
                    attr.value = attr.value.to_ascii_lowercase();
                }
            }
        }
        let el = self.document.create_element_ns(tag_name, namespace);
        for attr in &adjusted {
            if let Err(e) = self.document.set_attribute(el, &attr.name, &attr.value) {
                self.error(format!("attribute {:?} rejected: {e}", attr.name));
            }
        }
        let parent = self.current_node();
        self.append(parent, el);
        el
    }

    /// Inserts a foreign start tag. `namespace` is the namespace of the
    /// insertion location (the current foreign namespace for descendants,
    /// SVG/MathML for a root `<svg>`/`<math>` token). A self-closing slash is
    /// acknowledged: the element is created empty and never pushed on the
    /// stack, which is what makes `<circle/>` serialize back to `<circle/>`.
    fn insert_foreign_start(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        self_closing: bool,
        namespace: Namespace,
    ) {
        let tag_name = if namespace == Namespace::Svg {
            adjust_svg_tag_name(name)
        } else {
            name.to_string()
        };
        let el = self.insert_foreign_element(&tag_name, attributes, namespace);
        if !self_closing {
            self.open.push(el);
        }
    }

    /// Pops foreign elements until the current node is an HTML element or an
    /// integration point, then reprocesses the breakout token in HTML mode.
    fn break_out_of_foreign(&mut self, name: &str) {
        self.error(format!(
            "start tag <{name}> broke out of foreign content (parse error)"
        ));
        while self.foreign_content_namespace().is_some() {
            self.open.pop();
        }
    }

    /// End tags in foreign content: pop through the nearest open element in
    /// the current foreign namespace with a matching tag name. Tag names are
    /// compared ASCII case-insensitively because the tokenizer lowercases
    /// end-tag names (the adjusted SVG spelling cannot be recovered there).
    fn handle_end_in_foreign(&mut self, name: &str) {
        let namespace = self.foreign_content_namespace().unwrap();
        if let Some(pos) = self.open.iter().rposition(|&id| {
            self.document.namespace(id) == namespace
                && self
                    .document
                    .tag_name(id)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
        }) {
            self.open.truncate(pos);
        } else {
            self.error(format!(
                "stray </{name}> end tag ignored in foreign content"
            ));
        }
    }

    // ---- token dispatch ---------------------------------------------------

    fn process(&mut self, token: &Token, tokenizer: &mut Tokenizer) {
        // "In table text" is transient: the next non-character token flushes
        // the buffered characters and is then reprocessed in the restored mode.
        if !matches!(token, Token::Character(_)) && !self.pending_table_text.is_empty() {
            self.flush_table_text();
        }
        // The "ignore one leading LF" rule for `textarea`/`pre`/`listing`
        // applies only to the character token that immediately follows the
        // start tag; any other token cancels it. This runs before dispatch, so
        // the start tag that *sets* the flag in this call is unaffected.
        if !matches!(token, Token::Character(_)) {
            self.pending_leading_lf = false;
        }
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
            Token::EndOfFile => {
                // WHATWG "in template" EOF rule: with a template still open,
                // close it with a parse error and reprocess EOF (the loop
                // ends when no template remains).
                while self.in_template_scope() {
                    self.error("EOF inside <template>: template closed (parse error)");
                    self.close_template();
                }
            }
        }
    }

    // ---- doctype ----------------------------------------------------------

    fn handle_doctype(
        &mut self,
        name: Option<&str>,
        public_id: Option<&str>,
        system_id: Option<&str>,
    ) {
        if self.fragment {
            self.error("<!DOCTYPE> ignored in fragment parsing");
            return;
        }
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
        // Foreign content is dispatched before the HTML self-closing
        // diagnostic: in SVG/MathML the slash genuinely closes the element.
        if let Some(namespace) = self.foreign_content_namespace() {
            if FOREIGN_BREAKOUT_ELEMENTS.contains(&name.as_str()) {
                self.break_out_of_foreign(&name);
            } else {
                let ns = namespace;
                self.insert_foreign_start(&name, attributes, self_closing, ns);
                return;
            }
        } else if name == "svg" || name == "math" {
            // A root foreign element switches the parser into foreign content.
            self.ensure_body();
            let namespace = if name == "svg" {
                Namespace::Svg
            } else {
                Namespace::MathMl
            };
            self.insert_foreign_start(&name, attributes, self_closing, namespace);
            return;
        }
        // In a fragment, document-structure start tags never create (or
        // merge into) visible elements; the scaffold html element is removed
        // from the finished tree, so their attributes would be lost either
        // way. Ignore the token with a parse error.
        if self.fragment && matches!(name.as_str(), "html" | "head" | "body") {
            self.error(format!("<{name}> start tag ignored in fragment parsing"));
            return;
        }
        if self_closing && !is_void(&name) {
            self.error(format!(
                "self-closing syntax on non-void element <{name}/> treated as a plain start tag"
            ));
        }
        // A `<template>` start tag is handled by the "in head"/"in body"
        // template rule in every HTML insertion mode (including "in select"
        // and the table modes). Foreign content is dispatched above, so a
        // `<template>` inside SVG/MathML stays an ordinary foreign element.
        if name == "template" {
            self.handle_template_start(attributes, tokenizer);
            return;
        }
        // The "in select" insertion mode has its own start-tag rules. In
        // particular every tag that is not option/optgroup/select is ignored
        // with a parse error, so formatting elements never open inside a
        // select and option trees stay strict.
        if self.in_select_mode() && name != "html" {
            self.handle_start_in_select(&name, attributes, tokenizer);
            return;
        }
        // Table-family insertion modes dispatch here. They return `true` when
        // the token was fully handled, `false` when it should fall through to
        // the legacy "in body" rules (used by "in caption"/"in cell" for
        // ordinary flow content, and by "in template" to reprocess in body).
        if let Some(mode) = self.table_mode() {
            if self.handle_start_in_table_mode(mode, &name, attributes, tokenizer) {
                return;
            }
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
            _ => self.insert_start_in_body(&name, attributes, tokenizer),
        }
    }

    /// The WHATWG "in head" template start-tag rule: insert the `template`
    /// element, push the "in template" insertion mode and an
    /// active-formatting marker, and route subsequent content into the
    /// template contents.
    ///
    /// The element is inserted at the current node (into an enclosing
    /// template's contents when nested). In a document with no body yet and
    /// no open template it attaches to `head`, as the "in head" rules do.
    fn handle_template_start(&mut self, attributes: &[Attribute], tokenizer: &mut Tokenizer) {
        let parent =
            if !self.fragment && self.body.is_none() && self.last_template_on_stack().is_none() {
                self.ensure_html();
                self.ensure_head()
            } else {
                self.current_node()
            };
        // In the table modes the "in head" template rule still uses the
        // appropriate-place algorithm, which foster-parents when the
        // insertion location is inside a table: the template element becomes
        // a sibling *before* the table while staying on the open stack.
        let foster = self.table_mode().is_some()
            && matches!(
                self.current_tag(),
                Some("table" | "tbody" | "tfoot" | "thead" | "tr")
            );
        self.foster_parenting = foster;
        let el = self.insert_element(parent, "template", attributes, tokenizer);
        self.foster_parenting = false;
        self.open_template(el);
    }

    /// The WHATWG "in template" start-tag rules. Returns `true` when the
    /// token was consumed; `false` means "switch to in body and reprocess".
    fn handle_in_template(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        self_closing: bool,
        tokenizer: &mut Tokenizer,
    ) -> bool {
        match name {
            // "Process the token using the rules for the in head insertion
            // mode": insert at the current node (the template contents, via
            // the insertion-parent adjustment), with special-text handling
            // for script/style/title. The body is never forced open here.
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style"
            | "title" => {
                let parent = self.current_node();
                self.insert_element(parent, name, attributes, tokenizer);
                true
            }
            "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                self.set_template_mode(TableMode::Table);
                self.handle_start_tag(name, attributes, self_closing, tokenizer);
                true
            }
            "col" => {
                self.set_template_mode(TableMode::ColumnGroup);
                self.handle_start_tag(name, attributes, self_closing, tokenizer);
                true
            }
            "tr" => {
                self.set_template_mode(TableMode::TableBody);
                self.handle_start_tag(name, attributes, self_closing, tokenizer);
                true
            }
            "td" | "th" => {
                self.set_template_mode(TableMode::Row);
                self.handle_start_tag(name, attributes, self_closing, tokenizer);
                true
            }
            _ => {
                // Any other start tag: switch to "in body" and reprocess.
                self.set_template_mode_to_body();
                false
            }
        }
    }

    /// The legacy "in body" start-tag insertion. Extracted so the table modes
    /// can reuse it with foster parenting enabled, and so "in caption"/"in
    /// cell" flow content follows exactly the same rules as outside tables.
    fn insert_start_in_body(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) {
        // A nested `<form>` start tag is a parse error and is ignored while a
        // form is still on the open-element stack. The form element pointer
        // also guards against a form popped by some other insertion rule.
        if name == "form" && self.form_element.is_some_and(|id| self.open.contains(&id)) {
            self.error("nested <form> start tag ignored (parse error)");
            return;
        }
        // A `<button>` in button scope is implicitly closed before a new one
        // opens (the "in body" button rule), with a parse error.
        if name == "button" && self.in_scope_named("button") {
            self.error("nested <button> start tag closed the previous <button> (parse error)");
            self.close_nearest(&["button"]);
        }
        self.apply_implied_end_tags(name);
        self.ensure_body();
        // An `<a>` start tag implicitly closes an earlier active `<a>` (the
        // standard's special rule for nested links).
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
            self.error("nested <nobr> start tag: previous <nobr> closed by adoption agency");
            self.adoption_agency("nobr");
        }
        // "Reconstruct the active formatting elements, if any" is a step of
        // only the start-tag rules that the standard lists. Structural tags
        // insert directly; formatting is reconstructed on the following
        // character token instead.
        if reconstructs_on_start(name) {
            self.reconstruct_afe();
        }
        let parent = self.current_node();
        let el = self.insert_element(parent, name, attributes, tokenizer);
        if name == "select" {
            self.in_select = true;
        }
        if name == "form" {
            self.form_element = Some(el);
        }
        if matches!(name, "textarea" | "pre" | "listing") {
            // WHATWG: "If the next token is a U+000A LINE FEED (LF) character
            // token, then ignore that token."
            self.pending_leading_lf = true;
        }
        if is_formatting(name) {
            self.push_afe(el, name, attributes);
        }
        // Markers stop formatting from leaking across cell/caption and
        // applet/marquee/object boundaries.
        if matches!(
            name,
            "td" | "th" | "caption" | "applet" | "marquee" | "object"
        ) {
            self.afe.push(FormattingEntry::Marker);
        }
        // Enter the table-family insertion modes as soon as a table opens.
        if name == "table" {
            self.push_table_mode(TableMode::Table);
        }
    }

    /// <https://html.spec.whatwg.org/#parsing-main-inselect>
    ///
    /// The subset implements the select-specific rules that shape option
    /// trees: `option`/`optgroup` implied closes and direct insertion, the
    /// `input`/`textarea`/`keygen` break-out rule, and the "anything else is a
    /// parse error; ignore the token" fallback. The in-head handling of
    /// `script`/`template` and foreign-content integration are not modelled by
    /// this builder and are ignored here with a parse error.
    fn handle_start_in_select(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) {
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
            "input" | "textarea" | "keygen" => {
                self.error(format!(
                    "<{name}> start tag in select insertion mode: select closed (parse error)"
                ));
                if let Some(pos) = self
                    .open
                    .iter()
                    .rposition(|&id| self.document.tag_name(id) == Some("select"))
                {
                    self.open.truncate(pos);
                    self.in_select = false;
                    self.handle_start_tag(name, attributes, false, tokenizer);
                }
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
            // The template rules apply in every mode, including select.
            "template" => self.close_template(),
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
        // A `</template>` end tag is handled by the "in head"/"in body"
        // template rule in any insertion mode: pop through the template,
        // clear formatting to its marker, restore the table-mode stack and
        // pop the template insertion mode.
        if name == "template" {
            self.close_template();
            return;
        }
        // Foreign end tags (including </svg> / </math>) close the nearest
        // matching foreign element. HTML integration points are excluded by
        // foreign_content_namespace(), so their end tags use the HTML rules.
        if self.foreign_content_namespace().is_some() {
            self.handle_end_in_foreign(&name);
            return;
        }
        // End tags inside a select are governed by the "in select" rules;
        // formatting end tags there are ignored rather than run through the
        // adoption agency algorithm.
        if self.in_select_mode() {
            self.handle_end_in_select(&name);
            return;
        }
        // Table-family end-tag rules take precedence over the legacy stack
        // rule. `Cell`/`Caption` return `false` for ordinary end tags so
        // they fall through to the normal in-body/adoption-agency handling.
        if let Some(mode) = self.table_mode() {
            if self.handle_end_in_table_mode(mode, &name, tokenizer) {
                return;
            }
        }
        // Formatting end tags are handled by the adoption agency algorithm,
        // not by the simple nearest-match stack rule.
        if is_formatting(&name) {
            self.after_body = false;
            self.adoption_agency(&name);
            return;
        }
        if name == "form" {
            // Closing the form clears the form element pointer so a following
            // `<form>` is a new form rather than a nested one.
            self.form_element = None;
        }
        if matches!(name.as_str(), "textarea" | "pre" | "listing") {
            self.pending_leading_lf = false;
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
                if self.fragment {
                    self.error("stray </html> end tag ignored in fragment parsing");
                    return;
                }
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
                if let Some(pos) = self.open.iter().rposition(|&id| {
                    self.document
                        .tag_name(id)
                        .is_some_and(|t| t.eq_ignore_ascii_case(&name))
                }) {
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
        // Foreign content inserts character data directly at the current
        // node; there is no active-formatting reconstruction or table-family
        // foster parenting inside SVG/MathML. MathML text integration points
        // (mi/mo/mn/ms/mtext) therefore keep their text verbatim.
        if self.text_is_foreign() {
            let parent = self.current_node();
            self.append_text(parent, text);
            return;
        }
        // Table-family modes shape character data before the generic in-body
        // rules get to see it.
        match self.table_mode() {
            Some(TableMode::Table)
                if matches!(
                    self.current_tag(),
                    Some("table" | "tbody" | "tfoot" | "thead" | "tr")
                ) =>
            {
                // Enter the transient "in table text" state; the buffered run
                // is flushed by the next non-character token (or at EOF).
                self.set_table_mode(TableMode::TableText);
                self.pending_table_text.push_str(text);
                return;
            }
            Some(TableMode::Table) => {
                // The current node was foster-parented out of the table (e.g.
                // a `<b>`); text inside it follows the ordinary in-body rules.
                self.insert_text_in_body(text);
                return;
            }
            Some(TableMode::TableText) => {
                self.pending_table_text.push_str(text);
                return;
            }
            Some(TableMode::ColumnGroup) => {
                if text.chars().all(is_html_whitespace) {
                    let parent = self.current_node();
                    self.append_text(parent, text);
                } else {
                    // Non-whitespace closes the colgroup and is reprocessed
                    // in "in table" (therefore foster-parented).
                    self.close_colgroup();
                    self.insert_text(text);
                }
                return;
            }
            Some(TableMode::TableBody) | Some(TableMode::Row) => {
                if text.chars().all(is_html_whitespace) {
                    let parent = self.current_node();
                    self.append_text(parent, text);
                } else {
                    // "In table body"/"in row" route other tokens through the
                    // "in table" character rule -> foster parenting.
                    self.foster_text(text);
                }
                return;
            }
            Some(TableMode::Caption) | Some(TableMode::Cell) | Some(TableMode::Template) | None => {
            }
        }
        self.insert_text_in_body(text);
    }

    fn insert_text_in_body(&mut self, text: &str) {
        // HTML preprocessing rule for `<textarea>`, `<pre>` and `<listing>`:
        // ignore one leading LF so `<pre>\ntext</pre>` stores just `text`
        // (and the DOM serializer's protective newline after those tags
        // re-parses to the same tree, i.e. parse → serialize → parse is a
        // fixed point). The tokenizer emits a whole RCDATA run as a single
        // Character token, so this runs exactly once per element; any other
        // token cancels the rule (see `process`).
        let text = if self.pending_leading_lf {
            self.pending_leading_lf = false;
            if let Some(rest) = text.strip_prefix('\n') {
                rest
            } else {
                text
            }
        } else {
            text
        };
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

    // ---- table-family insertion modes --------------------------------------

    fn table_mode(&self) -> Option<TableMode> {
        self.table_modes.last().copied()
    }

    fn set_table_mode(&mut self, mode: TableMode) {
        if let Some(last) = self.table_modes.last_mut() {
            *last = mode;
        }
    }

    fn push_table_mode(&mut self, mode: TableMode) {
        self.table_modes.push(mode);
    }

    fn pop_table_mode(&mut self) {
        self.table_modes.pop();
    }

    /// Flushes the character data collected in the transient "in table text"
    /// mode. Whitespace-only runs stay in the table; anything else is moved
    /// before the table (foster parenting).
    fn flush_table_text(&mut self) {
        if self.table_mode() == Some(TableMode::TableText) {
            self.set_table_mode(TableMode::Table);
        }
        let text = std::mem::take(&mut self.pending_table_text);
        if text.is_empty() {
            return;
        }
        let in_table_node = matches!(
            self.current_tag(),
            Some("table" | "tbody" | "tfoot" | "thead" | "tr")
        );
        if text.chars().all(is_html_whitespace) || !in_table_node {
            let parent = self.current_node();
            self.append_text(parent, &text);
        } else {
            self.foster_text(&text);
        }
    }

    fn foster_text(&mut self, text: &str) {
        self.foster_parenting = true;
        let parent = self.current_node();
        self.append_text(parent, text);
        self.foster_parenting = false;
    }

    /// The "appropriate place for inserting a node" with foster parenting
    /// enabled: the template contents of the innermost open `template` when it
    /// was opened after the last table, otherwise before the innermost table
    /// in its parent, or (when the table has no parent) inside the element
    /// just below it on the open stack.
    fn foster_target(&self) -> Option<(NodeId, Option<NodeId>)> {
        if let Some(template) = self.innermost_template_after_last_table() {
            return Some((template, None));
        }
        let table_pos = self
            .open
            .iter()
            .rposition(|&id| self.document.tag_name(id) == Some("table"))?;
        let table = self.open[table_pos];
        if let Some(parent) = self.document.parent(table) {
            Some((parent, Some(table)))
        } else {
            table_pos.checked_sub(1).map(|i| (self.open[i], None))
        }
    }

    /// The WHATWG "in table scope" check: `html` and `template` are boundaries.
    fn in_table_scope(&self, name: &str) -> bool {
        for &id in self.open.iter().rev() {
            let tag = self.document.tag_name(id).unwrap_or("");
            if tag == name {
                return true;
            }
            if matches!(tag, "html" | "template") {
                return false;
            }
        }
        false
    }

    /// Pops everything above the nearest table/row/section context.
    ///
    /// An open `template` is a boundary as in the standard, but it is left on
    /// the stack (the standard's own algorithm pops it; this builder keeps it
    /// open so the template contents stay the insertion target).
    fn clear_back_to_table_context(&mut self) {
        loop {
            let stop = self
                .open
                .last()
                .and_then(|&id| self.document.tag_name(id))
                .is_none_or(|t| {
                    TABLE_CONTEXT_ELEMENTS.contains(&t) || t == "html" || t == "template"
                });
            if stop {
                break;
            }
            self.open.pop();
        }
    }

    fn clear_back_to_table_body_context(&mut self) {
        loop {
            let stop = self
                .open
                .last()
                .and_then(|&id| self.document.tag_name(id))
                .is_none_or(|t| {
                    matches!(
                        t,
                        "tbody" | "thead" | "tfoot" | "table" | "html" | "template"
                    )
                });
            if stop {
                break;
            }
            self.open.pop();
        }
    }

    fn clear_back_to_row_context(&mut self) {
        loop {
            let stop = self
                .open
                .last()
                .and_then(|&id| self.document.tag_name(id))
                .is_none_or(|t| matches!(t, "tr" | "table" | "html" | "template"));
            if stop {
                break;
            }
            self.open.pop();
        }
    }

    fn close_colgroup(&mut self) {
        while let Some(&id) = self.open.last() {
            let tag = self.document.tag_name(id);
            if tag == Some("template") {
                // Never pop an open template while closing a colgroup.
                break;
            }
            let is_colgroup = tag == Some("colgroup");
            self.open.pop();
            if is_colgroup {
                break;
            }
        }
        self.pop_table_mode();
    }

    fn close_caption(&mut self) {
        self.clear_back_to_table_context();
        self.clear_afe_to_marker();
        self.pop_table_mode();
    }

    fn close_table_section(&mut self) {
        self.clear_back_to_table_body_context();
        if matches!(self.current_tag(), Some("tbody" | "thead" | "tfoot")) {
            self.open.pop();
        }
        self.pop_table_mode();
    }

    fn close_row(&mut self) {
        self.clear_back_to_row_context();
        if self.current_tag() == Some("tr") {
            self.open.pop();
        }
        self.pop_table_mode();
    }

    fn close_cell(&mut self) {
        self.clear_back_to_row_context();
        if matches!(self.current_tag(), Some("td" | "th")) {
            self.open.pop();
        }
        self.clear_afe_to_marker();
        self.pop_table_mode();
    }

    /// Inserts a table-family element at the current node (never foster
    /// parented) and records the active-formatting marker for cells/captions.
    fn insert_table_element(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) -> NodeId {
        let parent = self.current_node();
        let el = self.insert_element(parent, name, attributes, tokenizer);
        if matches!(name, "td" | "th" | "caption") {
            self.afe.push(FormattingEntry::Marker);
        }
        el
    }

    fn insert_implied_tbody(&mut self, tokenizer: &mut Tokenizer) {
        self.clear_back_to_table_context();
        self.insert_table_element("tbody", &[], tokenizer);
        self.push_table_mode(TableMode::TableBody);
    }

    fn insert_implied_tr(&mut self, tokenizer: &mut Tokenizer) {
        self.clear_back_to_table_body_context();
        self.insert_table_element("tr", &[], tokenizer);
        self.push_table_mode(TableMode::Row);
    }

    fn process_start_with_foster(
        &mut self,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) {
        self.foster_parenting = true;
        self.insert_start_in_body(name, attributes, tokenizer);
        self.foster_parenting = false;
    }

    fn process_end_with_foster(&mut self, name: &str) {
        self.foster_parenting = true;
        if is_formatting(name) {
            self.adoption_agency(name);
        } else {
            self.generic_end_tag(name);
        }
        self.foster_parenting = false;
    }

    /// Start-tag rules for the table-family modes. `true` means the token was
    /// consumed; `false` means "in caption"/"in cell" flow content should fall
    /// through to the ordinary "in body" rules.
    fn handle_start_in_table_mode(
        &mut self,
        mode: TableMode,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
    ) -> bool {
        match mode {
            TableMode::Template => self.handle_in_template(name, attributes, false, tokenizer),
            TableMode::Table => match name {
                "caption" => {
                    self.clear_back_to_table_context();
                    self.insert_table_element(name, attributes, tokenizer);
                    self.push_table_mode(TableMode::Caption);
                    true
                }
                "colgroup" => {
                    self.clear_back_to_table_context();
                    self.insert_table_element(name, attributes, tokenizer);
                    self.push_table_mode(TableMode::ColumnGroup);
                    true
                }
                "tbody" | "tfoot" | "thead" => {
                    self.clear_back_to_table_context();
                    self.insert_table_element(name, attributes, tokenizer);
                    self.push_table_mode(TableMode::TableBody);
                    true
                }
                "tr" | "td" | "th" => {
                    self.insert_implied_tbody(tokenizer);
                    self.handle_start_in_table_mode(
                        TableMode::TableBody,
                        name,
                        attributes,
                        tokenizer,
                    );
                    true
                }
                "table" => {
                    self.error("nested <table> start tag closed the previous table (parse error)");
                    // Pop through the innermost table and its mode entry, then
                    // reprocess the token as a fresh table.
                    if let Some(pos) = self
                        .open
                        .iter()
                        .rposition(|&id| self.document.tag_name(id) == Some("table"))
                    {
                        self.open.truncate(pos);
                    }
                    while let Some(m) = self.table_mode() {
                        self.pop_table_mode();
                        if m == TableMode::Table {
                            break;
                        }
                    }
                    self.handle_start_tag(name, attributes, false, tokenizer);
                    true
                }
                "input" if is_hidden_input(attributes) => {
                    // `input type=hidden` is inserted at the table itself.
                    let parent = self.current_node();
                    self.insert_element(parent, name, attributes, tokenizer);
                    true
                }
                _ => {
                    // Every other start tag (including formatting elements)
                    // uses the in-body rules with foster parenting enabled.
                    self.process_start_with_foster(name, attributes, tokenizer);
                    true
                }
            },
            TableMode::TableText => {
                // Non-character tokens flush the pending text before reaching
                // this dispatch; treat anything else as "in table".
                self.handle_start_in_table_mode(TableMode::Table, name, attributes, tokenizer)
            }
            TableMode::Caption => {
                if matches!(
                    name,
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "tfoot"
                        | "thead"
                        | "td"
                        | "th"
                        | "tr"
                ) {
                    self.close_caption();
                    self.handle_start_tag(name, attributes, false, tokenizer);
                    true
                } else {
                    false
                }
            }
            TableMode::ColumnGroup => {
                if name == "col" {
                    let parent = self.current_node();
                    self.insert_element(parent, name, attributes, tokenizer);
                    true
                } else {
                    self.close_colgroup();
                    self.handle_start_tag(name, attributes, false, tokenizer);
                    true
                }
            }
            TableMode::TableBody => match name {
                "tr" => {
                    self.clear_back_to_table_body_context();
                    self.insert_table_element(name, attributes, tokenizer);
                    self.push_table_mode(TableMode::Row);
                    true
                }
                "td" | "th" => {
                    self.insert_implied_tr(tokenizer);
                    self.handle_start_in_table_mode(TableMode::Row, name, attributes, tokenizer);
                    true
                }
                "tbody" | "tfoot" | "thead" => {
                    let section_open = self.in_table_scope("tbody")
                        || self.in_table_scope("thead")
                        || self.in_table_scope("tfoot");
                    if section_open {
                        self.close_table_section();
                        self.handle_start_tag(name, attributes, false, tokenizer);
                    } else {
                        self.error(format!("stray <{name}> start tag ignored in table body"));
                    }
                    true
                }
                "caption" | "col" | "colgroup" => {
                    if !self.in_table_scope("tbody")
                        && !self.in_table_scope("thead")
                        && !self.in_table_scope("tfoot")
                    {
                        self.error(format!("stray <{name}> start tag ignored in table body"));
                        return true;
                    }
                    self.close_table_section();
                    self.handle_start_tag(name, attributes, false, tokenizer);
                    true
                }
                _ => self.handle_start_in_table_mode(TableMode::Table, name, attributes, tokenizer),
            },
            TableMode::Row => match name {
                "td" | "th" => {
                    self.clear_back_to_row_context();
                    self.insert_table_element(name, attributes, tokenizer);
                    self.push_table_mode(TableMode::Cell);
                    true
                }
                "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr" => {
                    if self.in_table_scope("tr") {
                        self.close_row();
                        self.handle_start_tag(name, attributes, false, tokenizer);
                    } else {
                        self.error(format!("stray <{name}> start tag ignored in row"));
                    }
                    true
                }
                _ => self.handle_start_in_table_mode(TableMode::Table, name, attributes, tokenizer),
            },
            TableMode::Cell => {
                if matches!(
                    name,
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) {
                    self.close_cell();
                    self.handle_start_tag(name, attributes, false, tokenizer);
                    true
                } else {
                    // Flow content (including a nested `<table>`) stays in the
                    // cell and follows the ordinary in-body rules.
                    false
                }
            }
        }
    }

    /// End-tag rules for the table-family modes.
    fn handle_end_in_table_mode(
        &mut self,
        mode: TableMode,
        name: &str,
        tokenizer: &mut Tokenizer,
    ) -> bool {
        match mode {
            TableMode::Template => match name {
                // </template> is handled before this dispatch (it works in
                // every insertion mode), so reaching it here means the tag
                // was consumed already; keep the arm total.
                "template" => true,
                _ => {
                    // Any other end tag: switch the template contents to
                    // "in body" and reprocess the token there.
                    self.set_template_mode_to_body();
                    false
                }
            },
            TableMode::Table | TableMode::TableText => match name {
                "table" => {
                    if self.in_table_scope("table") {
                        if let Some(pos) = self
                            .open
                            .iter()
                            .rposition(|&id| self.document.tag_name(id) == Some("table"))
                        {
                            self.open.truncate(pos);
                        }
                        self.pop_table_mode();
                    } else {
                        self.error("stray </table> end tag ignored");
                    }
                    true
                }
                _ if IN_TABLE_IGNORED_END.contains(&name) => {
                    self.error(format!("stray </{name}> end tag ignored in table"));
                    true
                }
                _ => {
                    self.process_end_with_foster(name);
                    true
                }
            },
            TableMode::Caption => match name {
                "caption" => {
                    if self.in_table_scope("caption") {
                        self.close_caption();
                    } else {
                        self.error("stray </caption> end tag ignored");
                    }
                    true
                }
                "table" => {
                    self.close_caption();
                    self.handle_end_tag(name, tokenizer);
                    true
                }
                _ if IN_TABLE_IGNORED_END.contains(&name) => {
                    self.error(format!("stray </{name}> end tag ignored in caption"));
                    true
                }
                _ => false,
            },
            TableMode::ColumnGroup => match name {
                "colgroup" => {
                    if self.current_tag() == Some("colgroup") {
                        self.close_colgroup();
                    } else {
                        self.error("stray </colgroup> end tag ignored");
                    }
                    true
                }
                "col" => {
                    self.error("stray </col> end tag ignored");
                    true
                }
                _ => {
                    self.close_colgroup();
                    self.handle_end_tag(name, tokenizer);
                    true
                }
            },
            TableMode::TableBody => match name {
                "tbody" | "tfoot" | "thead" => {
                    let section_open = self.in_table_scope("tbody")
                        || self.in_table_scope("thead")
                        || self.in_table_scope("tfoot");
                    if section_open {
                        self.close_table_section();
                    } else {
                        self.error(format!("stray </{name}> end tag ignored in table body"));
                    }
                    true
                }
                "table" => {
                    self.close_table_section();
                    self.handle_end_tag(name, tokenizer);
                    true
                }
                _ if IN_TABLE_IGNORED_END.contains(&name) => {
                    self.error(format!("stray </{name}> end tag ignored in table body"));
                    true
                }
                _ => self.handle_end_in_table_mode(TableMode::Table, name, tokenizer),
            },
            TableMode::Row => match name {
                "tr" => {
                    if self.in_table_scope("tr") {
                        self.close_row();
                    } else {
                        self.error("stray </tr> end tag ignored");
                    }
                    true
                }
                "tbody" | "tfoot" | "thead" => {
                    let section_open = self.in_table_scope("tbody")
                        || self.in_table_scope("thead")
                        || self.in_table_scope("tfoot");
                    if section_open {
                        self.close_row();
                        self.handle_end_tag(name, tokenizer);
                    } else {
                        self.error(format!("stray </{name}> end tag ignored in row"));
                    }
                    true
                }
                "table" => {
                    self.close_row();
                    self.handle_end_tag(name, tokenizer);
                    true
                }
                _ if matches!(name, "body" | "caption" | "col" | "colgroup" | "html") => {
                    self.error(format!("stray </{name}> end tag ignored in row"));
                    true
                }
                _ => self.handle_end_in_table_mode(TableMode::Table, name, tokenizer),
            },
            TableMode::Cell => match name {
                "td" | "th" => {
                    let cell_open = self.in_table_scope("td") || self.in_table_scope("th");
                    if self.in_table_scope(name) && cell_open {
                        self.close_cell();
                    } else {
                        self.error(format!("stray </{name}> end tag ignored in cell"));
                    }
                    true
                }
                "table" | "tbody" | "tfoot" | "thead" | "tr" => {
                    if self.in_table_scope("table") || self.in_table_scope("tr") {
                        self.close_cell();
                        self.handle_end_tag(name, tokenizer);
                    } else {
                        self.error(format!("stray </{name}> end tag ignored in cell"));
                    }
                    true
                }
                _ if matches!(name, "body" | "caption" | "col" | "colgroup" | "html") => {
                    self.error(format!("stray </{name}> end tag ignored in cell"));
                    true
                }
                _ => false,
            },
        }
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

    /// The "appropriate place for inserting a node" adjustment for templates:
    /// when the target is a `template` element, nodes go into its template
    /// contents (the content document fragment) instead of the element.
    fn adjusted_insertion_parent(&mut self, target: NodeId) -> NodeId {
        if self.document.tag_name(target) == Some("template") {
            if let Some(contents) = self.document.template_contents(target) {
                return contents;
            }
        }
        target
    }

    /// Index on the open-element stack of the innermost open `template`.
    fn last_template_on_stack(&self) -> Option<usize> {
        self.open
            .iter()
            .rposition(|&id| self.document.tag_name(id) == Some("template"))
    }

    /// Foster-parenting rule for templates: the innermost open `template`
    /// element, if it appears on the stack *after* the last `table`.
    fn innermost_template_after_last_table(&self) -> Option<NodeId> {
        let template_pos = self.last_template_on_stack()?;
        let table_pos = self
            .open
            .iter()
            .rposition(|&id| self.document.tag_name(id) == Some("table"));
        match table_pos {
            Some(table) if table > template_pos => None,
            _ => Some(self.open[template_pos]),
        }
    }

    /// Enters a `<template>` element: pushes the "in template" insertion mode
    /// and switches insertion into the template's contents fragment.
    fn open_template(&mut self, el: NodeId) {
        let depth = self.table_modes.len();
        self.template_modes
            .push(TemplateEntry { table_depth: depth });
        self.push_table_mode(TableMode::Template);
        // Materialize the contents fragment now: subsequent insertion at the
        // template (via `adjusted_insertion_parent`) goes into it.
        let _ = self.document.template_contents(el);
        // A template start tag also pushes an active-formatting marker.
        self.afe.push(FormattingEntry::Marker);
    }

    /// Closes the innermost open `template` element: pops elements through it,
    /// clears formatting to its marker, restores the table-mode stack to the
    /// depth recorded when the template opened and pops its template mode.
    fn close_template(&mut self) {
        if !self.in_template_scope() {
            self.error("stray </template> end tag ignored (parse error)");
            return;
        }
        self.generate_implied_end_tags_template();
        let template = self
            .last_template_on_stack()
            .map(|i| self.open[i])
            .expect("in template scope guarantees a template");
        self.pop_through(template);
        self.clear_afe_to_marker();
        if let Some(entry) = self.template_modes.pop() {
            self.table_modes.truncate(entry.table_depth);
        }
    }

    /// The "in scope" check for `</template>`: a template element on the
    /// stack (the standard's generic scope includes `template` as a
    /// boundary, so the search is simply for an open template).
    fn in_template_scope(&self) -> bool {
        self.last_template_on_stack().is_some()
    }

    /// "Generate implied end tags" for a template close: pops the
    /// template-implied elements above the template.
    fn generate_implied_end_tags_template(&mut self) {
        while let Some(tag) = self.current_tag() {
            if matches!(
                tag,
                "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc"
            ) {
                self.open.pop();
            } else {
                break;
            }
        }
    }

    /// The current template insertion mode, if any template is open.
    ///
    /// Mirrors the WHATWG "current template insertion mode": the top of the
    /// table-mode stack while it belongs to a template. Returns `None` when no
    /// template is open or when the stack top is a table mode opened inside
    /// the template's contents (those are ordinary table modes).
    #[allow(dead_code)] // documents the mode model; dispatch reads the table stack directly
    fn current_template_mode(&self) -> Option<TableMode> {
        if self.template_modes.is_empty() {
            return None;
        }
        self.table_mode()
    }

    /// Switches the current template insertion mode to `mode`, replacing the
    /// template's `Template` entry at the top of the table-mode stack.
    fn set_template_mode(&mut self, mode: TableMode) {
        if self.template_modes.is_empty() {
            return;
        }
        if self.table_mode() == Some(TableMode::Template) {
            self.set_table_mode(mode);
        } else {
            self.push_table_mode(mode);
        }
    }

    /// Switches the current template insertion mode to "in body".
    fn set_template_mode_to_body(&mut self) {
        if self.template_modes.is_empty() {
            return;
        }
        if self.table_mode() == Some(TableMode::Template) {
            self.pop_table_mode();
        }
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
        if self.fragment {
            // Fragment parsing has no head element: head-only elements are
            // inserted at the current node instead (see `handle_start_tag`).
            return self.current_node();
        }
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
        if self.fragment {
            // Fragment parsing creates no body element: content goes to the
            // current node (the scaffold stack), and `body` stays unset so
            // the fragment checks keyed on it keep their in-body meaning.
            return self.current_node();
        }
        if self.last_template_on_stack().is_some() {
            // Content inside a template is inserted into the template
            // contents; it must not force the document body open (the
            // standard inserts at the current node, which is the template).
            return self.current_node();
        }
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
                .is_some_and(|t| names.contains(&t))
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
            .rposition(|&id| self.document.tag_name(id) == Some("table"))
        {
            Some(pos) => pos + 1,
            None => 0,
        };
        if let Some(pos) = (lower_bound..self.open.len()).rev().find(|&i| {
            self.document
                .tag_name(self.open[i])
                .is_some_and(|t| names.contains(&t))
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
        self.document.tag_name(id).is_some_and(is_special_name)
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
        // Comparison is ASCII case-insensitive so that an end tag can close
        // an adjusted foreign element such as `foreignObject`, whose stored
        // name is camelCase while the tokenizer lowercases end-tag names.
        if let Some(pos) = self.open.iter().rposition(|&id| {
            self.document
                .tag_name(id)
                .is_some_and(|t| t.eq_ignore_ascii_case(name))
        }) {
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
    /// documented parse-error case. The parser sanitizer and fragment abort
    /// are not modelled by this builder, so those branches of the modern spec
    /// text do not apply; foster parenting is handled by the table-family
    /// modes before in-body tokens reach this algorithm.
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
        let parent = self.adjusted_insertion_parent(parent);
        let result = if self.foster_parenting {
            match self.foster_target() {
                Some((target, reference)) => {
                    // The foster target is where the node goes: a template's
                    // contents fragment when one applies, else a table
                    // context node. Adjust for template contents uniformly.
                    let target = self.adjusted_insertion_parent(target);
                    match reference {
                        Some(table) => self.document.insert_before(target, child, Some(table)),
                        None => self.document.append_child(target, child),
                    }
                }
                None => self.document.append_child(parent, child),
            }
        } else {
            self.document.append_child(parent, child)
        };
        if let Err(e) = result {
            self.error(format!("DOM insertion failed: {e}"));
        }
    }

    fn append_text(&mut self, parent: NodeId, text: &str) {
        if text.is_empty() {
            return;
        }
        let parent = self.adjusted_insertion_parent(parent);
        if self.foster_parenting {
            if let Some((target, reference)) = self.foster_target() {
                // Merge with an adjacent text node before the table when one
                // exists, so foster-parented runs coalesce like normal text.
                let previous = match reference {
                    Some(table) => self
                        .document
                        .children(target)
                        .iter()
                        .position(|&id| id == table)
                        .and_then(|i| i.checked_sub(1))
                        .map(|i| self.document.children(target)[i]),
                    None => self.document.children(target).last().copied(),
                };
                if let Some(prev) = previous {
                    if matches!(self.document.data(prev), Some(gudea_dom::NodeData::Text(_))) {
                        if let Err(e) = self.document.append_text(prev, text) {
                            self.error(format!("DOM text insertion failed: {e}"));
                        }
                        return;
                    }
                }
                let node = self.document.create_text(text);
                let result = match reference {
                    Some(table) => {
                        let target = self.adjusted_insertion_parent(target);
                        self.document.insert_before(target, node, Some(table))
                    }
                    None => {
                        let target = self.adjusted_insertion_parent(target);
                        self.document.append_child(target, node)
                    }
                };
                if let Err(e) = result {
                    self.error(format!("DOM text insertion failed: {e}"));
                }
                return;
            }
        }
        if let Err(e) = self.document.append_text(parent, text) {
            self.error(format!("DOM text insertion failed: {e}"));
        }
    }
}
