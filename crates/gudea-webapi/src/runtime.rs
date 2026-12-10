//! The host runtime: an arena `Document`, captured console, deterministic
//! timers, an event registry, and a JavaScript interpreter wired together.

use crate::platform::{ParamsRef, UrlData};
use gudea_css::parse_selectors;
use gudea_dom::{
    DispatchError, Document, Event, EventInit, EventRegistry, ListenerId, ListenerOptions,
    NodeData, NodeId,
};
use gudea_javascript::interp::{call_raw, Interp};
use gudea_javascript::value::{find_property_raw, JsObject, NativeFn, ObjectKind, Property, Value};
use gudea_javascript::{parse_script, JsError, Span};
use gudea_network::fetch::{FetchError, FetchSession};
use gudea_security::Origin;
use gudea_storage::memory::MemoryKv;
use gudea_storage::webstorage::{StorageArea, WebStorage, WebStorageError};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Hidden data property used to associate an element JS object with its arena
/// id (the token is looked up in [`Host::element_tokens`]).
const NODE_TOKEN_KEY: &str = "\u{0}gudea_node";

/// Hidden data property associating a JS event object (or a per-listener event
/// snapshot) with the shared [`EventState`] it reads and mutates.
const EVENT_STATE_KEY: &str = "\u{0}gudea_event";

/// Hidden data property on the platform API objects (`URL`,
/// `URLSearchParams`, `Blob`) carrying the token that indexes their Rust state
/// in the corresponding [`Host`] map.
pub(crate) const PLATFORM_STATE_KEY: &str = "\u{0}gudea_platform";

/// Document URL used when a [`Runtime`] is created without an explicit URL.
/// Its origin (`http://localhost`) is also the fallback for malformed URLs.
pub const DEFAULT_DOCUMENT_URL: &str = "http://localhost/";

/// Per-origin byte quota of the default [`StorageHandle`] (5 MiB).
pub const DEFAULT_STORAGE_QUOTA: u64 = 5 * 1024 * 1024;

/// A JavaScript host runtime bound to one arena [`Document`].
///
/// `Runtime` owns the interpreter and a shared host state. Scripts are run
/// with [`Runtime::eval`]; host state can be inspected from Rust afterwards
/// with [`Runtime::document`], [`Runtime::console`], [`Runtime::pending_timers`]
/// and friends.
pub struct Runtime {
    host: HostRef,
    interp: Interp,
    /// This runtime's **own** `window` object. It is deliberately *not* part
    /// of the shared [`Host`] state: every `Runtime` — including each one
    /// created by [`Runtime::isolated_from`] — gets a fresh `window` object,
    /// and host globals added later via [`Runtime::install_host_value`] are
    /// mirrored onto this runtime's window only. Mutations a script makes
    /// through its own `window` therefore stay in that runtime and never
    /// touch the page's (or a sibling isolated runtime's) window object.
    /// This is data-level isolation only; it is not a security realm (the
    /// document/console/timers/storage behind the globals remain shared).
    window_value: Value,
}

/// Errors surfaced by host operations that cannot be represented as a plain
/// JavaScript error (event dispatch failures are engine-side errors).
#[derive(Debug)]
pub enum WebApiError {
    /// `gudea-dom` rejected the dispatch (unknown target / re-entrant event).
    Dispatch(DispatchError),
    /// A JavaScript listener callback failed.
    JavaScript(JsError),
}

impl fmt::Display for WebApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebApiError::Dispatch(e) => write!(f, "event dispatch failed: {e}"),
            WebApiError::JavaScript(e) => write!(f, "JavaScript listener failed: {e}"),
        }
    }
}

impl std::error::Error for WebApiError {}

impl From<DispatchError> for WebApiError {
    fn from(e: DispatchError) -> Self {
        WebApiError::Dispatch(e)
    }
}

impl From<JsError> for WebApiError {
    fn from(e: JsError) -> Self {
        WebApiError::JavaScript(e)
    }
}

// ---------------------------------------------------------------------------
// Shared host state
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Timer {
    id: u64,
    due: f64,
    seq: u64,
    callback: Value,
    args: Vec<Value>,
    /// `None` for a one-shot timeout; `Some(period_ms)` for an interval that
    /// is re-armed (at the original due time + period) each time it fires.
    interval: Option<f64>,
}

#[derive(Default)]
struct TimerQueue {
    next_id: u64,
    next_seq: u64,
    timers: Vec<Timer>,
}

/// Mutable state shared by an event object, every per-listener event snapshot
/// and the dispatch that owns them. This is the bridge that lets a JS
/// `preventDefault()` call (replayed after the arena borrow is released)
/// influence the boolean returned by `dispatchEvent`.
#[derive(Clone)]
struct EventStateRef(Rc<RefCell<EventState>>, u64);

struct EventState {
    event_type: String,
    bubbles: bool,
    cancelable: bool,
    detail: Value,
    default_prevented: bool,
}

impl EventState {
    fn new(event_type: String, bubbles: bool, cancelable: bool, detail: Value) -> EventStateRef {
        EventStateRef(
            Rc::new(RefCell::new(EventState {
                event_type,
                bubbles,
                cancelable,
                detail,
                default_prevented: false,
            })),
            0,
        )
    }
}

/// One JS listener invocation, replayed after the DOM borrow is released.
struct PendingInvoke {
    callback: Value,
    this_node: NodeId,
    event: Value,
}

/// A JS `addEventListener` registration, tracked so that
/// `removeEventListener` can find the engine-side [`ListenerId`] again.
struct ListenerRegistration {
    node: NodeId,
    event_type: String,
    callback: Value,
    id: ListenerId,
}

/// Shared Web Storage backend behind `localStorage` and `sessionStorage`.
///
/// Cloning a handle shares the *same* `WebStorage` instance, so `localStorage`
/// writes survive across [`Runtime`] instances that use the same handle. The
/// backing store is [`MemoryKv`]: nothing is written to disk, but the
/// real `WebStorage` origin compartments, quota and `KvStore` write path are
/// used unchanged.
#[derive(Clone)]
pub struct StorageHandle {
    inner: Rc<RefCell<WebStorage<MemoryKv>>>,
}

impl StorageHandle {
    /// A fresh in-memory store with the default per-origin quota.
    pub fn new() -> Self {
        Self::with_quota(DEFAULT_STORAGE_QUOTA)
    }

    /// A fresh in-memory store with an explicit per-origin byte quota.
    ///
    /// `WebStorage::new` with a `MemoryKv` cannot fail; the construction is a
    /// documented infallible case rather than a guessed error path.
    pub fn with_quota(quota: u64) -> Self {
        let store = WebStorage::new(MemoryKv::new(), quota)
            .expect("MemoryKv is in-memory and cannot fail during construction");
        StorageHandle {
            inner: Rc::new(RefCell::new(store)),
        }
    }

    /// Replace the per-compartment quota. Existing data is not evicted.
    pub fn set_quota(&self, quota: u64) {
        self.inner.borrow_mut().set_quota(quota);
    }

    /// Current per-compartment quota in bytes.
    pub fn quota(&self) -> u64 {
        self.inner.borrow().quota()
    }

    pub(crate) fn borrow(&self) -> Ref<'_, WebStorage<MemoryKv>> {
        self.inner.borrow()
    }

    pub(crate) fn borrow_mut(&self) -> RefMut<'_, WebStorage<MemoryKv>> {
        self.inner.borrow_mut()
    }
}

impl Default for StorageHandle {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct Host {
    doc: RefCell<Document>,
    console: RefCell<Vec<String>>,
    timers: RefCell<TimerQueue>,
    now_ms: Cell<f64>,
    events: RefCell<EventRegistry>,
    /// Document URL; its tuple origin scopes both storage areas.
    document_url: RefCell<String>,
    /// Shared Web Storage backend (same handle across Runtimes = persistence).
    storage: StorageHandle,
    /// Stateful fetch session (cache + cookie jar) used by the sync bindings.
    fetch: RefCell<FetchSession>,
    /// Map from hidden token to arena node id.
    element_tokens: RefCell<HashMap<u64, NodeId>>,
    /// One JS object per arena node, so element identity is stable.
    element_values: RefCell<HashMap<NodeId, Value>>,
    next_token: Cell<u64>,
    /// Buffer used by the currently running event dispatch (if any).
    current_pending: RefCell<Option<Rc<RefCell<Vec<PendingInvoke>>>>>,
    /// Shared cancel/detail state of the currently running event dispatch.
    /// The listener closure reads it so every listener snapshot is linked to
    /// the same `preventDefault` / `detail` state as the dispatched event.
    current_event_state: RefCell<Option<EventStateRef>>,
    /// (node, event type, JS callback) → engine listener id, for
    /// `removeEventListener`.
    listener_ids: RefCell<Vec<ListenerRegistration>>,
    /// Hidden token → shared event state, for JS `Event`/`CustomEvent` objects.
    event_states: RefCell<HashMap<u64, EventStateRef>>,
    next_event_token: Cell<u64>,
    /// Ids cancelled by `clearTimeout`/`clearInterval` during the current
    /// pump. Checked before each callback so a clear from one callback can
    /// suppress a later callback in the same pump.
    cancelled: RefCell<HashSet<u64>>,
    /// Shared state behind the high-value platform APIs (see
    /// [`crate::platform`]). Each JS wrapper object carries a hidden token
    /// ([`PLATFORM_STATE_KEY`]) indexing exactly one of these maps.
    pub(crate) next_platform_token: Cell<u64>,
    pub(crate) url_states: RefCell<HashMap<u64, Rc<RefCell<UrlData>>>>,
    pub(crate) param_states: RefCell<HashMap<u64, ParamsRef>>,
    pub(crate) blob_states: RefCell<HashMap<u64, Rc<RefCell<Vec<u8>>>>>,
    /// One cached `URLSearchParams` JS object per `URL` token, so repeated
    /// `url.searchParams` reads are reference-identical (as in the DOM).
    pub(crate) search_params_values: RefCell<HashMap<u64, Value>>,
    // NOTE: there is intentionally no shared `window` slot here. The
    // `window` object belongs to each individual `Runtime` (see
    // `Runtime::window_value`); a single host-wide slot would be overwritten
    // by every `isolated_from()` call and would mirror later host globals
    // onto whichever runtime was created last.
}

pub(crate) type HostRef = Rc<Host>;

impl Host {
    fn new(
        doc: Document,
        document_url: String,
        storage: StorageHandle,
        fetch: FetchSession,
    ) -> HostRef {
        Rc::new(Host {
            doc: RefCell::new(doc),
            console: RefCell::new(Vec::new()),
            timers: RefCell::new(TimerQueue::default()),
            now_ms: Cell::new(0.0),
            events: RefCell::new(EventRegistry::new()),
            document_url: RefCell::new(document_url),
            storage,
            fetch: RefCell::new(fetch),
            element_tokens: RefCell::new(HashMap::new()),
            element_values: RefCell::new(HashMap::new()),
            next_token: Cell::new(1),
            current_pending: RefCell::new(None),
            current_event_state: RefCell::new(None),
            listener_ids: RefCell::new(Vec::new()),
            event_states: RefCell::new(HashMap::new()),
            next_event_token: Cell::new(1),
            cancelled: RefCell::new(HashSet::new()),
            next_platform_token: Cell::new(1),
            url_states: RefCell::new(HashMap::new()),
            param_states: RefCell::new(HashMap::new()),
            blob_states: RefCell::new(HashMap::new()),
            search_params_values: RefCell::new(HashMap::new()),
        })
    }

    /// Assign a stable hidden token to a fresh event state so JS can pass it
    /// back to `dispatchEvent` (including per-listener snapshots).
    fn register_event_state(&self, mut state: EventStateRef) -> EventStateRef {
        let token = self.next_event_token.get();
        self.next_event_token.set(token + 1);
        state.1 = token;
        self.event_states.borrow_mut().insert(token, state.clone());
        state
    }

    /// Fresh, process-local token for a platform API wrapper object.
    pub(crate) fn next_platform_token(&self) -> u64 {
        let token = self.next_platform_token.get();
        self.next_platform_token.set(token + 1);
        token
    }
}

// ---------------------------------------------------------------------------
// Small helpers for building JS values
// ---------------------------------------------------------------------------

pub(crate) fn type_error(msg: impl Into<String>) -> JsError {
    JsError::type_error(msg, Span::default())
}

fn dom_error(e: gudea_dom::DomError) -> JsError {
    type_error(format!("DOM operation failed: {e}"))
}

pub(crate) fn native(
    name: &str,
    f: impl Fn(Option<Value>, &[Value]) -> Result<Value, JsError> + 'static,
) -> Value {
    Value::Object(JsObject::new(
        None,
        ObjectKind::Native(Rc::new(NativeFn {
            name: name.to_string(),
            func: Rc::new(f),
        })),
    ))
}

pub(crate) fn set_data(obj: &mut JsObject, key: &str, value: Value) {
    if !obj.props.contains_key(key) {
        obj.prop_order.push(key.to_string());
    }
    obj.props.insert(key.to_string(), Property::Data(value));
}

pub(crate) fn set_accessor(
    obj: &mut JsObject,
    key: &str,
    getter: Option<Value>,
    setter: Option<Value>,
) {
    if !obj.props.contains_key(key) {
        obj.prop_order.push(key.to_string());
    }
    obj.props
        .insert(key.to_string(), Property::Accessor { getter, setter });
}

/// Resolve a JS value that stands for a DOM node to its arena id.
///
/// Any object carrying the hidden [`NODE_TOKEN_KEY`] data property (element
/// objects *and* the small helper objects such as `classList`) can be passed
/// to a host method; this keeps host methods uniform and avoids leaking
/// arena ids into JavaScript.
fn node_id_of(value: Option<&Value>, host: &HostRef) -> Result<NodeId, JsError> {
    let obj = match value {
        Some(Value::Object(o)) => o,
        _ => return Err(type_error("host method called with a non-object value")),
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(NODE_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => return Err(type_error("host method called on a non-node object")),
        }
    };
    let id = host
        .element_tokens
        .borrow()
        .get(&(token as u64))
        .copied()
        .ok_or_else(|| type_error("node no longer exists"))?;
    if !host.doc.borrow().contains(id) {
        return Err(type_error("node no longer exists"));
    }
    Ok(id)
}

fn this_token(this: Option<Value>, host: &HostRef) -> Result<NodeId, JsError> {
    node_id_of(this.as_ref(), host)
}

pub(crate) fn arg_string(args: &[Value], index: usize, name: &str) -> Result<String, JsError> {
    args.get(index)
        .ok_or_else(|| type_error(format!("{name} requires an argument")))?
        .to_js_string()
}

/// Read a property from a plain JS init object (own properties and prototype
/// chain). Missing properties yield `undefined` rather than an error, which is
/// what the `EventInit` / `CustomEventInit` dictionary defaults need.
pub(crate) fn get_prop(value: &Value, key: &str) -> Value {
    match find_property_raw(value, key) {
        Some(Property::Data(v)) => v,
        Some(Property::Accessor {
            getter: Some(g), ..
        }) => call_raw(&g, value.clone(), vec![]).unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    }
}

/// The tuple origin that scopes both Web Storage areas.
///
/// A malformed document URL falls back to the origin of
/// [`DEFAULT_DOCUMENT_URL`] instead of guessing a different isolation domain.
fn document_origin(host: &HostRef) -> Origin {
    let url = host.document_url.borrow();
    Origin::parse(&url)
        .or_else(|_| Origin::parse(DEFAULT_DOCUMENT_URL))
        .expect("the default document URL is a valid tuple origin")
}

fn storage_error(e: WebStorageError) -> JsError {
    type_error(format!("storage operation failed: {e}"))
}

fn fetch_error(op: &str, e: FetchError) -> JsError {
    type_error(format!("{op}: {e}"))
}

fn find_by_tag(doc: &Document, tag: &str) -> Option<NodeId> {
    doc.walk(doc.root()).find(|&id| {
        doc.tag_name(id)
            .is_some_and(|t| t.eq_ignore_ascii_case(tag))
    })
}

fn replace_text(doc: &mut Document, id: NodeId, text: &str) -> Result<(), JsError> {
    let children: Vec<NodeId> = doc.children(id).to_vec();
    for child in children {
        doc.remove_child(id, child).map_err(dom_error)?;
    }
    if !text.is_empty() {
        doc.append_text(id, text).map_err(dom_error)?;
    }
    Ok(())
}

// --- class attribute helpers (used by element.classList) -------------------

fn class_tokens(doc: &Document, id: NodeId) -> Vec<String> {
    doc.attribute(id, "class")
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn class_index(tokens: &[String], name: &str) -> Option<usize> {
    tokens.iter().position(|token| token == name)
}

fn store_class_tokens(doc: &mut Document, id: NodeId, tokens: &[String]) -> Result<(), JsError> {
    if tokens.is_empty() {
        doc.remove_attribute(id, "class").map_err(dom_error)?;
    } else {
        doc.set_attribute(id, "class", &tokens.join(" "))
            .map_err(dom_error)?;
    }
    Ok(())
}

fn validate_class_token(name: &str, method: &str) -> Result<(), JsError> {
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return Err(type_error(format!(
            "{method}: class tokens must be non-empty and contain no whitespace"
        )));
    }
    Ok(())
}

// --- innerHTML helpers ------------------------------------------------------

/// Serializes only the children of `id` (the DOM `innerHTML` getter).
///
/// `gudea-dom` serializes RAWTEXT descendants verbatim only when it knows the
/// parent tag, so text directly inside a RAWTEXT parent is emitted without
/// escaping here.
fn serialize_children(doc: &Document, id: NodeId) -> String {
    let raw_parent = doc
        .tag_name(id)
        .is_some_and(|tag| is_raw_text_tag(&tag.to_ascii_lowercase()));
    let mut out = String::new();
    for &child in doc.children(id) {
        if raw_parent {
            if let Some(NodeData::Text(text)) = doc.data(child) {
                out.push_str(text);
                continue;
            }
        }
        out.push_str(&doc.serialize(child));
    }
    out
}

fn is_raw_text_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
    )
}

/// The marker attribute on the wrapper element used by the `innerHTML`
/// setter. It is removed during adoption (only the wrapper's children are
/// adopted), so it never appears in the host document.
const FRAGMENT_WRAPPER_ATTR: &str = "data-gudea-fragment";

/// Deep-copies one node (and its subtree) from the wrapper document into the
/// host document under `parent`. Arena ids are document-local, so this maps
/// every wrapper node to a freshly allocated host node; JS element identity
/// is therefore always the host document's node.
fn adopt_node(
    dst: &mut Document,
    src: &Document,
    src_id: NodeId,
    parent: NodeId,
) -> Result<(), JsError> {
    let new_id = match src.data(src_id) {
        Some(NodeData::Element {
            tag_name,
            attributes,
            ..
        }) => {
            let id = dst.create_element(tag_name);
            for attr in attributes {
                dst.set_attribute(id, &attr.name, &attr.value)
                    .map_err(dom_error)?;
            }
            id
        }
        Some(NodeData::Text(text)) => dst.create_text(text),
        Some(NodeData::Comment(text)) => dst.create_comment(text),
        Some(NodeData::Doctype {
            name,
            public_id,
            system_id,
        }) => dst.create_doctype(name, public_id, system_id),
        // The document node itself has no place inside an element.
        Some(NodeData::Document) | None => return Ok(()),
    };
    dst.append_child(parent, new_id).map_err(dom_error)?;
    let children: Vec<NodeId> = src.children(src_id).to_vec();
    for child in children {
        adopt_node(dst, src, child, new_id)?;
    }
    Ok(())
}

/// Parses `html` as a wrapper fragment document and adopts its children into
/// `target`, replacing the target's current children.
fn parse_fragment(host: &HostRef, target: NodeId, html: &str) -> Result<(), JsError> {
    let wrapper = format!("<div {FRAGMENT_WRAPPER_ATTR}=\"1\">{html}</div>");
    let parsed = gudea_html::parse(&wrapper);
    let src = &parsed.document;
    let wrapper_id = src
        .walk(src.root())
        .find(|&id| src.attribute(id, FRAGMENT_WRAPPER_ATTR) == Some("1"))
        .ok_or_else(|| type_error("innerHTML: could not locate the fragment wrapper"))?;

    let mut dst = host.doc.borrow_mut();
    let existing: Vec<NodeId> = dst.children(target).to_vec();
    for child in existing {
        dst.remove_child(target, child).map_err(dom_error)?;
    }
    for &child in src.children(wrapper_id) {
        adopt_node(&mut dst, src, child, target)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// NodeList-like query results
// ---------------------------------------------------------------------------

/// Build one immutable, snapshot NodeList from matched arena ids.
///
/// The result is an ordinary JS object (not an `Array`, so `Array.isArray`
/// stays false) that exposes DOM's array-like surface: a numeric `length`,
/// canonical-index elements in the engine's index slot, `item(i)` and
/// `forEach(callback, thisArg)`. The elements are the interned element values
/// from [`element_value`], so `list[0] === document.getElementById(...)` and
/// repeated reads of `list[0]` are reference-identical. Each query call builds
/// a fresh NodeList object; a stored list keeps the identity and the snapshot
/// it was created with.
fn make_node_list(host: &HostRef, ids: Vec<NodeId>) -> Value {
    let obj = JsObject::ordinary(None);
    let index_values: Vec<Value> = ids.iter().map(|&id| element_value(host, id)).collect();
    let length = index_values.len();

    let for_each = native("NodeList.forEach", move |this, args| {
        let list = match this {
            Some(Value::Object(o)) => o.clone(),
            _ => return Err(type_error("NodeList.forEach called with a non-object this")),
        };
        let callback = args
            .first()
            .cloned()
            .ok_or_else(|| type_error("NodeList.forEach requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("NodeList.forEach callback must be callable"));
        }
        let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
        let len = list.borrow().elements.len();
        for i in 0..len {
            let item = list.borrow().elements.get(i).cloned().flatten();
            if let Some(item) = item {
                call_raw(
                    &callback,
                    this_arg.clone(),
                    vec![item, Value::Number(i as f64), Value::Object(list.clone())],
                )?;
            }
        }
        Ok(Value::Undefined)
    });

    let item = native("NodeList.item", move |this, args| {
        let list = match this {
            Some(Value::Object(o)) => o.clone(),
            _ => return Err(type_error("NodeList.item called with a non-object this")),
        };
        let index = match args.first() {
            Some(v) => v.to_number()?,
            None => return Ok(Value::Null),
        };
        if index.is_nan() || index < 0.0 || index.fract() != 0.0 {
            return Ok(Value::Null);
        }
        let found = list
            .borrow()
            .elements
            .get(index as usize)
            .cloned()
            .flatten()
            .unwrap_or(Value::Null);
        Ok(found)
    });

    {
        let mut guard = obj.borrow_mut();
        guard.elements = index_values.into_iter().map(Some).collect();
        set_data(&mut guard, "length", Value::Number(length as f64));
        set_data(&mut guard, "forEach", for_each);
        set_data(&mut guard, "item", item);
    }
    Value::Object(obj)
}

/// All element nodes matching a class-token query, in tree order. Multiple
/// whitespace-separated tokens must all be present (DOM `getElementsByClassName`).
fn by_class_names(doc: &Document, names: &str) -> Vec<NodeId> {
    let tokens: Vec<&str> = names.split_whitespace().collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    doc.walk(doc.root())
        .filter(|&id| tokens.iter().all(|token| doc.has_class(id, token)))
        .collect()
}

/// All element nodes with a given tag name, in tree order.
fn by_tag_name(doc: &Document, tag: &str) -> Vec<NodeId> {
    doc.walk(doc.root())
        .filter(|&id| {
            doc.tag_name(id)
                .is_some_and(|t| tag == "*" || t.eq_ignore_ascii_case(tag))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Element JS objects
// ---------------------------------------------------------------------------

fn element_value(host: &HostRef, id: NodeId) -> Value {
    if let Some(value) = host.element_values.borrow().get(&id) {
        return value.clone();
    }
    let obj = JsObject::ordinary(None);
    let token = {
        let token = host.next_token.get();
        host.next_token.set(token + 1);
        host.element_tokens.borrow_mut().insert(token, id);
        token
    };
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, NODE_TOKEN_KEY, Value::Number(token as f64));
    }
    install_element_members(&Value::Object(obj.clone()), host);
    let value = Value::Object(obj);
    host.element_values.borrow_mut().insert(id, value.clone());
    value
}

/// Builds the small `classList` helper object for one element. It carries the
/// same hidden node token as the element, so all four methods can use
/// [`this_token`] to find the right arena node.
fn make_class_list_value(host: &HostRef, token: f64) -> Value {
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, NODE_TOKEN_KEY, Value::Number(token));
    }

    let contains_host = host.clone();
    let contains = native("classList.contains", move |this, args| {
        let id = this_token(this, &contains_host)?;
        let name = arg_string(args, 0, "classList.contains")?;
        Ok(Value::Bool(contains_host.doc.borrow().has_class(id, &name)))
    });

    let add_host = host.clone();
    let add = native("classList.add", move |this, args| {
        let id = this_token(this, &add_host)?;
        let mut tokens = class_tokens(&add_host.doc.borrow(), id);
        for arg in args {
            let name = arg.to_js_string()?;
            validate_class_token(&name, "classList.add")?;
            if class_index(&tokens, &name).is_none() {
                tokens.push(name);
            }
        }
        store_class_tokens(&mut add_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Undefined)
    });

    let remove_host = host.clone();
    let remove = native("classList.remove", move |this, args| {
        let id = this_token(this, &remove_host)?;
        let mut tokens = class_tokens(&remove_host.doc.borrow(), id);
        for arg in args {
            let name = arg.to_js_string()?;
            validate_class_token(&name, "classList.remove")?;
            if let Some(index) = class_index(&tokens, &name) {
                tokens.remove(index);
            }
        }
        store_class_tokens(&mut remove_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Undefined)
    });

    let toggle_host = host.clone();
    let toggle = native("classList.toggle", move |this, args| {
        let id = this_token(this, &toggle_host)?;
        let name = arg_string(args, 0, "classList.toggle")?;
        validate_class_token(&name, "classList.toggle")?;
        let mut tokens = class_tokens(&toggle_host.doc.borrow(), id);
        let present = class_index(&tokens, &name);
        let force = args.get(1).map(|v| v.to_boolean());
        let should_add = force.unwrap_or_else(|| present.is_none());
        match (should_add, present) {
            (true, None) => tokens.push(name),
            (false, Some(index)) => {
                tokens.remove(index);
            }
            _ => {}
        }
        store_class_tokens(&mut toggle_host.doc.borrow_mut(), id, &tokens)?;
        Ok(Value::Bool(should_add))
    });

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "contains", contains);
        set_data(&mut guard, "add", add);
        set_data(&mut guard, "remove", remove);
        set_data(&mut guard, "toggle", toggle);
    }
    Value::Object(obj)
}

fn install_element_members(value: &Value, host: &HostRef) {
    let getter_host = host.clone();
    let text_get = native("get textContent", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.text_content(id)))
    });
    let setter_host = host.clone();
    let text_set = native("set textContent", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let text = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        replace_text(&mut doc, id, &text)?;
        Ok(Value::Undefined)
    });
    let getter_host = host.clone();
    let id_get = native("get id", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.attribute(id, "id").unwrap_or("")))
    });
    let setter_host = host.clone();
    let id_set = native("set id", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let value = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        doc.set_attribute(id, "id", &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let getter_host = host.clone();
    let class_get = native("get className", move |this, _| {
        let id = this_token(this, &getter_host)?;
        let doc = getter_host.doc.borrow();
        Ok(Value::str(doc.attribute(id, "class").unwrap_or("")))
    });
    let setter_host = host.clone();
    let class_set = native("set className", move |this, args| {
        let id = this_token(this, &setter_host)?;
        let value = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = setter_host.doc.borrow_mut();
        doc.set_attribute(id, "class", &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let tag_host = host.clone();
    let tag_get = native("get tagName", move |this, _| {
        let id = this_token(this, &tag_host)?;
        let doc = tag_host.doc.borrow();
        let tag = doc
            .tag_name(id)
            .ok_or_else(|| type_error("tagName read from a non-element node"))?;
        // HTML DOM returns upper-case tag names; the arena stores them lower-case.
        Ok(Value::str(tag.to_ascii_uppercase()))
    });
    let get_attr_host = host.clone();
    let get_attr = native("getAttribute", move |this, args| {
        let id = this_token(this, &get_attr_host)?;
        let name = arg_string(args, 0, "getAttribute")?;
        let doc = get_attr_host.doc.borrow();
        Ok(match doc.attribute(id, &name) {
            Some(v) => Value::str(v),
            None => Value::Null,
        })
    });
    let set_attr_host = host.clone();
    let set_attr = native("setAttribute", move |this, args| {
        let id = this_token(this, &set_attr_host)?;
        let name = arg_string(args, 0, "setAttribute")?;
        let value = arg_string(args, 1, "setAttribute")?;
        let mut doc = set_attr_host.doc.borrow_mut();
        doc.set_attribute(id, &name, &value).map_err(dom_error)?;
        Ok(Value::Undefined)
    });
    let add_listener_host = host.clone();
    let add_listener = native("addEventListener", move |this, args| {
        let id = this_token(this, &add_listener_host)?;
        let event_type = arg_string(args, 0, "addEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("addEventListener requires a callback"))?
            .clone();
        if !callback.is_callable() {
            return Err(type_error("addEventListener callback must be callable"));
        }
        let host_for_closure = add_listener_host.clone();
        let cb_for_closure = callback.clone();
        let listener_id = add_listener_host.events.borrow_mut().add_listener(
            id,
            &event_type,
            ListenerOptions::new(),
            move |ctx| {
                let active = host_for_closure.current_event_state.borrow().clone();
                let state = match active {
                    Some(state) => state,
                    None => host_for_closure.register_event_state(EventState::new(
                        ctx.event().event_type().to_string(),
                        ctx.event().bubbles(),
                        ctx.event().cancelable(),
                        Value::Null,
                    )),
                };
                let event_value = make_event_value(&host_for_closure, ctx.event(), &state);
                if let Some(buffer) = host_for_closure.current_pending.borrow().as_ref() {
                    buffer.borrow_mut().push(PendingInvoke {
                        callback: cb_for_closure.clone(),
                        this_node: ctx.event().current_target().unwrap_or(id),
                        event: event_value,
                    });
                }
            },
        );
        add_listener_host
            .listener_ids
            .borrow_mut()
            .push(ListenerRegistration {
                node: id,
                event_type: event_type.clone(),
                callback: callback.clone(),
                id: listener_id,
            });
        Ok(Value::Undefined)
    });

    let remove_listener_host = host.clone();
    let remove_listener = native("removeEventListener", move |this, args| {
        let id = this_token(this, &remove_listener_host)?;
        let event_type = arg_string(args, 0, "removeEventListener")?;
        let callback = args
            .get(1)
            .ok_or_else(|| type_error("removeEventListener requires a callback"))?;
        let mut registrations = remove_listener_host.listener_ids.borrow_mut();
        let found = registrations.iter().enumerate().find(|(_, reg)| {
            reg.node == id && reg.event_type == event_type && reg.callback.strict_equals(callback)
        });
        if let Some((index, listener_id)) = found.map(|(i, reg)| (i, reg.id)) {
            remove_listener_host
                .events
                .borrow_mut()
                .remove_listener(listener_id);
            registrations.remove(index);
        }
        Ok(Value::Undefined)
    });

    let inner_get_host = host.clone();
    let inner_get = native("get innerHTML", move |this, _| {
        let id = this_token(this, &inner_get_host)?;
        Ok(Value::str(serialize_children(
            &inner_get_host.doc.borrow(),
            id,
        )))
    });
    let inner_set_host = host.clone();
    let inner_set = native("set innerHTML", move |this, args| {
        let id = this_token(this, &inner_set_host)?;
        let html = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        parse_fragment(&inner_set_host, id, &html)?;
        Ok(Value::Undefined)
    });

    let append_host = host.clone();
    let append_child = native("appendChild", move |this, args| {
        let parent = this_token(this, &append_host)?;
        let child = node_id_of(args.first(), &append_host)?;
        append_host
            .doc
            .borrow_mut()
            .append_child(parent, child)
            .map_err(dom_error)?;
        Ok(element_value(&append_host, child))
    });
    let remove_child_host = host.clone();
    let remove_child = native("removeChild", move |this, args| {
        let parent = this_token(this, &remove_child_host)?;
        let child = node_id_of(args.first(), &remove_child_host)?;
        remove_child_host
            .doc
            .borrow_mut()
            .remove_child(parent, child)
            .map_err(dom_error)?;
        Ok(element_value(&remove_child_host, child))
    });
    let insert_host = host.clone();
    let insert_before = native("insertBefore", move |this, args| {
        let parent = this_token(this, &insert_host)?;
        let child = node_id_of(args.first(), &insert_host)?;
        let reference = match args.get(1) {
            None | Some(Value::Null) | Some(Value::Undefined) => None,
            Some(value) => Some(node_id_of(Some(value), &insert_host)?),
        };
        insert_host
            .doc
            .borrow_mut()
            .insert_before(parent, child, reference)
            .map_err(dom_error)?;
        Ok(element_value(&insert_host, child))
    });

    let remove_host = host.clone();
    let remove_self = native("remove", move |this, _| {
        let id = this_token(this, &remove_host)?;
        let parent = { remove_host.doc.borrow().parent(id) };
        if let Some(parent) = parent {
            remove_host
                .doc
                .borrow_mut()
                .remove_child(parent, id)
                .map_err(dom_error)?;
        }
        Ok(Value::Undefined)
    });

    let children_host = host.clone();
    let children_get = native("get children", move |this, _| {
        let id = this_token(this, &children_host)?;
        let ids: Vec<NodeId> = {
            let doc = children_host.doc.borrow();
            doc.children(id)
                .iter()
                .copied()
                .filter(|&child| doc.tag_name(child).is_some())
                .collect()
        };
        Ok(make_node_list(&children_host, ids))
    });

    let parent_host = host.clone();
    let parent_element_get = native("get parentElement", move |this, _| {
        let id = this_token(this, &parent_host)?;
        let doc = parent_host.doc.borrow();
        Ok(match doc.parent(id) {
            Some(parent) if doc.tag_name(parent).is_some() => element_value(&parent_host, parent),
            _ => Value::Null,
        })
    });

    let dispatch_host = host.clone();
    let dispatch_event = native("dispatchEvent", move |this, args| {
        let target = this_token(this, &dispatch_host)?;
        let event_value = args
            .first()
            .ok_or_else(|| type_error("dispatchEvent requires an event object"))?;
        let state = event_state_of(Some(event_value), &dispatch_host)?;
        let (event_type, bubbles) = {
            let s = state.0.borrow();
            (s.event_type.clone(), s.bubbles)
        };
        dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
            .map_err(|e| type_error(e.to_string()))?;
        let prevented = state.0.borrow().default_prevented;
        Ok(Value::Bool(!prevented))
    });

    if let Value::Object(o) = value {
        let mut guard = o.borrow_mut();
        let token = match guard.props.get(NODE_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => 0.0,
        };
        set_accessor(&mut guard, "textContent", Some(text_get), Some(text_set));
        set_accessor(&mut guard, "id", Some(id_get), Some(id_set));
        set_accessor(&mut guard, "className", Some(class_get), Some(class_set));
        set_accessor(&mut guard, "tagName", Some(tag_get), None);
        set_accessor(&mut guard, "innerHTML", Some(inner_get), Some(inner_set));
        set_data(&mut guard, "getAttribute", get_attr);
        set_data(&mut guard, "setAttribute", set_attr);
        set_data(&mut guard, "addEventListener", add_listener);
        set_data(&mut guard, "removeEventListener", remove_listener);
        set_data(&mut guard, "appendChild", append_child);
        set_data(&mut guard, "removeChild", remove_child);
        set_data(&mut guard, "insertBefore", insert_before);
        set_data(&mut guard, "remove", remove_self);
        set_accessor(&mut guard, "children", Some(children_get), None);
        set_accessor(&mut guard, "parentElement", Some(parent_element_get), None);
        set_data(&mut guard, "dispatchEvent", dispatch_event);
        set_data(&mut guard, "classList", make_class_list_value(host, token));
    }
}

/// Resolve the shared state hidden inside a JS event object or listener
/// snapshot. Non-event objects and primitives are rejected.
fn event_state_of(value: Option<&Value>, host: &HostRef) -> Result<EventStateRef, JsError> {
    let obj = match value {
        Some(Value::Object(o)) => o,
        _ => return Err(type_error("dispatchEvent requires an Event object")),
    };
    let token = {
        let guard = obj.borrow();
        match guard.props.get(EVENT_STATE_KEY) {
            Some(Property::Data(Value::Number(n))) => *n,
            _ => return Err(type_error("dispatchEvent requires an Event object")),
        }
    };
    host.event_states
        .borrow()
        .get(&(token as u64))
        .cloned()
        .ok_or_else(|| type_error("event no longer exists"))
}

/// Install the cancel/detail surface shared by an event object and all of its
/// per-listener snapshots. `preventDefault` mutates the shared state; the
/// `defaultPrevented` and `detail` accessors read it at access time.
fn install_event_members(value: &Value, state: &EventStateRef) {
    let state_for_prevent = state.clone();
    let prevent_default = native("Event.preventDefault", move |_, _| {
        let mut s = state_for_prevent.0.borrow_mut();
        if s.cancelable {
            s.default_prevented = true;
        }
        Ok(Value::Undefined)
    });
    // Documented best-effort no-ops: listener replay happens after the arena
    // dispatch has already selected every listener, so propagation flags set
    // from JavaScript cannot change the run.
    let stop_propagation = native("Event.stopPropagation", move |_, _| Ok(Value::Undefined));
    let stop_immediate = native("Event.stopImmediatePropagation", move |_, _| {
        Ok(Value::Undefined)
    });

    let state_for_prevented = state.clone();
    let prevented_get = native("get defaultPrevented", move |_, _| {
        Ok(Value::Bool(
            state_for_prevented.0.borrow().default_prevented,
        ))
    });
    let state_for_detail = state.clone();
    let detail_get = native("get detail", move |_, _| {
        Ok(state_for_detail.0.borrow().detail.clone())
    });
    let state_for_cancelable = state.clone();
    let cancelable_get = native("get cancelable", move |_, _| {
        Ok(Value::Bool(state_for_cancelable.0.borrow().cancelable))
    });

    if let Value::Object(o) = value {
        let emitted_type;
        let bubbles;
        {
            let s = state.0.borrow();
            emitted_type = Value::str(s.event_type.clone());
            bubbles = Value::Bool(s.bubbles);
        }
        let mut guard = o.borrow_mut();
        set_data(&mut guard, "type", emitted_type);
        set_data(&mut guard, "bubbles", bubbles);
        set_accessor(&mut guard, "cancelable", Some(cancelable_get), None);
        set_accessor(&mut guard, "defaultPrevented", Some(prevented_get), None);
        set_accessor(&mut guard, "detail", Some(detail_get), None);
        set_data(&mut guard, "preventDefault", prevent_default);
        set_data(&mut guard, "stopPropagation", stop_propagation);
        set_data(&mut guard, "stopImmediatePropagation", stop_immediate);
    }
}

/// Build a JS `Event` / `CustomEvent` object from a dictionary. `detail` is
/// `null` for plain Events and the supplied JS value for CustomEvents.
fn make_event_object(host: &HostRef, event_type: String, init: &Value, detail: Value) -> Value {
    let bubbles = get_prop(init, "bubbles").to_boolean();
    let cancelable = get_prop(init, "cancelable").to_boolean();
    let state = host.register_event_state(EventState::new(event_type, bubbles, cancelable, detail));
    let token = state.1;
    let obj = JsObject::ordinary(None);
    let value = Value::Object(obj.clone());
    install_event_members(&value, &state);
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, EVENT_STATE_KEY, Value::Number(token as f64));
    }
    value
}

/// Build the per-listener event snapshot for a dispatch. `type`,
/// `target`, `currentTarget` and `phase` are captured from the engine event;
/// `cancelable`, `defaultPrevented`, `detail` and `preventDefault` are backed
/// by the dispatch's shared [`EventState`].
fn make_event_value(host: &HostRef, event: &Event, state: &EventStateRef) -> Value {
    let obj = JsObject::ordinary(None);
    let target = event
        .target()
        .map(|id| element_value(host, id))
        .unwrap_or(Value::Null);
    let current_target = event
        .current_target()
        .map(|id| element_value(host, id))
        .unwrap_or(Value::Null);
    let phase = Value::str(match event.phase() {
        gudea_dom::EventPhase::None => "none",
        gudea_dom::EventPhase::Capturing => "capturing",
        gudea_dom::EventPhase::AtTarget => "at-target",
        gudea_dom::EventPhase::Bubbling => "bubbling",
    });
    let value = Value::Object(obj);
    // Install shared cancel/detail state first; the snapshot then overwrites
    // the per-invocation fields (type/target/currentTarget/bubbles/phase).
    install_event_members(&value, state);
    if let Value::Object(o) = &value {
        let mut guard = o.borrow_mut();
        set_data(&mut guard, "type", Value::str(event.event_type()));
        set_data(&mut guard, "target", target);
        set_data(&mut guard, "currentTarget", current_target);
        set_data(&mut guard, "bubbles", Value::Bool(event.bubbles()));
        set_data(&mut guard, "phase", phase);
        set_data(&mut guard, EVENT_STATE_KEY, Value::Number(state.1 as f64));
    }
    value
}

// ---------------------------------------------------------------------------
// network / URI / Web Storage host bindings
// ---------------------------------------------------------------------------

pub(crate) const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

pub(crate) fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Deterministic, synchronous text fetch. There is no Promise engine here, so
/// the body itself is returned rather than a response object.
fn make_fetch_globals(host: &HostRef) -> (Value, Value) {
    let text_host = host.clone();
    let fetch_text = native("fetchText", move |_, args| {
        let url = arg_string(args, 0, "fetchText")?;
        let response = text_host
            .fetch
            .borrow_mut()
            .fetch(&url)
            .map_err(|e| fetch_error("fetchText", e))?;
        Ok(Value::str(
            String::from_utf8_lossy(&response.body).into_owned(),
        ))
    });
    let status_host = host.clone();
    let fetch_status = native("fetchStatus", move |_, args| {
        let url = arg_string(args, 0, "fetchStatus")?;
        let response = status_host
            .fetch
            .borrow_mut()
            .fetch(&url)
            .map_err(|e| fetch_error("fetchStatus", e))?;
        Ok(Value::Number(response.status as f64))
    });
    (fetch_text, fetch_status)
}

/// First-party percent-encoding helpers (no dependency on a JSON/URI library).
fn make_uri_globals() -> (Value, Value) {
    let encode = native("encodeURIComponent", move |_, args| {
        let input = arg_string(args, 0, "encodeURIComponent")?;
        let mut out = String::with_capacity(input.len());
        for &byte in input.as_bytes() {
            match byte {
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'!'
                | b'~'
                | b'*'
                | b'\''
                | b'('
                | b')' => out.push(byte as char),
                other => {
                    out.push('%');
                    out.push(HEX_DIGITS[(other >> 4) as usize] as char);
                    out.push(HEX_DIGITS[(other & 0x0f) as usize] as char);
                }
            }
        }
        Ok(Value::str(out))
    });

    let decode = native("decodeURIComponent", move |_, args| {
        let input = arg_string(args, 0, "decodeURIComponent")?;
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let hi = bytes
                    .get(i + 1)
                    .copied()
                    .and_then(hex_value)
                    .ok_or_else(|| type_error("decodeURIComponent: URI malformed"))?;
                let lo = bytes
                    .get(i + 2)
                    .copied()
                    .and_then(hex_value)
                    .ok_or_else(|| type_error("decodeURIComponent: URI malformed"))?;
                out.push((hi << 4) | lo);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        let text =
            String::from_utf8(out).map_err(|_| type_error("decodeURIComponent: URI malformed"))?;
        Ok(Value::str(text))
    });
    (encode, decode)
}

/// Build one `Storage` object (`localStorage` or `sessionStorage`).
///
/// Every method re-derives the origin from the Runtime's document URL, so a
/// script sees exactly one origin-scoped compartment per area.
fn make_storage_value(host: &HostRef, area: StorageArea) -> Value {
    let obj = JsObject::ordinary(None);

    let get_host = host.clone();
    let get_item = native("Storage.getItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.getItem")?;
        let origin = document_origin(&get_host);
        Ok(match get_host.storage.borrow().get(&origin, area, &key) {
            Some(value) => Value::str(value.to_string()),
            None => Value::Null,
        })
    });

    let set_host = host.clone();
    let set_item = native("Storage.setItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.setItem")?;
        let value = arg_string(args, 1, "Storage.setItem")?;
        let origin = document_origin(&set_host);
        set_host
            .storage
            .borrow_mut()
            .set(&origin, area, &key, &value)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let remove_host = host.clone();
    let remove_item = native("Storage.removeItem", move |_, args| {
        let key = arg_string(args, 0, "Storage.removeItem")?;
        let origin = document_origin(&remove_host);
        remove_host
            .storage
            .borrow_mut()
            .remove(&origin, area, &key)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let clear_host = host.clone();
    let clear = native("Storage.clear", move |_, _| {
        let origin = document_origin(&clear_host);
        clear_host
            .storage
            .borrow_mut()
            .clear(&origin, area)
            .map_err(storage_error)?;
        Ok(Value::Undefined)
    });

    let key_host = host.clone();
    let key = native("Storage.key", move |_, args| {
        let index = match args.first() {
            None | Some(Value::Undefined) => 0.0,
            Some(value) => value.to_number()?,
        };
        if index.is_nan() || index < 0.0 || index.fract() != 0.0 || index > usize::MAX as f64 {
            return Ok(Value::Null);
        }
        let origin = document_origin(&key_host);
        Ok(
            match key_host.storage.borrow().key(&origin, area, index as usize) {
                Some(found) => Value::str(found.to_string()),
                None => Value::Null,
            },
        )
    });

    let length_host = host.clone();
    let length = native("get length", move |_, _| {
        let origin = document_origin(&length_host);
        Ok(Value::Number(
            length_host.storage.borrow().length(&origin, area) as f64,
        ))
    });

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "getItem", get_item);
        set_data(&mut guard, "setItem", set_item);
        set_data(&mut guard, "removeItem", remove_item);
        set_data(&mut guard, "clear", clear);
        set_data(&mut guard, "key", key);
        set_accessor(&mut guard, "length", Some(length), None);
    }
    Value::Object(obj)
}

// ---------------------------------------------------------------------------
// document / console / timer / window globals
// ---------------------------------------------------------------------------

/// (document, console, setTimeout, clearTimeout, setInterval, clearInterval,
///  Event, CustomEvent, dispatchEvent, window, fetchText, fetchStatus,
///  encodeURIComponent, decodeURIComponent, localStorage, sessionStorage,
///  URL, URLSearchParams, TextEncoder, TextDecoder, Blob, structuredClone)
type HostGlobals = (
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
    Value,
);

fn document_value(host: &HostRef) -> HostGlobals {
    let obj = JsObject::ordinary(None);

    let create_host = host.clone();
    let create_element = native("createElement", move |_, args| {
        let tag = arg_string(args, 0, "createElement")?;
        if tag.is_empty() {
            return Err(type_error("createElement requires a non-empty tag name"));
        }
        // HTML documents lowercase tag names at creation time; the arena
        // stores names verbatim, so do it here.
        let tag = tag.to_ascii_lowercase();
        let id = create_host.doc.borrow_mut().create_element(&tag);
        Ok(element_value(&create_host, id))
    });

    let get_by_id_host = host.clone();
    let get_by_id = native("getElementById", move |_, args| {
        let id_text = arg_string(args, 0, "getElementById")?;
        let doc = get_by_id_host.doc.borrow();
        let found = doc
            .walk(doc.root())
            .find(|&id| doc.attribute(id, "id") == Some(id_text.as_str()));
        Ok(match found {
            Some(id) => element_value(&get_by_id_host, id),
            None => Value::Null,
        })
    });

    let query_host = host.clone();
    let query = native("querySelector", move |_, args| {
        let selector = arg_string(args, 0, "querySelector")?;
        let list = parse_selectors(&selector)
            .map_err(|_| type_error(format!("invalid selector: {selector}")))?;
        let doc = query_host.doc.borrow();
        let found = doc
            .walk(doc.root())
            .find(|&id| gudea_engine::matching::matches_selector_list(&doc, id, &list));
        Ok(match found {
            Some(id) => element_value(&query_host, id),
            None => Value::Null,
        })
    });

    let query_all_host = host.clone();
    let query_all = native("querySelectorAll", move |_, args| {
        let selector = arg_string(args, 0, "querySelectorAll")?;
        let list = parse_selectors(&selector)
            .map_err(|_| type_error(format!("invalid selector: {selector}")))?;
        let ids: Vec<NodeId> = {
            let doc = query_all_host.doc.borrow();
            doc.walk(doc.root())
                .filter(|&id| gudea_engine::matching::matches_selector_list(&doc, id, &list))
                .collect()
        };
        Ok(make_node_list(&query_all_host, ids))
    });

    let by_class_host = host.clone();
    let get_by_class = native("getElementsByClassName", move |_, args| {
        let names = arg_string(args, 0, "getElementsByClassName")?;
        let ids: Vec<NodeId> = {
            let doc = by_class_host.doc.borrow();
            by_class_names(&doc, &names)
        };
        Ok(make_node_list(&by_class_host, ids))
    });

    let by_tag_host = host.clone();
    let get_by_tag = native("getElementsByTagName", move |_, args| {
        let tag = arg_string(args, 0, "getElementsByTagName")?;
        let ids: Vec<NodeId> = {
            let doc = by_tag_host.doc.borrow();
            by_tag_name(&doc, &tag)
        };
        Ok(make_node_list(&by_tag_host, ids))
    });

    let body_host = host.clone();
    let body_get = native("get body", move |_, _| {
        let doc = body_host.doc.borrow();
        Ok(match find_by_tag(&doc, "body") {
            Some(id) => element_value(&body_host, id),
            None => Value::Null,
        })
    });

    let title_get_host = host.clone();
    let title_get = native("get title", move |_, _| {
        let doc = title_get_host.doc.borrow();
        Ok(match find_by_tag(&doc, "title") {
            Some(id) => Value::str(doc.text_content(id)),
            None => Value::str(""),
        })
    });
    let title_set_host = host.clone();
    let title_set = native("set title", move |_, args| {
        let title = args
            .first()
            .map(|v| v.to_js_string())
            .transpose()?
            .unwrap_or_default();
        let mut doc = title_set_host.doc.borrow_mut();
        let existing = find_by_tag(&doc, "title");
        let id = match existing {
            Some(id) => id,
            None => {
                let title_node = doc.create_element("title");
                let parent = find_by_tag(&doc, "head").unwrap_or_else(|| doc.root());
                doc.append_child(parent, title_node).map_err(dom_error)?;
                title_node
            }
        };
        replace_text(&mut doc, id, &title)?;
        Ok(Value::Undefined)
    });

    let console_log_host = host.clone();
    let log = native("log", move |_, args| {
        let line = args
            .iter()
            .map(|v| {
                v.to_js_string()
                    .unwrap_or_else(|_| "<unprintable>".to_string())
            })
            .collect::<Vec<String>>()
            .join(" ");
        console_log_host.console.borrow_mut().push(line);
        Ok(Value::Undefined)
    });
    let console = JsObject::ordinary(None);
    {
        let mut guard = console.borrow_mut();
        for name in ["log", "info", "warn", "error"] {
            set_data(&mut guard, name, log.clone());
        }
    }

    let set_timeout_host = host.clone();
    let set_timeout = native("setTimeout", move |_, args| {
        let callback = args
            .get(0)
            .ok_or_else(|| type_error("setTimeout requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("setTimeout callback must be callable"));
        }
        let delay = match args.get(1) {
            Some(v) => v.to_number()?,
            None => 0.0,
        };
        let delay = if delay.is_nan() || delay < 0.0 {
            0.0
        } else {
            delay
        };
        let extra = if args.len() > 2 {
            args[2..].to_vec()
        } else {
            Vec::new()
        };
        let mut queue = set_timeout_host.timers.borrow_mut();
        let id = queue.next_id;
        queue.next_id += 1;
        let seq = queue.next_seq;
        queue.next_seq += 1;
        queue.timers.push(Timer {
            id,
            due: set_timeout_host.now_ms.get() + delay,
            seq,
            callback: callback.clone(),
            args: extra,
            interval: None,
        });
        Ok(Value::Number(id as f64))
    });

    // Both clear functions share one id space and the same cancellation path,
    // as in the browser (`clearTimeout` and `clearInterval` are interchangeable).
    fn clear_timer(host: &HostRef, id: u64) {
        let mut queue = host.timers.borrow_mut();
        let existed = queue.timers.iter().any(|t| t.id == id);
        queue.timers.retain(|t| t.id != id);
        drop(queue);
        if existed {
            host.cancelled.borrow_mut().insert(id);
        }
    }

    let clear_timeout_host = host.clone();
    let clear_timeout = native("clearTimeout", move |_, args| {
        if let Some(id_value) = args.first() {
            clear_timer(&clear_timeout_host, id_value.to_number()? as u64);
        }
        Ok(Value::Undefined)
    });

    let set_interval_host = host.clone();
    let set_interval = native("setInterval", move |_, args| {
        let callback = args
            .get(0)
            .ok_or_else(|| type_error("setInterval requires a callback"))?;
        if !callback.is_callable() {
            return Err(type_error("setInterval callback must be callable"));
        }
        let period = match args.get(1) {
            Some(v) => v.to_number()?,
            None => 0.0,
        };
        let period = if period.is_nan() || period < 0.0 {
            0.0
        } else {
            period
        };
        let extra = if args.len() > 2 {
            args[2..].to_vec()
        } else {
            Vec::new()
        };
        let mut queue = set_interval_host.timers.borrow_mut();
        let id = queue.next_id;
        queue.next_id += 1;
        let seq = queue.next_seq;
        queue.next_seq += 1;
        queue.timers.push(Timer {
            id,
            due: set_interval_host.now_ms.get() + period,
            seq,
            callback: callback.clone(),
            args: extra,
            interval: Some(period),
        });
        Ok(Value::Number(id as f64))
    });
    let clear_interval_host = host.clone();
    let clear_interval = native("clearInterval", move |_, args| {
        if let Some(id_value) = args.first() {
            clear_timer(&clear_interval_host, id_value.to_number()? as u64);
        }
        Ok(Value::Undefined)
    });

    let event_host = host.clone();
    let event_ctor = native("Event", move |_, args| {
        let event_type = arg_string(args, 0, "Event")?;
        let init = args.get(1).cloned().unwrap_or(Value::Undefined);
        Ok(make_event_object(
            &event_host,
            event_type,
            &init,
            Value::Null,
        ))
    });

    let custom_event_host = host.clone();
    let custom_event_ctor = native("CustomEvent", move |_, args| {
        let event_type = arg_string(args, 0, "CustomEvent")?;
        let init = args.get(1).cloned().unwrap_or(Value::Undefined);
        // DOM default: a missing `detail` dictionary member is `null`, while
        // an explicit `detail: undefined` remains `undefined`.
        let detail = match find_property_raw(&init, "detail") {
            Some(Property::Data(v)) => v,
            Some(Property::Accessor {
                getter: Some(g), ..
            }) => call_raw(&g, init.clone(), vec![]).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        Ok(make_event_object(
            &custom_event_host,
            event_type,
            &init,
            detail,
        ))
    });

    let dispatch_host = host.clone();
    let dispatch = native("dispatchEvent", move |_, args| {
        let target = this_token(args.first().cloned(), &dispatch_host)?;
        // Standard-ish form: `dispatchEvent(target, eventObject)` returns the
        // `!defaultPrevented` boolean. The legacy string form is kept for
        // backwards compatibility and also returns a boolean now.
        if let Some(candidate) = args.get(1) {
            if let Value::Object(_) = candidate {
                let state = event_state_of(Some(candidate), &dispatch_host)?;
                let (event_type, bubbles) = {
                    let s = state.0.borrow();
                    (s.event_type.clone(), s.bubbles)
                };
                dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
                    .map_err(|e| type_error(e.to_string()))?;
                let prevented = state.0.borrow().default_prevented;
                return Ok(Value::Bool(!prevented));
            }
        }
        let event_type = arg_string(args, 1, "dispatchEvent")?;
        let bubbles = args.get(2).map(|v| v.to_boolean()).unwrap_or(false);
        let state = EventState::new(event_type.clone(), bubbles, true, Value::Null);
        dispatch_impl(&dispatch_host, target, &event_type, bubbles, &state)
            .map_err(|e| type_error(e.to_string()))?;
        let prevented = state.0.borrow().default_prevented;
        Ok(Value::Bool(!prevented))
    });

    let (fetch_text, fetch_status) = make_fetch_globals(host);
    let (encode_uri_component, decode_uri_component) = make_uri_globals();
    let local_storage = make_storage_value(host, StorageArea::Local);
    let session_storage = make_storage_value(host, StorageArea::Session);
    let (url_ctor, params_ctor, text_encoder_ctor, text_decoder_ctor, blob_ctor, structured_clone) =
        crate::platform::platform_globals(host);

    let window = JsObject::ordinary(None);
    {
        let mut guard = window.borrow_mut();
        // `window` aliases the host globals installed in the interpreter.
        set_data(&mut guard, "document", Value::Object(obj.clone()));
        set_data(&mut guard, "console", Value::Object(console.clone()));
        set_data(&mut guard, "setTimeout", set_timeout.clone());
        set_data(&mut guard, "clearTimeout", clear_timeout.clone());
        set_data(&mut guard, "setInterval", set_interval.clone());
        set_data(&mut guard, "clearInterval", clear_interval.clone());
        set_data(&mut guard, "Event", event_ctor.clone());
        set_data(&mut guard, "CustomEvent", custom_event_ctor.clone());
        set_data(&mut guard, "dispatchEvent", dispatch.clone());
        set_data(&mut guard, "fetchText", fetch_text.clone());
        set_data(&mut guard, "fetchStatus", fetch_status.clone());
        set_data(
            &mut guard,
            "encodeURIComponent",
            encode_uri_component.clone(),
        );
        set_data(
            &mut guard,
            "decodeURIComponent",
            decode_uri_component.clone(),
        );
        set_data(&mut guard, "localStorage", local_storage.clone());
        set_data(&mut guard, "sessionStorage", session_storage.clone());
        set_data(&mut guard, "URL", url_ctor.clone());
        set_data(&mut guard, "URLSearchParams", params_ctor.clone());
        set_data(&mut guard, "TextEncoder", text_encoder_ctor.clone());
        set_data(&mut guard, "TextDecoder", text_decoder_ctor.clone());
        set_data(&mut guard, "Blob", blob_ctor.clone());
        set_data(&mut guard, "structuredClone", structured_clone.clone());
        set_data(&mut guard, "window", Value::Object(window.clone()));
    }
    // The fresh `window` object is returned to the caller (see the tuple
    // below) and stored on that one `Runtime`; it is intentionally not
    // written into shared host state, so creating an isolated runtime can
    // never clobber the page runtime's window.

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "createElement", create_element);
        set_data(&mut guard, "getElementById", get_by_id);
        set_data(&mut guard, "querySelector", query);
        set_data(&mut guard, "querySelectorAll", query_all);
        set_data(&mut guard, "getElementsByClassName", get_by_class);
        set_data(&mut guard, "getElementsByTagName", get_by_tag);
        set_accessor(&mut guard, "body", Some(body_get), None);
        set_accessor(&mut guard, "title", Some(title_get), Some(title_set));
    }

    (
        Value::Object(obj),
        Value::Object(console),
        set_timeout,
        clear_timeout,
        set_interval,
        clear_interval,
        event_ctor,
        custom_event_ctor,
        dispatch,
        Value::Object(window),
        fetch_text,
        fetch_status,
        encode_uri_component,
        decode_uri_component,
        local_storage,
        session_storage,
        url_ctor,
        params_ctor,
        text_encoder_ctor,
        text_decoder_ctor,
        blob_ctor,
        structured_clone,
    )
}

fn dispatch_impl(
    host: &HostRef,
    target: NodeId,
    event_type: &str,
    bubbles: bool,
    state: &EventStateRef,
) -> Result<usize, WebApiError> {
    let state = if state.1 == 0 {
        host.register_event_state(state.clone())
    } else {
        state.clone()
    };
    let pending: Rc<RefCell<Vec<PendingInvoke>>> = Rc::new(RefCell::new(Vec::new()));
    *host.current_pending.borrow_mut() = Some(pending.clone());
    *host.current_event_state.borrow_mut() = Some(state.clone());

    let dispatch_result = {
        let doc = host.doc.borrow();
        let mut events = host.events.borrow_mut();
        let cancelable = state.0.borrow().cancelable;
        let mut event = Event::new(
            event_type,
            EventInit {
                bubbles,
                cancelable,
            },
        );
        events.dispatch(&doc, &mut event, target)
    };

    *host.current_pending.borrow_mut() = None;
    *host.current_event_state.borrow_mut() = None;
    dispatch_result?;

    // Replay JS callbacks only after the arena borrow has been released, so a
    // listener can freely mutate the DOM, log, or schedule timers.
    let calls = std::mem::take(&mut *pending.borrow_mut());
    let count = calls.len();
    for call in calls {
        let this_value = host
            .element_values
            .borrow()
            .get(&call.this_node)
            .cloned()
            .unwrap_or(Value::Undefined);
        call_raw(&call.callback, this_value, vec![call.event])?;
    }
    Ok(count)
}

// ---------------------------------------------------------------------------
// Public Runtime API
// ---------------------------------------------------------------------------

impl Runtime {
    /// A runtime over a fresh, empty document, default origin
    /// (`http://localhost/`), private in-memory storage and a default fetch
    /// session.
    pub fn new() -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            FetchSession::new(),
        )
    }

    /// A runtime over an existing arena document, with default origin and
    /// storage.
    ///
    /// The document is moved into shared host state; use [`Runtime::document`]
    /// and [`Runtime::document_mut`] to access it afterwards.
    pub fn from_document(doc: Document) -> Self {
        Self::from_parts(
            doc,
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            FetchSession::new(),
        )
    }

    /// Use a shared Web Storage backend. Two Runtimes with the same handle
    /// share `localStorage` data (and the same in-memory `sessionStorage`
    /// compartments), while origins still isolate each other.
    pub fn with_storage(storage: StorageHandle) -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            storage,
            FetchSession::new(),
        )
    }

    /// Use a preconfigured [`FetchSession`] (for example one with an injected
    /// deterministic transport, cache policy or clock).
    pub fn with_fetch_session(session: FetchSession) -> Self {
        Self::from_parts(
            Document::new(),
            DEFAULT_DOCUMENT_URL,
            StorageHandle::new(),
            session,
        )
    }

    /// Use a deterministic fetch transport instead of real TCP/TLS. No socket
    /// is opened; the transport sees the fully built request.
    pub fn with_fetch_transport<F>(transport: F) -> Self
    where
        F: FnMut(
                &gudea_network::fetch::ParsedUrl,
                &gudea_network::http::Request,
            ) -> Result<gudea_network::http::Response, FetchError>
            + 'static,
    {
        Self::with_fetch_session(FetchSession::new().with_transport(transport))
    }

    fn from_parts(
        doc: Document,
        document_url: &str,
        storage: StorageHandle,
        fetch: FetchSession,
    ) -> Self {
        Self::from_host(Host::new(doc, document_url.to_string(), storage, fetch))
    }

    /// A separate JavaScript global environment over the **same** host state.
    ///
    /// The document, console, timers, event registry, storage and fetch session
    /// are shared through `Rc<Host>`; only the interpreter's globals and call
    /// stack are fresh. Each runtime also owns its **own** `window` object
    /// (see `Runtime::window_value`): creating an isolated runtime never
    /// replaces the page runtime's window, script mutations through an
    /// isolated `window` stay in that runtime, and
    /// [`Runtime::install_host_value`] mirrors a host global onto the window
    /// of the runtime it was installed on — and only that runtime. This is a
    /// distinct global environment, **not** a security realm, isolated world
    /// in the spec sense, or sandbox: the shared host state behind the
    /// globals remains fully visible to both sides.
    pub fn isolated_from(&self) -> Self {
        Self::from_host(self.host.clone())
    }

    fn from_host(host: HostRef) -> Self {
        let (
            document,
            console,
            set_timeout,
            clear_timeout,
            set_interval,
            clear_interval,
            event_ctor,
            custom_event_ctor,
            dispatch,
            window,
            fetch_text,
            fetch_status,
            encode_uri_component,
            decode_uri_component,
            local_storage,
            session_storage,
            url_ctor,
            params_ctor,
            text_encoder_ctor,
            text_decoder_ctor,
            blob_ctor,
            structured_clone,
        ) = document_value(&host);
        // This runtime's own freshly built `window` object. Kept on the
        // `Runtime` itself (not in shared host state) so isolated runtimes
        // cannot clobber each other's — or the page's — window.
        let window_value = window.clone();
        let hosts = vec![
            ("document".to_string(), document),
            ("console".to_string(), console),
            ("setTimeout".to_string(), set_timeout),
            ("clearTimeout".to_string(), clear_timeout),
            ("setInterval".to_string(), set_interval),
            ("clearInterval".to_string(), clear_interval),
            ("Event".to_string(), event_ctor),
            ("CustomEvent".to_string(), custom_event_ctor),
            ("dispatchEvent".to_string(), dispatch),
            ("window".to_string(), window),
            ("fetchText".to_string(), fetch_text),
            ("fetchStatus".to_string(), fetch_status),
            ("encodeURIComponent".to_string(), encode_uri_component),
            ("decodeURIComponent".to_string(), decode_uri_component),
            ("localStorage".to_string(), local_storage),
            ("sessionStorage".to_string(), session_storage),
            ("URL".to_string(), url_ctor),
            ("URLSearchParams".to_string(), params_ctor),
            ("TextEncoder".to_string(), text_encoder_ctor),
            ("TextDecoder".to_string(), text_decoder_ctor),
            ("Blob".to_string(), blob_ctor),
            ("structuredClone".to_string(), structured_clone),
        ];
        let interp = Interp::new_with_hosts("", hosts);
        Runtime {
            host,
            interp,
            window_value,
        }
    }

    /// Document URL whose tuple origin scopes `localStorage` and
    /// `sessionStorage`. Defaults to [`DEFAULT_DOCUMENT_URL`].
    pub fn document_url(&self) -> String {
        self.host.document_url.borrow().clone()
    }

    /// Change the document URL (and therefore the storage origin) at any time.
    /// Malformed URLs fall back to the default origin.
    pub fn set_document_url(&self, url: impl Into<String>) {
        *self.host.document_url.borrow_mut() = url.into();
    }

    /// The Web Storage backend used by this Runtime's storage globals.
    pub fn storage(&self) -> StorageHandle {
        self.host.storage.clone()
    }

    /// Replace the fetch session (cache, cookie jar, transport, clock).
    pub fn set_fetch_session(&self, session: FetchSession) {
        *self.host.fetch.borrow_mut() = session;
    }

    /// Immutable access to the underlying arena document.
    pub fn document(&self) -> Ref<'_, Document> {
        self.host.doc.borrow()
    }

    /// Mutable access to the underlying arena document (for building test
    /// fixtures or for engine-side consumers).
    pub fn document_mut(&self) -> RefMut<'_, Document> {
        self.host.doc.borrow_mut()
    }

    /// Serialize the whole document subtree as HTML.
    pub fn serialized_document(&self) -> String {
        let doc = self.host.doc.borrow();
        doc.serialize(doc.root())
    }

    /// Install (or replace) one host binding after construction, mirroring it
    /// onto **this runtime's own** `window` (and no other runtime's window).
    /// Used by embedding modules such as the deterministic Web Worker model
    /// to inject their constructors/scheduler into a Runtime.
    pub(crate) fn install_host_value(&mut self, name: &str, value: Value) {
        self.interp.install_host(name, value.clone());
        if let Value::Object(o) = self.window_value.clone() {
            set_data(&mut o.borrow_mut(), name, value);
        }
    }

    /// Read a global binding from this runtime's environment. Returns `None`
    /// for an unbound name or a binding in the temporal dead zone. This is how
    /// the worker model observes the `onmessage = fn` assignment made by a
    /// worker script.
    pub(crate) fn global_binding(&self, name: &str) -> Option<Value> {
        gudea_javascript::env::Env::try_get(&self.interp.global_env(), name)
            .ok()
            .flatten()
    }

    /// Parse and evaluate a classic script in this runtime's interpreter.
    /// Globals declared by earlier evaluations persist.
    pub fn eval(&mut self, source: &str) -> Result<Value, JsError> {
        let program = parse_script(source).map_err(|e| JsError::from_syntax(&e, source))?;
        self.interp.run_program(&program).map_err(|e| e.at(source))
    }

    /// Lines written by `console.log` / `info` / `warn` / `error`, in order.
    pub fn console(&self) -> Vec<String> {
        self.host.console.borrow().clone()
    }

    /// Remove and return all captured console lines.
    pub fn take_console(&self) -> Vec<String> {
        std::mem::take(&mut *self.host.console.borrow_mut())
    }

    /// The time used as the base for newly scheduled timers.
    pub fn now_ms(&self) -> f64 {
        self.host.now_ms.get()
    }

    /// Number of timers still pending (cancelled and fired timers are gone).
    pub fn pending_timers(&self) -> usize {
        self.host.timers.borrow().timers.len()
    }

    /// Fire every non-cancelled timer whose due time is `<= now_ms`, in
    /// (due time, insertion order) order, and return how many fired.
    ///
    /// This is the **only** way timers make progress: nothing is driven by a
    /// background thread or wall clock.
    pub fn pump_timers(&mut self, now_ms: impl Into<f64>) -> usize {
        let now_ms = now_ms.into();
        self.host.now_ms.set(now_ms);
        let due: Vec<Timer> = {
            let mut queue = self.host.timers.borrow_mut();
            let mut due: Vec<Timer> = queue
                .timers
                .iter()
                .filter(|t| t.due <= now_ms)
                .cloned()
                .collect();
            due.sort_by(|a, b| {
                a.due
                    .partial_cmp(&b.due)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| a.seq.cmp(&b.seq))
            });
            let fired: Vec<u64> = due.iter().map(|t| t.id).collect();
            queue.timers.retain(|t| !fired.contains(&t.id));
            // Re-arm intervals *before* invoking callbacks. This gives the
            // re-armed firing a fresh sequence number (so it is ordered
            // against timeouts scheduled during callbacks) and means
            // `clearInterval(id)` from a callback cancels the next firing by
            // removing the re-armed entry with the same id.
            let mut rearmed = Vec::new();
            for timer in &due {
                if let Some(period) = timer.interval {
                    let seq = queue.next_seq;
                    queue.next_seq += 1;
                    rearmed.push(Timer {
                        id: timer.id,
                        due: timer.due + period,
                        seq,
                        callback: timer.callback.clone(),
                        args: timer.args.clone(),
                        interval: timer.interval,
                    });
                }
            }
            queue.timers.extend(rearmed);
            due
        };
        let mut count = 0;
        for timer in due {
            // A clear from an earlier callback in this pump suppresses any
            // later firing of the same id that was already snapshotted above.
            if self.host.cancelled.borrow().contains(&timer.id) {
                continue;
            }
            // A callback error must not abort the remaining timers; callbacks
            // are plain JS functions whose errors are observable via eval.
            let _ = call_raw(&timer.callback, Value::Undefined, timer.args);
            count += 1;
        }
        self.host.cancelled.borrow_mut().clear();
        count
    }

    /// Dispatch a DOM event at `target` over the arena tree, then invoke every
    /// JS listener that `gudea-dom` selected. Returns the number of JS
    /// callbacks invoked.
    pub fn dispatch_event(
        &self,
        target: NodeId,
        event_type: &str,
        bubbles: bool,
    ) -> Result<usize, WebApiError> {
        let state = EventState::new(event_type.to_string(), bubbles, true, Value::Null);
        dispatch_impl(&self.host, target, event_type, bubbles, &state)
    }

    /// Number of registered DOM listeners (all nodes, all event types).
    pub fn listener_count(&self) -> usize {
        self.host.events.borrow().listener_count()
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debug(rt: &mut Runtime, expression: &str) -> String {
        rt.eval(expression)
            .unwrap_or_else(|e| panic!("eval failed: {e}"))
            .to_debug_string()
    }

    /// Each runtime owns its own `window` object: creating an isolated
    /// runtime must not clobber the page's window, and mutations through one
    /// runtime's `window` must not be visible through another's.
    #[test]
    fn isolated_runtimes_have_independent_windows() {
        let mut page = Runtime::new();
        page.eval("window.marker = 'page'; var pageOnly = 1;")
            .unwrap();

        let mut iso_a = page.isolated_from();
        let mut iso_b = page.isolated_from();

        // Neither isolated runtime inherits the page window's mutations,
        // and they do not share globals with each other either.
        assert_eq!(debug(&mut iso_a, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_a, "typeof pageOnly"), "\"undefined\"");

        iso_a.eval("window.marker = 'a'; var onlyA = 2;").unwrap();
        assert_eq!(debug(&mut iso_b, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof onlyA"), "\"undefined\"");
        assert_eq!(debug(&mut page, "window.marker"), "\"page\"");
        assert_eq!(debug(&mut page, "typeof onlyA"), "\"undefined\"");
    }

    /// `install_host_value` mirrors onto the installing runtime's own window
    /// only. Regression test for the former shared host-wide window slot,
    /// which was overwritten by every `isolated_from()` call — installing a
    /// global on the page after creating an isolated runtime used to mirror
    /// it onto the isolated runtime's window instead of the page's.
    #[test]
    fn install_host_value_mirrors_only_onto_the_installing_runtimes_window() {
        let mut page = Runtime::new();
        let mut iso = page.isolated_from();

        page.install_host_value("PageProbe", Value::Number(7.0));
        assert_eq!(debug(&mut page, "typeof PageProbe"), "\"number\"");
        assert_eq!(debug(&mut page, "typeof window.PageProbe"), "\"number\"");
        assert_eq!(debug(&mut iso, "typeof PageProbe"), "\"undefined\"");
        assert_eq!(debug(&mut iso, "typeof window.PageProbe"), "\"undefined\"");

        iso.install_host_value("IsoProbe", Value::Number(9.0));
        assert_eq!(debug(&mut iso, "typeof IsoProbe"), "\"number\"");
        assert_eq!(debug(&mut iso, "typeof window.IsoProbe"), "\"number\"");
        assert_eq!(debug(&mut page, "typeof IsoProbe"), "\"undefined\"");
        assert_eq!(debug(&mut page, "typeof window.IsoProbe"), "\"undefined\"");
    }
}
