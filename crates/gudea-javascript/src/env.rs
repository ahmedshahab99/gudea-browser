//! Lexical environments: scopes, bindings, closures (b06 subset).
//!
//! Environments are ordinary Rust `Rc<RefCell<Env>>` chains — an AST-walking
//! interpreter's equivalent of ECMA-262 Lexical Environments / Environment
//! Records. The compile-time slot allocation of b04/b06 (registers,
//! upvalues) is **Planned**; closures here capture their defining
//! [`EnvRef`] directly.
//!
//! # var / let / const semantics (exactly what is implemented)
//!
//! - **`var` hoisting**: before a function body, block, loop body or program
//!   list executes, its `var` names are collected (recursively through
//!   nested statements, *stopping at nested functions/arrows/classes*) and
//!   pre-declared as `undefined` in the nearest **function scope** (or the
//!   global scope). Reading a hoisted-but-unassigned `var` yields
//!   `undefined` (no ReferenceError). Redeclaring a `var` keeps its value.
//! - **Function declarations** are hoisted and *initialized* at the start of
//!   the statement list that contains them (so mutual recursion works).
//!   Deviation from Annex B: a function declaration inside a block is
//!   block-scoped only; the web-compat `var`-scoped copy is **Planned**.
//! - **`let`/`const`** are pre-declared *uninitialized* at the start of
//!   their statement list (temporal dead zone). Access before the
//!   initializer runs raises `ReferenceError: Cannot access 'x' before
//!   initialization`. `const` reassignment raises `TypeError` (message:
//!   `Assignment to constant variable 'x'`). Duplicate `let` declarations in
//!   one scope are not diagnosed (parser early error — **Planned**).
//! - **Per-iteration loop bindings** (`for (let ...)`) are created fresh per
//!   iteration by the interpreter ([`crate::interp`]); see b06 §5.
//! - **`arguments`**: a minimal array-like object (an actual array of the
//!   arguments plus `length`) is bound in every non-arrow function call.
//!   Parameter/`arguments` aliasing of sloppy-mode functions is **not**
//!   implemented (documented divergence).
//! - Implicit globals: assignment to an undeclared name creates a global
//!   `var`-like binding (sloppy-script behavior). `globalThis` — **Planned**.
//!
//! # Memory honesty
//!
//! Environments are `Rc`-shared; closures keep their defining environment
//! alive and an environment can hold a closure that captured it — such
//! reference cycles are broken by the deterministic, host-driven collector in
//! [`crate::gc`] (see [`crate::interp::Interp::collect_garbage`]).
//!
//! # Coverage and status
//!
//! - Scope chains, `var`/`let`/`const`, TDZ, closures — **Implemented and
//!   tested**.
//! - `with`/direct-`eval` dictionary environments, compile-time scope
//!   analysis / upvalues — **Planned**.
//! - **Module live bindings** — **Implemented and tested** (see
//!   [`crate::module`]): an import binding is an [`Accessor`]-backed slot that
//!   reads through to the exporting module's environment at every access, so
//!   later writes in the exporter are observed. Assignment to an import is a
//!   runtime `TypeError` (the spec's early error is not implemented).

use crate::error::{JsError, JsErrorKind};
use crate::value::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// Shared handle to an environment.
pub type EnvRef = Rc<RefCell<Env>>;

/// What kind of binding a name has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKind {
    /// `var` / function-scope binding.
    Var,
    /// `let`.
    Let,
    /// `const`.
    Const,
    /// Function parameter (incl. destructured/defaults/rest).
    Param,
    /// Hoisted function declaration.
    Function,
    /// Engine-provided binding (`undefined`, `NaN`, ...).
    Builtin,
    /// ES module import binding (read-through accessor, read-only).
    Import,
}

/// Read-through closure for an [`Accessor`] slot: reads the current value
/// from its source binding.
pub type AccessorGetter = Rc<dyn Fn() -> Result<Value, JsError>>;
/// Write-through closure for an [`Accessor`] slot.
pub type AccessorSetter = Rc<dyn Fn(Value) -> Result<(), JsError>>;

/// A live binding slot: reads (and optional writes) go through closures
/// instead of a stored value. Used by the ES module runtime for imports.
#[derive(Clone)]
pub struct Accessor {
    /// Read the current value from the source binding.
    pub get: AccessorGetter,
    /// Write-through, when the binding is writable. `None` = read-only.
    pub set: Option<AccessorSetter>,
}

impl fmt::Debug for Accessor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Accessor")
    }
}

/// One name binding in an environment.
#[derive(Debug, Clone)]
pub struct Binding {
    /// Current value (unused when `accessor` is present).
    pub value: Value,
    /// Binding kind (const-ness is checked on assignment).
    pub kind: BindingKind,
    /// `false` while a `let`/`const` binding is in its temporal dead zone.
    pub initialized: bool,
    /// Live read-through slot for module imports (`None` for ordinary slots).
    pub accessor: Option<Accessor>,
}

/// A lexical environment: bindings plus the enclosing environment.
pub struct Env {
    outer: Option<EnvRef>,
    bindings: HashMap<String, Binding>,
    /// Function/global scopes host `var` declarations; block scopes do not.
    function_scope: bool,
}

impl Env {
    /// Fresh environment with the given outer link and scope kind.
    pub fn new(outer: Option<EnvRef>, function_scope: bool) -> EnvRef {
        let env = Rc::new(RefCell::new(Env {
            outer,
            bindings: HashMap::new(),
            function_scope,
        }));
        // Automatic cycle-collector registration (weak only; no-op when no
        // arena is active). See `crate::gc`.
        crate::gc::register_env(&env);
        env
    }

    // -- cycle collector support (see `crate::gc`) --------------------------

    /// The enclosing environment (used by the GC tracer).
    pub(crate) fn gc_outer(&self) -> Option<EnvRef> {
        self.outer.clone()
    }

    /// Snapshot of all binding values (used by the GC tracer). Accessor
    /// closures are opaque to tracing and must be rooted by the host.
    pub(crate) fn gc_binding_values(&self) -> Vec<Value> {
        self.bindings.values().map(|b| b.value.clone()).collect()
    }

    /// Cut every graph edge out of this environment. Returns the number of
    /// non-empty edge categories removed (for idempotent GC statistics).
    pub(crate) fn gc_clear(&mut self) -> usize {
        let mut removed = 0;
        if self.outer.is_some() {
            self.outer = None;
            removed += 1;
        }
        for binding in self.bindings.values_mut() {
            if !matches!(binding.value, Value::Undefined) {
                binding.value = Value::Undefined;
                removed += 1;
            }
            if binding.accessor.is_some() {
                binding.accessor = None;
                removed += 1;
            }
        }
        removed
    }

    /// The global (outermost) environment.
    pub fn global() -> EnvRef {
        Env::new(None, true)
    }

    /// Block-like child scope.
    pub fn child(outer: &EnvRef) -> EnvRef {
        Env::new(Some(outer.clone()), false)
    }

    /// Function call scope.
    pub fn function_scope(outer: &EnvRef) -> EnvRef {
        Env::new(Some(outer.clone()), true)
    }

    /// The enclosing environment.
    pub fn outer(env: &EnvRef) -> Option<EnvRef> {
        env.borrow().outer.clone()
    }

    /// Declare `name` in *this* environment (redeclaration overwrites the
    /// slot but keeps `initialized` semantics per `kind`).
    pub fn declare(env: &EnvRef, name: &str, value: Value, kind: BindingKind) {
        let mut e = env.borrow_mut();
        let initialized = true;
        e.bindings.insert(
            name.to_string(),
            Binding {
                value,
                kind,
                initialized,
                accessor: None,
            },
        );
    }

    /// Declare a **live import binding**: every read invokes `get`, so the
    /// importing module observes later writes in the exporting module.
    /// Imports are read-only (assignment raises `TypeError`).
    pub fn declare_accessor<F>(env: &EnvRef, name: &str, get: F)
    where
        F: Fn() -> Result<Value, JsError> + 'static,
    {
        let mut e = env.borrow_mut();
        e.bindings.insert(
            name.to_string(),
            Binding {
                value: Value::Undefined,
                kind: BindingKind::Import,
                initialized: true,
                accessor: Some(Accessor {
                    get: Rc::new(get),
                    set: None,
                }),
            },
        );
    }

    /// Pre-declare `name` uninitialized (temporal dead zone for let/const).
    pub fn declare_uninitialized(env: &EnvRef, name: &str, kind: BindingKind) {
        let mut e = env.borrow_mut();
        e.bindings.entry(name.to_string()).or_insert(Binding {
            value: Value::Undefined,
            kind,
            initialized: false,
            accessor: None,
        });
    }

    /// Initialize (or re-initialize) a `let`/`const` binding in *this*
    /// environment, lifting the TDZ.
    pub fn initialize(env: &EnvRef, name: &str, value: Value, kind: BindingKind) {
        let mut e = env.borrow_mut();
        let b = e.bindings.entry(name.to_string()).or_insert(Binding {
            value: Value::Undefined,
            kind,
            initialized: true,
            accessor: None,
        });
        b.value = value;
        b.kind = kind;
        b.initialized = true;
        b.accessor = None;
    }

    /// Hoist a `var` name to the nearest function/global scope (no-op when
    /// already present anywhere along the way up to that scope? — exact rule:
    /// insert `undefined` in that scope if the name is absent there).
    pub fn declare_var(env: &EnvRef, name: &str) {
        let mut cur = env.clone();
        loop {
            let next = {
                let mut e = cur.borrow_mut();
                if e.function_scope {
                    e.bindings.entry(name.to_string()).or_insert(Binding {
                        value: Value::Undefined,
                        kind: BindingKind::Var,
                        initialized: true,
                        accessor: None,
                    });
                    return;
                }
                e.outer.clone()
            };
            match next {
                Some(n) => cur = n,
                None => return,
            }
        }
    }

    /// Read `name`, walking the scope chain. Raises `ReferenceError` for
    /// unbound names and TDZ access.
    pub fn get(env: &EnvRef, name: &str) -> Result<Value, JsError> {
        match Env::try_get(env, name)? {
            Some(v) => Ok(v),
            None => Err(JsError::reference(
                format!("{name} is not defined"),
                crate::span::Span::default(),
            )),
        }
    }

    /// Read `name`; `Ok(None)` when unbound (used by `typeof`).
    pub fn try_get(env: &EnvRef, name: &str) -> Result<Option<Value>, JsError> {
        let mut cur = env.clone();
        loop {
            let next = {
                let e = cur.borrow();
                if let Some(b) = e.bindings.get(name) {
                    if !b.initialized {
                        return Err(JsError::new(
                            JsErrorKind::ReferenceError,
                            format!("Cannot access '{name}' before initialization"),
                            crate::span::Span::default(),
                        ));
                    }
                    return match &b.accessor {
                        Some(acc) => (acc.get)().map(Some),
                        None => Ok(Some(b.value.clone())),
                    };
                }
                e.outer.clone()
            };
            match next {
                Some(n) => cur = n,
                None => return Ok(None),
            }
        }
    }

    /// Assign to `name`, walking the scope chain. Returns `Ok(false)` when
    /// the name is unbound (the interpreter then creates an implicit
    /// global). `const` reassignment raises `TypeError`.
    pub fn set(env: &EnvRef, name: &str, value: Value) -> Result<bool, JsError> {
        let mut cur = env.clone();
        loop {
            let next = {
                let mut e = cur.borrow_mut();
                if let Some(b) = e.bindings.get_mut(name) {
                    if let Some(acc) = &b.accessor {
                        return match &acc.set {
                            Some(set) => set(value).map(|_| true),
                            None => Err(JsError::type_error(
                                format!("Assignment to import binding '{name}'"),
                                crate::span::Span::default(),
                            )),
                        };
                    }
                    if matches!(b.kind, BindingKind::Const) {
                        return Err(JsError::type_error(
                            format!("Assignment to constant variable '{name}'"),
                            crate::span::Span::default(),
                        ));
                    }
                    if !b.initialized {
                        return Err(JsError::new(
                            JsErrorKind::ReferenceError,
                            format!("Cannot access '{name}' before initialization"),
                            crate::span::Span::default(),
                        ));
                    }
                    b.value = value;
                    return Ok(true);
                }
                e.outer.clone()
            };
            match next {
                Some(n) => cur = n,
                None => return Ok(false),
            }
        }
    }

    /// Snapshot every binding in `env` (names, values, kinds, TDZ state).
    ///
    /// Used by the coroutine trace: a per-iteration `for (let ...)`
    /// environment is created by the interpreter and destroyed when a
    /// suspension unwinds out of the loop, so the trace records this snapshot
    /// and restores it on replay (see [`crate::interp`]).
    pub fn snapshot_bindings(env: &EnvRef) -> Vec<(String, Binding)> {
        let e = env.borrow();
        e.bindings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Restore a [`Env::snapshot_bindings`] snapshot into `env`, inserting or
    /// overwriting the named slots. Bindings absent from `env` are created;
    /// bindings present in `env` but absent from the snapshot are left alone.
    pub fn restore_bindings(env: &EnvRef, bindings: &[(String, Binding)]) {
        let mut e = env.borrow_mut();
        for (name, binding) in bindings {
            e.bindings.insert(name.clone(), binding.clone());
        }
    }

    /// Copy `let`/`const`/`param` bindings from `from` into `to` (same
    /// names, current values). Used for per-iteration `for (let ...)`
    /// environments; `var`/`function`/`builtin` bindings are skipped.
    pub fn copy_lexical(from: &EnvRef, to: &EnvRef) {
        let snapshot: Vec<(String, Binding)> = {
            let e = from.borrow();
            e.bindings
                .iter()
                .filter(|(_, b)| {
                    matches!(
                        b.kind,
                        BindingKind::Let | BindingKind::Const | BindingKind::Param
                    )
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        let mut e = to.borrow_mut();
        for (k, v) in snapshot {
            e.bindings.insert(k, v);
        }
    }
}
