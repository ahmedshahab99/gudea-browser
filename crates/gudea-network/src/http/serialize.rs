//! Serialization of HTTP/1.1 messages back to wire bytes.
//!
//! **Status: Implemented and tested.**
//!
//! Serialization is the inverse of [`crate::http::parse`]: `parse(write(m))`
//! equals `m` for every message the parser produces. Framing is normalized
//! on the way out:
//!
//! * a declared `Transfer-Encoding: chunked` body is re-encoded as chunked
//!   (with trailers and a terminal `0` chunk);
//! * a declared `Content-Length` body is written verbatim under the declared
//!   length;
//! * an undeclared non-empty body gains an injected `Content-Length` header;
//! * trailers without chunked framing gain an injected
//!   `Transfer-Encoding: chunked` header;
//! * 1xx/204/304 responses never get body octets.

use super::framing::{request_framing, response_framing, status_allows_body, HeaderFraming};
use super::headers::Headers;
use super::parse::latin1_bytes;
use super::{BodyFraming, HttpError, Request, Response};

/// Serialize a request to wire bytes.
pub fn write_request(req: &Request) -> Result<Vec<u8>, HttpError> {
    let start = format!(
        "{} {} {}",
        req.method.as_str(),
        req.target,
        req.version.as_str()
    );
    let framing = request_framing(&req.headers)?;
    Ok(write_message(
        &start,
        &req.headers,
        &req.trailers,
        &req.body,
        framing,
        true,
    ))
}

/// Serialize a response to wire bytes.
pub fn write_response(res: &Response) -> Result<Vec<u8>, HttpError> {
    let start = format!("{} {} {}", res.version.as_str(), res.status, res.reason);
    let framing = response_framing(res.status, &res.headers)?;
    Ok(write_message(
        &start,
        &res.headers,
        &res.trailers,
        &res.body,
        framing,
        status_allows_body(res.status),
    ))
}

fn write_message(
    start: &str,
    headers: &Headers,
    trailers: &Headers,
    body: &[u8],
    mut framing: BodyFraming,
    body_allowed: bool,
) -> Vec<u8> {
    let mut extra_content_length: Option<String> = None;
    let mut extra_transfer_encoding = false;
    if !body_allowed {
        // 1xx/204/304: headers are written verbatim, body octets are not.
        framing = BodyFraming::Empty;
    } else if !trailers.is_empty() && framing != BodyFraming::Chunked {
        framing = BodyFraming::Chunked;
        extra_transfer_encoding = true;
    } else if framing == BodyFraming::Empty && !body.is_empty() {
        framing = BodyFraming::ContentLength(body.len() as u64);
        extra_content_length = Some(body.len().to_string());
    }

    let mut out = Vec::new();
    out.extend_from_slice(&latin1_bytes(start));
    out.extend_from_slice(b"\r\n");
    for (name, value) in headers.iter() {
        out.extend_from_slice(&latin1_bytes(name));
        out.extend_from_slice(b": ");
        out.extend_from_slice(&latin1_bytes(value));
        out.extend_from_slice(b"\r\n");
    }
    if extra_transfer_encoding {
        out.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
    }
    if let Some(len) = extra_content_length {
        out.extend_from_slice(b"Content-Length: ");
        out.extend_from_slice(len.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");

    match framing {
        BodyFraming::Chunked => write_chunked(&mut out, body, trailers),
        BodyFraming::Empty | BodyFraming::CloseDelimited | BodyFraming::ContentLength(_) => {
            out.extend_from_slice(body);
        }
    }
    out
}

fn write_chunked(out: &mut Vec<u8>, body: &[u8], trailers: &Headers) {
    const CHUNK_SIZE: usize = 8 * 1024;
    let mut pos = 0usize;
    while pos < body.len() {
        let end = usize::min(pos + CHUNK_SIZE, body.len());
        out.extend_from_slice(format!("{:x}\r\n", end - pos).as_bytes());
        out.extend_from_slice(&body[pos..end]);
        out.extend_from_slice(b"\r\n");
        pos = end;
    }
    out.extend_from_slice(b"0\r\n");
    for (name, value) in trailers.iter() {
        out.extend_from_slice(&latin1_bytes(name));
        out.extend_from_slice(b": ");
        out.extend_from_slice(&latin1_bytes(value));
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
}

/// Framing that serialization will actually use for a given header set,
/// body length and body permission. Exposed for diagnostics and tests.
pub fn effective_framing(
    headers: &Headers,
    body_len: usize,
    body_allowed: bool,
) -> Result<BodyFraming, HttpError> {
    let declared = super::header_framing(headers)?;
    if !body_allowed {
        return Ok(BodyFraming::Empty);
    }
    Ok(match declared {
        HeaderFraming::Chunked => BodyFraming::Chunked,
        HeaderFraming::ContentLength(n) => BodyFraming::ContentLength(n),
        HeaderFraming::None if body_len > 0 => BodyFraming::ContentLength(body_len as u64),
        HeaderFraming::None => BodyFraming::Empty,
    })
}
