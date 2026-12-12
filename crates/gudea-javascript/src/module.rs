//! ES module linking and evaluation over the existing parser/AST/interpreter.
//!
//! This is a **host-driven** module runtime: there is no filesystem or URL
//! I/O in the engine. The caller supplies a resolver closure
//! `Fn(&str) -> Option<String>` that maps a specifier string (exactly as it
//! appears in `import`/`export ... from`) to module **source text**. The root
//! module is supplied by specifier + source through [`ModuleGraph::add`] (or
//! [`eval_module`]). All dependency discovery, cycle detection, linking and
//! evaluation are deterministic (insertion order + source order only).
//!
//! # What is implemented
//!
//! - Dependencies from `import ...`, `import 'side-effect'`,
//!   `export { ... } from '...'` and `export * from '...'`.
//! - Deterministic cycle detection ([`ModuleGraph::cycles`]) and a stable
//!   dependency-first post-order ([`ModuleGraph::post_order`]); cycles are
//!   *allowed*, not rejected.
//! - Live bindings: `export let/var/const/function/class`,
//!   `export { x as y }`, `export default`, `export { ... } from`,
//!   `export * from`, `export * as ns from`, named/default/namespace imports
//!   and side-effect imports. Reads go through the exporting module's
//!   environment every time, so later writes are observed (including through
//!   re-export chains).
//! - Module scope isolation: every module gets a function-scope environment
//!   whose parent is the shared global environment; `var`, `let`, `const`,
//!   functions and classes never leak into other modules or the globals.
//!   Function declarations of *all* modules are hoisted before any body
//!   runs, so cyclic imports of hoisted functions do not raise spurious
//!   `ReferenceError`s. Module bodies are strict (no implicit globals).
//! - One shared interpreter (hence one shared global/builtin/host set) for
//!   the whole graph; each module body is evaluated exactly once.
//! - Dynamic `import()` (V1, registry-based): `import(specifier)` resolves
//!   against the *same* registry static imports use — modules already in
//!   the graph, plus anything the resolver can supply for a new specifier.
//!   It returns a Promise (settled through the host-pumped microtask queue;
//!   no implicit event loop, threads, filesystem or network loading) that
//!   fulfils with the module namespace after the target's dependency
//!   closure has evaluated, dependency-first. Repeated imports of one
//!   specifier return the same namespace object and evaluate it once.
//!   Specifiers must be strings (no coercion in V1); an unknown specifier
//!   *rejects* the promise with a `TypeError` rather than throwing.
//!   Modules reachable only through a literal `import('...')` are loaded
//!   (parsed and linked) during [`ModuleGraph::link`] but stay
//!   *unevaluated* until actually imported; computed specifiers load at
//!   import time. Through [`ModuleGraph::evaluate_async`] a dynamically
//!   imported graph may itself use top-level `await`; through the
//!   synchronous [`ModuleGraph::evaluate`] a top-level-`await` dynamic
//!   target rejects the import promise. Imports issued after evaluation
//!   finished (e.g. from an exported `async function` the host calls
//!   later) resolve from the registry's cache/sources over the graph's
//!   global environment; see the limits below.
//!
//! # Non-goals (explicitly not implemented)
//!
//! - `import.meta` is evaluated as a per-module object with a `url`
//!   property holding the module's specifier verbatim (V1 has no URL
//!   resolution layer); there is no real URL/path resolution, no loader
//!   caching by URL, no import attributes, no frozen namespace objects, no
//!   `Symbol.toStringTag`, no second `import()` argument (options).
//! - Assignment to an import binding is a runtime `TypeError` (the spec's
//!   early error is not implemented). Missing named exports are reported as a
//!   runtime `SyntaxError`-kind [`JsError`] rather than a link-time host error.
//! - Dynamic-import limits (V1): literal targets are preloaded at link
//!   time, so one that fails to parse or whose own static dependencies
//!   cannot be resolved fails the graph link even if the `import()` never
//!   executes (computed specifiers defer all of this to import time, where
//!   it rejects the promise instead). After graph evaluation has finished, an
//!   import of a specifier that was never loaded into the graph rejects
//!   (the resolver is borrowed from the caller and cannot outlive it); and
//!   such a post-evaluation load evaluates its static dependencies in a
//!   fresh subgraph over the shared global environment, so a dependency
//!   shared with the original graph is a distinct instance there (direct
//!   re-imports still hit the namespace cache and stay identical).
//! - Async module graphs are driven only through
//!   [`ModuleGraph::evaluate_async`]; Promises otherwise behave as in
//!   [`crate::promise`].

use crate::ast::{
    ArrowBody, Class, Declarator, ExportDecl, ExportDefaultDecl, Expr, ForInit, Ident, ImportDecl,
    ImportSpecifier, MethodDef, ModuleName, ObjectPatProp, ObjectProp, Pattern, Program, PropKey,
    Stmt, VarDecl, VarKind,
};
use crate::env::{BindingKind, Env, EnvRef};
use crate::error::{JsError, JsErrorKind};
use crate::interp::{DynamicImportState, DynamicImportStateRef, Interp};
use crate::parser::parse_module;
use crate::span::Span;
use crate::value::{JsObject, NativeCallback, NativeFn, ObjectKind, Property, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// Internal name of the synthesized binding used by `export default <expr>`.
const DEFAULT_NAME: &str = "__gudea$default";

/// Hidden environment binding holding a module's `import.meta` object.
/// The leading NUL makes the name unspellable from JS source (identifiers
/// can never contain it), so user code can neither read nor overwrite it.
/// `Expr::ImportMeta` evaluation looks it up through the lexical env chain,
/// which binds the meta object to the module where each function was
/// *defined* rather than to whichever module happens to be running.
pub(crate) const IMPORT_META_BINDING: &str = "\u{0}import.meta";

// ---------------------------------------------------------------------------
// Live readers
// ---------------------------------------------------------------------------

/// A live reader for one exported name: calling [`BindingReader::read`]
/// observes the current value in the exporting module.
#[derive(Clone)]
pub struct BindingReader {
    get: Rc<dyn Fn() -> Result<Value, JsError>>,
}

impl BindingReader {
    fn new(get: Rc<dyn Fn() -> Result<Value, JsError>>) -> Self {
        BindingReader { get }
    }

    /// Read the current value of the binding.
    pub fn read(&self) -> Result<Value, JsError> {
        (self.get)()
    }
}

impl fmt::Debug for BindingReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BindingReader")
    }
}

/// A module's export map. Readers are indirected through a shared cell so a
/// re-export can be linked even when the target module is not linked yet
/// (which is what makes cycles safe).
#[derive(Clone)]
struct ExportTable(Rc<RefCell<HashMap<String, BindingReader>>>);

impl ExportTable {
    fn new() -> Self {
        ExportTable(Rc::new(RefCell::new(HashMap::new())))
    }

    fn insert(&self, name: String, reader: BindingReader) {
        self.0.borrow_mut().insert(name, reader);
    }

    fn contains(&self, name: &str) -> bool {
        self.0.borrow().contains_key(name)
    }

    /// Reader that resolves `name` through this table *at read time*.
    fn reader(&self, name: &str) -> BindingReader {
        let table = self.0.clone();
        let name = name.to_string();
        BindingReader::new(Rc::new(move || {
            let found = table.borrow().get(&name).cloned();
            match found {
                Some(reader) => reader.read(),
                None => Err(JsError::new(
                    JsErrorKind::ReferenceError,
                    format!("Module does not export '{name}'"),
                    Span::default(),
                )),
            }
        }))
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.0.borrow().keys().cloned().collect();
        names.sort();
        names
    }
}

// ---------------------------------------------------------------------------
// Public namespace
// ---------------------------------------------------------------------------

/// A linked, evaluated module namespace object (the value of `import *`).
#[derive(Clone)]
pub struct ModuleNamespace {
    value: Value,
    names: Vec<String>,
    exports: ExportTable,
}

impl ModuleNamespace {
    /// The namespace as a JS value (a null-prototype object with accessor
    /// properties).
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Consume the namespace, yielding its JS value.
    pub fn into_value(self) -> Value {
        self.value
    }

    /// Exported names, sorted lexicographically for determinism.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Read a live export by name.
    pub fn get(&self, name: &str) -> Result<Value, JsError> {
        self.exports.reader(name).read()
    }

    /// Stable, test-friendly rendering of the namespace object.
    pub fn to_debug_string(&self) -> String {
        self.value.to_debug_string()
    }
}

impl fmt::Debug for ModuleNamespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ModuleNamespace({:?})", self.names)
    }
}

// ---------------------------------------------------------------------------
// Link metadata
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ImportLink {
    Named {
        local: String,
        imported: String,
        from: String,
    },
    Default {
        local: String,
        from: String,
    },
    Namespace {
        local: String,
        from: String,
    },
}

struct ModuleRec {
    specifier: String,
    source: String,
    program: Program,
    /// Unique dependency specifiers in source order.
    deps: Vec<String>,
    /// Body with import/export items lowered to ordinary statements.
    lowered: Vec<Stmt>,
    /// Populated before any body executes.
    env: Option<EnvRef>,
    exports: ExportTable,
    /// Populated once namespaces are built.
    namespace: Option<ModuleNamespace>,
    /// Shared cell used by `export * as ns` readers.
    namespace_cell: Rc<RefCell<Option<Value>>>,
    /// `export * from '...'` sources.
    stars: Vec<String>,
    imports: Vec<ImportLink>,
    evaluated: bool,
    /// Reachable only through dynamic `import()` (not from any root via
    /// static edges): loaded and linked up front, but not evaluated during
    /// the initial graph evaluation. Recomputed by
    /// [`ModuleGraph::compute_lazy_flags`].
    lazy: bool,
    /// Export/import links have been collected for this module.
    export_linked: bool,
    /// Hoisting, namespace creation and import bindings are done.
    prepared: bool,
}

// ---------------------------------------------------------------------------
// AST helpers
// ---------------------------------------------------------------------------

fn module_name_string(name: &ModuleName) -> String {
    match name {
        ModuleName::Ident(id) => id.name.clone(),
        ModuleName::Str { cooked, .. } => cooked.clone(),
    }
}

fn pattern_names(pat: &Pattern, out: &mut Vec<String>) {
    match pat {
        Pattern::Ident(id) => out.push(id.name.clone()),
        Pattern::Array { elements, .. } => {
            for el in elements.iter().flatten() {
                pattern_names(el, out);
            }
        }
        Pattern::Object { props, rest, .. } => {
            for p in props {
                match p {
                    crate::ast::ObjectPatProp::Prop { value, .. } => pattern_names(value, out),
                    crate::ast::ObjectPatProp::Rest { target, .. } => pattern_names(target, out),
                }
            }
            if let Some(r) = rest {
                pattern_names(r, out);
            }
        }
        Pattern::Assign { target, .. } | Pattern::Rest { target, .. } => pattern_names(target, out),
        Pattern::Member { .. } => {}
    }
}

fn declaration_names(stmt: &Stmt) -> Vec<String> {
    let mut names = Vec::new();
    match stmt {
        Stmt::VarDecl { decl, .. } => {
            for d in &decl.decls {
                pattern_names(&d.pat, &mut names);
            }
        }
        Stmt::FunctionDecl(f) => {
            if let Some(n) = &f.name {
                names.push(n.name.clone());
            }
        }
        Stmt::ClassDecl(c) => {
            if let Some(n) = &c.name {
                names.push(n.name.clone());
            }
        }
        _ => {}
    }
    names
}

/// Collect the literal specifiers of every `import('...')` in `stmts`, in
/// source order. Used at link time to *preload* (parse + link, but not
/// evaluate) likely dynamic targets, so that a later `import()` — including
/// one issued after this graph has finished evaluating — can find the
/// module in the registry. Computed specifiers are not collected here;
/// they load through the resolver when the import actually executes.
fn collect_dynamic_specifiers(stmts: &[Stmt], out: &mut Vec<String>) {
    for stmt in stmts {
        collect_dynamic_from_stmt(stmt, out);
    }
}

fn literal_dynamic_specifier(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Str { cooked, .. } => Some(cooked.clone()),
        Expr::Paren { inner, .. } => literal_dynamic_specifier(inner),
        Expr::Template(t) if t.substitutions.is_empty() => {
            t.chunks.first().and_then(|c| c.cooked.clone())
        }
        _ => None,
    }
}

fn collect_dynamic_from_key(key: &PropKey, out: &mut Vec<String>) {
    if let PropKey::Computed { expr, .. } = key {
        collect_dynamic_from_expr(expr, out);
    }
}

fn collect_dynamic_from_pattern(pat: &Pattern, out: &mut Vec<String>) {
    match pat {
        Pattern::Ident(_) => {}
        Pattern::Array { elements, .. } => {
            for el in elements.iter().flatten() {
                collect_dynamic_from_pattern(el, out);
            }
        }
        Pattern::Object { props, rest, .. } => {
            for prop in props {
                match prop {
                    ObjectPatProp::Prop { key, value, .. } => {
                        collect_dynamic_from_key(key, out);
                        collect_dynamic_from_pattern(value, out);
                    }
                    ObjectPatProp::Rest { target, .. } => {
                        collect_dynamic_from_pattern(target, out);
                    }
                }
            }
            if let Some(r) = rest {
                collect_dynamic_from_pattern(r, out);
            }
        }
        Pattern::Assign { target, value, .. } => {
            collect_dynamic_from_pattern(target, out);
            collect_dynamic_from_expr(value, out);
        }
        Pattern::Rest { target, .. } => collect_dynamic_from_pattern(target, out),
        Pattern::Member {
            object, property, ..
        } => {
            collect_dynamic_from_expr(object, out);
            collect_dynamic_from_key(property, out);
        }
    }
}

fn collect_dynamic_from_method(method: &MethodDef, out: &mut Vec<String>) {
    for param in &method.params {
        collect_dynamic_from_pattern(param, out);
    }
    collect_dynamic_specifiers(&method.body, out);
}

fn collect_dynamic_from_class(class: &Class, out: &mut Vec<String>) {
    if let Some(super_class) = &class.super_class {
        collect_dynamic_from_expr(super_class, out);
    }
    for member in &class.members {
        match member {
            crate::ast::ClassMember::Method(method) => {
                collect_dynamic_from_method(method, out);
            }
            crate::ast::ClassMember::Field { key, value, .. } => {
                collect_dynamic_from_key(key, out);
                if let Some(value) = value {
                    collect_dynamic_from_expr(value, out);
                }
            }
            crate::ast::ClassMember::StaticBlock { body, .. } => {
                collect_dynamic_specifiers(body, out);
            }
        }
    }
}

fn collect_dynamic_from_expr(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::ImportCall { source, .. } => {
            if let Some(spec) = literal_dynamic_specifier(source) {
                out.push(spec);
            }
            collect_dynamic_from_expr(source, out);
        }
        Expr::Template(t) => {
            for sub in &t.substitutions {
                collect_dynamic_from_expr(sub, out);
            }
        }
        Expr::Array(a) => {
            for el in a.elements.iter().flatten() {
                collect_dynamic_from_expr(el, out);
            }
        }
        Expr::Object(o) => {
            for prop in &o.props {
                match prop {
                    ObjectProp::Prop { key, value, .. } => {
                        collect_dynamic_from_key(key, out);
                        collect_dynamic_from_expr(value, out);
                    }
                    ObjectProp::Shorthand { .. } => {}
                    ObjectProp::ShorthandDefault { value, .. } => {
                        collect_dynamic_from_expr(value, out);
                    }
                    ObjectProp::Method { method } => {
                        collect_dynamic_from_method(method, out);
                    }
                    ObjectProp::Spread { spread } => {
                        collect_dynamic_from_expr(&spread.argument, out);
                    }
                }
            }
        }
        Expr::Function(f) => {
            for param in &f.params {
                collect_dynamic_from_pattern(param, out);
            }
            collect_dynamic_specifiers(&f.body, out);
        }
        Expr::Arrow(a) => {
            for param in &a.params {
                collect_dynamic_from_pattern(param, out);
            }
            match &a.body {
                ArrowBody::Expr(e) => collect_dynamic_from_expr(e, out),
                ArrowBody::Block(body) => collect_dynamic_specifiers(body, out),
            }
        }
        Expr::Class(c) => collect_dynamic_from_class(c, out),
        Expr::Paren { inner, .. } => collect_dynamic_from_expr(inner, out),
        Expr::Spread(s) => collect_dynamic_from_expr(&s.argument, out),
        Expr::Unary { argument, .. }
        | Expr::Update { argument, .. }
        | Expr::Await { argument, .. } => collect_dynamic_from_expr(argument, out),
        Expr::Yield {
            argument: Some(argument),
            ..
        } => collect_dynamic_from_expr(argument, out),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            collect_dynamic_from_expr(left, out);
            collect_dynamic_from_expr(right, out);
        }
        Expr::Assign { target, value, .. } => {
            collect_dynamic_from_pattern(target, out);
            collect_dynamic_from_expr(value, out);
        }
        Expr::Cond {
            test,
            consequent,
            alternate,
            ..
        } => {
            collect_dynamic_from_expr(test, out);
            collect_dynamic_from_expr(consequent, out);
            collect_dynamic_from_expr(alternate, out);
        }
        Expr::Sequence { exprs, .. } => {
            for e in exprs {
                collect_dynamic_from_expr(e, out);
            }
        }
        Expr::Call { callee, args, .. } | Expr::New { callee, args, .. } => {
            collect_dynamic_from_expr(callee, out);
            for arg in args {
                collect_dynamic_from_expr(arg, out);
            }
        }
        Expr::Member {
            object, property, ..
        } => {
            collect_dynamic_from_expr(object, out);
            collect_dynamic_from_key(property, out);
        }
        Expr::TaggedTemplate { tag, template, .. } => {
            collect_dynamic_from_expr(tag, out);
            for sub in &template.substitutions {
                collect_dynamic_from_expr(sub, out);
            }
        }
        _ => {}
    }
}

fn collect_dynamic_from_stmt(stmt: &Stmt, out: &mut Vec<String>) {
    match stmt {
        Stmt::Expr { expr, .. } => collect_dynamic_from_expr(expr, out),
        Stmt::Block { body, .. } => collect_dynamic_specifiers(body, out),
        Stmt::Empty { .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. }
        | Stmt::Debugger { .. }
        | Stmt::Import(_) => {}
        Stmt::VarDecl { decl, .. } => {
            for d in &decl.decls {
                collect_dynamic_from_pattern(&d.pat, out);
                if let Some(init) = &d.init {
                    collect_dynamic_from_expr(init, out);
                }
            }
        }
        Stmt::If {
            test,
            consequent,
            alternate,
            ..
        } => {
            collect_dynamic_from_expr(test, out);
            collect_dynamic_from_stmt(consequent, out);
            if let Some(alt) = alternate {
                collect_dynamic_from_stmt(alt, out);
            }
        }
        Stmt::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            match init {
                Some(ForInit::Var(decl)) => {
                    for d in &decl.decls {
                        collect_dynamic_from_pattern(&d.pat, out);
                        if let Some(init) = &d.init {
                            collect_dynamic_from_expr(init, out);
                        }
                    }
                }
                Some(ForInit::Expr(e)) => collect_dynamic_from_expr(e, out),
                None => {}
            }
            if let Some(test) = test {
                collect_dynamic_from_expr(test, out);
            }
            if let Some(update) = update {
                collect_dynamic_from_expr(update, out);
            }
            collect_dynamic_from_stmt(body, out);
        }
        Stmt::ForIn {
            target,
            object,
            body,
            ..
        }
        | Stmt::ForOf {
            target,
            object,
            body,
            ..
        } => {
            collect_dynamic_from_pattern(target, out);
            collect_dynamic_from_expr(object, out);
            collect_dynamic_from_stmt(body, out);
        }
        Stmt::While { test, body, .. } => {
            collect_dynamic_from_expr(test, out);
            collect_dynamic_from_stmt(body, out);
        }
        Stmt::DoWhile { body, test, .. } => {
            collect_dynamic_from_stmt(body, out);
            collect_dynamic_from_expr(test, out);
        }
        Stmt::Switch {
            discriminant,
            cases,
            ..
        } => {
            collect_dynamic_from_expr(discriminant, out);
            for case in cases {
                if let Some(test) = &case.test {
                    collect_dynamic_from_expr(test, out);
                }
                collect_dynamic_specifiers(&case.body, out);
            }
        }
        Stmt::Try {
            block,
            handler,
            finalizer,
            ..
        } => {
            collect_dynamic_specifiers(block, out);
            if let Some(handler) = handler {
                if let Some(param) = &handler.param {
                    collect_dynamic_from_pattern(param, out);
                }
                collect_dynamic_specifiers(&handler.body, out);
            }
            if let Some(finalizer) = finalizer {
                collect_dynamic_specifiers(finalizer, out);
            }
        }
        Stmt::Throw { argument, .. } => collect_dynamic_from_expr(argument, out),
        Stmt::Return { argument, .. } => {
            if let Some(argument) = argument {
                collect_dynamic_from_expr(argument, out);
            }
        }
        Stmt::Labeled { body, .. } => collect_dynamic_from_stmt(body, out),
        Stmt::With { object, body, .. } => {
            collect_dynamic_from_expr(object, out);
            collect_dynamic_from_stmt(body, out);
        }
        Stmt::FunctionDecl(f) => {
            for param in &f.params {
                collect_dynamic_from_pattern(param, out);
            }
            collect_dynamic_specifiers(&f.body, out);
        }
        Stmt::ClassDecl(c) => collect_dynamic_from_class(c, out),
        Stmt::Export(decl) => match decl {
            ExportDecl::Decl { decl, .. } => collect_dynamic_from_stmt(decl, out),
            ExportDecl::Default { decl, .. } => match decl {
                ExportDefaultDecl::Expr(e) => collect_dynamic_from_expr(e, out),
                ExportDefaultDecl::Function(f) => {
                    for param in &f.params {
                        collect_dynamic_from_pattern(param, out);
                    }
                    collect_dynamic_specifiers(&f.body, out);
                }
                ExportDefaultDecl::Class(c) => collect_dynamic_from_class(c, out),
            },
            ExportDecl::Named { .. } | ExportDecl::All { .. } => {}
        },
    }
}

/// Lower module items to statements the ordinary evaluator understands.
/// Import bindings are installed directly in the module environment by the
/// linker, so imports disappear here; exports of declarations keep their
/// declaration; `export default <expr>` becomes a `let` binding.
fn lower_body(body: &[Stmt]) -> Vec<Stmt> {
    let mut out = Vec::new();
    for stmt in body {
        match stmt {
            Stmt::Import(_) => {}
            Stmt::Export(ExportDecl::Decl { decl, .. }) => out.push((**decl).clone()),
            Stmt::Export(ExportDecl::Named { .. }) | Stmt::Export(ExportDecl::All { .. }) => {}
            Stmt::Export(ExportDecl::Default { decl, .. }) => match decl {
                ExportDefaultDecl::Expr(e) => out.push(let_named(DEFAULT_NAME, e.clone())),
                ExportDefaultDecl::Function(f) => match &f.name {
                    Some(_) => out.push(Stmt::FunctionDecl(f.clone())),
                    None => {
                        let expr = Expr::Function(Box::new(f.clone()));
                        out.push(let_named(DEFAULT_NAME, expr));
                    }
                },
                ExportDefaultDecl::Class(c) => match &c.name {
                    Some(_) => out.push(Stmt::ClassDecl(c.clone())),
                    None => {
                        let expr = Expr::Class(Box::new(c.clone()));
                        out.push(let_named(DEFAULT_NAME, expr));
                    }
                },
            },
            other => out.push(other.clone()),
        }
    }
    out
}

fn let_named(name: &str, init: Expr) -> Stmt {
    let span = Span::default();
    Stmt::VarDecl {
        decl: VarDecl {
            kind: VarKind::Let,
            decls: vec![Declarator {
                pat: Pattern::Ident(Ident {
                    name: name.to_string(),
                    span,
                }),
                init: Some(init),
                span,
            }],
            span,
        },
        span,
    }
}

// ---------------------------------------------------------------------------
// Module graph
// ---------------------------------------------------------------------------

/// A deterministic ES module graph. No filesystem or URL access: the caller's
/// resolver maps specifier strings to source text.
pub struct ModuleGraph<'a> {
    resolver: &'a dyn Fn(&str) -> Option<String>,
    hosts: Vec<(String, Value)>,
    modules: Vec<ModuleRec>,
    index: HashMap<String, usize>,
    /// Indices explicitly added by the caller (evaluation roots).
    roots: Vec<usize>,
    post_order: Vec<usize>,
    post_order_specifiers: Vec<String>,
    cycles: Vec<Vec<String>>,
    /// Shared interpreter (one global/builtin/host set for the whole graph).
    interp: Option<Interp>,
    /// Registry behind dynamic `import()` for this graph (created lazily).
    dynamic_state: Option<DynamicImportStateRef>,
    linked: bool,
    evaluated: bool,
}

impl<'a> ModuleGraph<'a> {
    /// Create a graph using `resolver` for every dependency not explicitly
    /// added with [`Self::add`].
    pub fn new(resolver: &'a dyn Fn(&str) -> Option<String>) -> Self {
        ModuleGraph {
            resolver,
            hosts: Vec::new(),
            modules: Vec::new(),
            index: HashMap::new(),
            roots: Vec::new(),
            post_order: Vec::new(),
            post_order_specifiers: Vec::new(),
            cycles: Vec::new(),
            interp: None,
            dynamic_state: None,
            linked: false,
            evaluated: false,
        }
    }

    /// Like [`Self::new`], with host globals installed in the shared global
    /// environment before any module body runs.
    pub fn new_with_hosts<I>(resolver: &'a dyn Fn(&str) -> Option<String>, hosts: I) -> Self
    where
        I: IntoIterator<Item = (String, Value)>,
    {
        let mut graph = Self::new(resolver);
        graph.hosts = hosts.into_iter().collect();
        graph
    }

    /// Parse and add a root module under `specifier`.
    pub fn add(
        &mut self,
        specifier: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<usize, JsError> {
        let specifier = specifier.into();
        let source = source.into();
        if self.index.contains_key(&specifier) {
            return Err(JsError::new(
                JsErrorKind::TypeError,
                format!("Duplicate module specifier '{specifier}'"),
                Span::default(),
            ));
        }
        let program = parse_module(&source).map_err(|e| JsError::from_syntax(&e, &source))?;
        let mut deps = Vec::new();
        let mut seen = HashSet::new();
        for stmt in &program.body {
            let src = match stmt {
                Stmt::Import(d) => Some(d.source.as_str()),
                Stmt::Export(ExportDecl::Named {
                    source: Some(s), ..
                }) => Some(s.as_str()),
                Stmt::Export(ExportDecl::All { source, .. }) => Some(source.as_str()),
                _ => None,
            };
            if let Some(s) = src {
                if seen.insert(s.to_string()) {
                    deps.push(s.to_string());
                }
            }
        }
        let lowered = lower_body(&program.body);
        let idx = self.modules.len();
        self.index.insert(specifier.clone(), idx);
        self.roots.push(idx);
        self.modules.push(ModuleRec {
            specifier,
            source,
            program,
            deps,
            lowered,
            env: None,
            exports: ExportTable::new(),
            namespace: None,
            namespace_cell: Rc::new(RefCell::new(None)),
            stars: Vec::new(),
            imports: Vec::new(),
            evaluated: false,
            lazy: false,
            export_linked: false,
            prepared: false,
        });
        self.linked = false;
        self.evaluated = false;
        Ok(idx)
    }

    /// Number of parsed modules (root + resolved dependencies).
    pub fn module_count(&self) -> usize {
        self.modules.len()
    }

    /// Specifier of a module by index.
    pub fn specifier(&self, index: usize) -> Option<&str> {
        self.modules.get(index).map(|m| m.specifier.as_str())
    }

    /// Module index by specifier, if known.
    pub fn module_index(&self, specifier: &str) -> Option<usize> {
        self.index.get(specifier).copied()
    }

    /// Dependency-first order (deterministic). Available after [`Self::link`]
    /// or evaluation.
    pub fn post_order(&self) -> &[String] {
        &self.post_order_specifiers
    }

    /// Cycles found during linking, each a deterministic path of distinct
    /// specifiers, rotated so the lexicographically smallest comes first.
    pub fn cycles(&self) -> &[Vec<String>] {
        &self.cycles
    }

    /// True when any cycle was found.
    pub fn has_cycle(&self) -> bool {
        !self.cycles.is_empty()
    }

    /// Namespace of an evaluated module by specifier.
    pub fn namespace(&self, specifier: &str) -> Option<&ModuleNamespace> {
        self.index
            .get(specifier)
            .and_then(|&i| self.modules[i].namespace.as_ref())
    }

    /// Resolve all reachable dependencies, detect cycles and compute the
    /// post-order, then wire export readers. Idempotent.
    pub fn link(&mut self) -> Result<(), JsError> {
        if self.linked {
            return Ok(());
        }
        self.load_all_dependencies()?;
        self.compute_lazy_flags();
        self.compute_order();
        self.ensure_environments()?;
        self.collect_links()?;
        self.propagate_stars();
        self.validate_imports()?;
        self.sync_dynamic_sources();
        self.linked = true;
        Ok(())
    }

    /// The dynamic-import registry for this graph, created on first use.
    fn dynamic_state(&mut self) -> DynamicImportStateRef {
        if self.dynamic_state.is_none() {
            self.dynamic_state = Some(Rc::new(RefCell::new(DynamicImportState::new())));
        }
        self.dynamic_state.clone().unwrap()
    }

    /// Publish every loaded module's source into the dynamic registry, so
    /// post-evaluation `import()` calls can rebuild a subgraph from them.
    fn sync_dynamic_sources(&self) {
        if let Some(state) = &self.dynamic_state {
            let mut st = state.borrow_mut();
            for m in &self.modules {
                st.sources.insert(m.specifier.clone(), m.source.clone());
            }
        }
    }

    /// Load static dependencies and preload literal-`import()` targets
    /// until neither adds a new module.
    fn load_all_dependencies(&mut self) -> Result<(), JsError> {
        loop {
            self.load_dependencies()?;
            if self.load_literal_dynamic_deps()? == 0 {
                break;
            }
        }
        Ok(())
    }

    /// Parse and add (as non-roots) every literal dynamic-import target the
    /// resolver can supply. Unknown literals are skipped quietly: the
    /// import may never execute, and if it does, the runtime rejection
    /// path reports it. Returns how many modules were added.
    fn load_literal_dynamic_deps(&mut self) -> Result<usize, JsError> {
        let resolver = self.resolver;
        let mut added = 0usize;
        let mut i = 0usize;
        while i < self.modules.len() {
            let body = self.modules[i].program.body.clone();
            let mut specs = Vec::new();
            collect_dynamic_specifiers(&body, &mut specs);
            for spec in specs {
                if self.index.contains_key(&spec) {
                    continue;
                }
                if let Some(source) = resolver(&spec) {
                    self.add_without_root(spec, source)?;
                    added += 1;
                }
            }
            i += 1;
        }
        Ok(added)
    }

    /// Mark modules that are not reachable from any root through static
    /// edges as `lazy`: linked up front, evaluated only on `import()`.
    fn compute_lazy_flags(&mut self) {
        let mut reachable = vec![false; self.modules.len()];
        let mut stack = self.roots.clone();
        while let Some(idx) = stack.pop() {
            if reachable[idx] {
                continue;
            }
            reachable[idx] = true;
            for dep in self.modules[idx].deps.clone() {
                if let Some(&j) = self.index.get(&dep) {
                    stack.push(j);
                }
            }
        }
        for (i, m) in self.modules.iter_mut().enumerate() {
            m.lazy = !reachable[i];
        }
    }

    /// Evaluate the first added root and return its namespace.
    pub fn evaluate(&mut self) -> Result<ModuleNamespace, JsError> {
        let root = *self
            .roots
            .first()
            .ok_or_else(|| Self::graph_error("No root module was added"))?;
        let namespaces = self.evaluate_indices(&[root])?;
        Ok(namespaces.into_iter().next().unwrap())
    }

    /// Evaluate the graph, driving module top-level `await` to completion.
    ///
    /// Microtasks are pumped explicitly until each suspended module body
    /// settles; no implicit event loop or timer is involved.
    pub fn evaluate_async(&mut self) -> Result<ModuleNamespace, JsError> {
        let root = *self
            .roots
            .first()
            .ok_or_else(|| Self::graph_error("No root module was added"))?;
        let namespaces = self.evaluate_indices_async(&[root])?;
        Ok(namespaces.into_iter().next().unwrap())
    }

    /// Evaluate a module by specifier. The whole graph is evaluated in
    /// post-order (module evaluation is a graph-wide operation).
    pub fn evaluate_module(&mut self, specifier: &str) -> Result<ModuleNamespace, JsError> {
        let idx = self
            .index
            .get(specifier)
            .copied()
            .ok_or_else(|| Self::graph_error(format!("Unknown module '{specifier}'")))?;
        self.evaluate_indices(&[idx])?
            .into_iter()
            .next()
            .ok_or_else(|| Self::graph_error("Module namespace was not created"))
    }

    /// Evaluate the graph and return namespaces for the given specifiers in
    /// the same order.
    pub fn evaluate_many(&mut self, specifiers: &[&str]) -> Result<Vec<ModuleNamespace>, JsError> {
        let mut indices = Vec::new();
        for spec in specifiers {
            let idx = self
                .index
                .get(*spec)
                .copied()
                .ok_or_else(|| Self::graph_error(format!("Unknown module '{spec}'")))?;
            indices.push(idx);
        }
        self.evaluate_indices(&indices)
    }

    fn graph_error(msg: impl Into<String>) -> JsError {
        JsError::new(JsErrorKind::TypeError, msg, Span::default())
    }

    // -- loading / ordering -------------------------------------------------

    fn load_dependencies(&mut self) -> Result<(), JsError> {
        let resolver = self.resolver;
        let mut i = 0usize;
        while i < self.modules.len() {
            let (deps, from) = {
                let m = &self.modules[i];
                (m.deps.clone(), m.specifier.clone())
            };
            for dep in deps {
                if self.index.contains_key(&dep) {
                    continue;
                }
                let source = resolver(&dep).ok_or_else(|| {
                    JsError::new(
                        JsErrorKind::ReferenceError,
                        format!("Cannot resolve module '{dep}' imported from '{from}'"),
                        Span::default(),
                    )
                })?;
                // A dependency is not an evaluation root.
                let idx = self.modules.len();
                self.add_without_root(dep, source)?;
                debug_assert_eq!(idx, self.modules.len() - 1);
            }
            i += 1;
        }
        Ok(())
    }

    fn add_without_root(
        &mut self,
        specifier: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<usize, JsError> {
        let idx = self.add(specifier, source)?;
        self.roots.pop();
        Ok(idx)
    }

    /// Create the shared interpreter and one isolated function-scope
    /// environment per module. Export readers capture these environments, so
    /// this must happen before [`Self::collect_links`].
    fn ensure_environments(&mut self) -> Result<(), JsError> {
        if self.interp.is_none() {
            let root = *self
                .roots
                .first()
                .ok_or_else(|| Self::graph_error("No root module was added"))?;
            let root_source = self.modules[root].source.clone();
            self.interp = Some(Interp::new_with_hosts(
                &root_source,
                self.hosts.iter().cloned(),
            ));
        }
        // Wire the dynamic-import registry into this graph's interpreter
        // (and the thread-local slot callback interpreters consult).
        let state = self.dynamic_state();
        crate::interp::install_dynamic_import_state(state.clone());
        {
            let interp = self.interp.as_mut().unwrap();
            interp.set_dynamic_imports(state.clone());
            let mut st = state.borrow_mut();
            st.global = Some(interp.global_env());
            st.arena = Some(interp.gc_arena());
        }
        let global = self.interp.as_ref().unwrap().global_env();
        for m in &mut self.modules {
            if m.env.is_none() {
                // `function_scope = true` keeps `var` inside the module
                // instead of hoisting it into the shared global environment.
                m.env = Some(Env::new(Some(global.clone()), true));
            }
        }
        // Install each module's `import.meta` object in its own environment
        // (created once per module, mirroring the spec's per-module-record
        // `[[ImportMeta]]`). Functions capture this env, so `import.meta`
        // resolves to the defining module's object whenever they run —
        // during module evaluation and long after it finished.
        //
        // GUDEA V1 has no URL resolution layer (the resolver maps opaque
        // specifier strings to sources), so `url` is the specifier verbatim.
        for m in &self.modules {
            let env = m.env.as_ref().unwrap();
            if Env::try_get(env, IMPORT_META_BINDING)
                .ok()
                .flatten()
                .is_none()
            {
                let obj = JsObject::ordinary(None);
                let value = Value::Object(obj.clone());
                let mut o = obj.borrow_mut();
                o.props.insert(
                    "url".to_string(),
                    Property::Data(Value::str(m.specifier.clone())),
                );
                o.prop_order.push("url".to_string());
                Env::declare(env, IMPORT_META_BINDING, value, BindingKind::Const);
            }
        }
        Ok(())
    }

    fn compute_order(&mut self) {
        let n = self.modules.len();
        let mut color = vec![0u8; n]; // 0 = white, 1 = gray, 2 = black
        let mut stack: Vec<usize> = Vec::new();
        let mut post: Vec<usize> = Vec::new();
        let mut cycles: Vec<Vec<String>> = Vec::new();
        let roots = self.roots.clone();

        for root in roots {
            if color[root] != 0 {
                continue;
            }
            self.dfs_order(root, &mut color, &mut stack, &mut post, &mut cycles);
        }
        for i in 0..n {
            if color[i] == 0 {
                self.dfs_order(i, &mut color, &mut stack, &mut post, &mut cycles);
            }
        }

        // Canonicalize and deduplicate cycles deterministically.
        let mut unique: Vec<Vec<String>> = Vec::new();
        for cycle in cycles {
            if let Some(pos) = cycle
                .iter()
                .position(|s| cycle.iter().all(|other| s.as_str() <= other.as_str()))
            {
                let rotated: Vec<String> = cycle[pos..]
                    .iter()
                    .chain(cycle[..pos].iter())
                    .cloned()
                    .collect();
                if !unique.contains(&rotated) {
                    unique.push(rotated);
                }
            }
        }
        unique.sort();
        self.cycles = unique;
        self.post_order = post;
        self.post_order_specifiers = self
            .post_order
            .iter()
            .map(|&i| self.modules[i].specifier.clone())
            .collect();
    }

    fn dfs_order(
        &self,
        idx: usize,
        color: &mut [u8],
        stack: &mut Vec<usize>,
        post: &mut Vec<usize>,
        cycles: &mut Vec<Vec<String>>,
    ) {
        color[idx] = 1;
        stack.push(idx);
        let deps = self.modules[idx].deps.clone();
        for dep in deps {
            let j = match self.index.get(&dep) {
                Some(&j) => j,
                None => continue,
            };
            match color[j] {
                0 => self.dfs_order(j, color, stack, post, cycles),
                1 => {
                    if let Some(pos) = stack.iter().position(|&x| x == j) {
                        let path: Vec<String> = stack[pos..]
                            .iter()
                            .map(|&x| self.modules[x].specifier.clone())
                            .collect();
                        cycles.push(path);
                    }
                }
                _ => {}
            }
        }
        stack.pop();
        color[idx] = 2;
        post.push(idx);
    }

    // -- linking ------------------------------------------------------------

    fn collect_links(&mut self) -> Result<(), JsError> {
        for i in 0..self.modules.len() {
            self.collect_links_for(i)?;
        }
        Ok(())
    }

    /// Collect export readers / import links for one module. Idempotent per
    /// module, so dynamically loaded modules can be linked incrementally
    /// after the initial graph link.
    fn collect_links_for(&mut self, i: usize) -> Result<(), JsError> {
        if self.modules[i].export_linked {
            return Ok(());
        }
        {
            let (body, specifier) = {
                let m = &self.modules[i];
                (m.program.body.clone(), m.specifier.clone())
            };
            for stmt in &body {
                match stmt {
                    Stmt::Import(d) => {
                        self.collect_import(i, d)?;
                    }
                    Stmt::Export(ExportDecl::Decl { decl, .. }) => {
                        for name in declaration_names(decl) {
                            let reader = self.local_reader(i, &name);
                            self.modules[i].exports.insert(name, reader);
                        }
                    }
                    Stmt::Export(ExportDecl::Named {
                        specifiers,
                        source: None,
                        ..
                    }) => {
                        for spec in specifiers {
                            let local = module_name_string(&spec.local);
                            let exported = module_name_string(&spec.exported);
                            let reader = self.local_reader(i, &local);
                            self.modules[i].exports.insert(exported, reader);
                        }
                    }
                    Stmt::Export(ExportDecl::Named {
                        specifiers,
                        source: Some(src),
                        ..
                    }) => {
                        let j = self.module_index_or_error(src, &specifier)?;
                        for spec in specifiers {
                            let local = module_name_string(&spec.local);
                            let exported = module_name_string(&spec.exported);
                            let reader = self.modules[j].exports.reader(&local);
                            self.modules[i].exports.insert(exported, reader);
                        }
                    }
                    Stmt::Export(ExportDecl::Default { decl, .. }) => {
                        let reader = match decl {
                            ExportDefaultDecl::Expr(_) => self.local_reader(i, DEFAULT_NAME),
                            ExportDefaultDecl::Function(f) => match &f.name {
                                Some(n) => self.local_reader(i, &n.name),
                                None => self.local_reader(i, DEFAULT_NAME),
                            },
                            ExportDefaultDecl::Class(c) => match &c.name {
                                Some(n) => self.local_reader(i, &n.name),
                                None => self.local_reader(i, DEFAULT_NAME),
                            },
                        };
                        self.modules[i]
                            .exports
                            .insert("default".to_string(), reader);
                    }
                    Stmt::Export(ExportDecl::All {
                        namespace, source, ..
                    }) => {
                        let j = self.module_index_or_error(source, &specifier)?;
                        match namespace {
                            Some(ns) => {
                                // `export * as ns from 'm'`: read the source
                                // namespace once it has been constructed.
                                let cell = self.modules[j].namespace_cell.clone();
                                let reader = BindingReader::new(Rc::new(move || {
                                    match cell.borrow().clone() {
                                        Some(v) => Ok(v),
                                        None => Err(JsError::new(
                                            JsErrorKind::ReferenceError,
                                            "Module namespace is not ready",
                                            Span::default(),
                                        )),
                                    }
                                }));
                                self.modules[i].exports.insert(ns.name.clone(), reader);
                            }
                            None => self.modules[i].stars.push(source.clone()),
                        }
                    }
                    _ => {}
                }
            }
        }
        self.modules[i].export_linked = true;
        Ok(())
    }

    fn module_index_or_error(&self, spec: &str, from: &str) -> Result<usize, JsError> {
        self.index.get(spec).copied().ok_or_else(|| {
            JsError::new(
                JsErrorKind::ReferenceError,
                format!("Cannot resolve module '{spec}' exported from '{from}'"),
                Span::default(),
            )
        })
    }

    fn local_reader(&self, i: usize, name: &str) -> BindingReader {
        let env = self.modules[i].env.clone().unwrap_or_else(Env::global);
        let name = name.to_string();
        BindingReader::new(Rc::new(move || match Env::try_get(&env, &name)? {
            Some(v) => Ok(v),
            None => Err(JsError::new(
                JsErrorKind::ReferenceError,
                format!("'{name}' is not defined"),
                Span::default(),
            )),
        }))
    }

    fn collect_import(&mut self, i: usize, decl: &ImportDecl) -> Result<(), JsError> {
        let j = self.module_index_or_error(&decl.source, &self.modules[i].specifier)?;
        for spec in &decl.specifiers {
            let link = match spec {
                ImportSpecifier::Default { local, .. } => ImportLink::Default {
                    local: local.name.clone(),
                    from: decl.source.clone(),
                },
                ImportSpecifier::Namespace { local, .. } => ImportLink::Namespace {
                    local: local.name.clone(),
                    from: decl.source.clone(),
                },
                ImportSpecifier::Named {
                    imported, local, ..
                } => ImportLink::Named {
                    local: local.name.clone(),
                    imported: module_name_string(imported),
                    from: decl.source.clone(),
                },
            };
            debug_assert_eq!(j, self.index[&decl.source]);
            self.modules[i].imports.push(link);
        }
        Ok(())
    }

    /// `export *` forwarding is a fixpoint so chains and cycles converge.
    fn propagate_stars(&mut self) {
        let n = self.modules.len();
        for _ in 0..=n {
            let mut jobs: Vec<(usize, usize)> = Vec::new();
            for i in 0..n {
                let stars = self.modules[i].stars.clone();
                for src in stars {
                    if let Some(&j) = self.index.get(&src) {
                        jobs.push((i, j));
                    }
                }
            }
            let mut changed = false;
            for (i, j) in jobs {
                let names: Vec<String> = self.modules[j]
                    .exports
                    .names()
                    .into_iter()
                    .filter(|name| name != "default")
                    .collect();
                for name in names {
                    if !self.modules[i].exports.contains(&name) {
                        let reader = self.modules[j].exports.reader(&name);
                        self.modules[i].exports.insert(name.clone(), reader);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn validate_imports(&self) -> Result<(), JsError> {
        for m in &self.modules {
            for link in &m.imports {
                let (from, name) = match link {
                    ImportLink::Default { from, .. } => (from, "default"),
                    ImportLink::Named { from, imported, .. } => (from, imported.as_str()),
                    ImportLink::Namespace { .. } => continue,
                };
                let j = match self.index.get(from) {
                    Some(&j) => j,
                    None => continue, // already reported during loading
                };
                if !self.modules[j].exports.contains(name) {
                    return Err(JsError::new(
                        JsErrorKind::SyntaxError,
                        format!("Module '{from}' does not provide an export named '{name}'"),
                        Span::default(),
                    )
                    .at(&m.source));
                }
            }
        }
        Ok(())
    }

    // -- evaluation ---------------------------------------------------------

    fn evaluate_indices(&mut self, indices: &[usize]) -> Result<Vec<ModuleNamespace>, JsError> {
        self.evaluate_indices_impl(indices, false)
    }

    fn evaluate_indices_async(
        &mut self,
        indices: &[usize],
    ) -> Result<Vec<ModuleNamespace>, JsError> {
        self.evaluate_indices_impl(indices, true)
    }

    /// Shared evaluation entry point. While it runs, the dynamic registry
    /// is marked `active`, so `import()` calls made by module bodies (or by
    /// async functions those bodies call) are recorded as pending requests
    /// for this graph to settle, instead of evaluating re-entrantly.
    fn evaluate_indices_impl(
        &mut self,
        indices: &[usize],
        async_eval: bool,
    ) -> Result<Vec<ModuleNamespace>, JsError> {
        self.link()?;
        let state = self.dynamic_state();
        crate::interp::install_dynamic_import_state(state.clone());
        state.borrow_mut().active = true;
        let mut result: Result<(), JsError> = if !self.evaluated {
            if async_eval {
                self.instantiate_async()
            } else {
                self.instantiate()
            }
        } else {
            Ok(())
        };
        // Explicitly requested modules may be lazy (dynamic-only): evaluate
        // their closures now, then settle any imports they issued.
        if result.is_ok() {
            for &idx in indices {
                if !self.modules[idx].evaluated {
                    let spec = self.modules[idx].specifier.clone();
                    result = self.activate_dynamic_module(&spec, async_eval).map(|_| ());
                    if result.is_err() {
                        break;
                    }
                }
            }
        }
        if result.is_ok() {
            result = self.process_pending_dynamic_imports(async_eval).map(|_| ());
        }
        state.borrow_mut().active = false;
        result?;
        let mut namespaces = Vec::new();
        for &idx in indices {
            let module = &mut self.modules[idx];
            let namespace = module
                .namespace
                .clone()
                .ok_or_else(|| Self::graph_error("Module namespace was not created"))?;
            namespaces.push(namespace);
        }
        Ok(namespaces)
    }

    /// Steps 1–3 of instantiation: hoist all bodies, build namespaces and
    /// install live import bindings. Shared by the synchronous and the
    /// top-level-await evaluation paths.
    fn prepare(&mut self) -> Result<(), JsError> {
        let todo: Vec<usize> = (0..self.modules.len())
            .filter(|&i| !self.modules[i].prepared)
            .collect();
        self.prepare_modules(&todo)
    }

    /// Steps 1–3 of instantiation for the given modules: hoist their
    /// bodies, build their namespaces and install their live import
    /// bindings. All modules on first preparation; only newly loaded ones
    /// when a dynamic import extends the graph.
    fn prepare_modules(&mut self, indices: &[usize]) -> Result<(), JsError> {
        // 1. Hoist every module before running any body: hoisted function
        //    declarations are visible through cyclic imports immediately.
        let hoist_jobs: Vec<(Vec<Stmt>, EnvRef, String)> = indices
            .iter()
            .map(|&i| {
                let m = &self.modules[i];
                (m.lowered.clone(), m.env.clone().unwrap(), m.source.clone())
            })
            .collect();
        {
            let interp = self
                .interp
                .as_mut()
                .ok_or_else(|| Self::graph_error("Module graph was not linked"))?;
            for (body, env, source) in hoist_jobs {
                interp
                    .hoist_module_stmts(&body, &env)
                    .map_err(|e| e.at(&source))?;
            }
        }

        // 2. Build namespace objects (accessor properties over live readers).
        for &i in indices {
            if self.modules[i].namespace.is_some() {
                continue;
            }
            let names = self.modules[i].exports.names();
            let obj = JsObject::ordinary(None);
            for name in &names {
                let reader = self.modules[i].exports.reader(name);
                let callback: NativeCallback = Rc::new(move |_this, _args| reader.read());
                let getter = Value::Object(JsObject::new(
                    None,
                    ObjectKind::Native(Rc::new(NativeFn {
                        name: format!("get {name}"),
                        func: callback,
                    })),
                ));
                let mut o = obj.borrow_mut();
                o.props.insert(
                    name.clone(),
                    Property::Accessor {
                        getter: Some(getter),
                        setter: None,
                    },
                );
                o.prop_order.push(name.clone());
            }
            let value = Value::Object(obj);
            *self.modules[i].namespace_cell.borrow_mut() = Some(value.clone());
            self.modules[i].namespace = Some(ModuleNamespace {
                value,
                names,
                exports: self.modules[i].exports.clone(),
            });
        }

        // 3. Install import bindings as live accessors / namespace objects.
        for &i in indices {
            let env = self.modules[i].env.clone().unwrap();
            let imports = self.modules[i].imports.clone();
            for link in imports {
                match link {
                    ImportLink::Named {
                        local,
                        imported,
                        from,
                    } => {
                        let j = self.index[&from];
                        let reader = self.modules[j].exports.reader(&imported);
                        Env::declare_accessor(&env, &local, move || reader.read());
                    }
                    ImportLink::Default { local, from } => {
                        let j = self.index[&from];
                        let reader = self.modules[j].exports.reader("default");
                        Env::declare_accessor(&env, &local, move || reader.read());
                    }
                    ImportLink::Namespace { local, from } => {
                        let j = self.index[&from];
                        let value = self.modules[j]
                            .namespace
                            .as_ref()
                            .map(|ns| ns.value.clone())
                            .ok_or_else(|| Self::graph_error("Namespace was not created"))?;
                        Env::declare(&env, &local, value, BindingKind::Let);
                    }
                }
            }
        }

        for &i in indices {
            self.modules[i].prepared = true;
        }
        Ok(())
    }

    /// Evaluation jobs for modules that have not run yet, in dependency-first
    /// post-order.
    fn pending_jobs(&self) -> Vec<usize> {
        self.post_order
            .iter()
            .copied()
            .filter(|&idx| !self.modules[idx].evaluated && !self.modules[idx].lazy)
            .collect()
    }

    /// Mark a module evaluated and publish its namespace in the dynamic
    /// registry cache (first publisher wins, so a namespace object keeps
    /// its identity across static and dynamic imports).
    fn mark_evaluated(&mut self, idx: usize) {
        self.modules[idx].evaluated = true;
        if let Some(state) = self.dynamic_state.clone() {
            if let Some(ns) = &self.modules[idx].namespace {
                let specifier = self.modules[idx].specifier.clone();
                let value = ns.value().clone();
                state.borrow_mut().cache.entry(specifier).or_insert(value);
            }
        }
    }

    /// Run one module body synchronously. A top-level `await` suspends
    /// instead of completing and is reported as an error pointing at
    /// [`ModuleGraph::evaluate_async`].
    fn run_module_sync(&mut self, idx: usize) -> Result<(), JsError> {
        if self.modules[idx].evaluated {
            return Ok(());
        }
        let (body, env, source) = {
            let m = &self.modules[idx];
            (m.lowered.clone(), m.env.clone().unwrap(), m.source.clone())
        };
        let result = {
            let interp = self
                .interp
                .as_mut()
                .ok_or_else(|| Self::graph_error("Module graph was not linked"))?;
            interp.set_module_strict(true);
            let result = interp.run_module_stmts(&body, &env);
            interp.set_module_strict(false);
            result
        };
        result.map_err(|e| {
            if matches!(&e.kind, JsErrorKind::Suspend(_)) {
                Self::graph_error(format!(
                    "module '{source}' used top-level await; use evaluate_async()"
                ))
            } else {
                e.at(&source)
            }
        })?;
        self.mark_evaluated(idx);
        Ok(())
    }

    /// Run one module body with top-level `await` support, draining the
    /// host-pumped microtask queue until it settles. Pending dynamic
    /// imports are processed whenever the queue runs dry, which is what
    /// lets a body suspended on `await import(...)` make progress.
    fn run_module_async(&mut self, idx: usize) -> Result<(), JsError> {
        if self.modules[idx].evaluated {
            return Ok(());
        }
        let (body, env, source) = {
            let m = &self.modules[idx];
            (m.lowered.clone(), m.env.clone().unwrap(), m.source.clone())
        };
        let settled = Rc::new(Cell::new(false));
        {
            let interp = self
                .interp
                .as_mut()
                .ok_or_else(|| Self::graph_error("Module graph was not linked"))?;
            interp.set_module_strict(true);
            let state = interp.start_top_level(&body, &env, &source, settled.clone());
            let driven = crate::interp::drive_top_level(state, None);
            interp.set_module_strict(false);
            driven.map_err(|e| e.at(&source))?;
        }
        while !settled.get() {
            let pumped = crate::promise::drain_microtasks().map_err(|e| e.at(&source))?;
            if pumped == 0 {
                let processed = self.process_pending_dynamic_imports(true)?;
                if processed == 0 && !settled.get() {
                    return Err(Self::graph_error(format!(
                        "top-level await in module '{source}' never settled"
                    )));
                }
            }
        }
        self.mark_evaluated(idx);
        Ok(())
    }

    /// Synchronous evaluation of the statically reachable graph. After
    /// every module body, pending dynamic imports are settled (their
    /// targets evaluated, dependency-first) before the next module runs.
    fn instantiate(&mut self) -> Result<(), JsError> {
        self.prepare()?;
        for idx in self.pending_jobs() {
            self.run_module_sync(idx)?;
            self.process_pending_dynamic_imports(false)?;
        }
        self.evaluated = true;
        Ok(())
    }

    /// Evaluate the graph with module top-level `await` support.
    ///
    /// Each module body runs under a fresh trace; an `await` suspends it and
    /// schedules a FIFO resume microtask. The host-pumped queue is drained
    /// until that module's body settles before the next module starts, which
    /// preserves dependency-first ordering without any implicit event loop.
    fn instantiate_async(&mut self) -> Result<(), JsError> {
        self.prepare()?;
        for idx in self.pending_jobs() {
            self.run_module_async(idx)?;
            self.process_pending_dynamic_imports(true)?;
        }
        self.evaluated = true;
        Ok(())
    }

    /// Settle every queued dynamic import: evaluate its target's
    /// dependency closure (dependency-first, honouring `async_eval` for
    /// top-level `await`) and fulfil the promise with the namespace, or
    /// reject it with the evaluation error. Returns how many requests
    /// were processed. Bodies evaluated here may queue further requests;
    /// those are settled too before returning.
    fn process_pending_dynamic_imports(&mut self, async_eval: bool) -> Result<usize, JsError> {
        let mut processed = 0usize;
        loop {
            let pending = {
                let state = self.dynamic_state();
                let mut st = state.borrow_mut();
                std::mem::take(&mut st.pending)
            };
            if pending.is_empty() {
                break;
            }
            for (specifier, promise) in pending {
                processed += 1;
                match self.activate_dynamic_module(&specifier, async_eval) {
                    Ok(value) => crate::promise::fulfill(&promise, value),
                    Err(e) => crate::promise::reject(&promise, crate::promise::error_to_reason(&e)),
                }
            }
        }
        Ok(processed)
    }

    /// Load (if needed), link (if needed), evaluate `specifier`'s
    /// dependency closure dependency-first and return its namespace value.
    fn activate_dynamic_module(
        &mut self,
        specifier: &str,
        async_eval: bool,
    ) -> Result<Value, JsError> {
        let idx = match self.index.get(specifier).copied() {
            Some(idx) => idx,
            None => {
                let resolver = self.resolver;
                let source = resolver(specifier).ok_or_else(|| {
                    JsError::new(
                        JsErrorKind::TypeError,
                        format!("Cannot find module '{specifier}' (dynamic import)"),
                        Span::default(),
                    )
                })?;
                let idx = self.add_without_root(specifier, source)?;
                self.link_new_modules()?;
                idx
            }
        };
        if !self.modules[idx].prepared || self.modules[idx].namespace.is_none() {
            self.ensure_environments()?;
            let todo: Vec<usize> = (0..self.modules.len())
                .filter(|&i| !self.modules[i].prepared)
                .collect();
            self.prepare_modules(&todo)?;
        }
        // Dependency closure of the target (itself included), via static
        // edges, walked in the graph's dependency-first post-order.
        let mut closure: HashSet<usize> = HashSet::new();
        let mut stack = vec![idx];
        while let Some(i) = stack.pop() {
            if !closure.insert(i) {
                continue;
            }
            for dep in self.modules[i].deps.clone() {
                if let Some(&j) = self.index.get(&dep) {
                    stack.push(j);
                }
            }
        }
        let order: Vec<usize> = self
            .post_order
            .iter()
            .copied()
            .filter(|i| closure.contains(i) && !self.modules[*i].evaluated)
            .collect();
        for i in order {
            if async_eval {
                self.run_module_async(i)?;
            } else {
                self.run_module_sync(i)?;
            }
        }
        let namespace = self.modules[idx]
            .namespace
            .clone()
            .ok_or_else(|| Self::graph_error("Module namespace was not created"))?;
        Ok(namespace.into_value())
    }

    /// Link modules added after the initial [`ModuleGraph::link`]: load
    /// their dependencies, wire environments/exports, recompute order and
    /// prepare exactly the new modules.
    fn link_new_modules(&mut self) -> Result<(), JsError> {
        self.load_all_dependencies()?;
        self.compute_lazy_flags();
        self.compute_order();
        self.ensure_environments()?;
        self.collect_links()?;
        self.propagate_stars();
        self.validate_imports()?;
        self.sync_dynamic_sources();
        let todo: Vec<usize> = (0..self.modules.len())
            .filter(|&i| !self.modules[i].prepared)
            .collect();
        self.prepare_modules(&todo)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Host conveniences
// ---------------------------------------------------------------------------

/// Evaluate a dynamically imported module *after* its graph finished
/// evaluating (called from the interpreter's `import()` handling). Builds
/// a fresh graph for `specifier` over the registry's already-loaded
/// sources, sharing the original graph's global environment (host globals
/// and builtins) and GC arena, and drives top-level `await` through the
/// microtask queue. The resulting namespace is the same object later
/// cache hits return.
pub(crate) fn evaluate_registered_dynamic(
    specifier: &str,
    state: &DynamicImportStateRef,
) -> Result<Value, JsError> {
    let (source, global, arena) = {
        let st = state.borrow();
        let source = st.sources.get(specifier).cloned().ok_or_else(|| {
            JsError::new(
                JsErrorKind::TypeError,
                format!(
                    "Cannot find module '{specifier}' (dynamic import after \
                     evaluation only resolves modules already loaded in the graph)"
                ),
                Span::default(),
            )
        })?;
        let global = st.global.clone().ok_or_else(|| {
            JsError::new(
                JsErrorKind::TypeError,
                "dynamic import registry has no global environment".to_string(),
                Span::default(),
            )
        })?;
        let arena = st.arena.clone().ok_or_else(|| {
            JsError::new(
                JsErrorKind::TypeError,
                "dynamic import registry has no GC arena".to_string(),
                Span::default(),
            )
        })?;
        (source, global, arena)
    };
    let resolver_state = state.clone();
    let resolver = move |spec: &str| resolver_state.borrow().sources.get(spec).cloned();
    let mut graph = ModuleGraph::new(&resolver);
    graph.dynamic_state = Some(state.clone());
    graph.interp = Some(Interp::fork_with_global(&source, &global, arena));
    graph.add(specifier.to_string(), source)?;
    let namespace = graph.evaluate_async()?;
    Ok(namespace.into_value())
}

/// Parse, link and evaluate `source` as the root module. Every unresolved
/// specifier is passed to `resolver`, which returns that module's source text.
pub fn eval_module<F>(source: &str, resolver: F) -> Result<ModuleNamespace, JsError>
where
    F: Fn(&str) -> Option<String>,
{
    let mut graph = ModuleGraph::new(&resolver);
    graph.add("gudea:entry", source)?;
    graph.evaluate()
}

/// Parse, link and evaluate `source` as the root module, driving module
/// top-level `await` through the host-pumped microtask queue.
pub fn eval_module_async<F>(source: &str, resolver: F) -> Result<ModuleNamespace, JsError>
where
    F: Fn(&str) -> Option<String>,
{
    let mut graph = ModuleGraph::new(&resolver);
    graph.add("gudea:entry", source)?;
    graph.evaluate_async()
}

/// Convenience for evaluating several root modules in one shared graph.
/// Returns one namespace per `(specifier, source)` entry, in the same order.
pub fn eval_modules<F, I>(modules: I, resolver: F) -> Result<Vec<ModuleNamespace>, JsError>
where
    I: IntoIterator<Item = (String, String)>,
    F: Fn(&str) -> Option<String>,
{
    let mut graph = ModuleGraph::new(&resolver);
    let mut specs = Vec::new();
    for (spec, source) in modules {
        specs.push(spec.clone());
        graph.add(spec, source)?;
    }
    let borrowed: Vec<&str> = specs.iter().map(String::as_str).collect();
    graph.evaluate_many(&borrowed)
}

/// Like [`eval_module`], with host globals installed before evaluation.
pub fn eval_module_with_hosts<F, I>(
    source: &str,
    hosts: I,
    resolver: F,
) -> Result<ModuleNamespace, JsError>
where
    I: IntoIterator<Item = (String, Value)>,
    F: Fn(&str) -> Option<String>,
{
    let mut graph = ModuleGraph::new_with_hosts(&resolver, hosts);
    graph.add("gudea:entry", source)?;
    graph.evaluate()
}
