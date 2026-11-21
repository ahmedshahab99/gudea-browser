//! Connection-layer tests: a real client against a real loopback server.
//!
//! Every test binds `std::net::TcpListener` to `127.0.0.1:0` (loopback only,
//! ephemeral port — deterministic and no external network), serves canned
//! HTTP bytes from a spawned thread, and asserts that the client parses
//! exactly what the local server sent.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use crate::connection::{ConnectionError, HttpConnection};
use crate::http::{write_request, Method, Persistence, Request};

fn listener() -> (TcpListener, std::net::SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("local addr");
    (listener, addr)
}

fn read_request_head(stream: &mut std::net::TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).expect("server read");
        if n == 0 {
            break;
        }
        received.extend_from_slice(&buf[..n]);
        if received.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    received
}

#[test]
fn client_parses_content_length_response_from_local_server() {
    let (listener, addr) = listener();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let received = read_request_head(&mut stream);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 13\r\n\r\nHello, world!",
            )
            .expect("server write");
        stream.flush().ok();
        received
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut req = Request::new(Method::Get, "/hello", Vec::new());
    req.headers.append("Host", "example.test");
    conn.send_request(&req).expect("send");

    let res = conn.read_response().expect("read response");
    assert_eq!(res.status, 200);
    assert_eq!(res.reason, "OK");
    assert_eq!(res.headers.get("content-type"), Some("text/plain"));
    assert_eq!(res.body, b"Hello, world!");
    assert_eq!(res.persistence(), Persistence::KeepAlive);

    let received = server.join().expect("server thread");
    assert!(received.starts_with(b"GET /hello HTTP/1.1\r\n"));
    assert!(received
        .windows(b"Host: example.test\r\n".len())
        .any(|w| w == b"Host: example.test\r\n"));
}

#[test]
fn client_decodes_chunked_response_with_trailers() {
    let (listener, addr) = listener();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let received = read_request_head(&mut stream);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
                  5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Checksum: abc\r\n\r\n",
            )
            .expect("server write");
        stream.flush().ok();
        received
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut req = Request::new(Method::Get, "/chunked", Vec::new());
    req.headers.append("Host", "example.test");
    conn.send_request(&req).expect("send");

    let res = conn.read_response().expect("read response");
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"hello world");
    assert_eq!(res.trailers.get("x-checksum"), Some("abc"));
    assert_eq!(
        res.body_framing().unwrap(),
        crate::http::BodyFraming::Chunked
    );
    server.join().expect("server thread");
}

#[test]
fn client_reads_close_delimited_response_until_eof() {
    let (listener, addr) = listener();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let received = read_request_head(&mut stream);
        stream
            .write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nuntil close")
            .expect("server write");
        stream.flush().ok();
        drop(stream); // EOF terminates the message
        received
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut req = Request::new(Method::Get, "/stream", Vec::new());
    req.headers.append("Host", "example.test");
    conn.send_request(&req).expect("send");

    let res = conn.read_response().expect("read response");
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"until close");
    assert_eq!(res.persistence(), Persistence::Close);
    server.join().expect("server thread");
}

#[test]
fn request_round_trips_over_tcp() {
    let (listener, addr) = listener();
    let mut req = Request::new(Method::Post, "/submit", b"name=gudea".to_vec());
    req.headers.append("Host", "example.test");
    let expected = write_request(&req).unwrap();
    let expected_len = expected.len();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut received = vec![0u8; expected_len];
        stream.read_exact(&mut received).expect("server read exact");
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
            .expect("server write");
        stream.flush().ok();
        received
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    conn.send_request(&req).expect("send");

    let res = conn.read_response().expect("read response");
    assert_eq!(res.status, 204);
    assert!(res.body.is_empty());
    let received = server.join().expect("server thread");
    assert_eq!(
        received, expected,
        "bytes on the wire must equal write_request"
    );
}

#[test]
fn read_timeout_is_enforced() {
    let (listener, addr) = listener();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let _received = read_request_head(&mut stream);
        thread::sleep(Duration::from_millis(800));
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut req = Request::new(Method::Get, "/slow", Vec::new());
    req.headers.append("Host", "example.test");
    conn.send_request(&req).expect("send");

    let err = conn.read_response().expect_err("must time out");
    match err {
        ConnectionError::Io(e) => {
            assert!(
                matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ),
                "unexpected io error kind: {:?}",
                e.kind()
            );
        }
        other => panic!("expected Io timeout, got {other:?}"),
    }
    server.join().expect("server thread");
}

#[test]
fn eof_before_complete_message_is_an_error() {
    let (listener, addr) = listener();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let _received = read_request_head(&mut stream);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort")
            .expect("server write");
        stream.flush().ok();
        drop(stream);
    });

    let mut conn =
        HttpConnection::connect(&addr.to_string(), Duration::from_secs(2)).expect("connect");
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut req = Request::new(Method::Get, "/trunc", Vec::new());
    req.headers.append("Host", "example.test");
    conn.send_request(&req).expect("send");

    let err = conn
        .read_response()
        .expect_err("truncated message must error");
    assert!(matches!(err, ConnectionError::Eof), "got {err:?}");
    server.join().expect("server thread");
}
