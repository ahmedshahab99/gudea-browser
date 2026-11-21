# C74 - JavaScript conformance: template literals

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Every `eval` row
is executed and its completion value's exact `Value::to_debug_string()` is
compared. Expected values are ECMA-262 results, not copies of engine output.
The debug renderer escapes an embedded newline as the two characters `\n`, so
the `cooked-newline` expected block is written exactly as `"a\nb"`.

| Scenario | Template area |
|---|---|
| substitution-and-cooking | expression interpolation, nesting, coercion, empty/multiple substitutions |
| tagged-and-raw | tag callbacks, cooked vs raw strings |
| cooked-newline | a literal line break inside a template chunk (needs a multi-line input) |

### substitution-and-cooking
Expected result table:
```text
# name :: mode :: expression :: expected debug string
simple-template :: eval :: `a${1+2}b` :: "a3b"
nested-template :: eval :: `x${`y${2}`}` :: "xy2"
template-coercion :: eval :: `${null}/${undefined}` :: "null/undefined"
template-empty :: eval :: `` :: ""
template-multiple-substitutions :: eval :: `a${1}b${2}c` :: "a1b2c"
template-array-coercion :: eval :: `${[1,2]}` :: "1,2"
```
Oracle: `${}` expressions are evaluated and `ToString`-coerced; templates nest;
`null`/`undefined` stringify to their names; an empty template is the empty
string; an array interpolates through its joined elements.
Status: Design complete - machine verified against gudea-javascript

### tagged-and-raw
Expected result table:
```text
# name :: mode :: expression :: expected debug string
tagged-template :: eval :: function t(s,v){return s[0]+v+'!';} t`hi ${5}` :: "hi 5!"
tag-raw-string :: eval :: function t(s){return s.raw[0];} t`a\nb` :: "a\\nb"
```
Oracle: a tagged template calls the tag with a strings object followed by the
substituted values; the cooked substitution sees the number `5` while
`strings.raw[0]` preserves the backslash-n spelling as the two-character
escape sequence, which the debug renderer writes as `"a\\nb"`.
Status: Design complete - machine verified against gudea-javascript

### cooked-newline
Input (JS):
```text
`a
b`
```
Expected completion value:
```text
"a\nb"
```
Oracle: a literal line break is part of a template's cooked chunk and is
rendered by `Value::to_debug_string()` as the escaped form `"a\nb"` (backslash
followed by `n`), not as an actual line break in the debug string. The input is
a multi-line program, so it uses the Input/Expected form of the same `js` table
scenario; the harness still calls `eval_program` and compares
`Value::to_debug_string()`.
Status: Design complete - machine verified against gudea-javascript
