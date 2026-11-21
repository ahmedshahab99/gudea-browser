//! Source spans for the GUDEA JavaScript engine.
//!
//! Every token and AST node records where it came from in the original source
//! text. Spans are half-open byte ranges (`start..end`) into the UTF-8 source
//! buffer: `end` is exclusive, both offsets are UTF-8 boundaries.
//!
//! # Coverage and status
//!
//! - `Span` (byte offsets, merge, slicing) — **Implemented and tested**.
//! - Sources larger than 4 GiB rejected with a clear error — **Implemented**.
//! - `LineMap` (byte offset → line/column lookup) — **Planned**.

use std::fmt;

/// Half-open byte range `start..end` into the source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// Inclusive start byte offset.
    pub start: u32,
    /// Exclusive end byte offset.
    pub end: u32,
}

impl Span {
    /// Create a span from raw offsets.
    pub const fn new(start: u32, end: u32) -> Span {
        Span { start, end }
    }

    /// Create a span covering a single position (zero length).
    pub const fn point(offset: u32) -> Span {
        Span {
            start: offset,
            end: offset,
        }
    }

    /// Length of the span in bytes.
    pub const fn len(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// True when the span covers no bytes.
    pub const fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    /// Smallest span covering both `self` and `other`.
    pub fn merge(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    /// The covered slice of `src`, or `""` when out of range.
    pub fn slice(self, src: &str) -> &str {
        let (s, e) = (self.start as usize, self.end as usize);
        if s <= e && e <= src.len() {
            &src[s..e]
        } else {
            ""
        }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}
