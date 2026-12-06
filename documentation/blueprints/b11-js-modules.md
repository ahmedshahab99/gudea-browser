# B11 — JavaScript Engine: ES Modules

Blueprint for the module subsystem of `gudea-javascript`: parsing, linking,
and evaluating ECMAScript module graphs. Related: [b02](b02-js-parser.md)
(parser), [b03](b03-js-ast.md) (AST), [b04](b04-js-bytecode.md) (compiler),
[b05](b05-js-interpreter.md) (VM), [b06](b06-js-scopes-closures.md) (module
environments / live bindings), [architecture.md](../architecture.md).

## 1. Purpose and scope

Implement ES modules per ECMAScript (ECMA-262), chapters "Scripts and Modules"
and "Source Text Module Records": static `import`/`export` declarations,
export-name resolution (including `export *` and cycles), link-time
instantiation with live bindings, evaluation order over the module graph,
dynamic `import()`, and `import.meta`. Host-facing behavior follows the WHATWG
HTML standard's scripting and module-map sections (how `<script type="module">`
is fetched and run) and the WHATWG URL Standard and Fetch Standard for
specifier resolution and loading. In scope: module records, the
linker/evaluator, the module map, and the host hooks that abstract fetching.
Out of scope: parser/AST internals, bytecode encoding, GC, DOM bindings, and
the network stack itself.

## 2. Current status

`gudea-javascript` exists, and the module runtime is **Implemented and
tested**: live bindings, cycles, re-exports and namespace imports
([status.md](../status.md), Wave 13). Module top-level `await` is implemented
via `ModuleGraph::evaluate_async` / `eval_module_async` (Wave 17). Dynamic
`import()` and `import.meta` remain Planned.

## 3. Proposed crate/module layout

Modules inside `gudea-javascript` (engine layer, std-only, no dependency on
`gudea-dom` — ADR 0001 rule 5), plus one host-side piece in `gudea-webapi`:

```text
crates/gudea-javascript/src/
  modules/
    record.rs     SourceTextModuleRecord, ImportEntry, ExportEntry, states
    resolve.rs    ResolveExport / GetExportedNames (cycle-safe, memoized)
    link.rs       InnerModuleLinking: env instantiation, binding attachment
    evaluate.rs   InnerModuleEvaluation: DFS order, cycles, async/TLA jobs
    map.rs        ModuleMap: specifier -> Rc<SourceTextModuleRecord>
  parser/         extended: ImportDeclaration/Export* AST nodes (b02/b03)
  scope/          extended: module top-level scope = ModuleEnv (b06)
  api.rs          extended: evaluate_module(), dynamic-import host hook
```

## 4. Core data structures

```rust
enum ModuleState { Unlinked, Linking, Linked, Evaluating, EvaluatingAsync,
                   Evaluated, Failed }

struct ImportEntry { local: InternedStr, imported: ImportName }
enum ImportName { Name(InternedStr), Default, Namespace } // "default" is a name

struct ExportEntry { local: Option<InternedStr>, exported: InternedStr,
                     kind: ExportKind } // Local | Indirect{module, import} | Star

struct SourceTextModuleRecord {
    url: ModuleUrl,                 // resolved per WHATWG URL Standard
    source: Rc<str>,
    state: Cell<ModuleState>,
    imports: Vec<ImportEntry>,
    exports: Vec<ExportEntry>,
    star_exports: Vec<ModuleUrl>,   // export * from ...
    env: OnceCell<ModuleEnv>,       // b06: live-binding cells
    func: OnceCell<Rc<BytecodeFunction>>, // module body as 0-arg function
    eval_promise: Option<PromiseHandle>,  // TLA / dynamic import completion
}

struct ModuleMap(HashMap<ModuleUrl, Rc<SourceTextModuleRecord>>);
// key is the *fully resolved* URL; specifier resolution happens once,
// relative to the referrer, via the WHATWG URL Standard.
```

Live bindings reuse b06's `ModuleEnv { exports: HashMap<InternedStr,
Gc<Cell>> }`: imported names alias the exporter's cell, so later assignments
are visible — no copying at link time.

## 5. Key algorithms

| Algorithm | Work | Complexity |
| --- | --- | --- |
| Specifier resolution | resolve specifier against referrer base URL | O(s) in specifier length, O(1) module-map lookup |
| InnerModuleLinking | DFS over the graph, marking `Linking`; instantiate each env and wire import cells to exporter cells; re-entrant hit on `Linking` = cycle, allowed | O(V + E) in modules and edges |
| ResolveExport | walk export entries; indirect exports recurse through the importer chain with a visited set; `export *` ambiguity between two same-named exports yields a null (ambiguous) resolution | O(e) per query, memoizable per module |
| GetExportedNames | DFS with visited set over star-exports | O(V + E) per query |
| InnerModuleEvaluation | DFS post-order: evaluate dependencies first; a `Evaluating` re-entry is a cycle whose bindings are already linked (only TDZ errors can surface); stack-ordered queue preserves depth-first order | O(V + E) |
| Async modules / TLA | `EvaluatingAsync` state plus a promise per async module; the graph's top-level promise settles when every async branch completes | O(V + E) bookkeeping; timing is host-driven |
| Dynamic `import()` | resolve specifier → fetch (host) → link → evaluate → resolve/reject promise | as static path plus one host round trip |

## 6. Interfaces to neighboring subsystems

| Neighbor | Direction | Contract |
| --- | --- | --- |
| parser / compiler ([b02](b02-js-parser.md), [b04](b04-js-bytecode.md)) | consumes | module-goal parse (import/export only at top level); module body compiles to a 0-arg `BytecodeFunction` in strict mode |
| vm / env ([b05](b05-js-interpreter.md), [b06](b06-js-scopes-closures.md)) | consumes | `ModuleEnv` cells at link time; evaluation is ordinary execution of the module function |
| `gudea-webapi` | implements host hooks | `HostResolveImportedModule`, `HostImportModuleDynamically` equivalents: fetch bytes via `gudea-network`, own the WHATWG HTML module map (per-referrer caching, MIME-type checks for JavaScript, CORS mode "cors"), surface `import.meta` (url at minimum) |
| `gudea-html` / `gudea-engine` | indirect | `<script type="module">` (deferred by default) and the classic-vs-module decision per the WHATWG HTML scripting section; ordering with document lifecycle |
| `gudea-network` | via webapi only | module bytes; `gudea-javascript` never sees sockets or DOM types (ADR 0001 rule 5) |

## 7. Testing strategy

- **Unit tests:** export-name resolution (default, named, renames, ambiguous
  `export *`), cycle link/eval order (fixture graphs with recorded side
  effects), TDZ errors on cyclic use-before-initialization, live-binding
  reassignment visibility across imports.
- **Spec conformance:** test262's module-flagged tests (the suite marks these
  in its YAML frontmatter) plus `import()`-related tests; publish raw
  pass/fail counts only — never a compatibility percentage.
- **Property tests:** random module graphs (DAGs plus injected cycles) run
  through the linker and a test-only reference linker; exported names and
  evaluation order must agree. Invariant: linking is idempotent; a `Failed`
  record never re-evaluates.
- **Fuzzing:** mutated module sources and specifier strings; invariants: no
  panic, no infinite recursion in `ResolveExport` (visited-set enforced),
  bounded stack in the DFS (iterative or depth-limited).

## 8. Risks and open questions

1. **Top-level await** — **resolved**: module top-level `await` is implemented
   via deterministic trace replay over the host-pumped microtask queue
   (`ModuleGraph::evaluate_async`; sync `eval_module` rejects TLA graphs
   pointing at `evaluate_async`; script TLA is rejected). Async-cycle and
   dynamic-`import()` semantics remain open.
2. **Host layering:** ECMA-262 leaves fetching to host hooks; keeping the
   module map in `gudea-webapi` while `gudea-javascript` owns records must
   not leak `gudea-network` types downward (rule 5).
3. **Cycle correctness** is the classic source of subtle bugs (evaluation
   order, ambiguous star exports, use-before-init in TDZ).
4. **Memory:** the module map retains records for the page lifetime;
   per-navigation teardown and interaction with the GC (sibling blueprint)
   are open.
5. **Feature scope for v0:** import attributes / JSON and CSS module types,
   integrity metadata, and workers vs. window module-map separation are
   explicitly deferred.

## 9. Milestones to a first working version

| # | Deliverable | Status |
| --- | --- | --- |
| M1 | Module-goal parse: import/export AST nodes, early errors | **Implemented and tested** |
| M2 | `SourceTextModuleRecord`, `ResolveExport`/`GetExportedNames`, static graphs without cycles | **Implemented and tested** |
| M3 | Linking: `ModuleEnv` live-binding cells; cycles and star exports | **Implemented and tested** |
| M4 | Evaluation order (post-order DFS), TDZ failures, `Failed` caching | **Implemented and tested** |
| M5 | Host hooks: module map + fetch integration, `<script type="module">` end to end | **Planned** |
| M6 | Dynamic `import()`, `import.meta`; first-working-version gate with test262 raw counts | Dynamic `import()`/`import.meta` **Planned** |

---

Status: Partially implemented (modules subset; dynamic `import()` Planned)
