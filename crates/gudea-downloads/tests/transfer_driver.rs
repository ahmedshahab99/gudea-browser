//! Deterministic transfer-driver tests: no sockets, no filesystem, no clock.

use std::io;

use gudea_downloads::{
    ConcurrentPolicy, DownloadDriver, DownloadError, DownloadManager, DownloadPhase, ManualClock,
    MemorySink, ScriptedTransport, TransferPart, TransportError,
};
use gudea_storage::MemoryKv;

fn manager(max_active: usize) -> DownloadManager<MemoryKv, ManualClock> {
    DownloadManager::private(ManualClock::new(1_000), ConcurrentPolicy::new(max_active)).unwrap()
}

fn parts(bytes: &[u8], total: Option<u64>) -> Vec<TransferPart> {
    vec![TransferPart {
        bytes: bytes.to_vec(),
        total,
    }]
}

#[test]
fn fresh_transfer_writes_commits_and_completes() {
    let mut manager = manager(1);
    let id = manager.enqueue("https://example.com/a.txt", 5, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"abcde", Some(5)))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    assert_eq!(driver.run_to_quiet().unwrap(), 1);
    assert_eq!(driver.sink().bytes, b"abcde");
    assert_eq!(driver.sink().commits, 1);
    assert_eq!(
        driver.manager().get(id).unwrap().phase,
        DownloadPhase::Completed
    );
    assert_eq!(driver.manager().get(id).unwrap().received_bytes, 5);
}

#[test]
fn resume_sends_the_range_header_from_next_range() {
    let mut manager = manager(1);
    manager
        .enqueue("https://example.com/big.bin", 1_000, 400)
        .unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"xyz", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    driver.run_to_quiet().unwrap();
    assert_eq!(
        driver.transport().requests[0].range.as_header_value(),
        "bytes=400-999"
    );
}

#[test]
fn transport_error_fails_without_commit() {
    let mut manager = manager(1);
    let id = manager.enqueue("https://example.com/c.txt", 3, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Err(TransportError::Http("500".into()))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    let error = driver.run_to_quiet().unwrap_err();
    assert!(matches!(error, DownloadError::Io(_)));
    assert_eq!(driver.sink().commits, 0);
    assert_eq!(driver.sink().aborts, 1);
    assert_eq!(
        driver.manager().get(id).unwrap().phase,
        DownloadPhase::Failed
    );
}

#[test]
fn sink_error_fails_without_complete() {
    struct FailingSink;
    impl gudea_downloads::DownloadSink for FailingSink {
        fn write(&mut self, _: &[u8]) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Other, "disk full"))
        }
        fn commit(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn abort(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut manager = manager(1);
    let id = manager.enqueue("https://example.com/d.txt", 3, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"abc", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, FailingSink);

    assert!(driver.run_to_quiet().is_err());
    assert_eq!(
        driver.manager().get(id).unwrap().phase,
        DownloadPhase::Failed
    );
}

#[test]
fn cancel_aborts_without_commit() {
    let mut manager = manager(1);
    let id = manager.enqueue("https://example.com/e.txt", 3, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"abc", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    driver.cancel(id).unwrap();
    assert_eq!(driver.sink().aborts, 1);
    assert_eq!(
        driver.manager().get(id).unwrap().phase,
        DownloadPhase::Canceled
    );
    assert_eq!(driver.run_to_quiet().unwrap(), 0);
}

#[test]
fn completed_transfer_is_not_restarted() {
    let mut manager = manager(1);
    manager.enqueue("https://example.com/f.txt", 3, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"abc", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    assert_eq!(driver.run_to_quiet().unwrap(), 1);
    assert_eq!(driver.run_to_quiet().unwrap(), 0);
    assert_eq!(driver.sink().commits, 1);
}

#[test]
fn run_one_keeps_per_record_sinks_separate() {
    let mut manager = manager(2);
    let first = manager
        .enqueue("https://example.com/one.txt", 3, 0)
        .unwrap();
    let second = manager
        .enqueue("https://example.com/two.txt", 3, 0)
        .unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"111", None)), Ok(parts(b"222", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    let mut sink_one = MemorySink::default();
    let mut sink_two = MemorySink::default();
    driver.run_one(first, &mut sink_one).unwrap();
    driver.run_one(second, &mut sink_two).unwrap();

    assert_eq!(sink_one.bytes, b"111");
    assert_eq!(sink_two.bytes, b"222");
    assert_eq!(sink_one.commits, 1);
    assert_eq!(sink_two.commits, 1);
    assert_eq!(
        driver.manager().get(first).unwrap().phase,
        DownloadPhase::Completed
    );
    assert_eq!(
        driver.manager().get(second).unwrap().phase,
        DownloadPhase::Completed
    );
}

#[test]
fn zero_capacity_never_invokes_the_transport() {
    let mut manager = manager(0);
    manager.enqueue("https://example.com/g.txt", 3, 0).unwrap();
    let transport = ScriptedTransport::new(vec![Ok(parts(b"abc", None))]);
    let mut driver = DownloadDriver::new(&mut manager, transport, MemorySink::default());

    assert_eq!(driver.run_to_quiet().unwrap(), 0);
    assert!(driver.transport().requests.is_empty());
}
