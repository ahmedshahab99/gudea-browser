//! Host-driven download transfer loop.
//!
//! The driver connects the deterministic [`DownloadManager`] to an injected
//! [`DownloadTransport`] and [`DownloadSink`]. It owns no sockets, no wall
//! clock and no filesystem paths; the embedder supplies those through the
//! traits. Testing therefore needs no network and no temporary files.
//!
//! [`DownloadDriver::run_to_quiet`] uses the driver's one owned sink (right
//! for a single download). [`DownloadDriver::run_one`] takes a caller-supplied
//! sink per record, which the native shell needs: a real file sink is bound
//! to one target filename, so concurrent downloads must never share one.

use gudea_storage::{DownloadPhase, KvStore, VersionedDownloadRecord};

use crate::{
    clock::Clock,
    manager::{DownloadError, DownloadManager},
    transport::{DownloadSink, DownloadTransport, TransferPart, TransferRequest},
};

/// Drives active downloads to completion using injected I/O.
pub struct DownloadDriver<'a, S: KvStore, C: Clock, T: DownloadTransport, K: DownloadSink> {
    manager: &'a mut DownloadManager<S, C>,
    transport: T,
    sink: K,
}

impl<'a, S: KvStore, C: Clock, T: DownloadTransport, K: DownloadSink>
    DownloadDriver<'a, S, C, T, K>
{
    pub fn new(manager: &'a mut DownloadManager<S, C>, transport: T, sink: K) -> Self {
        Self {
            manager,
            transport,
            sink,
        }
    }

    pub fn manager(&self) -> &DownloadManager<S, C> {
        self.manager
    }

    pub fn manager_mut(&mut self) -> &mut DownloadManager<S, C> {
        self.manager
    }

    pub fn sink(&self) -> &K {
        &self.sink
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Cancel an active download: discard partial state in the owned sink and
    /// record the cancellation. Returns the manager's typed error if the id
    /// is unknown.
    pub fn cancel(&mut self, id: u64) -> Result<(), DownloadError> {
        let _ = self.sink.abort();
        self.manager.cancel(id)
    }

    /// Transfer one active download into a caller-supplied sink.
    ///
    /// Pumps queued downloads first; a record that is not `Active` after
    /// pumping is left untouched and reports `Ok(())`.
    pub fn run_one(&mut self, id: u64, sink: &mut dyn DownloadSink) -> Result<(), DownloadError> {
        self.manager.pump()?;
        let record = self.manager.require(id)?;
        if record.phase != DownloadPhase::Active {
            return Ok(());
        }
        transfer_one(self.manager, &mut self.transport, sink, &record)
    }

    /// Pump queued downloads and finish every active one into the owned sink.
    ///
    /// Returns the number of transfer attempts made. A failed attempt is
    /// recorded as `Failed` and does not stop later downloads; the first
    /// error is returned after all attempts have been processed. Prefer
    /// [`DownloadDriver::run_one`] with a per-record sink when more than one
    /// download can be active.
    pub fn run_to_quiet(&mut self) -> Result<usize, DownloadError> {
        let mut attempts = 0usize;
        let limit = self.manager.record_count().saturating_mul(2).max(1);
        let mut first_error: Option<DownloadError> = None;

        loop {
            self.manager.pump()?;
            let active = self.manager.list_by_phase(DownloadPhase::Active);
            if active.is_empty() {
                break;
            }
            if attempts >= limit {
                return Err(DownloadError::InvalidInput(
                    "download driver exceeded its attempt limit".into(),
                ));
            }

            let record = active[0].clone();
            attempts += 1;
            if let Err(error) =
                transfer_one(self.manager, &mut self.transport, &mut self.sink, &record)
            {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(attempts),
        }
    }
}

/// Transfer a single active record: ranged fetch into `sink`, then commit and
/// complete — or abort and fail. The record's reported total is not stored
/// (the manager has no field for it yet).
fn transfer_one<S: KvStore, C: Clock, T: DownloadTransport>(
    manager: &mut DownloadManager<S, C>,
    transport: &mut T,
    sink: &mut dyn DownloadSink,
    record: &VersionedDownloadRecord,
) -> Result<(), DownloadError> {
    let request = TransferRequest {
        url: record.url.clone(),
        target: record.target.clone(),
        range: manager.next_range(record.id)?,
        headers: vec![("Accept-Encoding".to_string(), "identity".to_string())],
    };

    let mut received = 0u64;
    let mut total: Option<u64> = None;
    let fetch = transport.fetch(&request, &mut |part: TransferPart| {
        sink.write(&part.bytes)?;
        received += part.bytes.len() as u64;
        if part.total.is_some() {
            total = Some(part.total.unwrap_or(0));
        }
        Ok(())
    });

    match fetch {
        Ok(()) => {
            let _ = total;
            match sink
                .commit()
                .map_err(DownloadError::from)
                .and_then(|()| manager.tick_chunk(record.id, received))
                .and_then(|()| manager.complete(record.id))
            {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = sink.abort();
                    let _ = manager.fail(record.id);
                    Err(error)
                }
            }
        }
        Err(error) => {
            let _ = sink.abort();
            match manager.fail(record.id) {
                Ok(()) => Err(DownloadError::Io(error.to_string())),
                Err(manager_error) => Err(manager_error),
            }
        }
    }
}
