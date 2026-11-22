# C99 — JavaScript contract: completion values and microtask ordering

Scenario kind: js-contract

Oracle: the real `gudea_javascript::eval_program` for completion values (`eval`
rows) and the real `WebRuntime` + `gudea_javascript::drain_microtasks` for
Promise reaction ordering (`microtask-order` rows). The interpreter never
drains microtasks implicitly: the harness records the console before an
explicit single host drain, then again after it. A wrong expected value is a
hard failure. Expectation values are ECMA-262 results, not copies of engine
output.

Table notation:

* `name :: eval :: <expression> :: <Value::to_debug_string()>`.
* `name :: microtask-order :: <script> :: before=<console>;drained=<jobs>;after=<console>`
  (console lines joined with `+`, empty is `-`).

| Section | Property |
|---|---|
| completion-values | arithmetic, coercion, `typeof`, strict vs loose equality |
| microtasks | synchronous code runs first; reactions are FIFO; derived and nested jobs join the same drain |

### completion-values
Expected result table:
```text
# name :: mode :: input :: expected
precedence :: eval :: 2 + 3 * 4 :: 14
right-assoc-exponent :: eval :: 2 ** 3 ** 2 :: 512
concatenation :: eval :: '1' + 2 + 3 :: "123"
strict-vs-loose :: eval :: 1 == '1' :: true
strict-vs-loose-false :: eval :: 1 === '1' :: false
typeof-null :: eval :: typeof null :: "object"
nullish-coalescing :: eval :: null ?? 5 :: 5
logical-operand :: eval :: 0 || 7 :: 7
nan-unequal :: eval :: NaN === NaN :: false
```
Oracle: multiplicative operators bind tighter than addition; `**` is
right-associative; `+` concatenates once an operand is a string; `==` applies
abstract coercion while `===` does not; `typeof null` is the legacy `"object"`;
`??`/`||` return the deciding operand; `NaN` is unequal to itself.
Status: Design complete — machine verified against gudea-javascript

### microtasks
Expected result table:
```text
# name :: mode :: input :: expected
sync-before-reaction :: microtask-order :: console.log('sync'); Promise.resolve(1).then(function(v){ console.log('then'+v); }); console.log('end'); :: before=sync+end;drained=1;after=sync+end+then1
derived-promise-chain :: microtask-order :: Promise.resolve(1).then(function(v){ console.log('a'+v); return v+1; }).then(function(v){ console.log('b'+v); }); console.log('sync'); :: before=sync;drained=2;after=sync+a1+b2
rejection-handler :: microtask-order :: Promise.reject(new Error('x')).then(function(){ console.log('ok'); }, function(){ console.log('caught'); }); console.log('sync'); :: before=sync;drained=1;after=sync+caught
nested-job-same-drain :: microtask-order :: Promise.resolve(1).then(function(){ console.log('outer'); Promise.resolve(2).then(function(){ console.log('inner'); }); }); console.log('sync'); :: before=sync;drained=3;after=sync+outer+inner
sync-snapshot :: microtask-order :: var x = 0; Promise.resolve().then(function(){ x = 1; }); console.log('x=' + x); :: before=x=0;drained=1;after=x=0
two-independent-then :: microtask-order :: Promise.resolve().then(function(){ console.log('a'); }).then(function(){ console.log('b'); }); console.log('s'); :: before=s;drained=2;after=s+a+b
```
Oracle: a `then` handler is queued as a microtask, never run during the
synchronous script; a returned value fulfils the derived promise and queues the
next handler; a nested `then` is drained in the same host drain; console output
captured before the drain reflects only synchronous statements.
Status: Design complete — machine verified against gudea-javascript
