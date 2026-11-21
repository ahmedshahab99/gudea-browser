//! Wire-format parsing for HTTP/1.1 messages.
//!
//! **Status: Implemented and tested.**
//!
//! Parsing is strict per modern RFC 7230 rules: obsolete line folding
//! (`obs-fold`) and whitespace before the header `:` are rejected, header
//! names must be RFC 7230 tokens, `Content-Length` values must be pure
//! digits that agree when repeated, `Content-Length` together with
//! `Transfer-Encoding` is rejected, chunk extensions are accepted and
//! ignored, and the chunked trailer section is parsed and validated.
//! Values are preserved as Latin-1 strings so obs-text octets survive a
//! parse/serialize round trip.

use super::framing::{request_framing, response_framing};
use super::headers::Headers;
use super::message::{Request, Response};
use super::{BodyFraming, Completeness, HttpError, HttpVersion, MessageKind, Method};

/// RFC 7230 `tchar` predicate.
pub(crate) fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// Decode bytes as Latin-1 (RFC 5198 "unicode" mapping for obs-text).
pub(crate) fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Encode a Latin-1 string back to bytes (unknown chars map to `?`).
pub(crate) fn latin1_bytes(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if u <= 0xFF {
                u as u8
            } else {
                b'?'
            }
        })
        .collect()
}

fn is_ctl(b: u8) -> bool {
    b < 0x20 || b == 0x7F
}

/// Parse a complete HTTP/1.1 request message from a byte slice.
///
/// A request without framing headers has an empty body; trailing bytes after
/// a `Content-Length` body are ignored (no pipelining support).
pub fn parse_request(buf: &[u8]) -> Result<Request, HttpError> {
    let (start_line, headers, head_len) = parse_head(buf)?;
    let (method, target, version) = parse_request_line(&start_line)?;
    let framing = request_framing(&headers)?;
    let (body, trailers) = read_body(&buf[head_len..], framing)?;
    Ok(Request {
        method,
        target,
        version,
        headers,
        body,
        trailers,
    })
}

/// Parse a complete HTTP/1.1 response message from a byte slice.
///
/// A response without framing headers that may carry a body is
/// close-delimited: the remainder of the slice is the body.
pub fn parse_response(buf: &[u8]) -> Result<Response, HttpError> {
    let (start_line, headers, head_len) = parse_head(buf)?;
    let (version, status, reason) = parse_status_line(&start_line)?;
    let framing = response_framing(status, &headers)?;
    let (body, trailers) = read_body(&buf[head_len..], framing)?;
    Ok(Response {
        version,
        status,
        reason,
        headers,
        body,
        trailers,
    })
}

/// How much of `buf` holds a complete message of the given kind.
///
/// [`Completeness::Incomplete`] means "read more bytes";
/// [`Completeness::NeedsEof`] marks close-delimited responses, which are
/// complete only when the peer closes the connection. Malformed bytes are
/// reported as [`Err`] immediately (real error recovery, not guessing).
pub fn message_completeness(buf: &[u8], kind: MessageKind) -> Result<Completeness, HttpError> {
    let (start_line, headers, head_len) = match parse_head(buf) {
        Err(HttpError::Incomplete) => return Ok(Completeness::Incomplete),
        Err(e) => return Err(e),
        Ok(head) => head,
    };
    let rest = &buf[head_len..];
    let framing = match kind {
        MessageKind::Request => {
            parse_request_line(&start_line)?;
            request_framing(&headers)?
        }
        MessageKind::Response => {
            let (_, status, _) = parse_status_line(&start_line)?;
            response_framing(status, &headers)?
        }
    };
    Ok(match framing {
        BodyFraming::Empty => Completeness::Complete(head_len),
        BodyFraming::ContentLength(n) => {
            let n = usize::try_from(n).unwrap_or(usize::MAX);
            if rest.len() >= n {
                Completeness::Complete(head_len + n)
            } else {
                Completeness::Incomplete
            }
        }
        BodyFraming::Chunked => match scan_chunked(rest)? {
            Some(total) => Completeness::Complete(head_len + total),
            None => Completeness::Incomplete,
        },
        BodyFraming::CloseDelimited => Completeness::NeedsEof,
    })
}

/// Parse the message head: start line plus header field lines.
/// Returns `(start_line, headers, head_length_including_CRLFCRLF)`.
pub(crate) fn parse_head(buf: &[u8]) -> Result<(String, Headers, usize), HttpError> {
    let end = find_head_end(buf).ok_or(HttpError::Incomplete)?;
    let head = &buf[..end];
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < head.len() {
        if head[i] == b'\r' && head[i + 1] == b'\n' {
            lines.push(&head[start..i]);
            start = i + 2;
            i += 2;
        } else {
            i += 1;
        }
    }
    lines.push(&head[start..]);
    let mut lines = lines.into_iter();
    let start_line = latin1(lines.next().ok_or(HttpError::MalformedStartLine)?);
    let mut headers = Headers::new();
    for line in lines {
        let (name, value) = parse_field_line(line)?;
        headers.append(name, value);
    }
    Ok((start_line, headers, end + 4))
}

/// Parse one header/trailer field line (no obs-fold; `name: value`).
pub(crate) fn parse_field_line(line: &[u8]) -> Result<(String, String), HttpError> {
    if line.first() == Some(&b' ') || line.first() == Some(&b'\t') {
        return Err(HttpError::ObsFoldRejected);
    }
    let colon = line
        .iter()
        .position(|&b| b == b':')
        .ok_or(HttpError::MalformedHeaderLine)?;
    let name = &line[..colon];
    if name.iter().any(|&b| b == b' ' || b == b'\t') {
        return Err(HttpError::WhitespaceBeforeColon);
    }
    if name.is_empty() || !name.iter().copied().all(is_tchar) {
        return Err(HttpError::InvalidHeaderName(latin1(name)));
    }
    let mut value = &line[colon + 1..];
    while matches!(value.first(), Some(&b' ') | Some(&b'\t')) {
        value = &value[1..];
    }
    while matches!(value.last(), Some(&b' ') | Some(&b'\t')) {
        value = &value[..value.len() - 1];
    }
    if !value
        .iter()
        .all(|&b| b == b'\t' || (0x20..=0x7E).contains(&b) || b >= 0x80)
    {
        return Err(HttpError::InvalidHeaderValue);
    }
    Ok((latin1(name), latin1(value)))
}

/// Parse `METHOD SP target SP HTTP/x.y`.
fn parse_request_line(line: &str) -> Result<(Method, String, HttpVersion), HttpError> {
    let mut parts = line.split(' ');
    let (method, target, version) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v), None) if !m.is_empty() && !t.is_empty() && !v.is_empty() => {
            (m, t, v)
        }
        _ => return Err(HttpError::MalformedStartLine),
    };
    if target.bytes().any(|b| b == b' ' || is_ctl(b)) {
        return Err(HttpError::InvalidTarget);
    }
    Ok((
        Method::parse(method)?,
        target.to_string(),
        HttpVersion::parse(version)?,
    ))
}

/// Parse `HTTP/x.y SP status SP reason`.
fn parse_status_line(line: &str) -> Result<(HttpVersion, u16, String), HttpError> {
    let mut parts = line.splitn(3, ' ');
    let version = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or(HttpError::MalformedStartLine)?;
    let status = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or(HttpError::MalformedStartLine)?;
    let reason = parts.next().unwrap_or("");
    if status.len() != 3 || !status.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HttpError::InvalidStatusCode);
    }
    let code: u16 = status.parse().map_err(|_| HttpError::InvalidStatusCode)?;
    if !(100..=599).contains(&code) {
        return Err(HttpError::InvalidStatusCode);
    }
    if reason.bytes().any(is_ctl) {
        return Err(HttpError::InvalidReasonPhrase);
    }
    Ok((HttpVersion::parse(version)?, code, reason.to_string()))
}

/// Decode the body (and trailers) from the bytes after the head.
pub(crate) fn read_body(
    rest: &[u8],
    framing: BodyFraming,
) -> Result<(Vec<u8>, Headers), HttpError> {
    match framing {
        BodyFraming::Empty => Ok((Vec::new(), Headers::new())),
        BodyFraming::ContentLength(n) => {
            let want = usize::try_from(n).map_err(|_| HttpError::TruncatedBody {
                expected: n,
                available: rest.len(),
            })?;
            if rest.len() < want {
                return Err(HttpError::TruncatedBody {
                    expected: n,
                    available: rest.len(),
                });
            }
            Ok((rest[..want].to_vec(), Headers::new()))
        }
        BodyFraming::Chunked => {
            let (body, trailers, _used) = decode_chunked(rest)?;
            Ok((body, trailers))
        }
        BodyFraming::CloseDelimited => Ok((rest.to_vec(), Headers::new())),
    }
}

/// Find the CRLFCRLF that terminates the message head.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Find the next CRLF at or after `from`.
fn find_crlf(buf: &[u8], from: usize) -> Option<usize> {
    if from >= buf.len() {
        return None;
    }
    buf[from..]
        .windows(2)
        .position(|w| w == b"\r\n")
        .map(|p| p + from)
}

/// Parse a chunk-size line: `1*HEXDIG [ chunk-ext ]` (extensions ignored).
fn parse_chunk_size(line: &[u8]) -> Result<u64, HttpError> {
    let size_part = match line.iter().position(|&b| b == b';') {
        Some(i) => &line[..i],
        None => line,
    };
    if size_part.is_empty() || !size_part.iter().all(|b| b.is_ascii_hexdigit()) {
        return Err(HttpError::InvalidChunkSize(latin1(size_part)));
    }
    u64::from_str_radix(&latin1(size_part), 16)
        .map_err(|_| HttpError::InvalidChunkSize(latin1(size_part)))
}

/// Locate a complete chunked body (including the trailer section) in `buf`.
/// `Ok(None)` means more bytes are needed; `Ok(Some(n))` gives the total
/// encoded length.
pub(crate) fn scan_chunked(buf: &[u8]) -> Result<Option<usize>, HttpError> {
    let mut pos = 0usize;
    loop {
        let line_end = match find_crlf(buf, pos) {
            Some(i) => i,
            None => return Ok(None),
        };
        let size = parse_chunk_size(&buf[pos..line_end])?;
        pos = line_end + 2;
        if size == 0 {
            loop {
                let t_end = match find_crlf(buf, pos) {
                    Some(i) => i,
                    None => return Ok(None),
                };
                if t_end == pos {
                    return Ok(Some(t_end + 2));
                }
                parse_field_line(&buf[pos..t_end])?;
                pos = t_end + 2;
            }
        }
        if size > buf.len().saturating_sub(pos).saturating_sub(2) as u64 {
            return Ok(None);
        }
        let end = pos + size as usize;
        if buf[end..end + 2] != *b"\r\n" {
            return Err(HttpError::ChunkDataMismatch);
        }
        pos = end + 2;
    }
}

/// Decode a complete chunked body: `(body, trailers, consumed_bytes)`.
pub(crate) fn decode_chunked(buf: &[u8]) -> Result<(Vec<u8>, Headers, usize), HttpError> {
    let total = match scan_chunked(buf)? {
        Some(t) => t,
        None => return Err(HttpError::Incomplete),
    };
    let mut body = Vec::new();
    let mut trailers = Headers::new();
    let mut pos = 0usize;
    loop {
        let line_end = find_crlf(buf, pos).ok_or(HttpError::Incomplete)?;
        let size = parse_chunk_size(&buf[pos..line_end])? as usize;
        pos = line_end + 2;
        if size == 0 {
            loop {
                let t_end = find_crlf(buf, pos).ok_or(HttpError::Incomplete)?;
                if t_end == pos {
                    return Ok((body, trailers, total));
                }
                let (name, value) = parse_field_line(&buf[pos..t_end])?;
                trailers.append(name, value);
                pos = t_end + 2;
            }
        }
        body.extend_from_slice(&buf[pos..pos + size]);
        pos += size + 2;
    }
}
