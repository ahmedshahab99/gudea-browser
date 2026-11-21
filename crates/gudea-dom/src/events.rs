//! DOM events: event model, listener registry, and dispatch.
//!
//! This module implements a real event system over the arena DOM: events are
//! dispatched over the [`Document`] tree from the root down to the target
//! (capture), at the target, and back up (bubble), invoking listeners
//! registered on the nodes along the propagation path.
//!
//! # Coverage
//!
//! **Implemented and tested** ([`Event`], [`CustomEvent`], [`EventRegistry`],
//! [`EventRegistry::dispatch`], [`EventRegistry::dispatch_custom`]):
//!
//! - Event model: type string, `target`/`current_target`, [`EventPhase`],
//!   `bubbles`/`cancelable` flags, `default_prevented`, `timeStamp`
//!   ([`Event::time_stamp`]), [`Event::stop_propagation`],
//!   [`Event::stop_immediate_propagation`], [`Event::prevent_default`].
//! - [`CustomEvent`] with an [`EventDetail`] payload (see the simplification
//!   note below).
//! - Listener registry keyed by (`NodeId`, event type) with
//!   [`ListenerOptions`] `{ capture, once, passive }`; listeners are boxed
//!   closures ([`ListenerCallback`]) invoked with an [`EventContext`] that
//!   exposes the event, read access to the [`Document`], and registry
//!   mutation (add/remove listener).
//! - Passive listeners ([`ListenerOptions::passive`]): while a passive
//!   listener runs, [`Event::prevent_default`] is a no-op. The suppression is
//!   scoped to that single callback and restored afterwards.
//! - Full capture / at-target / bubble dispatch over the arena tree,
//!   including non-bubbling events, detached targets, and
//!   `stop_propagation` / `stop_immediate_propagation` semantics.
//! - `once` listeners auto-removed after invocation; `remove_listener` by
//!   [`ListenerId`], including from inside a running listener.
//! - [`Event::prevent_default`] / [`Event::default_prevented`].
//!
//! **Planned** (not implemented; documented, never faked):
//!
//! - Window/document special cases for the capture phase (e.g. capturing
//!   listeners at the document for events targeted at it).
//! - Focus / mouse / keyboard event hierarchies (`UIEvent`, `MouseEvent`,
//!   `KeyboardEvent`, …) and their legacy aliases (`mouseover`, …).
//! - Default actions (e.g. link navigation, form submission) —
//!   `prevent_default` only sets the flag here; the engine performs (or
//!   skips) default actions later.
//! - The `signal` (AbortSignal) listener option and `once` listener snapshots
//!   per the exact DOM spec wording. (`passive` is implemented; see above.)
//! - Trusted / untrusted flag (`isTrusted`) for synthetic events.
//! - `relatedTarget`, retargeting across shadow trees (no shadow DOM yet).
//! - Window/document special mutation/animation event hooks (see
//!   `documentation/status.md`). Mutation observers and ranges now live in
//!   their own modules (`mutation`, `range`), re-exported from the crate root.
//!
//! # Documented simplifications
//!
//! - **Event detail**: the DOM allows arbitrary JavaScript values as
//!   `CustomEvent.detail`. GUDEA is engine-side Rust, so [`EventDetail`] is a
//!   small value enum (`None` / `Text` / `Number` / `Bool`).
//! - **`timeStamp`**: [`Event::time_stamp`] is milliseconds since the UNIX
//!   epoch (via `std::time::SystemTime`), not milliseconds since a document
//!   time origin. It is set when the event is constructed.
//! - **Snapshot semantics during dispatch** (safe, deterministic, and
//!   stricter than browsers):
//!   - The set of listeners that can fire is snapshotted when dispatch
//!     starts. Listeners added during the dispatch (even via
//!     [`EventContext::add_listener`]) do **not** fire in that dispatch.
//!   - A listener removed during the dispatch (via
//!     [`EventRegistry::remove_listener`] or [`EventContext::remove_listener`])
//!     does **not** fire if it has not been invoked yet; a listener that is
//!     currently running always finishes.
//!   - `once` listeners are removed immediately after their invocation
//!     returns, even if they removed themselves.
//!   - A listener that is currently executing is never re-entered by a
//!     nested dispatch.
//! - **Propagation flags**: `stop_propagation` / `stop_immediate_propagation`
//!   flags are cleared when a dispatch starts and ends (as in the DOM);
//!   `default_prevented` persists across dispatches (as in the DOM).
//! - Event type matching is case-sensitive, as in the DOM.
//!
//! All code in this module is `std`-only and contains no `unsafe`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::document::Document;
use crate::node::NodeId;

/// The phase of event dispatch.
///
/// Corresponds to the DOM `EventPhase` constants. [`EventPhase::None`] is the
/// state before dispatch starts and after it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPhase {
    /// Not currently dispatched.
    None,
    /// Capture phase: root towards the target (excluding the target).
    Capturing,
    /// At-target phase: the event is being dispatched at its target.
    AtTarget,
    /// Bubble phase: target's parent towards the root.
    Bubbling,
}

/// Initialization flags for [`Event::new`].
#[derive(Debug, Clone, Copy, Default)]
pub struct EventInit {
    /// Whether the event participates in the bubble phase.
    pub bubbles: bool,
    /// Whether [`Event::prevent_default`] is allowed to set
    /// [`Event::default_prevented`].
    pub cancelable: bool,
}

/// A DOM event.
///
/// Events are values: construct one, then dispatch it with
/// [`EventRegistry::dispatch`] (or [`EventRegistry::dispatch_custom`] for
/// [`CustomEvent`]). Fields mirror the DOM `Event` interface; see the module
/// docs for documented simplifications.
#[derive(Debug)]
pub struct Event {
    event_type: String,
    target: Option<NodeId>,
    current_target: Option<NodeId>,
    phase: EventPhase,
    bubbles: bool,
    cancelable: bool,
    default_prevented: bool,
    propagation_stopped: bool,
    immediate_stopped: bool,
    /// Set only while a passive listener's callback is running; makes
    /// `prevent_default` a no-op for the duration of that callback.
    suppress_prevent_default: bool,
    time_stamp: u64,
    dispatching: bool,
}

impl Event {
    /// Creates a new event with the given type and init flags.
    ///
    /// `timeStamp` ([`Event::time_stamp`]) is stamped at construction.
    pub fn new(event_type: &str, init: EventInit) -> Self {
        Event {
            event_type: event_type.to_string(),
            target: None,
            current_target: None,
            phase: EventPhase::None,
            bubbles: init.bubbles,
            cancelable: init.cancelable,
            default_prevented: false,
            propagation_stopped: false,
            immediate_stopped: false,
            suppress_prevent_default: false,
            time_stamp: now_millis(),
            dispatching: false,
        }
    }

    /// The event type string (DOM `type`). Matching is case-sensitive.
    pub fn event_type(&self) -> &str {
        &self.event_type
    }

    /// The node the event was dispatched at, or `None` before dispatch.
    pub fn target(&self) -> Option<NodeId> {
        self.target
    }

    /// The node whose listener list is currently running, or `None` outside
    /// of a listener invocation.
    pub fn current_target(&self) -> Option<NodeId> {
        self.current_target
    }

    /// The current dispatch phase.
    pub fn phase(&self) -> EventPhase {
        self.phase
    }

    /// Whether the event bubbles.
    pub fn bubbles(&self) -> bool {
        self.bubbles
    }

    /// Whether [`Event::prevent_default`] can cancel the event.
    pub fn cancelable(&self) -> bool {
        self.cancelable
    }

    /// Whether [`Event::prevent_default`] was called on a cancelable event.
    ///
    /// The flag persists across dispatches, matching the DOM. Actual default
    /// actions are engine-side and **Planned** (see module docs).
    pub fn default_prevented(&self) -> bool {
        self.default_prevented
    }

    /// Whether [`Event::stop_propagation`] or
    /// [`Event::stop_immediate_propagation`] was called during the current
    /// dispatch. Cleared when a dispatch starts and ends.
    pub fn propagation_stopped(&self) -> bool {
        self.propagation_stopped
    }

    /// Milliseconds since the UNIX epoch when the event was constructed
    /// (DOM `timeStamp`; see module docs for the simplification).
    pub fn time_stamp(&self) -> u64 {
        self.time_stamp
    }

    /// Prevents the event from reaching any nodes beyond the current one's
    /// remaining phase: the current node's remaining listeners still run
    /// (unless [`Event::stop_immediate_propagation`] was used), but later
    /// phases and nodes are skipped.
    pub fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    /// Like [`Event::stop_propagation`], but also stops the remaining
    /// listeners on the current node.
    pub fn stop_immediate_propagation(&mut self) {
        self.propagation_stopped = true;
        self.immediate_stopped = true;
    }

    /// Requests cancellation of the event's default action.
    ///
    /// Sets [`Event::default_prevented`] only when the event is cancelable
    /// **and** no passive listener callback is currently running. The default
    /// action itself is engine-side and **Planned**.
    pub fn prevent_default(&mut self) {
        if self.cancelable && !self.suppress_prevent_default {
            self.default_prevented = true;
        }
    }

    /// Whether `prevent_default` is currently suppressed because a passive
    /// listener is running. Useful for tests and diagnostics.
    pub fn in_passive_listener(&self) -> bool {
        self.suppress_prevent_default
    }
}

/// The payload of a [`CustomEvent`].
///
/// **Documented simplification:** the DOM allows arbitrary JavaScript values
/// as `CustomEvent.detail`; GUDEA uses a small engine-side value enum instead.
#[derive(Debug, Clone, PartialEq)]
pub enum EventDetail {
    /// No detail.
    None,
    /// A UTF-8 text payload.
    Text(String),
    /// A numeric payload.
    Number(f64),
    /// A boolean payload.
    Bool(bool),
}

/// A [`Event`] carrying an [`EventDetail`] payload (DOM `CustomEvent`).
///
/// Dispatch with [`EventRegistry::dispatch_custom`]; listeners read the
/// payload via [`EventContext::detail`].
#[derive(Debug)]
pub struct CustomEvent {
    event: Event,
    detail: EventDetail,
}

impl CustomEvent {
    /// Creates a non-bubbling, non-cancelable custom event.
    pub fn new(event_type: &str, detail: EventDetail) -> Self {
        Self::with_init(event_type, EventInit::default(), detail)
    }

    /// Creates a custom event with the given init flags and detail.
    pub fn with_init(event_type: &str, init: EventInit, detail: EventDetail) -> Self {
        CustomEvent {
            event: Event::new(event_type, init),
            detail,
        }
    }

    /// The event part of this custom event.
    pub fn event(&self) -> &Event {
        &self.event
    }

    /// The event part of this custom event, mutably (e.g. to call
    /// [`Event::stop_propagation`] before dispatch).
    pub fn event_mut(&mut self) -> &mut Event {
        &mut self.event
    }

    /// The detail payload.
    pub fn detail(&self) -> &EventDetail {
        &self.detail
    }
}

impl std::ops::Deref for CustomEvent {
    type Target = Event;
    fn deref(&self) -> &Event {
        &self.event
    }
}

impl std::ops::DerefMut for CustomEvent {
    fn deref_mut(&mut self) -> &mut Event {
        &mut self.event
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Stable identifier of a registered listener, returned by
/// [`EventRegistry::add_listener`] and used by
/// [`EventRegistry::remove_listener`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListenerId(u64);

impl core::fmt::Display for ListenerId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "listener#{}", self.0)
    }
}

/// Per-listener registration options (DOM `AddEventListenerOptions` subset).
///
/// **Planned:** `signal` (AbortSignal); see module docs.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListenerOptions {
    /// `true` registers for the capture phase, `false` for the bubble phase.
    ///
    /// At the event target both kinds fire, in registration order.
    pub capture: bool,
    /// `true` removes the listener automatically after its first invocation.
    pub once: bool,
    /// `true` makes [`Event::prevent_default`] a no-op while this listener
    /// runs. The flag is scoped to the callback and restored afterwards.
    pub passive: bool,
}

impl ListenerOptions {
    /// Creates default options: bubble phase, not `once`, not passive.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates capture-phase options.
    pub fn capture() -> Self {
        ListenerOptions {
            capture: true,
            once: false,
            passive: false,
        }
    }

    /// Creates bubble-phase `once` options.
    pub fn once() -> Self {
        ListenerOptions {
            capture: false,
            once: true,
            passive: false,
        }
    }

    /// Creates bubble-phase passive options.
    pub fn passive() -> Self {
        ListenerOptions {
            capture: false,
            once: false,
            passive: true,
        }
    }

    /// Creates capture-phase passive options.
    pub fn passive_capture() -> Self {
        ListenerOptions {
            capture: true,
            once: false,
            passive: true,
        }
    }

    /// Returns these options with `passive` set to `true`.
    pub fn as_passive(mut self) -> Self {
        self.passive = true;
        self
    }
}

/// The callback type of a registered listener.
///
/// Listeners are boxed closures invoked with an [`EventContext`] that exposes
/// the event (mutably), read access to the [`Document`], and registry
/// mutations (add/remove listener) that are safe during dispatch.
pub type ListenerCallback = Box<dyn FnMut(&mut EventContext)>;

/// What a listener observes and may act on during dispatch.
///
/// The context is created per listener invocation and gives access to:
///
/// - the event itself ([`EventContext::event`], [`EventContext::event_mut`]),
/// - read access to the [`Document`] the event propagates over
///   ([`EventContext::document`]),
/// - the [`EventDetail`] payload when a [`CustomEvent`] was dispatched
///   ([`EventContext::detail`]),
/// - registry mutations ([`EventContext::add_listener`],
///   [`EventContext::remove_listener`]), which are honored safely even
///   mid-dispatch (see the module docs' snapshot semantics).
pub struct EventContext<'a> {
    event: &'a mut Event,
    detail: Option<&'a EventDetail>,
    document: &'a Document,
    registry: &'a mut EventRegistry,
}

impl<'a> EventContext<'a> {
    /// The event being dispatched.
    pub fn event(&self) -> &Event {
        self.event
    }

    /// The event being dispatched, mutably (e.g. `stop_propagation`,
    /// `prevent_default`).
    pub fn event_mut(&mut self) -> &mut Event {
        self.event
    }

    /// Read access to the document the event propagates over.
    pub fn document(&self) -> &Document {
        self.document
    }

    /// The detail payload of a dispatched [`CustomEvent`], if any.
    pub fn detail(&self) -> Option<&EventDetail> {
        self.detail
    }

    /// Registers a listener during dispatch.
    ///
    /// Due to snapshot semantics the new listener does not fire in the
    /// dispatch that is currently running. Returns its [`ListenerId`].
    pub fn add_listener(
        &mut self,
        node: NodeId,
        event_type: &str,
        options: ListenerOptions,
        listener: impl FnMut(&mut EventContext) + 'static,
    ) -> ListenerId {
        self.registry
            .add_listener(node, event_type, options, listener)
    }

    /// Removes a listener during dispatch.
    ///
    /// Returns `true` if the listener existed. If it had not been invoked
    /// yet in the current dispatch, it will not fire (snapshot semantics:
    /// the running listener itself always finishes).
    pub fn remove_listener(&mut self, id: ListenerId) -> bool {
        self.registry.remove_listener(id)
    }
}

/// Errors returned by [`EventRegistry::dispatch`] and
/// [`EventRegistry::dispatch_custom`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchError {
    /// The target node does not exist in the document.
    UnknownTarget(NodeId),
    /// The event is already being dispatched (re-entrant dispatch of an
    /// event that is in flight is rejected).
    AlreadyDispatching,
}

impl core::fmt::Display for DispatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DispatchError::UnknownTarget(id) => write!(f, "unknown dispatch target {}", id),
            DispatchError::AlreadyDispatching => {
                write!(f, "event is already being dispatched")
            }
        }
    }
}

impl std::error::Error for DispatchError {}

struct ListenerEntry {
    id: ListenerId,
    node: NodeId,
    event_type: String,
    options: ListenerOptions,
    /// `None` only while this listener is executing (taken out so the
    /// callback can mutate the registry without aliasing).
    callback: Option<ListenerCallback>,
}

/// Registry of DOM event listeners, keyed by (`NodeId`, event type).
///
/// The registry is standalone: it borrows the [`Document`] only during
/// dispatch, so callbacks get `&mut Event`-style access without `unsafe` or
/// interior mutability. See the module docs for dispatch and snapshot
/// semantics.
#[derive(Default)]
pub struct EventRegistry {
    listeners: Vec<ListenerEntry>,
    next_id: u64,
}

impl EventRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `listener` for `event_type` on `node` and returns its id.
    ///
    /// Multiple listeners may be registered for the same (node, type); they
    /// fire in registration order. The same closure may be registered for
    /// several nodes by registering it separately for each.
    pub fn add_listener(
        &mut self,
        node: NodeId,
        event_type: &str,
        options: ListenerOptions,
        listener: impl FnMut(&mut EventContext) + 'static,
    ) -> ListenerId {
        let id = ListenerId(self.next_id);
        self.next_id += 1;
        self.listeners.push(ListenerEntry {
            id,
            node,
            event_type: event_type.to_string(),
            options,
            callback: Some(Box::new(listener)),
        });
        id
    }

    /// Removes the listener with the given id.
    ///
    /// Returns `true` if such a listener existed. Safe to call at any time,
    /// including from inside a running listener (see module docs).
    pub fn remove_listener(&mut self, id: ListenerId) -> bool {
        match self.listeners.iter().position(|e| e.id == id) {
            Some(pos) => {
                self.listeners.remove(pos);
                true
            }
            None => false,
        }
    }

    /// Number of currently registered listeners (all nodes, all types).
    pub fn listener_count(&self) -> usize {
        self.listeners.len()
    }

    /// Number of currently registered listeners for (`node`, `event_type`).
    pub fn listener_count_for(&self, node: NodeId, event_type: &str) -> usize {
        self.listeners
            .iter()
            .filter(|e| e.node == node && e.event_type == event_type)
            .count()
    }

    /// Dispatches `event` at `target` over `document`.
    ///
    /// Runs the capture phase (root -> parent of target), the at-target
    /// phase, and — when [`Event::bubbles`] — the bubble phase (parent of
    /// target -> root). Listeners registered with `capture: true` fire in the
    /// capture phase; `capture: false` in the bubble phase; at the target
    /// both fire in registration order.
    ///
    /// Honors [`Event::stop_propagation`] (the current node's listener list
    /// finishes, later nodes/phases are skipped),
    /// [`Event::stop_immediate_propagation`] (the current list stops too)
    /// and [`Event::prevent_default`].
    ///
    /// Snapshot semantics apply to listeners registered or removed while
    /// the dispatch is running — see the module docs.
    ///
    /// For a detached target the propagation path is the target's own
    /// detached chain (or just the target), so effectively only the
    /// at-target phase fires.
    pub fn dispatch(
        &mut self,
        document: &Document,
        event: &mut Event,
        target: NodeId,
    ) -> Result<(), DispatchError> {
        self.dispatch_inner(document, event, None, target)
    }

    /// Dispatches a [`CustomEvent`] at `target` over `document`.
    ///
    /// Identical to [`EventRegistry::dispatch`], but listeners can read the
    /// detail payload via [`EventContext::detail`].
    pub fn dispatch_custom(
        &mut self,
        document: &Document,
        event: &mut CustomEvent,
        target: NodeId,
    ) -> Result<(), DispatchError> {
        let CustomEvent { event, detail } = event;
        self.dispatch_inner(document, event, Some(&*detail), target)
    }

    fn dispatch_inner(
        &mut self,
        document: &Document,
        event: &mut Event,
        detail: Option<&EventDetail>,
        target: NodeId,
    ) -> Result<(), DispatchError> {
        if !document.contains(target) {
            return Err(DispatchError::UnknownTarget(target));
        }
        if event.dispatching {
            return Err(DispatchError::AlreadyDispatching);
        }

        // Propagation path, root -> target, via Document::parent.
        let mut path = vec![target];
        let mut cursor = target;
        while let Some(parent) = document.parent(cursor) {
            path.push(parent);
            cursor = parent;
        }
        path.reverse();

        // Snapshot the candidate listeners in registration order. Listeners
        // added later during this dispatch are not part of it (snapshot
        // semantics); listeners removed later are skipped at invocation.
        // (listener id, node, capture, passive)
        let snapshot: Vec<(ListenerId, NodeId, bool, bool)> = self
            .listeners
            .iter()
            .filter(|e| e.event_type == event.event_type)
            .map(|e| (e.id, e.node, e.options.capture, e.options.passive))
            .collect();

        event.target = Some(target);
        event.dispatching = true;
        event.propagation_stopped = false;
        event.immediate_stopped = false;

        // Capture phase: root -> parent of target, capture listeners only.
        if path.len() > 1 {
            for &node in &path[..path.len() - 1] {
                self.invoke_node(
                    document,
                    event,
                    detail,
                    node,
                    EventPhase::Capturing,
                    Some(true),
                    &snapshot,
                );
                if event.propagation_stopped {
                    break;
                }
            }
        }
        // At-target phase: all listeners of the target, in registration order.
        if !event.propagation_stopped {
            self.invoke_node(
                document,
                event,
                detail,
                target,
                EventPhase::AtTarget,
                None,
                &snapshot,
            );
        }
        // Bubble phase: parent of target -> root, bubble listeners only.
        if event.bubbles && !event.propagation_stopped {
            for &node in path[..path.len() - 1].iter().rev() {
                self.invoke_node(
                    document,
                    event,
                    detail,
                    node,
                    EventPhase::Bubbling,
                    Some(false),
                    &snapshot,
                );
                if event.propagation_stopped {
                    break;
                }
            }
        }

        event.phase = EventPhase::None;
        event.current_target = None;
        event.dispatching = false;
        // DOM semantics: stop flags are per-dispatch; default_prevented persists.
        event.propagation_stopped = false;
        event.immediate_stopped = false;
        Ok(())
    }

    /// Invokes the snapshotted listeners registered on one node.
    ///
    /// `capture_filter`: `Some(true)` only capture listeners, `Some(false)`
    /// only bubble listeners, `None` both (at-target).
    #[allow(clippy::too_many_arguments)]
    fn invoke_node(
        &mut self,
        document: &Document,
        event: &mut Event,
        detail: Option<&EventDetail>,
        node: NodeId,
        phase: EventPhase,
        capture_filter: Option<bool>,
        snapshot: &[(ListenerId, NodeId, bool, bool)],
    ) {
        event.current_target = Some(node);
        event.phase = phase;
        for &(id, listener_node, capture, passive) in snapshot {
            if listener_node != node {
                continue;
            }
            if let Some(want) = capture_filter {
                if capture != want {
                    continue;
                }
            }
            // Skip listeners removed since the snapshot; take the callback
            // out so the listener can mutate the registry while running.
            let Some(pos) = self.listeners.iter().position(|e| e.id == id) else {
                continue;
            };
            let Some(mut callback) = self.listeners[pos].callback.take() else {
                continue;
            };
            let once = self.listeners[pos].options.once;
            {
                let mut ctx = EventContext {
                    event: &mut *event,
                    detail,
                    document,
                    registry: self,
                };
                // Suppress `prevent_default` only for the duration of a
                // passive listener's callback, then restore the previous
                // state (e.g. a nested dispatch on the same event).
                let previous = ctx.event.suppress_prevent_default;
                ctx.event.suppress_prevent_default = passive;
                callback(&mut ctx);
                ctx.event.suppress_prevent_default = previous;
            }
            if once {
                // Auto-remove `once` listeners after invocation (safe even
                // when the listener removed or re-added itself).
                if let Some(pos) = self.listeners.iter().position(|e| e.id == id) {
                    self.listeners.remove(pos);
                }
            } else if let Some(entry) = self.listeners.iter_mut().find(|e| e.id == id) {
                // Put the callback back unless the listener removed itself.
                entry.callback = Some(callback);
            }
            if event.immediate_stopped {
                break;
            }
        }
    }
}
