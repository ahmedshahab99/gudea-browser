//! Engine-side checks for one extracted conformance scenario.
//!
//! All four oracle columns of the corpus are executed against the real engine:
//!
//! 1. **Token stream** — the corpus' `Expected token stream summary` lines are
//!    parsed into typed tokens and compared with the exact stream the tree
//!    builder consumed (`gudea_html::parse_traced`). This includes the
//!    RAWTEXT/RCDATA mode switches, so script/style content is one
//!    `Character` token followed by its `EndTag`.
//! 2. **DOM outline** — the indented outline is parsed into a typed tree
//!    (document / doctype / element + attributes / text / comment with exact
//!    depth) and compared with the parsed document node-for-node.
//! 3. **Serialization + fixed point** — `serialize(parse(input))` must equal
//!    the corpus' fixed point, and re-parsing/serializing must be stable.
//! 4. **Parse errors** — the free-form `Expected parse errors` prose is
//!    reduced to a category multiset + count and compared with the engine's
//!    recoverable errors (tree-construction errors, plus tokenizer errors for
//!    scenarios that describe tokenizer recovery). Free-form text that cannot
//!    be classified is reported as an explicit PARTIAL note, never silently
//!    ignored.

use gudea_dom::{Document, NodeData, NodeId};
use gudea_html::{parse, parse_traced, Token};

use super::extract::norm_text;

/// Parses `html` and serializes the document root.
pub fn serialize_input(html: &str) -> String {
    let result = parse(html);
    let doc = result.document;
    let root = doc.root();
    doc.serialize(root)
}

/// Serialization equality + fixed-point stability.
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

// ---------------------------------------------------------------------------
// Oracle notation helpers
// ---------------------------------------------------------------------------

/// Decodes the corpus' escape notation: `\"`, `\\`, `\n`, `\r`, `\t` and
/// `\uXXXX` (e.g. `\u00A0` for U+00A0). Unknown escapes are kept verbatim.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => {
                        out.push_str("\\u");
                        out.push_str(&hex);
                    }
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Removes enclosing double quotes and decodes escapes. Bare text is returned
/// with escapes decoded as well.
fn unquote(text: &str) -> String {
    let t = text.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        unescape(&t[1..t.len() - 1])
    } else {
        unescape(t)
    }
}

/// Extracts all double-quoted substrings (their contents unescaped), keeping
/// embedded spaces. Used for `PUBLIC "..."` / `SYSTEM "..."` doctype parts.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut raw = String::new();
        let mut escaped = false;
        for n in chars.by_ref() {
            if escaped {
                raw.push('\\');
                raw.push(n);
                escaped = false;
            } else if n == '\\' {
                escaped = true;
            } else if n == '"' {
                break;
            } else {
                raw.push(n);
            }
        }
        out.push(unescape(&raw));
    }
    out
}

/// Parses `name="value"` / `name=value` attributes. `bracketed` allows commas
/// as separators (the corpus' `[a="1", b="2"]` notation). A trailing
/// `(self-closing flag set)` / `(self-closing)` annotation sets the flag.
pub fn parse_attributes(rest: &str, bracketed: bool) -> (Vec<(String, String)>, bool) {
    let mut s = rest.trim().to_string();
    let mut self_closing = false;
    for annotation in ["(self-closing flag set)", "(self-closing)"] {
        if s.ends_with(annotation) {
            self_closing = true;
            s.truncate(s.len() - annotation.len());
            s = s.trim_end().to_string();
        }
    }
    if bracketed && s.starts_with('[') && s.ends_with(']') {
        s = s[1..s.len() - 1].to_string();
    }
    let mut attrs = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some((_, c)) = chars.peek().copied() {
        if c.is_whitespace() || c == ',' {
            chars.next();
            continue;
        }
        let mut name = String::new();
        while let Some((_, c)) = chars.peek().copied() {
            if c.is_whitespace() || c == ',' || c == '=' || c == ']' {
                break;
            }
            name.push(c);
            chars.next();
        }
        if name.is_empty() {
            chars.next();
            continue;
        }
        let mut value = String::new();
        let mut has_value = false;
        while matches!(chars.peek().map(|(_, c)| *c), Some(' ') | Some('\t')) {
            chars.next();
        }
        if matches!(chars.peek().map(|(_, c)| *c), Some('=')) {
            chars.next();
            has_value = true;
            while matches!(chars.peek().map(|(_, c)| *c), Some(' ') | Some('\t')) {
                chars.next();
            }
            if matches!(chars.peek().map(|(_, c)| *c), Some('"')) {
                chars.next();
                let mut raw = String::new();
                let mut escaped = false;
                for (_, c) in chars.by_ref() {
                    if escaped {
                        raw.push('\\');
                        raw.push(c);
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    } else {
                        raw.push(c);
                    }
                }
                value = unescape(&raw);
            } else {
                let mut raw = String::new();
                while let Some((_, c)) = chars.peek().copied() {
                    if c.is_whitespace() || c == ',' || c == ']' {
                        break;
                    }
                    raw.push(c);
                    chars.next();
                }
                value = unescape(&raw);
            }
        }
        let _ = has_value;
        attrs.push((name.to_ascii_lowercase(), value));
    }
    (attrs, self_closing)
}

// ---------------------------------------------------------------------------
// 1. Token stream
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedToken {
    Doctype {
        name: String,
        public: String,
        system: String,
    },
    StartTag {
        name: String,
        /// Empty when the corpus summary omitted attributes (several files
        /// state that attributes live in the outline/serialization instead).
        attrs: Vec<(String, String)>,
        /// `None` when the corpus summary did not annotate the self-closing
        /// flag; only an explicit annotation is checked.
        self_closing: Option<bool>,
    },
    EndTag {
        name: String,
    },
    Comment(String),
    Character(String),
}

/// Parses the corpus' token notation. Tolerates quoted or bare doctype names,
/// bracketed or inline attributes, and annotations such as
/// `(stray, dropped)` on end tags.
pub fn parse_expected_tokens(text: &str) -> Result<Vec<ExpectedToken>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (kind, rest) = match line.split_once(char::is_whitespace) {
            Some((k, r)) => (k, r.trim()),
            None => (line, ""),
        };
        let token = match kind {
            "Doctype" => {
                if let Some(after_quote) = rest.strip_prefix('"') {
                    // `"html" PUBLIC "pub" "sys"` — the keyword-and-quote
                    // notation used by c39.
                    let end = after_quote
                        .find('"')
                        .map(|i| i + 2) // +1 for the skipped opening quote, +1 for the closing one
                        .unwrap_or(rest.len());
                    let name = unquote(&rest[..end]);
                    let tail = rest[end..].trim();
                    let quoted = quoted_strings(tail);
                    let is_public = tail.to_ascii_uppercase().starts_with("PUBLIC");
                    ExpectedToken::Doctype {
                        name: name.to_ascii_lowercase(),
                        public: if is_public {
                            quoted.first().cloned().unwrap_or_default()
                        } else {
                            String::new()
                        },
                        system: if is_public {
                            quoted.get(1).cloned().unwrap_or_default()
                        } else {
                            quoted.first().cloned().unwrap_or_default()
                        },
                    }
                } else if rest.starts_with("name=")
                    || rest.contains(" PUBLIC ")
                    || rest.contains(" SYSTEM ")
                {
                    let (attrs, _) = parse_attributes(rest, false);
                    let get = |name: &str| -> String {
                        attrs
                            .iter()
                            .find(|(n, _)| n == name)
                            .map(|(_, v)| v.clone())
                            .unwrap_or_default()
                    };
                    ExpectedToken::Doctype {
                        name: get("name").to_ascii_lowercase(),
                        public: get("public"),
                        system: get("system"),
                    }
                } else {
                    ExpectedToken::Doctype {
                        name: unquote(rest).to_ascii_lowercase(),
                        public: String::new(),
                        system: String::new(),
                    }
                }
            }
            "StartTag" => {
                let (name, tail) = match rest.split_once(char::is_whitespace) {
                    Some((n, t)) => (n, t),
                    None => (rest, ""),
                };
                let (attrs, self_closing) =
                    parse_attributes(tail, tail.trim_start().starts_with('['));
                let annotated =
                    tail.contains("(self-closing") || tail.contains("self-closing flag set");
                ExpectedToken::StartTag {
                    name: name.to_ascii_lowercase(),
                    attrs,
                    self_closing: if annotated { Some(self_closing) } else { None },
                }
            }
            "EndTag" => {
                let name = rest.split_whitespace().next().unwrap_or("");
                ExpectedToken::EndTag {
                    name: unquote(name).to_ascii_lowercase(),
                }
            }
            "Comment" => ExpectedToken::Comment(unquote(rest)),
            "Character" => ExpectedToken::Character(unquote(rest)),
            other => {
                return Err(format!(
                    "token line {} has unknown kind {other:?}: {line:?}",
                    i + 1
                ))
            }
        };
        out.push(token);
    }
    Ok(out)
}

/// Converts the engine's traced token stream to the same notation-neutral
/// representation (the final `EndOfFile` is not part of a corpus summary).
pub fn actual_tokens(input: &str) -> Vec<ExpectedToken> {
    parse_traced(input)
        .tokens
        .into_iter()
        .filter_map(|token| match token {
            Token::Doctype {
                name,
                public_id,
                system_id,
                ..
            } => Some(ExpectedToken::Doctype {
                name: name.unwrap_or_default().to_ascii_lowercase(),
                public: public_id.unwrap_or_default(),
                system: system_id.unwrap_or_default(),
            }),
            Token::StartTag {
                name,
                attributes,
                self_closing,
            } => Some(ExpectedToken::StartTag {
                name: name.to_ascii_lowercase(),
                attrs: attributes
                    .into_iter()
                    .map(|a| (a.name.to_ascii_lowercase(), a.value))
                    .collect(),
                self_closing: Some(self_closing),
            }),
            Token::EndTag { name } => Some(ExpectedToken::EndTag {
                name: name.to_ascii_lowercase(),
            }),
            Token::Comment(data) => Some(ExpectedToken::Comment(data)),
            Token::Character(data) => Some(ExpectedToken::Character(data)),
            Token::EndOfFile => None,
        })
        .collect()
}

/// Compares one oracle token with the engine's token. Attributes and the
/// self-closing flag are checked only when the corpus explicitly supplied them
/// (several summaries deliberately omit both and carry them in the DOM
/// outline / serialization instead).
fn tokens_match(expected: &ExpectedToken, actual: &ExpectedToken) -> bool {
    match (expected, actual) {
        (
            ExpectedToken::Doctype {
                name,
                public,
                system,
            },
            ExpectedToken::Doctype {
                name: an,
                public: ap,
                system: asys,
            },
        ) => {
            name == an
                && (public.is_empty() || public == ap)
                && (system.is_empty() || system == asys)
        }
        (
            ExpectedToken::StartTag {
                name,
                attrs,
                self_closing,
            },
            ExpectedToken::StartTag {
                name: an,
                attrs: aa,
                self_closing: asc,
            },
        ) => {
            name == an
                && (attrs.is_empty() || attrs == aa)
                && self_closing.is_none_or(|sc| Some(sc) == *asc)
        }
        (e, a) => e == a,
    }
}

/// Hard check of the token-stream oracle.
pub fn check_tokens(input: &str, expected_text: &str) -> Result<(), String> {
    let expected = parse_expected_tokens(expected_text)?;
    let actual = actual_tokens(input);
    for i in 0..expected.len().max(actual.len()) {
        match (expected.get(i), actual.get(i)) {
            (Some(e), Some(a)) if tokens_match(e, a) => {}
            (Some(e), Some(a)) => {
                return Err(format!(
                    "token stream differs at token {} ({} expected tokens, {} actual)\n    expected: {e:?}\n    actual:   {a:?}",
                    i + 1,
                    expected.len(),
                    actual.len()
                ));
            }
            (Some(e), None) => {
                return Err(format!(
                    "token stream is missing token {} ({} expected, {} actual): {e:?}\n    actual tail: {:?}",
                    i + 1,
                    expected.len(),
                    actual.len(),
                    &actual[i.min(actual.len())..]
                ));
            }
            (None, Some(a)) => {
                return Err(format!(
                    "token stream has an unexpected extra token {} ({} expected, {} actual): {a:?}",
                    i + 1,
                    expected.len(),
                    actual.len()
                ));
            }
            (None, None) => break,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. DOM outline (exact)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutlineKind {
    Document,
    Doctype {
        name: String,
        public: String,
        system: String,
    },
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
    },
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub depth: usize,
    pub kind: OutlineKind,
}

fn parse_doctype_outline(text: &str) -> OutlineKind {
    let inner = text
        .trim()
        .trim_start_matches("<!DOCTYPE")
        .trim()
        .trim_end_matches('>')
        .trim();
    let (attrs, _) = parse_attributes(inner, false);
    let get = |name: &str| -> String {
        attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    if inner.contains('=') {
        OutlineKind::Doctype {
            name: get("name").to_ascii_lowercase(),
            public: get("public"),
            system: get("system"),
        }
    } else if let Some(after_quote) = inner.strip_prefix('"') {
        let end = after_quote.find('"').map(|i| i + 2).unwrap_or(inner.len());
        let quoted = quoted_strings(&inner[end..]);
        OutlineKind::Doctype {
            name: unquote(&inner[..end]).to_ascii_lowercase(),
            public: quoted.first().cloned().unwrap_or_default(),
            system: quoted.get(1).cloned().unwrap_or_default(),
        }
    } else {
        let (name, tail) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
        let quoted = quoted_strings(tail);
        let is_public = tail.to_ascii_uppercase().starts_with("PUBLIC");
        OutlineKind::Doctype {
            name: name.to_ascii_lowercase(),
            public: if is_public {
                quoted.first().cloned().unwrap_or_default()
            } else {
                String::new()
            },
            system: if is_public {
                quoted.get(1).cloned().unwrap_or_default()
            } else {
                quoted.first().cloned().unwrap_or_default()
            },
        }
    }
}

/// Parses an indented DOM outline. Attributes may appear inline after the tag
/// or on their own line one level deeper (the c19 notation).
pub fn parse_outline_exact(text: &str) -> Vec<OutlineNode> {
    let mut nodes: Vec<OutlineNode> = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let indent = raw.chars().take_while(|c| c.is_whitespace()).count();
        let depth = indent / 2;
        let mut t = raw.trim();
        if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
            t = t[2..].trim_start();
        }
        let kind = if t == "#document" || t.eq_ignore_ascii_case("document") {
            OutlineKind::Document
        } else if t.to_ascii_uppercase().starts_with("<!DOCTYPE") {
            parse_doctype_outline(t)
        } else if t.starts_with("<!--") {
            let inner = t.trim_start_matches("<!--").trim_end_matches("-->");
            OutlineKind::Comment(unescape(inner))
        } else if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
            OutlineKind::Text(unescape(&t[1..t.len() - 1]))
        } else {
            let eq = t.find('=');
            let attr_only = eq.is_some()
                && !t[..eq.unwrap()].contains(char::is_whitespace)
                && nodes
                    .last()
                    .map(|n| n.depth + 1 == depth && matches!(n.kind, OutlineKind::Element { .. }))
                    .unwrap_or(false);
            if attr_only {
                let (attrs, _) = parse_attributes(t, false);
                if let Some(OutlineNode {
                    kind: OutlineKind::Element { attrs: dst, .. },
                    ..
                }) = nodes.last_mut()
                {
                    dst.extend(attrs);
                    continue;
                }
            }
            let (name, tail) = match t.split_once(char::is_whitespace) {
                Some((n, rest)) => (n, rest),
                None => (t, ""),
            };
            OutlineKind::Element {
                tag: name.to_ascii_lowercase(),
                attrs: parse_attributes(tail, tail.trim_start().starts_with('[')).0,
            }
        };
        nodes.push(OutlineNode { depth, kind });
    }
    nodes
}

/// The actual document outline, in the same typed notation.
pub fn actual_outline(doc: &Document) -> Vec<OutlineNode> {
    fn walk(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<OutlineNode>) {
        let kind = match doc.data(id) {
            Some(NodeData::Document) => OutlineKind::Document,
            Some(NodeData::Doctype {
                name,
                public_id,
                system_id,
            }) => OutlineKind::Doctype {
                name: name.clone(),
                public: public_id.clone(),
                system: system_id.clone(),
            },
            Some(NodeData::Element {
                tag_name,
                attributes,
                ..
            }) => OutlineKind::Element {
                tag: tag_name.to_ascii_lowercase(),
                attrs: attributes
                    .iter()
                    .map(|a| (a.name.to_ascii_lowercase(), a.value.clone()))
                    .collect(),
            },
            Some(NodeData::Text(text)) => OutlineKind::Text(text.clone()),
            Some(NodeData::Comment(data)) => OutlineKind::Comment(data.clone()),
            Some(NodeData::DocumentFragment) => {
                // A fragment container is transparent: outline its children.
                for &child in doc.children(id) {
                    walk(doc, child, depth, out);
                }
                return;
            }
            None => return,
        };
        out.push(OutlineNode { depth, kind });
        for &child in doc.children(id) {
            walk(doc, child, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(doc, doc.root(), 0, &mut out);
    out
}

/// Hard check of the DOM outline oracle against the parsed document (built
/// from the scenario's Input, not from its serialization).
pub fn check_outline(input: &str, outline_text: &str) -> Result<(), String> {
    let expected = parse_outline_exact(outline_text);
    let doc = parse(input).document;
    let actual = actual_outline(&doc);
    for i in 0..expected.len().max(actual.len()) {
        match (expected.get(i), actual.get(i)) {
            (Some(e), Some(a)) if e == a => {}
            (Some(e), Some(a)) => {
                return Err(format!(
                    "DOM outline differs at node {} ({} expected nodes, {} actual)\n    expected: depth {} {e:?}\n    actual:   depth {} {a:?}",
                    i + 1,
                    expected.len(),
                    actual.len(),
                    e.depth,
                    a.depth
                ));
            }
            (Some(e), None) => {
                return Err(format!(
                    "DOM outline is missing node {} ({} expected, {} actual): depth {} {e:?}",
                    i + 1,
                    expected.len(),
                    actual.len(),
                    e.depth
                ));
            }
            (None, Some(a)) => {
                return Err(format!(
                    "DOM outline has an unexpected extra node {} ({} expected, {} actual): depth {} {a:?}",
                    i + 1,
                    expected.len(),
                    actual.len(),
                    a.depth
                ));
            }
            (None, None) => break,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. Parse errors
// ---------------------------------------------------------------------------

/// Recoverable-error category used to compare free-form oracle prose with the
/// engine's error messages. Only the categories the corpus actually names are
/// modelled; unrecognized text is reported as PARTIAL, never assumed to match.
fn category(message: &str, expected_side: bool) -> Option<&'static str> {
    let m = message.to_ascii_lowercase();
    let has = |needle: &str| m.contains(needle);
    if has("self-closing") || has("self closing") || has("selfclosing") {
        Some("self-closing")
    } else if has("head start tag after body")
        || has("`head` start tag after body")
        || has("<head> start tag after <body>")
    {
        Some("head-after-body")
    } else if has("stray") || has("nameless end tag") || has("missing end tag name") {
        Some("stray-end-tag")
    } else if has("</br>") || has("end tag br treated") || has("treated as a <br> start tag") {
        Some("end-br")
    } else if has("eof-in-tag") || has("eof in tag") || has("end of input inside a tag") {
        Some("eof-in-tag")
    } else if has("eof-in-comment") || has("eof in comment") || has("end of input inside a comment")
    {
        Some("eof-in-comment")
    } else if has("eof-in-doctype") || has("eof in doctype") || has("end of input inside a doctype")
    {
        Some("eof-in-doctype")
    } else if has("duplicate <!doctype>") || has("second doctype") || has("doctype token dropped") {
        Some("duplicate-doctype")
    } else if has("repeated html")
        || has("repeated `html")
        || has("repeated head")
        || has("repeated `head")
        || has("repeated body")
        || has("repeated `body")
        || has("duplicate <html>")
        || has("duplicate <head>")
        || has("duplicate <body>")
    {
        Some("duplicate-container")
    } else if has("head start tag after body") || has("`head` start tag after body") {
        Some("head-after-body")
    } else if has("abrupt-closing") || has("abrupt closing") {
        Some("abrupt-comment")
    } else if has("incorrectly-closed-comment") || has("incorrectly closed comment") {
        Some("incorrectly-closed-comment")
    } else if has("invalid first character") {
        Some("invalid-tag-start")
    } else if has("end of input after `<`") {
        Some("eof-after-lt")
    } else if has("missing semicolon") {
        Some("missing-semicolon")
    } else if has("absence of digits") {
        Some("absence-of-digits")
    } else if has("null character reference") || has("null) was replaced") || has("u+0000 (null)") {
        Some("null-ref")
    } else if has("surrogate") {
        Some("surrogate-ref")
    } else if has("outside the unicode range") || has("outside the unicode") {
        Some("out-of-range-ref")
    } else if has("unknown named character reference") && expected_side {
        Some("unknown-named-ref")
    } else if has("duplicate attribute") && expected_side {
        Some("duplicate-attr")
    } else {
        None
    }
}

fn is_none_expectation(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    t.is_empty() || t == "none" || t.starts_with("none ") || t.starts_with("none(")
}

/// True when the expectation describes tokenizer recovery rather than (only)
/// tree-construction recovery.
fn uses_tokenizer_errors(text: &str) -> bool {
    let m = text.to_ascii_lowercase();
    [
        "character reference",
        "semicolon",
        "absence of digits",
        "surrogate",
        "unicode range",
        "null character",
        "abrupt-closing",
        "abrupt closing",
        "incorrectly-closed-comment",
        "incorrectly closed comment",
        "eof-in-comment",
        "eof in comment",
        "eof-in-tag",
        "eof in tag",
        "eof-in-doctype",
        "eof in doctype",
        "invalid first character",
        "end of input after",
        "nameless end tag",
        "missing end tag name",
    ]
    .iter()
    .any(|needle| m.contains(needle))
}

/// Extracts an explicit error count from oracle prose, when present.
fn expected_count(text: &str, cats: &[&str]) -> usize {
    let t = text.trim().to_ascii_lowercase();
    if is_none_expectation(&t) {
        return 0;
    }
    let words = [
        ("one", 1usize),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
    ];
    for (word, n) in words {
        if t.starts_with(&format!("{word} "))
            || t.starts_with(&format!("{word}:"))
            || t.starts_with(&format!("{word}—"))
        {
            return n;
        }
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(n) = digits.parse::<usize>() {
        return n;
    }
    // Explicit counts also appear mid-sentence, e.g. "(3 errors)" or
    // "(1 error); ... (1 error)" — several clauses each carry their own count.
    let bytes = t.as_bytes();
    let mut mid_counts = Vec::new();
    for i in 0..bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let tail: String = t.chars().skip(i).collect();
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            let rest = &tail[digits.len()..];
            if rest.starts_with(" error") || rest.starts_with(':') || rest.starts_with('—') {
                if let Ok(n) = digits.parse::<usize>() {
                    mid_counts.push(n);
                }
            }
        }
    }
    if !mid_counts.is_empty() {
        return mid_counts.iter().sum();
    }
    // No explicit count: one error per recognized category mention is the
    // corpus' dominant convention (clauses separated by `;` or bullets).
    cats.len().max(1)
}

/// Compares the engine's recoverable errors with the oracle prose. Returns
/// `Ok(partial)` where `partial` is true when the prose contained an
/// unrecognized description (reported, never silently treated as matching).
pub fn check_parse_errors(input: &str, expected_text: &str) -> Result<bool, String> {
    let trace = parse_traced(input);
    let tree: Vec<String> = trace.errors.iter().map(|e| e.message.clone()).collect();
    let tokenizer: Vec<String> = trace
        .tokenize_errors
        .iter()
        .map(|e| e.message.clone())
        .collect();

    if is_none_expectation(expected_text) {
        if !tree.is_empty() {
            return Err(format!(
                "expected no tree-construction parse errors, but got {tree:?}"
            ));
        }
        // "none (...) parentheses are explanatory, not additional errors.
        return Ok(false);
    }

    let expected_cats: Vec<&str> = expected_text
        .split([';', '\n'])
        .filter_map(|clause| category(clause.trim(), true))
        .collect();
    let expected_cats = if expected_cats.is_empty() {
        category(expected_text, true).into_iter().collect()
    } else {
        expected_cats
    };

    let tree_cats: Vec<&str> = tree.iter().filter_map(|m| category(m, false)).collect();
    let tok_cats: Vec<&str> = tokenizer
        .iter()
        .filter_map(|m| category(m, false))
        .collect();

    let (actual_messages, actual_cats) = if uses_tokenizer_errors(expected_text) {
        let mut messages = tree.clone();
        messages.extend(tokenizer.clone());
        let mut cats = tree_cats.clone();
        cats.extend(tok_cats.clone());
        (messages, cats)
    } else {
        (tree.clone(), tree_cats.clone())
    };

    let expected_count = expected_count(expected_text, &expected_cats);

    if actual_messages.len() != expected_count {
        return Err(format!(
            "parse-error count differs: expected {expected_count} from {expected_text:?}, \
             engine recorded {} ({actual_messages:?}; tree={tree:?}, tokenizer={tokenizer:?})",
            actual_messages.len()
        ));
    }

    // The corpus describes a category once even when several errors of that
    // category are expected (e.g. "two stray end tags"), so compare the sets
    // of categories; the exact count was checked above.
    let mut expected_set = expected_cats.clone();
    expected_set.sort_unstable();
    expected_set.dedup();
    let mut actual_set = actual_cats.clone();
    actual_set.sort_unstable();
    actual_set.dedup();
    if expected_set != actual_set {
        return Err(format!(
            "parse-error categories differ: expected {expected_set:?} from {expected_text:?}, \
             engine recorded {actual_set:?} ({actual_messages:?})"
        ));
    }

    let partial = expected_cats.is_empty()
        || expected_cats.iter().any(|c| !actual_cats.contains(c))
        || actual_cats.iter().any(|c| !expected_cats.contains(c));
    Ok(partial)
}
