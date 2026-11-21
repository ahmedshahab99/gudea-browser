# C75 - JavaScript conformance: error types and messages

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Every `eval` row
is executed and its completion value's exact `Value::to_debug_string()` is
compared. Rows observe error state through `catch` or error objects so the
completion value is a real `Value`, never the harness's `ERROR:` encoding.
Every row in this file is machine-verified.

| Scenario | Error area |
|---|---|
| error-objects-and-names | `Error`/`TypeError`/`RangeError` names, messages, `new` vs call |
| throwing-and-catching | thrown primitive identity, `typeof`, `finally` override, message presence |
| standard-constructors | `SyntaxError` standard error constructor is installed |

### error-objects-and-names
Expected result table:
```text
# name :: mode :: expression :: expected debug string
error-default-name :: eval :: new Error().name :: "Error"
error-message :: eval :: new Error('x').message :: "x"
error-call-without-new :: eval :: Error('m').message :: "m"
type-error-name :: eval :: new TypeError('bad').name :: "TypeError"
range-error-name :: eval :: new RangeError('r').name :: "RangeError"
caught-error-message :: eval :: try{throw new Error('boom');}catch(e){e.name+':'+e.message} :: "Error:boom"
```
Oracle: `Error`, `TypeError` and `RangeError` install `name` and `message`;
calling `Error(...)` without `new` still produces an error object; a caught
error exposes both fields for concatenation.
Status: Design complete - machine verified against gudea-javascript

### throwing-and-catching
Expected result table:
```text
# name :: mode :: expression :: expected debug string
reference-error-name :: eval :: try{zzz;}catch(e){e.name} :: "ReferenceError"
type-error-from-null-property :: eval :: try{ null.x; }catch(e){e.name} :: "TypeError"
error-message-nonempty :: eval :: try{null.x;}catch(e){e.message.length>0} :: true
thrown-number-identity :: eval :: try{throw 42;}catch(e){e} :: 42
thrown-string-type :: eval :: try{throw 'x';}catch(e){typeof e} :: "string"
thrown-undefined-identity :: eval :: try{throw undefined;}catch(e){e===undefined} :: true
finally-overrides-return :: eval :: function f(){try{return 1;}finally{return 2;}} f() :: 2
```
Oracle: reading an unbound name raises `ReferenceError`; property access on
`null` raises `TypeError` with a non-empty message; `throw` preserves any
value verbatim; a `return` in `finally` overrides one in `try`.
Status: Design complete - machine verified against gudea-javascript

### standard-constructors
Expected result table:
```text
# name :: mode :: expression :: expected debug string
syntax-error-constructor :: eval :: new SyntaxError('s').name :: "SyntaxError"
```
Oracle (ECMA-262): `SyntaxError` is a standard error constructor with a
`name` of `"SyntaxError"`. It is now installed alongside `Error`,
`TypeError`, `ReferenceError` and `RangeError` and behaves like the other
builtin error constructors (call or `new`, with `name`/`message`).
Status: Design complete - machine verified against gudea-javascript
