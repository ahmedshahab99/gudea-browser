# C58 — JavaScript: `String.prototype` builtin eval results

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API (the `gudea eval`
equivalent). Each `eval` row is executed and the completion value's exact
`Value::to_debug_string()` rendering is compared; a wrong result or a runtime
error is a hard failure. Only the implemented deterministic subset is used
(`charAt`, `indexOf`, `slice`, `substring`, `split`, `toUpperCase`,
`toLowerCase`, `trim`, `repeat`).

| Scenario | Builtins |
|---|---|
| string-access | `charAt`, index access, `length` |
| string-search-and-slice | `indexOf`, `slice`, `substring` |
| string-transform | `split`, case conversion, `trim`, `repeat` |

### string-access
Expected result table:
```text
# name :: mode :: expression :: expected debug string
char-at :: eval :: 'abc'.charAt(1) :: "b"
char-at-out-of-range :: eval :: 'abc'.charAt(9) :: ""
char-at-default :: eval :: 'abc'.charAt() :: "a"
index-access :: eval :: 'abc'[1] :: "b"
length :: eval :: 'abc'.length :: 3
```
Oracle: `charAt` clamps out-of-range indices to the empty string and defaults the index to 0; bracket index access agrees with `charAt` for in-range indices.
Status: Design complete — machine verified against gudea-javascript

### string-search-and-slice
Expected result table:
```text
# name :: mode :: expression :: expected debug string
index-of :: eval :: 'hello'.indexOf('l') :: 2
index-of-from :: eval :: 'hello'.indexOf('l', 3) :: 3
index-of-missing :: eval :: 'hello'.indexOf('z') :: -1
index-of-empty :: eval :: 'abc'.indexOf('') :: 0
slice-range :: eval :: 'abcdef'.slice(1,4) :: "bcd"
slice-negative :: eval :: 'abcdef'.slice(-2) :: "ef"
slice-end-negative :: eval :: 'abcdef'.slice(1,-1) :: "bcde"
substring-swap :: eval :: 'abcdef'.substring(4,1) :: "bcd"
substring-clamp :: eval :: 'abcdef'.substring(-3,3) :: "abc"
```
Oracle: `slice` accepts negative indices relative to the end; `substring` swaps reversed arguments and clamps negatives to zero.
Status: Design complete — machine verified against gudea-javascript

### string-transform
Expected result table:
```text
# name :: mode :: expression :: expected debug string
split-comma :: eval :: 'a,b,c'.split(',').join('|') :: "a|b|c"
split-chars :: eval :: 'abc'.split('').join('-') :: "a-b-c"
split-limit :: eval :: 'a,b,c'.split(',', 2).join('|') :: "a|b"
split-missing :: eval :: 'abc'.split('z').length :: 1
trim-upper :: eval :: '  Hello  '.trim().toUpperCase() :: "HELLO"
lower :: eval :: 'AbC'.toLowerCase() :: "abc"
repeat :: eval :: 'ab'.repeat(3) :: "ababab"
repeat-zero :: eval :: 'x'.repeat(0) :: ""
```
Oracle: `split` accepts a limit and returns a one-element array when the separator is absent; case conversion and trimming compose; `repeat(0)` is the empty string.
Status: Design complete — machine verified against gudea-javascript
