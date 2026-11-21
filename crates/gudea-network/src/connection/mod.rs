//! Connection layer over [`std::net::TcpStream`].
//!
//! **Status: Implemented and tested** against a local loopback
//! [`std::net::TcpListener`] (deterministic, no external network):
//! connect with timeout, `send_request` (serialized HTTP/1.1 request),
//! `read_response` with `set_read_timeout`-based read timeouts and real
//! framing-driven message assembly (`Content-Length`, `chunked`,
//! connection-close).
//!
//! **Planned:** TLS (e.g. `rustls`, per `documentation/dependencies.md`),
//! connection pooling/reuse, HTTP/2 and HTTP/3 connections, proxies
//! (CONNECT), and a custom DNS resolver (today name resolution uses the
//! operating system through `std::net::ToSocketAddrs`).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::http::{self, Completeness, HttpError, MessageKind, Request, Response};

#[cfg(test)]
mod tests;

/// Maximum accepted message head (start line + headers).
pub const MAX_HEAD: usize = 64 * 1024;
/// Maximum accepted whole message while buffering.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// Errors from the connection layer: I/O, HTTP parsing, or framing.
#[derive(Debug)]
pub enum ConnectionError {
    /// Socket I/O failure (including read/connect timeouts).
    Io(io::Error),
    /// The peer sent malformed HTTP.
    Http(HttpError),
    /// The peer closed the connection before the message was complete.
    Eof,
    /// The message exceeded a buffering limit.
    MessageTooLarge { limit: usize },
}

impl std::fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectionError::Io(e) => write!(f, "I/O error: {e}"),
            ConnectionError::Http(e) => write!(f, "HTTP error: {e}"),
            ConnectionError::Eof => write!(f, "connection closed mid-message"),
            ConnectionError::MessageTooLarge { limit } => {
                write!(f, "message exceeded the {limit}-byte limit")
            }
        }
    }
}

impl std::error::Error for ConnectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConnectionError::Io(e) => Some(e),
            ConnectionError::Http(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for ConnectionError {
    fn from(e: io::Error) -> Self {
        ConnectionError::Io(e)
    }
}

impl From<HttpError> for ConnectionError {
    fn from(e: HttpError) -> Self {
        ConnectionError::Http(e)
    }
}

/// A blocking HTTP/1.1 connection over [`TcpStream`].
///
/// The stream is a plain TCP stream: **TLS is Planned** (never hand-rolled),
/// so this connection type is only appropriate for `http://` until the TLS
/// layer lands.
#[derive(Debug)]
pub struct HttpConnection {
    stream: TcpStream,
}

impl HttpConnection {
    /// Connect to `addr` (`"host:port"`), trying each resolved address with
    /// `connect_timeout` per attempt. Name resolution uses the operating
    /// system (`ToSocketAddrs`); a custom resolver is **Planned**.
    pub fn connect(addr: &str, connect_timeout: Duration) -> Result<Self, ConnectionError> {
        let addrs: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
        Self::connect_addrs(&addrs, connect_timeout)
    }

    /// Connect to the first reachable address in `addrs`.
    pub fn connect_addrs(
        addrs: &[SocketAddr],
        connect_timeout: Duration,
    ) -> Result<Self, ConnectionError> {
        let mut last_error: Option<io::Error> = None;
        for addr in addrs {
            match TcpStream::connect_timeout(addr, connect_timeout) {
                Ok(stream) => return Ok(HttpConnection { stream }),
                Err(e) => last_error = Some(e),
            }
        }
        Err(ConnectionError::Io(last_error.unwrap_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "no address to connect to")
        })))
    }

    /// Wrap an existing stream (e.g. accepted on the server side).
    pub fn from_stream(stream: TcpStream) -> Self {
        HttpConnection { stream }
    }

    /// Set the read timeout used by [`HttpConnection::read_response`]
    /// (see [`TcpStream::set_read_timeout`]).
    pub fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.stream.set_read_timeout(timeout)
    }

    /// Set the write timeout used by [`HttpConnection::send_request`].
    pub fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.stream.set_write_timeout(timeout)
    }

    /// Serialize and send a request.
    pub fn send_request(&mut self, request: &Request) -> Result<(), ConnectionError> {
        let bytes = request.to_bytes()?;
        self.stream.write_all(&bytes)?;
        self.stream.flush()?;
        Ok(())
    }

    /// Read one response message, assembling it according to its framing.
    ///
    /// `Content-Length` and `chunked` messages are complete as soon as their
    /// bytes arrive; close-delimited messages are read until the peer closes
    /// the connection. Read timeouts surface as [`ConnectionError::Io`].
    /// Trailing bytes after a framed message are discarded (no pipelining).
    pub fn read_response(&mut self) -> Result<Response, ConnectionError> {
        let mut buf: Vec<u8> = Vec::with_capacity(8 * 1024);
        let mut chunk = [0u8; 8 * 1024];
        loop {
            if buf.len() > MAX_MESSAGE {
                return Err(ConnectionError::MessageTooLarge {
                    limit: MAX_MESSAGE,
                });
            }
            match http::message_completeness(&buf, MessageKind::Response)? {
                Completeness::Complete(n) => return Ok(http::parse_response(&buf[..n])?),
                Completeness::NeedsEof | Completeness::Incomplete => {}
            }
            if !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() > MAX_HEAD {
                return Err(ConnectionError::MessageTooLarge { limit: MAX_HEAD });
            }
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return match http::message_completeness(&buf, MessageKind::Response)? {
                    Completeness::Complete(n) => Ok(http::parse_response(&buf[..n])?),
                    Completeness::NeedsEof => Ok(http::parse_response(&buf)?),
                    Completeness::Incomplete => Err(ConnectionError::Eof),
                };
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Access the underlying stream.
    pub fn get_ref(&self) -> &TcpStream {
        &self.stream
    }

    /// Consume the connection, returning the underlying stream.
    pub fn into_inner(self) -> TcpStream {
        self.stream
    }
}
