# C79 — ES module linking and evaluation

Scenario kind: module-linking

Oracle: the real host-driven linker in `gudea_javascript::module` (`ModuleGraph`
and `eval_module`). The caller supplies specifier→source resolution; the engine
performs dependency discovery, deterministic post-ordering, cycle detection,
linking and one-time evaluation with live bindings. Every row calls the real
API; a wrong expected value is a hard failure.

Table notation:
* `module-parse`: `module source` → structural digest of the parsed module.
* `module-link`: `root|<spec=source~...>|<export names>` → link/evaluate digest
  `count=…|order=…|cycles=…|eval=…|ns=…|name=value…`.

| Section | Property |
|---|---|
| parse-shape | import/export clauses are parsed with a Module goal |
| link-order | dependencies are discovered and evaluated dependency-first |
| cycles | cycles are allowed, detected and reported deterministically |
| live-bindings | a re-exported binding observes later writes |
| evaluation | the dependency graph runs once, dependency-first |

### parse-shape
Expected result table:
```text
# name :: mode :: input :: expected
side-effect :: module-parse :: import './polyfill.js'; :: M(import(./polyfill.js:-))
named-default :: module-parse :: import def, { a, b as c } from './m.js'; export const x = def + a + c; :: M(import(./m.js:d:def+n:a>a+n:b>c),export-decl)
reexport :: module-parse :: export { x as y } from './m.js'; export * from './n.js'; :: M(reexport(./m.js):y,export-all:./n.js)
default-export :: module-parse :: export default function f() {} :: M(export-default)
syntax-error :: module-parse :: import x from ; :: ERROR:UnexpectedToken
```
Oracle: `gudea_javascript::parse_module` parses with the Module goal. The digest
records the goal (`M`), each import source with its specifier kinds, and each
export clause kind; a syntax error is a typed `ERROR:<SyntaxErrorKind>`.
Status: Design complete — machine verified against gudea-javascript

### link-order
Expected result table:
```text
# name :: mode :: input :: expected
single-dep :: module-link :: main|main=import { v } from './dep.js'; export const out = v + 1;~./dep.js=export const v = 41;|out :: count=2|order=./dep.js,main|cycles=none|eval=ok|ns=out|out=42
deep-chain :: module-link :: ./a.js|./a.js=import './b.js'; export const x = 1;~./b.js=import './c.js'; export const y = 2;~./c.js=export const z = 3;|x :: count=3|order=./c.js,./b.js,./a.js|cycles=none|eval=ok|ns=x|x=1
no-deps :: module-link :: solo|solo=export const answer = 42;|answer :: count=1|order=solo|cycles=none|eval=ok|ns=answer|answer=42
```
Oracle: `ModuleGraph::link` resolves every reachable specifier through the
caller's resolver, computes a stable dependency-first `post_order`, and
`evaluate` runs each body exactly once. Exports are read through live readers.
Status: Design complete — machine verified against gudea-javascript

### cycles
Expected result table:
```text
# name :: mode :: input :: expected
two-node-cycle :: module-link :: ./a.js|./a.js=import { b } from './b.js'; export const a = b;~./b.js=import { a } from './a.js'; export const b = 2;|a :: count=2|order=./b.js,./a.js|cycles=./a.js>./b.js|eval=ok|ns=a|a=2
missing-dep :: module-link :: a|a=import './missing.js'; export const x = 1;|x :: ERROR:link:ReferenceError
```
Oracle: cycles are allowed (not rejected) and reported as deterministic paths;
an unresolved specifier is a typed link error rather than a silently empty
module.
Status: Design complete — machine verified against gudea-javascript

### live-bindings
Expected result table:
```text
# name :: mode :: input :: expected
reexport-write :: module-link :: ./a.js|./a.js=import { bump } from './b.js'; export { value } from './b.js'; bump();~./b.js=export let value = 1; export function bump() { value = 2; }|value :: count=2|order=./b.js,./a.js|cycles=none|eval=ok|ns=value|value=2
```
Oracle: a re-exported `let` is read through a live binding, so a write performed
by another module's body during evaluation is observed by the namespace reader.
Status: Design complete — machine verified against gudea-javascript

### dynamic-import-and-import-meta
Expected result table:
```text
# name :: mode :: input :: expected
dynamic-import :: module-link :: main|main=let ready = 0; import('./lazy.js').then(function(m) { ready = m.x; }); export function read() { return ready; }~./lazy.js=export const x = 42;|read :: count=2|order=main,./lazy.js|cycles=none|eval=ok|ns=read|read=[Function: read]
import-meta-url :: module-link :: main|main=import { u } from './dep.js'; export const mine = import.meta.url; export const dep = u;~./dep.js=export const u = import.meta.url;|mine,dep :: count=2|order=./dep.js,main|cycles=none|eval=ok|ns=dep,mine|mine="main"|dep="./dep.js"
```
Oracle: dynamic `import()` loads through the same registry static imports use
and settles its promise on the host-pumped microtask queue; `import.meta` is a
per-module object whose `url` is the module's specifier verbatim (V1 has no
URL resolution layer), bound to the *defining* module via its environment.
Status: Design complete — machine verified against gudea-javascript
