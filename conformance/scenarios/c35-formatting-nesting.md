# C35 — Tree: crossing formatting tags nest (no adoption agency)

Conformance oracle for rule 6's end-tag handling of crossing formatting elements. An end tag closes the nearest matching open element by truncating the open-element stack; there is no adoption agency algorithm, so a formatting element crossed by another formatting element is never reparented, unwrapped, or moved — the elements simply nest in source order, and the end tag that was "eaten" by truncation becomes a stray end tag. Every Expected serialization is the fixed point of parse∘serialize under rules 1–9, and every tree carries the implied `html`/empty `head`/`body` skeleton (rule 2). Token streams list one token per line (`Doctype html`, `StartTag …`, `Character "…"`).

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
        "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><b>one<i>two</i></b>three</p></body></html>
```
Expected parse errors: stray end tag i dropped (1 error)
Rules applied: 1, 2, 6 (the end tag `b` closes the nearest matching `b` by truncating the stack, so the open `i` above it is closed first and the crossing `i` stays nested inside `b` — no adoption agency runs; the later end tag `i` matches no open element, is dropped with one error, and inserts nothing; the end tag `p` then closes the still-open `p`), 9 (the implicitly closed `i` serializes with its end tag)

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
        "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><b>x<i>y<u>z</u></i></b>tail</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6 (the end tag `b` truncates the stack through `b`, implicitly closing `u` and then `i`; all three formatting elements nest exactly as written because no adoption agency restructures them; "tail" lands in `p` after the truncation and the end tag `p` closes it normally), 9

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
            "y"
        "z"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b><i>x<div>y</div></i>z</b></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the `div` start tag closes only an open `p`, `dt` or `dd`; none is open, so `div` is inserted at the current node and nests inside `i`), 6 (the end tag `i` matches the open `i` straight through the intervening `div` — no scope boundary applies — and truncates the stack, closing `div` first, then `i`; "z" then lands in `b` and the end tag `b` closes it), 9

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
