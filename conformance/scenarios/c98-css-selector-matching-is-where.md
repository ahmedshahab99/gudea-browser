# C98 — CSS contract: `:is()` / `:where()` selector matching

Scenario kind: css-contract

Oracle: `gudea_css::parse_selectors` plus the real
`gudea_engine::matching::matches_selector_list` and
`gudea_css::selector::SelectorList::specificity`, run against a DOM produced by
`gudea_html::parse`. Every row calls those real APIs; a wrong expected value is
a hard failure.

Table notation: `name :: selector-match :: html=...|sel=<selector>|target=<id> ::
match=<true|false>;spec=<id,class,type>`. The digest prints the selector
list's own specificity (Selectors 4 § 3.6.1): `:is()`, `:not()` and `:has()`
take the maximum of their arguments; `:where()` contributes zero.

| Section | Property |
|---|---|
| is | matches any argument; specificity is the most specific argument |
| where | matches any argument but contributes zero specificity |
| composition | functional selectors compose with combinators and type selectors |

### is
Expected result table:
```text
# name :: mode :: input :: expected
is-matches-later-argument :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=:is(.b, .a, div)|target=x :: match=true;spec=0,1,0
is-id-argument :: selector-match :: html=<!DOCTYPE html><p id="x"></p>|sel=:is(p, #x)|target=x :: match=true;spec=1,0,0
is-nonmatching-still-has-specificity :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=:is(.b, div)|target=x :: match=false;spec=0,1,0
not-matching-id :: selector-match :: html=<!DOCTYPE html><p id="x"></p>|sel=:not(#x)|target=x :: match=false;spec=1,0,0
not-id-argument :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=:not(#y)|target=x :: match=true;spec=1,0,0
```
Oracle: `:is()` succeeds when any argument matches. Its specificity is the
maximum over all arguments even when none matches (that value is what the
cascade would use for a matching rule). An empty `:is()` matches nothing.
Status: Design complete — machine verified against gudea-css + gudea-engine

### where
Expected result table:
```text
# name :: mode :: input :: expected
where-id-argument :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=p:where(#x, .a)|target=x :: match=true;spec=0,0,1
where-nested-not :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=p:where(:not(#x), .a)|target=x :: match=true;spec=0,0,1
where-nonmatching :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=:where(#y, .b)|target=x :: match=false;spec=0,0,0
where-with-class :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=.a:where(#x)|target=x :: match=true;spec=0,1,0
```
Oracle: `:where()` matches like `:is()` but its argument list adds nothing to
specificity, so only the surrounding type/class selectors contribute.
Status: Design complete — machine verified against gudea-css + gudea-engine

### composition
Expected result table:
```text
# name :: mode :: input :: expected
is-child-combinator :: selector-match :: html=<!DOCTYPE html><div id="x"><p id="x2" class="b"></p></div>|sel=:is(#x, .a) > p:where(.b)|target=x2 :: match=true;spec=1,0,1
where-descendant :: selector-match :: html=<!DOCTYPE html><div id="x"><section><p id="x2"></p></section></div>|sel=#x :where(section) p|target=x2 :: match=true;spec=1,0,1
is-plus-class :: selector-match :: html=<!DOCTYPE html><p id="x" class="a"></p>|sel=:is(div, .a).a|target=x :: match=true;spec=0,2,0
```
Oracle: functional selectors participate in child/descendant combinators like
ordinary compounds; their specificity rules apply per argument and add to the
rest of the compound.
Status: Design complete — machine verified against gudea-css + gudea-engine
