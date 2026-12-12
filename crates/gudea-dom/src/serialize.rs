//! HTML serialization of DOM subtrees.
//!
//! Implements the HTML fragment serialization algorithm for the DOM subset
//! supported by this crate: elements (including HTML void elements),
//! attributes, text, comments, and doctypes. Foreign (SVG/MathML) elements
//! keep their case-adjusted tag and attribute names verbatim and use the
//! self-closing form when they have no children.

use crate::node::{NodeData, NodeId};
use crate::Document;

/// HTML void elements: no closing tag, no children in a serialized tree.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose text content is emitted verbatim (RAWTEXT).
const RAW_TEXT_ELEMENTS: &[&str] = &[
    "style",
    "script",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
];

fn is_void(tag: &str) -> bool {
    VOID_ELEMENTS.iter().any(|v| v.eq_ignore_ascii_case(tag))
}

fn is_raw_text(tag: &str) -> bool {
    RAW_TEXT_ELEMENTS
        .iter()
        .any(|v| v.eq_ignore_ascii_case(tag))
}

fn is_newline_sensitive(tag: &str) -> bool {
    matches!(tag, "pre" | "textarea" | "listing")
}

fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{00A0}' => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_attribute(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\u{00A0}' => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
    }
    out
}

/// Serializes one node (and its subtree) into `out`.
///
/// `parent_tag` is the tag name of the parent element, used to decide whether
/// text is escaped. `pretty` selects the indented debug rendering.
pub(crate) fn serialize_node(
    doc: &Document,
    id: NodeId,
    out: &mut String,
    parent_tag: Option<&str>,
    pretty: bool,
    depth: usize,
) {
    match doc.data(id) {
        None => {}
        Some(NodeData::Document) => {
            for (i, &child) in doc.children(id).iter().enumerate() {
                if pretty && i > 0 {
                    out.push('\n');
                }
                serialize_node(doc, child, out, None, pretty, depth);
            }
        }
        Some(NodeData::DocumentFragment) => {
            // A detached fragment container serializes as its children (it
            // has no markup of its own).
            for &child in doc.children(id) {
                serialize_node(doc, child, out, None, pretty, depth);
            }
        }
        Some(NodeData::Doctype {
            name,
            public_id,
            system_id,
        }) => {
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            if !public_id.is_empty() {
                out.push_str(" PUBLIC \"");
                out.push_str(public_id);
                out.push('"');
                if !system_id.is_empty() {
                    out.push_str(" \"");
                    out.push_str(system_id);
                    out.push('"');
                }
            } else if !system_id.is_empty() {
                out.push_str(" SYSTEM \"");
                out.push_str(system_id);
                out.push('"');
            }
            out.push('>');
        }
        Some(NodeData::Comment(data)) => {
            indent(out, pretty, depth);
            out.push_str("<!--");
            out.push_str(data);
            out.push_str("-->");
        }
        Some(NodeData::Text(data)) => {
            if parent_tag.map(is_raw_text).unwrap_or(false) {
                out.push_str(data);
            } else {
                if pretty && data.trim().is_empty() {
                    // Whitespace-only formatting noise is dropped in the
                    // debug rendering.
                    return;
                }
                indent(out, pretty, depth);
                out.push_str(&escape_text(data));
            }
        }
        Some(NodeData::Element {
            tag_name,
            attributes,
            namespace,
        }) => {
            let foreign = namespace.is_foreign();
            indent(out, pretty, depth);
            out.push('<');
            out.push_str(tag_name);
            for attr in attributes {
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escape_attribute(&attr.value));
                out.push('"');
            }
            // HTML fragment serialization: for a template element the
            // children to serialize are the children of its template
            // contents (the content document fragment), not the element's
            // own children (a template element has none).
            let own_children = doc.children(id);
            let children = match doc.template_contents_of(id) {
                Some(contents) => doc.children(contents),
                None => own_children,
            };
            // HTML fragment serialization: a foreign (SVG/MathML) element
            // with no children is emitted with a self-closing solidus. Tag
            // and attribute names are written verbatim: the parser already
            // applied the SVG/MathML case-adjustment tables when it created
            // the node, so no lowercasing happens here.
            if foreign && children.is_empty() {
                out.push_str("/>");
                return;
            }
            out.push('>');
            if is_void(tag_name) {
                return;
            }
            // HTML fragment serialization: a `pre`, `textarea` or `listing`
            // whose first child text node starts with LF gets one extra LF.
            // Together with the tree builder's "ignore a leading LF" rule
            // this makes form documents reach a serialization fixed point.
            if is_newline_sensitive(tag_name)
                && children
                    .first()
                    .and_then(|&child| doc.text_data(child))
                    .is_some_and(|data| data.starts_with('\n'))
            {
                out.push('\n');
            }
            // A single text child stays inline: `<li>one</li>`.
            if let [only] = children {
                if matches!(doc.data(*only), Some(NodeData::Text(_))) {
                    serialize_node(doc, *only, out, Some(tag_name), false, depth + 1);
                    out.push_str("</");
                    out.push_str(tag_name);
                    out.push('>');
                    return;
                }
            }
            for &child in children {
                if pretty {
                    out.push('\n');
                }
                serialize_node(doc, child, out, Some(tag_name), pretty, depth + 1);
            }
            if pretty && !doc.children(id).is_empty() {
                out.push('\n');
                indent(out, true, depth);
            }
            out.push_str("</");
            out.push_str(tag_name);
            out.push('>');
        }
    }
}

fn indent(out: &mut String, pretty: bool, depth: usize) {
    if pretty {
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;

    #[test]
    fn serializes_nested_elements_and_text() {
        let mut doc = Document::new();
        let root = doc.root();
        let body = doc.create_element("body");
        let p = doc.create_element("p");
        doc.append_child(root, body).unwrap();
        doc.append_child(body, p).unwrap();
        doc.append_text(p, "Hi").unwrap();
        assert_eq!(doc.serialize(root), "<body><p>Hi</p></body>");
    }

    #[test]
    fn serializes_doctype_and_comments() {
        let mut doc = Document::new();
        let root = doc.root();
        let dt = doc.create_doctype("html", "", "");
        let comment = doc.create_comment("note");
        doc.append_child(root, dt).unwrap();
        doc.append_child(root, comment).unwrap();
        assert_eq!(doc.serialize(root), "<!DOCTYPE html><!--note-->");
    }

    #[test]
    fn serializes_public_and_system_doctype() {
        let mut doc = Document::new();
        let root = doc.root();
        let dt = doc.create_doctype(
            "html",
            "-//W3C//DTD HTML 4.01//EN",
            "http://www.w3.org/TR/html4/strict.dtd",
        );
        doc.append_child(root, dt).unwrap();
        assert_eq!(
            doc.serialize(root),
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">"
        );
    }

    #[test]
    fn void_elements_have_no_closing_tag() {
        let mut doc = Document::new();
        let root = doc.root();
        let br = doc.create_element("br");
        let img = doc.create_element("img");
        doc.append_child(root, br).unwrap();
        doc.append_child(root, img).unwrap();
        doc.set_attribute(img, "src", "a.png").unwrap();
        assert_eq!(doc.serialize(root), "<br><img src=\"a.png\">");
    }

    #[test]
    fn escapes_text_and_attributes() {
        let mut doc = Document::new();
        let root = doc.root();
        let el = doc.create_element("div");
        doc.append_child(root, el).unwrap();
        doc.set_attribute(el, "title", "a \"quote\" & <tag>")
            .unwrap();
        doc.append_text(el, "1 < 2 & 3 > 2\u{00A0}").unwrap();
        // Per the HTML fragment serialization algorithm, attribute values
        // escape `&`, `"` and nbsp only; `<` and `>` stay literal (matching
        // what browsers produce for `outerHTML`).
        assert_eq!(
            doc.serialize(root),
            "<div title=\"a &quot;quote&quot; &amp; <tag>\">1 &lt; 2 &amp; 3 &gt; 2&nbsp;</div>"
        );
    }

    #[test]
    fn raw_text_elements_are_not_escaped() {
        let mut doc = Document::new();
        let root = doc.root();
        let script = doc.create_element("script");
        doc.append_child(root, script).unwrap();
        doc.append_text(script, "if (a < b && c > d) {}").unwrap();
        assert_eq!(
            doc.serialize(root),
            "<script>if (a < b && c > d) {}</script>"
        );
    }

    #[test]
    fn pretty_printing_indents_elements() {
        let mut doc = Document::new();
        let root = doc.root();
        let ul = doc.create_element("ul");
        let li = doc.create_element("li");
        doc.append_child(root, ul).unwrap();
        doc.append_child(ul, li).unwrap();
        doc.append_text(li, "one").unwrap();
        let out = doc.serialize_pretty(root);
        assert!(out.contains("<ul>"));
        assert!(out.contains("\n  <li>one</li>"));
        assert!(out.contains("</ul>"));
    }

    #[test]
    fn serialization_is_stable() {
        let mut doc = Document::new();
        let root = doc.root();
        let div = doc.create_element("div");
        doc.append_child(root, div).unwrap();
        doc.set_attribute(div, "class", "x").unwrap();
        doc.append_text(div, "t").unwrap();
        let first = doc.serialize(root);
        let second = doc.serialize(root);
        assert_eq!(first, second);
        assert_eq!(first, "<div class=\"x\">t</div>");
    }
}
