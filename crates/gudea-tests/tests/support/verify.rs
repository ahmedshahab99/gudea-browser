//! Engine-side checks for one extracted conformance scenario.
//!
//! Hard checks (a mismatch fails the suite unless allowlisted):
//!   1. `serialize(parse(input))` equals the expected serialization
//!      (the corpus' fixed point), after whitespace normalization.
//!   2. Fixed-point stability: re-parsing the serialization and
//!      serializing again yields the same string.
//!
//! Soft check (advisory, honestly labelled PARTIAL): "Expected DOM outline"
//! blocks are verified with a line-based, approximate extractor — tag-name
//! order and quoted text are compared against the parsed document. Outline
//! findings are printed as WARN lines and counted separately; they never
//! silently pass or fail because the extractor is approximate.

use gudea_dom::{Document, NodeData};
use gudea_html::parse;

use super::extract::norm_text;

/// Parses `html` and serializes the document root.
pub fn serialize_input(html: &str) -> String {
    let result = parse(html);
    let doc = result.document;
    let root = doc.root();
    doc.serialize(root)
}

/// Hard check 1 + 2. Returns `Err(reason)` describing the first failure.
pub fn check_serialization(input: &str, expected: &str) -> Result<(), String> {
    let actual = norm_text(&serialize_input(input));
    let want = norm_text(expected);
    if actual != want {
        return Err(format!(
            "serialization differs from the expected fixed point\n    input:    {input:?}\n    expected: {want:?}\n    actual:   {actual:?}"
        ));
    }
    let again = norm_text(&serialize_input(&actual));
    if again != actual {
        return Err(format!(
            "serialization is not a fixed point: parse(serialize) serialized again differs\n    serialized: {actual:?}\n    again:      {again:?}"
        ));
    }
    Ok(())
}

/// One node of a parsed "Expected DOM outline" block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutlineKind {
    Document,
    Doctype(String),
    Element(String),
    Text(String),
    Comment(String),
    Other(String),
}

/// A parsed outline line: tree depth plus node kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub depth: usize,
    pub kind: OutlineKind,
}

/// Parses an outline block into nodes. `complete` is false when any non-empty
/// line did not match the line grammar (then verification is approximate).
///
/// Grammar per line (indentation and `-`/`*`/`+` bullets denote depth):
/// `#document`, `#doctype name`, `#text "..."`, `#comment "..."`,
/// `#cdata ...`, or a tag name optionally followed by quoted text.
pub fn parse_outline(text: &str) -> (Vec<OutlineNode>, bool) {
    let mut nodes = Vec::new();
    let mut complete = true;
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let indent = raw.chars().take_while(|c| c.is_whitespace()).count();
        let mut rest = raw.trim_start();
        if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
            rest = rest[2..].trim_start();
        }
        let lower = rest.to_ascii_lowercase();
        let kind = if lower.starts_with("#document") || lower == "document" {
            Some(OutlineKind::Document)
        } else if lower.starts_with("#doctype") || lower.starts_with("doctype") {
            Some(OutlineKind::Doctype(after_word(rest)))
        } else if lower.starts_with("#text") {
            Some(OutlineKind::Text(unquote(&after_word(rest))))
        } else if lower.starts_with("#comment") {
            Some(OutlineKind::Comment(unquote(&after_word(rest))))
        } else if lower.starts_with("#cdata") {
            Some(OutlineKind::Other(after_word(rest)))
        } else {
            let word: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
                .collect();
            if word.is_empty() {
                None
            } else {
                Some(OutlineKind::Element(word.to_ascii_lowercase()))
            }
        };
        match kind {
            Some(k) => nodes.push(OutlineNode { depth: indent, kind: k }),
            None => complete = false,
        }
    }
    (nodes, complete)
}

fn after_word(s: &str) -> String {
    match s.find(char::is_whitespace) {
        Some(i) => s[i..].trim().to_string(),
        None => String::new(),
    }
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    let bytes = t.as_bytes();
    if t.len() >= 2
        && ((bytes[0] == b'"' && bytes[t.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[t.len() - 1] == b'\''))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

/// Collects the actual document outline (pre-order element tag names).
pub fn actual_tag_sequence(doc: &Document) -> Vec<String> {
    let mut tags = Vec::new();
    for id in doc.walk(doc.root()) {
        if let Some(NodeData::Element { tag_name, .. }) = doc.data(id) {
            tags.push(tag_name.to_ascii_lowercase());
        }
    }
    tags
}

/// Advisory outline verification: expected element tags must appear in the
/// actual document outline in order (subsequence), and quoted text found in
/// the outline must occur in the serialized output. Returns warning strings
/// (empty when nothing suspicious); `partial` reflects extractor fidelity.
pub fn check_outline(outline_text: &str, serialized: &str) -> (Vec<String>, bool) {
    let (nodes, complete) = parse_outline(outline_text);
    let doc = parse(serialized).document;
    let actual = actual_tag_sequence(&doc);
    let mut warnings = Vec::new();

    let expected_tags: Vec<String> = nodes
        .iter()
        .filter_map(|n| match &n.kind {
            OutlineKind::Element(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    if !is_subsequence(&expected_tags, &actual) {
        warnings.push(format!(
            "outline tag order mismatch (PARTIAL check): expected {:?}, document has {:?}",
            expected_tags, actual
        ));
    }
    for n in &nodes {
        if let OutlineKind::Text(t) = &n.kind {
            if !t.is_empty() && !serialized.contains(t.as_str()) {
                warnings.push(format!(
                    "outline text {t:?} not found in serialized output (PARTIAL check)"
                ));
            }
        }
    }
    (warnings, !complete)
}

fn is_subsequence(needle: &[String], haystack: &[String]) -> bool {
    let mut it = haystack.iter();
    needle
        .iter()
        .all(|n| it.any(|h| h == n))
}
