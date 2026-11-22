# C97 — CSS contract: cascade specificity and `!important`

Scenario kind: css-contract

Oracle: the real `gudea_css::parse_stylesheet` → `gudea_engine::style::StyleEngine::compute`
path. That path runs the real cascade (origin/importance, specificity, source
order) and the real selector matcher against a real parsed DOM. Every row is
executed; a wrong expected value is a hard failure. Expectations are CSS Cascade
4 § 6.4 rules, not copies of engine output.

Table notation: `name :: cascade :: html=...|css=...|target=<id>|prop=<name> ::
<computed value>`. Supported properties are `width`, `height`, `color`,
`display`, `opacity` and `font-size`.

| Section | Cascade rule |
|---|---|
| specificity | ID > class > type, regardless of source order |
| importance | `!important` beats specificity; later `!important` wins |
| source-order | later declaration wins at equal specificity |
| functional-selectors | `:is()` takes its most specific argument, `:where()` contributes zero |

### specificity
Expected result table:
```text
# name :: mode :: input :: expected
class-beats-type :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=div { width: 10px } .a { width: 20px }|target=x|prop=width :: 20px
id-beats-class :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 20px } #x { width: 30px }|target=x|prop=width :: 30px
id-beats-type-later :: cascade :: html=<!DOCTYPE html><div id="x"></div>|css=#x { width: 30px } div { width: 10px }|target=x|prop=width :: 30px
earlier-id-still-wins :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=#x { width: 30px } .a.a { width: 20px }|target=x|prop=width :: 30px
```
Oracle: specificity is compared as an `(id, class, type)` tuple; an earlier ID
selector beats any number of later class selectors.
Status: Design complete — machine verified against gudea-engine StyleEngine

### importance
Expected result table:
```text
# name :: mode :: input :: expected
important-beats-id :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=#x { width: 30px } .a { width: 20px !important }|target=x|prop=width :: 20px
important-beats-later-normal :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 20px !important } #x { width: 30px }|target=x|prop=width :: 20px
later-important-wins :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 20px !important } .a { width: 40px !important }|target=x|prop=width :: 40px
important-display :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=#x { display: block } .a { display: none !important }|target=x|prop=display :: none
```
Oracle: importance outranks specificity; among important declarations of equal
specificity the later one in source order wins.
Status: Design complete — machine verified against gudea-engine StyleEngine

### source-order
Expected result table:
```text
# name :: mode :: input :: expected
later-equal-specificity :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 20px } .a { width: 40px }|target=x|prop=width :: 40px
earlier-equal-specificity :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 40px } .a { width: 20px }|target=x|prop=width :: 20px
```
Oracle: at equal importance and specificity, the last matching declaration wins.
Status: Design complete — machine verified against gudea-engine StyleEngine

### functional-selectors
Expected result table:
```text
# name :: mode :: input :: expected
is-most-specific-argument :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=:is(div, #x) { width: 50px } .a { width: 20px }|target=x|prop=width :: 50px
where-zero-specificity :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=:where(#x) { width: 50px } div { width: 10px }|target=x|prop=width :: 10px
where-loses-to-type :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=div { width: 10px } :where(#x) { width: 50px }|target=x|prop=width :: 10px
is-id-argument-wins :: cascade :: html=<!DOCTYPE html><div id="x" class="a"></div>|css=.a { width: 20px } :is(.a, #x) { width: 60px }|target=x|prop=width :: 60px
```
Oracle: `:is()` contributes the specificity of its most specific argument, so
an ID argument outranks a class; `:where()` contributes zero, so a plain type
selector wins even when it appears earlier.
Status: Design complete — machine verified against gudea-engine StyleEngine
