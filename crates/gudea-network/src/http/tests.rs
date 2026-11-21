//! Unit tests for HTTP/1.1 wire parsing and framing errors.

use crate::http::{
    message_completeness, parse_request, parse_response, Completeness, HttpError, HttpVersion,
    MessageKind, Method, Persistence,
};

const REQ: &[u8] = b"GET /a/b?x=1 HTTP/1.1\r\nHost: example.test\r\nAccept: text/html\r\nAccept: application/json\r\nX-Obs-Text: caf\xe9\r\n\r\n";

#[test]
fn parses_request_start_line_and_headers() {
    let req = parse_request(REQ).expect("request parses");
    assert_eq!(req.method, Method::Get);
    assert_eq!(req.target, "/a/b?x=1");
    assert_eq!(req.version, HttpVersion::Http11);
    assert_eq!(req.headers.get("host"), Some("example.test"));
    // case-insensitive lookup
    assert_eq!(req.headers.get("HOST"), Some("example.test"));
    // ordered multi-value semantics
    assert_eq!(
        req.headers.get_all("accept"),
        vec!["text/html", "application/json"]
    );
    assert_eq!(req.headers.get("accept"), Some("text/html"));
    // obs-text preserved via Latin-1
    assert_eq!(req.headers.get("x-obs-text"), Some("caf\u{e9}"));
    assert!(req.body.is_empty());
    assert!(req.trailers.is_empty());
}

#[test]
fn rejects_obs_fold() {
    let raw = b"GET / HTTP/1.1\r\nHost: example.test\r\n  folded: value\r\n\r\n";
    assert_eq!(parse_request(raw).unwrap_err(), HttpError::ObsFoldRejected);
    let raw_tab = b"GET / HTTP/1.1\r\nHost: example.test\r\n\tfolded: value\r\n\r\n";
    assert_eq!(
        parse_request(raw_tab).unwrap_err(),
        HttpError::ObsFoldRejected
    );
}

#[test]
fn rejects_whitespace_before_colon() {
    let raw = b"GET / HTTP/1.1\r\nHost : example.test\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::WhitespaceBeforeColon
    );
}

#[test]
fn rejects_invalid_header_syntax() {
    // no colon at all
    let raw = b"GET / HTTP/1.1\r\nNocolon\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::MalformedHeaderLine
    );
    // non-token name
    let raw = b"GET / HTTP/1.1\r\nBad@Name: v\r\n\r\n";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidHeaderName(_)
    ));
    // empty name
    let raw = b"GET / HTTP/1.1\r\n: v\r\n\r\n";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidHeaderName(_)
    ));
    // bare LF inside a value is a control octet
    let raw = b"GET / HTTP/1.1\r\nHost: ex\nample\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidHeaderValue
    );
}

#[test]
fn content_length_rules() {
    // non-digit
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 5a\r\n\r\nhello";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidContentLength(_)
    ));
    // duplicate with distinct values
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello!";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::MultipleContentLengths
    );
    // duplicate with equal values is fine
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\nhello";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.body, b"hello");
    // Content-Length + Transfer-Encoding is always rejected
    let raw =
        b"POST / HTTP/1.1\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    assert_eq!(parse_request(raw).unwrap_err(), HttpError::AmbiguousFraming);
    // unsupported transfer coding
    let raw = b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::UnsupportedTransferEncoding(_)
    ));
    // truncated body
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::TruncatedBody {
            expected: 10,
            available: 5
        }
    );
}

#[test]
fn chunked_body_with_extensions_and_trailers() {
    let raw = b"POST /up HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n\
                5;ext=1\r\nhello\r\n6;foo\r\n world\r\n0\r\nX-Checksum: abc\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.body, b"hello world");
    assert_eq!(req.trailers.get("x-checksum"), Some("abc"));
    assert_eq!(
        req.body_framing().unwrap(),
        crate::http::BodyFraming::Chunked
    );
    // completeness reports the exact encoded length consumed
    assert_eq!(
        message_completeness(raw, MessageKind::Request).unwrap(),
        Completeness::Complete(raw.len())
    );
}

#[test]
fn chunked_errors_are_typed() {
    // bad chunk size
    let raw = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nabc\r\n0\r\n\r\n";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidChunkSize(_)
    ));
    // chunk data not followed by CRLF
    let raw = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcXX0\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::ChunkDataMismatch
    );
    // unterminated chunked body
    let raw = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello";
    assert_eq!(parse_request(raw).unwrap_err(), HttpError::Incomplete);
    assert_eq!(
        message_completeness(raw, MessageKind::Request).unwrap(),
        Completeness::Incomplete
    );
}

#[test]
fn parses_response_with_close_delimited_body() {
    let raw = b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nstream until close";
    let res = parse_response(raw).unwrap();
    assert_eq!(res.version, HttpVersion::Http10);
    assert_eq!(res.status, 200);
    assert_eq!(res.reason, "OK");
    assert_eq!(res.headers.get("content-type"), Some("text/plain"));
    assert_eq!(res.body, b"stream until close");
    assert_eq!(
        res.body_framing().unwrap(),
        crate::http::BodyFraming::CloseDelimited
    );
    assert_eq!(
        message_completeness(raw, MessageKind::Response).unwrap(),
        Completeness::NeedsEof
    );
}

#[test]
fn no_body_statuses_have_no_body() {
    let raw = b"HTTP/1.1 204 No Content\r\nContent-Length: 42\r\n\r\n";
    let res = parse_response(raw).unwrap();
    assert!(res.body.is_empty());
    assert_eq!(res.body_framing().unwrap(), crate::http::BodyFraming::Empty);
    let raw = b"HTTP/1.1 304 Not Modified\r\n\r\n";
    let res = parse_response(raw).unwrap();
    assert!(res.body.is_empty());
    // a 1xx response also carries no body
    let raw = b"HTTP/1.1 100 Continue\r\n\r\n";
    let res = parse_response(raw).unwrap();
    assert_eq!(res.status, 100);
    assert!(res.body.is_empty());
}

#[test]
fn start_line_errors() {
    let raw = b"NOTAVERSION\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::MalformedStartLine
    );
    let raw = b"GET / HTTP/2.0\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::UnsupportedVersion("HTTP/2.0".to_string())
    );
    let raw = b"G@T / HTTP/1.1\r\n\r\n";
    assert!(matches!(
        parse_request(raw).unwrap_err(),
        HttpError::InvalidMethod(_)
    ));
    let raw = b"GET /a b HTTP/1.1\r\n\r\n";
    assert_eq!(
        parse_request(raw).unwrap_err(),
        HttpError::MalformedStartLine
    );
    let raw = b"HTTP/1.1 20 OK\r\n\r\n";
    assert_eq!(
        parse_response(raw).unwrap_err(),
        HttpError::InvalidStatusCode
    );
    let raw = b"HTTP/1.1 999 Weird\r\n\r\n";
    assert_eq!(
        parse_response(raw).unwrap_err(),
        HttpError::InvalidStatusCode
    );
}

#[test]
fn connection_persistence_metadata() {
    let raw = b"GET / HTTP/1.1\r\nHost: a\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.persistence(), Persistence::KeepAlive);
    let raw = b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.persistence(), Persistence::Close);
    let raw = b"GET / HTTP/1.0\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.persistence(), Persistence::Close);
    let raw = b"GET / HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.persistence(), Persistence::KeepAlive);
    // Connection tokens combine across repeated headers
    let raw = b"GET / HTTP/1.1\r\nConnection: TE\r\nConnection: close\r\n\r\n";
    let req = parse_request(raw).unwrap();
    assert_eq!(req.persistence(), Persistence::Close);
}

#[test]
fn completeness_tracks_partial_input() {
    let full = b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello";
    assert_eq!(
        message_completeness(&full[..10], MessageKind::Request).unwrap(),
        Completeness::Incomplete
    );
    assert_eq!(
        message_completeness(&full[..full.len() - 1], MessageKind::Request).unwrap(),
        Completeness::Incomplete
    );
    assert_eq!(
        message_completeness(full, MessageKind::Request).unwrap(),
        Completeness::Complete(full.len())
    );
    // empty input is incomplete, not an error
    assert_eq!(
        message_completeness(b"", MessageKind::Response).unwrap(),
        Completeness::Incomplete
    );
}
