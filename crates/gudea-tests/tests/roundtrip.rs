//! Serialization fixed-point tests.
//!
//! For every fixture and a set of inline snippets the test asserts that one
//! parse/serialize round reaches a fixed point:
//!
//! ```text
//! s1 = serialize(parse(s));  s2 = serialize(parse(s1));  assert_eq!(s1, s2)
//! ```
//!
//! Snippets stay inside the documented subset (implied end tags, nearest-match
//! end-tag closing, raw text / RCDATA, void elements, character references).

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

fn serialize_parse(source: &str) -> String {
    let result = parse(source);
    let doc = result.document;
    let root = doc.root();
    doc.serialize(root)
}

#[test]
fn fixtures_are_serialization_fixed_points() {
    for (name, source) in FIXTURES {
        let s1 = serialize_parse(source);
        let s2 = serialize_parse(&s1);
        assert_eq!(s1, s2, "fixture {name} is not a serialization fixed point");
    }
}

#[test]
fn inline_snippets_are_serialization_fixed_points() {
    let snippets: &[&str] = &[
        // Empty input produces an empty document.
        "",
        // Plain text with implied html/body.
        "hello",
        // A full explicit document.
        "<!DOCTYPE html><html><head><title>T</title></head><body><p>x</p></body></html>",
        // Implied end tag: <div> closes <p>; <p> closes <p>.
        "<p>a<div>b</div><p>c",
        // Implied end tag: <li> closes <li>.
        "<ul><li>one<li>two</ul>",
        // Crossing close tags: simple stack truncation (documented
        // simplification; the adoption agency algorithm is not implemented).
        "<b><i>x</b>y</i>",
        // Table implied end tags: <td> closes <td>, <tr> closes <tr>.
        "<table><tr><td>a<td>b<tr><td>c</table>",
        // Self-closing slash on a non-void element: plain start tag.
        "<div/>x</div>",
        // Character references in ordinary text (named + numeric + nbsp).
        "a &amp; b &#65; &nbsp; c",
        // RCDATA decoding and one-level escaping round trip.
        "<textarea>&lt;b&gt; &amp;amp;</textarea>",
        // RAWTEXT stays literal, including stray-looking markup.
        "<script>if (a<b && c>d) {}</script>",
        // Comment before <html> attaches to the document node.
        "<!-- c --><p>x</p>",
        // Duplicate doctype: the second is dropped.
        "<!DOCTYPE html><!DOCTYPE html><p>x</p>",
    ];
    for (i, snippet) in snippets.iter().enumerate() {
        let s1 = serialize_parse(snippet);
        let s2 = serialize_parse(&s1);
        assert_eq!(s1, s2, "snippet #{i} ({snippet:?}) is not a fixed point");
    }
}
