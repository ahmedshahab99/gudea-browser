//! Parse errors for the GUDEA CSS engine.
//!
//! Every tokenizer and parser diagnostic is a [`ParseError`] carrying the
//! byte offset into the source text where the problem was detected, plus a
//! human-readable message. Errors never abort parsing: the parser records
//! them and continues with the CSS error-recovery rules (drop the invalid
//! declaration/rule, keep going).
//!
//! # Coverage and status
//!
//! - `ParseError` (byte position + message) — **Implemented and tested**.
//! - Error aggregation from tokenizer and parser — **Implemented and tested**.
//! - Rich error kinds/codes (machine-readable categories) — **Planned**.

use std::fmt;

/// A single CSS parse error.
///
/// `position` is a byte offset into the original source string. `message`
/// describes what was wrong; it is diagnostic text, not a stable API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset into the source text.
    pub position: usize,
    /// Human-readable description of the problem.
    pub message: String,
}

impl ParseError {
    /// Create a parse error at `position`.
    pub fn new(position: usize, message: impl Into<String>) -> Self {
        ParseError {
            position,
            message: message.into(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CSS parse error at byte {}: {}",
            self.position, self.message
        )
    }
}

impl std::error::Error for ParseError {}
