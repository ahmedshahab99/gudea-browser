//! Injected transfer and sink seams for real downloads.
//!
//! The manager stays std-only and deterministic: this module only describes
//! I/O through traits. The native shell supplies a real adapter; tests supply
//! scripted doubles. Nothing here opens a socket or writes a file.

use std::{collections::VecDeque, fmt, io};

use crate::manager::ByteRange;

/// A single ranged GET request derived from a download record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferRequest {
    pub url: String,
    /// Sanitized target filename (never a path).
    pub target: String,
    pub range: ByteRange,
    pub headers: Vec<(String, String)>,
}

/// One chunk delivered by a transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferPart {
    pub bytes: Vec<u8>,
    /// Total length when the response reported one.
    pub total: Option<u64>,
}

/// Typed failures reported by an adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    Io(String),
    Http(String),
    Aborted,
}

impl From<io::Error> for TransportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "transfer I/O error: {msg}"),
            Self::Http(msg) => write!(f, "transfer HTTP error: {msg}"),
            Self::Aborted => write!(f, "transfer aborted"),
        }
    }
}

impl std::error::Error for TransportError {}

/// Fetches one download segment, streaming parts to `on_part`.
pub trait DownloadTransport {
    fn fetch(
        &mut self,
        request: &TransferRequest,
        on_part: &mut dyn FnMut(TransferPart) -> Result<(), TransportError>,
    ) -> Result<(), TransportError>;
}

/// Forwarding impl so a controller can lend its transport to a driver
/// without giving up ownership.
impl<T: DownloadTransport + ?Sized> DownloadTransport for &mut T {
    fn fetch(
        &mut self,
        request: &TransferRequest,
        on_part: &mut dyn FnMut(TransferPart) -> Result<(), TransportError>,
    ) -> Result<(), TransportError> {
        (**self).fetch(request, on_part)
    }
}

/// Receives streamed bytes and finalizes or discards the target.
pub trait DownloadSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn commit(&mut self) -> io::Result<()>;
    fn abort(&mut self) -> io::Result<()>;
}

/// Deterministic transport double for tests.
#[derive(Clone, Debug, Default)]
pub struct ScriptedTransport {
    outcomes: VecDeque<Result<Vec<TransferPart>, TransportError>>,
    /// Requests observed so far, in order.
    pub requests: Vec<TransferRequest>,
}

impl ScriptedTransport {
    pub fn new(outcomes: Vec<Result<Vec<TransferPart>, TransportError>>) -> Self {
        Self {
            outcomes: outcomes.into(),
            requests: Vec::new(),
        }
    }
}

impl DownloadTransport for ScriptedTransport {
    fn fetch(
        &mut self,
        request: &TransferRequest,
        on_part: &mut dyn FnMut(TransferPart) -> Result<(), TransportError>,
    ) -> Result<(), TransportError> {
        self.requests.push(request.clone());
        match self.outcomes.pop_front() {
            Some(Ok(parts)) => {
                for part in parts {
                    on_part(part)?;
                }
                Ok(())
            }
            Some(Err(error)) => Err(error),
            None => Err(TransportError::Aborted),
        }
    }
}

/// In-memory sink double for tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemorySink {
    pub bytes: Vec<u8>,
    pub commits: usize,
    pub aborts: usize,
}

impl DownloadSink for MemorySink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn commit(&mut self) -> io::Result<()> {
        self.commits += 1;
        Ok(())
    }

    fn abort(&mut self) -> io::Result<()> {
        self.bytes.clear();
        self.aborts += 1;
        Ok(())
    }
}
