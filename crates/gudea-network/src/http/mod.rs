//! HTTP/1.1 messaging: request/response model, wire parsing and
//! serialization.
//!
//! **Status: Implemented and tested** for HTTP/1.1 message parsing,
//! serialization, body framing (`Content-Length`, `chunked`,
//! connection-close), trailers, and connection-persistence metadata.
//! HTTP/2 lives in [`crate::h2`] (not here); HTTP/3, TLS in this module and
//! transfer codings other than `chunked` remain **Planned**.
//!
//! # Coverage
//!
//! * `Headers` — case-insensitive field names, ordered multi-value
//!   semantics. **Implemented and tested.**
//! * `Request` / `Response` — start-line parts, headers, body (`Vec<u8>`),
//!   trailers. **Implemented and tested.**
//! * `parse_request` / `parse_response` — real wire-format parsing:
//!   `obs-fold` and whitespace-before-colon rejected per modern rules,
//!   `Content-Length` framing validated, `Transfer-Encoding: chunked`
//!   decoded (chunk extensions, trailers), connection-close framing for
//!   responses, no-body statuses (1xx/204/304). **Implemented and tested.**
//! * `write_request` / `write_response` — serialization with framing
//!   normalization; round-trip `parse(serialize(msg)) == msg`.
//!   **Implemented and tested.**
//! * `connection_persistence` — keep-alive semantics from the `Connection`
//!   header as metadata. **Implemented and tested.**
//! * Transfer codings other than `chunked` (e.g. `gzip`), header
//!   de-duplication of `Set-Cookie`, message size limits — **Planned**.

use std::fmt;

pub mod framing;
pub mod headers;
pub mod message;
pub mod parse;
pub mod serialize;

#[cfg(test)]
mod roundtrip_tests;
#[cfg(test)]
mod tests;

pub use framing::{header_framing, status_allows_body, HeaderFraming};
pub use headers::Headers;
pub use message::{reason_phrase, Request, Response};
pub use parse::{message_completeness, parse_request, parse_response};
pub use serialize::{write_request, write_response};

/// HTTP protocol version. HTTP/0.9 and HTTP/2 preface strings are rejected
/// with [`HttpError::UnsupportedVersion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpVersion {
    Http10,
    Http11,
}

impl HttpVersion {
    /// The wire form, e.g. `"HTTP/1.1"`.
    pub fn as_str(self) -> &'static str {
        match self {
            HttpVersion::Http10 => "HTTP/1.0",
            HttpVersion::Http11 => "HTTP/1.1",
        }
    }

    /// Parse a version token from a start line.
    pub fn parse(s: &str) -> Result<Self, HttpError> {
        match s {
            "HTTP/1.0" => Ok(HttpVersion::Http10),
            "HTTP/1.1" => Ok(HttpVersion::Http11),
            other => Err(HttpError::UnsupportedVersion(other.to_string())),
        }
    }
}

impl fmt::Display for HttpVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// HTTP request method. Standard methods are named variants; anything else
/// is preserved as an extension method (validated as an RFC 7230 `token`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Connect,
    Options,
    Trace,
    Patch,
    Extension(String),
}

impl Method {
    /// The wire form (uppercase for the standard methods).
    pub fn as_str(&self) -> &str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            Method::Connect => "CONNECT",
            Method::Options => "OPTIONS",
            Method::Trace => "TRACE",
            Method::Patch => "PATCH",
            Method::Extension(s) => s.as_str(),
        }
    }

    /// Parse a method token; validates RFC 7230 `token` syntax.
    pub fn parse(s: &str) -> Result<Self, HttpError> {
        if s.is_empty() || !s.bytes().all(crate::http::parse::is_tchar) {
            return Err(HttpError::InvalidMethod(s.to_string()));
        }
        Ok(match s {
            "GET" => Method::Get,
            "HEAD" => Method::Head,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "DELETE" => Method::Delete,
            "CONNECT" => Method::Connect,
            "OPTIONS" => Method::Options,
            "TRACE" => Method::Trace,
            "PATCH" => Method::Patch,
            other => Method::Extension(other.to_string()),
        })
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which kind of message a buffer is expected to hold; used by
/// [`message_completeness`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Request,
    Response,
}

/// How the message body is framed on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyFraming {
    /// No body (requests without framing headers; 1xx/204/304 responses).
    Empty,
    /// `Content-Length: n` — exactly `n` octets.
    ContentLength(u64),
    /// `Transfer-Encoding: chunked`.
    Chunked,
    /// Body runs until the connection closes (responses without framing
    /// headers that may carry a body).
    CloseDelimited,
}

/// Connection persistence as metadata derived from the `Connection` header
/// (RFC 7230 §6.3): HTTP/1.1 defaults to keep-alive, HTTP/1.0 to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persistence {
    KeepAlive,
    Close,
}

/// Compute connection persistence from the version and `Connection` header
/// tokens.
pub fn connection_persistence(version: HttpVersion, headers: &Headers) -> Persistence {
    let mut close = false;
    let mut keep_alive = false;
    for value in headers.get_all("connection") {
        for token in value.split(',') {
            let token = token.trim();
            if token.eq_ignore_ascii_case("close") {
                close = true;
            } else if token.eq_ignore_ascii_case("keep-alive") {
                keep_alive = true;
            }
        }
    }
    match version {
        HttpVersion::Http11 => {
            if close {
                Persistence::Close
            } else {
                Persistence::KeepAlive
            }
        }
        HttpVersion::Http10 => {
            if keep_alive && !close {
                Persistence::KeepAlive
            } else {
                Persistence::Close
            }
        }
    }
}

/// Readiness of a byte buffer to hold a complete message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completeness {
    /// More bytes needed (or, for close-delimited framing, see
    /// [`Completeness::NeedsEof`]).
    Incomplete,
    /// A complete message occupies the first `.0` bytes of the buffer.
    Complete(usize),
    /// Framing is connection-close; the message is complete only at EOF.
    NeedsEof,
}

/// Typed errors for HTTP/1.1 parsing and serialization. Malformed input is
/// always reported as one of these variants — never as a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The buffer does not yet hold a complete message (or ends mid-message).
    Incomplete,
    /// The start line is missing parts, has extra parts, or empty parts.
    MalformedStartLine,
    /// The HTTP version token is not `HTTP/1.0` or `HTTP/1.1`.
    UnsupportedVersion(String),
    /// The method is not an RFC 7230 `token`.
    InvalidMethod(String),
    /// The request target is empty or contains spaces/control octets.
    InvalidTarget,
    /// The status code is not exactly three digits in `100..=599`.
    InvalidStatusCode,
    /// The reason phrase contains control octets.
    InvalidReasonPhrase,
    /// A header line used obsolete line folding (`obs-fold`); rejected per
    /// RFC 7230 §3.2.4 modern rules.
    ObsFoldRejected,
    /// A header line has no `:` separator.
    MalformedHeaderLine,
    /// The header field name is empty or not an RFC 7230 `token`.
    InvalidHeaderName(String),
    /// Whitespace between the field name and the `:` (rejected per
    /// RFC 7230 §3.2.4).
    WhitespaceBeforeColon,
    /// The header field value contains forbidden control octets.
    InvalidHeaderValue,
    /// A `Content-Length` value is not entirely ASCII digits.
    InvalidContentLength(String),
    /// Several distinct `Content-Length` values were present.
    MultipleContentLengths,
    /// Both `Content-Length` and `Transfer-Encoding` were present
    /// (request-smuggling hazard; always rejected).
    AmbiguousFraming,
    /// A `Transfer-Encoding` coding other than `chunked` (unsupported).
    UnsupportedTransferEncoding(String),
    /// A chunk-size line is not valid hexadecimal (or overflows).
    InvalidChunkSize(String),
    /// Chunk data is not followed by CRLF.
    ChunkDataMismatch,
    /// A `Content-Length` body is shorter than the declared length.
    TruncatedBody { expected: u64, available: usize },
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Incomplete => write!(f, "incomplete HTTP message"),
            HttpError::MalformedStartLine => write!(f, "malformed HTTP start line"),
            HttpError::UnsupportedVersion(v) => write!(f, "unsupported HTTP version {v:?}"),
            HttpError::InvalidMethod(m) => write!(f, "invalid HTTP method {m:?}"),
            HttpError::InvalidTarget => write!(f, "invalid request target"),
            HttpError::InvalidStatusCode => write!(f, "invalid HTTP status code"),
            HttpError::InvalidReasonPhrase => write!(f, "invalid HTTP reason phrase"),
            HttpError::ObsFoldRejected => {
                write!(f, "obsolete header line folding (obs-fold) rejected")
            }
            HttpError::MalformedHeaderLine => write!(f, "header line without ':' separator"),
            HttpError::InvalidHeaderName(n) => write!(f, "invalid header field name {n:?}"),
            HttpError::WhitespaceBeforeColon => {
                write!(f, "whitespace between header field name and ':'")
            }
            HttpError::InvalidHeaderValue => write!(f, "invalid header field value"),
            HttpError::InvalidContentLength(v) => write!(f, "invalid Content-Length {v:?}"),
            HttpError::MultipleContentLengths => write!(f, "conflicting Content-Length values"),
            HttpError::AmbiguousFraming => {
                write!(f, "both Content-Length and Transfer-Encoding present")
            }
            HttpError::UnsupportedTransferEncoding(t) => {
                write!(f, "unsupported Transfer-Encoding {t:?}")
            }
            HttpError::InvalidChunkSize(s) => write!(f, "invalid chunk size {s:?}"),
            HttpError::ChunkDataMismatch => write!(f, "chunk data not followed by CRLF"),
            HttpError::TruncatedBody {
                expected,
                available,
            } => write!(
                f,
                "truncated body: expected {expected} octets, only {available} available"
            ),
        }
    }
}

impl std::error::Error for HttpError {}
