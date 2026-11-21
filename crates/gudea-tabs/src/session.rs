//! Session persistence: save and restore the whole tab model (tabs, groups,
//! workspaces, ordering, active-tab ids, recently-closed) through
//! `gudea-storage`'s [`KvEngine`], with save-on-change semantics and a
//! crash-safe commit protocol.
//!
//! **Status: Implemented and tested.**
//!
//! # Key layout (session namespace)
//!
//! ```text
//! session/dirty               dirty flag (crate::recovery)
//! session/pointer             u64 LE: the committed generation
//! session/g/<gen>/meta        format version, id counters, revision
//! session/g/<gen>/tab/<id>    one open tab
//! session/g/<gen>/group/<id>  one group (member order included)
//! session/g/<gen>/ws/<id>     one workspace (item order + active tab)
//! session/g/<gen>/closed/<i>  one recently-closed record (reopen source)
//! ```
//!
//! `<gen>`, `<id>` and `<i>` are decimal ASCII. A per-tab suspended-session
//! record lives under `session/suspended/<id>` (owned by [`crate::suspend`]).
//!
//! # Save-on-change semantics (documented)
//!
//! The embedder calls [`SessionStore::save`] after every model mutation
//! (that *is* save-on-change). [`TabModel::revision`] changes on every
//! mutation, so [`SessionStore::save_if_changed`] is a cheap "save only if
//! something changed" entry point. Nothing is written implicitly by the
//! model itself; a mutation that is never saved is lost on a crash (and
//! only that), which is exactly what the dirty flag reports.
//!
//! # Commit protocol (why tabs are never lost)
//!
//! [`SessionStore::save`] writes each snapshot to a fresh **generation** of
//! keys and only then updates the single `session/pointer` record — the
//! atomic commit point (per-record atomicity of the KV log). A crash
//! mid-save leaves the pointer on the previous generation, so load restores
//! the **last committed snapshot**, never a half-written one. Leftover keys
//! from a crashed generation are deleted before that generation number is
//! reused. A crash *after* the pointer write has the whole new snapshot
//! (every record was written first). See [`crate::recovery`] for the
//! dirty-flag half of the protocol.
//!
//! # Durability
//!
//! `save` finishes with [`KvStore::flush`], so after it returns `Ok` the
//! snapshot is durable insofar as the OS honours `fsync` (same contract as
//! [`gudea_storage::kv`]).

use std::fmt;
use std::io;
use std::path::Path;

use gudea_storage::{KvEngine, KvStore};

use crate::model::{
    GroupColor, GroupId, RecentlyClosed, ScrollPosition, Tab, TabGroup, TabId, TabModel, TabState,
    Workspace, WorkspaceId, WorkspaceItem,
};
use crate::recovery;
use crate::suspend::{enc_str, enc_u32, enc_u64, Dec};

/// Format version of the encoded snapshot records.
pub const FORMAT_VERSION: u32 = 1;

const POINTER_KEY: &[u8] = b"session/pointer";
const GEN_PREFIX: &[u8] = b"session/g/";

/// Typed session errors.
#[derive(Debug)]
pub enum SessionError {
    /// The underlying store failed.
    Io(io::Error),
    /// A stored record was structurally invalid (never a panic; the load is
    /// rejected as a whole).
    Corrupt(String),
    /// The snapshot was written by a newer/unknown format version.
    UnsupportedVersion(u32),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "storage error: {}", e),
            SessionError::Corrupt(why) => write!(f, "corrupt session: {}", why),
            SessionError::UnsupportedVersion(v) => write!(f, "unsupported session version {}", v),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> Self {
        SessionError::Io(e)
    }
}

/// A loaded session: the complete model plus crash-detection metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The restored model (ordering, groups, workspaces, active tabs,
    /// recently-closed — everything, in the last saved state).
    pub model: TabModel,
    /// `true` when this session was loaded while the dirty flag was set,
    /// i.e. the previous process ended without a clean shutdown
    /// ([`SessionStore::shutdown_clean`]).
    pub unclean_shutdown: bool,
}

/// Session store over any [`KvStore`] engine (durable [`KvEngine`], or
/// [`gudea_storage::MemoryKv`] for private sessions that must not persist).
pub struct SessionStore<S: KvStore> {
    store: S,
    committed_gen: u64,
    last_saved_revision: Option<u64>,
}

impl SessionStore<KvEngine> {
    /// Open (or create) a durable session store backed by a KV log at
    /// `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(SessionStore::new(KvEngine::open(path)?))
    }
}

impl<S: KvStore> SessionStore<S> {
    /// Wrap any engine (e.g. [`gudea_storage::MemoryKv`] for private
    /// sessions; see [`KvStore::is_private`]).
    pub fn new(store: S) -> Self {
        let committed_gen = match store.get(POINTER_KEY) {
            Some(bytes) if bytes.len() == 8 => {
                u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8]))
            }
            _ => 0,
        };
        SessionStore {
            store,
            committed_gen,
            last_saved_revision: None,
        }
    }

    /// The generation of the currently committed snapshot (0 = none yet).
    pub fn committed_generation(&self) -> u64 {
        self.committed_gen
    }

    /// `true` while the dirty flag is set (see [`crate::recovery`]).
    pub fn is_dirty(&self) -> bool {
        recovery::is_dirty(&self.store)
    }

    /// Borrow the underlying engine.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Mutably borrow the underlying engine (e.g. for [`KvEngine::compact`]).
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    /// Unwrap the underlying engine.
    pub fn into_store(self) -> S {
        self.store
    }

    /// Persist the whole model as a new committed generation
    /// (save-on-change entry point). See the module docs for the commit
    /// protocol and crash semantics.
    pub fn save(&mut self, model: &TabModel) -> Result<(), SessionError> {
        // 1. Dirty first: a mutation is in flight until clean shutdown.
        recovery::mark_dirty(&mut self.store)?;
        let gen = self.committed_gen + 1;
        // 2. Drop leftovers of a crashed attempt at this generation number.
        self.delete_keys(&generation_keys(&self.store, gen))?;
        // 3. Write the full snapshot.
        let meta = encode_meta(model);
        self.store.put(&entity_key(gen, "meta", 0), &meta)?;
        for tab in model.tabs() {
            self.store
                .put(&entity_key(gen, "tab", tab.id.as_u64()), &encode_tab(tab))?;
        }
        for group in model.groups() {
            self.store.put(
                &entity_key(gen, "group", group.id.as_u64()),
                &encode_group(group),
            )?;
        }
        for ws in model.workspaces() {
            self.store.put(
                &entity_key(gen, "ws", ws.id.as_u64()),
                &encode_workspace(ws),
            )?;
        }
        for (i, entry) in model.recently_closed().iter().enumerate() {
            self.store
                .put(&entity_key(gen, "closed", i as u64), &encode_closed(entry))?;
        }
        // 4. Commit point: one record, written after everything else.
        self.store.put(POINTER_KEY, &gen.to_le_bytes())?;
        self.store.flush()?;
        self.committed_gen = gen;
        // 5. Reclaim superseded generations (safe: the pointer moved on).
        let stale: Vec<Vec<u8>> = all_generation_keys(&self.store)
            .into_iter()
            .filter(|k| parse_gen(k) != Some(gen))
            .collect();
        self.delete_keys(&stale)?;
        self.store.flush()?;
        self.last_saved_revision = Some(model.revision());
        Ok(())
    }

    /// Save only when [`TabModel::revision`] changed since the last save.
    /// Returns `Ok(true)` when a save happened.
    pub fn save_if_changed(&mut self, model: &TabModel) -> Result<bool, SessionError> {
        if self.last_saved_revision == Some(model.revision()) {
            return Ok(false);
        }
        self.save(model)?;
        Ok(true)
    }

    /// Load the last committed snapshot.
    ///
    /// `Session::unclean_shutdown` is `true` when the dirty flag was set
    /// ([`crate::recovery`]): the previous process ended without
    /// [`SessionStore::shutdown_clean`]. The model is always the last
    /// *committed* state — tabs are never lost. Loading re-arms the dirty
    /// flag because the loaded session is live.
    pub fn load(&mut self) -> Result<Session, SessionError> {
        let status = recovery::detect(&self.store);
        let model = match self.store.get(POINTER_KEY) {
            None => TabModel::new(),
            Some(_) => self.load_generation(self.committed_gen)?,
        };
        self.last_saved_revision = Some(model.revision());
        recovery::mark_dirty(&mut self.store)?;
        Ok(Session {
            model,
            unclean_shutdown: status.unclean_shutdown,
        })
    }

    /// Clean shutdown: write the final snapshot, then clear the dirty flag
    /// and flush. Order matters — a crash between the two leaves the flag
    /// set, which is conservative and harmless.
    pub fn shutdown_clean(&mut self, model: &TabModel) -> Result<(), SessionError> {
        self.save(model)?;
        recovery::mark_clean_shutdown(&mut self.store)?;
        Ok(())
    }

    fn delete_keys(&mut self, keys: &[Vec<u8>]) -> Result<(), SessionError> {
        for key in keys {
            self.store.delete(key)?;
        }
        Ok(())
    }

    fn load_generation(&self, gen: u64) -> Result<TabModel, SessionError> {
        let meta_bytes = self
            .store
            .get(&entity_key(gen, "meta", 0))
            .ok_or_else(|| SessionError::Corrupt("missing meta record".into()))?;
        let meta = decode_meta(&meta_bytes)
            .ok_or_else(|| SessionError::Corrupt("malformed meta record".into()))?;
        if meta.version != FORMAT_VERSION {
            return Err(SessionError::UnsupportedVersion(meta.version));
        }

        let mut model = TabModel::new();
        let mut closed: Vec<(u64, RecentlyClosed)> = Vec::new();
        let prefix = gen_prefix(gen);
        for key in self.store.keys_with_prefix(&prefix) {
            let tail = &key[prefix.len()..];
            let (kind, id_str) = match tail.iter().position(|b| *b == b'/') {
                Some(pos) => (
                    std::str::from_utf8(&tail[..pos]).ok(),
                    std::str::from_utf8(&tail[pos + 1..]).ok(),
                ),
                None => (None, None),
            };
            let id: u64 = id_str
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| SessionError::Corrupt("malformed key".into()))?;
            let bytes = self.store.get(&key).unwrap_or_default();
            match kind {
                Some("meta") => {}
                Some("tab") => {
                    let t = decode_tab(&bytes)
                        .ok_or_else(|| SessionError::Corrupt("malformed tab record".into()))?;
                    model.tabs.insert(t.id, t);
                }
                Some("group") => {
                    let g = decode_group(&bytes)
                        .ok_or_else(|| SessionError::Corrupt("malformed group record".into()))?;
                    model.groups.insert(g.id, g);
                }
                Some("ws") => {
                    let w = decode_workspace(&bytes).ok_or_else(|| {
                        SessionError::Corrupt("malformed workspace record".into())
                    })?;
                    model.workspaces.insert(w.id, w);
                }
                Some("closed") => {
                    let r = decode_closed(&bytes)
                        .ok_or_else(|| SessionError::Corrupt("malformed closed record".into()))?;
                    closed.push((id, r));
                }
                _ => return Err(SessionError::Corrupt("unknown record kind".into())),
            }
        }
        closed.sort_by_key(|(i, _)| *i);
        if closed.len() as u64 != meta.closed_count {
            return Err(SessionError::Corrupt("closed record count mismatch".into()));
        }
        model.recently_closed = closed.into_iter().map(|(_, r)| r).collect();
        model.next_tab_id = meta.next_tab;
        model.next_group_id = meta.next_group;
        model.next_workspace_id = meta.next_workspace;
        model.revision = meta.revision;
        validate(&model).map_err(SessionError::Corrupt)?;
        Ok(model)
    }
}

// ---- keys -----------------------------------------------------------------

fn gen_prefix(gen: u64) -> Vec<u8> {
    let mut p = GEN_PREFIX.to_vec();
    p.extend_from_slice(gen.to_string().as_bytes());
    p.push(b'/');
    p
}

fn entity_key(gen: u64, kind: &str, id: u64) -> Vec<u8> {
    let mut k = gen_prefix(gen);
    k.extend_from_slice(kind.as_bytes());
    k.push(b'/');
    k.extend_from_slice(id.to_string().as_bytes());
    k
}

/// All keys belonging to one generation.
fn generation_keys<S: KvStore>(store: &S, gen: u64) -> Vec<Vec<u8>> {
    store.keys_with_prefix(&gen_prefix(gen))
}

/// All keys of every generation.
fn all_generation_keys<S: KvStore>(store: &S) -> Vec<Vec<u8>> {
    store.keys_with_prefix(GEN_PREFIX)
}

/// Generation number embedded in a `session/g/<gen>/...` key.
fn parse_gen(key: &[u8]) -> Option<u64> {
    let rest = key.strip_prefix(GEN_PREFIX)?;
    let end = rest.iter().position(|b| *b == b'/')?;
    std::str::from_utf8(&rest[..end]).ok()?.parse().ok()
}

// ---- record codecs --------------------------------------------------------

struct Meta {
    version: u32,
    next_tab: u64,
    next_group: u64,
    next_workspace: u64,
    revision: u64,
    closed_count: u64,
}

fn encode_meta(model: &TabModel) -> Vec<u8> {
    let mut out = Vec::new();
    enc_u32(&mut out, FORMAT_VERSION);
    enc_u64(&mut out, model.next_tab_id);
    enc_u64(&mut out, model.next_group_id);
    enc_u64(&mut out, model.next_workspace_id);
    enc_u64(&mut out, model.revision);
    enc_u64(&mut out, model.recently_closed.len() as u64);
    out
}

fn decode_meta(bytes: &[u8]) -> Option<Meta> {
    let mut d = Dec::new(bytes);
    let meta = Meta {
        version: d.u32()?,
        next_tab: d.u64()?,
        next_group: d.u64()?,
        next_workspace: d.u64()?,
        revision: d.u64()?,
        closed_count: d.u64()?,
    };
    if !d.done() {
        return None;
    }
    Some(meta)
}

fn state_tag(state: TabState) -> u8 {
    match state {
        TabState::Loading => 0,
        TabState::Active => 1,
        TabState::Suspended => 2,
        TabState::Closed => 3,
    }
}

fn state_from_tag(tag: u8) -> Option<TabState> {
    Some(match tag {
        0 => TabState::Loading,
        1 => TabState::Active,
        2 => TabState::Suspended,
        3 => TabState::Closed,
        _ => return None,
    })
}

fn enc_opt_str(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(s) => {
            out.push(1);
            enc_str(out, s);
        }
        None => out.push(0),
    }
}

fn enc_opt_scroll(out: &mut Vec<u8>, scroll: Option<ScrollPosition>) {
    match scroll {
        Some(s) => {
            out.push(1);
            enc_u64(out, s.x.to_bits());
            enc_u64(out, s.y.to_bits());
        }
        None => out.push(0),
    }
}

fn encode_tab(t: &Tab) -> Vec<u8> {
    let mut out = Vec::new();
    enc_u64(&mut out, t.id.as_u64());
    enc_str(&mut out, &t.url);
    enc_str(&mut out, &t.title);
    out.push(state_tag(t.state));
    enc_u64(&mut out, t.created_at);
    enc_u64(&mut out, t.last_active_at);
    enc_opt_scroll(&mut out, t.scroll);
    enc_opt_str(&mut out, t.favicon.as_deref());
    out
}

fn decode_tab(bytes: &[u8]) -> Option<Tab> {
    let mut d = Dec::new(bytes);
    let id = d.u64()?;
    let url = d.str()?;
    let title = d.str()?;
    let state = state_from_tag(d.u8()?)?;
    let created_at = d.u64()?;
    let last_active_at = d.u64()?;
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
    if !d.done() {
        return None;
    }
    Some(Tab {
        id: TabId(id),
        url,
        title,
        state,
        created_at,
        last_active_at,
        scroll,
        favicon,
    })
}

fn encode_group(g: &TabGroup) -> Vec<u8> {
    let mut out = Vec::new();
    enc_u64(&mut out, g.id.as_u64());
    enc_str(&mut out, &g.name);
    out.push(g.color.tag());
    out.push(u8::from(g.collapsed));
    enc_u32(&mut out, g.tab_ids.len() as u32);
    for t in &g.tab_ids {
        enc_u64(&mut out, t.as_u64());
    }
    out
}

fn decode_group(bytes: &[u8]) -> Option<TabGroup> {
    let mut d = Dec::new(bytes);
    let id = d.u64()?;
    let name = d.str()?;
    let color = GroupColor::from_tag(d.u8()?)?;
    let collapsed = match d.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let count = d.u32()? as usize;
    let mut tab_ids = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        tab_ids.push(TabId(d.u64()?));
    }
    if !d.done() {
        return None;
    }
    Some(TabGroup {
        id: GroupId(id),
        name,
        color,
        tab_ids,
        collapsed,
    })
}

fn encode_workspace(w: &Workspace) -> Vec<u8> {
    let mut out = Vec::new();
    enc_u64(&mut out, w.id.as_u64());
    enc_str(&mut out, &w.name);
    match w.active_tab {
        Some(t) => {
            out.push(1);
            enc_u64(&mut out, t.as_u64());
        }
        None => out.push(0),
    }
    enc_u32(&mut out, w.items.len() as u32);
    for item in &w.items {
        match item {
            WorkspaceItem::Tab(t) => {
                out.push(0);
                enc_u64(&mut out, t.as_u64());
            }
            WorkspaceItem::Group(g) => {
                out.push(1);
                enc_u64(&mut out, g.as_u64());
            }
        }
    }
    out
}

fn decode_workspace(bytes: &[u8]) -> Option<Workspace> {
    let mut d = Dec::new(bytes);
    let id = d.u64()?;
    let name = d.str()?;
    let active_tab = match d.u8()? {
        0 => None,
        1 => Some(TabId(d.u64()?)),
        _ => return None,
    };
    let count = d.u32()? as usize;
    let mut items = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let kind = d.u8()?;
        let id = d.u64()?;
        items.push(match kind {
            0 => WorkspaceItem::Tab(TabId(id)),
            1 => WorkspaceItem::Group(GroupId(id)),
            _ => return None,
        });
    }
    if !d.done() {
        return None;
    }
    Some(Workspace {
        id: WorkspaceId(id),
        name,
        items,
        active_tab,
    })
}

fn encode_closed(r: &RecentlyClosed) -> Vec<u8> {
    let mut out = Vec::new();
    let tab = encode_tab(&r.tab);
    enc_u32(&mut out, tab.len() as u32);
    out.extend_from_slice(&tab);
    enc_u64(&mut out, r.workspace.as_u64());
    match r.index {
        Some(i) => {
            out.push(1);
            enc_u64(&mut out, i as u64);
        }
        None => out.push(0),
    }
    out
}

fn decode_closed(bytes: &[u8]) -> Option<RecentlyClosed> {
    let mut d = Dec::new(bytes);
    let tab_len = d.u32()? as usize;
    let tab_end = d.pos.checked_add(tab_len)?;
    let tab_bytes = d.buf.get(d.pos..tab_end)?;
    d.pos = tab_end;
    let tab = decode_tab(tab_bytes)?;
    let workspace = WorkspaceId(d.u64()?);
    let index = match d.u8()? {
        0 => None,
        1 => Some(d.u64()? as usize),
        _ => return None,
    };
    if !d.done() {
        return None;
    }
    Some(RecentlyClosed {
        tab,
        workspace,
        index,
    })
}

// ---- structural validation -------------------------------------------------

/// Reject structurally inconsistent snapshots (dangling references,
/// duplicate placements, non-closed recently-closed records) instead of
/// loading a model that would violate [`TabModel`]'s invariants.
fn validate(model: &TabModel) -> Result<(), String> {
    use std::collections::BTreeMap as Map;
    let mut placed: Map<TabId, u32> = Map::new();
    let mut group_placed: Map<GroupId, u32> = Map::new();

    for group in model.groups.values() {
        for t in &group.tab_ids {
            if !model.tabs.contains_key(t) {
                return Err(format!("group {} references missing tab {}", group.id, t));
            }
            *placed.entry(*t).or_insert(0) += 1;
        }
    }
    for ws in model.workspaces.values() {
        let mut in_ws: Vec<TabId> = Vec::new();
        for item in &ws.items {
            match item {
                WorkspaceItem::Tab(t) => {
                    if !model.tabs.contains_key(t) {
                        return Err(format!("workspace {} references missing tab {}", ws.id, t));
                    }
                    *placed.entry(*t).or_insert(0) += 1;
                    in_ws.push(*t);
                }
                WorkspaceItem::Group(g) => match model.groups.get(g) {
                    None => {
                        return Err(format!(
                            "workspace {} references missing group {}",
                            ws.id, g
                        ))
                    }
                    Some(group) => {
                        *group_placed.entry(*g).or_insert(0) += 1;
                        in_ws.extend(group.tab_ids.iter().copied());
                    }
                },
            }
        }
        if let Some(active) = ws.active_tab {
            if !in_ws.contains(&active) {
                return Err(format!(
                    "workspace {} active tab {} is not in it",
                    ws.id, active
                ));
            }
        }
    }
    for (t, n) in &placed {
        if *n != 1 {
            return Err(format!("tab {} is placed {} times", t, n));
        }
    }
    if placed.len() != model.tabs.len() {
        return Err("a tab is not placed anywhere".into());
    }
    for (g, n) in &group_placed {
        if *n != 1 {
            return Err(format!("group {} is placed {} times", g, n));
        }
    }
    for r in &model.recently_closed {
        if r.tab.state != TabState::Closed {
            return Err(format!("recently-closed tab {} is not closed", r.tab.id));
        }
        if model.tabs.contains_key(&r.tab.id) {
            return Err(format!("closed tab {} is also open", r.tab.id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_storage::MemoryKv;

    fn sample_model() -> TabModel {
        let mut model = TabModel::new();
        let ws = model.create_workspace("Work");
        let g = model
            .create_group(ws, "Research", GroupColor::Blue)
            .unwrap();
        let t1 = model.create_tab(ws, "https://a.example/", "A", 10).unwrap();
        let t2 = model.create_tab(ws, "https://b.example/", "B", 20).unwrap();
        model.move_tab_to_group(t1, g, 0).unwrap();
        model.move_tab_to_group(t2, g, 1).unwrap();
        model.set_active_tab(ws, Some(t2)).unwrap();
        model.finish_load_tab(t1, 30).unwrap();
        model
    }

    #[test]
    fn crash_mid_save_keeps_last_committed_snapshot() {
        let mut store = SessionStore::new(MemoryKv::new());
        let model = sample_model();
        store.save(&model).unwrap();
        assert_eq!(store.committed_generation(), 1);

        // Simulate a crash *during* the next save: one half-written record
        // of generation 2 exists, the pointer was never updated.
        recovery::mark_dirty(store.store_mut()).unwrap();
        store
            .store_mut()
            .put(&entity_key(2, "tab", 999), &[0x00])
            .unwrap();

        // "Restart" over the same engine data.
        let mut store2 = SessionStore::new(store.into_store());
        let session = store2.load().unwrap();
        assert!(session.unclean_shutdown);
        // The half-written record must not appear; no saved tab is lost.
        assert!(session.model.tab(TabId(999)).is_none());
        assert_eq!(session.model.tabs().count(), 2);
        assert_eq!(session.model.workspaces().count(), 1);

        // The next save reuses generation 2 and removes the leftovers.
        store2.save(&session.model).unwrap();
        assert_eq!(store2.committed_generation(), 2);
        assert!(store2.store().get(&entity_key(2, "tab", 999)).is_none());
    }

    #[test]
    fn corrupt_record_is_a_typed_error_not_a_panic() {
        let mut store = SessionStore::new(MemoryKv::new());
        let model = sample_model();
        store.save(&model).unwrap();
        store
            .store_mut()
            .put(&entity_key(1, "tab", 1), &[0xFF, 0xFF])
            .unwrap();
        assert!(matches!(store.load(), Err(SessionError::Corrupt(_))));
    }

    #[test]
    fn unsupported_version_is_a_typed_error() {
        let mut store = SessionStore::new(MemoryKv::new());
        let model = sample_model();
        store.save(&model).unwrap();
        let mut bad = Vec::new();
        enc_u32(&mut bad, FORMAT_VERSION + 1);
        for _ in 0..5 {
            enc_u64(&mut bad, 0);
        }
        store
            .store_mut()
            .put(&entity_key(1, "meta", 0), &bad)
            .unwrap();
        assert!(matches!(
            store.load(),
            Err(SessionError::UnsupportedVersion(v)) if v == FORMAT_VERSION + 1
        ));
    }

    #[test]
    fn save_if_changed_writes_only_on_change() {
        let mut store = SessionStore::new(MemoryKv::new());
        let mut model = sample_model();
        assert!(store.save_if_changed(&model).unwrap());
        assert!(!store.save_if_changed(&model).unwrap());
        let ws = model.workspaces().next().unwrap().id;
        model.create_tab(ws, "https://c.example/", "C", 50).unwrap();
        assert!(store.save_if_changed(&model).unwrap());
    }
}
