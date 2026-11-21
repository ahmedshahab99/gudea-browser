# C26-P: Block-level start tags close an open p

Conformance oracle for the implied-end-tag behavior of block-level start tags against an open `p`. Serializations below include the doctype and the implied `html`/`head`/`body` structure so each result round-trips to itself. Per rules 5–6, closing an open `p` with a block-level start tag truncates the open-element stack through that `p`, so inline elements opened inside it are closed implicitly.

### div-closes-open-p
Input (HTML):
```html
<!DOCTYPE html><p>one<div>two</div>
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag div
Character "two"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      div
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><div>two</div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 9

### consecutive-p-start-tags
Input (HTML):
```html
<!DOCTYPE html><p>one<p>two
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag p
Character "two"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      p
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><p>two</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 9

### heading-closes-p-through-open-inline
Input (HTML):
```html
<!DOCTYPE html><p><em>intro<h3>head</h3><ul><li>item</ul>
```
Expected token stream summary:
Doctype html
StartTag p
StartTag em
Character "intro"
StartTag h3
Character "head"
EndTag h3
StartTag ul
StartTag li
Character "item"
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        em
          "intro"
      h3
        em
          "head"
      ul
        li
          em
            "item"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><em>intro</em></p><h3><em>head</em></h3><ul><li><em>item</em></li></ul></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 6, 9 (closing the open `p` truncates the stack through `em`, but `em` stays active; the `h3` start tag has no reconstruction step, so the character tokens "head" and "item" reconstruct `em` inside the heading and inside the list item respectively; the trailing `</ul>` closes the list implicitly)

### void-block-hr-closes-p
Input (HTML):
```html
<!DOCTYPE html><p>alpha<hr>beta
```
Expected token stream summary:
Doctype html
StartTag p
Character "alpha"
StartTag hr
Character "beta"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "alpha"
      hr
      "beta"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>alpha</p><hr>beta</body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 5, 9

Status: Design complete
