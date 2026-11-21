# C27-LI: Tree — `li` closes `li`

Conformance oracle for the rule-5 implied end tag `li` closes `li`, exercised against the rule-6 truncation model. Every Expected serialization is a fixed point: parsing it again and serializing reproduces the identical string. Serializations carry no inter-tag whitespace (whitespace between tags would become text and change the tree on re-parse) and include the implied `html`/`head`/`body` structure per the C21 convention that creating `body` implies an empty `head` first.

Conventions these oracles rely on:

- An `li` start tag closes the *nearest open* `li` by truncating the open-element stack through every element above that `li` (rules 5–6). This subset has no list-item scope, so a nested `ul`/`ol` does not shield an outer `li` (pinned by `nested-list-li-closes-outer-li`).
- Implied closes are not parse errors; only stray end tags are (rule 6), and a stray end tag inserts no element.

### consecutive-li-start-tags
Input (HTML):
```html
<!DOCTYPE html><ul><li>one<li>two<li>three</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "one"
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
        li
          "two"
        li
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>one</li><li>two</li><li>three</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (each `li` start tag closes the open `li` before it; the third `li` is closed by `</ul>` truncation, not by an error), 9 (each `li` has a single text child and serializes inline)

### li-closes-li-through-open-inline
Input (HTML):
```html
<!DOCTYPE html><ul><li class="first"><b>bold<li class="second">second</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li class="first"
StartTag b
Character "bold"
StartTag li class="second"
Character "second"
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li class="first"
          b
            "bold"
        li class="second"
          b
            "second"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li class="first"><b>bold</b></li><li class="second"><b>second</b></li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 6 (closing the nearest open `li` truncates the stack through the open `b`, which stays in the active formatting list; the second `li` start tag has no reconstruction step, so the character token "second" reconstructs `b` inside that `li`), 9

### li-closes-open-p-and-li
Input (HTML):
```html
<!DOCTYPE html><ul><li><p>para<li>next</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
StartTag p
Character "para"
StartTag li
Character "next"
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
          p
            "para"
        li
          "next"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li><p>para</p></li><li>next</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (`li` is a block-level start tag so it closes the open `p`, and the same start tag then closes the open `li`; the truncation closes `p` first, then `li`), 6, 9

### nested-list-li-closes-outer-li
Input (HTML):
```html
<!DOCTYPE html><ul><li>a<ul><li>b</ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "a"
StartTag ul
StartTag li
Character "b"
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
          "a"
          ul
        li
          "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>a<ul></ul></li><li>b</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the second `li` closes the nearest open `li`, which is the outer one; there is no list-item scope, so the truncation closes the nested `ul` while it is still empty and the new `li` is inserted into the outer `ul`), 6 (the `</ul>` then closes the outer `ul`), 9 (the empty nested `ul` serializes as `<ul></ul>`)

### stray-li-end-tag-after-explicit-close
Input (HTML):
```html
<!DOCTYPE html><ol><li>one</li><li>two</li></li></ol>
```
Expected token stream summary:
Doctype html
StartTag ol
StartTag li
Character "one"
EndTag li
StartTag li
Character "two"
EndTag li
EndTag li
EndTag ol
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ol
        li
          "one"
        li
          "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ol><li>one</li><li>two</li></ol></body></html>
```
Expected parse errors: one stray end tag li (dropped; no empty `li` is inserted)
Rules applied: 1, 2, 6 (explicit `</li>` closes the matching `li`; the second `</li>` finds no open `li` and is dropped with a parse error, mirroring the stray-`</p>` behavior), 9 (the fixed point drops the stray token on re-parse but yields the identical string)

Status: Design complete
