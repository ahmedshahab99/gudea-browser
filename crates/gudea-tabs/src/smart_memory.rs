//! Smart Memory: the `Active → Eligible → Suspended → Restored` model.
//!
//! **Status: Implemented and tested.** This module is deliberately separate
//! from the older [`crate::suspend`] machine (which tracks the renderer-side
//! `Loading/Active/Suspended/Closed` lifecycle). Smart Memory models the
//! *memory-management* lifecycle with an explicit `Eligible` staging state,
//! a deterministic policy, and an **injectable clock** so every decision is
//! reproducible in tests. No OS process or renderer work is performed — this
//! is data and policy only.
//!
//! # Lifecycle
//!
//! ```text
//!  Active --MarkEligible--> Eligible --Suspend--> Suspended
//!    ^                        |                     |
//!    |                        +--Activate--------+  | Restore
//!    +----------------------------(cancel)-----------+-> Restored --Activate--> Active
//! ```
//!
//! `MarkEligible` and `Suspend` leave `last_active_at` untouched; `Restore`
//! and `Activate` set it to the clock's current value. Every illegal event
//! returns a typed [`SmartTransitionError`] and leaves the record unchanged.
//!
//! # Deterministic policy
//!
//! [`SuspendPolicy`] has four knobs: `min_age_ms` (minimum idle time since
//! the last activity), `background_count_threshold` (how many background
//! tabs to *keep* before suspending the rest), and the
//! `exempt_pinned`/`exempt_active` flags. [`SuspendPolicy::plan`] evaluates
//! every candidate, sorts by `(last_active_at, id)` and suspends only the
//! tabs beyond the threshold — so the same inputs always yield the same
//! result, independent of map iteration order.
//!
//! # Persistence
//!
//! A whole [`SmartMemory`] (tabs, groups, workspaces, ordering, active tab,
//! scroll, policy and id counters) is encoded into one
//! [`gudea_storage::VersionedEnvelope`] and stored under [`SMART_KEY`] in any
//! [`KvStore`]. Decoding checks magic/length/checksum/version and then
//! structurally validates the tree, so corruption is a typed
//! [`SmartError`] rather than a panic.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::rc::Rc;

use gudea_storage::{EnvelopeError, KvStore, VersionedEnvelope};

use crate::model::ScrollPosition;
use crate::suspend::{enc_str, enc_u32, enc_u64, Dec};

/// Key holding the single Smart Memory snapshot in a `KvStore`.
pub const SMART_KEY: &[u8] = b"smart-memory/snapshot";

/// Format version of the encoded Smart Memory snapshot.
pub const SMART_FORMAT_VERSION: u32 = 1;

// ---- injectable clock ------------------------------------------------------

/// Source of "now" for every timestamp and policy decision.
///
/// Inject a [`ManualClock`] in tests for fully deterministic behaviour; the
/// default [`SystemClock`] uses wall-clock time.
pub trait Clock {
    /// Current time in milliseconds since the Unix epoch (or any monotonic
    /// domain chosen by the implementer; only differences matter to policy).
    fn now_ms(&self) -> u64;
}

/// Wall-clock [`Clock`] backed by [`crate::model::now_ms`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        crate::model::now_ms()
    }
}

/// Deterministic clock for tests. Clones share the same value, so a manager
/// that owns one clone observes `set`/`advance` calls made through another.
#[derive(Clone, Debug)]
pub struct ManualClock {
    now: Rc<Cell<u64>>,
}

impl ManualClock {
    /// A clock starting at `now`.
    pub fn new(now: u64) -> Self {
        ManualClock {
            now: Rc::new(Cell::new(now)),
        }
    }

    /// Jump to an absolute time.
    pub fn set(&self, now: u64) {
        self.now.set(now);
    }

    /// Move forward by `delta` (saturating).
    pub fn advance(&self, delta: u64) {
        let next = self.now.get().saturating_add(delta);
        self.now.set(next);
    }

    /// Read the current value directly.
    pub fn value(&self) -> u64 {
        self.now.get()
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
}

// ---- lifecycle state machine ------------------------------------------------

/// The four Smart Memory lifecycle states.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SuspendState {
    /// Live and active.
    Active,
    /// Idle long enough to be a suspension candidate (staging state).
    Eligible,
    /// Session data retained, page resources would be released (bookkeeping
    /// only here).
    Suspended,
    /// Woken from suspension and available for reuse.
    Restored,
}

impl SuspendState {
    /// Short lowercase name for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            SuspendState::Active => "active",
            SuspendState::Eligible => "eligible",
            SuspendState::Suspended => "suspended",
            SuspendState::Restored => "restored",
        }
    }

    fn tag(self) -> u8 {
        match self {
            SuspendState::Active => 0,
            SuspendState::Eligible => 1,
            SuspendState::Suspended => 2,
            SuspendState::Restored => 3,
        }
    }

    fn from_tag(tag: u8) -> Option<Self> {
        Some(match tag {
            0 => SuspendState::Active,
            1 => SuspendState::Eligible,
            2 => SuspendState::Suspended,
            3 => SuspendState::Restored,
            _ => return None,
        })
    }
}

/// Events that drive [`SuspendState`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SmartEvent {
    /// Idle tab becomes a candidate: `Active`/`Restored` → `Eligible`.
    MarkEligible,
    /// Suspend a candidate: `Eligible` → `Suspended`.
    Suspend,
    /// Wake a suspended tab: `Suspended` → `Restored`.
    Restore,
    /// Return to live use: `Eligible`/`Restored` → `Active`.
    Activate,
}

/// Typed error for an illegal lifecycle transition.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SmartTransitionError {
    /// The event is not legal from the given state.
    Invalid {
        /// State the record was in.
        from: SuspendState,
        /// Event that was rejected.
        event: SmartEvent,
    },
}

impl fmt::Display for SmartTransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SmartTransitionError::Invalid { from, event } => {
                write!(f, "event {:?} is illegal from {}", event, from.as_str())
            }
        }
    }
}

impl std::error::Error for SmartTransitionError {}

/// Apply one lifecycle event, returning the new state. `MarkEligible` and
/// `Suspend` preserve the last-active timestamp; `Restore`/`Activate` set it
/// to `now`.
pub fn transition(
    tab: &mut SmartTab,
    event: SmartEvent,
    now: u64,
) -> Result<SuspendState, SmartTransitionError> {
    use SmartEvent::*;
    use SuspendState::*;
    let from = tab.state;
    let next = match (from, event) {
        (Active, MarkEligible) | (Restored, MarkEligible) => Eligible,
        (Eligible, Suspend) => Suspended,
        (Suspended, Restore) => Restored,
        (Eligible, Activate) | (Restored, Activate) => Active,
        _ => return Err(SmartTransitionError::Invalid { from, event }),
    };
    tab.state = next;
    if matches!(next, Active | Restored) {
        tab.last_active_at = now;
    }
    Ok(next)
}

/// `MarkEligible`: `Active`/`Restored` → `Eligible`.
pub fn mark_eligible(tab: &mut SmartTab, now: u64) -> Result<SuspendState, SmartTransitionError> {
    transition(tab, SmartEvent::MarkEligible, now)
}

/// `Suspend`: `Eligible` → `Suspended`.
pub fn suspend(tab: &mut SmartTab, now: u64) -> Result<SuspendState, SmartTransitionError> {
    transition(tab, SmartEvent::Suspend, now)
}

/// `Restore`: `Suspended` → `Restored`.
pub fn restore(tab: &mut SmartTab, now: u64) -> Result<SuspendState, SmartTransitionError> {
    transition(tab, SmartEvent::Restore, now)
}

/// `Activate`: `Eligible`/`Restored` → `Active`.
pub fn activate(tab: &mut SmartTab, now: u64) -> Result<SuspendState, SmartTransitionError> {
    transition(tab, SmartEvent::Activate, now)
}

// ---- deterministic policy ---------------------------------------------------

/// Policy data for suspension decisions. All thresholds are inclusive in the
/// direction documented on each field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SuspendPolicy {
    /// Minimum idle time (now − `last_active_at`) before a tab is a candidate.
    /// `0` means "any idle time qualifies".
    pub min_age_ms: u64,
    /// Number of background tabs to **keep** live; only candidates beyond
    /// this many are returned by [`SuspendPolicy::plan`]. `0` suspends all
    /// candidates.
    pub background_count_threshold: usize,
    /// When true (the default), pinned tabs are never candidates.
    pub exempt_pinned: bool,
    /// When true (the default), a workspace's active tab is never a candidate.
    pub exempt_active: bool,
}

impl Default for SuspendPolicy {
    fn default() -> Self {
        SuspendPolicy {
            min_age_ms: 300_000,
            background_count_threshold: 3,
            exempt_pinned: true,
            exempt_active: true,
        }
    }
}

impl SuspendPolicy {
    /// Deterministically choose which tabs should be suspended.
    ///
    /// Candidates are tabs in `Active`/`Restored`, not exempt, idle for at
    /// least `min_age_ms`. They are ordered by `(last_active_at, id)` (oldest
    /// and lowest id first); the newest `background_count_threshold` tabs are
    /// kept, and the older remainder are returned.
    pub fn plan(&self, tabs: &BTreeMap<u64, SmartTab>, active: &[u64], now: u64) -> Vec<u64> {
        let mut candidates: Vec<&SmartTab> = tabs
            .values()
            .filter(|t| matches!(t.state, SuspendState::Active | SuspendState::Restored))
            .filter(|t| !(self.exempt_pinned && t.pinned))
            .filter(|t| !(self.exempt_active && active.contains(&t.id)))
            .filter(|t| now.saturating_sub(t.last_active_at) >= self.min_age_ms)
            .collect();
        candidates.sort_by(|a, b| (a.last_active_at, a.id).cmp(&(b.last_active_at, b.id)));
        let keep = self.background_count_threshold.min(candidates.len());
        let suspend_count = candidates.len() - keep;
        candidates
            .into_iter()
            .take(suspend_count)
            .map(|t| t.id)
            .collect()
    }
}

// ---- data model -------------------------------------------------------------

/// One tab tracked by Smart Memory.
#[derive(Clone, PartialEq, Debug)]
pub struct SmartTab {
    /// Stable id (never reused within a snapshot).
    pub id: u64,
    /// Current URL (session data, preserved across suspension).
    pub url: String,
    /// Current title (session data).
    pub title: String,
    /// Smart Memory lifecycle state.
    pub state: SuspendState,
    /// Pinned tabs are exempt from policy by default.
    pub pinned: bool,
    /// Creation time.
    pub created_at: u64,
    /// Last activity time; suspension does not change it.
    pub last_active_at: u64,
    /// Scroll restore point (`x`, `y`).
    pub scroll: Option<ScrollPosition>,
    /// Owning workspace.
    pub workspace: u64,
    /// Owning group, if any.
    pub group: Option<u64>,
}

/// A named group of tabs.
#[derive(Clone, PartialEq, Debug)]
pub struct SmartGroup {
    /// Stable id.
    pub id: u64,
    /// Display name.
    pub name: String,
    /// Member tab ids in stable order.
    pub tab_ids: Vec<u64>,
}

/// One entry in a workspace's stable order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SmartItem {
    /// A loose tab.
    Tab(u64),
    /// A whole group.
    Group(u64),
}

/// A named workspace with a stable order of loose tabs and groups.
#[derive(Clone, PartialEq, Debug)]
pub struct SmartWorkspace {
    /// Stable id.
    pub id: u64,
    /// Display name.
    pub name: String,
    /// Display order.
    pub items: Vec<SmartItem>,
    /// Focused tab, if any.
    pub active_tab: Option<u64>,
}

/// Typed errors from [`SmartMemory`] operations and decoding.
#[derive(Debug)]
pub enum SmartError {
    /// No such tab.
    UnknownTab(u64),
    /// No such group.
    UnknownGroup(u64),
    /// No such workspace.
    UnknownWorkspace(u64),
    /// Illegal lifecycle transition.
    Transition(SmartTransitionError),
    /// An insertion index was outside `0..=len`.
    IndexOutOfBounds {
        /// Rejected index.
        index: usize,
        /// Valid maximum (insertion position after removal).
        len: usize,
    },
    /// A group lives in a different workspace than the target.
    WorkspaceMismatch {
        /// Workspace the tab lives in.
        tab_workspace: u64,
        /// Workspace of the target group.
        target_workspace: u64,
    },
    /// The active tab must be placed in the workspace being modified.
    TabNotInWorkspace {
        /// Tab id.
        tab: u64,
        /// Workspace id.
        workspace: u64,
    },
    /// No snapshot was found in the store.
    MissingSnapshot,
    /// A stored snapshot was structurally invalid (never a panic).
    Corrupt(String),
    /// A snapshot used a format version this build cannot read.
    UnsupportedVersion(u32),
    /// The underlying store failed.
    Io(io::Error),
}

impl fmt::Display for SmartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SmartError::UnknownTab(id) => write!(f, "unknown tab {}", id),
            SmartError::UnknownGroup(id) => write!(f, "unknown group {}", id),
            SmartError::UnknownWorkspace(id) => write!(f, "unknown workspace {}", id),
            SmartError::Transition(e) => write!(f, "invalid transition: {}", e),
            SmartError::IndexOutOfBounds { index, len } => {
                write!(f, "index {} out of bounds (max {})", index, len)
            }
            SmartError::WorkspaceMismatch {
                tab_workspace,
                target_workspace,
            } => write!(
                f,
                "tab is in workspace {} but target group is in {}",
                tab_workspace, target_workspace
            ),
            SmartError::TabNotInWorkspace { tab, workspace } => {
                write!(f, "tab {} is not in workspace {}", tab, workspace)
            }
            SmartError::MissingSnapshot => write!(f, "no Smart Memory snapshot in store"),
            SmartError::Corrupt(why) => write!(f, "corrupt Smart Memory snapshot: {}", why),
            SmartError::UnsupportedVersion(v) => {
                write!(f, "unsupported Smart Memory version {}", v)
            }
            SmartError::Io(e) => write!(f, "storage error: {}", e),
        }
    }
}

impl std::error::Error for SmartError {}

impl From<io::Error> for SmartError {
    fn from(e: io::Error) -> Self {
        SmartError::Io(e)
    }
}

impl From<SmartTransitionError> for SmartError {
    fn from(e: SmartTransitionError) -> Self {
        SmartError::Transition(e)
    }
}

impl From<EnvelopeError> for SmartError {
    fn from(e: EnvelopeError) -> Self {
        // Version is checked explicitly by `decode`, so any envelope error
        // here means the stored bytes are damaged.
        SmartError::Corrupt(format!("envelope: {}", e))
    }
}

// ---- manager ----------------------------------------------------------------

/// The Smart Memory manager: tabs, groups, workspaces, policy and clock.
pub struct SmartMemory {
    tabs: BTreeMap<u64, SmartTab>,
    groups: BTreeMap<u64, SmartGroup>,
    workspaces: BTreeMap<u64, SmartWorkspace>,
    next_tab_id: u64,
    next_group_id: u64,
    next_workspace_id: u64,
    policy: SuspendPolicy,
    clock: Box<dyn Clock>,
}

impl Default for SmartMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl SmartMemory {
    /// An empty manager with a wall clock and the default policy.
    pub fn new() -> Self {
        SmartMemory::with_policy(SuspendPolicy::default())
    }

    /// An empty manager with a custom policy and a wall clock.
    pub fn with_policy(policy: SuspendPolicy) -> Self {
        SmartMemory::with_clock(policy, Box::new(SystemClock))
    }

    /// An empty manager with an injectable clock (tests use
    /// [`ManualClock`]).
    pub fn with_clock(policy: SuspendPolicy, clock: Box<dyn Clock>) -> Self {
        SmartMemory {
            tabs: BTreeMap::new(),
            groups: BTreeMap::new(),
            workspaces: BTreeMap::new(),
            next_tab_id: 1,
            next_group_id: 1,
            next_workspace_id: 1,
            policy,
            clock,
        }
    }

    /// Current time from the injected clock.
    pub fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// The active policy.
    pub fn policy(&self) -> SuspendPolicy {
        self.policy
    }

    /// Replace the policy.
    pub fn set_policy(&mut self, policy: SuspendPolicy) {
        self.policy = policy;
    }

    /// All tabs in ascending id order.
    pub fn tabs(&self) -> impl Iterator<Item = &SmartTab> {
        self.tabs.values()
    }

    /// All groups in ascending id order.
    pub fn groups(&self) -> impl Iterator<Item = &SmartGroup> {
        self.groups.values()
    }

    /// All workspaces in ascending id order.
    pub fn workspaces(&self) -> impl Iterator<Item = &SmartWorkspace> {
        self.workspaces.values()
    }

    /// Look up a tab.
    pub fn tab(&self, id: u64) -> Option<&SmartTab> {
        self.tabs.get(&id)
    }

    /// Look up a group.
    pub fn group(&self, id: u64) -> Option<&SmartGroup> {
        self.groups.get(&id)
    }

    /// Look up a workspace.
    pub fn workspace(&self, id: u64) -> Option<&SmartWorkspace> {
        self.workspaces.get(&id)
    }

    // ---- workspaces --------------------------------------------------------

    /// Create a named workspace, returning its id.
    pub fn create_workspace(&mut self, name: &str) -> u64 {
        let id = self.next_workspace_id;
        self.next_workspace_id += 1;
        self.workspaces.insert(
            id,
            SmartWorkspace {
                id,
                name: name.to_string(),
                items: Vec::new(),
                active_tab: None,
            },
        );
        id
    }

    /// Rename a workspace.
    pub fn rename_workspace(&mut self, id: u64, name: &str) -> Result<(), SmartError> {
        let ws = self
            .workspaces
            .get_mut(&id)
            .ok_or(SmartError::UnknownWorkspace(id))?;
        ws.name = name.to_string();
        Ok(())
    }

    /// Delete a workspace, its groups and every tab in it. Returns the
    /// number of tabs removed. Ids are never reused.
    pub fn delete_workspace(&mut self, id: u64) -> Result<usize, SmartError> {
        let ws = self
            .workspaces
            .remove(&id)
            .ok_or(SmartError::UnknownWorkspace(id))?;
        let mut removed = Vec::new();
        for item in &ws.items {
            match item {
                SmartItem::Tab(t) => removed.push(*t),
                SmartItem::Group(g) => {
                    if let Some(group) = self.groups.remove(g) {
                        removed.extend(group.tab_ids);
                    }
                }
            }
        }
        removed.sort_unstable();
        removed.dedup();
        for t in &removed {
            self.tabs.remove(t);
        }
        // Defensive: no surviving workspace may keep a stale active tab.
        let removed_set: BTreeSet<u64> = removed.iter().copied().collect();
        for w in self.workspaces.values_mut() {
            if let Some(active) = w.active_tab {
                if removed_set.contains(&active) {
                    w.active_tab = None;
                }
            }
        }
        Ok(removed.len())
    }

    // ---- groups and tabs ---------------------------------------------------

    /// Create an empty group appended to `workspace`.
    pub fn create_group(&mut self, workspace: u64, name: &str) -> Result<u64, SmartError> {
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(SmartError::UnknownWorkspace(workspace))?
            .items
            .len();
        let id = self.next_group_id;
        self.next_group_id += 1;
        self.groups.insert(
            id,
            SmartGroup {
                id,
                name: name.to_string(),
                tab_ids: Vec::new(),
            },
        );
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .push(SmartItem::Group(id));
        debug_assert_eq!(len + 1, self.workspaces[&workspace].items.len());
        Ok(id)
    }

    /// Rename a group.
    pub fn rename_group(&mut self, id: u64, name: &str) -> Result<(), SmartError> {
        let g = self
            .groups
            .get_mut(&id)
            .ok_or(SmartError::UnknownGroup(id))?;
        g.name = name.to_string();
        Ok(())
    }

    /// Create a tab (initially [`SuspendState::Active`]) appended as a loose
    /// item in `workspace`, using the injected clock for both timestamps.
    pub fn create_tab(
        &mut self,
        workspace: u64,
        url: &str,
        title: &str,
    ) -> Result<u64, SmartError> {
        let now = self.now();
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(SmartError::UnknownWorkspace(workspace))?
            .items
            .len();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.insert(
            id,
            SmartTab {
                id,
                url: url.to_string(),
                title: title.to_string(),
                state: SuspendState::Active,
                pinned: false,
                created_at: now,
                last_active_at: now,
                scroll: None,
                workspace,
                group: None,
            },
        );
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .insert(len, SmartItem::Tab(id));
        Ok(id)
    }

    fn group_workspace(&self, group: u64) -> Option<u64> {
        self.workspaces.values().find_map(|w| {
            if w.items.contains(&SmartItem::Group(group)) {
                Some(w.id)
            } else {
                None
            }
        })
    }

    /// Move a tab to `to_workspace`, optionally into `to_group`, inserting at
    /// `index`. `index` is an insertion position in the target list *after*
    /// removal, valid `0..=len`. The tree is unchanged on any error.
    pub fn move_tab(
        &mut self,
        tab: u64,
        to_workspace: u64,
        to_group: Option<u64>,
        index: usize,
    ) -> Result<(), SmartError> {
        let current = self.tabs.get(&tab).ok_or(SmartError::UnknownTab(tab))?;
        let from_workspace = current.workspace;
        let from_group = current.group;

        let (target_len, target_workspace) = match to_group {
            Some(gid) => {
                let g = self.groups.get(&gid).ok_or(SmartError::UnknownGroup(gid))?;
                let ws = self
                    .group_workspace(gid)
                    .ok_or(SmartError::UnknownGroup(gid))?;
                if ws != to_workspace {
                    return Err(SmartError::WorkspaceMismatch {
                        tab_workspace: from_workspace,
                        target_workspace: ws,
                    });
                }
                (g.tab_ids.len(), ws)
            }
            None => {
                let ws = self
                    .workspaces
                    .get(&to_workspace)
                    .ok_or(SmartError::UnknownWorkspace(to_workspace))?;
                (ws.items.len(), ws.id)
            }
        };

        let same_group = from_group == to_group;
        let len_after = if same_group {
            target_len - 1
        } else {
            target_len
        };
        if index > len_after {
            return Err(SmartError::IndexOutOfBounds {
                index,
                len: len_after,
            });
        }

        // Detach.
        match from_group {
            Some(gid) => {
                let g = self.groups.get_mut(&gid).unwrap();
                if let Some(pos) = g.tab_ids.iter().position(|t| *t == tab) {
                    g.tab_ids.remove(pos);
                }
            }
            None => {
                let ws = self.workspaces.get_mut(&from_workspace).unwrap();
                if let Some(pos) = ws.items.iter().position(|i| *i == SmartItem::Tab(tab)) {
                    ws.items.remove(pos);
                }
            }
        }

        // Attach.
        match to_group {
            Some(gid) => {
                self.groups
                    .get_mut(&gid)
                    .unwrap()
                    .tab_ids
                    .insert(index, tab);
            }
            None => {
                self.workspaces
                    .get_mut(&to_workspace)
                    .unwrap()
                    .items
                    .insert(index, SmartItem::Tab(tab));
            }
        }

        let t = self.tabs.get_mut(&tab).unwrap();
        t.workspace = target_workspace;
        t.group = to_group;

        if from_workspace != target_workspace {
            let ws = self.workspaces.get_mut(&from_workspace).unwrap();
            if ws.active_tab == Some(tab) {
                ws.active_tab = None;
            }
        }
        Ok(())
    }

    /// Set or clear a workspace's active tab. The tab must live in that
    /// workspace (loose or grouped).
    pub fn set_active_tab(&mut self, workspace: u64, tab: Option<u64>) -> Result<(), SmartError> {
        if let Some(id) = tab {
            let t = self.tabs.get(&id).ok_or(SmartError::UnknownTab(id))?;
            if t.workspace != workspace {
                return Err(SmartError::TabNotInWorkspace { tab: id, workspace });
            }
        }
        let ws = self
            .workspaces
            .get_mut(&workspace)
            .ok_or(SmartError::UnknownWorkspace(workspace))?;
        ws.active_tab = tab;
        Ok(())
    }

    /// Pin or unpin a tab.
    pub fn set_pinned(&mut self, tab: u64, pinned: bool) -> Result<(), SmartError> {
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        t.pinned = pinned;
        Ok(())
    }

    /// Set a tab's scroll restore point.
    pub fn set_scroll(
        &mut self,
        tab: u64,
        scroll: Option<ScrollPosition>,
    ) -> Result<(), SmartError> {
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        t.scroll = scroll;
        Ok(())
    }

    /// Set a tab's title.
    pub fn set_tab_title(&mut self, tab: u64, title: &str) -> Result<(), SmartError> {
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        t.title = title.to_string();
        Ok(())
    }

    /// Set a tab's URL.
    pub fn set_tab_url(&mut self, tab: u64, url: &str) -> Result<(), SmartError> {
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        t.url = url.to_string();
        Ok(())
    }

    // ---- lifecycle operations (clock-driven) ------------------------------

    /// Mark a tab eligible (uses the injected clock for bookkeeping).
    pub fn tab_mark_eligible(&mut self, tab: u64) -> Result<SuspendState, SmartError> {
        let now = self.now();
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        Ok(mark_eligible(t, now)?)
    }

    /// Suspend an eligible tab.
    pub fn tab_suspend(&mut self, tab: u64) -> Result<SuspendState, SmartError> {
        let now = self.now();
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        Ok(suspend(t, now)?)
    }

    /// Restore a suspended tab to `Restored` (updates `last_active_at`).
    pub fn tab_restore(&mut self, tab: u64) -> Result<SuspendState, SmartError> {
        let now = self.now();
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        Ok(restore(t, now)?)
    }

    /// Activate an eligible or restored tab.
    pub fn tab_activate(&mut self, tab: u64) -> Result<SuspendState, SmartError> {
        let now = self.now();
        let t = self.tabs.get_mut(&tab).ok_or(SmartError::UnknownTab(tab))?;
        Ok(activate(t, now)?)
    }

    /// Active tabs across all workspaces (used for the active-tab exemption).
    pub fn active_tabs(&self) -> Vec<u64> {
        self.workspaces
            .values()
            .filter_map(|w| w.active_tab)
            .collect()
    }

    /// Run the deterministic policy: mark every planned tab eligible and
    /// then suspend it. Returns the ids that reached [`SuspendState::Suspended`].
    pub fn apply_policy(&mut self) -> Vec<u64> {
        let active = self.active_tabs();
        let planned = self.policy.plan(&self.tabs, &active, self.now());
        let mut applied = Vec::new();
        for id in planned {
            if self.tab_mark_eligible(id).is_ok() && self.tab_suspend(id).is_ok() {
                applied.push(id);
            }
        }
        applied
    }

    // ---- persistence -------------------------------------------------------

    /// Encode the whole manager into a versioned, checksummed byte blob.
    pub fn encode(&self) -> Vec<u8> {
        VersionedEnvelope::new(SMART_FORMAT_VERSION, self.encode_payload()).encode()
    }

    /// Decode a manager from a versioned blob produced by [`Self::encode`],
    /// using a wall clock.
    pub fn decode(bytes: &[u8]) -> Result<Self, SmartError> {
        Self::decode_with_clock(bytes, Box::new(SystemClock))
    }

    /// Decode with an injectable clock so a restored manager stays
    /// deterministic.
    pub fn decode_with_clock(bytes: &[u8], clock: Box<dyn Clock>) -> Result<Self, SmartError> {
        let payload = match VersionedEnvelope::decode(bytes)? {
            env if env.version == SMART_FORMAT_VERSION => env.payload,
            env => return Err(SmartError::UnsupportedVersion(env.version)),
        };
        let sm = Self::decode_payload(&payload, clock)?;
        validate(&sm).map_err(SmartError::Corrupt)?;
        Ok(sm)
    }

    /// Save the snapshot to `store` under [`SMART_KEY`] and flush.
    pub fn save<S: KvStore>(&self, store: &mut S) -> Result<(), SmartError> {
        store.put(SMART_KEY, &self.encode())?;
        store.flush()?;
        Ok(())
    }

    /// Load a snapshot from `store` using a wall clock.
    pub fn load<S: KvStore>(store: &S) -> Result<Self, SmartError> {
        Self::load_with_clock(store, Box::new(SystemClock))
    }

    /// Load with an injectable clock.
    pub fn load_with_clock<S: KvStore>(
        store: &S,
        clock: Box<dyn Clock>,
    ) -> Result<Self, SmartError> {
        let bytes = store.get(SMART_KEY).ok_or(SmartError::MissingSnapshot)?;
        Self::decode_with_clock(&bytes, clock)
    }

    // ---- payload codec -----------------------------------------------------

    fn encode_payload(&self) -> Vec<u8> {
        let mut out = Vec::new();
        enc_u64(&mut out, self.next_tab_id);
        enc_u64(&mut out, self.next_group_id);
        enc_u64(&mut out, self.next_workspace_id);
        enc_u64(&mut out, self.policy.min_age_ms);
        enc_u64(&mut out, self.policy.background_count_threshold as u64);
        out.push(u8::from(self.policy.exempt_pinned));
        out.push(u8::from(self.policy.exempt_active));

        enc_u32(&mut out, self.workspaces.len() as u32);
        for w in self.workspaces.values() {
            enc_u64(&mut out, w.id);
            enc_str(&mut out, &w.name);
            match w.active_tab {
                Some(t) => {
                    out.push(1);
                    enc_u64(&mut out, t);
                }
                None => out.push(0),
            }
            enc_u32(&mut out, w.items.len() as u32);
            for item in &w.items {
                match item {
                    SmartItem::Tab(t) => {
                        out.push(0);
                        enc_u64(&mut out, *t);
                    }
                    SmartItem::Group(g) => {
                        out.push(1);
                        enc_u64(&mut out, *g);
                    }
                }
            }
        }

        enc_u32(&mut out, self.groups.len() as u32);
        for g in self.groups.values() {
            enc_u64(&mut out, g.id);
            enc_str(&mut out, &g.name);
            enc_u32(&mut out, g.tab_ids.len() as u32);
            for t in &g.tab_ids {
                enc_u64(&mut out, *t);
            }
        }

        enc_u32(&mut out, self.tabs.len() as u32);
        for t in self.tabs.values() {
            enc_u64(&mut out, t.id);
            enc_str(&mut out, &t.url);
            enc_str(&mut out, &t.title);
            out.push(t.state.tag());
            out.push(u8::from(t.pinned));
            enc_u64(&mut out, t.created_at);
            enc_u64(&mut out, t.last_active_at);
            match t.scroll {
                Some(s) => {
                    out.push(1);
                    enc_u64(&mut out, s.x.to_bits());
                    enc_u64(&mut out, s.y.to_bits());
                }
                None => out.push(0),
            }
            enc_u64(&mut out, t.workspace);
            match t.group {
                Some(g) => {
                    out.push(1);
                    enc_u64(&mut out, g);
                }
                None => out.push(0),
            }
        }
        out
    }

    fn decode_payload(bytes: &[u8], clock: Box<dyn Clock>) -> Result<Self, SmartError> {
        let bad = |why: &str| SmartError::Corrupt(why.to_string());
        let mut d = Dec::new(bytes);

        let next_tab_id = d.u64().ok_or_else(|| bad("meta: next tab id"))?;
        let next_group_id = d.u64().ok_or_else(|| bad("meta: next group id"))?;
        let next_workspace_id = d.u64().ok_or_else(|| bad("meta: next workspace id"))?;
        let min_age_ms = d.u64().ok_or_else(|| bad("meta: min age"))?;
        let threshold = d.u64().ok_or_else(|| bad("meta: threshold"))?;
        let exempt_pinned = match d.u8().ok_or_else(|| bad("meta: pinned flag"))? {
            0 => false,
            1 => true,
            _ => return Err(bad("meta: bad pinned flag")),
        };
        let exempt_active = match d.u8().ok_or_else(|| bad("meta: active flag"))? {
            0 => false,
            1 => true,
            _ => return Err(bad("meta: bad active flag")),
        };
        let threshold = usize::try_from(threshold).map_err(|_| bad("meta: threshold too large"))?;
        let policy = SuspendPolicy {
            min_age_ms,
            background_count_threshold: threshold,
            exempt_pinned,
            exempt_active,
        };

        let ws_count = d.u32().ok_or_else(|| bad("workspace count"))? as usize;
        let mut workspaces = BTreeMap::new();
        for _ in 0..ws_count.min(1 << 16) {
            let id = d.u64().ok_or_else(|| bad("workspace id"))?;
            let name = d.str().ok_or_else(|| bad("workspace name"))?;
            let active_tab = match d.u8().ok_or_else(|| bad("workspace active flag"))? {
                0 => None,
                1 => Some(d.u64().ok_or_else(|| bad("workspace active id"))?),
                _ => return Err(bad("workspace active flag")),
            };
            let item_count = d.u32().ok_or_else(|| bad("workspace item count"))? as usize;
            let mut items = Vec::with_capacity(item_count.min(1 << 16));
            for _ in 0..item_count {
                let kind = d.u8().ok_or_else(|| bad("workspace item kind"))?;
                let item_id = d.u64().ok_or_else(|| bad("workspace item id"))?;
                items.push(match kind {
                    0 => SmartItem::Tab(item_id),
                    1 => SmartItem::Group(item_id),
                    _ => return Err(bad("workspace item kind")),
                });
            }
            if workspaces
                .insert(
                    id,
                    SmartWorkspace {
                        id,
                        name,
                        items,
                        active_tab,
                    },
                )
                .is_some()
            {
                return Err(bad("duplicate workspace id"));
            }
        }

        let group_count = d.u32().ok_or_else(|| bad("group count"))? as usize;
        let mut groups = BTreeMap::new();
        for _ in 0..group_count.min(1 << 16) {
            let id = d.u64().ok_or_else(|| bad("group id"))?;
            let name = d.str().ok_or_else(|| bad("group name"))?;
            let count = d.u32().ok_or_else(|| bad("group member count"))? as usize;
            let mut tab_ids = Vec::with_capacity(count.min(1 << 16));
            for _ in 0..count {
                tab_ids.push(d.u64().ok_or_else(|| bad("group member id"))?);
            }
            if groups
                .insert(id, SmartGroup { id, name, tab_ids })
                .is_some()
            {
                return Err(bad("duplicate group id"));
            }
        }

        let tab_count = d.u32().ok_or_else(|| bad("tab count"))? as usize;
        let mut tabs = BTreeMap::new();
        for _ in 0..tab_count.min(1 << 20) {
            let id = d.u64().ok_or_else(|| bad("tab id"))?;
            let url = d.str().ok_or_else(|| bad("tab url"))?;
            let title = d.str().ok_or_else(|| bad("tab title"))?;
            let state = SuspendState::from_tag(d.u8().ok_or_else(|| bad("tab state"))?)
                .ok_or_else(|| bad("tab state tag"))?;
            let pinned = match d.u8().ok_or_else(|| bad("tab pinned flag"))? {
                0 => false,
                1 => true,
                _ => return Err(bad("tab pinned flag")),
            };
            let created_at = d.u64().ok_or_else(|| bad("tab created_at"))?;
            let last_active_at = d.u64().ok_or_else(|| bad("tab last_active_at"))?;
            let scroll = match d.u8().ok_or_else(|| bad("tab scroll flag"))? {
                0 => None,
                1 => Some(ScrollPosition {
                    x: f64::from_bits(d.u64().ok_or_else(|| bad("scroll x"))?),
                    y: f64::from_bits(d.u64().ok_or_else(|| bad("scroll y"))?),
                }),
                _ => return Err(bad("tab scroll flag")),
            };
            let workspace = d.u64().ok_or_else(|| bad("tab workspace"))?;
            let group = match d.u8().ok_or_else(|| bad("tab group flag"))? {
                0 => None,
                1 => Some(d.u64().ok_or_else(|| bad("tab group id"))?),
                _ => return Err(bad("tab group flag")),
            };
            if tabs
                .insert(
                    id,
                    SmartTab {
                        id,
                        url,
                        title,
                        state,
                        pinned,
                        created_at,
                        last_active_at,
                        scroll,
                        workspace,
                        group,
                    },
                )
                .is_some()
            {
                return Err(bad("duplicate tab id"));
            }
        }

        if !d.done() {
            return Err(bad("trailing bytes in payload"));
        }
        Ok(SmartMemory {
            tabs,
            groups,
            workspaces,
            next_tab_id,
            next_group_id,
            next_workspace_id,
            policy,
            clock,
        })
    }
}

// ---- structural validation --------------------------------------------------

fn validate(sm: &SmartMemory) -> Result<(), String> {
    let mut placements: BTreeMap<u64, usize> = BTreeMap::new();
    let mut group_ws: BTreeMap<u64, u64> = BTreeMap::new();

    for w in sm.workspaces.values() {
        for item in &w.items {
            match item {
                SmartItem::Tab(id) => {
                    let t = sm.tabs.get(id).ok_or_else(|| {
                        format!("workspace {} references missing tab {}", w.id, id)
                    })?;
                    if t.workspace != w.id || t.group.is_some() {
                        return Err(format!("loose tab {} has wrong placement", id));
                    }
                    *placements.entry(*id).or_insert(0) += 1;
                }
                SmartItem::Group(gid) => {
                    if !sm.groups.contains_key(gid) {
                        return Err(format!(
                            "workspace {} references missing group {}",
                            w.id, gid
                        ));
                    }
                    if group_ws.insert(*gid, w.id).is_some() {
                        return Err(format!("group {} placed in multiple workspaces", gid));
                    }
                }
            }
        }
        if let Some(active) = w.active_tab {
            let t = sm
                .tabs
                .get(&active)
                .ok_or_else(|| format!("workspace {} has unknown active tab {}", w.id, active))?;
            if t.workspace != w.id
                || !w.items.contains(&SmartItem::Tab(active))
                    && !t
                        .group
                        .map_or(false, |g| w.items.contains(&SmartItem::Group(g)))
            {
                return Err(format!(
                    "active tab {} is not in workspace {}",
                    active, w.id
                ));
            }
        }
    }

    for g in sm.groups.values() {
        let ws = *group_ws
            .get(&g.id)
            .ok_or_else(|| format!("group {} is not placed", g.id))?;
        for t in &g.tab_ids {
            let tab = sm
                .tabs
                .get(t)
                .ok_or_else(|| format!("group {} references missing tab {}", g.id, t))?;
            if tab.workspace != ws || tab.group != Some(g.id) {
                return Err(format!("group member {} has wrong placement", t));
            }
            *placements.entry(*t).or_insert(0) += 1;
        }
    }

    for (id, count) in &placements {
        if *count != 1 {
            return Err(format!("tab {} is placed {} times", id, count));
        }
    }
    if placements.len() != sm.tabs.len() {
        return Err("a tab is not placed anywhere".to_string());
    }

    let max_tab = sm.tabs.keys().max().copied().unwrap_or(0);
    let max_group = sm.groups.keys().max().copied().unwrap_or(0);
    let max_ws = sm.workspaces.keys().max().copied().unwrap_or(0);
    if sm.next_tab_id <= max_tab || sm.next_group_id <= max_group || sm.next_workspace_id <= max_ws
    {
        return Err("id counters are not ahead of stored ids".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_storage::MemoryKv;

    fn sample(clock: &ManualClock) -> SmartMemory {
        let mut sm = SmartMemory::with_clock(
            SuspendPolicy {
                min_age_ms: 100,
                background_count_threshold: 1,
                exempt_pinned: true,
                exempt_active: true,
            },
            Box::new(clock.clone()),
        );
        let ws = sm.create_workspace("Work");
        let g = sm.create_group(ws, "Research").unwrap();
        let a = sm.create_tab(ws, "https://a.example/", "A").unwrap();
        let b = sm.create_tab(ws, "https://b.example/", "B").unwrap();
        sm.move_tab(a, ws, Some(g), 0).unwrap();
        sm.set_scroll(b, Some(ScrollPosition::new(1.5, 20.0)))
            .unwrap();
        sm.set_active_tab(ws, Some(b)).unwrap();
        sm
    }

    #[test]
    fn manual_clock_is_injectable_and_deterministic() {
        let clock = ManualClock::new(1_000);
        let sm = SmartMemory::with_clock(SuspendPolicy::default(), Box::new(clock.clone()));
        assert_eq!(sm.now(), 1_000);
        clock.advance(250);
        assert_eq!(sm.now(), 1_250);
        clock.set(42);
        assert_eq!(sm.now(), 42);
        assert_eq!(clock.value(), 42);
    }

    #[test]
    fn lifecycle_cycle_is_active_eligible_suspended_restored_active() {
        let mut t = SmartTab {
            id: 1,
            url: "u".into(),
            title: "t".into(),
            state: SuspendState::Active,
            pinned: false,
            created_at: 0,
            last_active_at: 0,
            scroll: None,
            workspace: 1,
            group: None,
        };
        assert_eq!(mark_eligible(&mut t, 10), Ok(SuspendState::Eligible));
        assert_eq!(t.last_active_at, 0);
        assert_eq!(suspend(&mut t, 20), Ok(SuspendState::Suspended));
        assert_eq!(t.last_active_at, 0);
        assert_eq!(restore(&mut t, 30), Ok(SuspendState::Restored));
        assert_eq!(t.last_active_at, 30);
        assert_eq!(activate(&mut t, 40), Ok(SuspendState::Active));
        assert_eq!(t.last_active_at, 40);
    }

    #[test]
    fn illegal_transitions_are_typed_errors_and_leave_state_unchanged() {
        let mut t = SmartTab {
            id: 1,
            url: "u".into(),
            title: "t".into(),
            state: SuspendState::Active,
            pinned: false,
            created_at: 0,
            last_active_at: 5,
            scroll: None,
            workspace: 1,
            group: None,
        };
        assert_eq!(
            suspend(&mut t, 9),
            Err(SmartTransitionError::Invalid {
                from: SuspendState::Active,
                event: SmartEvent::Suspend
            })
        );
        assert_eq!(t.state, SuspendState::Active);
        assert_eq!(t.last_active_at, 5);
        assert_eq!(
            restore(&mut t, 9),
            Err(SmartTransitionError::Invalid {
                from: SuspendState::Active,
                event: SmartEvent::Restore
            })
        );
        mark_eligible(&mut t, 10).unwrap();
        assert_eq!(
            mark_eligible(&mut t, 11),
            Err(SmartTransitionError::Invalid {
                from: SuspendState::Eligible,
                event: SmartEvent::MarkEligible
            })
        );
        suspend(&mut t, 12).unwrap();
        assert_eq!(
            suspend(&mut t, 13),
            Err(SmartTransitionError::Invalid {
                from: SuspendState::Suspended,
                event: SmartEvent::Suspend
            })
        );
    }

    fn tab(id: u64, state: SuspendState, pinned: bool, last: u64) -> SmartTab {
        SmartTab {
            id,
            url: format!("u{}", id),
            title: format!("t{}", id),
            state,
            pinned,
            created_at: 0,
            last_active_at: last,
            scroll: None,
            workspace: 1,
            group: None,
        }
    }

    #[test]
    fn policy_min_age_filters_young_tabs() {
        let policy = SuspendPolicy {
            min_age_ms: 100,
            background_count_threshold: 0,
            exempt_pinned: true,
            exempt_active: true,
        };
        let mut tabs = BTreeMap::new();
        tabs.insert(1, tab(1, SuspendState::Active, false, 900));
        tabs.insert(2, tab(2, SuspendState::Active, false, 901));
        assert!(policy.plan(&tabs, &[], 999).is_empty()); // 99ms / 98ms < 100
        assert_eq!(policy.plan(&tabs, &[], 1_000), vec![1]); // exactly 100ms
        assert_eq!(policy.plan(&tabs, &[], 1_001), vec![1, 2]);
    }

    #[test]
    fn policy_is_deterministic_and_keeps_threshold_newest() {
        let policy = SuspendPolicy {
            min_age_ms: 0,
            background_count_threshold: 1,
            exempt_pinned: false,
            exempt_active: false,
        };
        let mut tabs = BTreeMap::new();
        // Insert in a deliberately shuffled order.
        tabs.insert(3, tab(3, SuspendState::Active, false, 300));
        tabs.insert(1, tab(1, SuspendState::Restored, false, 100));
        tabs.insert(2, tab(2, SuspendState::Active, false, 200));
        assert_eq!(policy.plan(&tabs, &[], 1_000), vec![1, 2]);
        for _ in 0..5 {
            assert_eq!(policy.plan(&tabs, &[], 1_000), vec![1, 2]);
        }
    }

    #[test]
    fn policy_exempts_pinned_tabs() {
        let policy = SuspendPolicy {
            min_age_ms: 0,
            background_count_threshold: 0,
            exempt_pinned: true,
            exempt_active: true,
        };
        let mut tabs = BTreeMap::new();
        tabs.insert(1, tab(1, SuspendState::Active, true, 0));
        tabs.insert(2, tab(2, SuspendState::Active, false, 0));
        assert_eq!(policy.plan(&tabs, &[], 1_000), vec![2]);
    }

    #[test]
    fn policy_exempts_active_tabs() {
        let policy = SuspendPolicy {
            min_age_ms: 0,
            background_count_threshold: 0,
            exempt_pinned: true,
            exempt_active: true,
        };
        let mut tabs = BTreeMap::new();
        tabs.insert(1, tab(1, SuspendState::Active, false, 0));
        tabs.insert(2, tab(2, SuspendState::Active, false, 0));
        assert_eq!(policy.plan(&tabs, &[2], 1_000), vec![1]);
    }

    #[test]
    fn apply_policy_suspends_exactly_planned_tabs_with_clock() {
        let clock = ManualClock::new(0);
        let mut sm = SmartMemory::with_clock(
            SuspendPolicy {
                min_age_ms: 50,
                background_count_threshold: 1,
                exempt_pinned: true,
                exempt_active: true,
            },
            Box::new(clock.clone()),
        );
        let ws = sm.create_workspace("W");
        let a = sm.create_tab(ws, "a", "A").unwrap();
        let b = sm.create_tab(ws, "b", "B").unwrap();
        let c = sm.create_tab(ws, "c", "C").unwrap();
        sm.set_active_tab(ws, Some(c)).unwrap();
        clock.set(100);
        // a and b are idle; keep one, suspend the oldest (a).
        assert_eq!(sm.apply_policy(), vec![a]);
        assert_eq!(sm.tab(a).unwrap().state, SuspendState::Suspended);
        assert_eq!(sm.tab(b).unwrap().state, SuspendState::Active);
        assert_eq!(sm.tab(c).unwrap().state, SuspendState::Active);
        // Re-running is idempotent: suspended tabs are not candidates again.
        assert!(sm.apply_policy().is_empty());
        assert_eq!(b + c, 5);
    }

    #[test]
    fn workspace_create_rename_delete_removes_all_its_tabs() {
        let clock = ManualClock::new(0);
        let mut sm = SmartMemory::with_clock(SuspendPolicy::default(), Box::new(clock.clone()));
        let w1 = sm.create_workspace("One");
        let w2 = sm.create_workspace("Two");
        sm.rename_workspace(w1, "Renamed").unwrap();
        assert_eq!(sm.workspace(w1).unwrap().name, "Renamed");
        let g = sm.create_group(w1, "G").unwrap();
        let t1 = sm.create_tab(w1, "a", "A").unwrap();
        let t2 = sm.create_tab(w1, "b", "B").unwrap();
        sm.move_tab(t2, w1, Some(g), 0).unwrap();
        let other = sm.create_tab(w2, "c", "C").unwrap();
        assert_eq!(sm.delete_workspace(w1).unwrap(), 2);
        assert!(sm.workspace(w1).is_none());
        assert!(sm.tab(t1).is_none());
        assert!(sm.tab(t2).is_none());
        assert!(sm.group(g).is_none());
        assert!(sm.tab(other).is_some());
        assert_eq!(sm.workspace(w2).unwrap().items.len(), 1);
    }

    #[test]
    fn move_tab_updates_placement_and_rejects_bad_index_atomically() {
        let clock = ManualClock::new(0);
        let mut sm = SmartMemory::with_clock(SuspendPolicy::default(), Box::new(clock.clone()));
        let w1 = sm.create_workspace("A");
        let w2 = sm.create_workspace("B");
        let g = sm.create_group(w2, "G").unwrap();
        let t = sm.create_tab(w1, "u", "T").unwrap();
        sm.move_tab(t, w2, Some(g), 0).unwrap();
        assert_eq!(sm.tab(t).unwrap().workspace, w2);
        assert_eq!(sm.tab(t).unwrap().group, Some(g));
        assert_eq!(sm.group(g).unwrap().tab_ids, vec![t]);
        assert!(sm.workspace(w1).unwrap().items.is_empty());
        assert!(matches!(
            sm.move_tab(t, w2, Some(g), 2),
            Err(SmartError::IndexOutOfBounds { index: 2, len: 0 })
        ));
        assert_eq!(sm.group(g).unwrap().tab_ids, vec![t]);
    }

    #[test]
    fn persistence_round_trip_preserves_full_state_and_is_deterministic() {
        let clock = ManualClock::new(500);
        let sm = sample(&clock);
        let bytes = sm.encode();
        let restored = SmartMemory::decode_with_clock(&bytes, Box::new(clock.clone())).unwrap();
        assert_eq!(restored.encode(), bytes); // byte-for-byte identical
        assert_eq!(restored.policy(), sm.policy());
        assert_eq!(restored.now(), 500);
        let b = restored
            .tabs()
            .find(|t| t.url == "https://b.example/")
            .unwrap();
        assert_eq!(b.scroll, Some(ScrollPosition::new(1.5, 20.0)));
        assert_eq!(b.state, SuspendState::Active);
        assert_eq!(restored.workspace(1).unwrap().active_tab, Some(b.id));
    }

    #[test]
    fn version_mismatch_is_a_typed_error() {
        let clock = ManualClock::new(0);
        let sm = sample(&clock);
        let env = VersionedEnvelope::decode(&sm.encode()).unwrap();
        // Re-wrap the same payload with a newer version so only the version
        // differs (checksum stays valid).
        let fixed = VersionedEnvelope::new(SMART_FORMAT_VERSION + 1, env.payload).encode();
        assert!(matches!(
            SmartMemory::decode(&fixed),
            Err(SmartError::UnsupportedVersion(v)) if v == SMART_FORMAT_VERSION + 1
        ));
    }

    #[test]
    fn corrupt_blobs_are_typed_errors_not_panics() {
        let clock = ManualClock::new(0);
        let good = sample(&clock).encode();
        assert!(matches!(
            SmartMemory::decode(&[]),
            Err(SmartError::Corrupt(_))
        ));
        assert!(matches!(
            SmartMemory::decode(&good[..good.len() - 1]),
            Err(SmartError::Corrupt(_))
        ));
        let mut flipped = good.clone();
        flipped[12] ^= 0xFF;
        assert!(matches!(
            SmartMemory::decode(&flipped),
            Err(SmartError::Corrupt(_))
        ));
    }

    #[test]
    fn structurally_invalid_snapshot_is_rejected() {
        // Build a payload with a workspace referring to a non-existent tab.
        let mut payload = Vec::new();
        enc_u64(&mut payload, 10); // next tab
        enc_u64(&mut payload, 10); // next group
        enc_u64(&mut payload, 10); // next workspace
        enc_u64(&mut payload, 0); // min age
        enc_u64(&mut payload, 0); // threshold
        payload.push(1);
        payload.push(1);
        enc_u32(&mut payload, 1); // one workspace
        enc_u64(&mut payload, 1);
        enc_str(&mut payload, "W");
        payload.push(0); // no active tab
        enc_u32(&mut payload, 1);
        payload.push(0);
        enc_u64(&mut payload, 99); // dangling tab
        enc_u32(&mut payload, 0); // no groups
        enc_u32(&mut payload, 0); // no tabs
        let bytes = VersionedEnvelope::new(SMART_FORMAT_VERSION, payload).encode();
        assert!(matches!(
            SmartMemory::decode(&bytes),
            Err(SmartError::Corrupt(_))
        ));
    }

    #[test]
    fn save_load_through_memory_kv_and_missing_snapshot() {
        let clock = ManualClock::new(1_000);
        let sm = sample(&clock);
        let mut store = MemoryKv::new();
        assert!(matches!(
            SmartMemory::load(&store),
            Err(SmartError::MissingSnapshot)
        ));
        sm.save(&mut store).unwrap();
        let loaded = SmartMemory::load_with_clock(&store, Box::new(clock.clone())).unwrap();
        assert_eq!(loaded.encode(), sm.encode());
    }

    #[test]
    fn scroll_and_pin_survive_suspend_restore_and_persistence() {
        let clock = ManualClock::new(0);
        let mut sm = SmartMemory::with_clock(SuspendPolicy::default(), Box::new(clock.clone()));
        let ws = sm.create_workspace("W");
        let t = sm.create_tab(ws, "https://x.example/", "X").unwrap();
        sm.set_pinned(t, true).unwrap();
        sm.set_scroll(t, Some(ScrollPosition::new(12.25, 99.5)))
            .unwrap();
        sm.tab_mark_eligible(t).unwrap();
        sm.tab_suspend(t).unwrap();
        let mut store = MemoryKv::new();
        sm.save(&mut store).unwrap();
        let mut loaded = SmartMemory::load_with_clock(&store, Box::new(clock.clone())).unwrap();
        clock.set(500);
        assert_eq!(loaded.tab(t).unwrap().state, SuspendState::Suspended);
        loaded.tab_restore(t).unwrap();
        let tab = loaded.tab(t).unwrap();
        assert_eq!(tab.state, SuspendState::Restored);
        assert_eq!(tab.last_active_at, 500);
        assert!(tab.pinned);
        assert_eq!(tab.scroll, Some(ScrollPosition::new(12.25, 99.5)));
    }
}
