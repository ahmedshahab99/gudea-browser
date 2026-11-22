# C90 — Promise and microtask ordering

Scenario kind: microtask

Oracle: `gudea-javascript`'s Promise implementation and explicit host-driven
microtask queue. The interpreter **never** drains implicitly: this harness
evaluates the script in a real `WebRuntime`, records the console before the
drain, calls `drain_microtasks()` exactly once from Rust, then records the
console again. The before/after console state and the drained job count are a
real FIFO ordering oracle. A wrong expected value is a hard failure.

Table notation:
* `microtask-order`: `script` → `before=<console>;drained=<jobs>;after=<console>`,
  where console lines are joined with `+` and empty is `-`.

| Section | Property |
|---|---|
| fifo | synchronous logs precede reactions; reactions run in enqueue order |
| chaining | a derived `then` is a second job in the same drain |
| rejection | the rejection handler is the job that runs |
| nesting | a reaction enqueued by a reaction runs in the same drain |

### fifo
Expected result table:
```text
# name :: mode :: input :: expected
single-then :: microtask-order :: console.log('sync'); Promise.resolve(1).then(function(v){ console.log('then'+v); }); console.log('end'); :: before=sync+end;drained=1;after=sync+end+then1
sync-only :: microtask-order :: console.log('a'); console.log('b'); :: before=a+b;drained=0;after=a+b
no-console :: microtask-order :: var x = 1 + 2; :: before=-;drained=0;after=-
```
Oracle: `Promise.resolve(...).then(...)` enqueues one reaction job; it runs only
after the synchronous script completes.
Status: Design complete — machine verified against gudea-javascript

### chaining-and-rejection
Expected result table:
```text
# name :: mode :: input :: expected
two-stage :: microtask-order :: Promise.resolve(1).then(function(v){ console.log('a'+v); return v+1; }).then(function(v){ console.log('b'+v); }); console.log('sync'); :: before=sync;drained=2;after=sync+a1+b2
rejection :: microtask-order :: Promise.reject(new Error('x')).then(function(){ console.log('ok'); }, function(){ console.log('caught'); }); console.log('sync'); :: before=sync;drained=1;after=sync+caught
nested-job :: microtask-order :: Promise.resolve(1).then(function(){ console.log('outer'); Promise.resolve(2).then(function(){ console.log('inner'); }); }); console.log('sync'); :: before=sync;drained=3;after=sync+outer+inner
capture-snapshot :: microtask-order :: var x = 0; Promise.resolve().then(function(){ x = 1; }); console.log('x=' + x); :: before=x=0;drained=1;after=x=0
```
Oracle: derived promises enqueue follow-up jobs; nested `then` jobs are drained
in the same call; a synchronous log captures the value before the job mutates it.
Status: Design complete — machine verified against gudea-javascript
