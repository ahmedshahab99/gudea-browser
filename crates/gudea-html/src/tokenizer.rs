//! HTML tokenizer — the WHATWG HTML tokenization state machine (documented subset).
//!
//! This module turns an HTML source string into a stream of [`Token`]s:
//!
//! ```text
//! source text --> Tokenizer --> Token* (plus recoverable TokenizeError*)
//! ```
//!
//! The tokenizer is a pull parser: each call to [`Tokenizer::next_token`]
//! returns the next token. It never fails: malformed input is recovered the
//! way the WHATWG standard prescribes (or, where this implementation
//! deviates, in a documented way) and every recovered problem is recorded as
//! a [`TokenizeError`] with the byte offset at which it was detected.
//!
//! # Public API
//!
//! The public API is the frozen contract shared with the tree builder:
//!
//! * [`Tokenizer::new`] — create a tokenizer over a `&str` input.
//! * [`Tokenizer::next_token`] — return the next token. After
//!   [`Token::EndOfFile`] is returned once, every later call returns
//!   [`Token::EndOfFile`] again (idempotent).
//! * [`Tokenizer::set_special_text_mode`] — switch into RAWTEXT/RCDATA mode
//!   for elements whose content is plain text (`script`, `style`, `textarea`,
//!   `title`, ...). The tree builder calls this right after it inserts the
//!   corresponding start tag.
//! * [`Tokenizer::errors`] — the recoverable errors recorded so far.
//!
//! ```
//! use gudea_html::{Attribute, Token, Tokenizer};
//!
//! let mut t = Tokenizer::new("<p class=x>hi</p>");
//! assert_eq!(
//!     t.next_token(),
//!     Token::StartTag {
//!         name: "p".to_string(),
//!         attributes: vec![Attribute { name: "class".to_string(), value: "x".to_string() }],
//!         self_closing: false,
//!     }
//! );
//! assert_eq!(t.next_token(), Token::Character("hi".to_string()));
//! assert_eq!(t.next_token(), Token::EndTag { name: "p".to_string() });
//! assert_eq!(t.next_token(), Token::EndOfFile);
//! ```
//!
//! # Token coalescing
//!
//! Consecutive character data is coalesced into a single
//! [`Token::Character`]: the tokenizer buffers text across failed tag
//! attempts, so e.g. `"a < b"` produces exactly one character token
//! `"a < b"`, and `"abc<"` (a stray `<` at end of input) produces `"abc<"`.
//! Empty character tokens are never emitted.
//!
//! # Error reporting
//!
//! Every [`TokenizeError`] carries a `position`: the **byte offset** in the
//! input at which the problem was detected (for end-of-input problems this is
//! the input length), and a human-readable `message`. Messages are
//! descriptive prose; they deliberately do not pretend to be the exact parse
//! error names of the WHATWG spec (see the coverage section below).
//!
//! # Character references
//!
//! Character references are decoded in data state text, in attribute values,
//! and in RCDATA (special text mode with `decode_character_references` set):
//!
//! * Numeric decimal (`&#65;`) and hexadecimal (`&#x41;`, `&#X41;`) forms,
//!   with the spec's numeric recovery: U+0000 becomes U+FFFD, values outside
//!   the Unicode range become U+FFFD, surrogate values become U+FFFD, C1
//!   control code points (U+0080–U+009F) are remapped through the spec's
//!   Windows-1252-style table, noncharacters and control characters are
//!   recorded as problems.
//! * Named references: the **full** WHATWG named character reference table
//!   — all 2231 identifiers of <https://html.spec.whatwg.org/entities.json>
//!   (see [`crate::entities_data`]), including the 106 legacy forms that
//!   work without a trailing semicolon (`&amp`, `&not`, ...), two-code-point
//!   replacements (`&NotEqualTilde;` → U+2242 U+0338), the spec's
//!   longest-match rule (`&notit;` → `¬it;`, but `&notin;` → `∉`) and the
//!   historical attribute-value quirk (`&ampx` inside an attribute value
//!   stays literally `&ampx`).
//! * Unknown named references stay literal (`&bogus;` → `"&bogus;"`) and
//!   record the spec's `unknown named character reference` parse error when
//!   the name is immediately followed by `;` (the spec's ambiguous
//!   ampersand rule).
//!
//! # Coverage and limitations
//!
//! Everything below is labelled with an explicit status. Nothing is claimed
//! to work unless it compiles and its tests pass.
//!
//! ## Implemented and tested
//!
//! * **Data state + character coalescing** — Implemented and tested.
//! * **Tag states**: `TagOpen`, `EndTagOpen`, `TagName` — Implemented and
//!   tested. Tag and attribute names are ASCII-lowercased; U+FFFD replaces
//!   NULL in names.
//! * **Attribute states**: `BeforeAttributeName`, `AttributeName`,
//!   `AfterAttributeName`, `BeforeAttributeValue`, `AttributeValue`
//!   (double-quoted, single-quoted, unquoted), `AfterAttributeValueQuoted`,
//!   `SelfClosingStartTag` — Implemented and tested (all three quoting
//!   styles, empty values, unquoted values, `/>` self-closing).
//! * **Duplicate attributes** — Implemented and tested: the first occurrence
//!   is kept, later duplicates are dropped and recorded as errors.
//! * **Edge markup**: `</>` (dropped with error), `<>` and stray `<`
//!   (returned as literal text), `<?...>` (bogus comment) — Implemented and
//!   tested.
//! * **Comment states**: `MarkupDeclarationOpen` (comment branch),
//!   `CommentStart`, `CommentStartDash`, `Comment`, `CommentEndDash`,
//!   `CommentEnd`, `CommentEndBang`, `BogusComment` — Implemented and
//!   tested, including `-->` and `--!>` termination (the latter records an
//!   incorrectly-closed-comment error), `<!-->`/`<!--->` abrupt closing, and
//!   EOF recovery (the comment is emitted complete).
//! * **Doctype states**: `MarkupDeclarationOpen` (doctype branch),
//!   `Doctype`, `BeforeDoctypeName`, `DoctypeName`, `AfterDoctypeName`,
//!   `BeforeDoctypePublicIdentifier`, `DoctypePublicIdentifier` (both quote
//!   styles), `AfterDoctypePublicIdentifier`, `BeforeDoctypeSystemIdentifier`,
//!   `DoctypeSystemIdentifier` (both quote styles),
//!   `AfterDoctypeSystemIdentifier`, `BogusDoctype` — Implemented and
//!   tested, including `force_quirks` recovery and EOF recovery (the doctype
//!   is emitted complete with `force_quirks` set).
//! * **Numeric character references** (decimal and hexadecimal) —
//!   Implemented and tested: U+FFFD for NULL/out-of-range/surrogates, C1
//!   remapping, `missing semicolon` and `absence of digits` recovery.
//! * **Named character references** — Implemented and tested: the full
//!   WHATWG named character reference table (all 2231 identifiers of
//!   <https://html.spec.whatwg.org/entities.json>, see
//!   [`crate::entities_data`]), the spec's longest-match rule, the 106
//!   legacy no-semicolon entities, two-code-point replacements, and the
//!   historical attribute-value quirk.
//! * **RAWTEXT / RCDATA special text mode**
//!   ([`Tokenizer::set_special_text_mode`]) — Implemented and tested: text is
//!   emitted as exactly one character token, decoded iff `decode` is set
//!   (RCDATA), terminated by a case-insensitive end tag whose name is
//!   followed by whitespace, `/`, `>` or EOF.
//! * **EOF recovery in every state** — Implemented and tested: unterminated
//!   comments and doctypes are emitted complete, unterminated tags are
//!   dropped, and every case records a [`TokenizeError`]. `EndOfFile` is
//!   idempotent.
//!
//! ## Partially implemented
//!
//! * **Character-reference state machine** — Implemented and tested as a
//!   shared subroutine used from data state, attribute values and RCDATA,
//!   instead of the spec's individual `CharacterReference`,
//!   `NamedCharacterReference`, `NumericCharacterReference...` states. The
//!   observable behaviour matches the spec, including the error sites of
//!   the named character reference and ambiguous ampersand states.
//! * **Parse-error taxonomy** — Partially implemented. Errors are recorded
//!   wherever the spec recovers from a problem, with accurate byte
//!   positions, but messages are descriptive prose rather than the spec's
//!   canonical parse-error names (e.g. "eof-in-tag").
//! * **NULL characters in text** — Partially implemented. In tag names,
//!   attribute names/values and comments NULL is replaced by U+FFFD and
//!   reported (per spec); inside plain character data (data state, RAWTEXT,
//!   RCDATA) NULL is kept as-is and reported, instead of the spec's
//!   per-state replacement behaviour.
//!
//! ## Not supported yet
//!
//! * **Incremental chunked feeding** (push/streaming API feeding input in
//!   chunks) — Planned. The tokenizer consumes a complete `&str` slice.
//! * **CDATA sections in foreign content** (`<![CDATA[...]]>`) — Planned.
//!   The tokenizer has no foreign-content context; in HTML content
//!   `[CDATA[` takes the spec's "incorrectly opened comment" fallback and
//!   becomes a bogus comment (that fallback itself is Implemented and
//!   tested).
//! * **Script data states** (`ScriptData`, `ScriptDataEscaped`, script
//!   comments `<!--` inside `<script>`) — Planned. `<script>` content is
//!   handled through RAWTEXT special text mode, which is what the tree
//!   builder contract of this milestone requires.
//! * **PLAINTEXT state** (`<plaintext>`) — Planned; `<plaintext>` content is
//!   not treated as raw until EOF.
//! * **DOCTYPE quirks-mode public identifier matching** (the long list of
//!   public IDs that force quirks mode) — not the tokenizer's job in this
//!   architecture; the tokenizer only reports `public_id`/`system_id`/
//!   `force_quirks` to the tree builder.

use crate::token::{Attribute, Token, TokenizeError};

/// Tokenizer states of the WHATWG tokenization state machine.
///
/// The spec's explicit character-reference states are folded into a shared
/// subroutine (see the module docs); every other state listed in the task is
/// represented here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Data,
    TagOpen,
    EndTagOpen,
    TagName,
    BeforeAttributeName,
    AttributeName,
    AfterAttributeName,
    BeforeAttributeValue,
    AttributeValueDoubleQuoted,
    AttributeValueSingleQuoted,
    AttributeValueUnquoted,
    AfterAttributeValueQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclarationOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    BeforeDoctypePublicIdentifier,
    DoctypePublicIdentifierDoubleQuoted,
    DoctypePublicIdentifierSingleQuoted,
    AfterDoctypePublicIdentifier,
    BeforeDoctypeSystemIdentifier,
    DoctypeSystemIdentifierDoubleQuoted,
    DoctypeSystemIdentifierSingleQuoted,
    AfterDoctypeSystemIdentifier,
    BogusDoctype,
}

/// HTML space characters (U+0009, U+000A, U+000C, U+000D, U+0020).
fn is_html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r')
}

/// Incrementally built start/end tag token.
#[derive(Debug)]
struct TagBuilder {
    is_end_tag: bool,
    name: String,
    attributes: Vec<Attribute>,
    self_closing: bool,
    /// Name of the attribute currently being built.
    cur_name: String,
    /// Value of the attribute currently being built (character references
    /// already decoded).
    cur_value: String,
    /// Byte offset at which the current attribute name started.
    cur_start: usize,
    /// Whether an attribute is currently being built.
    building_attr: bool,
    /// Byte offset at which the tag started (the `<`).
    start_pos: usize,
}

impl TagBuilder {
    fn new(is_end_tag: bool, start_pos: usize) -> Self {
        TagBuilder {
            is_end_tag,
            name: String::new(),
            attributes: Vec::new(),
            self_closing: false,
            cur_name: String::new(),
            cur_value: String::new(),
            cur_start: start_pos,
            building_attr: false,
            start_pos,
        }
    }

    /// Commits the attribute currently being built, if any. Duplicate names
    /// keep the first occurrence; the duplicate is dropped and reported.
    fn commit_attr(&mut self, errors: &mut Vec<TokenizeError>) {
        if !self.building_attr {
            return;
        }
        self.building_attr = false;
        let name = std::mem::take(&mut self.cur_name);
        let value = std::mem::take(&mut self.cur_value);
        if self.attributes.iter().any(|a| a.name == name) {
            errors.push(TokenizeError {
                position: self.cur_start,
                message: format!(
                    "duplicate attribute name `{}`: the first occurrence is kept, this one is dropped",
                    name
                ),
            });
        } else {
            self.attributes.push(Attribute { name, value });
        }
    }
}

/// Incrementally built doctype token.
#[derive(Debug)]
struct DoctypeBuilder {
    name: Option<String>,
    public_id: Option<String>,
    system_id: Option<String>,
    force_quirks: bool,
    /// Whether whitespace was seen after the public identifier (before the
    /// system identifier).
    saw_space: bool,
}

impl DoctypeBuilder {
    fn new() -> Self {
        DoctypeBuilder {
            name: None,
            public_id: None,
            system_id: None,
            force_quirks: false,
            saw_space: false,
        }
    }
}

/// Active RAWTEXT/RCDATA mode set by [`Tokenizer::set_special_text_mode`].
#[derive(Debug, Clone)]
struct SpecialText {
    /// End tag name as supplied by the tree builder (used verbatim in the
    /// emitted [`Token::EndTag`]).
    end_tag_name: String,
    /// ASCII-lowercased end tag name, used for case-insensitive matching.
    folded: String,
    /// `true` = RCDATA (character references decoded), `false` = RAWTEXT.
    decode: bool,
}

/// A streaming HTML tokenizer over a `&str` input slice.
///
/// See the module documentation for the implemented subset and its status.
pub struct Tokenizer<'a> {
    source: &'a str,
    /// Byte offset of the next character to consume.
    pos: usize,
    state: State,
    /// Coalesced character data waiting to be emitted.
    char_buf: String,
    /// Tag currently being built, if any.
    tag: Option<TagBuilder>,
    /// Comment data currently being built.
    comment: String,
    /// Doctype currently being built, if any.
    doctype: Option<DoctypeBuilder>,
    /// A token that is already complete but must be emitted after buffered
    /// character data.
    pending: Option<Token>,
    /// Active RAWTEXT/RCDATA mode, if any.
    special: Option<SpecialText>,
    errors: Vec<TokenizeError>,
    /// Set once [`Token::EndOfFile`] has been returned.
    eof_emitted: bool,
}

impl<'a> Tokenizer<'a> {
    /// Creates a tokenizer over the given input.
    pub fn new(source: &'a str) -> Self {
        Tokenizer {
            source,
            pos: 0,
            state: State::Data,
            char_buf: String::new(),
            tag: None,
            comment: String::new(),
            doctype: None,
            pending: None,
            special: None,
            errors: Vec::new(),
            eof_emitted: false,
        }
    }

    /// Switches the tokenizer into special-text mode until `end_tag_name` is
    /// seen as an end tag.
    ///
    /// The tree builder calls this when it inserts raw-text or RCDATA
    /// elements (`script`, `style`, `textarea`, `title`, ...). With
    /// `decode_character_references` set the mode behaves like RCDATA
    /// (character references are decoded); otherwise like RAWTEXT.
    ///
    /// The tokenizer then emits the text up to the matching end tag as
    /// **one** [`Token::Character`], followed by a [`Token::EndTag`] whose
    /// name is `end_tag_name` exactly as supplied here. The matching end tag
    /// is `</` + `end_tag_name` (case-insensitive) followed by whitespace,
    /// `/`, `>`, or the end of the input. After the end tag the tokenizer
    /// returns to the data state and the mode is cleared. If the input ends
    /// first, the remaining text is emitted as one character token (no end
    /// tag) and an error is recorded.
    pub fn set_special_text_mode(&mut self, end_tag_name: &str, decode_character_references: bool) {
        self.special = Some(SpecialText {
            end_tag_name: end_tag_name.to_string(),
            folded: end_tag_name.to_ascii_lowercase(),
            decode: decode_character_references,
        });
        self.state = State::Data;
    }

    /// Returns the next token. After `EndOfFile` is returned, subsequent calls
    /// return `EndOfFile` as well.
    pub fn next_token(&mut self) -> Token {
        if self.eof_emitted {
            return Token::EndOfFile;
        }
        if let Some(token) = self.pending.take() {
            return token;
        }
        if self.special.is_some() {
            return self.next_special_text_token();
        }
        self.next_state_machine_token()
    }

    /// Returns the recoverable errors recorded so far.
    pub fn errors(&self) -> &[TokenizeError] {
        &self.errors
    }

    // ------------------------------------------------------------------
    // Small helpers
    // ------------------------------------------------------------------

    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn rest(&self) -> &str {
        &self.source[self.pos..]
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    /// Advances `n` bytes. Only used for ASCII runs ("DOCTYPE", "--").
    fn bump_n(&mut self, n: usize) {
        self.pos += n;
    }

    fn error(&mut self, position: usize, message: impl Into<String>) {
        self.errors.push(TokenizeError {
            position,
            message: message.into(),
        });
    }

    fn take_chars(&mut self) -> Token {
        Token::Character(std::mem::take(&mut self.char_buf))
    }

    /// Emits `token`, giving buffered character data priority so that text
    /// stays coalesced and keeps its position in the stream.
    fn emit(&mut self, token: Token) -> Token {
        if self.char_buf.is_empty() {
            token
        } else {
            self.pending = Some(token);
            self.take_chars()
        }
    }

    fn tag_mut(&mut self) -> &mut TagBuilder {
        self.tag.as_mut().expect("tag builder is present")
    }

    fn doctype_mut(&mut self) -> &mut DoctypeBuilder {
        self.doctype.as_mut().expect("doctype builder is present")
    }

    fn start_tag(&mut self, is_end_tag: bool) {
        self.tag = Some(TagBuilder::new(is_end_tag, self.pos));
    }

    fn drop_tag(&mut self) {
        self.tag = None;
    }

    /// Starts collecting a new attribute, committing any unfinished one.
    fn start_attr(&mut self) {
        let position = self.pos;
        let Self { tag, errors, .. } = self;
        let t = tag.as_mut().expect("tag builder is present");
        t.commit_attr(errors);
        t.building_attr = true;
        t.cur_name.clear();
        t.cur_value.clear();
        t.cur_start = position;
    }

    /// Finishes the current tag and returns the corresponding token.
    fn finish_tag(&mut self) -> Token {
        let Self { tag, errors, .. } = self;
        let mut t = tag.take().expect("tag builder is present");
        t.commit_attr(errors);
        if t.is_end_tag {
            if !t.attributes.is_empty() || t.self_closing {
                errors.push(TokenizeError {
                    position: t.start_pos,
                    message: "attributes or self-closing syntax on an end tag were ignored"
                        .to_string(),
                });
            }
            Token::EndTag { name: t.name }
        } else {
            Token::StartTag {
                name: t.name,
                attributes: t.attributes,
                self_closing: t.self_closing,
            }
        }
    }

    fn emit_doctype(&mut self) -> Token {
        let d = self.doctype.take().expect("doctype builder is present");
        let token = Token::Doctype {
            name: d.name,
            public_id: d.public_id,
            system_id: d.system_id,
            force_quirks: d.force_quirks,
        };
        self.emit(token)
    }

    fn emit_comment(&mut self) -> Token {
        let data = std::mem::take(&mut self.comment);
        self.emit(Token::Comment(data))
    }

    // ------------------------------------------------------------------
    // Character references
    // ------------------------------------------------------------------

    /// Consumes a character reference at `self.pos` (which points at `&`)
    /// and returns the decoded text, recording any problems.
    fn consume_char_reference(&mut self, in_attribute: bool) -> String {
        let base = self.pos;
        let (text, consumed, problems) = parse_char_reference(&self.source[base..], in_attribute);
        for (offset, message) in problems {
            self.error(base + offset, message);
        }
        self.pos = base + consumed;
        text
    }

    // ------------------------------------------------------------------
    // Special text mode (RAWTEXT / RCDATA)
    // ------------------------------------------------------------------

    fn next_special_text_token(&mut self) -> Token {
        if !self.char_buf.is_empty() {
            return self.take_chars();
        }
        let special = self.special.clone().expect("special text mode is active");
        let start = self.pos;
        let src = self.source;

        // Locate `</end_tag_name` followed by whitespace, `/`, `>` or EOF.
        let mut found: Option<usize> = None;
        let mut idx = start;
        while idx + 2 <= src.len() {
            match src[idx..].find("</") {
                None => break,
                Some(rel) => {
                    let lt = idx + rel;
                    let name_start = lt + 2;
                    let name_bytes = special.folded.as_bytes();
                    let src_bytes = src.as_bytes();
                    if src_bytes.len() >= name_start + name_bytes.len()
                        && src_bytes[name_start..name_start + name_bytes.len()]
                            .eq_ignore_ascii_case(name_bytes)
                    {
                        let after = name_start + name_bytes.len();
                        let terminator = match src[after..].chars().next() {
                            None => true, // EOF right after the name
                            Some(c) => is_html_space(c) || c == '/' || c == '>',
                        };
                        if terminator {
                            found = Some(lt);
                            break;
                        }
                    }
                    idx = lt + 1;
                }
            }
        }

        match found {
            Some(lt) => {
                let text = &src[start..lt];
                // Consume `</` + name, then the rest of the end tag up to `>`.
                self.pos = lt + 2 + special.folded.len();
                let mut junk = false;
                loop {
                    match self.peek() {
                        Some('>') => {
                            self.bump();
                            break;
                        }
                        Some(c) => {
                            if !is_html_space(c) && c != '/' {
                                junk = true;
                            }
                            self.bump();
                        }
                        None => {
                            // `</name` at end of input counts as the end tag
                            // by the documented rule of set_special_text_mode
                            // (no `>` needed at EOF).
                            break;
                        }
                    }
                }
                if junk {
                    self.error(
                        lt,
                        "unexpected content inside the end tag in special text mode (ignored)",
                    );
                }
                self.special = None;
                let end_token = Token::EndTag {
                    name: special.end_tag_name.clone(),
                };
                if text.is_empty() {
                    return end_token;
                }
                self.pending = Some(end_token);
                self.make_special_text(text, special.decode, start)
            }
            None => {
                self.pos = src.len();
                self.special = None;
                self.error(
                    start,
                    "end of input before the matching end tag in special text mode",
                );
                if start >= src.len() {
                    self.eof_emitted = true;
                    return Token::EndOfFile;
                }
                self.make_special_text(&src[start..], special.decode, start)
            }
        }
    }

    /// Turns a slice of special text into one character token, decoding
    /// character references iff `decode` (RCDATA).
    fn make_special_text(&mut self, text: &str, decode: bool, base: usize) -> Token {
        if decode {
            let mut errors = Vec::new();
            let out = decode_char_refs_in(text, base, &mut errors);
            self.errors.extend(errors);
            Token::Character(out)
        } else {
            Token::Character(text.to_string())
        }
    }

    // ------------------------------------------------------------------
    // The state machine
    // ------------------------------------------------------------------

    fn next_state_machine_token(&mut self) -> Token {
        loop {
            match self.state {
                State::Data => match self.peek() {
                    None => {
                        if !self.char_buf.is_empty() {
                            return self.take_chars();
                        }
                        self.eof_emitted = true;
                        return Token::EndOfFile;
                    }
                    Some('<') => {
                        self.bump();
                        self.state = State::TagOpen;
                    }
                    Some('&') => {
                        let text = self.consume_char_reference(false);
                        self.char_buf.push_str(&text);
                    }
                    Some(c) => {
                        self.bump();
                        self.char_buf.push(c);
                    }
                },

                State::TagOpen => match self.peek() {
                    Some('!') => {
                        self.bump();
                        self.state = State::MarkupDeclarationOpen;
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::EndTagOpen;
                    }
                    Some('?') => {
                        self.error(
                            self.pos,
                            "unexpected `?` instead of a tag name (bogus comment)",
                        );
                        self.start_tag_open_recovery();
                        self.state = State::BogusComment;
                    }
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.start_tag(false);
                        self.state = State::TagName;
                    }
                    None => {
                        self.error(self.pos, "end of input after `<`");
                        self.char_buf.push('<');
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "invalid first character of a tag name (the `<` is treated as text)",
                        );
                        self.char_buf.push('<');
                        self.state = State::Data;
                    }
                },

                State::EndTagOpen => match self.peek() {
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.start_tag(true);
                        self.state = State::TagName;
                    }
                    Some('>') => {
                        self.error(self.pos, "missing end tag name (`</>` was ignored)");
                        self.bump();
                        self.state = State::Data;
                    }
                    None => {
                        self.error(self.pos, "end of input after `</`");
                        self.char_buf.push_str("</");
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "invalid first character of a tag name after `</` (bogus comment)",
                        );
                        self.start_tag_open_recovery();
                        self.state = State::BogusComment;
                    }
                },

                State::TagName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        self.state = State::BeforeAttributeName;
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::SelfClosingStartTag;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    Some(c) if c.is_ascii_uppercase() => {
                        self.bump();
                        self.tag_mut().name.push(c.to_ascii_lowercase());
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in a tag name");
                        self.bump();
                        self.tag_mut().name.push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(c) => {
                        self.bump();
                        self.tag_mut().name.push(c);
                    }
                },

                State::BeforeAttributeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::SelfClosingStartTag;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    Some('=') => {
                        self.error(self.pos, "unexpected `=` before an attribute name");
                        self.start_attr();
                        self.bump();
                        self.tag_mut().cur_name.push('=');
                        self.state = State::AttributeName;
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.start_attr();
                        self.state = State::AttributeName;
                    }
                },

                State::AttributeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        self.state = State::AfterAttributeName;
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::SelfClosingStartTag;
                    }
                    Some('=') => {
                        self.bump();
                        self.state = State::BeforeAttributeValue;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    Some(c) if c.is_ascii_uppercase() => {
                        self.bump();
                        self.tag_mut().cur_name.push(c.to_ascii_lowercase());
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in an attribute name");
                        self.bump();
                        self.tag_mut().cur_name.push('\u{FFFD}');
                    }
                    Some(c @ ('"' | '\'' | '<')) => {
                        self.error(
                            self.pos,
                            format!("invalid character `{}` in an attribute name", c),
                        );
                        self.bump();
                        self.tag_mut().cur_name.push(c);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(c) => {
                        self.bump();
                        self.tag_mut().cur_name.push(c);
                    }
                },

                State::AfterAttributeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::SelfClosingStartTag;
                    }
                    Some('=') => {
                        self.bump();
                        self.state = State::BeforeAttributeValue;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.start_attr();
                        self.state = State::AttributeName;
                    }
                },

                State::BeforeAttributeValue => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('"') => {
                        self.bump();
                        self.state = State::AttributeValueDoubleQuoted;
                    }
                    Some('\'') => {
                        self.bump();
                        self.state = State::AttributeValueSingleQuoted;
                    }
                    Some('>') => {
                        self.error(self.pos, "missing attribute value");
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.state = State::AttributeValueUnquoted;
                    }
                },

                State::AttributeValueDoubleQuoted => match self.peek() {
                    Some('"') => {
                        self.bump();
                        let Self { tag, errors, .. } = self;
                        tag.as_mut().unwrap().commit_attr(errors);
                        self.state = State::AfterAttributeValueQuoted;
                    }
                    Some('&') => {
                        let text = self.consume_char_reference(true);
                        self.tag_mut().cur_value.push_str(&text);
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in an attribute value");
                        self.bump();
                        self.tag_mut().cur_value.push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(c) => {
                        self.bump();
                        self.tag_mut().cur_value.push(c);
                    }
                },

                State::AttributeValueSingleQuoted => match self.peek() {
                    Some('\'') => {
                        self.bump();
                        let Self { tag, errors, .. } = self;
                        tag.as_mut().unwrap().commit_attr(errors);
                        self.state = State::AfterAttributeValueQuoted;
                    }
                    Some('&') => {
                        let text = self.consume_char_reference(true);
                        self.tag_mut().cur_value.push_str(&text);
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in an attribute value");
                        self.bump();
                        self.tag_mut().cur_value.push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(c) => {
                        self.bump();
                        self.tag_mut().cur_value.push(c);
                    }
                },

                State::AttributeValueUnquoted => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        let Self { tag, errors, .. } = self;
                        tag.as_mut().unwrap().commit_attr(errors);
                        // Whitespace ends an unquoted value; the next
                        // attribute may follow immediately.
                        self.state = State::BeforeAttributeName;
                    }
                    Some('&') => {
                        let text = self.consume_char_reference(true);
                        self.tag_mut().cur_value.push_str(&text);
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in an attribute value");
                        self.bump();
                        self.tag_mut().cur_value.push('\u{FFFD}');
                    }
                    Some(c @ ('"' | '\'' | '<' | '=' | '`')) => {
                        self.error(
                            self.pos,
                            format!(
                                "unexpected character `{}` in an unquoted attribute value",
                                c
                            ),
                        );
                        self.bump();
                        self.tag_mut().cur_value.push(c);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(c) => {
                        self.bump();
                        self.tag_mut().cur_value.push(c);
                    }
                },

                State::AfterAttributeValueQuoted => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        self.state = State::BeforeAttributeName;
                    }
                    Some('/') => {
                        self.bump();
                        self.state = State::SelfClosingStartTag;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.error(self.pos, "missing whitespace between attributes");
                        self.state = State::BeforeAttributeName;
                    }
                },

                State::SelfClosingStartTag => match self.peek() {
                    Some('>') => {
                        self.bump();
                        self.tag_mut().self_closing = true;
                        self.state = State::Data;
                        let token = self.finish_tag();
                        return self.emit(token);
                    }
                    None => {
                        self.error(self.pos, "end of input inside a tag (the tag is dropped)");
                        self.drop_tag();
                        self.state = State::Data;
                    }
                    Some(_) => {
                        self.error(self.pos, "unexpected `/` in a tag (not self-closing)");
                        self.state = State::BeforeAttributeName;
                    }
                },

                State::BogusComment => match self.peek() {
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in a comment");
                        self.bump();
                        self.comment.push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(c) => {
                        self.bump();
                        self.comment.push(c);
                    }
                },

                State::MarkupDeclarationOpen => {
                    let rest = self.rest();
                    if rest.starts_with("--") {
                        self.bump_n(2);
                        self.comment.clear();
                        self.state = State::CommentStart;
                    } else if rest.len() >= 7
                        && rest.as_bytes()[..7].eq_ignore_ascii_case(b"DOCTYPE")
                    {
                        self.bump_n(7);
                        self.doctype = Some(DoctypeBuilder::new());
                        self.state = State::Doctype;
                    } else if rest.starts_with("[CDATA[") {
                        // CDATA sections require foreign-content context,
                        // which this tokenizer does not have; in HTML content
                        // the spec falls back to an incorrectly opened
                        // comment.
                        self.error(
                            self.pos,
                            "CDATA section outside foreign content (treated as a bogus comment)",
                        );
                        self.comment.clear();
                        self.state = State::BogusComment;
                    } else {
                        self.error(self.pos, "incorrectly opened comment after `<!`");
                        self.comment.clear();
                        self.state = State::BogusComment;
                    }
                }

                State::CommentStart => match self.peek() {
                    Some('-') => {
                        self.bump();
                        self.state = State::CommentStartDash;
                    }
                    Some('>') => {
                        self.error(self.pos, "abrupt closing of an empty comment");
                        self.bump();
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(_) => {
                        self.state = State::Comment;
                    }
                },

                State::CommentStartDash => match self.peek() {
                    Some('-') => {
                        self.bump();
                        self.state = State::CommentEnd;
                    }
                    Some('>') => {
                        self.error(self.pos, "abrupt closing of an empty comment");
                        self.bump();
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.comment.push('-');
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(_) => {
                        self.comment.push('-');
                        self.state = State::Comment;
                    }
                },

                State::Comment => match self.peek() {
                    Some('-') => {
                        self.bump();
                        self.state = State::CommentEndDash;
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in a comment");
                        self.bump();
                        self.comment.push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(c) => {
                        self.bump();
                        self.comment.push(c);
                    }
                },

                // One uncommitted trailing dash (`<!--a-`, `<!--a-b`...).
                State::CommentEndDash => match self.peek() {
                    Some('-') => {
                        self.bump();
                        self.state = State::CommentEnd;
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.comment.push('-');
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(_) => {
                        // The dash is part of the comment data; reconsume.
                        self.comment.push('-');
                        self.state = State::Comment;
                    }
                },

                // Two or more uncommitted trailing dashes (`<!--a--`,
                // `<!--a--->`, `<!--a--!>`...).
                State::CommentEnd => match self.peek() {
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some('-') => {
                        // Beyond two dashes every extra dash is comment data.
                        self.bump();
                        self.comment.push('-');
                    }
                    Some('!') => {
                        self.bump();
                        self.state = State::CommentEndBang;
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.comment.push_str("--");
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(_) => {
                        self.comment.push_str("--");
                        self.state = State::Comment;
                    }
                },

                State::CommentEndBang => match self.peek() {
                    Some('>') => {
                        // `--!>` closes the comment but is a parse error
                        // ("incorrectly-closed-comment" in the spec).
                        self.error(self.pos, "incorrectly closed comment (`--!>`)");
                        self.bump();
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a comment");
                        self.comment.push_str("--!");
                        self.state = State::Data;
                        return self.emit_comment();
                    }
                    Some(_) => {
                        // `--!` is part of the comment data; reconsume.
                        self.comment.push_str("--!");
                        self.state = State::Comment;
                    }
                },

                State::Doctype => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        self.state = State::BeforeDoctypeName;
                    }
                    Some('>') => {
                        self.error(self.pos, "missing DOCTYPE name");
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.error(self.pos, "missing whitespace after the DOCTYPE keyword");
                        self.state = State::BeforeDoctypeName;
                    }
                },

                State::BeforeDoctypeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('>') => {
                        self.error(self.pos, "missing DOCTYPE name");
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) if c.is_ascii_uppercase() => {
                        self.bump();
                        self.doctype_mut().name = Some(c.to_ascii_lowercase().to_string());
                        self.state = State::DoctypeName;
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in the DOCTYPE name");
                        self.bump();
                        self.doctype_mut().name = Some("\u{FFFD}".to_string());
                        self.state = State::DoctypeName;
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut().name = Some(c.to_string());
                        self.state = State::DoctypeName;
                    }
                },

                State::DoctypeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                        self.state = State::AfterDoctypeName;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) if c.is_ascii_uppercase() => {
                        self.bump();
                        self.doctype_mut()
                            .name
                            .get_or_insert_with(String::new)
                            .push(c.to_ascii_lowercase());
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character in the DOCTYPE name");
                        self.bump();
                        self.doctype_mut()
                            .name
                            .get_or_insert_with(String::new)
                            .push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut()
                            .name
                            .get_or_insert_with(String::new)
                            .push(c);
                    }
                },

                State::AfterDoctypeName => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        let rest = self.rest();
                        if rest.len() >= 6 && rest.as_bytes()[..6].eq_ignore_ascii_case(b"PUBLIC") {
                            self.bump_n(6);
                            self.state = State::BeforeDoctypePublicIdentifier;
                        } else if rest.len() >= 6
                            && rest.as_bytes()[..6].eq_ignore_ascii_case(b"SYSTEM")
                        {
                            self.bump_n(6);
                            self.state = State::BeforeDoctypeSystemIdentifier;
                        } else {
                            self.error(
                                self.pos,
                                "invalid character sequence after the DOCTYPE name",
                            );
                            self.doctype_mut().force_quirks = true;
                            self.state = State::BogusDoctype;
                        }
                    }
                },

                State::BeforeDoctypePublicIdentifier => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('"') => {
                        self.bump();
                        self.doctype_mut().public_id = Some(String::new());
                        self.state = State::DoctypePublicIdentifierDoubleQuoted;
                    }
                    Some('\'') => {
                        self.bump();
                        self.doctype_mut().public_id = Some(String::new());
                        self.state = State::DoctypePublicIdentifierSingleQuoted;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "missing quote before the DOCTYPE public identifier",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "missing quote before the DOCTYPE public identifier",
                        );
                        self.doctype_mut().force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                },

                State::DoctypePublicIdentifierDoubleQuoted => match self.peek() {
                    Some('"') => {
                        self.bump();
                        self.state = State::AfterDoctypePublicIdentifier;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "abrupt closing of the DOCTYPE (unterminated public identifier)",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('\0') => {
                        self.error(
                            self.pos,
                            "unexpected NULL character in the DOCTYPE public identifier",
                        );
                        self.bump();
                        self.doctype_mut()
                            .public_id
                            .get_or_insert_with(String::new)
                            .push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut()
                            .public_id
                            .get_or_insert_with(String::new)
                            .push(c);
                    }
                },

                State::DoctypePublicIdentifierSingleQuoted => match self.peek() {
                    Some('\'') => {
                        self.bump();
                        self.state = State::AfterDoctypePublicIdentifier;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "abrupt closing of the DOCTYPE (unterminated public identifier)",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('\0') => {
                        self.error(
                            self.pos,
                            "unexpected NULL character in the DOCTYPE public identifier",
                        );
                        self.bump();
                        self.doctype_mut()
                            .public_id
                            .get_or_insert_with(String::new)
                            .push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut()
                            .public_id
                            .get_or_insert_with(String::new)
                            .push(c);
                    }
                },

                State::AfterDoctypePublicIdentifier => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        // Whitespace may separate the public and system ids.
                        self.bump();
                        self.doctype_mut().saw_space = true;
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('"') | Some('\'') => {
                        if !self.doctype_mut().saw_space {
                            self.error(
                                self.pos,
                                "missing whitespace between the DOCTYPE public and system identifiers",
                            );
                        }
                        self.state = State::BeforeDoctypeSystemIdentifier;
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "unexpected character after the DOCTYPE public identifier",
                        );
                        self.doctype_mut().force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                },

                State::BeforeDoctypeSystemIdentifier => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('"') => {
                        self.bump();
                        self.doctype_mut().system_id = Some(String::new());
                        self.state = State::DoctypeSystemIdentifierDoubleQuoted;
                    }
                    Some('\'') => {
                        self.bump();
                        self.doctype_mut().system_id = Some(String::new());
                        self.state = State::DoctypeSystemIdentifierSingleQuoted;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "missing quote before the DOCTYPE system identifier",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "missing quote before the DOCTYPE system identifier",
                        );
                        self.doctype_mut().force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                },

                State::DoctypeSystemIdentifierDoubleQuoted => match self.peek() {
                    Some('"') => {
                        self.bump();
                        self.state = State::AfterDoctypeSystemIdentifier;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "abrupt closing of the DOCTYPE (unterminated system identifier)",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('\0') => {
                        self.error(
                            self.pos,
                            "unexpected NULL character in the DOCTYPE system identifier",
                        );
                        self.bump();
                        self.doctype_mut()
                            .system_id
                            .get_or_insert_with(String::new)
                            .push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut()
                            .system_id
                            .get_or_insert_with(String::new)
                            .push(c);
                    }
                },

                State::DoctypeSystemIdentifierSingleQuoted => match self.peek() {
                    Some('\'') => {
                        self.bump();
                        self.state = State::AfterDoctypeSystemIdentifier;
                    }
                    Some('>') => {
                        self.error(
                            self.pos,
                            "abrupt closing of the DOCTYPE (unterminated system identifier)",
                        );
                        self.bump();
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('\0') => {
                        self.error(
                            self.pos,
                            "unexpected NULL character in the DOCTYPE system identifier",
                        );
                        self.bump();
                        self.doctype_mut()
                            .system_id
                            .get_or_insert_with(String::new)
                            .push('\u{FFFD}');
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(c) => {
                        self.bump();
                        self.doctype_mut()
                            .system_id
                            .get_or_insert_with(String::new)
                            .push(c);
                    }
                },

                State::AfterDoctypeSystemIdentifier => match self.peek() {
                    Some(c) if is_html_space(c) => {
                        self.bump();
                    }
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.error(
                            self.pos,
                            "unexpected character after the DOCTYPE system identifier",
                        );
                        self.doctype_mut().force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                },

                State::BogusDoctype => match self.peek() {
                    Some('>') => {
                        self.bump();
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some('\0') => {
                        self.error(self.pos, "unexpected NULL character after a DOCTYPE");
                        self.bump();
                    }
                    None => {
                        self.error(self.pos, "end of input inside a DOCTYPE");
                        self.doctype_mut().force_quirks = true;
                        self.state = State::Data;
                        return self.emit_doctype();
                    }
                    Some(_) => {
                        self.bump();
                    }
                },
            }
        }
    }

    /// Enters a bogus comment after a failed tag-open (for `<?` and `</x`
    /// style garbage): the comment data starts empty and collects everything
    /// up to `>`.
    fn start_tag_open_recovery(&mut self) {
        self.comment.clear();
        self.drop_tag();
    }
}

// ----------------------------------------------------------------------
// Character reference decoding (shared by data state, attribute values
// and RCDATA). This stands in for the spec's individual
// CharacterReference/NamedCharacterReference/NumericCharacterReference*
// states; see the module docs.
// ----------------------------------------------------------------------

/// Decodes every character reference in `s` (RCDATA / slice contexts).
///
/// `base` is the byte offset of `s` inside the original input, used for
/// error positions.
fn decode_char_refs_in(s: &str, base: usize, errors: &mut Vec<TokenizeError>) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        if s.as_bytes()[i] == b'&' {
            let (text, consumed, problems) = parse_char_reference(&s[i..], false);
            for (offset, message) in problems {
                errors.push(TokenizeError {
                    position: base + i + offset,
                    message,
                });
            }
            out.push_str(&text);
            i += consumed.max(1);
        } else {
            let c = s[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// Parses one character reference at the start of `s` (which begins with
/// `&`). Returns the text to emit, the number of bytes consumed, and the
/// problems found (byte offsets relative to the start of `s`).
///
/// The returned text is the literal input when no reference is recognized,
/// so callers can simply append it.
fn parse_char_reference(s: &str, in_attribute: bool) -> (String, usize, Vec<(usize, String)>) {
    let mut problems: Vec<(usize, String)> = Vec::new();
    let bytes = s.as_bytes();

    // Numeric reference: `&#...` / `&#x...`.
    if bytes.len() >= 2 && bytes[1] == b'#' {
        let hex = bytes.len() >= 3 && (bytes[2] == b'x' || bytes[2] == b'X');
        let digits_begin = if hex { 3 } else { 2 };
        let radix: u64 = if hex { 16 } else { 10 };
        let mut value: u64 = 0;
        let mut overflow = false;
        let mut i = digits_begin;
        while i < bytes.len() {
            let digit = match bytes[i] {
                b @ b'0'..=b'9' => (b - b'0') as u64,
                b @ b'a'..=b'f' if hex => (b - b'a' + 10) as u64,
                b @ b'A'..=b'F' if hex => (b - b'A' + 10) as u64,
                _ => break,
            };
            if !overflow {
                value = value.saturating_mul(radix).saturating_add(digit);
                if value > 0x10FFFF {
                    value = 0x110000; // marker: above the Unicode range
                    overflow = true;
                }
            }
            i += 1;
        }
        if i == digits_begin {
            problems.push((
                0,
                "absence of digits in a numeric character reference (left as literal text)"
                    .to_string(),
            ));
            return (s[..digits_begin].to_string(), digits_begin, problems);
        }
        let mut consumed = i;
        if i < bytes.len() && bytes[i] == b';' {
            consumed += 1;
        } else {
            problems.push((
                i,
                "missing semicolon after a numeric character reference".to_string(),
            ));
        }
        let (ch, problem) = map_numeric_reference(value);
        if let Some(problem) = problem {
            problems.push((i, problem.to_string()));
        }
        return (ch.to_string(), consumed, problems);
    }

    // Named reference: `&name;` / `&name`. Identifiers are ASCII
    // alphanumeric with an optional trailing `;`, so the spec's longest
    // match over the named character reference table is either `word;`
    // (semicolon form) or the longest legacy entity that is a prefix of
    // `word`.
    if bytes.len() >= 2 && bytes[1].is_ascii_alphanumeric() {
        let mut i = 1;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let word = &s[1..i];

        // Semicolon form first: it is always the longest possible match
        // (e.g. `&notin;` is U+2209, not the legacy `not` + `in;`).
        if i < bytes.len() && bytes[i] == b';' {
            if let Some(entity) = crate::entities_data::lookup(&s[1..i + 1]) {
                return (entity.replacement_text(), i + 1, problems);
            }
        }

        // Legacy entity without `;`: longest legacy prefix of `word`
        // (e.g. `&notit;` decodes as `not` + `it;` -> U+00AC + `it;`).
        if let Some(entity) = crate::entities_data::lookup_longest_legacy_prefix(word) {
            let matched = 1 + entity.name.len();
            let next = bytes.get(matched).copied();
            let quirk_next = match next {
                Some(b'=') => true,
                Some(c) => c.is_ascii_alphanumeric(),
                None => false,
            };
            // Historical quirk: inside attribute values a legacy reference
            // not terminated by `;` and followed by `=` or an alphanumeric
            // character is not a reference at all (and no error is recorded).
            if in_attribute && quirk_next {
                return (s[..matched].to_string(), matched, problems);
            }
            problems.push((
                matched,
                "missing semicolon after a named character reference".to_string(),
            ));
            return (entity.replacement_text(), matched, problems);
        }

        // Unknown named reference: stays literal. The spec's ambiguous
        // ampersand state records `unknown named character reference` when
        // the unknown name is immediately followed by `;`; the `;` itself is
        // left unconsumed and emitted as literal text by the caller.
        if bytes.get(i).copied() == Some(b';') {
            problems.push((i, "unknown named character reference".to_string()));
        }
        return (s[..i].to_string(), i, problems);
    }

    // `&` not followed by `#` or an ASCII alphanumeric: literal.
    ("&".to_string(), 1, problems)
}

/// Maps a numeric reference value to its replacement character and, when
/// applicable, the problem to record.
fn map_numeric_reference(value: u64) -> (char, Option<&'static str>) {
    if value == 0 {
        return (
            '\u{FFFD}',
            Some("a numeric character reference to U+0000 (NULL) was replaced with U+FFFD"),
        );
    }
    if value > 0x10FFFF {
        return (
            '\u{FFFD}',
            Some("a character reference outside the Unicode range was replaced with U+FFFD"),
        );
    }
    let v = value as u32;
    if (0xD800..=0xDFFF).contains(&v) {
        return (
            '\u{FFFD}',
            Some("a surrogate character reference was replaced with U+FFFD"),
        );
    }
    if (0xFDD0..=0xFDEF).contains(&v) || (v & 0xFFFE) == 0xFFFE {
        return (
            char::from_u32(v).unwrap_or('\u{FFFD}'),
            Some("a noncharacter character reference was used"),
        );
    }
    if (0x80..=0x9F).contains(&v) {
        // The spec's C1 control-code remapping table (Windows-1252 style).
        let mapped = match v {
            0x80 => '€',
            0x82 => '‚',
            0x83 => 'ƒ',
            0x84 => '„',
            0x85 => '…',
            0x86 => '†',
            0x87 => '‡',
            0x88 => 'ˆ',
            0x89 => '‰',
            0x8A => 'Š',
            0x8B => '‹',
            0x8C => 'Œ',
            0x8E => 'Ž',
            0x91 => '\'',
            0x92 => '\'',
            0x93 => '"',
            0x94 => '"',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            0x98 => '˜',
            0x99 => '™',
            0x9A => 'š',
            0x9B => '›',
            0x9C => 'œ',
            0x9E => 'ž',
            0x9F => 'Ÿ',
            _ => char::from_u32(v).unwrap(),
        };
        return (
            mapped,
            Some("a control character reference (C1 code point) was used"),
        );
    }
    // Control characters other than ASCII whitespace are a parse error (the
    // reference is still decoded): C0 controls except TAB/LF/FF/CR, plus
    // U+007F DEL, which the WHATWG spec also counts as a control.
    if (v < 0x20 || v == 0x7F) && !matches!(v, 0x09 | 0x0A | 0x0C | 0x0D) {
        return (
            char::from_u32(v).unwrap(),
            Some("a control character reference was used"),
        );
    }
    (char::from_u32(v).unwrap_or('\u{FFFD}'), None)
}
