# C35 — Tree: crossing formatting tags and the adoption agency algorithm

Conformance oracle for rule 6's end-tag handling of crossing formatting elements. Formatting end tags run the WHATWG adoption agency algorithm: a crossed element is closed and the still-active formatting elements are reconstructed around the following content instead of simply nesting in source order. Every Expected serialization is the fixed point of parse∘serialize under rules 1–9, and every tree carries the implied `html`/empty `head`/`body` skeleton (rule 2). Token streams list one token per line (`Doctype html`, `StartTag …`, `Character "…"`).

| Scenario | Focus | Rules |
| --- | --- | --- |
| crossing-b-i-end-tag-b-truncates | `</b>` truncates through open `i`; the later `</i>` is stray | 6 |
| three-way-crossing-nests | `b`/`i`/`u` crossing closes all three at `</b>`, no errors | 6 |
| crossing-end-tag-closes-intervening-div | `</i>` matches through an intervening block `div` (no scope boundary) | 5, 6 |
| nested-same-name-b-nests | nested same-name `b` stays nested; no adoption agency restructure | 6 |

### crossing-b-i-end-tag-b-truncates

Input (HTML):
```html
<!DOCTYPE html><p><b>one<i>two</b>three</i></p>
```
Expected token stream summary:
Doctype html
StartTag p
StartTag b
Character "one"
StartTag i
Character "two"
EndTag b
Character "three"
EndTag i
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        b
          "one"
          i
            "two"
        i
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><b>one<i>two</i></b><i>three</i></p></body></html>
```
Expected parse errors: 1 adoption-agency misnesting error for the crossing end tag `</b>`
Rules applied: 1, 2, 6 (the `</b>` end tag runs the adoption agency algorithm: with no furthest block the stack is truncated through `b`, closing `i` first, and the still-active `i` is reconstructed around "three"; the later `</i>` closes that reconstruction instead of being dropped), 9

### three-way-crossing-nests

Input (HTML):
```html
<!DOCTYPE html><p><b>x<i>y<u>z</b>tail</p>
```
Expected token stream summary:
Doctype html
StartTag p
StartTag b
Character "x"
StartTag i
Character "y"
StartTag u
Character "z"
EndTag b
Character "tail"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        b
          "x"
          i
            "y"
            u
              "z"
        i
          u
            "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><b>x<i>y<u>z</u></i></b><i><u>tail</u></i></p></body></html>
```
Expected parse errors: 1 adoption-agency misnesting error for the crossing end tag `</b>`
Rules applied: 1, 2, 6 (the `</b>` end tag runs the adoption agency algorithm: the stack is truncated through `b`, implicitly closing `u` and `i`, and the still-active `i` and `u` are reconstructed around "tail"; the end tag `p` then closes the still-open `p`), 9

### crossing-end-tag-closes-intervening-div

Input (HTML):
```html
<!DOCTYPE html><b><i>x<div>y</i>z</b>
```
Expected token stream summary:
Doctype html
StartTag b
StartTag i
Character "x"
StartTag div
Character "y"
EndTag i
Character "z"
EndTag b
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
      div
        b
          i
            "y"
          "z"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b><i>x</i></b><div><b><i>y</i>z</b></div></body></html>
```
Expected parse errors: 2 adoption-agency misnesting errors for the crossing end tags `</i>` and `</b>`
Rules applied: 1, 2, 5 (the `div` start tag is inserted at the current node and nests inside `i`), 6 (the `</i>` end tag runs the adoption agency algorithm: `div` is the furthest block, so a replacement `i` is created inside `div` and the still-active `i` and `b` are reconstructed there; "z" lands inside the reconstructed `b`, and the later `</b>` runs the adoption agency algorithm again), 9

### nested-same-name-b-nests

Input (HTML):
```html
<!DOCTYPE html><b class="a">one<b class="b">two</b>three</b>
```
Expected token stream summary:
Doctype html
StartTag b class="a"
Character "one"
StartTag b class="b"
Character "two"
EndTag b
Character "three"
EndTag b
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      b class="a"
        "one"
        b class="b"
          "two"
        "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b class="a">one<b class="b">two</b>three</b></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6 (each end tag `b` closes the nearest matching `b` — the inner one first — so same-name formatting elements nest instead of being merged or reparented as an adoption agency would; the matched element is at the top of the stack in both cases, so truncation closes nothing extra), 9 (attributes serialize as name="value")

Status: Design complete
