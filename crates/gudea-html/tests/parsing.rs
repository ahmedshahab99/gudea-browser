//! Integration tests for HTML tree construction (`gudea_html::parse`).
//!
//! These tests exercise the documented tree-construction subset only and
//! assert real structure through the `gudea_dom` API (`tag_name`, `attribute`,
//! `children`, `text_content`) and `Document::serialize`. Tokenizer
//! state-machine tests live in `tests/tokenizer.rs` and are owned by the
//! tokenizer.

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::{parse, parse_traced, Token};

// ---- small helpers ---------------------------------------------------------

fn element_children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .iter()
        .copied()
        .filter(|&id| doc.data(id).map_or(false, NodeData::is_element))
        .collect()
}

/// Returns the single element child of `parent` with the given tag name.
fn child(doc: &Document, parent: NodeId, tag: &str) -> NodeId {
    let mut found = element_children(doc, parent)
        .into_iter()
        .filter(|&id| doc.tag_name(id) == Some(tag));
    let el = found
        .next()
        .unwrap_or_else(|| panic!("no <{tag}> child of {parent}"));
    assert!(
        found.next().is_none(),
        "more than one <{tag}> child of {parent}"
    );
    el
}

/// Text node contents, in order, of `parent`'s direct children.
fn text_children(doc: &Document, parent: NodeId) -> Vec<String> {
    doc.children(parent)
        .iter()
        .filter_map(|&id| match doc.data(id) {
            Some(NodeData::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Pre-order search for the first element with the given tag name.
fn find_tag(doc: &Document, root: NodeId, tag: &str) -> Option<NodeId> {
    doc.walk(root).find(|&id| doc.tag_name(id) == Some(tag))
}

fn doctype_of(doc: &Document, root: NodeId) -> (String, String, String) {
    let first = *doc
        .children(root)
        .first()
        .expect("document has children for the doctype check");
    match doc.data(first) {
        Some(NodeData::Doctype {
            name,
            public_id,
            system_id,
        }) => (name.clone(), public_id.clone(), system_id.clone()),
        other => panic!("first document child is not a doctype: {other:?}"),
    }
}

// ---- structure tests -------------------------------------------------------

#[test]
fn traced_parse_records_the_tree_builders_token_stream() {
    let trace = parse_traced("<!DOCTYPE html><script>a < b &amp;</script><p>x</p>");
    // RAWTEXT is one character token (not decoded) followed by its end tag;
    // the final EndOfFile is part of the stream but not of corpus summaries.
    let kinds: Vec<String> = trace
        .tokens
        .iter()
        .map(|t| match t {
            Token::Doctype { .. } => "doctype".to_string(),
            Token::StartTag { name, .. } => format!("start:{name}"),
            Token::EndTag { name } => format!("end:{name}"),
            Token::Character(data) => format!("char:{data}"),
            Token::Comment(data) => format!("comment:{data}"),
            Token::EndOfFile => "eof".to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "doctype",
            "start:script",
            "char:a < b &amp;",
            "end:script",
            "start:p",
            "char:x",
            "end:p",
            "eof"
        ]
    );
    assert!(trace.errors.is_empty(), "{:?}", trace.errors);
    assert!(
        trace.tokenize_errors.is_empty(),
        "{:?}",
        trace.tokenize_errors
    );
    let body = child(
        &trace.document,
        child(&trace.document, trace.document.root(), "html"),
        "body",
    );
    assert_eq!(doc_text_find(&trace.document, body), Some("a < b &amp;"));
}

/// First non-empty text descendant, used by the trace test above.
fn doc_text_find(doc: &Document, root: NodeId) -> Option<&str> {
    doc.walk(root).find_map(|id| match doc.data(id) {
        Some(NodeData::Text(t)) if !t.is_empty() => Some(t.as_str()),
        _ => None,
    })
}

#[test]
fn full_document_exact_structure() {
    let input = "<!DOCTYPE html><html><head><title>T</title></head><body><p>Hi</p></body></html>";
    let result = parse(input);
    let doc = &result.document;
    assert!(
        result.errors.is_empty(),
        "unexpected errors: {:?}",
        result.errors
    );

    let root = doc.root();
    let top = doc.children(root);
    assert_eq!(top.len(), 2, "document has doctype + html");
    assert_eq!(
        doctype_of(doc, root),
        ("html".to_string(), String::new(), String::new())
    );

    let html = top[1];
    assert_eq!(doc.tag_name(html), Some("html"));
    assert_eq!(element_children(doc, html).len(), 2, "html has head + body");

    let head = child(doc, html, "head");
    let body = child(doc, html, "body");
    let title = child(doc, head, "title");
    assert_eq!(doc.text_content(title), "T");
    let p = child(doc, body, "p");
    assert_eq!(doc.text_content(p), "Hi");

    assert_eq!(doc.serialize(root), input);
}

#[test]
fn implied_html_and_body_from_fragment() {
    let result = parse("<p>one<p>two");
    let doc = &result.document;
    let root = doc.root();
    let html = child(doc, root, "html");
    // Creating the body implies an empty `head` first (real browsers always
    // emit `<head></head>` before the body — verified against Edge), so a
    // pure body fragment still has html > head + body.
    assert_eq!(
        element_children(doc, html).len(),
        2,
        "html has implied head + body"
    );
    let body = child(doc, html, "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 2, "second <p> implicitly closes the first");
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.tag_name(kids[1]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "one");
    assert_eq!(doc.text_content(kids[1]), "two");
}

#[test]
fn implied_head_and_text_placement() {
    // A head-only element creates html + head.
    let result = parse("<title>T</title>hello");
    let doc = &result.document;
    let html = child(doc, doc.root(), "html");
    let head = child(doc, html, "head");
    assert_eq!(doc.text_content(child(doc, head, "title")), "T");
    let body = child(doc, html, "body");
    assert_eq!(text_children(doc, body), vec!["hello".to_string()]);

    // Whitespace-only text between head elements attaches to html.
    let result = parse("<title>T</title> <title>U</title>");
    let doc = &result.document;
    let html = child(doc, doc.root(), "html");
    let head = child(doc, html, "head");
    let titles = element_children(doc, head);
    assert_eq!(titles.len(), 2);
    assert_eq!(doc.text_content(titles[0]), "T");
    assert_eq!(doc.text_content(titles[1]), "U");
    let html_kids = doc.children(html);
    assert_eq!(html_kids.len(), 2, "head plus the whitespace text node");
    match doc.data(html_kids[1]) {
        Some(NodeData::Text(t)) => assert_eq!(t, " "),
        other => panic!("expected whitespace text under html, got {other:?}"),
    }
}

#[test]
fn implied_li_closes_li() {
    let result = parse("<ul><li>a<li>b</ul>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let ul = child(doc, body, "ul");
    let items = element_children(doc, ul);
    assert_eq!(items.len(), 2);
    assert_eq!(doc.tag_name(items[0]), Some("li"));
    assert_eq!(doc.tag_name(items[1]), Some("li"));
    assert_eq!(doc.text_content(items[0]), "a");
    assert_eq!(doc.text_content(items[1]), "b");
}

#[test]
fn block_level_start_tags_close_p() {
    let result = parse("<p>a<div>b</div><p>c");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 3);
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "a");
    assert_eq!(doc.tag_name(kids[1]), Some("div"));
    assert_eq!(doc.text_content(kids[1]), "b");
    assert_eq!(doc.tag_name(kids[2]), Some("p"));
    assert_eq!(doc.text_content(kids[2]), "c");

    // <li> is block-level for p-closing too.
    let result = parse("<p>x<li>y");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 2);
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.tag_name(kids[1]), Some("li"));
}

#[test]
fn dt_dd_implied_closes() {
    let result = parse("<dl><dt>t<dd>d<dt>t2<dd>d2</dl>");
    let doc = &result.document;
    let dl = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "dl",
    );
    let kids = element_children(doc, dl);
    assert_eq!(kids.len(), 4);
    let tags: Vec<_> = kids.iter().map(|&id| doc.tag_name(id)).collect();
    assert_eq!(tags, vec![Some("dt"), Some("dd"), Some("dt"), Some("dd")]);
    assert_eq!(doc.text_content(kids[3]), "d2");

    // A block-level start tag closes an open dt.
    let result = parse("<dt>x<div>y</div>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 2);
    assert_eq!(doc.tag_name(kids[0]), Some("dt"));
    assert_eq!(doc.text_content(kids[0]), "x");
    assert_eq!(doc.tag_name(kids[1]), Some("div"));
}

#[test]
fn option_optgroup_implied_closes() {
    let result = parse("<select><optgroup><option>a<option>b<optgroup><option>c</select>");
    let doc = &result.document;
    let select = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "select",
    );
    let groups = element_children(doc, select);
    assert_eq!(groups.len(), 2, "second <optgroup> closes the first");
    assert_eq!(doc.tag_name(groups[0]), Some("optgroup"));
    assert_eq!(doc.tag_name(groups[1]), Some("optgroup"));
    let first = element_children(doc, groups[0]);
    assert_eq!(first.len(), 2, "second <option> closes the first");
    assert_eq!(doc.text_content(first[0]), "a");
    assert_eq!(doc.text_content(first[1]), "b");
    let second = element_children(doc, groups[1]);
    assert_eq!(second.len(), 1);
    assert_eq!(doc.text_content(second[0]), "c");
}

#[test]
fn table_basic_nesting() {
    let result = parse("<table><tr><td>x</td></tr></table>");
    let doc = &result.document;
    let table = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "table",
    );
    // The "in table" mode inserts an implied tbody for a bare <tr>.
    let tbody = child(doc, table, "tbody");
    let tr = child(doc, tbody, "tr");
    let td = child(doc, tr, "td");
    assert_eq!(doc.text_content(td), "x");

    // Implied closes: td closes td, tr closes tr.
    let result = parse("<table><tr><td>a<td>b<tr><td>c</table>");
    let doc = &result.document;
    let table = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "table",
    );
    let tbodies = element_children(doc, table);
    assert_eq!(tbodies.len(), 1, "one implied tbody for both rows");
    let rows = element_children(doc, tbodies[0]);
    assert_eq!(rows.len(), 2, "second <tr> closes the first row");
    assert_eq!(
        element_children(doc, rows[0]).len(),
        2,
        "second <td> closes the first cell"
    );
    assert_eq!(doc.text_content(rows[0]), "ab");
    assert_eq!(doc.text_content(rows[1]), "c");
}

#[test]
fn table_sections_mutually_close() {
    let result = parse("<table><thead><tr><th>h<tbody><tr><td>b<tfoot><tr><td>f</table>");
    let doc = &result.document;
    let table = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "table",
    );
    let sections = element_children(doc, table);
    assert_eq!(sections.len(), 3);
    let tags: Vec<_> = sections.iter().map(|&id| doc.tag_name(id)).collect();
    assert_eq!(tags, vec![Some("thead"), Some("tbody"), Some("tfoot")]);
    assert_eq!(doc.text_content(sections[0]), "h");
    assert_eq!(doc.text_content(sections[1]), "b");
    assert_eq!(doc.text_content(sections[2]), "f");
}

#[test]
fn caption_colgroup_handled_simply() {
    let result = parse("<table><caption>c<colgroup><col></colgroup></table>");
    let doc = &result.document;
    let table = child(
        doc,
        child(doc, child(doc, doc.root(), "html"), "body"),
        "table",
    );
    let kids = element_children(doc, table);
    assert_eq!(kids.len(), 2);
    assert_eq!(doc.tag_name(kids[0]), Some("caption"));
    assert_eq!(doc.text_content(kids[0]), "c");
    assert_eq!(doc.tag_name(kids[1]), Some("colgroup"));
    let col = child(doc, kids[1], "col");
    assert_eq!(doc.child_count(col), 0, "void <col> has no children");
}

#[test]
fn void_elements_never_get_children() {
    let result = parse("<br><img src=\"x\" alt=\"\"><br/>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 3);
    for id in &kids {
        assert_eq!(doc.child_count(*id), 0);
    }
    assert_eq!(doc.tag_name(kids[0]), Some("br"));
    assert_eq!(doc.tag_name(kids[1]), Some("img"));
    assert_eq!(doc.attribute(kids[1], "src"), Some("x"));
    assert_eq!(doc.attribute(kids[1], "alt"), Some(""));
    assert_eq!(doc.tag_name(kids[2]), Some("br"));
    // Self-closing syntax on a void element is fine (no error).
    assert!(
        !result
            .errors
            .iter()
            .any(|e| e.message.contains("self-closing")),
        "unexpected errors: {:?}",
        result.errors
    );
}

#[test]
fn end_br_acts_as_br_start_tag() {
    let result = parse("<p>a</br>b");
    let doc = &result.document;
    let p = child(doc, child(doc, child(doc, doc.root(), "html"), "body"), "p");
    let kids = element_children(doc, p);
    assert_eq!(kids.len(), 1);
    assert_eq!(doc.tag_name(kids[0]), Some("br"));
    assert_eq!(doc.text_content(p), "ab");
    assert!(
        result.errors.iter().any(|e| e.message.contains("</br>")),
        "expected a </br> recovery error, got {:?}",
        result.errors
    );
}

#[test]
fn raw_text_content_is_verbatim() {
    for tag in ["script", "style", "xmp", "iframe", "noembed", "noframes"] {
        let input = format!("<{tag}>if (a < b && c > d) {{}}</{tag}>");
        let result = parse(&input);
        let doc = &result.document;
        let el = find_tag(doc, doc.root(), tag)
            .unwrap_or_else(|| panic!("<{tag}> element missing for input {input}"));
        assert_eq!(
            doc.text_content(el),
            "if (a < b && c > d) {}",
            "verbatim RAWTEXT content for <{tag}>"
        );
    }
}

#[test]
fn script_goes_to_body_style_to_head() {
    let result = parse("<script>if (a < b) {}</script>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let script = child(doc, body, "script");
    assert_eq!(doc.text_content(script), "if (a < b) {}");

    let result = parse("<style>a < b & c</style>");
    let doc = &result.document;
    let head = child(doc, child(doc, doc.root(), "html"), "head");
    let style = child(doc, head, "style");
    assert_eq!(doc.text_content(style), "a < b & c");
}

#[test]
fn rcdata_decodes_character_references() {
    let result = parse("<textarea>a &amp; b</textarea>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let textarea = child(doc, body, "textarea");
    assert_eq!(doc.text_content(textarea), "a & b");

    let result = parse("<title>A &amp; B</title>");
    let doc = &result.document;
    let head = child(doc, child(doc, doc.root(), "html"), "head");
    let title = child(doc, head, "title");
    assert_eq!(doc.text_content(title), "A & B");
}

#[test]
fn comments_and_doctype_placement() {
    let input = "<!DOCTYPE html><!--c1--><html><!--c2--><body>x<!--c3--></body></html>";
    let result = parse(input);
    let doc = &result.document;
    let root = doc.root();
    let top = doc.children(root);
    assert_eq!(top.len(), 3);
    assert!(matches!(doc.data(top[0]), Some(NodeData::Doctype { .. })));
    assert!(matches!(doc.data(top[1]), Some(NodeData::Comment(c)) if c == "c1"));
    let html = top[2];
    let html_kids = doc.children(html);
    assert!(matches!(doc.data(html_kids[0]), Some(NodeData::Comment(c)) if c == "c2"));
    let body = child(doc, html, "body");
    let body_kids = doc.children(body);
    assert!(matches!(doc.data(body_kids[0]), Some(NodeData::Text(_))));
    assert!(matches!(doc.data(body_kids[1]), Some(NodeData::Comment(c)) if c == "c3"));
    // The implied empty <head></head> is created with the body (real browsers
    // always emit it — verified against Edge), after the pre-body comment.
    assert_eq!(
        doc.serialize(root),
        "<!DOCTYPE html><!--c1--><html><!--c2--><head></head><body>x<!--c3--></body></html>"
    );

    // The doctype becomes the first child of the document even after a comment.
    let result = parse("<!--c--><!DOCTYPE html>");
    let doc = &result.document;
    let top = doc.children(doc.root());
    assert_eq!(top.len(), 2);
    assert!(matches!(doc.data(top[0]), Some(NodeData::Doctype { .. })));
    assert!(matches!(doc.data(top[1]), Some(NodeData::Comment(c)) if c == "c"));
}

#[test]
fn duplicate_doctype_records_error() {
    let result = parse("<!DOCTYPE html><!DOCTYPE html><html></html>");
    let doc = &result.document;
    let top = doc.children(doc.root());
    assert_eq!(top.len(), 2, "only one doctype node");
    assert!(matches!(doc.data(top[0]), Some(NodeData::Doctype { .. })));
    assert!(
        result.errors.iter().any(|e| e.message.contains("DOCTYPE")),
        "expected duplicate-doctype error, got {:?}",
        result.errors
    );
}

#[test]
fn body_end_closes_open_elements() {
    // Strict WHATWG: `</body>` only switches to "after body"; it does not pop
    // the stack. The trailing character is a parse error and is reprocessed
    // in "in body", so it lands inside the still-open <p>.
    let result = parse("<body><p>x</body>y");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 1, "p remains open across </body>");
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "xy");
    assert!(text_children(doc, body).is_empty());
    assert_eq!(
        result.errors.len(),
        1,
        "trailing character is a parse error"
    );
}

#[test]
fn self_closing_non_void_records_error() {
    let result = parse("<div/>x</div>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let div = child(doc, body, "div");
    assert_eq!(doc.text_content(div), "x", "treated as a plain start tag");
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("self-closing")),
        "expected self-closing error, got {:?}",
        result.errors
    );
}

#[test]
fn stray_end_tags_record_errors_and_are_ignored() {
    let result = parse("</foo><p>x</span>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 1);
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "x");
    assert!(
        result.errors.iter().any(|e| e.message.contains("foo")),
        "expected stray-</foo> error, got {:?}",
        result.errors
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("span")),
        "expected stray-</span> error, got {:?}",
        result.errors
    );
}

#[test]
fn stray_p_end_tag_inserts_empty_p() {
    // Strict WHATWG: a `</p>` with no open p is a parse error and inserts an
    // empty <p> element (html5lib/parse5 behaviour).
    let result = parse("<!DOCTYPE html><div>x</p>y</div>");
    assert_eq!(
        result.document.serialize(result.document.root()),
        "<!DOCTYPE html><html><head></head><body><div>x<p></p>y</div></body></html>"
    );
    assert_eq!(result.errors.len(), 1, "stray </p> is a parse error");
    assert!(
        result.errors[0].message.contains("</p>"),
        "{:?}",
        result.errors
    );
}

#[test]
fn end_tag_closes_nearest_matching_element() {
    // Misnested formatting elements now go through the adoption agency
    // algorithm. `</b>` closes the inner `i` too and removes `b` from the
    // active formatting list; the following text reconstructs a new `i`.
    // (Non-formatting end tags still use the simple nearest-match rule.)
    let result = parse("<b><i>x</b>y</i>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let kids = element_children(doc, body);
    assert_eq!(kids.len(), 2);
    assert_eq!(doc.children(body).len(), 2);
    assert_eq!(doc.tag_name(kids[0]), Some("b"));
    assert_eq!(doc.tag_name(kids[1]), Some("i"));
    let inner = child(doc, kids[0], "i");
    assert_eq!(doc.text_content(inner), "x");
    assert_eq!(doc.text_content(kids[0]), "x");
    assert_eq!(doc.text_content(kids[1]), "y");
    assert!(text_children(doc, body).is_empty());
    assert_eq!(
        doc.serialize(doc.root()),
        "<html><head></head><body><b><i>x</i></b><i>y</i></body></html>"
    );
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.message.contains("misnested")),
        "the crossing </b> must record a misnesting parse error: {:?}",
        result.errors
    );
}

#[test]
fn tag_and_attribute_names_are_lowercased() {
    let result = parse("<DIV CLASS=\"x\">y</DIV>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    let div = child(doc, body, "div");
    assert_eq!(doc.tag_name(div), Some("div"));
    let attrs = doc.attributes(div);
    assert_eq!(attrs.len(), 1);
    assert_eq!(attrs[0].name, "class");
    assert_eq!(attrs[0].value, "x");
}

#[test]
fn duplicate_html_and_body_tags_merge_attributes() {
    let result = parse("<html lang=\"en\"><html lang=\"fr\" id=\"x\"></html>");
    let doc = &result.document;
    let html = child(doc, doc.root(), "html");
    assert_eq!(doc.attribute(html, "lang"), Some("en"), "first value wins");
    assert_eq!(doc.attribute(html, "id"), Some("x"), "new attribute merged");
    assert!(
        result.errors.iter().any(|e| e.message.contains("html")),
        "expected duplicate-<html> error, got {:?}",
        result.errors
    );

    let result = parse("<body id=\"a\"><body id=\"b\" class=\"c\">x</body></body>");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    assert_eq!(doc.attribute(body, "id"), Some("a"));
    assert_eq!(doc.attribute(body, "class"), Some("c"));
    assert_eq!(doc.text_content(body), "x");
}

#[test]
fn empty_and_text_only_inputs() {
    let result = parse("");
    assert_eq!(result.document.child_count(result.document.root()), 0);

    let result = parse("hello");
    let doc = &result.document;
    let body = child(doc, child(doc, doc.root(), "html"), "body");
    assert_eq!(text_children(doc, body), vec!["hello".to_string()]);
}

// ---- serialization stability ----------------------------------------------

#[test]
fn serialization_reaches_fixed_point() {
    let inputs = [
        "<!DOCTYPE html><html><head><title>T</title></head><body><p>Hi</p></body></html>",
        "<p>one<p>two",
        "<ul><li>a<li>b</ul>",
        "<br>",
        "<img src=\"x\" alt=\"\">",
        "<script>if (a < b) {}</script>",
        "<style>a < b & c</style>",
        "<textarea>a &amp; b</textarea>",
        "<title>A &amp; B</title>",
        "<!DOCTYPE html><!--c--><html><body>x</body></html>",
        "<table><tr><td>x</td></tr></table>",
        "<table><thead><tr><th>h<tbody><tr><td>b</table>",
        "<table><caption>c<colgroup><col></colgroup></table>",
        "<b><i>x</b>y</i>",
        "<head><title>T</title> <link rel=\"x\"></head>",
        "<select><optgroup><option>a<option>b<optgroup><option>c</select>",
        "<dl><dt>t<dd>d</dl>",
        "<p>a<div>b</div><p>c",
        "<div/>x</div>",
        "hello",
        "",
        "x &amp; y < z",
    ];
    for input in inputs {
        let r1 = parse(input);
        let s1 = r1.document.serialize(r1.document.root());
        let r2 = parse(&s1);
        let s2 = r2.document.serialize(r2.document.root());
        assert_eq!(s1, s2, "parse/serialize not a fixed point for {input:?}");
    }
}

// ---- AFE reconstruction call sites (strict WHATWG) -------------------------

fn body_html(input: &str) -> String {
    let result = parse(input);
    result.document.serialize(result.document.root())
}

#[test]
fn formatting_reconstructs_on_text_not_heading_start_tag() {
    // <h1> has its own "in body" rule with no reconstruction step; the
    // following Character token reconstructs <b> *inside* the heading.
    assert_eq!(
        body_html("<!DOCTYPE html><p>one<b>bold<h1>head</h1>"),
        "<!DOCTYPE html><html><head></head><body><p>one<b>bold</b></p><h1><b>head</b></h1></body></html>"
    );
}

#[test]
fn formatting_reconstructs_on_text_not_li_dd_or_dt_start_tag() {
    assert_eq!(
        body_html("<!DOCTYPE html><ul><li class=\"first\"><b>bold<li class=\"second\">second</ul>"),
        "<!DOCTYPE html><html><head></head><body><ul><li class=\"first\"><b>bold</b></li><li class=\"second\"><b>second</b></li></ul></body></html>"
    );
    // The <i> start tag does reconstruct (formatting element), so <b> wraps
    // <i>; <dd> itself does not reconstruct.
    assert_eq!(
        body_html("<!DOCTYPE html><dl><dt><b>term<dd><i>desc</dl>"),
        "<!DOCTYPE html><html><head></head><body><dl><dt><b>term</b></dt><dd><b><i>desc</i></b></dd></dl></body></html>"
    );
}

#[test]
fn in_select_ignores_formatting_tags() {
    // Strict WHATWG "in select": formatting tags are parse errors and are
    // ignored, so options contain only text (html5lib/parse5 behaviour).
    let result = parse("<!DOCTYPE html><select><optgroup label=\"A\"><option><b>one</option><option>two</optgroup><option>three</select>");
    assert_eq!(
        result.document.serialize(result.document.root()),
        "<!DOCTYPE html><html><head></head><body><select><optgroup label=\"A\"><option>one</option><option>two</option></optgroup><option>three</option></select></body></html>"
    );
    assert_eq!(result.errors.len(), 1, "ignored <b> is a parse error");
    assert!(
        result.errors[0].message.contains("<b>"),
        "{:?}",
        result.errors
    );
}

#[test]
fn formatting_reconstructs_on_text_not_block_start_tag() {
    // The `</p>` is stray (the <div> already closed the p): strict WHATWG
    // inserts an empty <p></p> as a sibling.
    assert_eq!(
        body_html("<!DOCTYPE html><div><p>a<b>bold<div>c</div></p></div>"),
        "<!DOCTYPE html><html><head></head><body><div><p>a<b>bold</b></p><div><b>c</b></div><p></p></div></body></html>"
    );
}

#[test]
fn whitespace_after_body_does_not_reconstruct_formatting() {
    // `</body>`/`</html>` do not pop the stack: both newlines land inside the
    // still-open <b>. No *new* <b> elements are reconstructed.
    let result = parse("<!DOCTYPE html><b>bold</body>\n</html>\n");
    assert_eq!(
        result.document.serialize(result.document.root()),
        "<!DOCTYPE html><html><head></head><body><b>bold\n\n</b></body></html>"
    );
    let mut saw_b = 0;
    for id in result.document.walk(result.document.root()) {
        if result.document.tag_name(id) == Some("b") {
            saw_b += 1;
        }
    }
    assert_eq!(saw_b, 1, "whitespace must not reconstruct <b>");
}
