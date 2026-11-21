# C73 - JavaScript conformance: class construction and inheritance

Scenario kind: js

Oracle: the real `gudea_javascript::eval_program` library API. Every `eval` row
is executed and the completion value's exact `Value::to_debug_string()` is
compared. Expected values are ECMA-262 results, not copies of engine output.
The slice covers the implemented deterministic class subset; generators,
async, private fields and class fields are deliberately out of scope here.

| Scenario | Class area |
|---|---|
| construction-and-members | constructor, methods, getters, static methods, `instanceof` |
| inheritance-and-accessors | `extends`, `super(...)`, `super.m()`, setter/getter pairs |

### construction-and-members
Expected result table:
```text
# name :: mode :: expression :: expected debug string
class-constructor :: eval :: class C{constructor(x){this.x=x;}} new C(4).x :: 4
class-method :: eval :: class C{constructor(x){this.x=x;} get(){return this.x;}} new C(6).get() :: 6
class-getter :: eval :: class C{constructor(x){this.x=x;} get v(){return this.x*2;}} new C(5).v :: 10
class-static-method :: eval :: class C{static f(){return 3;}} C.f() :: 3
class-default-constructor :: eval :: class C{} new C() !== undefined :: true
class-instanceof :: eval :: class C{} new C() instanceof C :: true
class-method-this :: eval :: class C{constructor(v){this.v=v;} double(){return this.v*2;}} new C(6).double() :: 12
```
Oracle: `new` runs the constructor with `this` bound to the fresh instance;
methods are on the prototype and receive the receiver as `this`; getters run
on property access; static methods live on the constructor; `instanceof`
tests the prototype chain.
Status: Design complete - machine verified against gudea-javascript

### inheritance-and-accessors
Expected result table:
```text
# name :: mode :: expression :: expected debug string
class-extends-super-call :: eval :: class A{constructor(x){this.x=x;}} class B extends A{constructor(x){super(x+1);}} new B(4).x :: 5
class-super-method :: eval :: class A{m(){return 'A';}} class B extends A{m(){return super.m()+'B';}} new B().m() :: "AB"
class-setter-getter :: eval :: class C{set v(x){this._v=x;} get v(){return this._v;}} var c=new C(); c.v=4; c.v :: 4
```
Oracle: a derived constructor must call `super(...)` before using `this`;
`super.m()` invokes the parent prototype method with the current receiver;
a setter/getter pair makes `c.v = x; c.v` round-trip through the backing
property.
Status: Design complete - machine verified against gudea-javascript
