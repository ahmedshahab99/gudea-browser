# C57 — JavaScript: `Array.prototype` builtin eval results

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API (the `gudea eval`
equivalent). Each `eval` row is `name :: eval :: JavaScript expression :: expected completion value`, where the expected value is the exact `Value::to_debug_string()` rendering — numbers have no trailing `.0`, strings are quoted, `undefined`/`NaN`/`Infinity` are bare. Every row is executed; a wrong or errored result is a hard failure. Only the deterministic implemented subset is used (`map`, `filter`, `reduce`, `push`, `pop`, `join`, `slice`, `indexOf`, `includes`).

| Scenario | Builtins |
|---|---|
| array-transform | `map`, `filter`, `reduce`, holes |
| array-mutate-and-join | `push`, `pop`, `join` |
| array-lookup-and-slice | `slice`, `indexOf`, `includes` |

### array-transform
Expected result table:
```text
# name :: mode :: expression :: expected debug string
map-double :: eval :: [1, 2, 3].map(x => x * 2).join(',') :: "2,4,6"
map-index :: eval :: [10, 20].map(function(v, i, a) { return v + i + a.length; }).join(',') :: "12,23"
filter-even :: eval :: [1,2,3,4,5].filter(x => x % 2 === 0).join(',') :: "2,4"
reduce-sum :: eval :: [1,2,3,4].reduce((a, c) => a + c) :: 10
reduce-initial :: eval :: [1,2,3,4].reduce((a, c) => a + c, 10) :: 20
map-holes :: eval :: [1,,3].map(x => x * 2).join(',') :: "2,,6"
```
Oracle: callbacks receive `(value, index, array)`, holes are skipped by callbacks but preserved in `join`, and `reduce` with an initial value starts from that value.
Status: Design complete — machine verified against gudea-javascript

### array-mutate-and-join
Expected result table:
```text
# name :: mode :: expression :: expected debug string
push-pop :: eval :: var a = [1,2]; var len = a.push(3,4); len * 10 + a.pop() :: 44
push-then-join :: eval :: var a = [1,2]; a.push(3); a.join(',') :: "1,2,3"
join-mixed :: eval :: [1,null,undefined,3].join() :: "1,,,3"
pop-empty :: eval :: [].pop() :: undefined
```
Oracle: `push` returns the new length, `pop` returns the removed last element, and `join()` defaults to a comma while rendering `null`/`undefined`/holes as empty fields.
Status: Design complete — machine verified against gudea-javascript

### array-lookup-and-slice
Expected result table:
```text
# name :: mode :: expression :: expected debug string
slice-range :: eval :: [1,2,3,4,5].slice(1,3).join(',') :: "2,3"
slice-negative :: eval :: [1,2,3,4,5].slice(-2).join(',') :: "4,5"
slice-end-negative :: eval :: [1,2,3,4,5].slice(1,-1).join(',') :: "2,3,4"
index-of-from :: eval :: [1,2,3,2].indexOf(2, 2) :: 3
index-of-missing :: eval :: [1,2,3].indexOf(9) :: -1
includes-nan :: eval :: [NaN].includes(NaN) :: true
includes-hole :: eval :: [1,,3].includes(undefined) :: true
```
Oracle: negative slice indices count from the end; `indexOf` accepts a start index and returns −1 when absent; `includes` uses SameValueZero so it finds `NaN` and array holes.
Status: Design complete — machine verified against gudea-javascript
