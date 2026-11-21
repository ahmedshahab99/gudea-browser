//! Tab suspension: a documented state machine, a policy-as-data evaluator,
//! and session-data preservation through `gudea-storage`.
//!
//! **Status: Implemented and tested.** Page-resource release at suspension
//! time is **Planned** (needs the future renderer/runtime hooks — see
//! *What suspension does not do yet* below).
//!
//! # State machine
//!
//! Events: `FinishLoad`, `Suspend(reason)`, `Access`, `Close`. The machine
//! is total over the four [`TabState`]s; every non-listed cell is a typed
//! error ([`TransitionError`]):
//!
//! | from \ event | FinishLoad | Suspend      | Access  | Close  |
//! |--------------|------------|--------------|---------|--------|
//! | `Loading`    | `Active`   | `Suspended`  | error   | `Closed` |
//! | `Active`     | error      | `Suspended`  | error   | `Closed` |
//! | `Suspended`  | error      | error        | `Active`| `Closed` |
//! | `Closed`     | error      | error        | error   | error  |
//!
//! * `Closed` is **terminal**: no event leaves it. Reopening is not a
//!   transition — [`crate::model::TabModel::reopen_tab`] creates a *new*
//!   tab (fresh id) restoring the old tab's session data.
//! * Timestamps: `FinishLoad` and `Access` set `last_active_at = now`;
//!   `Suspend` and `Close` deliberately do not touch timestamps.
//! * `Suspend` from `Loading` is legal: a tab that is still loading can be
//!   suspended under memory pressure. Whether a tab *should* be suspended
//!   is the policy's decision ([`should_suspend`]); the machine only
//!   enforces legality. This split is deliberate: **policy is data**,
//!   legality is code.
//!
//! # Policy as data
//!
//! [`SuspensionPolicy`] is plain data: an idle timeout in milliseconds and
//! an optional minimum [`MemoryPressure`] level at which memory hints
//! suspend tabs. A [`MemoryHint`] is the input the future Resource
//! Intelligence system will supply (pressure level + available bytes);
//! this crate only consumes it, it does not compute it.
//!
//! [`should_suspend`] eligibility rules (all data-driven):
//!
//! * `Active` tabs: a [`MemoryHint`] at/above `min_memory_pressure`
//!   suspends immediately (dominates the idle heuristic); otherwise idle
//!   for `idle_timeout_ms` (0 disables idle-based suspension) suspends.
//! * `Loading` tabs: only memory pressure (they have no "idle" notion yet).
//! * `Suspended` / `Closed`: never.
//!
//! # Session data preservation (implemented)
//!
//! Suspended (and closed) tabs keep their session data — URL, title, scroll
//! position — so the tab can be restored exactly. Suspension persists that
//! data through `gudea-storage`'s [`KvStore`] under the
//! [`SUSPENDED_PREFIX`] namespace ([`persist_suspended`],
//! [`load_persisted`], [`remove_persisted`], or the one-call flows
//! [`suspend_tab_persisting`] / [`wake_tab_persisting`]). The model itself
//! also keeps the data in the [`crate::model::Tab`] record, so nothing is
//! lost even without a store.
//!
//! # What suspension does not do yet (Planned, not faked)
//!
//! * **Releasing page resources** (documents, script heaps, compositor
//!   surfaces): needs the future renderer / JS-runtime teardown hooks
//!   (`gudea-renderer`, `gudea-javascript`) — **Planned**. Today
//!   suspension is a bookkeeping state only.
//! * **Memory accounting** per tab (bytes reclaimed by suspending):
//!   **Planned** with the Resource Intelligence system.

use std::fmt;
use std::io;

use gudea_storage::KvStore;

use crate::model::{ModelError, ScrollPosition, Tab, TabId, TabModel, TabState, TimestampMs};

/// Namespace for per-tab suspended-session records (a sub-namespace of the
/// session key space; see [`crate::session`]).
pub const SUSPENDED_PREFIX: &[u8] = b"session/suspended/";

/// Why a tab was suspended (carried through the `Suspend` event and
/// reported by [`should_suspend`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SuspendReason {
    /// Idle-timeout policy fired after `idle_ms` without access.
    IdleTimeout {
        /// The configured idle threshold that fired.
        idle_ms: u64,
    },
    /// A [`MemoryHint`] at/above the policy threshold fired.
    MemoryPressure(MemoryPressure),
}

/// Coarse memory-pressure level reported by the (future) Resource
/// Intelligence system. Ordered `Low < Moderate < Critical`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MemoryPressure {
    /// Mild pressure.
    Low,
    /// Notable pressure.
    Moderate,
    /// Severe pressure; suspend aggressively.
    Critical,
}

/// A memory-pressure hint from the future Resource Intelligence system.
/// This crate consumes hints; it does not compute them (**Planned** there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemoryHint {
    /// Pressure level.
    pub pressure: MemoryPressure,
    /// Bytes of memory currently available (informational).
    pub available_bytes: u64,
}

impl MemoryHint {
    /// A hint.
    pub fn new(pressure: MemoryPressure, available_bytes: u64) -> Self {
        MemoryHint {
            pressure,
            available_bytes,
        }
    }
}

/// Suspension policy as plain data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SuspensionPolicy {
    /// Suspend an `Active` tab after this many milliseconds without
    /// access. `0` disables idle-based suspension.
    pub idle_timeout_ms: u64,
    /// Suspend eligible tabs when a [`MemoryHint`] reports at least this
    /// pressure level. `None` ignores memory hints.
    pub min_memory_pressure: Option<MemoryPressure>,
}

impl Default for SuspensionPolicy {
    /// A starting policy: 10 minutes idle, suspend from `Moderate` pressure.
    fn default() -> Self {
        SuspensionPolicy {
            idle_timeout_ms: 600_000,
            min_memory_pressure: Some(MemoryPressure::Moderate),
        }
    }
}

/// State-machine events (see the transition table in the module docs).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// Load finished: `Loading` → `Active`.
    FinishLoad,
    /// Suspend with a reason: `Active`/`Loading` → `Suspended`.
    Suspend(SuspendReason),
    /// User access (wake): `Suspended` → `Active`.
    Access,
    /// Close: any non-`Closed` → `Closed` (terminal).
    Close,
}

/// Typed errors for illegal transitions (see the transition table).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TransitionError {
    /// `FinishLoad` on a tab that is not `Loading`.
    NotLoading {
        /// The state the tab was in.
        from: TabState,
    },
    /// `Suspend` on an already `Suspended` tab.
    AlreadySuspended,
    /// `Access` on a tab that is not `Suspended`.
    NotSuspended {
        /// The state the tab was in.
        from: TabState,
    },
    /// Any event on a `Closed` tab: `Closed` is terminal.
    ClosedIsTerminal,
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransitionError::NotLoading { from } => {
                write!(f, "FinishLoad requires Loading, tab is {}", from.as_str())
            }
            TransitionError::AlreadySuspended => write!(f, "tab is already suspended"),
            TransitionError::NotSuspended { from } => {
                write!(f, "Access requires Suspended, tab is {}", from.as_str())
            }
            TransitionError::ClosedIsTerminal => {
                write!(f, "Closed is terminal; reopen creates a new tab")
            }
        }
    }
}

impl std::error::Error for TransitionError {}

/// Apply one event to a tab's state. This is the single implementation of
/// the transition table; [`finish_load`], [`suspend`], [`wake`] and
/// [`close`] are thin wrappers.
pub fn transition(
    tab: &mut Tab,
    event: Event,
    now: TimestampMs,
) -> Result<TabState, TransitionError> {
    use TabState::*;
    use TransitionError::*;
    let next = match (tab.state, event) {
        (Closed, _) => return Err(ClosedIsTerminal),
        (Loading, Event::FinishLoad) => Active,
        (Active, Event::FinishLoad) | (Suspended, Event::FinishLoad) => {
            return Err(NotLoading { from: tab.state });
        }
        (Active, Event::Suspend(_)) | (Loading, Event::Suspend(_)) => Suspended,
        (Suspended, Event::Suspend(_)) => return Err(AlreadySuspended),
        (Suspended, Event::Access) => Active,
        (Loading, Event::Access) | (Active, Event::Access) => {
            return Err(NotSuspended { from: tab.state });
        }
        (Loading, Event::Close) | (Active, Event::Close) | (Suspended, Event::Close) => Closed,
    };
    tab.state = next;
    match next {
        Active => tab.last_active_at = now,
        _ => {}
    }
    Ok(next)
}

/// `FinishLoad`: `Loading` → `Active` (sets `last_active_at`).
pub fn finish_load(tab: &mut Tab, now: TimestampMs) -> Result<TabState, TransitionError> {
    transition(tab, Event::FinishLoad, now)
}

/// `Suspend(reason)`: `Active`/`Loading` → `Suspended` (timestamps kept).
pub fn suspend(
    tab: &mut Tab,
    reason: SuspendReason,
    now: TimestampMs,
) -> Result<TabState, TransitionError> {
    transition(tab, Event::Suspend(reason), now)
}

/// `Access`: `Suspended` → `Active` (sets `last_active_at`).
pub fn wake(tab: &mut Tab, now: TimestampMs) -> Result<TabState, TransitionError> {
    transition(tab, Event::Access, now)
}

/// `Close`: → `Closed`, terminal (timestamps kept).
pub fn close(tab: &mut Tab) -> Result<TabState, TransitionError> {
    transition(tab, Event::Close, 0)
}

/// Decide whether `tab` is *eligible* for suspension under `policy` at
/// `now`, given an optional [`MemoryHint`]. Eligibility is policy (data);
/// legality of the resulting transition is the state machine's job.
///
/// Memory pressure dominates the idle heuristic when both apply.
pub fn should_suspend(
    policy: &SuspensionPolicy,
    tab: &Tab,
    now: TimestampMs,
    hint: Option<&MemoryHint>,
) -> Option<SuspendReason> {
    let memory_reason = || -> Option<SuspendReason> {
        let min = policy.min_memory_pressure?;
        let hint = hint?;
        if hint.pressure >= min {
            Some(SuspendReason::MemoryPressure(hint.pressure))
        } else {
            None
        }
    };
    match tab.state {
        TabState::Active => {
            if let Some(reason) = memory_reason() {
                return Some(reason);
            }
            if policy.idle_timeout_ms > 0 {
                let idle = now.saturating_sub(tab.last_active_at);
                if idle >= policy.idle_timeout_ms {
                    return Some(SuspendReason::IdleTimeout {
                        idle_ms: policy.idle_timeout_ms,
                    });
                }
            }
            None
        }
        TabState::Loading => memory_reason(),
        TabState::Suspended | TabState::Closed => None,
    }
}

// ---- session-data preservation through gudea-storage ----------------------

/// The session data a suspended (or closed) tab carries so it can be
/// restored exactly. `scroll` / `favicon` keep their provisional schema
/// (**documented later**); values round-trip verbatim.
#[derive(Clone, PartialEq, Debug)]
pub struct SessionData {
    /// Restored URL.
    pub url: String,
    /// Restored title.
    pub title: String,
    /// Restored scroll offset (provisional).
    pub scroll: Option<ScrollPosition>,
    /// Restored favicon reference (provisional).
    pub favicon: Option<String>,
}

impl SessionData {
    /// Capture a tab's session data.
    pub fn from_tab(tab: &Tab) -> Self {
        SessionData {
            url: tab.url.clone(),
            title: tab.title.clone(),
            scroll: tab.scroll,
            favicon: tab.favicon.clone(),
        }
    }

    /// Restore this data into a tab record (URL/title/scroll/favicon only —
    /// never the state or timestamps).
    pub fn restore_into(&self, tab: &mut Tab) {
        tab.url = self.url.clone();
        tab.title = self.title.clone();
        tab.scroll = self.scroll;
        tab.favicon = self.favicon.clone();
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        enc_str(&mut out, &self.url);
        enc_str(&mut out, &self.title);
        match self.scroll {
            Some(s) => {
                out.push(1);
                out.extend_from_slice(&s.x.to_bits().to_le_bytes());
                out.extend_from_slice(&s.y.to_bits().to_le_bytes());
            }
            None => out.push(0),
        }
        match &self.favicon {
            Some(f) => {
                out.push(1);
                enc_str(&mut out, f);
            }
            None => out.push(0),
        }
        out
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut d = Dec { buf: bytes, pos: 0 };
        let url = d.str()?;
        let title = d.str()?;
        let scroll = match d.u8()? {
            0 => None,
            1 => Some(ScrollPosition {
                x: f64::from_bits(d.u64()?),
                y: f64::from_bits(d.u64()?),
            }),
            _ => return None,
        };
        let favicon = match d.u8()? {
            0 => None,
            1 => Some(d.str()?),
            _ => return None,
        };
        if d.pos != bytes.len() {
            return None; // trailing garbage: treat as corrupt
        }
        Some(SessionData {
            url,
            title,
            scroll,
            favicon,
        })
    }
}

fn suspended_key(tab: TabId) -> Vec<u8> {
    let mut key = SUSPENDED_PREFIX.to_vec();
    key.extend_from_slice(tab.as_u64().to_string().as_bytes());
    key
}

/// Persist a tab's [`SessionData`] under [`SUSPENDED_PREFIX`] (write-on-
/// suspend; called by [`suspend_tab_persisting`]).
pub fn persist_suspended<S: KvStore>(
    store: &mut S,
    tab: TabId,
    data: &SessionData,
) -> io::Result<()> {
    store.put(&suspended_key(tab), &data.encode())
}

/// Load a tab's persisted [`SessionData`]. Missing or corrupt records
/// decode to `None` (a corrupt record is treated as absent, never a panic).
pub fn load_persisted<S: KvStore>(store: &S, tab: TabId) -> Option<SessionData> {
    let bytes = store.get(&suspended_key(tab))?;
    SessionData::decode(&bytes)
}

/// Remove a tab's persisted [`SessionData`] (write-on-wake/close).
/// Returns `Ok(true)` if a record existed.
pub fn remove_persisted<S: KvStore>(store: &mut S, tab: TabId) -> io::Result<bool> {
    store.delete(&suspended_key(tab))
}

/// Errors from the combined transition + persistence flows.
#[derive(Debug)]
pub enum SuspendFlowError {
    /// The state machine or model rejected the operation.
    Model(ModelError),
    /// The store failed.
    Io(io::Error),
}

impl fmt::Display for SuspendFlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SuspendFlowError::Model(e) => write!(f, "{}", e),
            SuspendFlowError::Io(e) => write!(f, "storage error: {}", e),
        }
    }
}

impl std::error::Error for SuspendFlowError {}

impl From<io::Error> for SuspendFlowError {
    fn from(e: io::Error) -> Self {
        SuspendFlowError::Io(e)
    }
}

impl From<ModelError> for SuspendFlowError {
    fn from(e: ModelError) -> Self {
        SuspendFlowError::Model(e)
    }
}

/// One-call suspension flow: apply the `Suspend` transition in `model`
/// **and** persist the tab's session data through `store`, so suspension
/// preserves the session data (URL/title/scroll) even if the process dies.
pub fn suspend_tab_persisting<S: KvStore>(
    model: &mut TabModel,
    store: &mut S,
    tab: TabId,
    reason: SuspendReason,
    now: TimestampMs,
) -> Result<TabState, SuspendFlowError> {
    let state = model.suspend_tab(tab, reason, now)?;
    let data = SessionData::from_tab(model.tab(tab).ok_or(ModelError::UnknownTab(tab))?);
    persist_suspended(store, tab, &data)?;
    Ok(state)
}

/// One-call wake flow: apply the `Access` transition and drop the
/// persisted suspended record (the live tab is the source of truth again).
pub fn wake_tab_persisting<S: KvStore>(
    model: &mut TabModel,
    store: &mut S,
    tab: TabId,
    now: TimestampMs,
) -> Result<TabState, SuspendFlowError> {
    let state = model.wake_tab(tab, now)?;
    remove_persisted(store, tab)?;
    Ok(state)
}

// ---- tiny defensive codec (gudea-storage's codec is crate-private) --------
// Shared crate-internally with `crate::session`; decoding never panics.

pub(crate) fn enc_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn enc_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn enc_str(out: &mut Vec<u8>, s: &str) {
    enc_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

pub(crate) struct Dec<'a> {
    pub(crate) buf: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Dec<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Dec { buf, pos: 0 }
    }

    /// `true` when every byte has been consumed.
    pub(crate) fn done(&self) -> bool {
        self.pos == self.buf.len()
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        let end = self.pos.checked_add(4 * 2)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(u64::from_le_bytes(slice.try_into().ok()?))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        let end = self.pos.checked_add(4)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(u32::from_le_bytes(slice.try_into().ok()?))
    }

    pub(crate) fn str(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let end = self.pos.checked_add(len)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        String::from_utf8(slice.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ScrollPosition, Tab, TabId, TabState};

    fn tab() -> Tab {
        Tab::new(TabId(7), "https://example.org/", "Example", 100)
    }

    #[test]
    fn all_legal_transitions() {
        let mut t = tab();
        assert_eq!(t.state, TabState::Loading);
        // Loading -> Active (FinishLoad), last_active updated.
        assert_eq!(finish_load(&mut t, 200), Ok(TabState::Active));
        assert_eq!(t.state, TabState::Active);
        assert_eq!(t.last_active_at, 200);
        // Active -> Suspended (Suspend), timestamps preserved.
        assert_eq!(
            suspend(&mut t, SuspendReason::IdleTimeout { idle_ms: 5 }, 300),
            Ok(TabState::Suspended)
        );
        assert_eq!(t.last_active_at, 200);
        // Suspended -> Active (Access), last_active updated.
        assert_eq!(wake(&mut t, 400), Ok(TabState::Active));
        assert_eq!(t.last_active_at, 400);
        // Active -> Closed (Close), terminal, timestamps preserved.
        assert_eq!(close(&mut t), Ok(TabState::Closed));
        assert_eq!(t.state, TabState::Closed);
        assert_eq!(t.last_active_at, 400);
    }

    #[test]
    fn suspend_from_loading_is_legal() {
        let mut t = tab();
        assert_eq!(
            suspend(
                &mut t,
                SuspendReason::MemoryPressure(MemoryPressure::Critical),
                50
            ),
            Ok(TabState::Suspended)
        );
        // ...and closing a suspended tab is legal too.
        assert_eq!(close(&mut t), Ok(TabState::Closed));
    }

    #[test]
    fn invalid_transitions_return_typed_errors() {
        let mut t = tab();
        assert_eq!(
            wake(&mut t, 1),
            Err(TransitionError::NotSuspended {
                from: TabState::Loading
            })
        );
        finish_load(&mut t, 2).unwrap();
        assert_eq!(
            finish_load(&mut t, 3),
            Err(TransitionError::NotLoading {
                from: TabState::Active
            })
        );
        assert_eq!(
            wake(&mut t, 4),
            Err(TransitionError::NotSuspended {
                from: TabState::Active
            })
        );
        suspend(&mut t, SuspendReason::IdleTimeout { idle_ms: 1 }, 5).unwrap();
        assert_eq!(
            suspend(&mut t, SuspendReason::IdleTimeout { idle_ms: 1 }, 6),
            Err(TransitionError::AlreadySuspended)
        );
        assert_eq!(
            finish_load(&mut t, 7),
            Err(TransitionError::NotLoading {
                from: TabState::Suspended
            })
        );
        close(&mut t).unwrap();
        // Closed is terminal: every event is rejected.
        assert_eq!(
            finish_load(&mut t, 8),
            Err(TransitionError::ClosedIsTerminal)
        );
        assert_eq!(
            suspend(&mut t, SuspendReason::IdleTimeout { idle_ms: 0 }, 9),
            Err(TransitionError::ClosedIsTerminal)
        );
        assert_eq!(wake(&mut t, 10), Err(TransitionError::ClosedIsTerminal));
        assert_eq!(close(&mut t), Err(TransitionError::ClosedIsTerminal));
    }

    #[test]
    fn policy_idle_timeout_is_data_driven() {
        let policy = SuspensionPolicy {
            idle_timeout_ms: 1_000,
            min_memory_pressure: None,
        };
        let mut t = tab();
        finish_load(&mut t, 100).unwrap();
        // Not yet idle at 100+999; idle exactly at the threshold.
        assert_eq!(should_suspend(&policy, &t, 1_099, None), None);
        assert_eq!(
            should_suspend(&policy, &t, 1_100, None),
            Some(SuspendReason::IdleTimeout { idle_ms: 1_000 })
        );
        // Loading tabs have no idle notion.
        let mut loading = tab();
        assert_eq!(should_suspend(&policy, &loading, 999_999, None), None);
        // idle_timeout_ms == 0 disables idle suspension.
        let off = SuspensionPolicy {
            idle_timeout_ms: 0,
            min_memory_pressure: None,
        };
        assert_eq!(should_suspend(&off, &t, u64::MAX, None), None);
        loading.state = TabState::Suspended;
        assert_eq!(should_suspend(&policy, &loading, u64::MAX, None), None);
    }

    #[test]
    fn policy_memory_hint_thresholds_and_priority() {
        let policy = SuspensionPolicy {
            idle_timeout_ms: 1_000,
            min_memory_pressure: Some(MemoryPressure::Moderate),
        };
        let mut t = tab();
        finish_load(&mut t, 100).unwrap();
        // Below threshold: no suspension (checked while not yet idle, so
        // only the hint could fire — and it does not).
        let low = MemoryHint::new(MemoryPressure::Low, 1 << 30);
        assert_eq!(should_suspend(&policy, &t, 150, Some(&low)), None);
        // At threshold: suspends; a Loading tab is eligible too.
        let moderate = MemoryHint::new(MemoryPressure::Moderate, 1 << 28);
        assert_eq!(
            should_suspend(&policy, &t, 101, Some(&moderate)),
            Some(SuspendReason::MemoryPressure(MemoryPressure::Moderate))
        );
        let mut loading = tab();
        assert_eq!(
            should_suspend(&policy, &loading, 101, Some(&moderate)),
            Some(SuspendReason::MemoryPressure(MemoryPressure::Moderate))
        );
        // Memory pressure dominates the idle heuristic when both apply.
        let critical = MemoryHint::new(MemoryPressure::Critical, 1 << 20);
        assert_eq!(
            should_suspend(&policy, &t, 999_999, Some(&critical)),
            Some(SuspendReason::MemoryPressure(MemoryPressure::Critical))
        );
        // min_memory_pressure == None ignores hints entirely.
        let no_hints = SuspensionPolicy {
            idle_timeout_ms: 1_000,
            min_memory_pressure: None,
        };
        assert_eq!(should_suspend(&no_hints, &t, 101, Some(&critical)), None);
        loading.state = TabState::Closed;
        assert_eq!(
            should_suspend(&policy, &loading, 101, Some(&critical)),
            None
        );
    }

    #[test]
    fn session_data_capture_restore_and_persistence() {
        let mut t = tab();
        t.scroll = Some(ScrollPosition::new(0.0, 123.5));
        t.favicon = Some("https://example.org/favicon.ico".to_string());
        let data = SessionData::from_tab(&t);
        assert_eq!(data.url, "https://example.org/");
        assert_eq!(data.title, "Example");
        assert_eq!(data.scroll, Some(ScrollPosition::new(0.0, 123.5)));

        // Encode/decode round-trip through a real store.
        let mut store = gudea_storage::MemoryKv::new();
        persist_suspended(&mut store, t.id, &data).unwrap();
        let loaded = load_persisted(&store, t.id).unwrap();
        assert_eq!(loaded, data);

        // Restore puts session data back without touching state.
        let mut other = tab();
        loaded.restore_into(&mut other);
        assert_eq!(other.url, t.url);
        assert_eq!(other.scroll, t.scroll);
        assert_eq!(other.state, TabState::Loading);

        // Removal is observable.
        assert!(remove_persisted(&mut store, t.id).unwrap());
        assert_eq!(load_persisted(&store, t.id), None);
    }

    #[test]
    fn corrupt_suspended_record_decodes_to_none() {
        let store = gudea_storage::MemoryKv::new();
        let mut writable = gudea_storage::MemoryKv::new();
        writable
            .put(&suspended_key(TabId(1)), &[0xFF, 0x00])
            .unwrap();
        assert_eq!(load_persisted(&writable, TabId(1)), None);
        assert_eq!(load_persisted(&store, TabId(1)), None);
    }
}
