//! Real download I/O for the native shell.
//!
//! `gudea-downloads` stays std-only: this module is the adapter that connects
//! its injected traits to the engine's [`FetchSession`] and to the local
//! filesystem. Tests use the scripted doubles in that crate instead, so no
//! test here opens a socket or writes a file.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use gudea_downloads::{
    DownloadSink, DownloadTransport, TransferPart, TransferRequest, TransportError,
};
use gudea_network::fetch::{FetchSession, ResourceType};

/// HTTP-backed transport for a single download segment.
pub struct NetworkDownloadTransport {
    session: FetchSession,
}

impl Default for NetworkDownloadTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkDownloadTransport {
    pub fn new() -> Self {
        Self {
            session: FetchSession::new(),
        }
    }

    /// Use a session with a caller-injected transport, cache policy or clock.
    pub fn with_session(session: FetchSession) -> Self {
        Self { session }
    }

    pub fn session(&self) -> &FetchSession {
        &self.session
    }
}

impl DownloadTransport for NetworkDownloadTransport {
    fn fetch(
        &mut self,
        request: &TransferRequest,
        on_part: &mut dyn FnMut(TransferPart) -> Result<(), TransportError>,
    ) -> Result<(), TransportError> {
        let mut headers = request.headers.clone();
        headers.push(("Range".to_string(), request.range.as_header_value()));
        let response = self
            .session
            .fetch_with_headers(&request.url, ResourceType::Document, &headers)
            .map_err(|error| TransportError::Http(error.to_string()))?;
        if !(200..=299).contains(&response.status) {
            return Err(TransportError::Http(format!(
                "download returned status {}",
                response.status
            )));
        }
        on_part(TransferPart {
            bytes: response.body,
            total: total_from_headers(&response.headers),
        })
    }
}

/// Read a total length from `Content-Length` or a `Content-Range` suffix.
fn total_from_headers(headers: &[(String, String)]) -> Option<u64> {
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-range") {
            if let Some((_, length)) = value.rsplit_once('/') {
                if let Ok(total) = length.parse::<u64>() {
                    return Some(total);
                }
            }
        }
    }
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-length") {
            if let Ok(total) = value.parse::<u64>() {
                return Some(total);
            }
        }
    }
    None
}

/// Writes streamed bytes to `<directory>/<target>.part`, renaming on commit.
pub struct FileSink {
    directory: PathBuf,
    target: String,
    path: PathBuf,
    file: Option<fs::File>,
}

impl FileSink {
    pub fn new(directory: impl Into<PathBuf>, target: &str) -> io::Result<Self> {
        if !safe_target(target) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "download target must be a plain filename",
            ));
        }
        let directory = directory.into();
        let path = directory.join(format!("{target}.part"));
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        Ok(Self {
            directory,
            target: target.to_string(),
            path,
            file: Some(file),
        })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn target(&self) -> &str {
        &self.target
    }
}

fn safe_target(target: &str) -> bool {
    !target.is_empty()
        && target != "."
        && target != ".."
        && !target.contains('/')
        && !target.contains('\\')
        && !target.contains('\0')
}

impl DownloadSink for FileSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.write_all(bytes),
            None => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "sink already closed",
            )),
        }
    }

    fn commit(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let final_path = self.directory.join(&self.target);
        fs::rename(&self.path, final_path)
    }

    fn abort(&mut self) -> io::Result<()> {
        self.file.take();
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{safe_target, total_from_headers};

    #[test]
    fn total_prefers_content_range() {
        let headers = vec![
            ("Content-Length".into(), "12".into()),
            ("Content-Range".into(), "bytes 0-11/99".into()),
        ];
        assert_eq!(total_from_headers(&headers), Some(99));
    }

    #[test]
    fn total_falls_back_to_content_length() {
        let headers = vec![("content-length".into(), "42".into())];
        assert_eq!(total_from_headers(&headers), Some(42));
    }

    #[test]
    fn malformed_total_is_none() {
        let headers = vec![("Content-Length".into(), "nope".into())];
        assert_eq!(total_from_headers(&headers), None);
    }

    #[test]
    fn transport_sends_range_header_and_returns_one_part() {
        use std::cell::RefCell;
        use std::rc::Rc;

        use gudea_downloads::{ByteRange, DownloadTransport, TransferRequest};
        use gudea_network::fetch::FetchSession;

        let seen = Rc::new(RefCell::new(Vec::new()));
        let capture = seen.clone();
        let session = FetchSession::new().with_transport(move |_, request| {
            capture
                .borrow_mut()
                .push(request.headers.get("Range").map(str::to_string));
            let mut response = gudea_network::http::Response::new(206, b"xyz".to_vec());
            response.headers.insert("Content-Range", "bytes 5-7/8");
            Ok(response)
        });
        let mut transport = super::NetworkDownloadTransport::with_session(session);
        let request = TransferRequest {
            url: "http://example.test/a".to_string(),
            target: "a.txt".to_string(),
            range: ByteRange {
                start: 5,
                end: Some(7),
            },
            headers: vec![("Accept-Encoding".to_string(), "identity".to_string())],
        };
        let mut parts = Vec::new();
        transport
            .fetch(&request, &mut |part| {
                parts.push(part);
                Ok(())
            })
            .unwrap();

        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].bytes, b"xyz");
        assert_eq!(parts[0].total, Some(8));
        assert_eq!(seen.borrow()[0].as_deref(), Some("bytes=5-7"));
    }

    #[test]
    fn target_validation_rejects_paths() {
        assert!(safe_target("file.txt"));
        assert!(!safe_target("../escape.txt"));
        assert!(!safe_target("dir\\file.txt"));
        assert!(!safe_target(".."));
        assert!(!safe_target(""));
    }
}
