//! HTML token model — **frozen contract**.
//!
//! The token vocabulary produced by [`crate::Tokenizer`] and consumed by
//! [`crate::tree_builder`]. This file is the interface between the tokenizer
//! and the tree builder and must stay stable.

/// An HTML tag attribute (name/value pair as produced by the tokenizer).
///
/// Names are lowercased by the tokenizer for HTML documents; values are
/// character-reference-decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

/// An HTML token, as defined by the WHATWG HTML tokenizer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// `<!DOCTYPE ...>` — a doctype token.
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
    /// `<tag attr="value">` or `<tag />`.
    StartTag {
        name: String,
        attributes: Vec<Attribute>,
        self_closing: bool,
    },
    /// `</tag>`.
    EndTag { name: String },
    /// `<!-- ... -->`.
    Comment(String),
    /// A run of character data.
    ///
    /// Consecutive text is coalesced into as few tokens as possible.
    Character(String),
    /// The end of the input stream. Emitted exactly once by `next_token`.
    EndOfFile,
}

/// A recoverable tokenizer error (the tokenizer always recovers per spec).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenizeError {
    /// Byte offset in the input where the error was detected.
    pub position: usize,
    /// Human-readable description.
    pub message: String,
}
