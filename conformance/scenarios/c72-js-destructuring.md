# C72 - JavaScript conformance: destructuring patterns

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Every `eval` row
is executed and the completion value's exact `Value::to_debug_string()` is
compared. Expected values are ECMA-262 results, not copies of engine output.
Only deterministic pattern forms are used; all rows are hard checks.

| Scenario | Pattern forms |
|---|---|
| array-patterns | element binding, rest, defaults, `undefined` vs holes, swap assignment |
| object-and-parameter-patterns | shorthand, renaming, nesting, defaults, parameter/assignment patterns |

### array-patterns
Expected result table:
```text
# name :: mode :: expression :: expected debug string
array-pattern :: eval :: var [a,b]=[1,2]; a+b :: 3
array-rest :: eval :: var [a,...r]=[1,2,3]; r.join(',') :: "2,3"
array-default :: eval :: var [a=5]=[]; a :: 5
array-hole-default :: eval :: var [a=9]=[undefined]; a :: 9
assignment-swap :: eval :: var a=1,b=2; [a,b]=[b,a]; a+','+b :: "2,1"
assignment-destructure :: eval :: var a,b; [a,b]=[7,8]; a+b :: 15
```
Oracle: array patterns bind by position; a trailing rest collects the
remaining elements into an array; a default applies only when the source
element is `undefined` (an actual hole and an `undefined` element both
trigger it here); assignment patterns evaluate the source before rebinding,
which makes a swap work.
Status: Design complete - machine verified against gudea-javascript

### object-and-parameter-patterns
Expected result table:
```text
# name :: mode :: expression :: expected debug string
object-pattern :: eval :: var {x,y}={x:3,y:4}; x*y :: 12
object-rename :: eval :: var {x:q}={x:8}; q :: 8
nested-pattern :: eval :: var {a:[b]}={a:[6]}; b :: 6
object-default :: eval :: var {a=7}={}; a :: 7
parameter-destructure :: eval :: function f({a,b}){return a-b;} f({a:9,b:4}) :: 5
nested-parameter :: eval :: function f({a:{b}}){return b;} f({a:{b:11}}) :: 11
```
Oracle: object patterns bind by key, support `key: binding` renaming and
recursive nesting, and apply defaults when the property is absent; parameter
patterns destructure the argument object on entry, including nested patterns.
Status: Design complete - machine verified against gudea-javascript
