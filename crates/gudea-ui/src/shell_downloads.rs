//! Shell-side download bookkeeping: owns the in-memory
//! [`DownloadManager`], an injected transport and a per-record sink factory,
//! and pumps active transfers through [`DownloadDriver::run_one`].
//!
//! Each record gets its own sink from the factory, because a real file sink
//! is bound to one target filename: concurrent downloads must never share
//! one. The manager uses the memory-only store
//! ([`DownloadManager::private`]), so records from this slice are **not**
//! persisted across runs and never touch the profile's `downloads.log`.
//! Production wiring ([`ProductionShellDownloads`]) supplies the network
//! transport and a [`FileSink`] factory rooted at a download directory;
//! tests inject scripted fakes instead, so no test here opens a socket or
//! writes a file.

use std::{
    io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use gudea_downloads::{
    Clock, ConcurrentPolicy, DownloadDriver, DownloadError, DownloadManager, DownloadPhase,
    DownloadSink, DownloadTransport, MemorySink,
};
use gudea_storage::{MemoryKv, VersionedDownloadRecord};

use crate::download_io::{FileSink, NetworkDownloadTransport};

/// Builds the sink that receives one record's bytes. Called once per record
/// per pump attempt, so every download writes through its own sink.
pub type SinkFactory =
    Box<dyn FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>>>;

/// Wall-clock [`Clock`] for the production shell. Only millisecond
/// differences feed the manager's speed math; tests inject
/// [`gudea_downloads::ManualClock`] instead and assert no timestamps.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64)
    }
}

/// Outcome of one [`ShellDownloads::pump`] pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShellPumpReport {
    /// Transfers attempted (one per record handed to the driver).
    pub attempted: usize,
    /// Records that reached `Completed` during this pass.
    pub completed: usize,
    /// Records that reached `Failed` during this pass (transport/sink
    /// errors, or a sink factory that could not build a sink at all).
    pub failed: usize,
}

impl ShellPumpReport {
    /// Number of records whose state changed terminally in this pass.
    pub fn changed_count(&self) -> usize {
        self.completed + self.failed
    }

    /// Whether the window should refresh anything (e.g. the downloads
    /// panel) because of this pass.
    pub fn changed(&self) -> bool {
        self.changed_count() > 0
    }
}

/// Derive a safe, plain target filename from a URL's last path segment.
///
/// Query (`?`) and fragment (`#`) are stripped first. Valid `%XX` sequences
/// are percent-decoded minimally (invalid sequences are left as-is), then
/// the result is re-sanitized: anything outside `[A-Za-z0-9._-]` becomes
/// `_`, leading/trailing dots and underscores are trimmed, so an encoded
/// separator such as `%2F` can never reintroduce a path component. An empty
/// or dot-only segment falls back to `"download.bin"`. The manager applies
/// its own sanitize + collision pass on top of this hint when enqueueing.
pub fn download_target_filename(url: &str) -> String {
    let without_query = match url.find(['?', '#']) {
        Some(i) => &url[..i],
        None => url,
    };
    // A scheme URL with no path at all (`https://host`, `https://host?q=1`)
    // has no filename segment — the host is not one — so fall back early.
    let path = match without_query.find("://") {
        Some(i) => match without_query[i + 3..].find('/') {
            Some(j) => &without_query[i + 3 + j..],
            None => return "download.bin".to_string(),
        },
        None => without_query,
    };
    let segment = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or("");

    let decoded_bytes = percent_decode(segment.as_bytes());
    let decoded = String::from_utf8_lossy(&decoded_bytes);
    let mut name = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            name.push(ch);
        } else {
            name.push('_');
        }
    }
    let trimmed = name.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// A sink factory that writes each record to `<directory>/<target>` via
/// [`FileSink`], creating the directory on first use.
pub fn file_sink_factory(
    directory: PathBuf,
) -> impl FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>> {
    move |record| {
        std::fs::create_dir_all(&directory)?;
        Ok(Box::new(FileSink::new(&directory, &record.target)?) as Box<dyn DownloadSink>)
    }
}

/// Owns an in-memory download manager plus the injected transport and sink
/// factory, and drives transfers on demand via [`ShellDownloads::pump`].
pub struct ShellDownloads<C: Clock, T: DownloadTransport, F> {
    manager: DownloadManager<MemoryKv, C>,
    transport: T,
    sink_factory: F,
}

impl<C: Clock, T: DownloadTransport, F> ShellDownloads<C, T, F>
where
    F: FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>>,
{
    /// Build a shell over a fresh memory-only manager.
    pub fn new(clock: C, transport: T, sink_factory: F) -> io::Result<Self> {
        Self::with_policy(clock, transport, sink_factory, ConcurrentPolicy::default())
    }

    /// Build a shell with an explicit concurrency policy.
    pub fn with_policy(
        clock: C,
        transport: T,
        sink_factory: F,
        policy: ConcurrentPolicy,
    ) -> io::Result<Self> {
        Ok(Self {
            manager: DownloadManager::private(clock, policy)?,
            transport,
            sink_factory,
        })
    }

    /// Borrow the injected transport (e.g. to inspect scripted requests).
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Enqueue `url` as a new download with an unknown total size. The
    /// stored target filename is derived by [`download_target_filename`]
    /// and made collision-free by the manager.
    pub fn enqueue(&mut self, url: &str) -> Result<u64, DownloadError> {
        let url = url.trim();
        if url.is_empty() {
            return Err(DownloadError::InvalidInput(
                "download URL is empty".to_string(),
            ));
        }
        let hint = download_target_filename(url);
        self.manager.enqueue_with_target(url, &hint, 0, 0)
    }

    /// All records, in ascending id order.
    pub fn list(&self) -> Vec<VersionedDownloadRecord> {
        self.manager.list()
    }

    /// One record by id, if it exists.
    pub fn get(&self, id: u64) -> Option<VersionedDownloadRecord> {
        self.manager.get(id)
    }

    /// Run each active record to completion (or failure) through a fresh
    /// driver and its own sink from the factory. Completing a record frees
    /// a concurrency slot, so newly promoted records are pumped in the same
    /// pass. Errors are logged, never panicked on, and one bad download
    /// does not stop the others.
    pub fn pump(&mut self) -> ShellPumpReport {
        let mut report = ShellPumpReport::default();
        // Every iteration terminally resolves one record (or fails it when
        // its sink cannot be built), so this bound is generous, not load
        // bearing: it only guards against a pathological non-terminating
        // driver/manager pairing.
        let limit = self
            .manager
            .record_count()
            .saturating_mul(2)
            .saturating_add(1);
        let mut iterations = 0usize;
        while iterations <= limit {
            if let Err(error) = self.manager.pump() {
                eprintln!("gudea-window: download promotion failed: {error}");
                break;
            }
            let Some(record) = self
                .manager
                .list_by_phase(DownloadPhase::Active)
                .into_iter()
                .next()
            else {
                break;
            };
            iterations += 1;
            let id = record.id;

            let mut sink = match (self.sink_factory)(&record) {
                Ok(sink) => sink,
                Err(error) => {
                    eprintln!("gudea-window: download {id} has no usable sink: {error}");
                    report.failed += 1;
                    if let Err(fail_error) = self.manager.fail(id) {
                        eprintln!(
                            "gudea-window: download {id} could not be marked failed: {fail_error}"
                        );
                    }
                    continue;
                }
            };

            report.attempted += 1;
            // `run_one` uses the per-record sink passed in; the driver's
            // owned sink is only there to satisfy its constructor and is
            // never written through this path.
            let result = {
                let mut driver = DownloadDriver::new(
                    &mut self.manager,
                    &mut self.transport,
                    MemorySink::default(),
                );
                driver.run_one(id, sink.as_mut())
            };
            match result {
                Ok(()) => match self.manager.get(id).map(|r| r.phase) {
                    Some(DownloadPhase::Completed) => report.completed += 1,
                    Some(DownloadPhase::Failed) => report.failed += 1,
                    _ => {}
                },
                Err(error) => {
                    eprintln!("gudea-window: download {id} failed: {error}");
                    // The driver marks the record Failed on transfer errors;
                    // only count/state-fix here if it is somehow still Active.
                    match self.manager.get(id).map(|r| r.phase) {
                        Some(DownloadPhase::Failed) => report.failed += 1,
                        Some(DownloadPhase::Active) => {
                            let _ = self.manager.fail(id);
                            report.failed += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
        report
    }
}

/// The production sink factory type used by [`ProductionShellDownloads`].
pub type ProductionSinkFactory =
    Box<dyn FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>>>;

/// Shell downloads wired to the network transport and `FileSink`.
pub type ProductionShellDownloads =
    ShellDownloads<SystemClock, NetworkDownloadTransport, ProductionSinkFactory>;

impl ProductionShellDownloads {
    /// Build the production shell writing into `download_dir`.
    pub fn production(download_dir: PathBuf) -> io::Result<Self> {
        let factory: ProductionSinkFactory = Box::new(file_sink_factory(download_dir));
        Self::new(SystemClock, NetworkDownloadTransport::new(), factory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    use gudea_downloads::{ManualClock, ScriptedTransport, TransferPart, TransportError};

    fn parts(bytes: &[u8]) -> Vec<TransferPart> {
        vec![TransferPart {
            bytes: bytes.to_vec(),
            total: None,
        }]
    }

    /// Sink whose bytes stay observable after the pump drops its box.
    #[derive(Clone, Default)]
    struct CapturedSink(Rc<RefCell<Vec<u8>>>);

    impl DownloadSink for CapturedSink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }
        fn commit(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn abort(&mut self) -> io::Result<()> {
            self.0.borrow_mut().clear();
            Ok(())
        }
    }

    type Captures = Rc<RefCell<BTreeMap<String, Rc<RefCell<Vec<u8>>>>>>;

    fn capturing_factory(
        captures: Captures,
    ) -> impl FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>> {
        move |record| {
            let cell = Rc::new(RefCell::new(Vec::new()));
            captures
                .borrow_mut()
                .insert(record.target.clone(), cell.clone());
            Ok(Box::new(CapturedSink(cell)) as Box<dyn DownloadSink>)
        }
    }

    fn captured(captures: &Captures, target: &str) -> Vec<u8> {
        captures
            .borrow()
            .get(target)
            .map(|cell| cell.borrow().clone())
            .unwrap_or_default()
    }

    type TestShell = ShellDownloads<
        ManualClock,
        ScriptedTransport,
        Box<dyn FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>>>,
    >;

    fn test_shell(
        outcomes: Vec<Result<Vec<TransferPart>, TransportError>>,
        captures: Captures,
    ) -> TestShell {
        ShellDownloads::new(
            ManualClock::new(1_000),
            ScriptedTransport::new(outcomes),
            Box::new(capturing_factory(captures))
                as Box<dyn FnMut(&VersionedDownloadRecord) -> io::Result<Box<dyn DownloadSink>>>,
        )
        .unwrap()
    }

    #[test]
    fn enqueue_and_pump_completes_into_the_records_own_sink() {
        let captures: Captures = Rc::new(RefCell::new(BTreeMap::new()));
        let mut shell = test_shell(vec![Ok(parts(b"hello"))], captures.clone());

        let id = shell
            .enqueue("https://files.test/docs/hello.txt?token=1#frag")
            .unwrap();
        let record = shell.get(id).unwrap();
        assert_eq!(record.target, "hello.txt");
        assert_eq!(record.url, "https://files.test/docs/hello.txt?token=1#frag");

        let report = shell.pump();
        assert_eq!(report.attempted, 1);
        assert_eq!(report.completed, 1);
        assert_eq!(report.failed, 0);
        assert!(report.changed());

        let record = shell.get(id).unwrap();
        assert_eq!(record.phase, DownloadPhase::Completed);
        assert_eq!(record.received_bytes, 5);
        assert_eq!(captured(&captures, "hello.txt"), b"hello");

        // A second pump is a no-op: completed records are never re-fetched
        // (the scripted transport is exhausted and would fail if called).
        let report = shell.pump();
        assert_eq!(report, ShellPumpReport::default());
        assert!(!report.changed());
        assert_eq!(captured(&captures, "hello.txt"), b"hello");
    }

    #[test]
    fn two_downloads_keep_separate_sinks() {
        let captures: Captures = Rc::new(RefCell::new(BTreeMap::new()));
        let mut shell = test_shell(vec![Ok(parts(b"111")), Ok(parts(b"222"))], captures.clone());

        // Same basename from different hosts: the manager allocates a
        // collision-free second target, and each sink stays separate.
        let first = shell.enqueue("https://a.test/x/data.bin").unwrap();
        let second = shell.enqueue("https://b.test/y/data.bin").unwrap();
        assert_eq!(shell.get(first).unwrap().target, "data.bin");
        assert_eq!(shell.get(second).unwrap().target, "data (1).bin");

        let report = shell.pump();
        assert_eq!(report.attempted, 2);
        assert_eq!(report.completed, 2);
        assert_eq!(report.failed, 0);

        assert_eq!(captured(&captures, "data.bin"), b"111");
        assert_eq!(captured(&captures, "data (1).bin"), b"222");
        assert_eq!(shell.get(first).unwrap().phase, DownloadPhase::Completed);
        assert_eq!(shell.get(second).unwrap().phase, DownloadPhase::Completed);
        assert_eq!(shell.list().len(), 2);
    }

    #[test]
    fn transport_failure_marks_failed_and_does_not_block_the_next() {
        let captures: Captures = Rc::new(RefCell::new(BTreeMap::new()));
        let mut shell = test_shell(
            vec![
                Err(TransportError::Http("500".to_string())),
                Ok(parts(b"ok")),
            ],
            captures.clone(),
        );

        let first = shell.enqueue("https://a.test/bad.txt").unwrap();
        let second = shell.enqueue("https://a.test/good.txt").unwrap();
        let report = shell.pump();

        assert_eq!(report.attempted, 2);
        assert_eq!(report.completed, 1);
        assert_eq!(report.failed, 1);
        assert_eq!(shell.get(first).unwrap().phase, DownloadPhase::Failed);
        assert_eq!(shell.get(second).unwrap().phase, DownloadPhase::Completed);
        assert_eq!(captured(&captures, "good.txt"), b"ok");
        assert_eq!(shell.transport().requests.len(), 2);
    }

    #[test]
    fn sink_factory_failure_fails_without_touching_the_transport() {
        let mut shell = ShellDownloads::new(
            ManualClock::new(1_000),
            ScriptedTransport::new(vec![Ok(parts(b"never"))]),
            |_: &VersionedDownloadRecord| -> io::Result<Box<dyn DownloadSink>> {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "no dir"))
            },
        )
        .unwrap();

        let id = shell.enqueue("https://a.test/f.txt").unwrap();
        let report = shell.pump();
        assert_eq!(report.failed, 1);
        assert_eq!(report.completed, 0);
        assert_eq!(shell.get(id).unwrap().phase, DownloadPhase::Failed);
        assert!(shell.transport().requests.is_empty());
    }

    #[test]
    fn enqueue_rejects_an_empty_url() {
        let captures: Captures = Rc::new(RefCell::new(BTreeMap::new()));
        let mut shell = test_shell(vec![], captures);
        assert!(matches!(
            shell.enqueue("  "),
            Err(DownloadError::InvalidInput(_))
        ));
        assert!(shell.list().is_empty());
    }

    #[test]
    fn target_filename_strips_query_and_fragment() {
        assert_eq!(
            download_target_filename("https://x.test/a/b.zip?token=1#part"),
            "b.zip"
        );
        assert_eq!(
            download_target_filename("https://x.test/a/b.zip#part?x=1"),
            "b.zip"
        );
    }

    #[test]
    fn target_filename_falls_back_when_no_segment_remains() {
        assert_eq!(download_target_filename("https://x.test"), "download.bin");
        assert_eq!(download_target_filename("https://x.test/"), "download.bin");
        assert_eq!(
            download_target_filename("https://x.test?q=1"),
            "download.bin"
        );
        assert_eq!(
            download_target_filename("https://x.test/..."),
            "download.bin"
        );
        assert_eq!(download_target_filename(""), "download.bin");
    }

    #[test]
    fn target_filename_decodes_percent_sequences_then_resanitizes() {
        assert_eq!(
            download_target_filename("https://x.test/my%20file.txt"),
            "my_file.txt"
        );
        // An encoded separator or traversal cannot escape the plain name.
        let name = download_target_filename("https://x.test/%2E%2E%2Fetc%2Fpasswd");
        assert_eq!(name, "etc_passwd");
        assert!(!name.contains('/') && !name.contains('\\'));
        // An invalid escape is left as-is (then sanitized), not an error.
        assert_eq!(
            download_target_filename("https://x.test/100%.txt"),
            "100_.txt"
        );
    }

    #[test]
    fn target_filename_is_always_a_plain_name() {
        for url in [
            "https://x.test/a\\b.txt",
            "https://x.test/CON",
            "https://x.test/a b:c*d.txt",
            "file:///tmp/thing.bin",
        ] {
            let name = download_target_filename(url);
            assert!(!name.contains('/'), "{url} -> {name}");
            assert!(!name.contains('\\'), "{url} -> {name}");
            assert!(!name.is_empty(), "{url} -> {name}");
        }
        assert_eq!(
            download_target_filename("file:///tmp/thing.bin"),
            "thing.bin"
        );
    }
}
