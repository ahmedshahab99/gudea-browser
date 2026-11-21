//! Fixture-driven integration tests: every document in `tests/fixtures/` is
//! parsed with `gudea_html::parse` and asserted through the `gudea_dom` API
//! (`tag_name`, `attribute`, `children`, `text_content`) and
//! `Document::serialize`.
//!
//! Expectations are drawn strictly from the documented subset in
//! `crates/gudea-html/src/tree_builder.rs` (implied end tags, nearest-match
//! end-tag closing, no adoption agency / foreign content / foster parenting).

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::parse;

const FIXTURES: &[(&str, &str)] = &[
    (
        "sample.html",
        include_str!("../../../tests/fixtures/sample.html"),
    ),
    (
        "entities.html",
        include_str!("../../../tests/fixtures/entities.html"),
    ),
    (
        "malformed.html",
        include_str!("../../../tests/fixtures/malformed.html"),
    ),
    (
        "tables.html",
        include_str!("../../../tests/fixtures/tables.html"),
    ),
];

// ---- helpers ---------------------------------------------------------------

/// Element children of `parent`, in document order.
fn element_children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .iter()
        .copied()
        .filter(|&id| doc.data(id).map_or(false, NodeData::is_element))
        .collect()
}

/// The single element child of `parent` with the given tag name.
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

/// Pre-order search for the first element with the given tag name.
fn find_tag(doc: &Document, root: NodeId, tag: &str) -> Option<NodeId> {
    doc.walk(root).find(|&id| doc.tag_name(id) == Some(tag))
}

/// Pre-order search for the first element with the given `id` attribute.
fn find_by_id(doc: &Document, root: NodeId, id: &str) -> NodeId {
    doc.walk(root)
        .find(|&n| doc.attribute(n, "id") == Some(id))
        .unwrap_or_else(|| panic!("no element with id={id:?}"))
}

/// Comment data of `parent`'s direct children, in order.
fn comment_children(doc: &Document, parent: NodeId) -> Vec<String> {
    doc.children(parent)
        .iter()
        .filter_map(|&id| match doc.data(id) {
            Some(NodeData::Comment(text)) => Some(text.clone()),
            _ => None,
        })
        .collect()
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

// ---- generic fixture contract ----------------------------------------------

#[test]
fn every_fixture_has_doctype_html_and_body() {
    for (name, source) in FIXTURES {
        let result = parse(source);
        let doc = &result.document;
        let root = doc.root();

        // Doctype present as the first child of the document.
        assert_eq!(
            doctype_of(doc, root),
            ("html".to_string(), String::new(), String::new()),
            "fixture {name}: doctype"
        );

        // Implied (or explicit) html/body skeleton.
        let html = find_tag(doc, root, "html")
            .unwrap_or_else(|| panic!("fixture {name}: no <html> element"));
        assert_eq!(doc.parent(html), Some(root), "fixture {name}: html parent");
        let body = find_tag(doc, html, "body")
            .unwrap_or_else(|| panic!("fixture {name}: no <body> element"));
        assert_eq!(doc.parent(body), Some(html), "fixture {name}: body parent");

        // Serialization starts with the doctype and closes html.
        let out = doc.serialize(root);
        assert!(
            out.starts_with("<!DOCTYPE html>"),
            "fixture {name}: serialization must start with the doctype, got {out:?}"
        );
        assert!(
            out.ends_with("</html>"),
            "fixture {name}: serialization must end with </html>, got {out:?}"
        );
    }
}

// ---- sample.html -----------------------------------------------------------

#[test]
fn sample_document_structure() {
    let result = parse(FIXTURES[0].1);
    let doc = &result.document;
    let root = doc.root();
    // The newline after the doctype is whitespace-only text, which attaches
    // to (and thereby implies) `html`; the explicit `<html lang="en">` that
    // follows is a repeated start tag whose attributes are merged — one
    // recoverable error, as documented by the tree-construction subset.
    assert_eq!(
        result.errors.len(),
        1,
        "unexpected errors: {:?}",
        result.errors
    );
    assert!(
        result.errors[0].message.contains("duplicate <html>"),
        "unexpected errors: {:?}",
        result.errors
    );

    let html = find_tag(doc, root, "html").unwrap();
    assert_eq!(doc.attribute(html, "lang"), Some("en"));

    // head: meta, title, style (elements) plus a comment.
    let head = child(doc, html, "head");
    let head_elements = element_children(doc, head);
    assert_eq!(head_elements.len(), 3, "head has meta + title + style");
    let meta = head_elements[0];
    assert_eq!(doc.tag_name(meta), Some("meta"));
    assert_eq!(doc.attribute(meta, "charset"), Some("utf-8"));
    let title = head_elements[1];
    assert_eq!(doc.tag_name(title), Some("title"));
    assert_eq!(doc.text_content(title), "GUDEA integration fixture");
    let style = head_elements[2];
    assert_eq!(doc.tag_name(style), Some("style"));

    // body: h1, p, p, ul, img, br, table, script, textarea.
    let body = child(doc, html, "body");
    let body_elements = element_children(doc, body);
    let names: Vec<_> = body_elements
        .iter()
        .map(|&id| doc.tag_name(id).unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        ["h1", "p", "p", "ul", "img", "br", "table", "script", "textarea"]
    );

    let h1 = body_elements[0];
    assert_eq!(doc.attribute(h1, "id"), Some("title"));
    assert_eq!(doc.attribute(h1, "class"), Some("page-title"));
    // `&amp;` is decoded in ordinary text.
    assert_eq!(doc.text_content(h1), "Hello & welcome");

    let p1 = body_elements[1];
    assert_eq!(
        doc.text_content(p1),
        "First paragraph with bold and italic text."
    );
    assert_eq!(element_children(doc, p1).len(), 2, "p has <b> and <i>");
    let b = child(doc, p1, "b");
    assert_eq!(doc.text_content(b), "bold");
    let i = child(doc, p1, "i");
    assert_eq!(doc.text_content(i), "italic");

    let p2 = body_elements[2];
    assert_eq!(doc.text_content(p2), "Second paragraph\n    across lines.");

    // Implied end tags: three <li> with no explicit </li>.
    let ul = body_elements[3];
    let lis = element_children(doc, ul);
    assert_eq!(lis.len(), 3);
    assert_eq!(doc.text_content(lis[0]).trim(), "one");
    assert_eq!(doc.text_content(lis[1]).trim(), "two");
    assert_eq!(doc.text_content(lis[2]).trim(), "three <raw>");

    // Void elements: no children.
    let img = body_elements[4];
    assert_eq!(doc.attribute(img, "src"), Some("logo.png"));
    assert_eq!(doc.attribute(img, "alt"), Some("GUDEA logo"));
    assert_eq!(doc.child_count(img), 0, "img must not have children");
    let br = body_elements[5];
    assert_eq!(doc.child_count(br), 0, "br must not have children");

    // Spec: bare rows in a table get an implied tbody.
    let table = body_elements[6];
    let sections = element_children(doc, table);
    assert_eq!(sections.len(), 1);
    assert_eq!(doc.tag_name(sections[0]), Some("tbody"));
    let rows = element_children(doc, sections[0]);
    assert_eq!(rows.len(), 2);
    let cells: Vec<String> = rows
        .iter()
        .flat_map(|&tr| element_children(doc, tr))
        .map(|td| doc.text_content(td))
        .collect();
    assert_eq!(cells, ["a", "b", "c", "d"]);
}

#[test]
fn sample_comments_are_preserved() {
    let result = parse(FIXTURES[0].1);
    let doc = &result.document;
    let root = doc.root();
    let html = find_tag(doc, root, "html").unwrap();
    let head = child(doc, html, "head");
    assert_eq!(comment_children(doc, head), [" structural comment "]);
    assert!(
        doc.serialize(root).contains("<!-- structural comment -->"),
        "comment must survive serialization"
    );
}

#[test]
fn sample_raw_text_preserved_literally() {
    let result = parse(FIXTURES[0].1);
    let doc = &result.document;
    let root = doc.root();
    let html = find_tag(doc, root, "html").unwrap();
    let head = child(doc, html, "head");
    let style = child(doc, head, "style");
    let body = child(doc, html, "body");
    let script = child(doc, body, "script");

    // RAWTEXT: no character-reference decoding, markup stays literal text.
    let style_text = doc.text_content(style);
    assert!(
        style_text.contains("body { color: #222; }"),
        "style content must be literal, got {style_text:?}"
    );
    let script_text = doc.text_content(script);
    assert!(
        script_text.contains("if (a < b && c > d) { alert(\"x\"); }"),
        "script content must be literal, got {script_text:?}"
    );

    // Serialization emits raw text unescaped.
    let out = doc.serialize(root);
    assert!(
        out.contains("if (a < b && c > d) { alert(\"x\"); }"),
        "script serialization must not escape < and >"
    );
    assert!(
        !out.contains("a &lt; b"),
        "script serialization must not escape the script body"
    );
    assert!(out.contains("body { color: #222; }"));
}

#[test]
fn sample_rcdata_decodes_character_references() {
    let result = parse(FIXTURES[0].1);
    let doc = &result.document;
    let root = doc.root();
    let html = find_tag(doc, root, "html").unwrap();
    let body = child(doc, html, "body");
    let textarea = child(doc, body, "textarea");
    // RCDATA: `&amp;` is decoded.
    assert_eq!(doc.text_content(textarea), "raw & decoded text");
    // Serialization re-escapes the decoded text.
    assert!(
        doc.serialize(root)
            .contains("<textarea>raw &amp; decoded text</textarea>"),
        "textarea text must be re-escaped on serialization"
    );
}

#[test]
fn sample_void_elements_serialize_without_closing_tag() {
    let result = parse(FIXTURES[0].1);
    let doc = &result.document;
    let root = doc.root();
    let out = doc.serialize(root);
    assert!(out.contains("<img src=\"logo.png\" alt=\"GUDEA logo\">"));
    assert!(out.contains("<br>"), "br serializes as a bare tag: {out:?}");
    assert!(!out.contains("</img>"), "img must not get a closing tag");
    assert!(!out.contains("</br>"), "br must not get a closing tag");
}

// ---- entities.html ---------------------------------------------------------

#[test]
fn entities_named_and_numeric_references_decode() {
    let source = FIXTURES[1].1;
    // This fixture deliberately has no <html>/<head>/<body> tags.
    assert!(
        !source.contains("<html"),
        "fixture must rely on implied structure"
    );
    assert!(
        !source.contains("<head"),
        "fixture must rely on implied structure"
    );
    assert!(
        !source.contains("<body"),
        "fixture must rely on implied structure"
    );

    let result = parse(source);
    let doc = &result.document;
    let root = doc.root();
    assert!(
        result.errors.is_empty(),
        "unexpected errors: {:?}",
        result.errors
    );

    let html = find_tag(doc, root, "html").unwrap();
    let head = child(doc, html, "head");
    let body = child(doc, html, "body");

    // <title> is head-only: implied head, implied body for the <p>s.
    let title = child(doc, head, "title");
    assert_eq!(doc.text_content(title), "Entities & more");

    let named = find_by_id(doc, root, "named");
    assert_eq!(doc.parent(named), Some(body));
    assert_eq!(doc.text_content(named), "Tom & Jerry <b> \"q\"");
    assert_eq!(
        doc.child_count(named),
        1,
        "adjacent character tokens must merge into one text node"
    );

    let numeric = find_by_id(doc, root, "numeric");
    assert_eq!(doc.text_content(numeric), "ABC — —");

    let mixed = find_by_id(doc, root, "mixed");
    // `&amp;#233;` decodes one level only: `&#233;` stays literal text.
    assert_eq!(doc.text_content(mixed), "café &#233;");

    let bare = find_by_id(doc, root, "bare");
    assert_eq!(doc.text_content(bare), "a & b");

    // RCDATA: decoded too.
    let rc = find_by_id(doc, root, "rc");
    assert_eq!(doc.text_content(rc), "A & B A <i>");
}

#[test]
fn entities_serialization_re_encodes_special_characters() {
    let result = parse(FIXTURES[1].1);
    let doc = &result.document;
    let out = doc.serialize(doc.root());
    assert!(
        out.contains("<title>Entities &amp; more</title>"),
        "got {out:?}"
    );
    assert!(
        out.contains("Tom &amp; Jerry &lt;b&gt; \"q\""),
        "got {out:?}"
    );
    assert!(out.contains("café &amp;#233;"), "got {out:?}");
    assert!(
        out.contains("<textarea id=\"rc\">A &amp; B A &lt;i&gt;</textarea>"),
        "got {out:?}"
    );
}

// ---- malformed.html --------------------------------------------------------

#[test]
fn malformed_document_recovers_with_implied_end_tags() {
    let result = parse(FIXTURES[2].1);
    let doc = &result.document;
    let root = doc.root();

    let html = find_tag(doc, root, "html").unwrap();
    // Creating the body implies an empty <head> first (real browsers always
    // emit <head></head> for a document with a body — verified against Edge),
    // even though the fixture has no head-only element.
    assert_eq!(
        element_children(doc, html).len(),
        2,
        "html has implied <head> + <body>"
    );
    let body = child(doc, html, "body");

    let body_elements = element_children(doc, body);
    let names: Vec<_> = body_elements
        .iter()
        .map(|&id| doc.tag_name(id).unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        ["p", "div", "ul", "dl", "p", "p", "select", "table", "b"],
        "implied end tags must keep body children flat; the stray </p> inserts an empty p"
    );

    // <div> closes the open <p>.
    assert_eq!(doc.text_content(body_elements[0]), "alpha");
    assert_eq!(doc.text_content(body_elements[1]), "beta");

    // <li> closes <li>.
    let lis = element_children(doc, body_elements[2]);
    assert_eq!(lis.len(), 2);
    assert_eq!(doc.text_content(lis[0]), "one");
    assert_eq!(doc.text_content(lis[1]), "two");

    // <dd> closes <dt>; </dl> closes both.
    let dls = element_children(doc, body_elements[3]);
    assert_eq!(
        dls.iter()
            .map(|&id| doc.tag_name(id).unwrap())
            .collect::<Vec<_>>(),
        ["dt", "dd"]
    );
    assert_eq!(doc.text_content(dls[0]), "t");
    assert_eq!(doc.text_content(dls[1]), "d");

    // The <p> survives; the stray </p> inserts a second, empty <p>.
    assert_eq!(doc.text_content(body_elements[4]), "stray");
    assert_eq!(doc.text_content(body_elements[5]), "");

    // <option> closes <option>.
    let options = element_children(doc, body_elements[6]);
    assert_eq!(options.len(), 2);
    assert_eq!(doc.text_content(options[0]), "a");
    assert_eq!(doc.text_content(options[1]), "b");

    // Spec: `<td>` closes `<td>`, `</table>` truncates the stack, and the
    // bare row is wrapped in an implied tbody.
    let sections = element_children(doc, body_elements[7]);
    assert_eq!(sections.len(), 1);
    assert_eq!(doc.tag_name(sections[0]), Some("tbody"));
    let rows = element_children(doc, sections[0]);
    assert_eq!(rows.len(), 1);
    let cells = element_children(doc, rows[0]);
    assert_eq!(cells.len(), 2);
    assert_eq!(doc.text_content(cells[0]), "c");
    assert_eq!(doc.text_content(cells[1]), "d");

    // Strict WHATWG: `</body>`/`</html>` only switch insertion mode — they do
    // not pop the stack. The unclosed <b> stays open, so the whitespace-only
    // text after each end tag is inserted at the current node (inside <b>)
    // and no new <b> is reconstructed. html5lib/parse5 agree.
    assert_eq!(doc.text_content(body_elements[8]), "open bold\n\n\n");
}

#[test]
fn malformed_stray_end_tags_record_errors() {
    let result = parse(FIXTURES[2].1);
    // `</span>`, `</b>` and the extra `</p>` have no matching open element;
    // each is dropped with a ParseError per the documented subset.
    assert!(
        result.errors.len() >= 3,
        "expected at least 3 stray-end-tag errors, got {:?}",
        result.errors
    );
}

// ---- tables.html -----------------------------------------------------------

#[test]
fn tables_document_structure() {
    let result = parse(FIXTURES[3].1);
    let doc = &result.document;
    let root = doc.root();
    // As in sample.html: layout whitespace implies `html` before the explicit
    // `<html>` tag, which therefore records one repeated-start-tag error.
    assert_eq!(
        result.errors.len(),
        1,
        "unexpected errors: {:?}",
        result.errors
    );
    assert!(
        result.errors[0].message.contains("duplicate <html>"),
        "unexpected errors: {:?}",
        result.errors
    );

    let html = find_tag(doc, root, "html").unwrap();
    let head = child(doc, html, "head");
    assert_eq!(doc.text_content(child(doc, head, "title")), "Tables");

    let body = child(doc, html, "body");
    let table = child(doc, body, "table");
    let parts = element_children(doc, table);
    assert_eq!(
        parts
            .iter()
            .map(|&id| doc.tag_name(id).unwrap())
            .collect::<Vec<_>>(),
        ["caption", "thead", "tbody", "tfoot"],
        "table sections stay direct children as written"
    );

    assert_eq!(doc.text_content(parts[0]), "simple");

    let head_row = child(doc, parts[1], "tr");
    let ths = element_children(doc, head_row);
    assert_eq!(ths.len(), 2);
    assert_eq!(doc.text_content(ths[0]), "h1");
    assert_eq!(doc.text_content(ths[1]), "h2");

    let rows = element_children(doc, parts[2]);
    assert_eq!(rows.len(), 2);
    let cells: Vec<String> = rows
        .iter()
        .flat_map(|&tr| element_children(doc, tr))
        .map(|td| doc.text_content(td))
        .collect();
    assert_eq!(cells, ["a", "b", "c", "d"]);

    let foot_row = child(doc, parts[3], "tr");
    assert_eq!(doc.text_content(child(doc, foot_row, "td")), "f");
}
