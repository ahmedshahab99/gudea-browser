//! Body framing rules for HTTP/1.1 messages.
//!
//! **Status: Implemented and tested.**
//!
//! The framing decision follows RFC 7230 §3.3.3: `Transfer-Encoding: chunked`
//! wins over `Content-Length`; the two together are always rejected
//! ([`crate::http::HttpError::AmbiguousFraming`]) to avoid request-smuggling
//! hazards; 1xx/204/304 responses never carry a body.

use super::headers::Headers;
use super::{BodyFraming, HttpError};

/// Framing declared purely by header fields (before status-code rules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFraming {
    /// No `Content-Length` and no `Transfer-Encoding`.
    None,
    /// `Content-Length: n`.
    ContentLength(u64),
    /// `Transfer-Encoding: chunked`.
    Chunked,
}

/// True when a response with this status code may carry a body.
///
/// Informational (1xx), `204 No Content` and `304 Not Modified` responses
/// carry no body (RFC 7230 §3.3.3).
pub fn status_allows_body(status: u16) -> bool {
    !(status < 200 || status == 204 || status == 304)
}

/// Determine framing from header fields alone.
///
/// Errors: [`HttpError::AmbiguousFraming`] when both `Content-Length` and
/// `Transfer-Encoding` are present, [`HttpError::InvalidContentLength`] for
/// non-digit values, [`HttpError::MultipleContentLengths`] for disagreeing
/// duplicates, [`HttpError::UnsupportedTransferEncoding`] for any transfer
/// coding other than `chunked`.
pub fn header_framing(headers: &Headers) -> Result<HeaderFraming, HttpError> {
    let te_values = headers.get_all("transfer-encoding");
    let cl_values = headers.get_all("content-length");
    let mut has_te = false;
    let mut chunked = false;
    for value in te_values {
        for token in value.split(',') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            has_te = true;
            if token.eq_ignore_ascii_case("chunked") {
                chunked = true;
            } else {
                return Err(HttpError::UnsupportedTransferEncoding(token.to_string()));
            }
        }
    }
    if has_te && !cl_values.is_empty() {
        return Err(HttpError::AmbiguousFraming);
    }
    let mut content_length: Option<u64> = None;
    for value in cl_values {
        let value = value.trim();
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HttpError::InvalidContentLength(value.to_string()));
        }
        let n: u64 = value
            .parse()
            .map_err(|_| HttpError::InvalidContentLength(value.to_string()))?;
        match content_length {
            Some(previous) if previous != n => return Err(HttpError::MultipleContentLengths),
            _ => content_length = Some(n),
        }
    }
    if chunked {
        return Ok(HeaderFraming::Chunked);
    }
    if has_te {
        return Err(HttpError::UnsupportedTransferEncoding(String::new()));
    }
    Ok(match content_length {
        Some(n) => HeaderFraming::ContentLength(n),
        None => HeaderFraming::None,
    })
}

/// Body framing for a request: requests without framing headers have an
/// empty body.
pub fn request_framing(headers: &Headers) -> Result<BodyFraming, HttpError> {
    Ok(match header_framing(headers)? {
        HeaderFraming::None => BodyFraming::Empty,
        HeaderFraming::ContentLength(n) => BodyFraming::ContentLength(n),
        HeaderFraming::Chunked => BodyFraming::Chunked,
    })
}

/// Body framing for a response: 1xx/204/304 responses have an empty body;
/// otherwise framing-less responses are close-delimited.
pub fn response_framing(status: u16, headers: &Headers) -> Result<BodyFraming, HttpError> {
    if !status_allows_body(status) {
        return Ok(BodyFraming::Empty);
    }
    Ok(match header_framing(headers)? {
        HeaderFraming::None => BodyFraming::CloseDelimited,
        HeaderFraming::ContentLength(n) => BodyFraming::ContentLength(n),
        HeaderFraming::Chunked => BodyFraming::Chunked,
    })
}
