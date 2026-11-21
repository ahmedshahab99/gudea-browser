//! Bookmark tree: folders, bookmarks, moves with cycle rejection.
//!
//! **Status: Implemented and tested.**
//!
//! Backed by any [`KvStore`] (durable log or memory-only for private mode).
//! Each node is stored under `b/{id_be}`. A node is either a **folder** or a
//! **bookmark** (with URL); both carry `id`, `parent`, `title`, `created_ms`
//! and a sibling `position`.
//!
//! # Ordering and moves
//!
//! * Siblings are ordered by `position` (ties broken by id), and `position`
//!   is assigned as `max(sibling positions) + 1` when a node is created or
//!   re-parented — i.e. moved nodes append to the end of the new parent's
//!   child list. Ordering is stable across reopen because it is persisted.
//! * `move_node` moves an entire subtree (children follow their parent) and
//!   **rejects cycles**: moving a node into itself or into any of its own
//!   descendants is an error, as is moving/deleting the root.
//! * `delete` removes an entire subtree. The root cannot be deleted.
//! * Querying is a **case-insensitive substring** match on the title in
//!   flatten (depth-first, sibling) order.

use std::io;
use std::path::Path;

use crate::codec::{Dec, enc_str, enc_u64};
use crate::kv::{KvEngine, KvStore};
use crate::memory::MemoryKv;

const PREFIX: &[u8] = b"b/";
const KIND_FOLDER: u8 = 0;
const KIND_BOOKMARK: u8 = 1;

/// What a tree node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A folder: may contain children.
    Folder,
    /// A bookmark leaf: carries a URL.
    Bookmark,
}

/// One node of the bookmark tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Stable per-store id.
    pub id: u64,
    /// Parent folder id; `None` only for the root.
    pub parent: Option<u64>,
    /// Display title.
    pub title: String,
    /// Creation time, Unix epoch milliseconds (0 for the built-in root).
    pub created_ms: u64,
    /// Folder or bookmark.
    pub kind: NodeKind,
    /// Bookmark URL; empty for folders.
    pub url: String,
    /// Order among siblings (lower first).
    pub position: u64,
}

/// Bookmark tree over any [`KvStore`] engine.
pub struct Bookmarks<S: KvStore> {
    store: S,
    root_id: u64,
    next_id: u64,
}

impl<S: KvStore> Bookmarks<S> {
    /// Wrap an existing engine. Creates a root folder titled
    /// `"Bookmarks Bar"` (id 1) if the engine has no bookmarks yet.
    pub fn new(mut store: S) -> io::Result<Self> {
        let mut next_id = 1u64;
        let mut root_id = None;
        for key in store.keys_with_prefix(PREFIX) {
            if let Some(id) = parse_id(&key) {
                next_id = next_id.max(id.saturating_add(1));
                if let Some(node) = store.get(&key).and_then(|v| decode_node(id, &v)) {
                    if node.parent.is_none() {
                        root_id = Some(id);
                    }
                }
            }
        }
        let root_id = match root_id {
            Some(id) => id,
            None => {
                let root = Node {
                    id: 1,
                    parent: None,
                    title: "Bookmarks Bar".to_string(),
                    created_ms: 0,
                    kind: NodeKind::Folder,
                    url: String::new(),
                    position: 0,
                };
                store.put(&id_key(1), &encode_node(&root))?;
                next_id = next_id.max(2);
                1
            }
        };
        Ok(Bookmarks {
            store,
            root_id,
            next_id,
        })
    }

    /// Id of the root folder.
    pub fn root_id(&self) -> u64 {
        self.root_id
    }

    /// Look up one node.
    pub fn get(&self, id: u64) -> Option<Node> {
        let v = self.store.get(&id_key(id))?;
        decode_node(id, &v)
    }

    /// Number of nodes including the root.
    pub fn count(&self) -> usize {
        self.store.keys_with_prefix(PREFIX).len()
    }

    /// Add a folder under `parent`; returns the new id.
    pub fn add_folder(&mut self, parent: u64, title: &str, created_ms: u64) -> io::Result<u64> {
        self.add(parent, NodeKind::Folder, title, "", created_ms)
    }

    /// Add a bookmark under `parent`; returns the new id.
    pub fn add_bookmark(
        &mut self,
        parent: u64,
        title: &str,
        url: &str,
        created_ms: u64,
    ) -> io::Result<u64> {
        self.add(parent, NodeKind::Bookmark, title, url, created_ms)
    }

    fn add(
        &mut self,
        parent: u64,
        kind: NodeKind,
        title: &str,
        url: &str,
        created_ms: u64,
    ) -> io::Result<u64> {
        self.require_folder(parent)?;
        let id = self.next_id;
        self.next_id += 1;
        let node = Node {
            id,
            parent: Some(parent),
            title: title.to_string(),
            created_ms,
            kind,
            url: url.to_string(),
            position: self.next_position(parent),
        };
        self.store.put(&id_key(id), &encode_node(&node))?;
        Ok(id)
    }

    /// Move `id` (with its whole subtree) under `new_parent`.
    ///
    /// Rejects: unknown nodes, non-folder targets, moving the root, moving a
    /// node into itself, and moving a node into one of its own descendants
    /// (which would create a cycle). The moved node is appended to the end of
    /// the new parent's child list.
    pub fn move_node(&mut self, id: u64, new_parent: u64) -> io::Result<()> {
        if id == self.root_id {
            return Err(invalid("cannot move the root folder"));
        }
        let mut node = self
            .get(id)
            .ok_or_else(|| invalid("node does not exist"))?;
        self.require_folder(new_parent)?;
        if new_parent == id {
            return Err(invalid("move would create a cycle"));
        }
        // Walk up from the target parent; hitting `id` means the target is
        // inside the moved subtree — a cycle.
        let mut cursor = Some(new_parent);
        while let Some(cur) = cursor {
            if cur == id {
                return Err(invalid("move would create a cycle"));
            }
            cursor = self.get(cur).and_then(|n| n.parent);
        }
        node.parent = Some(new_parent);
        node.position = self.next_position(new_parent);
        self.store.put(&id_key(id), &encode_node(&node))?;
        Ok(())
    }

    /// Rename a node (root included).
    pub fn rename(&mut self, id: u64, title: &str) -> io::Result<()> {
        let mut node = self
            .get(id)
            .ok_or_else(|| invalid("node does not exist"))?;
        node.title = title.to_string();
        self.store.put(&id_key(id), &encode_node(&node))?;
        Ok(())
    }

    /// Delete `id` and its entire subtree. The root cannot be deleted.
    pub fn delete(&mut self, id: u64) -> io::Result<()> {
        if id == self.root_id {
            return Err(invalid("cannot delete the root folder"));
        }
        if self.get(id).is_none() {
            return Err(invalid("node does not exist"));
        }
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            for child in self.children(cur) {
                stack.push(child.id);
            }
            self.store.delete(&id_key(cur))?;
        }
        Ok(())
    }

    /// Direct children of `parent`, in stable sibling order.
    pub fn children(&self, parent: u64) -> Vec<Node> {
        let mut out: Vec<Node> = self
            .store
            .keys_with_prefix(PREFIX)
            .iter()
            .filter_map(|k| {
                let id = parse_id(k)?;
                let node = self.store.get(k).and_then(|v| decode_node(id, &v))?;
                (node.parent == Some(parent)).then_some(node)
            })
            .collect();
        out.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// Every node except the root, in depth-first pre-order (siblings in
    /// stable order).
    pub fn flatten(&self) -> Vec<Node> {
        let mut out = Vec::new();
        let mut stack: Vec<Node> = self.children(self.root_id);
        stack.reverse();
        while let Some(node) = stack.pop() {
            let mut kids = self.children(node.id);
            kids.reverse();
            stack.extend(kids);
            out.push(node);
        }
        out
    }

    /// Case-insensitive substring match on the title, in flatten order.
    pub fn query_by_title(&self, needle: &str) -> Vec<Node> {
        let needle = needle.to_lowercase();
        self.flatten()
            .into_iter()
            .filter(|n| n.title.to_lowercase().contains(&needle))
            .collect()
    }

    /// Make all tree edits durable (see [`KvStore::flush`]).
    pub fn flush(&mut self) -> io::Result<()> {
        self.store.flush()
    }

    /// Consume the store, returning the underlying engine.
    pub fn into_store(self) -> S {
        self.store
    }

    fn require_folder(&self, id: u64) -> io::Result<()> {
        match self.get(id) {
            None => Err(invalid("parent does not exist")),
            Some(n) if n.kind != NodeKind::Folder => {
                Err(invalid("parent is a bookmark, not a folder"))
            }
            Some(_) => Ok(()),
        }
    }

    fn next_position(&self, parent: u64) -> u64 {
        self.children(parent)
            .iter()
            .map(|n| n.position)
            .max()
            .map_or(0, |p| p.saturating_add(1))
    }
}

impl Bookmarks<KvEngine> {
    /// Durable bookmark tree backed by the log file at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Bookmarks::new(KvEngine::open(path)?)
    }
}

impl Bookmarks<MemoryKv> {
    /// Private-mode tree: memory only, never touches the disk.
    pub fn private() -> io::Result<Self> {
        Bookmarks::new(MemoryKv::new())
    }
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_string())
}

fn id_key(id: u64) -> Vec<u8> {
    let mut key = PREFIX.to_vec();
    key.extend_from_slice(&id.to_be_bytes());
    key
}

fn parse_id(key: &[u8]) -> Option<u64> {
    if key.len() != PREFIX.len() + 8 {
        return None;
    }
    Some(u64::from_be_bytes(key[PREFIX.len()..].try_into().ok()?))
}

fn encode_node(n: &Node) -> Vec<u8> {
    let mut v = Vec::new();
    match n.parent {
        None => v.push(0),
        Some(p) => {
            v.push(1);
            enc_u64(&mut v, p);
        }
    }
    enc_str(&mut v, &n.title);
    enc_u64(&mut v, n.created_ms);
    v.push(if n.kind == NodeKind::Folder {
        KIND_FOLDER
    } else {
        KIND_BOOKMARK
    });
    enc_str(&mut v, &n.url);
    enc_u64(&mut v, n.position);
    v
}

fn decode_node(id: u64, value: &[u8]) -> Option<Node> {
    let mut d = Dec::new(value);
    let parent = match d.u8()? {
        0 => None,
        1 => Some(d.u64()?),
        _ => return None,
    };
    let title = d.str()?;
    let created_ms = d.u64()?;
    let kind = match d.u8()? {
        KIND_FOLDER => NodeKind::Folder,
        KIND_BOOKMARK => NodeKind::Bookmark,
        _ => return None,
    };
    let url = d.str()?;
    let position = d.u64()?;
    Some(Node {
        id,
        parent,
        title,
        created_ms,
        kind,
        url,
        position,
    })
}
