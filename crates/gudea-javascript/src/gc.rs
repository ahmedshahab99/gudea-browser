//! Deterministic cycle collection for the interpreter's `Rc` object graph.
//!
//! # What this is (and is not)
//!
//! The engine represents JavaScript objects, environments and functions as
//! `Rc<RefCell<_>>`. Reference counting alone cannot reclaim a cycle such as
//! `o.self = o` or a closure whose captured environment binds the closure
//! itself. This module implements an explicit, **host-driven** cycle
//! collector: a mark phase traces from supplied roots and a sweep phase cuts
//! the outgoing edges of every registered node that was not reached.
//!
//! It is deliberately **not** a moving/compacting/tracing garbage collector
//! in the VM sense:
//!
//! - It never moves or reallocates a live object; all `Rc` pointers stay valid.
//! - It does not implement JavaScript `WeakRef`/`FinalizationRegistry` (no
//!   weak references are observable from JS).
//! - It has no finalizers: sweeping simply drops edges (properties, elements,
//!   prototype, object kind, environment bindings/outer link).
//! - It never runs implicitly. Evaluation has no GC safepoints and no timing
//!   hooks; [`crate::interp::Interp::collect_garbage`] is the only entry point
//!   on an interpreter, so collection cannot change observable program
//!   behaviour.
//!
//! # Registration
//!
//! [`GcArena`] stores **weak** references. Every `JsObject` and `Env`
//! constructed while an arena is "active" is registered automatically (the
//! constructors in [`crate::value`] and [`crate::env`] hook into a small
//! thread-local stack). An [`crate::interp::Interp`] activates its own arena
//! around construction and every evaluation entry point, so objects created
//! by JS code *and* by builtins called from JS code are registered. Hosts can
//! additionally register values with [`GcArena::register_value`].
//!
//! Only weak references are retained by the arena: a node nobody else owns is
//! dropped by `Rc` immediately, and its stale weak entry is pruned at the next
//! collection.
//!
//! # Roots and host callbacks
//!
//! A node is live iff it is reachable from a root supplied to
//! [`GcArena::collect`]. [`crate::interp::Interp::collect_garbage`] always
//! seeds the root set with the interpreter's global environment, synthetic
//! global object, well-known prototypes and host globals. Additional values a
//! host keeps in a local variable — notably values captured inside a Rust
//! `NativeFn` callback, which are opaque to tracing — **must** be registered
//! with [`crate::interp::Interp::add_gc_root`] (or passed directly in a
//! [`GcRoots`]). Otherwise the host's copy is a strong `Rc` the collector
//! cannot see, and its properties may be swept. This is a documented limitation,
//! not a safety issue: no `unsafe` code is involved.
//!
//! Environment import accessors (`Env::declare_accessor`) are likewise opaque
//! Rust closures; any values they capture must be rooted by the host.

use crate::env::{Env, EnvRef};
use crate::value::{JsObject, ObjectKind, ObjectRef, Property, Value};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::rc::{Rc, Weak};

// Arenas whose creations are currently being tracked on this thread.
// A stack (rather than a single slot) makes nested/temporary interpreters
// created from inside a callback (e.g. `call_raw`) safe.
thread_local! {
    static ACTIVE_ARENAS: RefCell<Vec<Weak<GcArena>>> = const { RefCell::new(Vec::new()) };
}

type ObjWeak = Weak<RefCell<JsObject>>;
type EnvWeak = Weak<RefCell<Env>>;

/// Identity key for an `Rc` node. Strong refs are held for the whole mark
/// phase, so no address can be recycled while keys are in use.
fn obj_key(o: &ObjectRef) -> usize {
    Rc::as_ptr(o) as *const RefCell<JsObject> as usize
}
fn env_key(e: &EnvRef) -> usize {
    Rc::as_ptr(e) as *const RefCell<Env> as usize
}

/// Called by `JsObject::new` for every object built while an arena is active.
pub(crate) fn register_object(obj: &ObjectRef) {
    ACTIVE_ARENAS.with(|stack| {
        if let Some(arena) = stack.borrow().last().and_then(|w| w.upgrade()) {
            arena.objects.borrow_mut().push(Rc::downgrade(obj));
        }
    });
}

/// Called by `Env::new` for every environment built while an arena is active.
pub(crate) fn register_env(env: &EnvRef) {
    ACTIVE_ARENAS.with(|stack| {
        if let Some(arena) = stack.borrow().last().and_then(|w| w.upgrade()) {
            arena.envs.borrow_mut().push(Rc::downgrade(env));
        }
    });
}

/// Guard returned by [`enter_arena`]; pops the thread-local stack on drop,
/// including on early `return`/`?` paths.
pub(crate) struct ActiveArenaGuard;

impl Drop for ActiveArenaGuard {
    fn drop(&mut self) {
        ACTIVE_ARENAS.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

/// Activate `arena` for the duration of the returned guard.
pub(crate) fn enter_arena(arena: &Rc<GcArena>) -> ActiveArenaGuard {
    ACTIVE_ARENAS.with(|stack| stack.borrow_mut().push(Rc::downgrade(arena)));
    ActiveArenaGuard
}

/// Result of [`GcArena::collect`] / [`crate::interp::Interp::collect_garbage`].
///
/// All counts are node counts (objects **and** environments), not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GcStats {
    /// Live registered nodes examined by this collection (stale weak entries
    /// are pruned before counting, so a dead node is not registered).
    pub registered: usize,
    /// Unreachable nodes whose outgoing edges were actually cut. A node that
    /// is unreachable but already edge-free is not counted, which makes
    /// repeated collections idempotent (`collected == 0` on the second run).
    pub collected: usize,
    /// Registered nodes reached from the supplied roots (live nodes).
    pub retained: usize,
}

impl fmt::Display for GcStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "registered={} collected={} retained={}",
            self.registered, self.collected, self.retained
        )
    }
}

/// The root set for a collection. Roots are strong references owned by the
/// host; the collector only *reads* them.
#[derive(Default)]
pub struct GcRoots {
    envs: Vec<EnvRef>,
    values: Vec<Value>,
}

impl fmt::Debug for GcRoots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcRoots")
            .field("envs", &self.envs.len())
            .field("values", &self.values.len())
            .finish()
    }
}

impl GcRoots {
    /// Empty root set.
    pub fn new() -> GcRoots {
        GcRoots::default()
    }

    /// Add an environment root (e.g. an active scope held by a host).
    pub fn add_env(&mut self, env: &EnvRef) {
        self.envs.push(env.clone());
    }

    /// Add a value root (object values become graph roots; primitives are
    /// ignored by the tracer).
    pub fn add_value(&mut self, value: &Value) {
        self.values.push(value.clone());
    }

    /// Builder form of [`GcRoots::add_env`].
    pub fn with_env(mut self, env: &EnvRef) -> Self {
        self.add_env(env);
        self
    }

    /// Builder form of [`GcRoots::add_value`].
    pub fn with_value(mut self, value: &Value) -> Self {
        self.add_value(value);
        self
    }

    /// Number of roots (environments plus values).
    pub fn len(&self) -> usize {
        self.envs.len() + self.values.len()
    }

    /// True when no roots were supplied.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A weak-reference registry of the objects and environments created under
/// it. Cheap to create; all real state is the two weak lists.
pub struct GcArena {
    objects: RefCell<Vec<ObjWeak>>,
    envs: RefCell<Vec<EnvWeak>>,
}

impl Default for GcArena {
    fn default() -> Self {
        GcArena::new()
    }
}

impl fmt::Debug for GcArena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcArena")
            .field("registered", &self.registered_count())
            .finish()
    }
}

impl GcArena {
    /// Create an empty arena.
    pub fn new() -> GcArena {
        GcArena {
            objects: RefCell::new(Vec::new()),
            envs: RefCell::new(Vec::new()),
        }
    }

    /// Explicitly register an object (normally automatic for objects created
    /// while the arena is active).
    pub fn register_object(&self, obj: &ObjectRef) {
        self.objects.borrow_mut().push(Rc::downgrade(obj));
    }

    /// Explicitly register an environment (normally automatic for
    /// environments created while the arena is active).
    pub fn register_env(&self, env: &EnvRef) {
        self.envs.borrow_mut().push(Rc::downgrade(env));
    }

    /// Register every object reachable through a value's object graph.
    /// Function captured environments are intentionally *not* followed: an
    /// environment a host never handed to this arena is never swept.
    pub fn register_value(&self, value: &Value) {
        let mut pending = vec![value.clone()];
        let mut seen = HashSet::new();
        while let Some(v) = pending.pop() {
            if let Value::Object(o) = v {
                if !seen.insert(obj_key(&o)) {
                    continue;
                }
                self.objects.borrow_mut().push(Rc::downgrade(&o));
                let b = o.borrow();
                if let Some(p) = &b.proto {
                    pending.push(Value::Object(p.clone()));
                }
                for prop in b.props.values() {
                    match prop {
                        Property::Data(v) => pending.push(v.clone()),
                        Property::Accessor { getter, setter } => {
                            if let Some(g) = getter {
                                pending.push(g.clone());
                            }
                            if let Some(s) = setter {
                                pending.push(s.clone());
                            }
                        }
                    }
                }
                for slot in &b.elements {
                    if let Some(v) = slot {
                        pending.push(v.clone());
                    }
                }
            }
        }
    }

    /// Number of live registered nodes right now (prunes stale weak entries).
    pub fn registered_count(&self) -> usize {
        let (objects, envs) = self.snapshot();
        objects.len() + envs.len()
    }

    /// Prune dead weak entries and upgrade the rest into a strong snapshot.
    fn snapshot(&self) -> (Vec<ObjectRef>, Vec<EnvRef>) {
        let mut objects = Vec::new();
        {
            let mut store = self.objects.borrow_mut();
            store.retain(|w| w.upgrade().is_some());
            for w in store.iter() {
                if let Some(o) = w.upgrade() {
                    objects.push(o);
                }
            }
        }
        let mut envs = Vec::new();
        {
            let mut store = self.envs.borrow_mut();
            store.retain(|w| w.upgrade().is_some());
            for w in store.iter() {
                if let Some(e) = w.upgrade() {
                    envs.push(e);
                }
            }
        }
        (objects, envs)
    }

    /// Run one collection. Never called implicitly by the evaluator.
    ///
    /// The algorithm is a classic two-phase mark/sweep over the weak
    /// registry: trace every edge from `roots`, then cut the outgoing edges
    /// of each registered node that was not marked. Cutting edges (rather
    /// than trying to deallocate through the weak refs) is what breaks cycles;
    /// ordinary `Rc` drops then reclaim the now-unreferenced nodes.
    pub fn collect(&self, roots: &GcRoots) -> GcStats {
        let (objects, envs) = self.snapshot();
        let mut stats = GcStats {
            registered: objects.len() + envs.len(),
            ..GcStats::default()
        };

        let mut tracer = Tracer::new();
        for env in &roots.envs {
            tracer.push_env(env.clone());
        }
        for value in &roots.values {
            tracer.trace_value(value);
        }
        let (marked_objects, marked_envs) = tracer.run();

        for o in &objects {
            if marked_objects.contains(&obj_key(o)) {
                stats.retained += 1;
            } else if cut_object_edges(o) > 0 {
                stats.collected += 1;
            }
        }
        for e in &envs {
            if marked_envs.contains(&env_key(e)) {
                stats.retained += 1;
            } else if cut_env_edges(e) > 0 {
                stats.collected += 1;
            }
        }
        stats
    }
}

/// Worklist tracer shared by all collections.
struct Tracer {
    objects: VecDeque<ObjectRef>,
    envs: VecDeque<EnvRef>,
    marked_objects: HashSet<usize>,
    marked_envs: HashSet<usize>,
}

impl Tracer {
    fn new() -> Tracer {
        Tracer {
            objects: VecDeque::new(),
            envs: VecDeque::new(),
            marked_objects: HashSet::new(),
            marked_envs: HashSet::new(),
        }
    }

    fn push_obj(&mut self, o: ObjectRef) {
        if self.marked_objects.insert(obj_key(&o)) {
            self.objects.push_back(o);
        }
    }

    fn push_env(&mut self, e: EnvRef) {
        if self.marked_envs.insert(env_key(&e)) {
            self.envs.push_back(e);
        }
    }

    /// Queue an object value (primitives carry no graph edges).
    fn trace_value(&mut self, value: &Value) {
        if let Value::Object(o) = value {
            self.push_obj(o.clone());
        }
    }

    /// Drain the worklists. Edges are read under short borrows and the
    /// borrows are dropped before following them, avoiding `RefCell` panics.
    /// Both queues are drained in one loop: tracing an environment can
    /// discover new objects (e.g. builtin globals), which must be traced too.
    fn run(mut self) -> (HashSet<usize>, HashSet<usize>) {
        loop {
            if let Some(o) = self.objects.pop_front() {
                let (object_edges, env_edges) = {
                    let obj = o.borrow();
                    let mut objects = Vec::new();
                    let mut envs = Vec::new();

                    if let Some(p) = &obj.proto {
                        objects.push(p.clone());
                    }
                    for prop in obj.props.values() {
                        match prop {
                            Property::Data(v) => {
                                if let Value::Object(x) = v {
                                    objects.push(x.clone());
                                }
                            }
                            Property::Accessor { getter, setter } => {
                                if let Some(Value::Object(g)) = getter {
                                    objects.push(g.clone());
                                }
                                if let Some(Value::Object(s)) = setter {
                                    objects.push(s.clone());
                                }
                            }
                        }
                    }
                    for slot in &obj.elements {
                        if let Some(Value::Object(x)) = slot {
                            objects.push(x.clone());
                        }
                    }
                    match &obj.kind {
                        ObjectKind::Function(fun) => {
                            envs.push(fun.env.clone());
                            if let Value::Object(x) = &fun.this {
                                objects.push(x.clone());
                            }
                            if let Some(class) = &fun.class {
                                if let Some(Value::Object(ctor)) = &class.parent_ctor {
                                    objects.push(ctor.clone());
                                }
                                if let Some(proto) = &class.parent_proto {
                                    objects.push(proto.clone());
                                }
                            }
                        }
                        // Native Rust closures may capture Values that are
                        // opaque to tracing; hosts must root them. RegExp
                        // data holds no object graph edges.
                        ObjectKind::Native(_) | ObjectKind::RegExp(_) => {}
                        ObjectKind::Ordinary | ObjectKind::Array => {}
                    }
                    (objects, envs)
                };
                for x in object_edges {
                    self.push_obj(x);
                }
                for e in env_edges {
                    self.push_env(e);
                }
                continue;
            }
            if let Some(e) = self.envs.pop_front() {
                let (values, outer) = {
                    let env = e.borrow();
                    (env.gc_binding_values(), env.gc_outer())
                };
                for v in values {
                    self.trace_value(&v);
                }
                if let Some(outer) = outer {
                    self.push_env(outer);
                }
                continue;
            }
            break;
        }
        (self.marked_objects, self.marked_envs)
    }
}

/// Cut every outgoing edge of an unreachable object. Returns the number of
/// edge categories that were non-empty (used for idempotent `collected`).
fn cut_object_edges(o: &ObjectRef) -> usize {
    let mut obj = o.borrow_mut();
    let mut removed = 0;
    if !obj.props.is_empty() {
        obj.props.clear();
        obj.prop_order.clear();
        removed += 1;
    }
    if !obj.elements.is_empty() {
        obj.elements.clear();
        removed += 1;
    }
    if obj.proto.is_some() {
        obj.proto = None;
        removed += 1;
    }
    if !matches!(obj.kind, ObjectKind::Ordinary) {
        // Drops the `Rc<JsFunction>` (and its captured environment) or the
        // `Rc<NativeFn>` closure. Safe: the object was not reachable.
        obj.kind = ObjectKind::Ordinary;
        removed += 1;
    }
    removed
}

/// Cut the outgoing edges of an unreachable environment.
fn cut_env_edges(e: &EnvRef) -> usize {
    let mut env = e.borrow_mut();
    env.gc_clear()
}
