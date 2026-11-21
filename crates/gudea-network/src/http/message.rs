//! Request and response message types.
//!
//! **Status: Implemented and tested.** Both messages carry start-line parts,
//! ordered headers ([`Headers`]), a body as `Vec<u8>`, and optional trailers
//! (populated by chunked decoding). Framing is exposed as metadata via
//! [`Request::body_framing`] / [`Response::body_framing`] and
//! [`Request::persistence`] / [`Response::persistence`].

use super::framing::{request_framing, response_framing, status_allows_body};
use super::headers::Headers;
use super::serialize::{write_request, write_response};
use super::{
    connection_persistence, BodyFraming, HttpError, HttpVersion, Method, Persistence,
};

/// An HTTP/1.1 request message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Request method.
    pub method: Method,
    /// Request target as written on the wire (origin-form, absolute-form, …).
    pub target: String,
    /// HTTP version.
    pub version: HttpVersion,
    /// Header fields in wire order.
    pub headers: Headers,
    /// Message body.
    pub body: Vec<u8>,
    /// Trailer fields received after a chunked body (empty otherwise).
    pub trailers: Headers,
}

impl Request {
    /// Build a request with HTTP/1.1, empty trailers, and a
    /// `Content-Length` header when the body is non-empty (so the message
    /// round-trips through serialization unchanged).
    pub fn new(method: Method, target: impl Into<String>, body: Vec<u8>) -> Self {
        let mut headers = Headers::new();
        if !body.is_empty() {
            headers.insert("Content-Length", body.len().to_string());
        }
        Request {
            method,
            target: target.into(),
            version: HttpVersion::Http11,
            headers,
            body,
            trailers: Headers::new(),
        }
    }

    /// Serialize to wire bytes (framing normalized — see
    /// [`write_request`]).
    pub fn to_bytes(&self) -> Result<Vec<u8>, HttpError> {
        write_request(self)
    }

    /// Connection persistence derived from the `Connection` header.
    pub fn persistence(&self) -> Persistence {
        connection_persistence(self.version, &self.headers)
    }

    /// Body framing declared by the headers.
    pub fn body_framing(&self) -> Result<BodyFraming, HttpError> {
        request_framing(&self.headers)
    }
}

/// An HTTP/1.1 response message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP version.
    pub version: HttpVersion,
    /// Status code (always `100..=599` for parsed messages).
    pub status: u16,
    /// Reason phrase exactly as received (may be empty).
    pub reason: String,
    /// Header fields in wire order.
    pub headers: Headers,
    /// Message body (always empty for 1xx/204/304 responses).
    pub body: Vec<u8>,
    /// Trailer fields received after a chunked body (empty otherwise).
    pub trailers: Headers,
}

impl Response {
    /// Build a response with HTTP/1.1, the canonical reason phrase for the
    /// status, empty trailers, and a `Content-Length` header when the body
    /// is non-empty and the status allows a body.
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        let mut headers = Headers::new();
        if !body.is_empty() && status_allows_body(status) {
            headers.insert("Content-Length", body.len().to_string());
        }
        Response {
            version: HttpVersion::Http11,
            status,
            reason: reason_phrase(status).to_string(),
            headers,
            body,
            trailers: Headers::new(),
        }
    }

    /// Serialize to wire bytes (framing normalized — see
    /// [`write_response`]).
    pub fn to_bytes(&self) -> Result<Vec<u8>, HttpError> {
        write_response(self)
    }

    /// Connection persistence derived from the `Connection` header.
    pub fn persistence(&self) -> Persistence {
        connection_persistence(self.version, &self.headers)
    }

    /// Body framing declared by the headers and status code.
    pub fn body_framing(&self) -> Result<BodyFraming, HttpError> {
        response_framing(self.status, &self.headers)
    }

    /// True when the status code permits a message body.
    pub fn body_allowed(&self) -> bool {
        status_allows_body(self.status)
    }
}

/// Canonical reason phrase for common status codes (empty for codes without
/// one). Parsed messages keep the received reason phrase verbatim.
pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        418 => "I'm a teapot",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}
