# C36 — Tree: stray end tags dropped with errors

Conformance oracle for rule 6 stray-end-tag handling: an end tag whose name matches no
element on the open-element stack is normally dropped with exactly one parse error
per token and inserts no node — except a stray `</p>`, which per WHATWG inserts an
empty `p` element and closes it before recording the error.
A matching end tag is never an error: it truncates the stack through the nearest match,
closing everything above it (rule 6, no adoption agency). Token streams list one token
per line (`Doctype html`, `StartTag …`, `Character "…"`); every tree carries the implied
`html`/`head`/`body` skeleton (rule 2: body creation implies an empty head first, so
`<head></head>` appears in every serialization below), and each serialization is the
fixed point of parse∘serialize under rules 1–9.

| Scenario | Stray end tag(s) exercised | Rules |
| --- | --- | --- |
| stray-p-end-tag-inserts-empty-p | `</p>` at document start | 1, 2, 6, 9 |
| stray-end-tag-after-its-element-closed | `</div>` after the only `div` closed | 1, 2, 6, 9 |
| stray-end-tag-leaves-open-stack-untouched | `</section>` with `div` and `span` open | 1, 2, 6, 9 |
| stray-end-tag-after-truncating-close | `</b>` after `</p>` truncated through `b` | 1, 2, 6, 9 |
| strays-across-head-and-body-creation | `</li>`, `</span>`, `</dt>` around head content | 1, 2, 4, 6, 9 |

### stray-p-end-tag-inserts-empty-p
Input (HTML):
```html
<!DOCTYPE html></p>x
```
Expected token stream summary:
Doctype html
EndTag p
Character "x"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
      "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p></p>x</body></html>
```
Expected parse errors: one — stray end tag `</p>` (no matching open `p`) inserts an empty `p` and records a parse error
Rules applied: 1, 2 (text creates body, which implies an empty head first), 6 (stray end tags are dropped with an error; a stray `</p>` specifically inserts an empty `p` before the error), 9

### stray-end-tag-after-its-element-closed
Input (HTML):
```html
<!DOCTYPE html><div>a</div></div>b
```
Expected token stream summary:
Doctype html
StartTag div
Character "a"
EndTag div
EndTag div
Character "b"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        "a"
      "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div>a</div>b</body></html>
```
Expected parse errors: one — the second `</div>` is stray (the only `div` was already closed) and is dropped with a parse error
Rules applied: 1, 2, 6 (the first `</div>` closes its matching element; the second matches no open element and is dropped), 9

### stray-end-tag-leaves-open-stack-untouched
Input (HTML):
```html
<!DOCTYPE html><div><span>a</section><b>b</b></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag span
Character "a"
EndTag section
StartTag b
Character "b"
EndTag b
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        span
          "a"
          b
            "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><span>a<b>b</b></span></div></body></html>
```
Expected parse errors: one — stray end tag `</section>` (no `section` is open) dropped with a parse error
Rules applied: 1, 2, 6 (the dropped token does not disturb the open-element stack, so `b` still nests inside `span`; the trailing `</div>` closes the nearest matching `div` by truncating `span` first), 9

### stray-end-tag-after-truncating-close
Input (HTML):
```html
<!DOCTYPE html><p><b>x</p></b>y
```
Expected token stream summary:
Doctype html
StartTag p
StartTag b
Character "x"
EndTag p
EndTag b
Character "y"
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
      "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p><b>x</b></p>y</body></html>
```
Expected parse errors: one — stray end tag `</b>` dropped with a parse error (the `</p>` above is legal and records no error: it truncates the stack through `p`, closing `b` first)
Rules applied: 1, 2, 6 (matching end tags truncate the stack with no adoption agency, so `</p>` closes `b` then `p`; the following `</b>` then matches nothing and is dropped), 9

### strays-across-head-and-body-creation
Input (HTML):
```html
<!DOCTYPE html></li></span><title>t</title></dt>x
```
Expected token stream summary:
Doctype html
EndTag li
EndTag span
StartTag title
Character "t"
EndTag title
EndTag dt
Character "x"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body>x</body></html>
```
Expected parse errors: three — stray end tags `</li>`, `</span>` and `</dt>` each dropped with a parse error (none matches an open element; none inserts a node)
Rules applied: 1, 2 (the first two strays arrive before `html` exists and the title is head-only while body is not open; "x" later creates body), 4 (title content is RCDATA: `t` is kept and `</title>` terminates it), 6 (each stray end tag is dropped with one error), 9

Status: Design complete
