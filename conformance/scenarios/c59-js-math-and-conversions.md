# C59 — JavaScript: `Math`, conversions and object statics

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API (the `gudea eval`
equivalent). Every row is evaluated and the exact `Value::to_debug_string()`
completion value is compared. `Math.random` is deliberately excluded: it is not
implemented and would be nondeterministic; the deterministic subset only.

| Scenario | Builtins |
|---|---|
| math-deterministic | `abs`, `floor`, `ceil`, `round`, `trunc`, `sign`, `sqrt`, `pow`, `min`, `max` |
| math-edge-cases | empty `min`/`max`, `NaN`, absence of `Math.random` |
| conversions-and-objects | `Number`, `Boolean`, `String`, `Object.keys`, `Array.isArray` |

### math-deterministic
Expected result table:
```text
# name :: mode :: expression :: expected debug string
abs :: eval :: Math.abs(-5) :: 5
floor :: eval :: Math.floor(2.9) :: 2
ceil :: eval :: Math.ceil(2.1) :: 3
round :: eval :: Math.round(2.5) :: 3
trunc :: eval :: Math.trunc(-2.9) :: -2
sign-negative :: eval :: Math.sign(-7) :: -1
sign-zero :: eval :: Math.sign(0) :: 0
sqrt :: eval :: Math.sqrt(9) :: 3
pow :: eval :: Math.pow(2, 10) :: 1024
min :: eval :: Math.min(3,1,2) :: 1
max :: eval :: Math.max(3,1,2) :: 3
```
Oracle: each function returns the standard deterministic numeric result rendered without a trailing `.0`.
Status: Design complete — machine verified against gudea-javascript

### math-edge-cases
Expected result table:
```text
# name :: mode :: expression :: expected debug string
min-empty :: eval :: Math.min() :: Infinity
max-empty :: eval :: Math.max() :: -Infinity
min-nan :: eval :: Math.min(1, NaN, 2) :: NaN
no-random :: eval :: typeof Math.random :: "undefined"
```
Oracle: an empty `Math.min()`/`Math.max()` returns the positive/negative infinity identity; any `NaN` argument makes the result `NaN`; `Math.random` is absent rather than faked.
Status: Design complete — machine verified against gudea-javascript

### conversions-and-objects
Expected result table:
```text
# name :: mode :: expression :: expected debug string
number-string :: eval :: Number('42') :: 42
number-empty :: eval :: Number('') :: 0
number-bool :: eval :: Number(true) :: 1
boolean-zero :: eval :: Boolean(0) :: false
boolean-string :: eval :: Boolean('x') :: true
string-number :: eval :: String(123) :: "123"
string-array :: eval :: String([1,2]) :: "1,2"
object-keys :: eval :: Object.keys({a:1,b:2}).join(',') :: "a,b"
object-keys-array :: eval :: Object.keys([7,8]).join(',') :: "0,1"
is-array :: eval :: Array.isArray([]) :: true
is-not-array :: eval :: Array.isArray({}) :: false
```
Oracle: global conversions follow the implemented `ToNumber`/`ToString`/`ToBoolean` rules; `Object.keys` returns enumerable own keys in source order (array indices are strings); `Array.isArray` distinguishes arrays from plain objects.
Status: Design complete — machine verified against gudea-javascript
