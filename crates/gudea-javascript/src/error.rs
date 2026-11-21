//! Syntax errors for the GUDEA JavaScript engine.
//!
//! Every tokenizer and parser diagnostic is a [`SyntaxError`] carrying a
//! machine-readable [`SyntaxErrorKind`], a [`Span`] (byte offsets into the
//! source), and a human-readable message. Parsing stops at the first error
//! (v1 decision; multi-error recovery is **Planned**).
//!
//! # Coverage and status
//!
//! - `SyntaxError` with kind + byte span + message — **Implemented and tested**.
//! - Lexical errors (unterminated literals, bad escapes, bad numbers) —
//!   **Implemented and tested**.
//! - Parse errors with spans on the offending token — **Implemented and tested**.
//! - Error recovery (collect multiple errors, re-sync) — **Planned**.
//! - Machine-readable error codes / suggestions — **Planned**.

use crate::span::Span;
use std::fmt;

/// Category of a [`SyntaxError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxErrorKind {
    /// String literal not terminated before end of line / end of input.
    UnterminatedString,
    /// Template literal not terminated before end of input.
    UnterminatedTemplate,
    /// `/* ... */` comment not terminated.
    UnterminatedComment,
    /// Regular-expression literal not terminated before end of line / input.
    UnterminatedRegex,
    /// Malformed numeric literal (bad digits, separators, exponent, suffix).
    InvalidNumber,
    /// Numeric literal immediately followed by an identifier start or digit.
    NumberFollowedByIdent,
    /// Malformed escape sequence in a string or identifier.
    InvalidEscape,
    /// A reserved word spelled with unicode escapes (e.g. `\u0069f`).
    EscapedReservedWord,
    /// Invalid regular-expression flags (unknown letter or duplicate).
    InvalidRegexFlags,
    /// Character that cannot start any token.
    UnexpectedChar,
    /// Token not allowed at this position by any grammar production.
    UnexpectedToken,
    /// Input ended in the middle of a production.
    UnexpectedEof,
    /// Expression used where the grammar requires an assignable target.
    InvalidAssignmentTarget,
    /// Malformed destructuring / rest placement.
    InvalidDestructuring,
    /// `??` mixed with `||`/`&&` without parentheses.
    MixingNullishLogical,
    /// Feature used that only Annex B web-compat grammar allows, in a
    /// context where it is not accepted (see module docs).
    AnnexBViolation,
    /// Legacy octal literal/escape in strict-mode code.
    StrictModeViolation,
    /// Misplaced construct (e.g. `return` outside a function, bad label).
    Misplaced,
    /// Nesting depth or input budget exceeded (hardening limit).
    DepthLimit,
    /// Source larger than 4 GiB (span offsets are `u32`).
    SourceTooLarge,
}

/// A single JavaScript syntax error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// Machine-readable category.
    pub kind: SyntaxErrorKind,
    /// Byte span in the source where the problem is.
    pub span: Span,
    /// Human-readable description; diagnostic text, not a stable API.
    pub message: String,
}

impl SyntaxError {
    /// Create an error of `kind` at `span` with `message`.
    pub fn new(kind: SyntaxErrorKind, span: Span, message: impl Into<String>) -> Self {
        SyntaxError {
            kind,
            span,
            message: message.into(),
        }
    }
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SyntaxError at byte {}: {}",
            self.span.start, self.message
        )
    }
}

impl std::error::Error for SyntaxError {}
