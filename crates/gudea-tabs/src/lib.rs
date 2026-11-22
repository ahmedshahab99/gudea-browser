//! # gudea-tabs
//!
//! GUDEA's tab manager: the tab / tab-group / workspace model with stable
//! ordering, the intelligent tab-suspension state machine (policy as data),
//! session save/restore through `gudea-storage`, and crash recovery.
//!
//! Everything is **first-party Rust, `std` only** — no third-party
//! dependencies and no `unsafe` code (enforced with
//! `#![forbid(unsafe_code)]`).
//!
//! See `documentation/status.md` for the authoritative workspace status;
//! labels below follow its vocabulary (*Implemented and tested* /
//! *Implemented but not fully tested* / *Partially implemented* / *Planned* /
//! *Blocked*).
//!
//! ## Modules
//!
//! * [`downloads_tab`] — the Downloads-tab *model* entry (filter/sort state)
//!   and a bounded notification feed with caller-injected timestamps. No UI,
//!   no download execution. **Status: Implemented and tested.**
//! * [`model`] — [`model::Tab`] (id, URL/title, [`model::TabState`],
//!   timestamps, provisional scroll/favicon), [`model::TabGroup`],
//!   [`model::Workspace`] and the [`model::TabModel`] manager with stable,
//!   index-bounded ordering (move within/between groups and workspaces),
//!   plus close/reopen bookkeeping. **Status: Implemented and tested.**
//! * [`suspend`] — a documented state machine (`Loading`/`Active`/
//!   `Suspended`/`Closed`, typed errors for invalid transitions), a
//!   policy-as-data evaluator (idle-timeout threshold + [`suspend::MemoryHint`]
//!   input for the future Resource Intelligence system), and session-data
//!   preservation (URL/title/scroll) through `gudea-storage`.
//!   **Status: Implemented and tested** (page-resource release is
//!   **Planned** — see below).
//! * [`session`] — persists the whole model (tabs, groups, workspaces,
//!   ordering, active-tab ids, recently-closed) under the `session/`
//!   namespace of any `gudea-storage` [`KvStore`], with save-on-change
//!   semantics and a generation/pointer commit protocol so a crash never
//!   loses the last saved state. **Status: Implemented and tested.**
//! * [`smart_memory`] — the *Smart Memory* model: an explicit
//!   `Active → Eligible → Suspended → Restored` lifecycle, a deterministic
//!   suspension policy (minimum idle age, background-count threshold,
//!   pinned/active exemptions), an injectable [`smart_memory::Clock`], and
//!   versioned, corruption-tolerant workspace/tab-tree persistence through
//!   `gudea-storage`. **Status: Implemented and tested.**
//! * [`recovery`] — the dirty-flag protocol: mark-dirty on session
//!   mutation, clear on clean shutdown, and `unclean_shutdown` detection at
//!   load. **Status: Implemented and tested.**
//!
//! ## Coverage
//!
//! ### Implemented and tested
//!
//! * Workspace deletion removes the workspace, its groups and all their tabs,
//!   drops their recently-closed records, and survives a session save/load.
//! * Model: creation of workspaces/groups/tabs; stable ordering with
//!   index-bounded moves within a group, across groups, within a workspace
//!   (loose tabs and groups), and between workspaces; every ordering
//!   failure is a typed [`model::ModelError`] and leaves the model
//!   unchanged; group deletion releases its tabs in place.
//! * Suspension state machine: every legal transition (incl. `Loading` →
//!   `Suspended` under memory pressure) and every invalid one returning a
//!   typed [`suspend::TransitionError`]; `Closed` is terminal.
//! * Suspension policy as data: idle threshold (0 disables), memory-hint
//!   threshold (`None` disables hints), memory pressure dominating the
//!   idle heuristic, `Loading` tabs eligible only via memory hints.
//! * Session-data preservation: suspending keeps URL/title/scroll in the
//!   tab record and persists them through `gudea-storage`
//!   ([`suspend::persist_suspended`] / [`suspend::load_persisted`]); the
//!   one-call flows [`suspend::suspend_tab_persisting`] /
//!   [`suspend::wake_tab_persisting`] wrap transition + persistence.
//! * Sessions: save/restore round-trip of the whole model — ordering,
//!   group membership and colours, collapsed flags, active-tab ids,
//!   recently-closed records, id counters — through a real on-disk
//!   `gudea-storage` KV log in a temp directory; `save_if_changed`
//!   save-on-change semantics; typed [`session::SessionError`] on corrupt
//!   or version-incompatible records (never a panic).
//! * Crash recovery: dirty-flag set on save, cleared only by
//!   [`session::SessionStore::shutdown_clean`]; loading a dirty session
//!   reports `unclean_shutdown: true` and restores the last *committed*
//!   snapshot — including a crash simulated in the middle of a save
//!   (half-written generation is discarded, no tab is lost).
//! * Closed-tab reopen: close keeps a [`model::RecentlyClosed`] record;
//!   reopen creates a **new** tab id restoring URL/title/scroll/favicon at
//!   the recorded position when still valid.
//!
//! ### Implemented but not fully tested
//!
//! * [`suspend::MemoryHint`] consumption is tested with synthetic hints;
//!   the real Resource Intelligence producer does not exist yet.
//! * Provisional `scroll` / `favicon` schema: round-tripped verbatim, but
//!   the final schema is *documented later* (see [`model::Tab`]).
//!
//! ### Planned (not implemented, never faked)
//!
//! * **UI rendering** of tabs/groups/workspaces (native UI lives in
//!   `gudea-ui`) — **Planned**.
//! * **Per-tab processes** (process isolation per tab) — **Planned**;
//!   this crate is pure bookkeeping and spawns nothing.
//! * **Memory accounting** per tab and the memory-pressure hints themselves
//!   (Resource Intelligence) — **Planned**; [`suspend::MemoryHint`] is the
//!   documented input, not a producer.
//! * Releasing page resources on suspension (renderer / JS-runtime teardown
//!   hooks) — **Planned**; today suspension is a bookkeeping state only.
//! * Workspace deletion is implemented as "remove the workspace, its groups
//!   and its tabs" ([`TabModel::delete_workspace`]); alternative semantics
//!   (moving surviving tabs elsewhere) are **Planned**.
//! * Session encryption / tamper-proofing at rest — **Planned** (the KV
//!   checksum detects torn writes, not malice).
//!
//! ### Known documented limitations
//!
//! * One owner at a time: no cross-process locking of a session store (the
//!   same limitation as `gudea-storage`'s KV engine).
//! * A mutation that is never saved is lost on a crash (that is what the
//!   dirty flag reports); save-on-change is the embedder's call cadence.
//! * `recently_closed` retention is capped at
//!   [`model::MAX_RECENTLY_CLOSED`] entries (oldest dropped).
//!
//! ## Where the tests live
//!
//! State-machine, policy, persistence and commit-protocol edge cases are
//! unit tests inside [`suspend`] and [`session`]; model ordering,
//! save/restore round-trips (temp directory), crash detection and reopen
//! semantics are integration tests in `crates/gudea-tabs/tests/`.

#![forbid(unsafe_code)]

pub mod downloads_tab;
pub mod model;
pub mod recovery;
pub mod session;
pub mod smart_memory;
pub mod suspend;

pub use downloads_tab::{
    DownloadNotification, DownloadsFilter, DownloadsSort, DownloadsTab, NotificationKind,
    MAX_NOTIFICATIONS,
};
pub use model::{
    now_ms, GroupColor, GroupId, ModelError, RecentlyClosed, ScrollPosition, Tab, TabGroup, TabId,
    TabModel, TabState, TimestampMs, Workspace, WorkspaceId, WorkspaceItem, MAX_RECENTLY_CLOSED,
};
pub use recovery::{is_dirty, mark_clean_shutdown, mark_dirty, RecoveryStatus, DIRTY_KEY};
pub use session::{Session, SessionError, SessionStore, FORMAT_VERSION};
pub use smart_memory::{
    activate, mark_eligible, restore, suspend as suspend_sm, transition as smart_transition, Clock,
    ManualClock, SmartError, SmartEvent, SmartGroup, SmartItem, SmartMemory, SmartTab,
    SmartTransitionError, SmartWorkspace, SuspendPolicy, SuspendState, SystemClock,
    SMART_FORMAT_VERSION, SMART_KEY,
};
pub use suspend::{
    finish_load, load_persisted, persist_suspended, remove_persisted, should_suspend,
    suspend_tab_persisting, transition, wake, wake_tab_persisting, Event, MemoryHint,
    MemoryPressure, SessionData, SuspendFlowError, SuspendReason, SuspensionPolicy,
    TransitionError, SUSPENDED_PREFIX,
};
