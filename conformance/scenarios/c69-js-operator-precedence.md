# C69 - JavaScript conformance: operator precedence and coercion

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API (the `gudea eval`
equivalent). Every row is `name :: eval :: JavaScript expression :: expected
completion value`, where the expected value is the exact
`Value::to_debug_string()` rendering. All rows in this file are executed; a
wrong result or a runtime error is a hard failure. Expected values are the
ECMA-262 results, not copies of engine output. This is a deterministic slice:
no `Math.random`, no clock, no host objects.

| Scenario | Grammar area |
|---|---|
| arithmetic-precedence | `*`/`/`/`%` over `+`, parentheses, right-assoc `**` |
| coercion-and-equality | `+` concatenation, unary `+`, `-`, `==` vs `===` |
| logical-comparison-and-typeof | short-circuit values, bitwise, shifts, `typeof`, `NaN`/infinities |

### arithmetic-precedence
Expected result table:
```text
# name :: mode :: expression :: expected debug string
add-before-mul :: eval :: 1 + 2 * 3 :: 7
paren-grouping :: eval :: (1 + 2) * 3 :: 9
exponent-right-assoc :: eval :: 2 ** 3 ** 2 :: 512
division-left-assoc :: eval :: 20 / 4 / 2 :: 2.5
modulo :: eval :: 7 % 4 :: 3
bool-to-number :: eval :: true + true :: 2
exponent-negative :: eval :: 3 ** -1 :: 0.3333333333333333
```
Oracle: multiplicative operators bind tighter than additive ones; `**` is
right-associative; `/` and `%` are left-associative; booleans coerce to numbers
under arithmetic; a negative exponent yields the IEEE-754 reciprocal.
Status: Design complete - machine verified against gudea-javascript

### coercion-and-equality
Expected result table:
```text
# name :: mode :: expression :: expected debug string
concat-left-assoc :: eval :: '1' + 2 + 3 :: "123"
numeric-then-string :: eval :: 1 + 2 + '3' :: "33"
unary-plus-then-add :: eval :: +'3' + 1 :: 4
string-minus :: eval :: '5' - 2 :: 3
loose-equality-string :: eval :: 1 == '1' :: true
strict-equality-string :: eval :: 1 === '1' :: false
null-loose-undefined :: eval :: null == undefined :: true
null-strict-undefined :: eval :: null === undefined :: false
```
Oracle: `+` converts operands to strings when either side is already a string
and otherwise adds numbers; unary `+` and binary `-` force `ToNumber`; `==`
performs abstract equality coercion while `===` does not; `null` and
`undefined` are loosely but not strictly equal.
Status: Design complete - machine verified against gudea-javascript

### logical-comparison-and-typeof
Expected result table:
```text
# name :: mode :: expression :: expected debug string
logical-returns-operand :: eval :: 0 || 7 :: 7
nullish-coalescing :: eval :: null ?? 5 :: 5
bitwise-and :: eval :: 5 & 3 :: 1
left-shift :: eval :: 1 << 4 :: 16
string-compare-lexicographic :: eval :: '2' < '10' :: false
mixed-compare-numeric :: eval :: '2' < 10 :: true
typeof-null :: eval :: typeof null :: "object"
typeof-undeclared :: eval :: typeof zzz :: "undefined"
conditional :: eval :: true ? 10 : 20 :: 10
nan-not-equal :: eval :: NaN === NaN :: false
zero-over-zero :: eval :: 0/0 :: NaN
one-over-zero :: eval :: 1/0 :: Infinity
float-addition :: eval :: 0.1 + 0.2 :: 0.30000000000000004
```
Oracle: `||`/`??` return the deciding operand, not a boolean; relational
comparison of two strings is lexicographic but a numeric RHS coerces the LHS;
`typeof null` is the legacy `"object"`; `typeof` of an unbound name does not
throw; `NaN` is unequal to itself and IEEE-754 division by zero yields
`NaN`/`Infinity`.
Status: Design complete - machine verified against gudea-javascript
