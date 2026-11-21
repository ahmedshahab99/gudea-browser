# C01 — Tokenizer: Basic Start and End Tags

Conformance oracle for plain start tags, end tags, name/attribute case folding, and void-element end tags. Each serialization is a fixed point: re-parsing it and re-serializing yields the identical string. Rule 2 creates `html`, `head` and `body` as needed: creating `body` creates an empty `head` first when no `head` exists (as in real browsers), so these scenarios carry an explicit empty `<head></head>` even though they have no head-only content.

| Scenario | Rules | Focus |
|---|---|---|
| basic-nested-elements | 1, 2, 6, 9 | doctype, paired start/end tags |
| attribute-and-name-case-folding | 1, 2, 7, 9 | name lowercasing, duplicate attributes |
| implied-end-tags | 2, 5, 6, 9 | p closed by div, li closed by li |
| crossing-end-tag-truncation | 2, 6, 9 | stack truncation, stray end tag |
| void-and-stray-end-tags | 2, 3, 6, 8, 9 | `</br>`, self-closing slash, stray end tag |

### basic-nested-elements
Input (HTML):
```html
<!DOCTYPE html><p>one</p><p>two</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "one"
EndTag p
StartTag p
Character "two"
EndTag p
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
Rules applied: 1, 2, 6, 9 — doctype becomes the first document child (name lowercased); html and body are implied; each end tag closes its matching element.

### attribute-and-name-case-folding
Input (HTML):
```html
<!DOCTYPE HTML><DIV CLASS=main class="other" Id="x">text</DIV>
```
Expected token stream summary:
Doctype "html"
StartTag div [class="main", id="x"]
Character "text"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div class=main id=x
        "text"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div class="main" id="x">text</div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 7, 9 — doctype, tag and attribute names are ASCII-lowercased; the duplicate `class` keeps the first value `main`, no error; the unquoted value serializes double-quoted.

### implied-end-tags
Input (HTML):
```html
<!DOCTYPE html><p>one<div>two</div><ul><li>a<li>b</ul>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "one"
StartTag div
Character "two"
EndTag div
StartTag ul
StartTag li
Character "a"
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
      p
        "one"
      div
        "two"
      ul
        li
          "a"
        li
          "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><div>two</div><ul><li>a</li><li>b</li></ul></body></html>
```
Expected parse errors: none
Rules applied: 2, 5, 6, 9 — block-level `div` start tag closes the open p; the second `li` start tag closes the first li; end tag ul truncates the stack closing li first, then ul; implied end tags are not errors.

### crossing-end-tag-truncation
Input (HTML):
```html
<!DOCTYPE html><b><i>x</b>y</i>
```
Expected token stream summary:
Doctype "html"
StartTag b
StartTag i
Character "x"
EndTag b
Character "y"
EndTag i
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      b
        i
          "x"
      i
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b><i>x</i></b><i>y</i></body></html>
```
Expected parse errors: 1 adoption-agency misnesting error for the crossing end tag `</b>`
Rules applied: 2, 6, 9 — the `</b>` end tag runs the WHATWG adoption agency algorithm; with no furthest block the stack is truncated through `b` (closing `i` first) and `b` is removed from the active formatting elements, but `i` remains active and is reconstructed around the trailing "y"; the later `</i>` therefore closes that reconstructed element rather than being dropped.

### void-and-stray-end-tags
Input (HTML):
```html
<!DOCTYPE html><br></br><span/>x</span></span>
```
Expected token stream summary:
Doctype "html"
StartTag br
EndTag br
StartTag span
Character "x"
EndTag span
EndTag span
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      br
      br
      span
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><br><br><span>x</span></body></html>
```
Expected parse errors: </br> treated as start tag br; self-closing slash on non-void <span/>; stray end tag </span> dropped
Rules applied: 2, 3, 6, 8, 9 — rule 3 turns the EndTag br token into a second br element plus an error; the slash on span is an error and span is a plain start tag; the second </span> is stray and dropped.

Status: Design complete
