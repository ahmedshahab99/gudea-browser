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
//!   closes the outer table's rows or cells. `</body>`
//!   and `</html>` close every element above the `body` element (so they close
//!   an open `p`).
//! * **End tags** otherwise close the nearest matching open element by
//!   truncating the stack (a simple stack algorithm). An end tag with no
//!   matching open element is dropped with a [`ParseError`]. `</br>` is
//!   treated as a `<br>` start tag (with a [`ParseError`], following the
//!   standard's recovery rule).
//! * **Attributes** — tag names and doctype names are ASCII-lowercased at
//!   tree-construction time (attribute names are lowercased defensively; the
//!   tokenizer already lowercases them and drops duplicates). A repeated
//!   `<html>`/`<body>` start tag merges its attributes into the existing
//!   element and records a [`ParseError`] if that element was already created
//!   by an explicit tag. A `<head>` start tag after the body is open is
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
//! (including the adoption agency algorithm and foreign-content rules). This
//! milestone implements a documented, deterministic subset instead. The
//! following simplifications are intentional; each one produces a stable tree
//! (parsing a serialization re-produces the same tree in one round):
//!
//! * No full insertion-mode state machine: one open-element stack with the
//!   rules above.
//! * No implicit `tbody` insertion: `<tr>` and `<td>` may be direct children
//!   of `table`/`tr` as written in the source.
//! * `script` is treated as a body-level element (it is not in the
//!   milestone's head-only list), so a leading `<script>` goes into `body`.
//! * `</body>` and `</html>` close all elements above the `body` element, but
//!   the `body`/`html` elements themselves stay on the stack until the end of
//!   input so trailing content has a well-defined home (`body`). A trailing
//!   comment is the one exception: it attaches to `html`, like browsers.
//! * End-tag matching does not use scope boundaries: an end tag closes the
//!   nearest matching element even across `table`/`body` boundaries. (The
//!   start-tag implied end tags for table contexts *are* scoped to the current
//!   `table`, so nested tables keep their own rows and cells.)
//! * `</p>` with no open `p` is a stray end tag (dropped with an error); the
//!   standard's empty-`<p>`-insertion quirk is not implemented.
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
//! *Testing status (honest snapshot):* `crates/gudea-html/tests/parsing.rs`
//! holds the integration suite for the subset below (25 tests, far more than
//! 20 assertions) and the crate compiles cleanly. However, at the moment this
//! suite was first executed, the tokenizer implementation had not landed yet:
//! `Tokenizer::next_token` still panicked with `unimplemented!()` and every
//! test failed on that panic. No behavior below has therefore been *observed
//! passing*, so every supported item is labelled **Implemented but not fully
//! tested**. The labels may be upgraded to **Implemented and tested** only
//! after a real, passing `cargo test -p gudea-html --test parsing` run.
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
//! * Implied end tags: `p` closed by block-level start tags and by
//!   `</body>`/`</html>`; `li` by `li`; `dt`/`dd` by `dt`/`dd` and block-level
//!   tags; `option` by `option`/`optgroup`; `optgroup` by `optgroup`; `tr` by
//!   `tr`; `td`/`th` by `td`/`th`; `thead`/`tbody`/`tfoot` mutually;
//!   `caption`/`colgroup` mutually — **Implemented but not fully tested**.
//! * End tags close the nearest matching open element (simple stack
//!   truncation) — **Implemented but not fully tested**.
//! * Stray/unknown end tags record a [`ParseError`] and are ignored —
//!   **Implemented and tested**.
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
//! * **Adoption agency algorithm** — **Planned**. Formatting elements
//!   crossing close tags (`<b><i>x</b>y</i>`) simply nest; the stack algorithm
//!   closes the inner element instead of re-parenting as the standard
//!   requires.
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

use crate::token::{Attribute, Token};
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

/// Parses a complete HTML document into a [`Document`].
///
/// Never fails on malformed input: recovery follows the HTML standard where
/// implemented and always produces a tree plus a list of recoverable errors.
/// Only tree-construction errors are reported here; tokenizer-level errors are
/// available through [`crate::Tokenizer::errors`] and [`crate::tokenize`].
pub fn parse(html: &str) -> ParseResult {
    let mut tokenizer = Tokenizer::new(html);
    let mut builder = TreeBuilder::new();
    loop {
        let token = tokenizer.next_token();
        let eof = matches!(token, Token::EndOfFile);
        builder.process(&token, &mut tokenizer);
        if eof {
            break;
        }
    }
    builder.finish()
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
    html_explicit: bool,
    head_explicit: bool,
    body_explicit: bool,
    /// Set once `</body>`/`</html>` closed the content; comments then attach
    /// to `html` (browsers' "after body" behaviour) until content resumes.
    after_body: bool,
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
            html_explicit: false,
            head_explicit: false,
            body_explicit: false,
            after_body: false,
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
        match name.as_str() {
            "html" => {
                let el = self.ensure_html();
                if self.html_explicit {
                    self.error("duplicate <html> start tag; attributes merged");
                }
                self.html_explicit = true;
                self.merge_attributes(el, attributes);
            }
            "head" => {
                if self.body.is_some() {
                    self.error("<head> start tag after <body> ignored");
                    return;
                }
                self.ensure_html();
                let el = self.ensure_head();
                if self.head_explicit {
                    self.error("duplicate <head> start tag; attributes merged");
                }
                self.head_explicit = true;
                self.merge_attributes(el, attributes);
            }
            "body" => {
                let el = self.ensure_body();
                if self.body_explicit {
                    self.error("duplicate <body> start tag; attributes merged");
                }
                self.body_explicit = true;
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
                let parent = self.current_node();
                self.insert_element(parent, &name, attributes, tokenizer);
            }
        }
    }

    /// Creates an element with `attributes`, appends it to `parent`, pushes it
    /// on the open-element stack unless it is a void element, and switches the
    /// tokenizer to special-text mode for raw-text/RCDATA elements.
    fn insert_element(
        &mut self,
        parent: NodeId,
        name: &str,
        attributes: &[Attribute],
        tokenizer: &mut Tokenizer,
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
        match name.as_str() {
            "body" => {
                if let Some(body) = self.body {
                    if self.open.contains(&body) {
                        self.pop_above(body);
                        self.after_body = true;
                        return;
                    }
                }
                self.error("stray </body> end tag ignored");
            }
            "html" => {
                if let Some(html) = self.html {
                    if let Some(body) = self.body {
                        if self.open.contains(&body) {
                            self.pop_above(body);
                            self.after_body = true;
                            return;
                        }
                    }
                    if self.open.contains(&html) {
                        self.pop_above(html);
                        self.after_body = true;
                        return;
                    }
                }
                self.error("stray </html> end tag ignored");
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
        // Non-whitespace text resumes content after </body>/</html> (the
        // standard switches back to "in body"); whitespace-only text does not
        // (it is processed in place, so a later comment still goes to `html`).
        if self.after_body && !text.chars().all(is_html_whitespace) {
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

    /// Pops every element above `target`, keeping `target` open.
    fn pop_above(&mut self, target: NodeId) {
        while let Some(&top) = self.open.last() {
            if top == target {
                break;
            }
            self.open.pop();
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
        let lower_bound = match self.open.iter().rposition(|&id| {
            self.document.tag_name(id).map_or(false, |t| t == "table")
        }) {
            Some(pos) => pos + 1,
            None => 0,
        };
        if let Some(pos) = (lower_bound..self.open.len()).rev().find(|&i| {
            self.document
                .tag_name(self.open[i])
                .map_or(false, |t| names.contains(&t))
        }) {
            self.open.truncate(pos);
        }
    }

    // ---- DOM insertion helpers --------------------------------------------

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
