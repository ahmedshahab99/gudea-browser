//! Crash-recovery dirty-flag protocol.
//!
//! **Status: Implemented and tested.**
//!
//! # Protocol (documented)
//!
//! 1. **Mark dirty on session mutation.** [`crate::session::SessionStore::save`]
//!    (the save-on-change entry point) marks the flag *before* writing any
//!    new snapshot record, and [`crate::session::SessionStore::load`] re-arms
//!    it because a loaded session is live. Embedders that mutate the model
//!    without saving immediately can call [`mark_dirty`] themselves.
//! 2. **Clear on clean shutdown.** [`mark_clean_shutdown`] (used by
//!    [`crate::session::SessionStore::shutdown_clean`] after the final
//!    save) removes the flag. Its absence means the last session ended
//!    through the clean path.
//! 3. **Loading a dirty session** reports `unclean_shutdown: true` on the
//!    loaded [`crate::session::Session`] and keeps the **last committed
//!    snapshot** (see the generation protocol in [`crate::session`]) — tabs
//!    are never lost: a crash can lose at most mutations that were never
//!    saved.
//!
//! The flag is a single key ([`DIRTY_KEY`]) whose *presence* is the signal,
//! so a torn write of the flag value cannot create a false "clean" state.

use std::io;

use gudea_storage::KvStore;

/// Key holding the dirty flag. Present = a session was live and mutating
/// (i.e. the process did not reach [`mark_clean_shutdown`]).
pub const DIRTY_KEY: &[u8] = b"session/dirty";

/// Mark the session dirty (idempotent — no repeated log appends).
pub fn mark_dirty<S: KvStore>(store: &mut S) -> io::Result<()> {
    if is_dirty(store) {
        return Ok(());
    }
    store.put(DIRTY_KEY, b"")
}

/// Record a clean shutdown: clear the flag and flush. Only call after the
/// final session snapshot has been saved.
pub fn mark_clean_shutdown<S: KvStore>(store: &mut S) -> io::Result<()> {
    store.delete(DIRTY_KEY)?;
    store.flush()
}

/// `true` when the dirty flag is set (the previous session did not shut
/// down cleanly).
pub fn is_dirty<S: KvStore>(store: &S) -> bool {
    store.get(DIRTY_KEY).is_some()
}

/// Crash-detection result computed at session load.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RecoveryStatus {
    /// `true` when the session being loaded was left dirty — the previous
    /// process ended without [`mark_clean_shutdown`] (crash or kill).
    pub unclean_shutdown: bool,
}

/// Compute the recovery status of the store's session.
pub fn detect<S: KvStore>(store: &S) -> RecoveryStatus {
    RecoveryStatus {
        unclean_shutdown: is_dirty(store),
    }
}
