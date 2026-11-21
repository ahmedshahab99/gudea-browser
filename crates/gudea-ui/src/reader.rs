//! Deterministic reader-mode transform for the native window.
//!
//! Given an HTML source string, this module parses it with `gudea_html`,
//! chooses one content container, and extracts headings and paragraphs in
//! document order into a compact standalone HTML document with an embedded
//! stylesheet. The transform is pure and bounded: input size, traversal depth,
//! number of extracted blocks and per-block text length all have hard limits.
//!
//! ## What is actually implemented
//!
//! * Container choice: a `main`/`article` element with the most `<p>` text is
//!   preferred; otherwise the `div` with the most `<p>` text is used; otherwise
//!   the document body (or the document root) is used. Ties go to the first
//!   element in document order.
//! * Extraction: `h1`–`h6` and `p` elements inside the chosen container, in
//!   pre-order, with their descendant text collapsed to single spaces.
//! * Removal: the entire subtrees of `script`, `style`, `nav`, `aside` and
//!   `footer` are never considered. `head` is also skipped for content when a
//!   document has no explicit `body`.
//! * Output: a standalone document whose stylesheet uses only engine-supported
//!   properties (`color`, `background-color`, `font-size`, `line-height`,
//!   `margin`, `padding`, `width`).
//!
//! This is deliberately a small, explainable extractor. It is **not** a
//! readability machine-learning scorer, it does not handle images/LazyLoad,
//! and it does not apply user styles.

use std::collections::HashMap;
use std::fmt::Write as _;

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::parse;

/// Maximum source bytes considered. Longer inputs are truncated on a UTF-8
/// character boundary before parsing.
pub const MAX_INPUT_BYTES: usize = 1 << 20; // 1 MiB
/// Maximum tree depth visited by any traversal in this module.
pub const MAX_TREE_DEPTH: usize = 96;
/// Maximum number of headings/paragraphs kept in the reader output.
pub const MAX_BLOCKS: usize = 512;
/// Maximum number of characters kept per heading/paragraph.
pub const MAX_BLOCK_TEXT_CHARS: usize = 20_000;
/// Maximum number of characters kept from the document title.
pub const MAX_TITLE_CHARS: usize = 512;
/// Maximum number of candidate containers scored.
pub const MAX_CANDIDATES: usize = 64;
/// Score saturation point (prevents unbounded accumulation).
pub const MAX_SCORE_CHARS: usize = 100_000;

/// One extracted block, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
}

/// Heading with its original level, or a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Heading(u8),
    Paragraph,
}

/// The extracted title and ordered blocks of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderArticle {
    pub title: Option<String>,
    pub blocks: Vec<Block>,
}

impl ReaderArticle {
    /// Extracts an article from `source` with all bounds applied.
    pub fn from_html(source: &str) -> Self {
        let bounded = truncate_utf8(source, MAX_INPUT_BYTES);
        let parsed = parse(bounded);
        let doc = &parsed.document;

        let title = find_element(doc, doc.root(), "title")
            .map(|id| bounded_text(doc, id, 0, MAX_TITLE_CHARS))
            .filter(|text| !text.is_empty());

        let content_root = find_element(doc, doc.root(), "body").unwrap_or_else(|| doc.root());
        let scores = compute_scores(doc, content_root);
        let container = choose_container(doc, content_root, &scores).unwrap_or(content_root);

        let mut blocks = Vec::new();
        collect_blocks(doc, container, 0, &mut blocks);
        // An explicitly chosen container can legitimately be empty (a stub
        // `<article>`); in that case fall back to the whole content root.
        if blocks.is_empty() && container != content_root {
            collect_blocks(doc, content_root, 0, &mut blocks);
        }

        ReaderArticle { title, blocks }
    }

    /// Renders this article as a compact standalone HTML document.
    pub fn to_document(&self) -> String {
        let mut out = String::with_capacity(512 + self.blocks.len() * 96);
        let title = self.title.as_deref().unwrap_or("Reader");
        out.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>");
        out.push_str(&escape_html(title));
        out.push_str("</title><style>");
        out.push_str(STYLESHEET);
        out.push_str("</style></head><body><div class=\"reader\">");
        for block in &self.blocks {
            match block.kind {
                BlockKind::Heading(level) => {
                    let digit = char::from(b'0' + level);
                    let _ = write!(out, "<h{digit}>");
                    out.push_str(&escape_html(&block.text));
                    let _ = write!(out, "</h{digit}>");
                }
                BlockKind::Paragraph => {
                    out.push_str("<p>");
                    out.push_str(&escape_html(&block.text));
                    out.push_str("</p>");
                }
            }
        }
        if self.blocks.is_empty() {
            out.push_str("<p class=\"empty\">No readable headings or paragraphs were found.</p>");
        }
        out.push_str("</div></body></html>");
        out
    }
}

/// Extracts and renders in one step, for the window's F3 handler.
pub fn to_reader_html(source: &str) -> String {
    ReaderArticle::from_html(source).to_document()
}

/// Compact stylesheet using only properties the engine applies.
const STYLESHEET: &str = "html,body{margin:0;padding:0;background:#ffffff;color:#1b1b1b}\
.reader{width:80%;margin:40px auto;padding:0 24px;font-size:19px;line-height:1.7}\
h1,h2,h3,h4,h5,h6{color:#102a43;line-height:1.25;margin:24px 0 12px}\
h1{font-size:30px}h2{font-size:24px}h3{font-size:21px}\
p{margin:0 0 18px}.empty{color:#777777}";

/// Elements whose entire subtrees are removed from reader content.
fn is_stripped(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "script" | "style" | "nav" | "aside" | "footer" | "head"
    )
}

fn is_heading(tag: &str) -> Option<u8> {
    let bytes = tag.as_bytes();
    if bytes.len() == 2 && bytes[0].eq_ignore_ascii_case(&b'h') {
        if let b'1'..=b'6' = bytes[1] {
            return Some(bytes[1] - b'0');
        }
    }
    None
}

fn truncate_utf8(source: &str, max_bytes: usize) -> &str {
    if source.len() <= max_bytes {
        return source;
    }
    let mut end = max_bytes;
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    &source[..end]
}

/// Escapes text for insertion into the standalone document. `&` is handled
/// first so existing entity-like sequences are not double-expanded.
fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// First element with the given (ASCII case-insensitive) tag, in document
/// order, searching at most [`MAX_TREE_DEPTH`] levels.
fn find_element(doc: &Document, root: NodeId, tag: &str) -> Option<NodeId> {
    fn walk(doc: &Document, id: NodeId, tag: &str, depth: usize) -> Option<NodeId> {
        if depth > MAX_TREE_DEPTH {
            return None;
        }
        if matches!(
            doc.data(id),
            Some(NodeData::Element { tag_name, .. }) if tag_name.eq_ignore_ascii_case(tag)
        ) {
            return Some(id);
        }
        for &child in doc.children(id) {
            if let Some(found) = walk(doc, child, tag, depth + 1) {
                return Some(found);
            }
        }
        None
    }
    walk(doc, root, tag, 0)
}

/// Concatenates descendant text with all whitespace runs collapsed to one
/// space, no leading space and no trailing space.
fn bounded_text(doc: &Document, id: NodeId, depth: usize, limit: usize) -> String {
    fn collect(
        doc: &Document,
        id: NodeId,
        depth: usize,
        limit: usize,
        used: &mut usize,
        out: &mut String,
    ) {
        if depth > MAX_TREE_DEPTH || *used >= limit {
            return;
        }
        match doc.data(id) {
            Some(NodeData::Text(text)) => {
                for c in text.chars() {
                    if *used >= limit {
                        break;
                    }
                    if c.is_whitespace() {
                        if *used > 0 && !out.ends_with(' ') {
                            out.push(' ');
                            *used += 1;
                        }
                    } else {
                        out.push(c);
                        *used += 1;
                    }
                }
            }
            Some(NodeData::Element { tag_name, .. }) => {
                if is_stripped(tag_name) {
                    return;
                }
                for &child in doc.children(id) {
                    collect(doc, child, depth + 1, limit, used, out);
                }
            }
            Some(NodeData::Comment(_)) => {}
            _ => {
                for &child in doc.children(id) {
                    collect(doc, child, depth + 1, limit, used, out);
                }
            }
        }
    }

    let mut out = String::new();
    let mut used = 0usize;
    collect(doc, id, depth, limit, &mut used, &mut out);
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Paragraph-text score for every visited node (saturated), used to pick a
/// container without rescanning subtrees quadratically.
fn compute_scores(doc: &Document, root: NodeId) -> HashMap<NodeId, usize> {
    fn visit(doc: &Document, id: NodeId, depth: usize, memo: &mut HashMap<NodeId, usize>) -> usize {
        if depth > MAX_TREE_DEPTH {
            return 0;
        }
        let score = match doc.data(id) {
            Some(NodeData::Element { tag_name, .. }) if is_stripped(tag_name) => 0,
            Some(NodeData::Element { tag_name, .. }) if tag_name.eq_ignore_ascii_case("p") => {
                bounded_text(doc, id, depth, MAX_SCORE_CHARS)
                    .chars()
                    .count()
                    .min(MAX_SCORE_CHARS)
            }
            _ => {
                let mut sum = 0usize;
                for &child in doc.children(id) {
                    sum = sum
                        .saturating_add(visit(doc, child, depth + 1, memo))
                        .min(MAX_SCORE_CHARS);
                }
                sum
            }
        };
        memo.insert(id, score);
        score
    }

    let mut memo = HashMap::new();
    visit(doc, root, 0, &mut memo);
    memo
}

fn choose_container(
    doc: &Document,
    root: NodeId,
    scores: &HashMap<NodeId, usize>,
) -> Option<NodeId> {
    fn scan(
        doc: &Document,
        id: NodeId,
        depth: usize,
        scores: &HashMap<NodeId, usize>,
        strong: &mut Option<(usize, NodeId)>,
        div: &mut Option<(usize, NodeId)>,
        count: &mut usize,
    ) {
        if depth > MAX_TREE_DEPTH || *count >= MAX_CANDIDATES {
            return;
        }
        if let Some(NodeData::Element { tag_name, .. }) = doc.data(id) {
            if is_stripped(tag_name) {
                return;
            }
            let is_strong =
                tag_name.eq_ignore_ascii_case("article") || tag_name.eq_ignore_ascii_case("main");
            let is_div = tag_name.eq_ignore_ascii_case("div");
            if is_strong || is_div {
                *count += 1;
                let score = scores.get(&id).copied().unwrap_or(0);
                let slot = if is_div { &mut *div } else { &mut *strong };
                if slot.map_or(true, |(best, _)| score > best) {
                    *slot = Some((score, id));
                }
            }
        }
        for &child in doc.children(id) {
            scan(doc, child, depth + 1, scores, strong, div, count);
        }
    }

    let mut strong = None;
    let mut div = None;
    let mut count = 0;
    scan(doc, root, 0, scores, &mut strong, &mut div, &mut count);

    match (strong, div) {
        (Some((strong_score, strong_id)), Some((div_score, div_id))) => {
            // Prefer a semantic container, unless it has no paragraph text at
            // all and a real content div does.
            Some(if strong_score == 0 && div_score > 0 {
                div_id
            } else {
                strong_id
            })
        }
        (Some((_, id)), None) => Some(id),
        (None, Some((score, id))) if score > 0 => Some(id),
        _ => None,
    }
}

fn collect_blocks(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<Block>) {
    if out.len() >= MAX_BLOCKS || depth > MAX_TREE_DEPTH {
        return;
    }
    if let Some(NodeData::Element { tag_name, .. }) = doc.data(id) {
        if is_stripped(tag_name) {
            return;
        }
        if let Some(level) = is_heading(tag_name) {
            let text = bounded_text(doc, id, depth, MAX_BLOCK_TEXT_CHARS);
            if !text.is_empty() {
                out.push(Block {
                    kind: BlockKind::Heading(level),
                    text,
                });
            }
            return; // inline children are part of the heading text
        }
        if tag_name.eq_ignore_ascii_case("p") {
            let text = bounded_text(doc, id, depth, MAX_BLOCK_TEXT_CHARS);
            if !text.is_empty() {
                out.push(Block {
                    kind: BlockKind::Paragraph,
                    text,
                });
            }
            return; // inline children are part of the paragraph text
        }
    }
    for &child in doc.children(id) {
        collect_blocks(doc, child, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARTICLE: &str = "<!DOCTYPE html><html><head><title>Example Story</title>\
        <style>.noise{color:red}</style></head><body>\
        <nav><a href='/'>Home</a><p>Navigation noise</p></nav>\
        <article><h1>The Title</h1><p>First paragraph with <em>emphasis</em>.</p>\
        <h2>A section</h2><p>Second &amp; final paragraph.</p></article>\
        <aside><p>Sponsored content</p></aside>\
        <footer><p>Copyright 2026</p></footer>\
        <script>boom()</script></body></html>";

    fn article() -> ReaderArticle {
        ReaderArticle::from_html(ARTICLE)
    }

    fn texts(article: &ReaderArticle) -> Vec<&str> {
        article.blocks.iter().map(|b| b.text.as_str()).collect()
    }

    // ---- Extraction from realistic fixtures --------------------------------

    #[test]
    fn extracts_article_headings_and_paragraphs_in_order() {
        let article = article();
        assert_eq!(
            article.blocks,
            vec![
                Block {
                    kind: BlockKind::Heading(1),
                    text: "The Title".to_string()
                },
                Block {
                    kind: BlockKind::Paragraph,
                    text: "First paragraph with emphasis.".to_string()
                },
                Block {
                    kind: BlockKind::Heading(2),
                    text: "A section".to_string()
                },
                Block {
                    kind: BlockKind::Paragraph,
                    text: "Second & final paragraph.".to_string()
                },
            ]
        );
    }

    #[test]
    fn extracts_document_title() {
        assert_eq!(article().title.as_deref(), Some("Example Story"));
    }

    #[test]
    fn preserves_all_heading_levels() {
        let source = "<article><h1>a</h1><h2>b</h2><h3>c</h3>\
            <h4>d</h4><h5>e</h5><h6>f</h6></article>";
        let article = ReaderArticle::from_html(source);
        let levels: Vec<u8> = article
            .blocks
            .iter()
            .map(|b| match b.kind {
                BlockKind::Heading(level) => level,
                BlockKind::Paragraph => 0,
            })
            .collect();
        assert_eq!(levels, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn normalizes_whitespace_in_text() {
        let article = ReaderArticle::from_html(
            "<article><h1>  Hello\n\n  world  </h1><p>a\t b   c</p></article>",
        );
        assert_eq!(texts(&article), vec!["Hello world", "a b c"]);
    }

    #[test]
    fn decodes_then_escapes_entities() {
        let article =
            ReaderArticle::from_html("<article><p>A &amp; B &lt; C &quot;D&quot;</p></article>");
        assert_eq!(texts(&article), vec!["A & B < C \"D\""]);
        assert!(article
            .to_document()
            .contains("A &amp; B &lt; C &quot;D&quot;"));
    }

    // ---- Container selection ------------------------------------------------

    #[test]
    fn prefers_main_over_content_div() {
        let source = "<body><main><h1>Main</h1><p>main text</p></main>\
            <div><p>div one</p><p>div two</p><p>div three</p></div></body>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["Main", "main text"]);
    }

    #[test]
    fn prefers_article_over_content_div() {
        let source = "<body><article><p>article text</p></article>\
            <div><p>div one</p><p>div two</p></div></body>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["article text"]);
    }

    #[test]
    fn picks_the_div_with_the_most_paragraph_text() {
        let source = "<body><div><p>short</p></div>\
            <div><p>first long paragraph here</p><p>second long paragraph here</p></div></body>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(
            texts(&article),
            vec!["first long paragraph here", "second long paragraph here"]
        );
    }

    #[test]
    fn ties_go_to_the_first_candidate_in_document_order() {
        let source = "<body><div><p>same text</p></div><div><p>same text</p></div></body>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["same text"]);
    }

    #[test]
    fn falls_back_to_body_without_semantic_containers() {
        let source = "<html><body><h1>Body heading</h1><p>Body paragraph</p></body></html>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["Body heading", "Body paragraph"]);
    }

    #[test]
    fn empty_semantic_container_falls_back_to_body() {
        let source = "<body><article></article><div><p>real content</p></div></body>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["real content"]);
    }

    // ---- Stripping ----------------------------------------------------------

    #[test]
    fn strips_nav_and_aside_content() {
        let html = article().to_document();
        assert!(!html.contains("Navigation noise"));
        assert!(!html.contains("Sponsored content"));
    }

    #[test]
    fn strips_footer_content() {
        assert!(!article().to_document().contains("Copyright 2026"));
    }

    #[test]
    fn strips_script_and_style_content() {
        let html = article().to_document();
        assert!(!html.contains("<script"));
        assert!(!html.contains("boom()"));
        assert!(!html.contains(".noise"));
    }

    #[test]
    fn strips_nested_script_inside_article() {
        let source = "<article><p>keep</p><script>drop()</script><p>also keep</p></article>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["keep", "also keep"]);
        assert!(!article.to_document().contains("drop()"));
    }

    #[test]
    fn ignores_raw_text_outside_headings_and_paragraphs() {
        let source = "<article><div>loose text</div><p>paragraph</p></article>";
        let article = ReaderArticle::from_html(source);
        assert_eq!(texts(&article), vec!["paragraph"]);
    }

    // ---- Output document ----------------------------------------------------

    #[test]
    fn output_is_a_standalone_document() {
        let html = article().to_document();
        assert!(html.starts_with("<!DOCTYPE html><html><head>"));
        assert!(html.contains("<meta charset=\"utf-8\">"));
        assert!(html.contains("<style>"));
        assert!(html.ends_with("</div></body></html>"));
    }

    #[test]
    fn output_embeds_a_readable_stylesheet() {
        let style = STYLESHEET;
        for rule in [
            "color:",
            "background:",
            "font-size:",
            "line-height:",
            "margin:",
            "padding:",
        ] {
            assert!(style.contains(rule), "missing stylesheet rule {rule}");
        }
    }

    #[test]
    fn output_title_uses_reader_label_without_a_source_title() {
        let html = ReaderArticle::from_html("<article><p>x</p></article>").to_document();
        assert!(html.contains("<title>Reader</title>"));
    }

    #[test]
    fn transform_is_deterministic() {
        assert_eq!(to_reader_html(ARTICLE), to_reader_html(ARTICLE));
        assert_eq!(article(), article());
    }

    #[test]
    fn reader_output_renders_with_the_engine() {
        let html = article().to_document();
        let page = gudea_browser::render_html_source(&html, 640).expect("reader output renders");
        assert_eq!(page.canvas.width(), 640);
        assert!(page.canvas.height() > 0);
    }

    #[test]
    fn reader_output_runs_no_page_scripts() {
        let html = to_reader_html(ARTICLE);
        let (_, errors) =
            crate::scripts::render_page_reporting(&html, 320).expect("reader output renders");
        assert!(errors.is_empty(), "unexpected script errors: {errors:?}");
    }

    // ---- Bounds and degenerate inputs ---------------------------------------

    #[test]
    fn input_is_truncated_to_max_bytes() {
        let mut source = String::from("<html><body><p>before</p>");
        source.push_str(&"x".repeat(MAX_INPUT_BYTES));
        source.push_str("<article><p>AFTER_LIMIT</p></article></body></html>");
        let html = to_reader_html(&source);
        assert!(!html.contains("AFTER_LIMIT"));
        assert!(html.contains("before"));
    }

    #[test]
    fn block_count_is_bounded() {
        let mut source = String::from("<article>");
        for i in 0..1000 {
            let _ = write!(source, "<p>paragraph {i}</p>");
        }
        source.push_str("</article>");
        let article = ReaderArticle::from_html(&source);
        assert_eq!(article.blocks.len(), MAX_BLOCKS);
    }

    #[test]
    fn text_per_block_is_bounded() {
        let mut source = String::from("<article><p>");
        source.push_str(&"a".repeat(MAX_BLOCK_TEXT_CHARS + 500));
        source.push_str("</p></article>");
        let article = ReaderArticle::from_html(&source);
        assert_eq!(article.blocks.len(), 1);
        assert_eq!(article.blocks[0].text.chars().count(), MAX_BLOCK_TEXT_CHARS);
    }

    #[test]
    fn deep_nesting_is_bounded_without_losing_shallow_content() {
        let mut source = String::from("<article><p>SHALLOW</p>");
        for _ in 0..(MAX_TREE_DEPTH + 40) {
            source.push_str("<div>");
        }
        source.push_str("<p>DEEP</p>");
        for _ in 0..(MAX_TREE_DEPTH + 40) {
            source.push_str("</div>");
        }
        source.push_str("</article>");
        let html = to_reader_html(&source);
        assert!(html.contains("SHALLOW"));
        assert!(!html.contains("DEEP"));
    }

    #[test]
    fn empty_input_produces_a_valid_shell() {
        let article = ReaderArticle::from_html("");
        assert!(article.blocks.is_empty());
        assert_eq!(article.title, None);
        let html = article.to_document();
        assert!(html.contains("No readable headings or paragraphs were found."));
        assert!(gudea_browser::render_html_source(&html, 320).is_ok());
    }

    #[test]
    fn degenerate_fragment_without_html_wrapper_is_handled() {
        let article = ReaderArticle::from_html("<p>loose paragraph</p>");
        assert_eq!(texts(&article), vec!["loose paragraph"]);
    }

    #[test]
    fn comment_only_input_has_no_blocks() {
        let article = ReaderArticle::from_html("<!-- nothing --><script>x()</script>");
        assert!(article.blocks.is_empty());
    }
}
