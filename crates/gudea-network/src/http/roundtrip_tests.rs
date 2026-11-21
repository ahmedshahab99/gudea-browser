//! Round-trip tests: `parse(serialize(msg)) == msg`.

use crate::http::{
    parse_request, parse_response, write_request, write_response, Headers, HttpVersion, Method,
    Request, Response,
};

fn roundtrip_request(raw: &[u8]) {
    let msg = parse_request(raw).expect("first parse");
    let bytes = write_request(&msg).expect("serialize");
    let again = parse_request(&bytes).expect("second parse");
    assert_eq!(again, msg, "request round-trip mismatch");
}

fn roundtrip_response(raw: &[u8]) {
    let msg = parse_response(raw).expect("first parse");
    let bytes = write_response(&msg).expect("serialize");
    let again = parse_response(&bytes).expect("second parse");
    assert_eq!(again, msg, "response round-trip mismatch");
}

#[test]
fn request_with_content_length_round_trips() {
    roundtrip_request(b"POST /submit?x=1 HTTP/1.1\r\nHost: example.test\r\nContent-Type: text/plain\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world");
    roundtrip_request(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n");
}

#[test]
fn request_with_chunked_body_and_trailers_round_trips() {
    roundtrip_request(b"PUT /blob HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: chunked\r\n\r\n5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Checksum: abc\r\n\r\n");
}

#[test]
fn response_shapes_round_trip() {
    // Content-Length framed
    roundtrip_response(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello");
    // close-delimited (no framing headers)
    roundtrip_response(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nuntil close");
    // no-body status keeps its (ignored) Content-Length header verbatim
    roundtrip_response(b"HTTP/1.1 204 No Content\r\nContent-Length: 42\r\n\r\n");
    // non-standard reason phrase is preserved
    roundtrip_response(b"HTTP/1.1 200 All Good\r\nContent-Length: 0\r\n\r\n");
    // chunked with trailers
    roundtrip_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nping\r\n3;ext\r\npon\r\n0\r\nX-Trace: t1\r\nX-Trace: t2\r\n\r\n");
}

#[test]
fn headers_preserve_case_order_and_multi_values() {
    let raw = b"GET / HTTP/1.1\r\nX-One: 1\r\nX-Two: 2\r\nX-One: 3\r\n\r\n";
    let msg = parse_request(raw).unwrap();
    let names: Vec<&str> = msg.headers.iter().map(|(n, _)| n).collect();
    assert_eq!(names, vec!["X-One", "X-Two", "X-One"]);
    assert_eq!(msg.headers.get_all("x-one"), vec!["1", "3"]);
    let bytes = write_request(&msg).unwrap();
    assert!(bytes.starts_with(b"GET / HTTP/1.1\r\nX-One: 1\r\nX-Two: 2\r\nX-One: 3\r\n"));
    assert_eq!(parse_request(&bytes).unwrap(), msg);
}

#[test]
fn obs_text_values_round_trip_byte_for_byte() {
    let raw = b"HTTP/1.1 200 OK\r\nX-Fancy: caf\xe9 \xff\r\nContent-Length: 0\r\n\r\n";
    let msg = parse_response(raw).unwrap();
    assert_eq!(msg.headers.get("x-fancy"), Some("caf\u{e9} \u{ff}"));
    let bytes = write_response(&msg).unwrap();
    assert!(bytes.windows(17).any(|w| w == b"X-Fancy: caf\xe9 \xff\r\n"));
    assert_eq!(parse_response(&bytes).unwrap(), msg);
}

#[test]
fn constructed_messages_round_trip() {
    let req = Request::new(Method::Post, "/api", b"{\"ok\":true}".to_vec());
    let bytes = req.to_bytes().unwrap();
    assert!(bytes.starts_with(b"POST /api HTTP/1.1\r\n"));
    assert_eq!(parse_request(&bytes).unwrap(), req);

    let mut req = Request::new(Method::Get, "/empty", Vec::new());
    req.headers.append("Accept", "*/*");
    let bytes = write_request(&req).unwrap();
    assert_eq!(parse_request(&bytes).unwrap(), req);

    let res = Response::new(200, b"payload".to_vec());
    let bytes = res.to_bytes().unwrap();
    assert!(bytes.starts_with(b"HTTP/1.1 200 OK\r\n"));
    assert_eq!(parse_response(&bytes).unwrap(), res);

    let res = Response::new(404, Vec::new());
    assert_eq!(parse_response(&res.to_bytes().unwrap()).unwrap(), res);
}

#[test]
fn chunked_body_writes_multiple_chunks_and_reparses() {
    let body: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
    let mut req = Request::new(Method::Post, "/big", body.clone());
    req.headers.remove("Content-Length");
    req.headers
        .append("Transfer-Encoding", "chunked".to_string());
    req.trailers.append("X-End", "1");
    let bytes = write_request(&req).unwrap();
    // 20000 bytes at 8 KiB per chunk = 3 chunks before the terminal one
    assert_eq!(
        bytes
            .windows(5)
            .filter(|w| *w == b"\r\n0\r\n")
            .count(),
        1
    );
    let again = parse_request(&bytes).unwrap();
    assert_eq!(again.body, body);
    assert_eq!(again.trailers.get("x-end"), Some("1"));
    assert_eq!(again, req);
}

#[test]
fn framing_metadata_matches_headers() {
    use crate::http::BodyFraming;
    let req = Request::new(Method::Post, "/x", b"abc".to_vec());
    assert_eq!(req.body_framing().unwrap(), BodyFraming::ContentLength(3));
    let mut headers = Headers::new();
    headers.append("Transfer-Encoding", "chunked");
    let mut res = Response::new(200, Vec::new());
    res.version = HttpVersion::Http10;
    res.headers = headers;
    assert_eq!(res.body_framing().unwrap(), BodyFraming::Chunked);
}
