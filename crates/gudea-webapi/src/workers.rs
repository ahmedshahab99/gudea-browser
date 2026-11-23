//! Deterministic Web Workers *data model* — no real threads, no event loop.
//!
//! This module models the observable, testable part of the Web Workers API
//! without creating any OS thread, using wall-clock time, or running JS
//! asynchronously. Everything happens when the embedding code explicitly calls
//! [`WorkerScheduler::pump_worker`]:
//!
//! 1. `new Worker(source)` (on an owner [`Runtime`] with a
//!    [`WorkerScheduler`] installed) allocates a worker record and copies the
//!    source into it. A registered script specifier may be used instead of
//!    inline source.
//! 2. `worker.postMessage(value)` structured-clones `value` using the *same*
//!    routine as the owner's `structuredClone` and appends the copy to that
//!    worker's bounded inbound queue. The original JS value is never shared.
//! 3. `pump_worker(id)` creates a **fresh** worker `Runtime`, installs the
//!    worker globals, evaluates the worker script (which registers
//!    `onmessage`), then invokes that handler once for each queued inbound
//!    message in FIFO order. A message the worker sends with `postMessage` is
//!    structured-cloned into the worker's bounded outbound queue; after each
//!    message the scheduler clones those replies into the owner's value space
//!    and calls the owner's `onmessage` with a `{ data }` event object.
//! 4. `worker.terminate()` (owner side) or `close()` (worker side) sets a
//!    sticky `terminated` flag. Terminated workers reject further messages and
//!    are never pumped again. The flag itself is observable as data through
//!    `worker.terminated` and [`WorkerScheduler::is_terminated`].
//!
//! Because the worker script is re-evaluated in a fresh Runtime on every pump,
//! top-level JS state does **not** survive between pumps. The durable state is
//! the Rust-side data model: source, queues, owner handler, captured worker
//! console and the terminated flag. `onmessage` registration is copied into
//! that model, so a handler persists across pumps even though its defining
//! environment is rebuilt.
//!
//! # Bounds (and what they cannot do)
//!
//! [`WorkerLimits`] bounds each queue and the script's **step count**. Steps are
//! counted statically as AST statement nodes in the worker script, plus one
//! step per delivered message. This is a deterministic, pre-evaluation check:
//! the interpreter has no mid-execution interruption API, so a tight loop
//! *inside a single handler* cannot be preempted here. The bound prevents
//! unbounded script/program size and unbounded per-pump message fan-out; it is
//! not a preemptive instruction counter. Queue overflow is reported before a
//! message is enqueued, so data is never silently dropped.

use crate::messaging::{message_event, parse_transfer_list, MessageRegistry, WireMessage};
use crate::runtime::{get_prop, native, set_accessor, set_data, type_error};
use crate::Runtime;
use gudea_javascript::ast::{CatchClause, Stmt, SwitchCase};
use gudea_javascript::interp::call_raw;
use gudea_javascript::value::{JsObject, Value};
use gudea_javascript::{parse_script, JsError, Program};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;

/// Default bounds for a worker: 256 queued messages per direction and 10_000
/// script steps (AST statements + one step per pumped message).
pub const DEFAULT_MAX_QUEUE: usize = 256;
/// Default script step budget (see [`WorkerLimits`]).
pub const DEFAULT_MAX_STEPS: u64 = 10_000;

/// Deterministic resource bounds for one worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerLimits {
    /// Maximum number of messages in each of the inbound and outbound queues.
    pub max_queue: usize,
    /// Maximum AST statement count of the worker script plus per-pump messages.
    pub max_steps: u64,
}

impl Default for WorkerLimits {
    fn default() -> Self {
        Self {
            max_queue: DEFAULT_MAX_QUEUE,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }
}

/// Errors surfaced by the worker data model.
#[derive(Debug)]
pub enum WorkerError {
    /// No worker with this id is registered.
    UnknownWorker(u64),
    /// A `{ specifier: ... }` constructor argument was not registered.
    UnknownSpecifier(String),
    /// The worker has been terminated (by `terminate()` or `close()`).
    Terminated(u64),
    /// A bounded queue was full.
    QueueFull {
        worker: u64,
        queue: &'static str,
        limit: usize,
    },
    /// The worker script exceeded the configured step budget.
    StepLimit { worker: u64, steps: u64, limit: u64 },
    /// The worker source failed to parse.
    Syntax(String),
    /// The `Worker` argument was neither source text nor a valid descriptor.
    InvalidSource,
    /// A JS callback (worker `onmessage` or owner `onmessage`) failed.
    JavaScript(JsError),
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerError::UnknownWorker(id) => write!(f, "unknown worker {id}"),
            WorkerError::UnknownSpecifier(s) => {
                write!(f, "no worker script registered as {s:?}")
            }
            WorkerError::Terminated(id) => write!(f, "worker {id} is terminated"),
            WorkerError::QueueFull {
                worker,
                queue,
                limit,
            } => write!(f, "worker {worker} {queue} queue is full (limit {limit})"),
            WorkerError::StepLimit {
                worker,
                steps,
                limit,
            } => write!(
                f,
                "worker {worker} script step limit exceeded: {steps} > {limit}"
            ),
            WorkerError::Syntax(msg) => write!(f, "worker script syntax error: {msg}"),
            WorkerError::InvalidSource => write!(
                f,
                "Worker expects source text, a registered specifier, or a descriptor object"
            ),
            WorkerError::JavaScript(e) => write!(f, "worker JavaScript error: {e}"),
        }
    }
}

impl std::error::Error for WorkerError {}

impl From<JsError> for WorkerError {
    fn from(e: JsError) -> Self {
        WorkerError::JavaScript(e)
    }
}

/// Observable result of one [`WorkerScheduler::pump_worker`] call.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PumpResult {
    pub worker_id: u64,
    /// Inbound messages whose `onmessage` handler ran in this pump.
    pub messages_run: usize,
    /// Outbound messages delivered to the owner's `onmessage` in this pump.
    pub replies_delivered: usize,
    /// Static step count of the worker script (not including per-message steps).
    pub steps: u64,
    /// Whether the worker became terminated during this pump.
    pub worker_terminated: bool,
}

/// Rust-side state of one worker. All JS-facing handles hold an `Rc` to it.
struct WorkerCore {
    id: u64,
    specifier: Option<String>,
    source: String,
    inbound: RefCell<VecDeque<WireMessage>>,
    outbound: RefCell<VecDeque<WireMessage>>,
    /// Shared registry of host objects (message ports), so transfers use the
    /// same structured-clone machinery on both sides of every boundary.
    registry: MessageRegistry,
    /// Owner-side `worker.onmessage` callback.
    onmessage: RefCell<Option<Value>>,
    /// Worker-side `onmessage` / `self.onmessage` callback.
    worker_handler: Rc<RefCell<Option<Value>>>,
    terminated: Cell<bool>,
    console: Rc<RefCell<Vec<String>>>,
    limits: WorkerLimits,
    steps: u64,
}

type WorkerRef = Rc<WorkerCore>;

struct SchedulerInner {
    workers: RefCell<HashMap<u64, WorkerRef>>,
    scripts: RefCell<HashMap<String, String>>,
    next_id: Cell<u64>,
    limits: WorkerLimits,
    /// One messaging registry shared by the owner and all worker Runtimes.
    messaging: MessageRegistry,
}

/// The injected, deterministic scheduler. It owns all worker records and is
/// the only thing that can make a worker make progress. Cloning a scheduler
/// shares the same records.
#[derive(Clone)]
pub struct WorkerScheduler {
    inner: Rc<SchedulerInner>,
}

impl Default for WorkerScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerScheduler {
    /// A scheduler with [`WorkerLimits::default`].
    pub fn new() -> Self {
        Self::with_limits(WorkerLimits::default())
    }

    /// A scheduler whose workers use `limits`. Zero values are raised to one
    /// so a worker can never be created with a permanently unusable budget.
    pub fn with_limits(limits: WorkerLimits) -> Self {
        let limits = WorkerLimits {
            max_queue: limits.max_queue.max(1),
            max_steps: limits.max_steps.max(1),
        };
        Self {
            inner: Rc::new(SchedulerInner {
                workers: RefCell::new(HashMap::new()),
                scripts: RefCell::new(HashMap::new()),
                next_id: Cell::new(1),
                limits,
                messaging: MessageRegistry::new(),
            }),
        }
    }

    /// Bounds applied to workers created by this scheduler.
    pub fn limits(&self) -> WorkerLimits {
        self.inner.limits
    }

    /// Register a named worker script. `new Worker("name")` (or
    /// `new Worker({ specifier: "name" })`) then resolves to this source.
    pub fn register_script(
        &self,
        specifier: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<(), WorkerError> {
        let specifier = specifier.into();
        if specifier.is_empty() {
            return Err(WorkerError::UnknownSpecifier(specifier));
        }
        self.inner
            .scripts
            .borrow_mut()
            .insert(specifier, source.into());
        Ok(())
    }

    /// Remove a previously registered script. Returns whether one existed.
    pub fn remove_script(&self, specifier: &str) -> bool {
        self.inner.scripts.borrow_mut().remove(specifier).is_some()
    }

    /// Source registered under `specifier`, if any.
    pub fn script(&self, specifier: &str) -> Option<String> {
        self.inner.scripts.borrow().get(specifier).cloned()
    }

    /// Install the `Worker` constructor into an owner Runtime (and mirror it on
    /// `window`). Call this as early as possible, before owner scripts run.
    pub fn install(&self, runtime: &mut Runtime) {
        let scheduler = self.clone();
        let ctor = native("Worker", move |_, args| {
            let core = scheduler.construct(args.first()).map_err(error_to_js)?;
            Ok(make_owner_worker_value(&scheduler, core))
        });
        runtime.install_host_value("Worker", ctor);
        let (channel, port_ctor) = self.inner.messaging.globals();
        runtime.install_host_value("MessageChannel", channel);
        runtime.install_host_value("MessagePort", port_ctor);
    }

    /// Install into a Runtime and return the same scheduler (builder style).
    pub fn installed_in(self, runtime: &mut Runtime) -> Self {
        self.install(runtime);
        self
    }

    /// Ids of all workers created by this scheduler, in creation order.
    pub fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.inner.workers.borrow().keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Number of registered workers.
    pub fn worker_count(&self) -> usize {
        self.inner.workers.borrow().len()
    }

    // --- MessageChannel / MessagePort --------------------------------------

    /// Create a fresh pair of linked port JS values from Rust (`port1`,
    /// `port2`). The equivalent from a script is `new MessageChannel()`.
    pub fn create_channel(&self) -> (Value, Value) {
        let (a, b) = self.inner.messaging.create_channel();
        (
            self.inner.messaging.make_port_value(&a),
            self.inner.messaging.make_port_value(&b),
        )
    }

    /// Deliver all queued messages on started message ports. Returns the
    /// number of `onmessage` invocations. Worker pumps also do this.
    pub fn pump_messages(&self) -> usize {
        self.inner.messaging.pump()
    }

    /// Number of live message ports created through this scheduler.
    pub fn port_count(&self) -> usize {
        self.inner.messaging.port_count()
    }

    /// Number of queued messages for port `id`.
    pub fn port_pending(&self, id: u64) -> usize {
        self.inner.messaging.port_pending(id)
    }

    /// Whether port `id` has been started (explicitly or by setting onmessage).
    pub fn port_started(&self, id: u64) -> bool {
        self.inner.messaging.port_started(id)
    }

    /// Whether port `id` has been closed.
    pub fn port_closed(&self, id: u64) -> bool {
        self.inner.messaging.port_closed(id)
    }

    /// The linked peer id of port `id`, if it has one.
    pub fn port_peer(&self, id: u64) -> Option<u64> {
        self.inner.messaging.port_peer(id)
    }

    fn core(&self, id: u64) -> Result<WorkerRef, WorkerError> {
        self.inner
            .workers
            .borrow()
            .get(&id)
            .cloned()
            .ok_or(WorkerError::UnknownWorker(id))
    }

    /// Worker source string as stored by the data model.
    pub fn source(&self, id: u64) -> Result<String, WorkerError> {
        Ok(self.core(id)?.source.clone())
    }

    /// Registered specifier, or `None` for inline source.
    pub fn specifier(&self, id: u64) -> Result<Option<String>, WorkerError> {
        Ok(self.core(id)?.specifier.clone())
    }

    /// Sticky terminated flag.
    pub fn is_terminated(&self, id: u64) -> Result<bool, WorkerError> {
        Ok(self.core(id)?.terminated.get())
    }

    /// Lines logged by this worker's `console`, captured separately from the
    /// owner Runtime's console.
    pub fn worker_console(&self, id: u64) -> Result<Vec<String>, WorkerError> {
        Ok(self.core(id)?.console.borrow().clone())
    }

    /// Number of messages still waiting to be delivered to the worker.
    pub fn pending_inbound(&self, id: u64) -> Result<usize, WorkerError> {
        Ok(self.core(id)?.inbound.borrow().len())
    }

    /// Number of worker replies not yet delivered to the owner.
    pub fn pending_outbound(&self, id: u64) -> Result<usize, WorkerError> {
        Ok(self.core(id)?.outbound.borrow().len())
    }

    /// Static AST statement count of the worker script.
    pub fn script_steps(&self, id: u64) -> Result<u64, WorkerError> {
        Ok(self.core(id)?.steps)
    }

    /// Structured-clone `value` into a worker's inbound queue from Rust.
    /// The JS-facing equivalent is `worker.postMessage(value)`.
    pub fn post_message(&self, id: u64, value: &Value) -> Result<(), WorkerError> {
        self.post_message_with_transfer(id, value, &[])
    }

    /// As [`WorkerScheduler::post_message`], with named port handles to
    /// transfer (for example `&["port:0"]`). The JS equivalent is
    /// `worker.postMessage(value, ["port:0"])`.
    pub fn post_message_with_transfer(
        &self,
        id: u64,
        value: &Value,
        transfer: &[String],
    ) -> Result<(), WorkerError> {
        let core = self.core(id)?;
        enqueue(&core, true, value, transfer)
    }

    /// Terminate a worker from Rust (same sticky flag as `worker.terminate()`).
    /// Queues are left intact as data for inspection but will never be pumped.
    pub fn terminate(&self, id: u64) -> Result<(), WorkerError> {
        let core = self.core(id)?;
        core.terminated.set(true);
        Ok(())
    }

    /// Resolve the `Worker` constructor argument to source + optional specifier.
    fn resolve_source(&self, arg: Option<&Value>) -> Result<(String, Option<String>), WorkerError> {
        match arg {
            Some(Value::String(s)) => {
                let text: &str = s.as_ref();
                if let Some(source) = self.inner.scripts.borrow().get(text) {
                    Ok((source.clone(), Some(text.to_string())))
                } else {
                    // A bare string is inline source unless it names a script.
                    Ok((text.to_string(), None))
                }
            }
            Some(Value::Object(o)) => {
                let obj = Value::Object(o.clone());
                let specifier = get_prop(&obj, "specifier");
                let source = get_prop(&obj, "source");
                if !specifier.is_undefined() && !specifier.is_null() {
                    let name = specifier.to_js_string().map_err(WorkerError::JavaScript)?;
                    let source = self
                        .inner
                        .scripts
                        .borrow()
                        .get(&name)
                        .cloned()
                        .ok_or_else(|| WorkerError::UnknownSpecifier(name.clone()))?;
                    Ok((source, Some(name)))
                } else if !source.is_undefined() && !source.is_null() {
                    Ok((
                        source.to_js_string().map_err(WorkerError::JavaScript)?,
                        None,
                    ))
                } else {
                    Err(WorkerError::InvalidSource)
                }
            }
            _ => Err(WorkerError::InvalidSource),
        }
    }

    fn construct(&self, arg: Option<&Value>) -> Result<WorkerRef, WorkerError> {
        let (source, specifier) = self.resolve_source(arg)?;
        let program = parse_script(&source).map_err(|e| WorkerError::Syntax(e.to_string()))?;
        let steps = count_program(&program);
        let id = self.inner.next_id.get();
        if steps > self.inner.limits.max_steps {
            return Err(WorkerError::StepLimit {
                worker: id,
                steps,
                limit: self.inner.limits.max_steps,
            });
        }
        self.inner.next_id.set(id + 1);
        let core = Rc::new(WorkerCore {
            id,
            specifier,
            source,
            inbound: RefCell::new(VecDeque::new()),
            outbound: RefCell::new(VecDeque::new()),
            registry: self.inner.messaging.clone(),
            onmessage: RefCell::new(None),
            worker_handler: Rc::new(RefCell::new(None)),
            terminated: Cell::new(false),
            console: Rc::new(RefCell::new(Vec::new())),
            limits: self.inner.limits,
            steps,
        });
        self.inner.workers.borrow_mut().insert(id, core.clone());
        Ok(core)
    }

    /// Run this worker's queued messages, FIFO, in a fresh Runtime. Returns
    /// counters describing exactly what happened. This is the **only** way a
    /// worker makes progress; there is no background thread or timer.
    pub fn pump_worker(&self, id: u64) -> Result<PumpResult, WorkerError> {
        let core = self.core(id)?;
        if core.terminated.get() {
            return Err(WorkerError::Terminated(id));
        }

        let program = parse_script(&core.source).map_err(|e| WorkerError::Syntax(e.to_string()))?;
        let steps = count_program(&program);
        if steps > core.limits.max_steps {
            return Err(WorkerError::StepLimit {
                worker: id,
                steps,
                limit: core.limits.max_steps,
            });
        }
        // One step per delivered message is charged against the same budget.
        let mut budget = core.limits.max_steps - steps;

        let mut worker_rt = Runtime::new();
        for (name, value) in worker_globals(&core) {
            worker_rt.install_host_value(&name, value);
        }
        worker_rt
            .eval(&core.source)
            .map_err(WorkerError::JavaScript)?;

        // Both `onmessage = fn` (global binding) and `self.onmessage = fn`
        // (accessor) register the same durable handler slot. The global
        // assignment wins if both are used; afterwards both views agree.
        let handler = {
            let global = worker_rt.global_binding("onmessage").unwrap_or(Value::Null);
            let chosen = if global.is_callable() {
                Some(global)
            } else {
                core.worker_handler.borrow().clone()
            };
            if let Some(callback) = &chosen {
                *core.worker_handler.borrow_mut() = Some(callback.clone());
                worker_rt.install_host_value("onmessage", callback.clone());
            }
            chosen
        };

        let mut remaining = std::mem::take(&mut *core.inbound.borrow_mut());
        let mut messages_run = 0usize;
        let mut replies_delivered = 0usize;
        let mut failure: Option<WorkerError> = None;
        while budget > 0 {
            let wire = match remaining.pop_front() {
                Some(v) => v,
                None => break,
            };
            let (data, ports) = match core.registry.materialize(&wire) {
                Ok(v) => v,
                Err(e) => {
                    failure = Some(WorkerError::JavaScript(e));
                    break;
                }
            };
            if let Some(callback) = &handler {
                if let Err(e) =
                    call_raw(callback, Value::Undefined, vec![message_event(data, ports)])
                {
                    failure = Some(WorkerError::JavaScript(e));
                    break;
                }
            }
            messages_run += 1;
            budget -= 1;
            match deliver_replies(&core) {
                Ok(n) => replies_delivered += n,
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
            if core.terminated.get() {
                break;
            }
        }
        // Requeue undelivered messages in their original order, even on error.
        {
            let mut inbound = core.inbound.borrow_mut();
            for value in remaining.into_iter().rev() {
                inbound.push_front(value);
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        // A `close()` may have left replies queued; still deliver those.
        replies_delivered += deliver_replies(&core)?;
        // Ports handed to this worker (or handed back) make progress in the
        // same host-pumped step; no thread or timer is involved.
        self.inner.messaging.pump();

        Ok(PumpResult {
            worker_id: id,
            messages_run,
            replies_delivered,
            steps,
            worker_terminated: core.terminated.get(),
        })
    }
}

fn error_to_js(e: WorkerError) -> JsError {
    type_error(e.to_string())
}

/// Clone at a boundary and append to the chosen queue, enforcing bounds and
/// the terminated flag. `to_worker == true` means owner → inbound.
fn enqueue(
    core: &WorkerCore,
    to_worker: bool,
    value: &Value,
    transfer: &[String],
) -> Result<(), WorkerError> {
    if core.terminated.get() {
        return Err(WorkerError::Terminated(core.id));
    }
    let wire = core
        .registry
        .prepare_wire(value, transfer)
        .map_err(WorkerError::JavaScript)?;
    let queue = if to_worker {
        &core.inbound
    } else {
        &core.outbound
    };
    let mut guard = queue.borrow_mut();
    let name = if to_worker { "inbound" } else { "outbound" };
    if guard.len() >= core.limits.max_queue {
        return Err(WorkerError::QueueFull {
            worker: core.id,
            queue: name,
            limit: core.limits.max_queue,
        });
    }
    guard.push_back(wire);
    Ok(())
}

/// Move all outbound replies into the owner's `onmessage`. Each value is
/// cloned again so the owner never shares object identity with worker state.
fn deliver_replies(core: &WorkerCore) -> Result<usize, WorkerError> {
    let replies: Vec<WireMessage> = core.outbound.borrow_mut().drain(..).collect();
    let mut delivered = 0;
    for wire in replies {
        if let Some(callback) = core.onmessage.borrow().clone() {
            let (data, ports) = core
                .registry
                .materialize(&wire)
                .map_err(WorkerError::JavaScript)?;
            call_raw(
                &callback,
                Value::Undefined,
                vec![message_event(data, ports)],
            )
            .map_err(WorkerError::JavaScript)?;
            delivered += 1;
        }
    }
    Ok(delivered)
}

/// The JS object handed to owner scripts by `new Worker(...)`.
fn make_owner_worker_value(scheduler: &WorkerScheduler, core: WorkerRef) -> Value {
    let obj = JsObject::ordinary(None);

    let post_core = core.clone();
    let post = native("Worker.postMessage", move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let transfer = parse_transfer_list(args.get(1))?;
        enqueue(&post_core, true, &value, &transfer).map_err(error_to_js)?;
        Ok(Value::Undefined)
    });

    let terminate_core = core.clone();
    let terminate = native("Worker.terminate", move |_, _| {
        terminate_core.terminated.set(true);
        Ok(Value::Undefined)
    });

    let get_core = core.clone();
    let onmessage_get = native("get Worker.onmessage", move |_, _| {
        Ok(get_core.onmessage.borrow().clone().unwrap_or(Value::Null))
    });
    let set_core = core.clone();
    let onmessage_set = native("set Worker.onmessage", move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        if value.is_null() || value.is_undefined() {
            *set_core.onmessage.borrow_mut() = None;
        } else if value.is_callable() {
            *set_core.onmessage.borrow_mut() = Some(value);
        } else {
            return Err(type_error("Worker.onmessage must be callable or null"));
        }
        Ok(Value::Undefined)
    });

    let terminated_core = core.clone();
    let terminated_get = native("get Worker.terminated", move |_, _| {
        Ok(Value::Bool(terminated_core.terminated.get()))
    });
    let id_core = core.clone();
    let id_get = native("get Worker.id", move |_, _| {
        Ok(Value::Number(id_core.id as f64))
    });
    let specifier_core = core.clone();
    let specifier_get = native("get Worker.specifier", move |_, _| {
        Ok(specifier_core
            .specifier
            .as_ref()
            .map(|s| Value::str(s.clone()))
            .unwrap_or(Value::Null))
    });
    // Keep a scheduler handle alive for as long as the JS object exists.
    let _keep_scheduler = scheduler.clone();

    {
        let mut guard = obj.borrow_mut();
        set_data(&mut guard, "postMessage", post);
        set_data(&mut guard, "terminate", terminate);
        set_accessor(
            &mut guard,
            "onmessage",
            Some(onmessage_get),
            Some(onmessage_set),
        );
        set_accessor(&mut guard, "terminated", Some(terminated_get), None);
        set_accessor(&mut guard, "id", Some(id_get), None);
        set_accessor(&mut guard, "specifier", Some(specifier_get), None);
    }
    Value::Object(obj)
}

/// Worker-global bindings installed into a fresh Runtime for one pump.
fn worker_globals(core: &WorkerRef) -> Vec<(String, Value)> {
    let post_core = core.clone();
    let post = native("postMessage", move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let transfer = parse_transfer_list(args.get(1))?;
        enqueue(&post_core, false, &value, &transfer).map_err(error_to_js)?;
        Ok(Value::Undefined)
    });

    let close_core = core.clone();
    let close = native("close", move |_, _| {
        close_core.terminated.set(true);
        Ok(Value::Undefined)
    });

    let handler = core.worker_handler.clone();
    let handler_get = handler.clone();
    let onmessage_get = native("get onmessage", move |_, _| {
        Ok(handler_get.borrow().clone().unwrap_or(Value::Null))
    });
    let onmessage_set = native("set onmessage", move |_, args| {
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        if value.is_null() || value.is_undefined() {
            *handler.borrow_mut() = None;
        } else if value.is_callable() {
            *handler.borrow_mut() = Some(value);
        } else {
            return Err(type_error("onmessage must be callable or null"));
        }
        Ok(Value::Undefined)
    });

    let console = make_worker_console(core.console.clone());
    // The worker shares the owner's messaging registry, so port handles and
    // transfer semantics are identical on both sides of the boundary.
    let (channel, port_ctor) = core.registry.globals();

    let self_obj = JsObject::ordinary(None);
    let self_value = Value::Object(self_obj.clone());
    {
        let mut guard = self_obj.borrow_mut();
        set_data(&mut guard, "postMessage", post.clone());
        set_data(&mut guard, "close", close.clone());
        set_data(&mut guard, "console", console.clone());
        set_data(&mut guard, "self", self_value.clone());
        set_accessor(
            &mut guard,
            "onmessage",
            Some(onmessage_get.clone()),
            Some(onmessage_set.clone()),
        );
    }

    vec![
        ("postMessage".to_string(), post),
        ("close".to_string(), close),
        ("self".to_string(), self_value),
        // Replaced after evaluation with the handler registered by the script.
        ("onmessage".to_string(), Value::Null),
        ("console".to_string(), console),
        ("MessageChannel".to_string(), channel),
        ("MessagePort".to_string(), port_ctor),
    ]
}

fn make_worker_console(lines: Rc<RefCell<Vec<String>>>) -> Value {
    let sink = lines.clone();
    let log = native("worker console.log", move |_, args| {
        let line = args
            .iter()
            .map(|v| {
                v.to_js_string()
                    .unwrap_or_else(|_| "<unprintable>".to_string())
            })
            .collect::<Vec<String>>()
            .join(" ");
        sink.borrow_mut().push(line);
        Ok(Value::Undefined)
    });
    let obj = JsObject::ordinary(None);
    {
        let mut guard = obj.borrow_mut();
        for name in ["log", "info", "warn", "error"] {
            set_data(&mut guard, name, log.clone());
        }
    }
    Value::Object(obj)
}

// ---------------------------------------------------------------------------
// Static script-step counting
// ---------------------------------------------------------------------------

fn count_program(program: &Program) -> u64 {
    count_statements(&program.body)
}

fn count_statements(body: &[Stmt]) -> u64 {
    body.iter().map(count_stmt).sum()
}

fn count_stmt(stmt: &Stmt) -> u64 {
    match stmt {
        Stmt::Expr { .. }
        | Stmt::Empty { .. }
        | Stmt::VarDecl { .. }
        | Stmt::Throw { .. }
        | Stmt::Return { .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. }
        | Stmt::Debugger { .. }
        | Stmt::ClassDecl(_)
        | Stmt::Import(_)
        | Stmt::Export(_) => 1,
        Stmt::Block { body, .. } => 1 + count_statements(body),
        Stmt::If {
            consequent,
            alternate,
            ..
        } => 1 + count_stmt(consequent) + alternate.as_ref().map(|s| count_stmt(s)).unwrap_or(0),
        Stmt::For { body, .. }
        | Stmt::ForIn { body, .. }
        | Stmt::ForOf { body, .. }
        | Stmt::While { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::With { body, .. }
        | Stmt::Labeled { body, .. } => 1 + count_stmt(body),
        Stmt::Switch { cases, .. } => 1 + cases.iter().map(count_case).sum::<u64>(),
        Stmt::Try {
            block,
            handler,
            finalizer,
            ..
        } => {
            1 + count_statements(block)
                + handler.as_ref().map(|h| count_catch(h)).unwrap_or(0)
                + finalizer.as_ref().map(|f| count_statements(f)).unwrap_or(0)
        }
        Stmt::FunctionDecl(fun) => 1 + count_statements(&fun.body),
    }
}

fn count_case(case: &SwitchCase) -> u64 {
    count_statements(&case.body)
}

fn count_catch(clause: &CatchClause) -> u64 {
    count_statements(&clause.body)
}
