# C70 - JavaScript conformance: closures and `this` binding

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Each `eval` row
is executed and the completion value's exact `Value::to_debug_string()` is
compared. Expected values are ECMA-262 results, not copies of engine output.
Every row in this file is machine-verified.

| Scenario | Binding area |
|---|---|
| closure-capture | shared mutable state, nested closures, `var` vs `let` loop capture |
| this-binding | method call, lexical arrow `this`, strict-independent identity |
| sloppy-this-default-binding | sloppy plain-call `this` binds to the global object |

### closure-capture
Expected result table:
```text
# name :: mode :: expression :: expected debug string
counter-closure :: eval :: function mk(){var n=0; return function(){return ++n;};} var c=mk(); c()+c() :: 3
nested-closure :: eval :: function a(x){return function(y){return x+y;};} a(2)(3) :: 5
var-loop-capture :: eval :: var fs=[]; for(var i=0;i<3;i++){ fs.push(function(){return i;}); } fs[0]() :: 3
let-loop-capture :: eval :: var fs=[]; for(let i=0;i<3;i++){ fs.push(()=>i); } fs[0]() :: 0
```
Oracle: a closure reads its defining environment after the outer call returns;
a single `var` binding is shared by all loop iterations (final value `3`),
while `for (let ...)` creates a fresh per-iteration binding (first value `0`).
Status: Design complete - machine verified against gudea-javascript

### this-binding
Expected result table:
```text
# name :: mode :: expression :: expected debug string
method-this :: eval :: var o={x:5, f:function(){return this.x;}}; o.f() :: 5
arrow-lexical-this :: eval :: var o={x:7, f:function(){return (()=>this.x)();}}; o.f() :: 7
this-identity :: eval :: var o={x:1, f:function(){return this===o;}}; o.f() :: true
```
Oracle: a method call binds `this` to the receiver; an arrow function captures
`this` lexically from the enclosing method instead of rebinding it at call
time; `this` inside a method is the same object as the receiver.
Status: Design complete - machine verified against gudea-javascript

### sloppy-this-default-binding
Expected result table:
```text
# name :: mode :: expression :: expected debug string
sloppy-call-this-is-global :: eval :: function f(){return this;} f() === undefined :: false
```
Oracle (ECMA-262, non-strict classic script): a plain function call in sloppy
mode binds `this` to the global object, so `this === undefined` is `false`.
The interpreter now supplies a stable synthetic global object as the default
`this` for plain calls; method calls still receive their receiver.
Status: Design complete - machine verified against gudea-javascript
