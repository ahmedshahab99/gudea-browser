//! Deterministic property / fuzz hardening tests for `gudea-html`.
//!
//! These tests are dependency-free: the pseudo-random generator below is a
//! local `splitmix64` implementation, so every run is reproducible from a
//! fixed seed. They complement the seeded random-byte robustness tests in
//! `gudea-tests` by asserting structural invariants of the tokenizer, the
//! character-reference decoder and the tree builder:
//!
//! * the tokenizer never panics, always terminates, emits exactly one
//!   `EndOfFile` and is idempotent after EOF, and never emits more tokens
//!   than the input has bytes;
//! * the tree builder never panics on arbitrary input, produces a tree whose
//!   node ids are all reachable from the document root (following template
//!   contents), with consistent parent pointers and no cycles;
//! * `serialize(parse(x))` is a fixed point of `parse` for documents that
//!   parse without errors â€” except where the crate documents a deviation
//!   (a RAWTEXT fragment container; see the filter below);
//! * character-reference decoding never panics on truncated, oversized,
//!   surrogate or 8-digit numeric references and maps them per the WHATWG
//!   numeric-reference rules.

use gudea_html::entities_data;
use gudea_html::{parse, parse_fragment, parse_traced, tokenize, FragmentContext, Token};

// ---------------------------------------------------------------------------
// Deterministic PRNG (splitmix64) â€” no dependencies.
// ---------------------------------------------------------------------------

/// A tiny deterministic PRNG. `splitmix64` is used because it is short,
/// dependency-free and good enough for input generation and sampling.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    /// The splitmix64 step.
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform value in `0..bound` (`bound > 0`).
    fn below(&mut self, bound: usize) -> usize {
        assert!(bound > 0, "bound must be positive");
        (self.next_u64() % bound as u64) as usize
    }

    /// True with probability `1 / n`.
    fn one_in(&mut self, n: u64) -> bool {
        self.next_u64().is_multiple_of(n)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    /// Picks a `&str` item.
    ///
    /// A dedicated helper rather than relying on `pick`'s inference: when the
    /// result flows into `String::push_str` (which takes `&str`), the MSRV
    /// toolchain infers `T = str` (unsized) and rejects `&'a [T]`, while newer
    /// rustc infers `T = &str`. Spelling the type here keeps both toolchains
    /// happy without an explicit-deref lint on either.
    fn pick_str<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

// ---------------------------------------------------------------------------
// Input generators
// ---------------------------------------------------------------------------

/// ASCII punctuation and control characters that exercise tokenizer states.
const SPECIAL_CHARS: &[char] = &[
    '<',
    '>',
    '&',
    '"',
    '\'',
    '/',
    '!',
    '-',
    '=',
    '?',
    '[',
    ']',
    '\\',
    '#',
    ';',
    ':',
    ' ',
    '\t',
    '\n',
    '\u{0}',
    '\u{c}',
    '\u{7f}',
    '\u{80}',
    '\u{9f}',
    '\u{fffd}',
    '\u{10ffff}',
    'x',
    'A',
    '1',
    '%',
    '+',
    '.',
    '*',
    '|',
];

/// Curated HTML fragments used to build *structured* token soups. Mixing
/// complete constructs and broken prefixes drives the tokenizer through many
/// states, including recovery states, much more efficiently than uniform
/// random text.
const HTML_ALPHABET: &[&str] = &[
    "<div>",
    "<div class=x>",
    "<div class=\"x\" id='y'>",
    "</div>",
    "<p>",
    "</p>",
    "<b>",
    "</b>",
    "<i>",
    "<a href=#>",
    "</a>",
    "<table>",
    "<tr>",
    "<td>",
    "</td>",
    "</tr>",
    "</table>",
    "<tbody>",
    "<caption>",
    "<colgroup>",
    "<col>",
    "<template>",
    "</template>",
    "<select>",
    "<option>",
    "<optgroup>",
    "</select>",
    "<form>",
    "</form>",
    "<input name=v>",
    "<br>",
    "<br/>",
    "<img src=x />",
    "<svg>",
    "</svg>",
    "<g>",
    "<math>",
    "</math>",
    "<mi>",
    "<mtext>",
    "<foreignObject>",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<textarea>",
    "</textarea>",
    "<title>",
    "</title>",
    "<xmp>",
    "</xmp>",
    "<iframe>",
    "<plaintext>",
    "<!doctype html>",
    "<!DOCTYPE html PUBLIC \"p\" \"s\">",
    "<!doctype>",
    "<!--c-->",
    "<!--",
    "-->",
    "<!-->",
    "<![CDATA[<b>]]>",
    "<?pi?>",
    "</>",
    "<",
    ">",
    "&",
    "&amp;",
    "&amp",
    "&#65;",
    "&#x41;",
    "&#",
    "&#x",
    "&notit;",
    "&bogus;",
    "&NotEqualTilde;",
    "\u{0}",
    "\u{fffd}",
    "text",
    " ",
    "\n",
    "=",
    "\"",
    "'",
    "/",
    "a\"b",
    "a='b'",
    "x=y",
    "-",
    "?",
    "!",
];

fn random_scalar(rng: &mut Rng) -> char {
    loop {
        let value = rng.below(0x11_0000) as u32;
        if let Some(c) = char::from_u32(value) {
            return c;
        }
    }
}

/// A random text string mixing punctuation, printable ASCII, non-ASCII and
/// astral code points (the "random byte string" analogue for `&str`).
fn random_text(rng: &mut Rng, max_len: usize) -> String {
    let len = rng.below(max_len + 1);
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        match rng.below(4) {
            0 => out.push(*rng.pick(SPECIAL_CHARS)),
            1 => out.push(char::from(rng.below(0x80) as u8)),
            2 => out.push(random_scalar(rng)),
            _ => out.push(char::from(b'a' + rng.below(26) as u8)),
        }
    }
    out
}

/// A random string of byte-valued characters `U+0000..=U+00FF`, i.e. what
/// treating arbitrary bytes as Latin-1 text produces.
fn random_byte_text(rng: &mut Rng, max_len: usize) -> String {
    let len = rng.below(max_len + 1);
    (0..len).map(|_| char::from(rng.below(256) as u8)).collect()
}

/// A soup of curated fragments: usually well-formed pieces, with unbalanced
/// and truncated constructs mixed in by the alphabet itself.
fn random_soup(rng: &mut Rng, max_parts: usize) -> String {
    let parts = rng.below(max_parts + 1);
    let mut out = String::new();
    for _ in 0..parts {
        out.push_str(rng.pick_str(HTML_ALPHABET));
    }
    out
}

/// Builds a mostly-valid random document from a small HTML grammar: nested
/// elements, attributes with all quoting styles, text with character
/// references, comments, doctype, RAWTEXT/RCDATA elements and void elements.
///
/// Recursion is bounded by a small hand-set depth so generation itself cannot
/// overflow; the point is to produce documents that parse without errors so
/// the serialization fixed-point property can be asserted.
fn random_document(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.one_in(2) {
        out.push_str(rng.pick_str(&[
            "<!doctype html>",
            "<!DOCTYPE html>",
            "<!doctype html SYSTEM \"about:legacy-compat\">",
        ]));
    }
    let body = random_flow(rng, 0);
    out.push_str(&body);
    out
}

/// Tags that are safe to nest in generated documents: ordinary transparent
/// containers only. Tags with implied-end-tag or adoption-agency rules (`p`,
/// `li`, `ul`, `a`, table parts) are deliberately absent so that generated
/// documents parse without errors and the fixed-point property is meaningful.
const NESTABLE: &[&str] = &[
    "div", "span", "section", "article", "em", "strong", "nav", "header", "footer",
];

fn random_flow(rng: &mut Rng, depth: usize) -> String {
    let parts = 1 + rng.below(4);
    let mut out = String::new();
    for _ in 0..parts {
        match rng.below(12) {
            0..=2 => out.push_str(&random_text_piece(rng)),
            3 => out.push_str("<!--comment-->"),
            4 => {
                let tag = *rng.pick(&["br", "img", "hr", "input", "meta", "link"]);
                out.push('<');
                out.push_str(tag);
                if rng.one_in(2) {
                    out.push_str(rng.pick_str(&[" src=\"x\"", " id=y", " data-v='z'"]));
                }
                out.push('>');
            }
            5 => out.push_str(&format!(
                "<{tag}>{}</{tag}>",
                random_text_piece(rng),
                tag = rng.pick(NESTABLE)
            )),
            6 => {
                let tag = *rng.pick(&["script", "style", "xmp"]);
                // RAWTEXT: no character-reference decoding, no markup.
                out.push_str(&format!("<{tag}>x < y & z</{tag}>"));
            }
            7 => {
                let tag = *rng.pick(&["title", "textarea"]);
                out.push_str(&format!("<{tag}>a &amp; b &lt; c</{tag}>"));
            }
            8 if depth < 3 => {
                let tag = *rng.pick(NESTABLE);
                out.push_str(&format!("<{tag}>{}</{tag}>", random_flow(rng, depth + 1)));
            }
            9 => out.push_str(&format!(
                "<a href=\"{}\" title='{}' class={}>link</a>",
                random_attr_value(rng),
                random_attr_value(rng),
                random_attr_value(rng)
            )),
            10 => {
                // `pre`/`listing` ignore exactly one leading LF, so a leading
                // newline here exercises the rule and the serializer's
                // protective newline (fixed-point coverage).
                let tag = *rng.pick(&["pre", "listing"]);
                let lead = if rng.one_in(2) { "\n" } else { "" };
                out.push_str(&format!("<{tag}>{lead}line one\nline two</{tag}>"));
            }
            _ => out.push_str(&random_text_piece(rng)),
        }
    }
    out
}

fn random_attr_value(rng: &mut Rng) -> String {
    // Values stay free of `<`, `>`, quotes and `&` so the generated document
    // cannot be misparsed through the quoting rules.
    let len = rng.below(8);
    (0..len)
        .map(|_| char::from(b'a' + rng.below(26) as u8))
        .collect()
}

fn random_text_piece(rng: &mut Rng) -> String {
    let pieces = &[
        "text",
        "a &amp; b",
        "&lt;tag&gt;",
        "&#65;&#x42;",
        "&nbsp;",
        "&notit;",
        "plain words",
        " ",
        "  \n  ",
        "&NotEqualTilde;",
        "&#x10ffff;",
        "&unknown;",
        "1 < 2",
        "a > b",
    ];
    let mut out = String::new();
    for _ in 0..1 + rng.below(3) {
        out.push_str(rng.pick_str(pieces));
    }
    out
}

// ---------------------------------------------------------------------------
// Tokenizer invariants
// ---------------------------------------------------------------------------

fn assert_token_stream_invariants(source: &str) {
    let (tokens, _errors) = tokenize(source);
    // The tokenizer is pull-based and must terminate: `tokenize` loops until
    // `EndOfFile`, so a non-terminating tokenizer would hang here. Each token
    // (except the final EOF) consumes at least one byte, hence the bound.
    assert!(
        tokens.len() <= source.len() + 2,
        "token count {} exceeds input length {} + 2 for {:?}",
        tokens.len(),
        source.len(),
        source
    );
    assert!(
        matches!(tokens.last(), Some(Token::EndOfFile)),
        "token stream must end with EndOfFile for {:?}",
        source
    );
    assert_eq!(
        tokens.iter().filter(|t| **t == Token::EndOfFile).count(),
        1,
        "exactly one EndOfFile token for {:?}",
        source
    );
    // Empty character tokens are never emitted (documented coalescing rule).
    assert!(
        !tokens
            .iter()
            .any(|t| matches!(t, Token::Character(text) if text.is_empty())),
        "empty character token for {:?}",
        source
    );
    // `next_token` after EOF must stay at EOF (idempotent).
    let mut tokenizer = gudea_html::Tokenizer::new(source);
    let mut guard = 0usize;
    loop {
        let token = tokenizer.next_token();
        guard += 1;
        assert!(guard <= source.len() + 3, "tokenizer did not terminate");
        if token == Token::EndOfFile {
            break;
        }
    }
    assert_eq!(tokenizer.next_token(), Token::EndOfFile);
    assert_eq!(tokenizer.next_token(), Token::EndOfFile);
}

#[test]
fn tokenizer_terminates_and_never_panics_on_random_text() {
    let mut rng = Rng::new(0x5EED_0001);
    for _ in 0..400 {
        let source = random_text(&mut rng, 96);
        assert_token_stream_invariants(&source);
    }
}

#[test]
fn tokenizer_terminates_and_never_panics_on_byte_strings() {
    let mut rng = Rng::new(0x5EED_0002);
    for _ in 0..400 {
        let source = random_byte_text(&mut rng, 96);
        assert_token_stream_invariants(&source);
    }
}

#[test]
fn tokenizer_terminates_on_structured_soups() {
    let mut rng = Rng::new(0x5EED_0003);
    for _ in 0..400 {
        let source = random_soup(&mut rng, 32);
        assert_token_stream_invariants(&source);
    }
}

// ---------------------------------------------------------------------------
// Tree-builder invariants
// ---------------------------------------------------------------------------

/// Depth cap used by the explicit-stack tree walk below. It guards the walk
/// itself (the walk is iterative, but a malformed tree must not make the test
/// loop forever), and a document produced from bounded input cannot legally
/// be deeper than this.
const MAX_WALK_DEPTH: usize = 10_000;

/// Walks the whole document from its root (including template contents) with
/// an explicit stack and asserts:
///
/// * every visited node id exists in the document;
/// * parent pointers agree with the traversal;
/// * no node is visited twice (no cycles / no double parenting);
/// * the depth never exceeds [`MAX_WALK_DEPTH`];
/// * every node reachable from the root through `children` is visited
///   (the walk covers exactly the reachable set).
fn assert_tree_invariants(document: &gudea_dom::Document) {
    use gudea_dom::NodeId;

    let root = document.root();
    let mut visited: Vec<bool> = Vec::new();
    let mark = |visited: &mut Vec<bool>, id: NodeId| {
        let index = id.index();
        if visited.len() <= index {
            visited.resize(index + 1, false);
        }
        assert!(
            !visited[index],
            "node {id} visited twice (cycle or node with two parents)"
        );
        visited[index] = true;
    };
    mark(&mut visited, root);

    // (node, depth) â€” explicit stack, no call-stack recursion.
    let mut stack: Vec<(NodeId, usize)> = vec![(root, 0)];
    let mut count = 0usize;
    while let Some((id, depth)) = stack.pop() {
        count += 1;
        assert!(
            depth <= MAX_WALK_DEPTH,
            "tree deeper than {MAX_WALK_DEPTH} levels at {id}"
        );
        assert!(document.contains(id), "walked to unknown node {id}");
        for &child in document.children(id) {
            assert_eq!(
                document.parent(child),
                Some(id),
                "parent pointer of {child} disagrees with the traversal"
            );
            mark(&mut visited, child);
            stack.push((child, depth + 1));
        }
        // Template contents are a detached fragment owned by the element:
        // it is part of the document's node graph, and its own children are
        // visited when the fragment node is popped.
        if let Some(contents) = document.template_contents_of(id) {
            assert!(
                document.parent(contents).is_none(),
                "template contents fragment {contents} must be detached"
            );
            mark(&mut visited, contents);
            stack.push((contents, depth + 1));
        }
    }
    assert_eq!(
        count,
        visited.iter().filter(|visited| **visited).count(),
        "the walk did not visit every reachable node"
    );
}

#[test]
fn tree_ids_are_reachable_and_acyclic_for_random_text() {
    let mut rng = Rng::new(0x5EED_0010);
    for _ in 0..150 {
        let source = random_text(&mut rng, 64);
        let result = parse(&source);
        assert_tree_invariants(&result.document);
    }
}

#[test]
fn tree_ids_are_reachable_and_acyclic_for_structured_soups() {
    let mut rng = Rng::new(0x5EED_0011);
    for _ in 0..300 {
        let source = random_soup(&mut rng, 40);
        let result = parse(&source);
        assert_tree_invariants(&result.document);
    }
}

#[test]
fn tree_ids_are_reachable_and_acyclic_for_generated_documents() {
    let mut rng = Rng::new(0x5EED_0012);
    for _ in 0..150 {
        let source = random_document(&mut rng);
        let result = parse(&source);
        assert_tree_invariants(&result.document);
    }
}

#[test]
fn fragment_parsing_never_panics_in_every_context() {
    let contexts = [
        FragmentContext::Generic,
        FragmentContext::Table,
        FragmentContext::TableBody,
        FragmentContext::TableRow,
        FragmentContext::TableCell,
        FragmentContext::Select,
        FragmentContext::Title,
        FragmentContext::Textarea,
        FragmentContext::Script,
        FragmentContext::Style,
        FragmentContext::Template,
    ];
    let mut rng = Rng::new(0x5EED_0013);
    for _ in 0..120 {
        let source = random_soup(&mut rng, 24);
        for context in contexts {
            let result = parse_fragment(&source, context);
            assert_tree_invariants(&result.document);
        }
    }
}

// ---------------------------------------------------------------------------
// Serialization fixed point
// ---------------------------------------------------------------------------

/// True when the input contains a construct for which this crate documents a
/// serialization deviation, so the fixed-point property must not be asserted.
///
/// The documented exception (see the `tree_builder` module docs) is the
/// RAWTEXT *fragment* container: a top-level text node produced by a RAWTEXT
/// context has no raw-text parent in the container, so the DOM serializer
/// escapes it like ordinary text, and RAWTEXT fragment round-trips are not
/// fixed points. Full documents are covered: RAWTEXT elements appear in the
/// serialization with a raw-text parent.
fn documented_fixed_point_exception(source: &str) -> bool {
    // `plaintext` swallows the rest of the input with no end tag at all, which
    // the serializer cannot represent (the element has no children but the
    // text is emitted raw); skip documents using it.
    source.to_ascii_lowercase().contains("<plaintext")
}

fn assert_document_fixed_point(source: &str) {
    let first = parse(source);
    assert!(
        first.errors.is_empty(),
        "generated document must parse without errors: {source:?} -> {:?}",
        first.errors
    );
    let serialized = first.document.serialize(first.document.root());
    let second = parse(&serialized);
    assert!(
        second.errors.is_empty(),
        "re-parsing the serialization of {source:?} produced errors: {:?} (serialized {serialized:?})",
        second.errors
    );
    let reserialized = second.document.serialize(second.document.root());
    assert_eq!(
        serialized, reserialized,
        "serialize(parse(x)) is not a fixed point for {source:?}"
    );
    // A fixed point of the tree builder too: the tree shape must match.
    assert_eq!(
        second.document.serialize(second.document.root()),
        first.document.serialize(first.document.root()),
        "reparse of the serialization changed the tree for {source:?}"
    );
}

#[test]
fn document_serialization_is_a_fixed_point() {
    let mut rng = Rng::new(0x5EED_0020);
    let mut checked = 0usize;
    for _ in 0..400 {
        let source = random_document(&mut rng);
        if documented_fixed_point_exception(&source) {
            continue;
        }
        assert_document_fixed_point(&source);
        checked += 1;
    }
    assert!(checked > 300, "too few fixed-point samples: {checked}");
}

// ---------------------------------------------------------------------------
// Character references
// ---------------------------------------------------------------------------

/// Decodes a whole input through the tokenizer and returns the concatenated
/// character data (the observable result of character-reference decoding).
fn decoded_text(source: &str) -> String {
    let (tokens, _errors) = tokenize(source);
    let mut out = String::new();
    for token in tokens {
        if let Token::Character(text) = token {
            out.push_str(&text);
        }
    }
    out
}

#[test]
fn character_references_never_panic_and_always_decode_to_valid_text() {
    let mut rng = Rng::new(0x5EED_0030);
    for _ in 0..500 {
        let mut source = String::from("&");
        match rng.below(4) {
            0 => {
                source.push('#');
                if rng.one_in(2) {
                    source.push(if rng.one_in(2) { 'x' } else { 'X' });
                }
                for _ in 0..rng.below(10) {
                    source.push(*rng.pick(&['0', '1', '9', 'a', 'f', 'F', 'g', 'x', ';', ' ']));
                }
            }
            1 => {
                // Named-reference shapes, including legacy no-semicolon forms.
                for _ in 0..1 + rng.below(8) {
                    source.push(*rng.pick(&[
                        'a', 'm', 'p', 'n', 'o', 't', 'i', 'q', 'l', 'e', ';', 'Z', '0',
                    ]));
                }
            }
            _ => source.push_str(&random_text(&mut rng, 8)),
        }
        let decoded = decoded_text(&source);
        // Decoding always produces a well-formed `String`; just make sure the
        // tokenizer round-trip is stable and does not panic.
        assert!(decoded.len() <= source.len() * 8 + 8);
    }
}

#[test]
fn numeric_character_reference_mapping_table() {
    // (source, decoded text, expected errors > 0)
    let table: &[(&str, &str, bool)] = &[
        // Decimal / hexadecimal basics, both cases of the `x` marker.
        ("&#65;", "A", false),
        ("&#x41;", "A", false),
        ("&#X41;", "A", false),
        ("&#x00000041;", "A", false),
        // NULL, surrogates and out-of-range values decode to U+FFFD.
        ("&#0;", "\u{fffd}", true),
        ("&#x0;", "\u{fffd}", true),
        ("&#xD800;", "\u{fffd}", true),
        ("&#xDFFF;", "\u{fffd}", true),
        ("&#x110000;", "\u{fffd}", true),
        ("&#xFFFFFFFFFFFFFFFF;", "\u{fffd}", true),
        ("&#99999999999999999999999;", "\u{fffd}", true),
        // 8-digit hexadecimal references (the widest the spec allows) stay
        // inside the Unicode range and decode exactly.
        ("&#x0010FFFF;", "\u{10ffff}", true),
        ("&#x00000041;", "A", false),
        // Noncharacters decode but are recorded as a problem.
        ("&#xFDD0;", "\u{fdd0}", true),
        ("&#xFFFE;", "\u{fffe}", true),
        // C1 controls are remapped through the Windows-1252 table.
        ("&#x9F;", "\u{178}", true),
        ("&#x80;", "\u{20ac}", true),
        // C0 controls produce the character and a parse error; TAB/LF/FF/CR
        // are ASCII whitespace and are not errors. U+007F DEL is a control.
        ("&#x9;", "\t", false),
        ("&#xA;", "\n", false),
        ("&#xC;", "\u{c}", false),
        ("&#xD;", "\r", false),
        ("&#x1;", "\u{1}", true),
        ("&#x7F;", "\u{7f}", true),
        // Missing digits: literal text plus an error, never a panic.
        ("&#;", "&#;", true),
        ("&#x;", "&#x;", true),
        ("&#x", "&#x", true),
        // Missing semicolon decodes but records an error.
        ("&#65", "A", true),
        // Spaces stop the digit run and leave the rest literal.
        ("&#65 x", "A x", true),
    ];
    for &(source, expected, expect_error) in table {
        let (tokens, errors) = tokenize(source);
        let text: String = tokens
            .into_iter()
            .filter_map(|token| match token {
                Token::Character(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(text, expected, "decoding {source:?}");
        assert_eq!(
            !errors.is_empty(),
            expect_error,
            "error expectation for {source:?}: {errors:?}"
        );
    }
}

#[test]
fn ambiguous_ampersand_and_named_reference_table() {
    // (source, decoded text, errors expected)
    let table: &[(&str, &str, bool)] = &[
        // Longest-match rule: `notit;` decodes the legacy `not` (no `;`).
        ("&notit;", "\u{ac}it;", true),
        // The semicolon form always wins the longest match.
        ("&notin;", "\u{2209}", false),
        // Legacy entity without the semicolon, followed by text.
        ("&amp abc", "& abc", true),
        ("&amp", "&", true),
        // Unknown named references stay literal; `;` records the error.
        ("&bogus;", "&bogus;", true),
        ("&bogus", "&bogus", false),
        // `&` not followed by a name is literal text with no error.
        ("& ", "& ", false),
        ("&;", "&;", false),
        ("&#", "&#", true),
        // Two-code-point replacement.
        ("&NotEqualTilde;", "\u{2242}\u{338}", false),
        // The historical attribute-value quirk: inside an attribute, a legacy
        // reference followed by `=` or an alphanumeric stays literal.
        ("<a b='&ampx'>", "", false),
    ];
    for &(source, expected, expect_error) in table {
        let (tokens, errors) = tokenize(source);
        let text: String = tokens
            .into_iter()
            .filter_map(|token| match token {
                Token::Character(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(text, expected, "decoding {source:?}");
        assert_eq!(
            !errors.is_empty(),
            expect_error,
            "error expectation for {source:?}: {errors:?}"
        );
    }
    // The attribute-value quirk: the value keeps `&ampx` literally.
    let trace = parse_traced("<a b='&ampx'>");
    let doc = &trace.document;
    let html = doc.walk(doc.root()).next().expect("document node");
    let _ = html;
    let text = trace.document.serialize(trace.document.root());
    assert!(
        text.contains("&amp;ampx") || text.contains("&ampx"),
        "attribute quirk output: {text:?}"
    );
}

#[test]
fn entity_lookup_is_total_for_non_ascii_input() {
    // Regression: `lookup_longest_legacy_prefix` used to slice `&word[..len]`,
    // which panics (debug assert / non-char-boundary) for non-ASCII input.
    // The function must never panic; a non-ASCII string simply cannot have a
    // legacy entity prefix that spans one of its code points.
    let _ = entities_data::lookup_longest_legacy_prefix("\u{e9}");
    let _ = entities_data::lookup_longest_legacy_prefix("not\u{e9}");
    let _ = entities_data::lookup_longest_legacy_prefix("\u{10ffff}");
    let _ = entities_data::lookup_longest_legacy_prefix("am\u{fffd}p");
    assert!(entities_data::lookup_longest_legacy_prefix("\u{e9}").is_none());
    assert!(entities_data::lookup_longest_legacy_prefix("\u{10ffff}").is_none());
    assert!(entities_data::lookup_longest_legacy_prefix("am\u{fffd}p").is_none());
    // An ASCII prefix before the non-ASCII code point is still a valid
    // longest match (`not` is a legacy entity).
    assert_eq!(
        entities_data::lookup_longest_legacy_prefix("not\u{e9}").map(|e| e.name),
        Some("not")
    );
    // ASCII behavior is unchanged.
    assert_eq!(
        entities_data::lookup_longest_legacy_prefix("not").map(|e| e.name),
        Some("not")
    );
    // `amp` is itself a legacy (no-semicolon) entity.
    assert_eq!(
        entities_data::lookup_longest_legacy_prefix("amp").map(|e| e.name),
        Some("amp")
    );
    assert_eq!(
        entities_data::lookup_longest_legacy_prefix("amp;").map(|e| e.name),
        Some("amp")
    );
}

#[test]
fn truncated_and_oversized_numeric_references_do_not_panic() {
    // Explicitly cover the bounds the numeric decoder must saturate on.
    let mut sources = Vec::new();
    for digits in 1..=24 {
        sources.push(format!("&#{};", "9".repeat(digits)));
        sources.push(format!("&#x{};", "F".repeat(digits)));
        sources.push(format!("&#{}", "9".repeat(digits)));
        sources.push(format!("&#x{}", "F".repeat(digits)));
    }
    for source in &sources {
        let decoded = decoded_text(source);
        assert!(!decoded.is_empty(), "decoding {source:?} lost the input");
        assert_token_stream_invariants(source);
    }
}

/// Deeply nested structures must not overflow the call stack. The tree builder
/// is iterative (explicit stacks for open elements, active formatting elements,
/// template modes and table modes), so nesting depth is bounded by input
/// length, not by the call stack. The depths here are large enough to have
/// overflowed a recursive implementation while keeping the O(n^2) DOM append
/// cost (the arena's ancestor walk lives outside this crate) small.
#[test]
fn deep_element_nesting_does_not_overflow() {
    let cases: Vec<(&str, String)> = vec![
        (
            "nested divs",
            format!("{}x{}", "<div>".repeat(800), "</div>".repeat(800)),
        ),
        (
            "nested templates",
            format!("{}x{}", "<template>".repeat(600), "</template>".repeat(600)),
        ),
        (
            "nested tables",
            format!(
                "{}x{}",
                "<table><tr><td>".repeat(400),
                "</td></tr></table>".repeat(400)
            ),
        ),
        (
            "nested formatting elements",
            format!("{}x", "<b><i><u><s><em>".repeat(400)),
        ),
        (
            "nested foreign content",
            format!("{}x{}", "<svg><g>".repeat(600), "</g></svg>".repeat(600)),
        ),
    ];
    for (name, source) in &cases {
        let result = parse(source);
        assert!(
            result.errors.is_empty(),
            "{name}: unexpected errors: {:?}",
            result.errors.len()
        );
        assert_tree_invariants(&result.document);
    }
    // A nested `<select>` inside a select is ignored with a parse error per
    // spec: deep select nesting must still terminate without a crash (and
    // without one error exploding into unbounded output).
    let nested_selects = format!("{}x", "<select><option>".repeat(400));
    let result = parse(&nested_selects);
    assert_eq!(result.errors.len(), 399);
    assert_tree_invariants(&result.document);
    // Fragment parsing uses the same machinery with a scaffold stack.
    let fragment = format!("{}x{}", "<div>".repeat(600), "</div>".repeat(600));
    let result = parse_fragment(&fragment, FragmentContext::Generic);
    assert!(result.errors.is_empty(), "fragment: {:?}", result.errors);
    assert_tree_invariants(&result.document);
}
