# C71 - JavaScript conformance: composed array/string/object builtins

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Every `eval` row
is executed and its exact `Value::to_debug_string()` completion value is
compared. Expected values are ECMA-262 results, not copies of engine output.
Every row in this file is machine-verified.

| Scenario | Builtins / area |
|---|---|
| array-pipeline | `filter`, `map`, `reduce`, `forEach`, `indexOf`, `includes` |
| string-pipeline | `split`, `slice`, `join`, `trim`, `repeat`, `substring`, `charAt` |
| object-utilities | `Object.values`, `Object.entries`, `Object.assign`, `Object.keys` |
| charat-negative-index | `charAt(-1)` clamps out-of-range indices to `""` |

### array-pipeline
Expected result table:
```text
# name :: mode :: expression :: expected debug string
filter-map-reduce :: eval :: [1,2,3,4,5].filter(x=>x%2===0).map(x=>x*10).reduce((a,b)=>a+b,0) :: 60
foreach-sum :: eval :: var s=0; [1,2,3].forEach(x=>{s+=x;}); s :: 6
foreach-index :: eval :: var a=[]; [10,20].forEach((v,i)=>a.push(i+':'+v)); a.join(',') :: "0:10,1:20"
index-of-from :: eval :: [1,2,3,2].indexOf(2,2) :: 3
includes-value :: eval :: [1,2,3].includes(2) :: true
```
Oracle: callbacks receive `(value, index, array)`; `filter`/`map` compose left
to right; `reduce` with an initial accumulator starts from it; `indexOf`
accepts a start index and `includes` uses SameValueZero membership.
Status: Design complete - machine verified against gudea-javascript

### string-pipeline
Expected result table:
```text
# name :: mode :: expression :: expected debug string
split-slice-join :: eval :: 'a-b-c'.split('-').slice(1).join('-') :: "b-c"
trim-repeat :: eval :: '  hi  '.trim().repeat(2) :: "hihi"
substring-range :: eval :: 'abcdef'.substring(2,5) :: "cde"
array-object-concat :: eval :: [] + {} :: "[object Object]"
```
Oracle: `split` returns an array that composes with `slice`/`join`; `trim`
removes surrounding whitespace; `repeat` concatenates copies; `substring`
uses the `[start, end)` range; adding an array and an object uses
`ToPrimitive` with the emulated `Object.prototype.toString` tag.
Status: Design complete - machine verified against gudea-javascript

### object-utilities
Expected result table:
```text
# name :: mode :: expression :: expected debug string
object-values :: eval :: Object.values({a:1,b:2}).join(',') :: "1,2"
object-entries-length :: eval :: Object.entries({a:1}).length :: 1
object-assign :: eval :: Object.assign({x:1},{y:2}).y :: 2
object-keys-source-order :: eval :: Object.keys({b:1,a:2}).join(',') :: "b,a"
```
Oracle: `Object.values`/`entries`/`keys` enumerate own enumerable keys in
source order, and `Object.assign` copies own enumerable properties onto the
target in argument order.
Status: Design complete - machine verified against gudea-javascript

### charat-negative-index
Expected result table:
```text
# name :: mode :: expression :: expected debug string
char-at-negative :: eval :: 'abc'.charAt(-1) :: ""
```
Oracle (ECMA-262 `String.prototype.charAt`): `ToIntegerOrInfinity(-1)` is
`-1`, which is `< 0`, so the method returns the empty string. Negative indices
are clamped to the empty string rather than wrapping from the end (`slice` is
the method with negative wrapping semantics).
Status: Design complete - machine verified against gudea-javascript
