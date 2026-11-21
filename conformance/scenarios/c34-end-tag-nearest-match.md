# Tree: end tag closes nearest matching element (C34)

Scope: subset rule 6 — a non-formatting end tag closes the nearest matching open element by truncating the open-element stack (no scope boundaries); a formatting end tag runs the adoption agency algorithm; an end tag with no matching open element is dropped with a parse error. Every scenario starts with the fixture `<!DOCTYPE html><title>t</title>`, which pins `html`, `head` and `body` in the outline so the expected tree does not depend on implied-structure timing. Token streams list tokenizer output, one token per line. Each Expected serialization is a rule-9 fixed point: re-parsing it and re-serializing returns the identical string.

### crossing-formatting-end-tag-truncates-stack
Input (HTML):
```html
<!DOCTYPE html><title>t</title><p><b><i>deep</b>tail</i></p>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag p
StartTag b
StartTag i
Character "deep"
EndTag b
Character "tail"
EndTag i
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      p
        b
          i
            "deep"
        i
          "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><p><b><i>deep</i></b><i>tail</i></p></body></html>
```
Expected parse errors: 1 adoption-agency misnesting error for the crossing end tag `</b>`
Rules applied: 1, 2, 4, 6, 9 (the `</b>` end tag runs the adoption agency algorithm: with no furthest block the stack is truncated through `b` (closing `i` first), and the still-active `i` is reconstructed around "tail", so the later `</i>` closes that reconstruction instead of being dropped)

### same-name-end-tag-closes-innermost
Input (HTML):
```html
<!DOCTYPE html><title>t</title><b><b>inner</b>outer</b>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag b
StartTag b
Character "inner"
EndTag b
Character "outer"
EndTag b
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      b
        b
          "inner"
        "outer"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><b><b>inner</b>outer</b></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 6, 9 (nearest match is the innermost of two same-name open elements)

### end-tag-skips-non-matching-wrapper
Input (HTML):
```html
<!DOCTYPE html><title>t</title><div><span><div>inner</div>tail</span></div>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag div
StartTag span
StartTag div
Character "inner"
EndTag div
Character "tail"
EndTag span
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      div
        span
          div
            "inner"
          "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><div><span><div>inner</div>tail</span></div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 5, 6, 9 (each </div> matches the nearest open div; the interposed span is not a scope boundary)

### end-tag-truncates-through-block-levels
Input (HTML):
```html
<!DOCTYPE html><title>t</title><div><p><b>x</div>y
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag div
StartTag p
StartTag b
Character "x"
EndTag div
Character "y"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      div
        p
          b
            "x"
      b
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><div><p><b>x</b></p></div><b>y</b></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 5, 6, 9 (one `</div>` truncates `b`, `p` and `div` together; `b` remains active, so the trailing text is inserted into a reconstructed `b` under `body`)

### stray-end-tags-dropped-without-insertion
Input (HTML):
```html
<!DOCTYPE html><title>t</title><div>alpha</p><span>beta</i></span></div>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag div
Character "alpha"
EndTag p
StartTag span
Character "beta"
EndTag i
EndTag span
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      div
        "alpha"
        p
        span
          "beta"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><div>alpha<p></p><span>beta</span></div></body></html>
```
Expected parse errors: stray end tag p inserts an empty p element and records an error; stray end tag i dropped
Rules applied: 1, 2, 4, 6, 9 (no matching open element for either stray end tag; a stray </p> inserts an empty p and closes it)

Status: Planned
