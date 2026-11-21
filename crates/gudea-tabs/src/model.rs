//! Tab, tab-group and workspace model with stable ordering.
//!
//! **Status: Implemented and tested.**
//!
//! # Structure
//!
//! * [`Tab`] — one browser tab: stable id, URL/title session data, a
//!   [`TabState`] driven by the [`crate::suspend`] state machine,
//!   creation / last-active timestamps, and provisional scroll / favicon
//!   fields (their exact schema is *documented later*; they are round-tripped
//!   verbatim today).
//! * [`TabGroup`] — a named, coloured, collapsible list of tabs with its own
//!   stable order ([`TabGroup::tab_ids`]).
//! * [`Workspace`] — a named container with one stable order,
//!   [`Workspace::items`], mixing loose tabs ([`WorkspaceItem::Tab`]) and
//!   groups ([`WorkspaceItem::Group`]), plus the workspace's active tab.
//! * [`TabModel`] — the live manager holding all of the above and enforcing
//!   the placement invariant: every open tab is referenced exactly once
//!   (directly in one workspace's `items`, or inside exactly one group that
//!   is itself in exactly one workspace's `items`).
//!
//! # Ordering contract (stable and index-bounded)
//!
//! All ordering operations are *stable* moves: only the moved element
//! changes position. `to_index` is an **insertion position in the target
//! list after the moving element has been removed** (for pure insertions,
//! in the current list); the valid range is `0..=len`, anything larger
//! returns [`ModelError::IndexOutOfBounds`] and leaves the model
//! unchanged (validation happens before any mutation).
//!
//! Ids are allocated from monotonic per-kind counters and are never reused,
//! so a stale id can never silently address a different entity.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::suspend::{self, MemoryHint, SuspendReason, SuspensionPolicy, TransitionError};

/// Wall-clock milliseconds since the Unix epoch, used for all timestamps.
pub type TimestampMs = u64;

/// Current wall-clock time in [`TimestampMs`] (best effort; falls back to 0
/// if the system clock is before the Unix epoch).
pub fn now_ms() -> TimestampMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        pub struct $name(pub(crate) u64);

        impl $name {
            /// Construct an id from a persisted numeric value (e.g. after
            /// decoding external state). Every model operation validates
            /// existence, so an unknown id fails with a typed
            /// [`ModelError`] instead of addressing another entity.
            pub fn new(value: u64) -> Self {
                $name(value)
            }

            /// Numeric value of this id (for logging and external keys).
            pub fn as_u64(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }
    };
}

id_type!(
    /// Stable tab identifier, allocated by [`TabModel`]. Never reused.
    TabId
);
id_type!(
    /// Stable tab-group identifier, allocated by [`TabModel`]. Never reused.
    GroupId
);
id_type!(
    /// Stable workspace identifier, allocated by [`TabModel`]. Never reused.
    WorkspaceId
);

/// Lifecycle state of a [`Tab`].
///
/// Legal transitions are defined by the [`crate::suspend`] state machine;
/// do not assign this field directly — use [`TabModel::finish_load_tab`],
/// [`TabModel::suspend_tab`], [`TabModel::wake_tab`] and
/// [`TabModel::close_tab`] (or [`suspend::transition`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabState {
    /// Initial navigation/load in progress.
    Loading,
    /// Loaded and live in memory.
    Active,
    /// Suspended: session data kept (URL/title/scroll), page resources
    /// released (**Planned** hooks — see [`crate::suspend`] docs).
    Suspended,
    /// Closed — terminal for this id. Reopening creates a *new* tab that
    /// restores the session data ([`TabModel::reopen_tab`]).
    Closed,
}

impl TabState {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            TabState::Loading => "loading",
            TabState::Active => "active",
            TabState::Suspended => "suspended",
            TabState::Closed => "closed",
        }
    }
}

/// A page scroll offset.
///
/// **Provisional — exact schema documented later.** Today the pair is
/// preserved verbatim through session persistence and suspension.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScrollPosition {
    /// Horizontal offset in CSS pixels (fractional).
    pub x: f64,
    /// Vertical offset in CSS pixels (fractional).
    pub y: f64,
}

impl ScrollPosition {
    /// A scroll offset.
    pub fn new(x: f64, y: f64) -> Self {
        ScrollPosition { x, y }
    }
}

/// One browser tab.
///
/// `scroll` and `favicon` are **provisional (documented later)**: their
/// presence and values round-trip through sessions and suspension unchanged,
/// but the schema may change when the renderer's restore hooks land.
#[derive(Clone, PartialEq, Debug)]
pub struct Tab {
    /// Stable identity (never reused, never re-addressed after close).
    pub id: TabId,
    /// Current URL (session data; preserved across suspension).
    pub url: String,
    /// Current page title (session data; preserved across suspension).
    pub title: String,
    /// Lifecycle state; see [`crate::suspend`] for legal transitions.
    pub state: TabState,
    /// Creation time, [`TimestampMs`].
    pub created_at: TimestampMs,
    /// Last time the tab became active / was accessed, [`TimestampMs`].
    /// Suspension and closing deliberately do **not** change it.
    pub last_active_at: TimestampMs,
    /// Provisional scroll restore point (**documented later**).
    pub scroll: Option<ScrollPosition>,
    /// Provisional favicon reference (URL or data reference,
    /// **documented later**).
    pub favicon: Option<String>,
}

impl Tab {
    /// Build a fresh tab in the [`TabState::Loading`] state.
    ///
    /// Ids are allocated by [`TabModel::create_tab`]; this constructor is
    /// crate-internal so fabricated ids cannot enter the public surface.
    pub(crate) fn new(id: TabId, url: &str, title: &str, now: TimestampMs) -> Self {
        Tab {
            id,
            url: url.to_string(),
            title: title.to_string(),
            state: TabState::Loading,
            created_at: now,
            last_active_at: now,
            scroll: None,
            favicon: None,
        }
    }
}

/// Palette colour of a [`TabGroup`] (UI rendering is **Planned** in
/// `gudea-ui`; the model only stores the choice).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GroupColor {
    Grey,
    Blue,
    Red,
    Yellow,
    Green,
    Pink,
    Purple,
    Cyan,
    Orange,
}

impl GroupColor {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            GroupColor::Grey => "grey",
            GroupColor::Blue => "blue",
            GroupColor::Red => "red",
            GroupColor::Yellow => "yellow",
            GroupColor::Green => "green",
            GroupColor::Pink => "pink",
            GroupColor::Purple => "purple",
            GroupColor::Cyan => "cyan",
            GroupColor::Orange => "orange",
        }
    }

    /// Stable wire tag used by session persistence.
    pub(crate) fn tag(self) -> u8 {
        match self {
            GroupColor::Grey => 0,
            GroupColor::Blue => 1,
            GroupColor::Red => 2,
            GroupColor::Yellow => 3,
            GroupColor::Green => 4,
            GroupColor::Pink => 5,
            GroupColor::Purple => 6,
            GroupColor::Cyan => 7,
            GroupColor::Orange => 8,
        }
    }

    /// Inverse of [`GroupColor::tag`]; `None` for unknown tags.
    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        Some(match tag {
            0 => GroupColor::Grey,
            1 => GroupColor::Blue,
            2 => GroupColor::Red,
            3 => GroupColor::Yellow,
            4 => GroupColor::Green,
            5 => GroupColor::Pink,
            6 => GroupColor::Purple,
            7 => GroupColor::Cyan,
            8 => GroupColor::Orange,
            _ => return None,
        })
    }
}

/// A named, coloured, collapsible group of tabs with a stable order.
#[derive(Clone, PartialEq, Debug)]
pub struct TabGroup {
    /// Stable identity.
    pub id: GroupId,
    /// Display name.
    pub name: String,
    /// Display colour.
    pub color: GroupColor,
    /// Member tabs in stable display order.
    pub tab_ids: Vec<TabId>,
    /// Whether the group is collapsed in the UI (UI is **Planned**).
    pub collapsed: bool,
}

/// One entry in a [`Workspace`]'s stable order: either a loose tab or a
/// whole group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkspaceItem {
    /// A tab not belonging to any group.
    Tab(TabId),
    /// A whole [`TabGroup`] (whose own `tab_ids` order applies inside it).
    Group(GroupId),
}

/// A named workspace: one stable order of loose tabs and groups, plus the
/// workspace's active tab.
#[derive(Clone, PartialEq, Debug)]
pub struct Workspace {
    /// Stable identity.
    pub id: WorkspaceId,
    /// Display name.
    pub name: String,
    /// Stable display order of loose tabs and groups.
    pub items: Vec<WorkspaceItem>,
    /// The tab focused in this workspace, if any.
    pub active_tab: Option<TabId>,
}

impl Workspace {
    /// Loose tab ids in stable order (group members are not included).
    pub fn tab_ids(&self) -> impl Iterator<Item = TabId> + '_ {
        self.items.iter().filter_map(|item| match item {
            WorkspaceItem::Tab(id) => Some(*id),
            WorkspaceItem::Group(_) => None,
        })
    }

    /// Group ids in stable order.
    pub fn group_ids(&self) -> impl Iterator<Item = GroupId> + '_ {
        self.items.iter().filter_map(|item| match item {
            WorkspaceItem::Group(id) => Some(*id),
            WorkspaceItem::Tab(_) => None,
        })
    }
}

/// A closed tab kept for the documented reopen semantics: reopening creates
/// a **new** tab (fresh [`TabId`]) that restores this session data.
#[derive(Clone, PartialEq, Debug)]
pub struct RecentlyClosed {
    /// The closed tab record ([`TabState::Closed`], session data intact).
    pub tab: Tab,
    /// The workspace the tab lived in when it was closed.
    pub workspace: WorkspaceId,
    /// Item index within that workspace at close time, if it was loose or
    /// its group's item index if grouped; used to restore placement when
    /// still valid (otherwise the reopened tab is appended).
    pub index: Option<usize>,
}

/// Maximum number of [`RecentlyClosed`] entries retained (oldest dropped).
pub const MAX_RECENTLY_CLOSED: usize = 50;

/// Typed errors from [`TabModel`] operations.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ModelError {
    /// No tab with this id is open.
    UnknownTab(TabId),
    /// No group with this id exists.
    UnknownGroup(GroupId),
    /// No workspace with this id exists.
    UnknownWorkspace(WorkspaceId),
    /// An ordering index was outside the documented `0..=len` range.
    IndexOutOfBounds {
        /// The rejected index.
        index: usize,
        /// The valid maximum (insertion position after removal).
        len: usize,
    },
    /// The tab is not a member of the given group.
    TabNotInGroup {
        /// The tab.
        tab: TabId,
        /// The group.
        group: GroupId,
    },
    /// The operation requires a loose tab, but this tab is in a group.
    TabIsGrouped(TabId),
    /// The tab is not placed in the given workspace.
    TabNotInWorkspace {
        /// The tab.
        tab: TabId,
        /// The workspace.
        workspace: WorkspaceId,
    },
    /// A move crosses workspaces where a same-workspace move is required
    /// (use [`TabModel::move_tab_to_workspace`] instead).
    WorkspaceMismatch {
        /// The workspace the tab is in.
        tab_workspace: WorkspaceId,
        /// The workspace of the target group.
        target_workspace: WorkspaceId,
    },
    /// The tab id is in the recently-closed list, not open.
    NotClosed(TabId),
    /// A state-machine transition was rejected (e.g. closing an already
    /// closed tab). See [`TransitionError`].
    Transition(TransitionError),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::UnknownTab(id) => write!(f, "unknown tab {}", id),
            ModelError::UnknownGroup(id) => write!(f, "unknown group {}", id),
            ModelError::UnknownWorkspace(id) => write!(f, "unknown workspace {}", id),
            ModelError::IndexOutOfBounds { index, len } => {
                write!(f, "index {} out of bounds (max {})", index, len)
            }
            ModelError::TabNotInGroup { tab, group } => {
                write!(f, "tab {} is not in group {}", tab, group)
            }
            ModelError::TabIsGrouped(id) => write!(f, "tab {} is in a group", id),
            ModelError::TabNotInWorkspace { tab, workspace } => {
                write!(f, "tab {} is not in workspace {}", tab, workspace)
            }
            ModelError::WorkspaceMismatch {
                tab_workspace,
                target_workspace,
            } => write!(
                f,
                "tab lives in workspace {} but target is in workspace {}",
                tab_workspace, target_workspace
            ),
            ModelError::NotClosed(id) => write!(f, "tab {} is not closed", id),
            ModelError::Transition(e) => write!(f, "invalid transition: {}", e),
        }
    }
}

impl std::error::Error for ModelError {}

/// Where a tab sits in the model's placement invariant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Placement {
    /// Loose tab at `item_index` in the workspace's `items`.
    Loose {
        workspace: WorkspaceId,
        item_index: usize,
    },
    /// Tab at `index` inside `group`.
    Grouped {
        workspace: WorkspaceId,
        group: GroupId,
        index: usize,
    },
}

impl Placement {
    fn workspace(self) -> WorkspaceId {
        match self {
            Placement::Loose { workspace, .. } | Placement::Grouped { workspace, .. } => workspace,
        }
    }
}

/// The live tab manager: holds all tabs, groups and workspaces, enforces
/// placement invariants, and offers stable, index-bounded ordering
/// operations (see the module docs for the ordering contract).
///
/// A `revision` counter increments on every successful mutation so the
/// session layer can implement save-on-change cheaply
/// ([`crate::session::SessionStore::save_if_changed`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabModel {
    pub(crate) tabs: BTreeMap<TabId, Tab>,
    pub(crate) groups: BTreeMap<GroupId, TabGroup>,
    pub(crate) workspaces: BTreeMap<WorkspaceId, Workspace>,
    pub(crate) recently_closed: Vec<RecentlyClosed>,
    pub(crate) next_tab_id: u64,
    pub(crate) next_group_id: u64,
    pub(crate) next_workspace_id: u64,
    pub(crate) revision: u64,
}

impl TabModel {
    /// An empty model (no workspaces; create one with
    /// [`TabModel::create_workspace`]).
    pub fn new() -> Self {
        TabModel {
            tabs: BTreeMap::new(),
            groups: BTreeMap::new(),
            workspaces: BTreeMap::new(),
            recently_closed: Vec::new(),
            next_tab_id: 1,
            next_group_id: 1,
            next_workspace_id: 1,
            revision: 0,
        }
    }

    /// Monotonic count of successful mutations (process-local bookkeeping;
    /// persisted with the session so save-on-change survives restarts).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    // ---- read accessors -------------------------------------------------

    /// Open tab by id.
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.get(&id)
    }

    /// Group by id.
    pub fn group(&self, id: GroupId) -> Option<&TabGroup> {
        self.groups.get(&id)
    }

    /// Workspace by id.
    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.get(&id)
    }

    /// All open tabs, in ascending id order.
    pub fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.values()
    }

    /// All groups, in ascending id order.
    pub fn groups(&self) -> impl Iterator<Item = &TabGroup> {
        self.groups.values()
    }

    /// All workspaces, in ascending id order.
    pub fn workspaces(&self) -> impl Iterator<Item = &Workspace> {
        self.workspaces.values()
    }

    /// Recently closed tabs, most recently closed last.
    pub fn recently_closed(&self) -> &[RecentlyClosed] {
        &self.recently_closed
    }

    /// All tab ids in a workspace in display order (loose tabs and, at each
    /// group's position, that group's members in their group order).
    pub fn workspace_tab_ids(&self, workspace: WorkspaceId) -> Vec<TabId> {
        let mut out = Vec::new();
        if let Some(ws) = self.workspaces.get(&workspace) {
            for item in &ws.items {
                match item {
                    WorkspaceItem::Tab(id) => out.push(*id),
                    WorkspaceItem::Group(gid) => {
                        if let Some(g) = self.groups.get(gid) {
                            out.extend(g.tab_ids.iter().copied());
                        }
                    }
                }
            }
        }
        out
    }

    // ---- placement bookkeeping ------------------------------------------

    fn placement_of(&self, tab: TabId) -> Result<Placement, ModelError> {
        if !self.tabs.contains_key(&tab) {
            return Err(ModelError::UnknownTab(tab));
        }
        for (ws_id, ws) in &self.workspaces {
            for (item_index, item) in ws.items.iter().enumerate() {
                match item {
                    WorkspaceItem::Tab(id) if *id == tab => {
                        return Ok(Placement::Loose {
                            workspace: *ws_id,
                            item_index,
                        });
                    }
                    WorkspaceItem::Group(gid) => {
                        if let Some(g) = self.groups.get(gid) {
                            if let Some(index) = g.tab_ids.iter().position(|t| *t == tab) {
                                return Ok(Placement::Grouped {
                                    workspace: *ws_id,
                                    group: *gid,
                                    index,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // Invariant violation (a tab exists but is not placed anywhere) —
        // only reachable if fields were mutated directly.
        Err(ModelError::UnknownTab(tab))
    }

    fn group_location(&self, group: GroupId) -> Result<(WorkspaceId, usize), ModelError> {
        if !self.groups.contains_key(&group) {
            return Err(ModelError::UnknownGroup(group));
        }
        for (ws_id, ws) in &self.workspaces {
            if let Some(pos) = ws
                .items
                .iter()
                .position(|i| *i == WorkspaceItem::Group(group))
            {
                return Ok((*ws_id, pos));
            }
        }
        Err(ModelError::UnknownGroup(group))
    }

    fn check_index(index: usize, max: usize) -> Result<(), ModelError> {
        if index > max {
            Err(ModelError::IndexOutOfBounds { index, len: max })
        } else {
            Ok(())
        }
    }

    fn detach(&mut self, placement: Placement) {
        match placement {
            Placement::Loose {
                workspace,
                item_index,
            } => {
                if let Some(ws) = self.workspaces.get_mut(&workspace) {
                    ws.items.remove(item_index);
                }
            }
            Placement::Grouped { group, index, .. } => {
                if let Some(g) = self.groups.get_mut(&group) {
                    g.tab_ids.remove(index);
                }
            }
        }
    }

    // ---- creation -------------------------------------------------------

    /// Create an empty workspace and return its id.
    pub fn create_workspace(&mut self, name: &str) -> WorkspaceId {
        let id = WorkspaceId(self.next_workspace_id);
        self.next_workspace_id += 1;
        self.workspaces.insert(
            id,
            Workspace {
                id,
                name: name.to_string(),
                items: Vec::new(),
                active_tab: None,
            },
        );
        self.touch();
        id
    }

    /// Create a tab ([`TabState::Loading`]) and append it as a loose item in
    /// `workspace`.
    pub fn create_tab(
        &mut self,
        workspace: WorkspaceId,
        url: &str,
        title: &str,
        now: TimestampMs,
    ) -> Result<TabId, ModelError> {
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?
            .items
            .len();
        self.create_tab_at(workspace, url, title, now, len)
    }

    /// Create a tab and insert it as a loose item at `index` in `workspace`
    /// (ordering contract: `index` is an insertion position, `0..=items.len()`).
    pub fn create_tab_at(
        &mut self,
        workspace: WorkspaceId,
        url: &str,
        title: &str,
        now: TimestampMs,
        index: usize,
    ) -> Result<TabId, ModelError> {
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?
            .items
            .len();
        Self::check_index(index, len)?;
        let id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        self.tabs.insert(id, Tab::new(id, url, title, now));
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .insert(index, WorkspaceItem::Tab(id));
        self.touch();
        Ok(id)
    }

    /// Create an empty group and append it to `workspace`'s items.
    pub fn create_group(
        &mut self,
        workspace: WorkspaceId,
        name: &str,
        color: GroupColor,
    ) -> Result<GroupId, ModelError> {
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?
            .items
            .len();
        self.create_group_at(workspace, name, color, len)
    }

    /// Create an empty group and insert it at `index` in `workspace`'s items.
    pub fn create_group_at(
        &mut self,
        workspace: WorkspaceId,
        name: &str,
        color: GroupColor,
        index: usize,
    ) -> Result<GroupId, ModelError> {
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?
            .items
            .len();
        Self::check_index(index, len)?;
        let id = GroupId(self.next_group_id);
        self.next_group_id += 1;
        self.groups.insert(
            id,
            TabGroup {
                id,
                name: name.to_string(),
                color,
                tab_ids: Vec::new(),
                collapsed: false,
            },
        );
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .insert(index, WorkspaceItem::Group(id));
        self.touch();
        Ok(id)
    }

    // ---- simple property updates ----------------------------------------

    /// Rename a workspace.
    pub fn rename_workspace(
        &mut self,
        workspace: WorkspaceId,
        name: &str,
    ) -> Result<(), ModelError> {
        let ws = self
            .workspaces
            .get_mut(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?;
        ws.name = name.to_string();
        self.touch();
        Ok(())
    }

    /// Rename a group.
    pub fn rename_group(&mut self, group: GroupId, name: &str) -> Result<(), ModelError> {
        let g = self
            .groups
            .get_mut(&group)
            .ok_or(ModelError::UnknownGroup(group))?;
        g.name = name.to_string();
        self.touch();
        Ok(())
    }

    /// Change a group's colour.
    pub fn set_group_color(&mut self, group: GroupId, color: GroupColor) -> Result<(), ModelError> {
        let g = self
            .groups
            .get_mut(&group)
            .ok_or(ModelError::UnknownGroup(group))?;
        g.color = color;
        self.touch();
        Ok(())
    }

    /// Collapse or expand a group (UI rendering is **Planned**).
    pub fn set_group_collapsed(
        &mut self,
        group: GroupId,
        collapsed: bool,
    ) -> Result<(), ModelError> {
        let g = self
            .groups
            .get_mut(&group)
            .ok_or(ModelError::UnknownGroup(group))?;
        g.collapsed = collapsed;
        self.touch();
        Ok(())
    }

    /// Set a tab's title (session data).
    pub fn set_tab_title(&mut self, tab: TabId, title: &str) -> Result<(), ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        t.title = title.to_string();
        self.touch();
        Ok(())
    }

    /// Set a tab's URL (session data).
    pub fn set_tab_url(&mut self, tab: TabId, url: &str) -> Result<(), ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        t.url = url.to_string();
        self.touch();
        Ok(())
    }

    /// Set a tab's provisional scroll restore point.
    pub fn set_tab_scroll(
        &mut self,
        tab: TabId,
        scroll: Option<ScrollPosition>,
    ) -> Result<(), ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        t.scroll = scroll;
        self.touch();
        Ok(())
    }

    /// Record user activity on a tab (updates `last_active_at` only).
    pub fn touch_tab(&mut self, tab: TabId, now: TimestampMs) -> Result<(), ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        t.last_active_at = now;
        self.touch();
        Ok(())
    }

    /// Set (or clear) a workspace's active tab. The tab must be placed in
    /// that workspace (loose or in one of its groups).
    pub fn set_active_tab(
        &mut self,
        workspace: WorkspaceId,
        tab: Option<TabId>,
    ) -> Result<(), ModelError> {
        if let Some(id) = tab {
            let placement = self.placement_of(id)?;
            if placement.workspace() != workspace {
                return Err(ModelError::TabNotInWorkspace { tab: id, workspace });
            }
        }
        let ws = self
            .workspaces
            .get_mut(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?;
        ws.active_tab = tab;
        self.touch();
        Ok(())
    }

    // ---- ordering: moves (see the module docs for the index contract) ----

    /// Reorder a tab inside *its own* group (`to_index`: insertion position
    /// after removal, `0..=tab_ids.len()-1`). A tab that is loose or in a
    /// different group returns [`ModelError::TabNotInGroup`] (use
    /// [`TabModel::move_tab_to_group`] to change groups).
    pub fn move_tab_within_group(
        &mut self,
        group: GroupId,
        tab: TabId,
        to_index: usize,
    ) -> Result<(), ModelError> {
        match self.placement_of(tab)? {
            Placement::Grouped { group: g, .. } if g == group => {}
            _ => return Err(ModelError::TabNotInGroup { tab, group }),
        }
        self.move_tab_to_group(tab, group, to_index)
    }

    /// Move a tab into `to_group` at `to_index` — from a loose position or
    /// from another group (cross-group move). The tab and the group must be
    /// in the same workspace (use [`TabModel::move_tab_to_workspace`]
    /// otherwise).
    pub fn move_tab_to_group(
        &mut self,
        tab: TabId,
        to_group: GroupId,
        to_index: usize,
    ) -> Result<(), ModelError> {
        let (target_ws, _) = self.group_location(to_group)?;
        let placement = self.placement_of(tab)?;
        if placement.workspace() != target_ws {
            return Err(ModelError::WorkspaceMismatch {
                tab_workspace: placement.workspace(),
                target_workspace: target_ws,
            });
        }
        // Bounds check against the target list *after* removing the tab.
        let target_len = self.groups.get(&to_group).unwrap().tab_ids.len();
        let same_group = match placement {
            Placement::Grouped { group, .. } => group == to_group,
            Placement::Loose { .. } => false,
        };
        let len_after = if same_group {
            target_len - 1
        } else {
            target_len
        };
        Self::check_index(to_index, len_after)?;
        // Bounds check for removal side is implied by placement_of.
        self.detach(placement);
        self.groups
            .get_mut(&to_group)
            .unwrap()
            .tab_ids
            .insert(to_index, tab);
        self.touch();
        Ok(())
    }

    /// Reorder a *loose* tab within its workspace's items (`to_index`:
    /// insertion position after removal). Grouped tabs return
    /// [`ModelError::TabIsGrouped`].
    pub fn move_tab_in_workspace(&mut self, tab: TabId, to_index: usize) -> Result<(), ModelError> {
        let placement = self.placement_of(tab)?;
        let workspace = match placement {
            Placement::Loose { workspace, .. } => workspace,
            Placement::Grouped { .. } => return Err(ModelError::TabIsGrouped(tab)),
        };
        let items_len = self.workspaces.get(&workspace).unwrap().items.len();
        Self::check_index(to_index, items_len - 1)?;
        self.detach(placement);
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .insert(to_index, WorkspaceItem::Tab(tab));
        self.touch();
        Ok(())
    }

    /// Reorder a group within its workspace's items.
    pub fn move_group_in_workspace(
        &mut self,
        group: GroupId,
        to_index: usize,
    ) -> Result<(), ModelError> {
        let (workspace, from_index) = self.group_location(group)?;
        let items = &mut self.workspaces.get_mut(&workspace).unwrap().items;
        items.remove(from_index);
        let len_after = items.len();
        if to_index > len_after {
            items.insert(from_index, WorkspaceItem::Group(group)); // restore
            return Err(ModelError::IndexOutOfBounds {
                index: to_index,
                len: len_after,
            });
        }
        items.insert(to_index, WorkspaceItem::Group(group));
        self.touch();
        Ok(())
    }

    /// Move a tab to another workspace as a loose item at `to_index`
    /// (insertion position in the target workspace's items). The tab leaves
    /// its group (if any); if it was the old workspace's active tab, that
    /// workspace's active tab is cleared.
    pub fn move_tab_to_workspace(
        &mut self,
        tab: TabId,
        to_workspace: WorkspaceId,
        to_index: usize,
    ) -> Result<(), ModelError> {
        let target_len = self
            .workspaces
            .get(&to_workspace)
            .ok_or(ModelError::UnknownWorkspace(to_workspace))?
            .items
            .len();
        let placement = self.placement_of(tab)?;
        Self::check_index(to_index, target_len)?;
        let from_workspace = placement.workspace();
        self.detach(placement);
        if from_workspace != to_workspace {
            if let Some(ws) = self.workspaces.get_mut(&from_workspace) {
                if ws.active_tab == Some(tab) {
                    ws.active_tab = None;
                }
            }
        }
        self.workspaces
            .get_mut(&to_workspace)
            .unwrap()
            .items
            .insert(to_index, WorkspaceItem::Tab(tab));
        self.touch();
        Ok(())
    }

    // ---- removal --------------------------------------------------------

    /// Delete a group. Its member tabs are **not** closed: they become loose
    /// items at the group's position, in their group order.
    pub fn remove_group(&mut self, group: GroupId) -> Result<(), ModelError> {
        let (workspace, item_index) = self.group_location(group)?;
        let g = self.groups.remove(&group).unwrap();
        let items = &mut self.workspaces.get_mut(&workspace).unwrap().items;
        items.remove(item_index);
        for (offset, tab) in g.tab_ids.iter().enumerate() {
            items.insert(item_index + offset, WorkspaceItem::Tab(*tab));
        }
        self.touch();
        Ok(())
    }

    /// Delete a workspace together with every group and tab it contains.
    /// Returns the number of tabs removed. Ids are never reused. Tabs that
    /// were closed from this workspace are dropped from `recently_closed` so
    /// no stale reopen target survives, and any surviving workspace whose
    /// active tab pointed at a removed tab has that pointer cleared.
    pub fn delete_workspace(&mut self, workspace: WorkspaceId) -> Result<usize, ModelError> {
        let ws = self
            .workspaces
            .remove(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?;
        let mut removed = Vec::new();
        for item in &ws.items {
            match item {
                WorkspaceItem::Tab(id) => removed.push(*id),
                WorkspaceItem::Group(gid) => {
                    if let Some(group) = self.groups.remove(gid) {
                        removed.extend(group.tab_ids.iter().copied());
                    }
                }
            }
        }
        removed.sort();
        removed.dedup();
        for id in &removed {
            self.tabs.remove(id);
        }
        self.recently_closed
            .retain(|r| r.workspace != workspace && !removed.contains(&r.tab.id));
        for w in self.workspaces.values_mut() {
            if let Some(active) = w.active_tab {
                if removed.contains(&active) {
                    w.active_tab = None;
                }
            }
        }
        self.touch();
        Ok(removed.len())
    }

    // ---- close / reopen -------------------------------------------------

    /// Close a tab: it leaves its placement, takes the documented
    /// [`RecentlyClosed`] record (for [`TabModel::reopen_tab`]) and enters
    /// the terminal [`TabState::Closed`]. Closing deliberately does not
    /// touch timestamps. Closing an already closed id returns
    /// [`ModelError::Transition`] with [`TransitionError::ClosedIsTerminal`].
    pub fn close_tab(&mut self, tab: TabId) -> Result<(), ModelError> {
        if self.recently_closed.iter().any(|r| r.tab.id == tab) {
            return Err(ModelError::Transition(TransitionError::ClosedIsTerminal));
        }
        let placement = self.placement_of(tab)?;
        let mut record = self.tabs.remove(&tab).unwrap();
        suspend::close(&mut record).map_err(ModelError::Transition)?;
        // Record the workspace *item* index (the group's item index when the
        // tab was grouped) so reopen can restore a sensible position.
        let item_index = match placement {
            Placement::Loose { item_index, .. } => Some(item_index),
            Placement::Grouped { group, .. } => self.group_location(group).map(|(_, i)| i).ok(),
        };
        self.detach(placement);
        if let Some(ws) = self.workspaces.get_mut(&placement.workspace()) {
            if ws.active_tab == Some(tab) {
                ws.active_tab = None;
            }
        }
        self.recently_closed.push(RecentlyClosed {
            tab: record,
            workspace: placement.workspace(),
            index: item_index,
        });
        while self.recently_closed.len() > MAX_RECENTLY_CLOSED {
            self.recently_closed.remove(0);
        }
        self.touch();
        Ok(())
    }

    /// Reopen a closed tab per the documented semantics: **a new tab** with
    /// a fresh [`TabId`] in the [`TabState::Loading`] state, restoring the
    /// closed tab's session data (URL/title/scroll/favicon). Placement is
    /// restored at the recorded index when still valid, otherwise appended.
    /// The closed record is consumed.
    pub fn reopen_tab(&mut self, closed: TabId, now: TimestampMs) -> Result<TabId, ModelError> {
        let pos = self
            .recently_closed
            .iter()
            .position(|r| r.tab.id == closed)
            .ok_or(ModelError::NotClosed(closed))?;
        let entry = self.recently_closed.remove(pos);
        let workspace = entry.workspace;
        let len = self
            .workspaces
            .get(&workspace)
            .ok_or(ModelError::UnknownWorkspace(workspace))?
            .items
            .len();
        let index = entry.index.unwrap_or(len).min(len);
        let id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        let mut tab = Tab::new(id, &entry.tab.url, &entry.tab.title, now);
        tab.scroll = entry.tab.scroll;
        tab.favicon = entry.tab.favicon.clone();
        self.tabs.insert(id, tab);
        self.workspaces
            .get_mut(&workspace)
            .unwrap()
            .items
            .insert(index, WorkspaceItem::Tab(id));
        self.touch();
        Ok(id)
    }

    // ---- state-machine delegation (see crate::suspend) -------------------

    /// [`crate::suspend`] `FinishLoad`: [`TabState::Loading`] →
    /// [`TabState::Active`].
    pub fn finish_load_tab(
        &mut self,
        tab: TabId,
        now: TimestampMs,
    ) -> Result<TabState, ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        let state = suspend::finish_load(t, now).map_err(ModelError::Transition)?;
        self.touch();
        Ok(state)
    }

    /// [`crate::suspend`] `Suspend`: [`TabState::Active`] or
    /// [`TabState::Loading`] → [`TabState::Suspended`] (session data is kept
    /// in the tab record; persisting it through `gudea-storage` is
    /// [`suspend::suspend_tab_persisting`]).
    pub fn suspend_tab(
        &mut self,
        tab: TabId,
        reason: SuspendReason,
        now: TimestampMs,
    ) -> Result<TabState, ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        let state = suspend::suspend(t, reason, now).map_err(ModelError::Transition)?;
        self.touch();
        Ok(state)
    }

    /// [`crate::suspend`] `Access`: [`TabState::Suspended`] →
    /// [`TabState::Active`] (updates `last_active_at`).
    pub fn wake_tab(&mut self, tab: TabId, now: TimestampMs) -> Result<TabState, ModelError> {
        let t = self.tabs.get_mut(&tab).ok_or(ModelError::UnknownTab(tab))?;
        let state = suspend::wake(t, now).map_err(ModelError::Transition)?;
        self.touch();
        Ok(state)
    }

    /// Apply the suspension policy to every open tab: each eligible tab is
    /// suspended with the reason the policy produced. Returns the applied
    /// `(tab, reason)` pairs. Eligibility is policy (data); legality is the
    /// state machine (see [`crate::suspend`] docs).
    pub fn suspend_eligible(
        &mut self,
        policy: &SuspensionPolicy,
        now: TimestampMs,
        hint: Option<&MemoryHint>,
    ) -> Vec<(TabId, SuspendReason)> {
        let mut applied = Vec::new();
        let eligible: Vec<(TabId, SuspendReason)> = self
            .tabs
            .values()
            .filter_map(|t| {
                suspend::should_suspend(policy, t, now, hint).map(|reason| (t.id, reason))
            })
            .collect();
        for (id, reason) in eligible {
            if let Some(t) = self.tabs.get_mut(&id) {
                if suspend::suspend(t, reason.clone(), now).is_ok() {
                    applied.push((id, reason));
                }
            }
        }
        if !applied.is_empty() {
            self.touch();
        }
        applied
    }
}
