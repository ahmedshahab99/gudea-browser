//! Deterministic `MessageChannel` / `MessagePort` messaging.
//!
//! This is the same kind of *data model* as [`crate::workers`]: no OS threads,
//! no event loop and no wall clock. A port has a bounded-by-nothing FIFO queue
//! that only drains when the embedder calls
//! [`crate::WorkerScheduler::pump_messages`] (or pumps a worker, which pumps
//! ports too).
//!
//! # Wire model
//!
//! A live JavaScript `MessagePort` wrapper carries a hidden numeric token
//! ([`PORT_TOKEN_KEY`]). It is **not** an ordinary clonable object: posting it
//! requires a transfer list, a list of named handles such as `"port:0"`. During
//! `postMessage` a transfer-aware clone walks the structured-clone `Value`
//! graph:
//!
//! - a live port wrapper whose handle is in the transfer list is *detached*
//!   (marked on the sending-side wrapper) and replaced in the clone by an inert
//!   **wire marker** object carrying the port id;
//! - a live port wrapper that is not in the transfer list is a clone error,
//!   just like a `MessagePort` without a transfer list in the browser;
//! - ordinary objects/arrays (including cycles) are cloned by the same routine
//!   as `structuredClone`.
//!
//! The marker travels in the queue. At delivery time a second transfer-aware
//! clone turns each marker back into a **fresh live wrapper** for the same
//! underlying port id. That fresh wrapper is also supplied in
//! `event.ports`, so scripts can use either `event.data.p` or
//! `event.ports[0]`. Port identity is preserved across one message by a
//! per-materialization map, so a port referenced twice in a cyclic value is
//! the *same* wrapper on the receiving side.
//!
//! The underlying port state lives in a [`MessageRegistry`] that the
//! [`crate::WorkerScheduler`] owns, so ports can be transferred into and back
//! out of workers with exactly the same machinery.

use crate::platform::clone_value_with_hook;
use crate::runtime::{native, set_accessor, set_data, type_error};
use gudea_javascript::interp::call_raw;
use gudea_javascript::value::{JsObject, ObjectKind, ObjectRef, Property, Value};
use gudea_javascript::JsError;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// Hidden data property on a live JS `MessagePort` wrapper: its numeric id.
const PORT_TOKEN_KEY: &str = "\u{0}gudea_port";
/// Hidden data property on the inert wire marker used inside queues.
const PORT_WIRE_KEY: &str = "\u{0}gudea_port_wire";
/// Hidden data property set on a wrapper after its port was transferred away.
const PORT_DETACHED_KEY: &str = "\u{0}gudea_port_detached";

/// One queued message: cloned data plus the ordered list of transferred port
/// ids. Kept as a pair so the receiving side can rebuild `event.ports` without
/// guessing which markers were intentional transfers.
#[derive(Clone)]
pub(crate) struct WireMessage {
    pub(crate) wire: Value,
    pub(crate) ports: Vec<u64>,
}

/// Rust-side state of one port. All JS wrappers for a given port id share this
/// `Rc`; a transferred-away *wrapper* is detached individually, but the port
/// itself (its queue, handler and peer link) keeps working on the far side.
pub(crate) struct PortCore {
    id: u64,
    peer: Cell<Option<u64>>,
    queue: RefCell<VecDeque<WireMessage>>,
    onmessage: RefCell<Option<Value>>,
    started: Cell<bool>,
    closed: Cell<bool>,
}

pub(crate) type PortRef = Rc<PortCore>;

struct RegistryInner {
    ports: RefCell<HashMap<u64, PortRef>>,
    next_id: Cell<u64>,
}

/// Registry of host objects (currently just message ports) shared by the owner
/// Runtime and every worker Runtime of one [`crate::WorkerScheduler`].
#[derive(Clone)]
pub(crate) struct MessageRegistry {
    inner: Rc<RegistryInner>,
}

impl Default for MessageRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse one named transfer handle (`"port:0"` → `0`).
fn parse_handle(name: &str) -> Result<u64, JsError> {
    let id = name
        .strip_prefix("port:")
        .and_then(|rest| rest.parse::<u64>().ok())
        .ok_or_else(|| {
            type_error(format!(
                "invalid transfer handle {name:?}; expected \"port:N\""
            ))
        })?;
    Ok(id)
}

/// Parse the optional second `postMessage` argument into transfer handles.
pub(crate) fn parse_transfer_list(value: Option<&Value>) -> Result<Vec<String>, JsError> {
    match value {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![s.to_string()]),
        Some(Value::Object(o)) => {
            let guard = o.borrow();
            if !matches!(guard.kind, ObjectKind::Array) {
                return Err(type_error(
                    "transfer list must be an array of handle strings",
                ));
            }
            guard
                .elements
                .iter()
                .map(|slot| match slot {
                    Some(Value::String(s)) => Ok(s.to_string()),
                    _ => Err(type_error("transfer list entries must be handle strings")),
                })
                .collect()
        }
        _ => Err(type_error(
            "transfer list must be an array of handle strings",
        )),
    }
}

/// Resolve the port a JS method was called on, rejecting detached wrappers.
fn port_from_this(registry: &MessageRegistry, this: Option<&Value>) -> Result<PortRef, JsError> {
    let obj = match this {
        Some(Value::Object(o)) => o,
        _ => {
            return Err(type_error(
                "MessagePort method called with a non-object this",
            ))
        }
    };
    let (id, detached) = {
        let guard = obj.borrow();
        let id = match guard.props.get(PORT_TOKEN_KEY) {
            Some(Property::Data(Value::Number(n))) => *n as u64,
            _ => {
                return Err(type_error(
                    "MessagePort method called on an unexpected object",
                ))
            }
        };
        let detached = matches!(
            guard.props.get(PORT_DETACHED_KEY),
            Some(Property::Data(Value::Bool(true)))
        );
        (id, detached)
    };
    if detached {
        return Err(type_error(
            "MessagePort is detached: it was transferred in a previous postMessage",
        ));
    }
    registry
        .port(id)
        .ok_or_else(|| type_error("MessagePort state no longer exists"))
}

/// Build the `{ data, ports }` event object delivered to port/worker handlers.
pub(crate) fn message_event(data: Value, ports: Vec<Value>) -> Value {
    let obj = JsObject::ordinary(None);
    let array = JsObject::array();
    array.borrow_mut().elements = ports.into_iter().map(Some).collect();
    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "data", data);
        set_data(&mut guard, "ports", Value::Object(array));
    }
    Value::Object(obj)
}

impl MessageRegistry {
    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(RegistryInner {
                ports: RefCell::new(HashMap::new()),
                next_id: Cell::new(0),
            }),
        }
    }

    fn new_port(&self) -> PortRef {
        let id = self.inner.next_id.get();
        self.inner.next_id.set(id + 1);
        let port = Rc::new(PortCore {
            id,
            peer: Cell::new(None),
            queue: RefCell::new(VecDeque::new()),
            onmessage: RefCell::new(None),
            started: Cell::new(false),
            closed: Cell::new(false),
        });
        self.inner.ports.borrow_mut().insert(id, port.clone());
        port
    }

    /// Create two ports linked to each other in both directions.
    pub(crate) fn create_channel(&self) -> (PortRef, PortRef) {
        let a = self.new_port();
        let b = self.new_port();
        a.peer.set(Some(b.id));
        b.peer.set(Some(a.id));
        (a, b)
    }

    fn port(&self, id: u64) -> Option<PortRef> {
        self.inner.ports.borrow().get(&id).cloned()
    }

    /// Fresh live JS wrapper for a port. Each transfer creates a new wrapper;
    /// the detached old one can no longer be used.
    pub(crate) fn make_port_value(&self, port: &PortRef) -> Value {
        let registry = self.clone();

        let post_registry = registry.clone();
        let post = native("MessagePort.postMessage", move |this, args| {
            let core = port_from_this(&post_registry, this.as_ref())?;
            if core.closed.get() {
                return Err(type_error("MessagePort is closed"));
            }
            let peer_id = core
                .peer
                .get()
                .ok_or_else(|| type_error("MessagePort has no peer"))?;
            let peer = post_registry
                .port(peer_id)
                .ok_or_else(|| type_error("peer MessagePort no longer exists"))?;
            if peer.closed.get() {
                return Err(type_error("peer MessagePort is closed"));
            }
            let value = args.first().cloned().unwrap_or(Value::Undefined);
            let transfer = parse_transfer_list(args.get(1))?;
            let wire = post_registry.prepare_wire(&value, &transfer)?;
            peer.queue.borrow_mut().push_back(wire);
            Ok(Value::Undefined)
        });

        let start_registry = registry.clone();
        let start = native("MessagePort.start", move |this, _| {
            let core = port_from_this(&start_registry, this.as_ref())?;
            if core.closed.get() {
                return Err(type_error("MessagePort is closed"));
            }
            core.started.set(true);
            Ok(Value::Undefined)
        });

        let close_registry = registry.clone();
        let close = native("MessagePort.close", move |this, _| {
            let core = port_from_this(&close_registry, this.as_ref())?;
            core.closed.set(true);
            core.queue.borrow_mut().clear();
            Ok(Value::Undefined)
        });

        let get_registry = registry.clone();
        let onmessage_get = native("get MessagePort.onmessage", move |this, _| {
            let core = port_from_this(&get_registry, this.as_ref())?;
            let handler = core.onmessage.borrow().clone().unwrap_or(Value::Null);
            Ok(handler)
        });
        let set_registry = registry.clone();
        let onmessage_set = native("set MessagePort.onmessage", move |this, args| {
            let core = port_from_this(&set_registry, this.as_ref())?;
            if core.closed.get() {
                return Err(type_error("MessagePort is closed"));
            }
            let value = args.first().cloned().unwrap_or(Value::Undefined);
            if value.is_null() || value.is_undefined() {
                *core.onmessage.borrow_mut() = None;
            } else if value.is_callable() {
                *core.onmessage.borrow_mut() = Some(value);
                // Setting a handler starts the port, as in the browser.
                core.started.set(true);
            } else {
                return Err(type_error("MessagePort.onmessage must be callable or null"));
            }
            Ok(Value::Undefined)
        });

        let name = format!("port:{}", port.id);
        let name_get = native("get MessagePort.name", move |_, _| {
            Ok(Value::str(name.clone()))
        });

        let obj = JsObject::ordinary(None);
        {
            let mut guard = obj.borrow_mut();
            set_data(&mut guard, PORT_TOKEN_KEY, Value::Number(port.id as f64));
            set_data(&mut guard, "postMessage", post);
            set_data(&mut guard, "start", start);
            set_data(&mut guard, "close", close);
            set_accessor(
                &mut guard,
                "onmessage",
                Some(onmessage_get),
                Some(onmessage_set),
            );
            set_accessor(&mut guard, "name", Some(name_get), None);
        }
        Value::Object(obj)
    }

    /// `MessageChannel` and `MessagePort` constructors for a Runtime.
    pub(crate) fn globals(&self) -> (Value, Value) {
        let channel_registry = self.clone();
        let channel = native("MessageChannel", move |_, _| {
            let (a, b) = channel_registry.create_channel();
            let obj = JsObject::ordinary(None);
            {
                let mut guard = obj.borrow_mut();
                set_data(&mut guard, "port1", channel_registry.make_port_value(&a));
                set_data(&mut guard, "port2", channel_registry.make_port_value(&b));
            }
            Ok(Value::Object(obj))
        });
        // Ports are only created by MessageChannel (matching the browser).
        let port_ctor = native("MessagePort", move |_, _| {
            Err(type_error("Illegal constructor: use new MessageChannel()"))
        });
        (channel, port_ctor)
    }

    /// Structured-clone `value` into a queue wire value, detaching every live
    /// port wrapper named in `transfer` and recording their ids in order.
    pub(crate) fn prepare_wire(
        &self,
        value: &Value,
        transfer: &[String],
    ) -> Result<WireMessage, JsError> {
        let mut wanted = HashSet::new();
        let mut handles = Vec::new();
        for name in transfer {
            let id = parse_handle(name)?;
            wanted.insert(id);
            handles.push((name.clone(), id));
        }
        // RefCells keep the hook an `Fn` (it can be called repeatedly through
        // a shared trait object) while still recording what it consumed.
        let consumed: Rc<RefCell<HashSet<u64>>> = Rc::new(RefCell::new(HashSet::new()));
        let order: Rc<RefCell<Vec<u64>>> = Rc::new(RefCell::new(Vec::new()));
        let hook = |obj: &ObjectRef| -> Result<Option<Value>, JsError> {
            let borrowed = obj.borrow();
            let id = match borrowed.props.get(PORT_TOKEN_KEY) {
                Some(Property::Data(Value::Number(n))) => *n as u64,
                _ => return Ok(None),
            };
            if !wanted.contains(&id) {
                return Err(type_error(
                    "MessagePort cannot be cloned without a transfer list",
                ));
            }
            drop(borrowed);
            // Detach the sending-side wrapper. Its Rust port state is shared
            // with the receiving side, which gets a fresh wrapper.
            set_data(&mut obj.borrow_mut(), PORT_DETACHED_KEY, Value::Bool(true));
            if consumed.borrow_mut().insert(id) {
                order.borrow_mut().push(id);
            }
            let marker = JsObject::ordinary(None);
            set_data(
                &mut marker.borrow_mut(),
                PORT_WIRE_KEY,
                Value::Number(id as f64),
            );
            Ok(Some(Value::Object(marker)))
        };
        let wire = clone_value_with_hook(value, &mut HashMap::new(), &hook)?;
        for (name, id) in handles {
            if !consumed.borrow().contains(&id) {
                return Err(type_error(format!(
                    "transfer handle {name:?} was not found in the message"
                )));
            }
        }
        let ports = order.borrow().clone();
        Ok(WireMessage { wire, ports })
    }

    /// Rebuild a fresh live wrapper for each wire marker in `msg`, returning
    /// the cloned data and the `event.ports` array contents.
    pub(crate) fn materialize(&self, msg: &WireMessage) -> Result<(Value, Vec<Value>), JsError> {
        let registry = self.clone();
        let made: Rc<RefCell<HashMap<u64, Value>>> = Rc::new(RefCell::new(HashMap::new()));
        let hook = |obj: &ObjectRef| -> Result<Option<Value>, JsError> {
            let borrowed = obj.borrow();
            let id = match borrowed.props.get(PORT_WIRE_KEY) {
                Some(Property::Data(Value::Number(n))) => *n as u64,
                _ => return Ok(None),
            };
            drop(borrowed);
            if let Some(existing) = made.borrow().get(&id) {
                return Ok(Some(existing.clone()));
            }
            let port = registry
                .port(id)
                .ok_or_else(|| type_error("transferred MessagePort no longer exists"))?;
            let value = registry.make_port_value(&port);
            made.borrow_mut().insert(id, value.clone());
            Ok(Some(value))
        };
        let data = clone_value_with_hook(&msg.wire, &mut HashMap::new(), &hook)?;
        let made = made.borrow();
        let mut ports = Vec::with_capacity(msg.ports.len());
        for id in &msg.ports {
            if let Some(value) = made.get(id) {
                ports.push(value.clone());
            } else {
                let port = self
                    .port(*id)
                    .ok_or_else(|| type_error("transferred MessagePort no longer exists"))?;
                ports.push(self.make_port_value(&port));
            }
        }
        Ok((data, ports))
    }

    /// Deliver all queued messages on started, open ports with a handler.
    /// Returns the number of handler invocations. This is the only thing that
    /// makes port messages progress; there is no background thread or timer.
    pub(crate) fn pump(&self) -> usize {
        // Snapshot so a handler may create/close ports without invalidating us.
        let ports: Vec<PortRef> = self.inner.ports.borrow().values().cloned().collect();
        let mut delivered = 0usize;
        for port in ports {
            if port.closed.get() || !port.started.get() {
                continue;
            }
            let handler = match port.onmessage.borrow().clone() {
                Some(v) => v,
                None => continue,
            };
            let mut queue = std::mem::take(&mut *port.queue.borrow_mut());
            while let Some(msg) = queue.pop_front() {
                if port.closed.get() {
                    break;
                }
                let (data, ports) = match self.materialize(&msg) {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                match call_raw(&handler, Value::Undefined, vec![message_event(data, ports)]) {
                    Ok(_) => delivered += 1,
                    Err(_) => break,
                }
            }
        }
        delivered
    }

    // --- Introspection (mirrored by WorkerScheduler) -----------------------

    pub(crate) fn port_count(&self) -> usize {
        self.inner.ports.borrow().len()
    }

    pub(crate) fn port_pending(&self, id: u64) -> usize {
        self.inner
            .ports
            .borrow()
            .get(&id)
            .map(|p| p.queue.borrow().len())
            .unwrap_or(0)
    }

    pub(crate) fn port_started(&self, id: u64) -> bool {
        self.inner
            .ports
            .borrow()
            .get(&id)
            .map(|p| p.started.get())
            .unwrap_or(false)
    }

    pub(crate) fn port_closed(&self, id: u64) -> bool {
        self.inner
            .ports
            .borrow()
            .get(&id)
            .map(|p| p.closed.get())
            .unwrap_or(false)
    }

    pub(crate) fn port_peer(&self, id: u64) -> Option<u64> {
        self.inner
            .ports
            .borrow()
            .get(&id)
            .and_then(|p| p.peer.get())
    }
}
