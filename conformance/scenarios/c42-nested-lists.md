# C42-NESTED-LISTS: Tree — nested lists with implied closes

Conformance oracle for list containers (`ul`/`ol`/`li`) built entirely through implied closes, following the rule-5/6 truncation model pinned by C27: an `li` start tag closes the *nearest open* `li` by truncating the open-element stack through every element above it, so a nested `ul`/`ol` never shields an outer `li` — a nested list started inside an open `li` is emptied by the first nested `li` start tag and the items flatten into the outer list. These scenarios pin that flattening, the two geometries where nested lists *do* survive (a nested list started with no open `li`, and a nested list in a `dl` between clauses), and the consequence that implied pops can turn later matching end tags into stray ones.

Conventions these oracles rely on (same as C21, C27, C28):

- Creating `body` implies an empty `head` first; `head` and `body` serialize with explicit end tags even when empty. Serializations carry no inter-tag whitespace, so every Expected serialization is a fixed point: re-parsing it and serializing reproduces the identical string.
- Implied closes are never parse errors; only stray end tags are (rule 6), and a stray end tag inserts no element. Unclosed elements at EOF close implicitly without error.
- There is no list-item scope: an `li` start tag closes the nearest open `li` anywhere in the stack, truncating through the elements above it (those elements stay in the tree as children of the closed `li`).

### nested-list-in-open-li-implies-closes
Input (HTML):
```html
<!DOCTYPE html><ul><li>one<ul><li>two<li>three</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "one"
StartTag ul
StartTag li
Character "two"
StartTag li
Character "three"
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li
          "one"
          ul
        li
          "two"
        li
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>one<ul></ul></li><li>two</li><li>three</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the nested `ul` starts inside open `li one` and stays there; the next `li` closes the nearest open `li` — the outer one — truncating through the nested `ul`, which remains empty inside `li one`; the third `li` closes the second), 6 (the `</ul>` matches the outer `ul`, because truncation already popped the nested one, and truncation closes the still-open third `li`), 9 (the empty nested `ul` serializes as `<ul></ul>`; each `li` has a single text child and serializes inline)

### nested-list-containers-without-open-li
Input (HTML):
```html
<!DOCTYPE html><ul class="outer"><ul class="inner"><li>alpha<li>beta</ul></ul>
```
Expected token stream summary:
Doctype html
StartTag ul class="outer"
StartTag ul class="inner"
StartTag li
Character "alpha"
StartTag li
Character "beta"
EndTag ul
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul class="outer"
        ul class="inner"
          li
            "alpha"
          li
            "beta"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul class="outer"><ul class="inner"><li>alpha</li><li>beta</li></ul></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (with no open `p`/`dt`/`dd`/`li`, the inner `ul` start tag inserts into the outer `ul`, so the lists nest directly; the second `li` closes the first `li` in the inner list), 6 (each `</ul>` matches its own `ul` because nothing was popped early), 7 (attribute names are lowercased and kept as written), 9 (attribute value `outer`/`inner` needs no escaping)

### three-level-nested-lists-flatten-to-outer
Input (HTML):
```html
<!DOCTYPE html><ul><li>one<ol><li>two<ul><li>three</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "one"
StartTag ol
StartTag li
Character "two"
StartTag ul
StartTag li
Character "three"
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li
          "one"
          ol
        li
          "two"
          ul
        li
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>one<ol></ol></li><li>two<ul></ul></li><li>three</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (each `li` start tag closes the nearest open `li` through the intervening container: the `ol` opened inside `li one` truncates empty when the second `li` starts, and the `ul` opened inside `li two` truncates empty when the third `li` starts; every item flattens into the outer `ul`), 6 (the `</ul>` matches the outer `ul`, since truncation already popped the nested `ul`, and closes the third `li`), 9 (both empty containers serialize with explicit end tags; single text children serialize inline)

### nested-list-between-dd-clauses
Input (HTML):
```html
<!DOCTYPE html><dl><dt>term<dd>desc<ul><li>item</ul><dd>more</dl>
```
Expected token stream summary:
Doctype html
StartTag dl
StartTag dt
Character "term"
StartTag dd
Character "desc"
StartTag ul
StartTag li
Character "item"
EndTag ul
StartTag dd
Character "more"
EndTag dl
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      dl
        dt
          "term"
        dd
          "desc"
        ul
          li
            "item"
        dd
          "more"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><dl><dt>term</dt><dd>desc</dd><ul><li>item</li></ul><dd>more</dd></dl></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the `dd` start closes the open `dt`; the `ul` start is a block-level start tag and closes the open `dd`, so the nested list becomes a sibling of the definition clauses and never nests inside the `dd`; the second `dd` finds no open `p`/`dt`/`dd` and inserts into `dl`), 6 (the `</ul>` truncates the still-open `li`; the `</dl>` truncates the open `dd`), 9

### implied-pops-turn-matching-end-tags-stray
Input (HTML):
```html
<!DOCTYPE html><ul><li>one<ul><li>two</ul></ul><li>three</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "one"
StartTag ul
StartTag li
Character "two"
EndTag ul
EndTag ul
StartTag li
Character "three"
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li
          "one"
          ul
        li
          "two"
      li
        "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>one<ul></ul></li><li>two</li></ul><li>three</li></body></html>
```
Expected parse errors: two stray end tags `ul` (each dropped with a parse error; no element is inserted)
Rules applied: 1, 2, 5 (the second `li` closes the outer `li` and pops the nested `ul`, which stays empty in the tree), 6 (the first `</ul>` matches the outer `ul` by truncation, closing the second `li`; the second `</ul>` and the final `</ul>` find no open `ul` and are dropped as stray end tags — a stray end tag inserts nothing, mirroring the stray-`</p>` behavior), 9 (the fixed point carries no stray tokens, so re-parsing reproduces the identical string with no errors)

Status: Design complete
