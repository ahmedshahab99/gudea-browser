# C76 - JavaScript conformance: ASI and regex-vs-division goals

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. `eval` rows are
executed and the exact `Value::to_debug_string()` completion value is compared;
multi-line ASI programs use the Input/Expected form of the same `js` table
scenario and are verified the same way. Expected values are ECMA-262 results,
not copies of engine output. RegExp evaluation is now provided by a real
first-party matcher, so every row in this file — including the standalone
regex `test` call — is machine-verified; there are no pending rows.

| Scenario | Grammar area |
|---|---|
| division-goal-after-operands | `/` lexed as division after a value, a call and parentheses |
| automatic-semicolon-insertion | `return` restriction (multi-line Input/Expected) |
| asi-statement-boundaries | line terminators end `var` statements |
| asi-postfix-restriction | newline before `++` forces ASI |
| regex-vs-division-goal-switch | `/` at an expression start is a regex literal; `/x/.test('x')` is true |
| asi-regex-goal-after-newline | ASI newline resets the lexical goal to regexp |

### division-goal-after-operands
Expected result table:
```text
# name :: mode :: expression :: expected debug string
division-chain :: eval :: var x=10; var y=x/2/5; y :: 1
division-after-call :: eval :: var f=function(){return 8;}; f()/2 :: 4
division-after-parenthesized :: eval :: (6)/3 :: 2
division-repeated :: eval :: var x = 4/2/2; x :: 1
```
Oracle: after a value-producing token (identifier, call result or a closing
parenthesis) `/` is the division operator, and repeated divisions associate
left to right.
Status: Design complete - machine verified against gudea-javascript

### automatic-semicolon-insertion
Input (JS):
```text
function f(){ return
1; }
f()
```
Expected completion value:
```text
undefined
```
Oracle: a line terminator after `return` triggers the restricted production,
so `return` yields `undefined` and the `1;` line is unreachable. The Input is a
real multi-line program; the harness still calls `eval_program` and compares
`Value::to_debug_string()`.
Status: Design complete - machine verified against gudea-javascript

### asi-statement-boundaries
Input (JS):
```text
var a = 1
var b = 2
a + b
```
Expected completion value:
```text
3
```
Oracle: a line terminator terminates a `var` declaration when the next line
cannot continue it, so the three lines form three statements and the last one
is the completion value.
Status: Design complete - machine verified against gudea-javascript

### asi-postfix-restriction
Input (JS):
```text
var a=1, b=2
a
++b
a+','+b
```
Expected completion value:
```text
"1,3"
```
Oracle: a line terminator before `++` forces ASI rather than a postfix update
of the previous expression; `++b` is a separate prefix-update statement, so
`a` stays `1` and `b` becomes `3`.
Status: Design complete - machine verified against gudea-javascript

### regex-vs-division-goal-switch
Expected result table:
```text
# name :: mode :: expression :: expected debug string
regex-literal-test :: eval :: /x/.test('x') :: true
```
Oracle (ECMA-262): at the start of an expression a leading `/` begins a regular
expression literal, and `/x/.test('x')` is `true`. The expected value above is
the spec result and is deliberately NOT weakened. RegExp evaluation is now
implemented by the first-party backtracking matcher in `gudea_javascript`, so
this row is executed against the real engine and machine-verified. The
contrasting case `var a = 1\n/2/.test('2')` remains a SyntaxError by spec
(the `/` can continue the initializer as division) and is covered by the
`asi-regex-goal-after-newline` section below.
Verification: machine
Status: Design complete - machine verified against gudea-javascript

### asi-regex-goal-after-newline
Input (JS):
```text
function f() {
  return
  /2/.test('2')
}
3
```
Expected completion value:
```text
3
```
Oracle (ECMA-262 §12/§12.10): `return` is a restricted production, so the line
terminator after it inserts a semicolon. The next statement therefore starts
in expression-start (`InputElementRegExp`) goal and `/2/` is a regex literal
even though a leading `/` after a completed operand would otherwise be a
division operator. The function is never called, so this scenario isolates the
goal-symbol rule independently of RegExp evaluation. The
program's completion value is `3`. A line such as `var a = 1\n/2/.test('2')`
does NOT insert a semicolon: there the `/` can continue the initializer as
division, so ECMA-262 treats it as a SyntaxError; this scenario deliberately
uses a genuine ASI boundary instead of faking that case.
Status: Design complete - machine verified against gudea-javascript
