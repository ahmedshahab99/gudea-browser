//! Syntax errors for the GUDEA JavaScript engine.
//!
//! Every tokenizer and parser diagnostic is a [`SyntaxError`] carrying a
//! machine-readable [`SyntaxErrorKind`], a [`Span`] (byte offsets into the
//! source), and a human-readable message. Parsing stops at the first error
//! (v1 decision; multi-error recovery is **Planned**).
//!
//! # Coverage and status
//!
//! - Errors: [`SyntaxError`] with kind + byte span + message; parsing
//!   stops at the first error.
//! - Lexical errors (unterminated literals, bad escapes, bad numbers) —
//!   **Implemented and tested**.
//! - Parse errors with spans on the offending token — **Implemented and tested**.
//! - Runtime errors: [`JsError`] with kind + message + byte span and
//!   source-derived line/column — **Implemented and tested**. Thrown JS
//!   values ([`JsErrorKind::Thrown`]) are distinguished from engine errors;
//!   engine limitation errors ([`JsErrorKind::Internal`]) are deliberately
//!   not catchable.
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

// ---------------------------------------------------------------------------
// Runtime errors (interpreter)
// ---------------------------------------------------------------------------

use crate::value::Value;

/// Why a coroutine suspended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendKind {
    /// An `await` expression; resumption is scheduled as a microtask.
    Await,
    /// A plain `yield` expression; resumption is driven by `iterator.next()`.
    Yield,
    /// A `yield*` delegation step; the driver advances the delegated iterator.
    YieldDelegate,
}

/// Control-flow payload carried by a coroutine suspension.
///
/// This is an *internal* signal: it unwinds the AST-walking evaluator to the
/// coroutine driver, which stores the execution trace and arranges a resumption.
/// It is never exposed as a JavaScript error and is never catchable.
#[derive(Debug, Clone)]
pub struct SuspendSignal {
    /// Which construct suspended.
    pub kind: SuspendKind,
    /// The value to deliver to the caller (`await` operand / yielded value).
    pub value: Value,
    /// Execution-trace step id of the suspending expression node.
    pub node_id: usize,
}

/// Category of a runtime [`JsError`].
///
/// `Thrown` is a user `throw` of **any** value and is fully catchable. The
/// named kinds mimic the standard JS error types and are catchable (the
/// interpreter turns them into error objects with `name`/`message` inside
/// `catch`). `Internal` marks engine limitations (unsupported, **Planned**
/// features) and is deliberately **not catchable** — `try`/`catch` can never
/// silently swallow a missing engine feature. `Suspend` and `CoroutineReturn`
/// are *internal coroutine control flow*, never visible to JavaScript.
#[derive(Debug, Clone)]
pub enum JsErrorKind {
    /// User `throw <value>` — the value is preserved verbatim.
    Thrown(Value),
    /// Unbound identifier read / TDZ access (catchable as `ReferenceError`).
    ReferenceError,
    /// Wrong-type operation (catchable as `TypeError`).
    TypeError,
    /// Out-of-range value (catchable as `RangeError`).
    RangeError,
    /// Runtime syntax problem (catchable as `SyntaxError`).
    SyntaxError,
    /// Unsupported feature / engine limitation (**not** catchable).
    Internal,
    /// Internal: a coroutine suspended at `await`/`yield` (not catchable).
    Suspend(SuspendSignal),
    /// Internal: generator `.return(v)` abrupt completion (not catchable).
    CoroutineReturn(Value),
}

/// A runtime JavaScript error: message + source location + kind.
///
/// Line/column are computed from the AST node's [`Span`] (byte offsets) at
/// error-creation time by scanning the source — the persistent `LineMap`
/// index of `span.rs` remains **Planned**. When no span is available the
/// location is `1:1`.
#[derive(Debug, Clone)]
pub struct JsError {
    /// Error category (see [`JsErrorKind`]).
    pub kind: JsErrorKind,
    /// Human-readable message (diagnostic text, not a stable API).
    pub message: String,
    /// Byte span of the offending construct.
    pub span: Span,
    /// 1-based line number.
    pub line: u32,
    /// 1-based column (counted in characters).
    pub column: u32,
}

/// Compute 1-based line/column (in characters) of a byte offset in `src`.
pub fn line_col_at(src: &str, offset: u32) -> (u32, u32) {
    let off = (offset as usize).min(src.len());
    let mut line = 1u32;
    let mut col = 1u32;
    for (i, c) in src.char_indices() {
        if i >= off {
            break;
        }
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

impl JsError {
    /// Build an error, resolving line/column against `src` is done by the
    /// interpreter ([`JsError::at`]); this constructor records `1:1`.
    pub fn new(kind: JsErrorKind, message: impl Into<String>, span: Span) -> JsError {
        JsError {
            kind,
            message: message.into(),
            span,
            line: 1,
            column: 1,
        }
    }

    /// Attach source-derived line/column to this error.
    pub fn at(mut self, src: &str) -> JsError {
        let (line, col) = line_col_at(src, self.span.start);
        self.line = line;
        self.column = col;
        self
    }

    /// User-thrown value.
    pub fn thrown(value: Value, span: Span) -> JsError {
        let message = value
            .to_js_string()
            .unwrap_or_else(|_| "<unprintable>".into());
        JsError::new(JsErrorKind::Thrown(value), message, span)
    }

    /// `TypeError`.
    pub fn type_error(message: impl Into<String>, span: Span) -> JsError {
        JsError::new(JsErrorKind::TypeError, message, span)
    }

    /// `ReferenceError`.
    pub fn reference(message: impl Into<String>, span: Span) -> JsError {
        JsError::new(JsErrorKind::ReferenceError, message, span)
    }

    /// `RangeError`.
    pub fn range_error(message: impl Into<String>, span: Span) -> JsError {
        JsError::new(JsErrorKind::RangeError, message, span)
    }

    /// Unsupported-feature error (never catchable).
    pub fn internal(message: impl Into<String>, span: Span) -> JsError {
        JsError::new(JsErrorKind::Internal, message, span)
    }

    /// True when `try`/`catch` may catch this error.
    pub fn is_catchable(&self) -> bool {
        !matches!(
            self.kind,
            JsErrorKind::Internal | JsErrorKind::Suspend(_) | JsErrorKind::CoroutineReturn(_)
        )
    }

    /// Error name as it appears on the error object (`catch (e)` values).
    pub fn error_name(&self) -> &'static str {
        match self.kind {
            JsErrorKind::Thrown(_) => "Error",
            JsErrorKind::ReferenceError => "ReferenceError",
            JsErrorKind::TypeError => "TypeError",
            JsErrorKind::RangeError => "RangeError",
            JsErrorKind::SyntaxError => "SyntaxError",
            JsErrorKind::Internal => "InternalError",
            JsErrorKind::Suspend(_) | JsErrorKind::CoroutineReturn(_) => "InternalError",
        }
    }

    /// Convert a parse-time [`SyntaxError`] into a runtime-style error.
    pub fn from_syntax(e: &SyntaxError, src: &str) -> JsError {
        JsError::new(JsErrorKind::SyntaxError, e.message.clone(), e.span).at(src)
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {}:{}: {}",
            self.error_name(),
            self.line,
            self.column,
            self.message
        )
    }
}

impl std::error::Error for JsError {}
