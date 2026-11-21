# C64 — WebAPI console capture (deterministic host behavior)

Scenario kind: webapi-console

Oracle: a real `gudea_webapi::Runtime` is constructed, the input script is
evaluated with `Runtime::eval`, and the captured `Runtime::console()` lines are
compared with the expected string. Multiple lines are joined with ` | `; an
empty capture is written `-`. A script error is a hard failure (no error is
ever treated as a passing result). Nothing is driven by a wall clock or a
background thread, so every row is reproducible.

Table notation: `name :: console :: JavaScript source :: expected console`.

| Section | Behavior |
|---|---|
| basic-log | value stringification and multi-argument joining |
| aliases-and-order | log/info/warn/error aliases and chronological order |
| no-output | scripts that produce no console lines |

### basic-log
Expected result table:
```text
# name :: mode :: input :: expected
number :: console :: console.log(1 + 1) :: 2
string :: console :: console.log('a' + 'b') :: ab
multi-arg :: console :: console.log('x', 42, true) :: x 42 true
null-value :: console :: console.log(null) :: null
undefined-value :: console :: console.log(undefined) :: undefined
template :: console :: console.log(`v=${1+2}`) :: v=3
```
Oracle: each argument is converted with the engine's `ToJSString`, arguments are
joined by a single space, and one line is captured per call.
Status: Design complete — machine verified against gudea-webapi

### aliases-and-order
Expected result table:
```text
# name :: mode :: input :: expected
aliases :: console :: console.info('i');console.warn('w');console.error('e') :: i | w | e
chronological :: console :: console.log('first');var x = 3;console.log(x * 2) :: first | 6
loop :: console :: for (var i = 0; i < 3; i++) console.log(i) :: 0 | 1 | 2
```
Oracle: `info`, `warn` and `error` are aliases of `log` with identical
capture semantics; lines are stored in call order, including calls from loops.
Status: Design complete — machine verified against gudea-webapi

### no-output
Expected result table:
```text
# name :: mode :: input :: expected
no-calls :: console :: var x = 1 :: -
empty-script :: console :: :: -
```
Oracle: a script that never calls the console leaves the captured buffer empty,
written here as `-`.
Status: Design complete — machine verified against gudea-webapi
