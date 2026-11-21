# C28-DT-DD: Tree — `dt` and `dd` mutual closes

Conformance oracle for rule-5 implied end tags as they apply to `dt` and `dd`. Both are block-level start tags, so a `dt` or `dd` start tag closes the nearest open `p`, `dt` or `dd` before inserting: the pair is therefore mutually exclusive siblings and never nests, regardless of an enclosing `dl`. Implied closes truncate the open-element stack through the closed element (rules 5–6), so an inline element opened inside a `dt`/`dd` closes with it. Implied closes are never parse errors; only stray end tags are (rule 6), and a stray end tag inserts no element.

Conventions these oracles rely on (same as C21, C26, C27):

- Creating `body` implies an empty `head` first; `head` and `body` serialize with explicit end tags even when empty.
- Serializations carry no inter-tag whitespace (whitespace between tags would become text and change the tree on re-parse), so every Expected serialization is a fixed point: re-parsing it and serializing reproduces the identical string.
- Inputs are attribute-free, so attribute and text escaping never fire; each `dt`/`dd` here has a single text child and serializes inline (rule 9).

### dd-closes-open-dt
Input (HTML):
```html
<!DOCTYPE html><dl><dt>one<dd>two</dl>
```
Expected token stream summary:
Doctype html
StartTag dl
StartTag dt
Character "one"
StartTag dd
Character "two"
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
          "one"
        dd
          "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><dl><dt>one</dt><dd>two</dd></dl></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the `dd` start tag is a block-level start tag and closes the open `dt` before inserting into `dl`, so `dd` is `dt`'s sibling), 6 (the `</dl>` truncates the stack through the still-open `dd`), 9

### chained-dt-dd-mutual-closes
Input (HTML):
```html
<!DOCTYPE html><dl><dt>a<dd>b<dd>c<dt>d<dt>e</dl>
```
Expected token stream summary:
Doctype html
StartTag dl
StartTag dt
Character "a"
StartTag dd
Character "b"
StartTag dd
Character "c"
StartTag dt
Character "d"
StartTag dt
Character "e"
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
          "a"
        dd
          "b"
        dd
          "c"
        dt
          "d"
        dt
          "e"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><dl><dt>a</dt><dd>b</dd><dd>c</dd><dt>d</dt><dt>e</dt></dl></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (every `dd`/`dt` start tag closes the nearest open `p`, `dt` or `dd`: `dd` closes `dt`, the second `dd` closes the first `dd`, the second `dt` closes the second `dd`, the third `dt` closes the second `dt`), 6 (the `</dl>` truncates the stack through the open `dt e`), 9

### dd-closes-dt-through-open-inline
Input (HTML):
```html
<!DOCTYPE html><dl><dt><b>term<dd><i>desc</dl>
```
Expected token stream summary:
Doctype html
StartTag dl
StartTag dt
StartTag b
Character "term"
StartTag dd
StartTag i
Character "desc"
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
          b
            "term"
        dd
          b
            i
              "desc"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><dl><dt><b>term</b></dt><dd><b><i>desc</i></b></dd></dl></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 6 (closing the open `dt` truncates the stack through the open `b`, which remains active; the `dd` start tag has no reconstruction step, but the following `<i>` start tag does, so `b` is reconstructed inside the `dd` and `i` nests inside it; the `</dl>` then truncates through `i`, `b` and `dd`), 9 (each of `b` and `i` has a single text child and serializes inline)

### dt-dd-mutual-close-outside-dl
Input (HTML):
```html
<!DOCTYPE html><p>intro<dt>term<dd>desc
```
Expected token stream summary:
Doctype html
StartTag p
Character "intro"
StartTag dt
Character "term"
StartTag dd
Character "desc"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "intro"
      dt
        "term"
      dd
        "desc"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>intro</p><dt>term</dt><dd>desc</dd></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the `dt` start tag is block-level and closes the open `p`, then inserts into `body` because no `dl` is open; the `dd` closes the `dt` the same way as inside a `dl`, so the mutual close is context-free), 9 (unclosed elements at EOF close implicitly without error)

### stray-dt-dd-end-tags
Input (HTML):
```html
<!DOCTYPE html><dl><dt>one</dt></dt><dd>two</dd></dd></dl>
```
Expected token stream summary:
Doctype html
StartTag dl
StartTag dt
Character "one"
EndTag dt
EndTag dt
StartTag dd
Character "two"
EndTag dd
EndTag dd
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
          "one"
        dd
          "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><dl><dt>one</dt><dd>two</dd></dl></body></html>
```
Expected parse errors: two stray end tags — one `dt`, one `dd` (each dropped with a parse error; no empty element is inserted)
Rules applied: 1, 2, 6 (each explicit `</dt>`/`</dd>` closes its nearest matching open element by truncating the stack; the repeated `</dt>` and `</dd>` find no matching open element and are dropped with a parse error, inserting nothing — the stray-`</p>` rule generalizes to `dt`/`dd`), 9 (the fixed point carries no stray tokens, so re-parsing yields the identical string with no errors)

Status: Design complete
