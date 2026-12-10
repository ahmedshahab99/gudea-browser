//! Integration tests for HTML fragment parsing (`gudea_html::parse_fragment`).
//!
//! `gudea-dom` has no DocumentFragment type, so the fragment container is the
//! returned document's document node: its children must be exactly the
//! fragment's top-level nodes, with no implied `html`/`head`/`body` wrappers
//! and no context element. These tests assert that representation through the
//! public DOM API (`children`, `tag_name`, `text_content`, `serialize`).

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::{parse_fragment, FragmentContext};

fn serialize_fragment(source: &str, context: FragmentContext) -> String {
    let result = parse_fragment(source, context);
    result.document.serialize(result.root)
}

fn element_children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
    doc.children(parent)
        .iter()
        .copied()
        .filter(|&id| doc.data(id).map_or(false, NodeData::is_element))
        .collect()
}

fn text_children(doc: &Document, parent: NodeId) -> Vec<String> {
    doc.children(parent)
        .iter()
        .filter_map(|&id| match doc.data(id) {
            Some(NodeData::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn assert_no_tag(doc: &Document, root: NodeId, tag: &str) {
    assert!(
        doc.walk(root).all(|id| doc.tag_name(id) != Some(tag)),
        "unexpected <{tag}> element in fragment tree"
    );
}

// ---- generic context --------------------------------------------------------

#[test]
fn generic_fragment_has_no_document_wrappers() {
    let result = parse_fragment("<p>one<p>two", FragmentContext::Generic);
    let doc = &result.document;
    assert_eq!(
        result.root,
        doc.root(),
        "fragment container is the document node"
    );
    let kids = element_children(doc, result.root);
    assert_eq!(kids.len(), 2, "second <p> implicitly closes the first");
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.tag_name(kids[1]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "one");
    assert_eq!(doc.text_content(kids[1]), "two");
    assert_eq!(doc.serialize(result.root), "<p>one</p><p>two</p>");
    for tag in ["html", "head", "body"] {
        assert_no_tag(doc, result.root, tag);
    }
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn generic_fragment_via_div_and_body_context_names() {
    for name in ["div", "body", "span"] {
        let context = FragmentContext::from_tag_name(name);
        assert_eq!(context, FragmentContext::Generic, "{name}");
        assert_eq!(
            serialize_fragment("<p>x</p>tail", context),
            "<p>x</p>tail",
            "context {name}"
        );
    }
}

#[test]
fn empty_and_text_only_fragments() {
    let result = parse_fragment("", FragmentContext::Generic);
    assert_eq!(result.document.child_count(result.root), 0);
    assert_eq!(result.document.serialize(result.root), "");

    let result = parse_fragment("hello &amp; bye", FragmentContext::Generic);
    assert_eq!(
        text_children(&result.document, result.root),
        vec!["hello & bye".to_string()]
    );
    assert_eq!(result.document.serialize(result.root), "hello &amp; bye");
}

#[test]
fn fragment_comments_voids_and_implied_closes() {
    let result = parse_fragment("<!--c--><ul><li>a<li>b</ul><br>", FragmentContext::Generic);
    let doc = &result.document;
    let kids = doc.children(result.root);
    assert_eq!(kids.len(), 3, "comment, ul, br");
    assert!(matches!(doc.data(kids[0]), Some(NodeData::Comment(c)) if c == "c"));
    assert_eq!(doc.tag_name(kids[1]), Some("ul"));
    let items = element_children(doc, kids[1]);
    assert_eq!(items.len(), 2, "second <li> closes the first");
    assert_eq!(doc.tag_name(kids[2]), Some("br"));
    assert_eq!(
        doc.serialize(result.root),
        "<!--c--><ul><li>a</li><li>b</li></ul><br>"
    );
}

#[test]
fn fragment_formatting_uses_scaffold_common_ancestor() {
    // The hidden scaffold html element is the common ancestor for the
    // adoption agency, as in the standard's fragment algorithm.
    assert_eq!(
        serialize_fragment("<b><i>x</b>y</i>", FragmentContext::Generic),
        "<b><i>x</i></b><i>y</i>"
    );
}

#[test]
fn stray_end_tags_are_dropped_with_errors() {
    let result = parse_fragment("</div><p>x</p></span>", FragmentContext::Generic);
    let doc = &result.document;
    let kids = element_children(doc, result.root);
    assert_eq!(kids.len(), 1);
    assert_eq!(doc.tag_name(kids[0]), Some("p"));
    assert_eq!(doc.text_content(kids[0]), "x");
    assert!(
        result.errors.iter().any(|e| e.message.contains("div")),
        "{:?}",
        result.errors
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("span")),
        "{:?}",
        result.errors
    );
}

#[test]
fn stray_p_end_tag_inserts_empty_p_at_fragment_level() {
    // Same recovery rule as documents: a stray </p> inserts an empty <p>.
    let result = parse_fragment("x</p>y", FragmentContext::Generic);
    assert_eq!(result.document.serialize(result.root), "x<p></p>y");
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
}

#[test]
fn document_structure_tokens_are_ignored_in_fragments() {
    let result = parse_fragment(
        "<!DOCTYPE html><html lang=\"en\"><body class=\"x\"><p>y</p></body></html>",
        FragmentContext::Generic,
    );
    let doc = &result.document;
    assert_eq!(doc.serialize(result.root), "<p>y</p>");
    for tag in ["html", "head", "body"] {
        assert_no_tag(doc, result.root, tag);
    }
    assert!(
        result.errors.iter().any(|e| e.message.contains("fragment")),
        "expected fragment-ignore errors, got {:?}",
        result.errors
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("DOCTYPE")),
        "expected doctype error, got {:?}",
        result.errors
    );
}

// ---- table contexts ---------------------------------------------------------

#[test]
fn table_context_implies_tbody_for_bare_row() {
    let result = parse_fragment("<tr><td>x", FragmentContext::Table);
    let doc = &result.document;
    assert_eq!(
        doc.serialize(result.root),
        "<tbody><tr><td>x</td></tr></tbody>"
    );
    let kids = element_children(doc, result.root);
    assert_eq!(kids.len(), 1);
    assert_eq!(
        doc.tag_name(kids[0]),
        Some("tbody"),
        "no scaffold table remains"
    );
    assert_no_tag(doc, result.root, "table");
    assert_no_tag(doc, result.root, "html");
}

#[test]
fn table_context_implies_tbody_and_row_for_bare_cell() {
    assert_eq!(
        serialize_fragment("<td>x", FragmentContext::Table),
        "<tbody><tr><td>x</td></tr></tbody>"
    );
}

#[test]
fn table_body_context_keeps_bare_row() {
    assert_eq!(
        serialize_fragment("<tr><td>x", FragmentContext::TableBody),
        "<tr><td>x</td></tr>"
    );
    // A bare cell in a table-body context implies a row.
    assert_eq!(
        serialize_fragment("<td>x", FragmentContext::from_tag_name("thead")),
        "<tr><td>x</td></tr>"
    );
}

#[test]
fn row_context_keeps_bare_cell() {
    let result = parse_fragment("<td>x<td>y", FragmentContext::TableRow);
    let doc = &result.document;
    assert_eq!(doc.serialize(result.root), "<td>x</td><td>y</td>");
    assert_no_tag(doc, result.root, "table");
    assert_no_tag(doc, result.root, "tbody");
    assert_no_tag(doc, result.root, "tr");
}

#[test]
fn cell_context_parses_flow_content() {
    assert_eq!(
        serialize_fragment("<b>x</b>y", FragmentContext::TableCell),
        "<b>x</b>y"
    );
    assert_eq!(
        serialize_fragment("plain", FragmentContext::from_tag_name("th")),
        "plain"
    );
}

#[test]
fn table_context_foster_parents_misplaced_text() {
    // Non-whitespace text in "in table" is foster-parented before the
    // scaffold table; after splicing, it precedes the implied tbody.
    assert_eq!(
        serialize_fragment("hello<tr><td>x", FragmentContext::Table),
        "hello<tbody><tr><td>x</td></tr></tbody>"
    );
}

// ---- select context ---------------------------------------------------------

#[test]
fn select_context_builds_option_tree_without_select_wrapper() {
    let result = parse_fragment("<option>a<option>b", FragmentContext::Select);
    let doc = &result.document;
    let kids = element_children(doc, result.root);
    assert_eq!(kids.len(), 2, "second <option> closes the first");
    assert_eq!(doc.tag_name(kids[0]), Some("option"));
    assert_eq!(doc.text_content(kids[0]), "a");
    assert_eq!(doc.text_content(kids[1]), "b");
    assert_eq!(
        doc.serialize(result.root),
        "<option>a</option><option>b</option>"
    );
    assert_no_tag(doc, result.root, "select");
}

#[test]
fn select_context_ignores_non_option_tags() {
    let result = parse_fragment("<option><b>one", FragmentContext::Select);
    assert_eq!(
        result.document.serialize(result.root),
        "<option>one</option>"
    );
    assert!(
        result.errors.iter().any(|e| e.message.contains("<b>")),
        "expected in-select ignore error, got {:?}",
        result.errors
    );
}

// ---- RCDATA / RAWTEXT contexts ----------------------------------------------

#[test]
fn title_context_treats_markup_as_text() {
    let result = parse_fragment("<b>bold</b> &amp; plain", FragmentContext::Title);
    let doc = &result.document;
    assert_eq!(
        text_children(doc, result.root),
        vec!["<b>bold</b> & plain".to_string()],
        "RCDATA decodes references but not tags"
    );
    assert_no_tag(doc, result.root, "b");
    assert_no_tag(doc, result.root, "title");
    assert_eq!(
        doc.serialize(result.root),
        "&lt;b&gt;bold&lt;/b&gt; &amp; plain"
    );
}

#[test]
fn textarea_context_is_rcdata_without_leading_lf_stripping() {
    // The context element is not a start-tag token, so unlike a real
    // <textarea> element in a document, a leading LF is kept verbatim.
    let result = parse_fragment("\n<b>x</b>", FragmentContext::Textarea);
    let doc = &result.document;
    assert_eq!(
        text_children(doc, result.root),
        vec!["\n<b>x</b>".to_string()]
    );
    assert_no_tag(doc, result.root, "b");
    assert_no_tag(doc, result.root, "textarea");
}

#[test]
fn script_and_style_contexts_are_rawtext() {
    for context in [FragmentContext::Script, FragmentContext::Style] {
        let result = parse_fragment("if (a < b && c > d) {}", context);
        let doc = &result.document;
        assert_eq!(
            text_children(doc, result.root),
            vec!["if (a < b && c > d) {}".to_string()],
            "context {context:?}"
        );
        assert_eq!(element_children(doc, result.root).len(), 0, "{context:?}");
        assert!(result.errors.is_empty(), "{context:?}: {:?}", result.errors);
    }

    // RAWTEXT does not decode character references.
    let result = parse_fragment("a &amp; b", FragmentContext::Script);
    assert_eq!(
        text_children(&result.document, result.root),
        vec!["a &amp; b".to_string()]
    );
}

#[test]
fn rcdata_and_rawtext_elements_inside_generic_fragment() {
    // The same machinery entered from inside the fragment source.
    let result = parse_fragment(
        "<title>a<b>c</title><script>x<y</script>",
        FragmentContext::Generic,
    );
    let doc = &result.document;
    let kids = element_children(doc, result.root);
    assert_eq!(kids.len(), 2);
    assert_eq!(doc.tag_name(kids[0]), Some("title"));
    assert_eq!(doc.text_content(kids[0]), "a<b>c");
    assert_eq!(doc.tag_name(kids[1]), Some("script"));
    assert_eq!(doc.text_content(kids[1]), "x<y");
}

// ---- context mapping / fallback ---------------------------------------------

#[test]
fn context_names_map_to_supported_contexts() {
    assert_eq!(
        FragmentContext::from_tag_name("table"),
        FragmentContext::Table
    );
    assert_eq!(
        FragmentContext::from_tag_name("tbody"),
        FragmentContext::TableBody
    );
    assert_eq!(
        FragmentContext::from_tag_name("thead"),
        FragmentContext::TableBody
    );
    assert_eq!(
        FragmentContext::from_tag_name("tfoot"),
        FragmentContext::TableBody
    );
    assert_eq!(
        FragmentContext::from_tag_name("tr"),
        FragmentContext::TableRow
    );
    assert_eq!(
        FragmentContext::from_tag_name("td"),
        FragmentContext::TableCell
    );
    assert_eq!(
        FragmentContext::from_tag_name("th"),
        FragmentContext::TableCell
    );
    assert_eq!(
        FragmentContext::from_tag_name("select"),
        FragmentContext::Select
    );
    assert_eq!(
        FragmentContext::from_tag_name("title"),
        FragmentContext::Title
    );
    assert_eq!(
        FragmentContext::from_tag_name("textarea"),
        FragmentContext::Textarea
    );
    assert_eq!(
        FragmentContext::from_tag_name("script"),
        FragmentContext::Script
    );
    assert_eq!(
        FragmentContext::from_tag_name("style"),
        FragmentContext::Style
    );
    // Case-insensitive and trimmed.
    assert_eq!(
        FragmentContext::from_tag_name(" TR "),
        FragmentContext::TableRow
    );
    assert_eq!(
        FragmentContext::from_tag_name("Table"),
        FragmentContext::Table
    );
    assert_eq!(FragmentContext::default(), FragmentContext::Generic);
    assert_eq!(FragmentContext::TableRow.tag_name(), "tr");
    assert_eq!(FragmentContext::Generic.tag_name(), "body");
}

#[test]
fn unsupported_contexts_fall_back_to_generic() {
    // Template is explicitly out of scope, so it (like any unsupported or
    // unknown name) resolves to the generic in-body context and its content
    // is parsed as ordinary flow content.
    for name in ["template", "html", "head", "frameset", "unknowntag", ""] {
        assert_eq!(
            FragmentContext::from_tag_name(name),
            FragmentContext::Generic,
            "{name:?}"
        );
    }
    let via_fallback =
        serialize_fragment("<p>x<b>y</b>", FragmentContext::from_tag_name("template"));
    let via_generic = serialize_fragment("<p>x<b>y</b>", FragmentContext::Generic);
    assert_eq!(via_fallback, via_generic);
    assert_eq!(via_fallback, "<p>x<b>y</b></p>");
}

// ---- serialization fixed point ----------------------------------------------

#[test]
fn fragment_serialization_reaches_fixed_point() {
    let cases: &[(&str, FragmentContext)] = &[
        ("<p>one<p>two", FragmentContext::Generic),
        ("<ul><li>a<li>b</ul>", FragmentContext::Generic),
        ("<b><i>x</b>y</i>", FragmentContext::Generic),
        ("plain &amp; text", FragmentContext::Generic),
        ("<tr><td>x", FragmentContext::Table),
        ("<td>x", FragmentContext::TableRow),
        ("<td>x", FragmentContext::TableBody),
        ("<option>a<option>b", FragmentContext::Select),
        // RCDATA round-trips because references decode on reparse.
        ("<b>x</b>", FragmentContext::Title),
    ];
    for &(input, context) in cases {
        let first = serialize_fragment(input, context);
        let second = serialize_fragment(&first, context);
        assert_eq!(
            first, second,
            "not a fixed point for {input:?} in {context:?}"
        );
    }
}
