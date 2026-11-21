# C25 — Tree: end tag `br` becomes start tag

Conformance oracle for the rule 3 special case: during tree construction an `EndTag br` token is a parse error and is processed exactly as a `br` start tag. The token stream summary below lists tokenizer output, so `</br>` appears as `EndTag br`; the rewrite to a start tag happens only in tree construction. The resulting `br` is void (rule 3), never takes children, and follows ordinary start-tag placement (rule 2). Tag-name matching is ASCII-case-insensitive (rule 7). Inside RCDATA the `</br>` sequence is character data and never reaches tree construction as an end tag (rule 4), so no rewrite and no error occur there. Every Expected serialization is the fixed point of parse → serialize under the subset rules.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| end-tag-br-between-blocks | rewrite in body between two blocks | 1, 2, 3, 6, 9 |
| end-tag-br-inside-open-p | rewritten void element inside an open `p`; attribute folding | 2, 3, 7, 9 |
| end-tag-br-case-variants | `</br>`, `</BR>`, `</Br>` each yield one `br` | 1, 2, 3, 7, 9 |
| end-tag-br-in-rcdata-title | no rewrite inside RCDATA text | 1, 2, 4, 9 |
| end-tag-br-from-head-context | rewritten start tag is body-level and opens body | 1, 2, 3, 9 |

### end-tag-br-between-blocks
Input (HTML):
```html
<!DOCTYPE html><p>a</p></br><p>b</p>
```
Expected token stream summary:
Doctype html
StartTag p
Character "a"
EndTag p
EndTag br
StartTag p
Character "b"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "a"
      br
      p
        "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>a</p><br><p>b</p></body></html>
```
Expected parse errors: end tag br treated as a br start tag (1 error)
Rules applied: 1 (the doctype becomes the document's first child), 2 (implied html, head, body; `p` and `br` are body-level), 3 (`</br>` is a parse error processed as a `br` start tag, and br is void), 6 (`</p>` closes the nearest open `p`), 9 (void `br` serializes without an end tag)

### end-tag-br-inside-open-p
Input (HTML):
```html
<!DOCTYPE html><p CLASS=note>text</br>more</p>
```
Expected token stream summary:
Doctype html
StartTag p
Character "text"
EndTag br
Character "more"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p class=note
        "text"
        br
        "more"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p class="note">text<br>more</p></body></html>
```
Expected parse errors: end tag br treated as a br start tag (1 error)
Rules applied: 2 (implied structure), 3 (the rewritten `br` start tag inserts a void element as a child of the open `p`, splitting the text into two nodes; `br` is not in the rule 5 block list, so it does not close `p`), 7 (attribute name `CLASS` is lowercased to `class`), 9 (attribute values serialize double-quoted; void elements have no end tag)

### end-tag-br-case-variants
Input (HTML):
```html
<!DOCTYPE html></br></BR></Br>
```
Expected token stream summary:
Doctype html
EndTag br
EndTag br
EndTag br
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      br
      br
      br
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><br><br><br></body></html>
```
Expected parse errors: end tag br treated as a br start tag (3 errors)
Rules applied: 1, 2 (implied structure), 3 (each end tag `br` is one parse error plus one inserted void `br` element, in document order), 7 (tag names are ASCII-lowercased, so `</BR>` and `</Br>` match the `br` special case), 9 (three void elements serialize as three consecutive `<br>`)

### end-tag-br-in-rcdata-title
Input (HTML):
```html
<!DOCTYPE html><title></br></title><p>x</p>
```
Expected token stream summary:
Doctype html
StartTag title
Character "</br>"
EndTag title
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "</br>"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>&lt;/br&gt;</title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`title` is head-only and lands in head while body is not open; `p` creates body), 4 (title content is RCDATA: `</br>` does not match the `title` end tag, so it is one character run and no end-tag token exists for rule 3 to rewrite), 9 (text escapes less-than and greater-than, so `</br>` serializes as `&lt;/br&gt;`)

### end-tag-br-from-head-context
Input (HTML):
```html
<!DOCTYPE html><title>x</title></br><p>y</p>
```
Expected token stream summary:
Doctype html
StartTag title
Character "x"
EndTag title
EndTag br
StartTag p
Character "y"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "x"
    body
      br
      p
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>x</title></head><body><br><p>y</p></body></html>
```
Expected parse errors: end tag br treated as a br start tag (1 error)
Rules applied: 1, 2 (after `</title>` the current node is `head`, but `br` is not head-only, so the rewritten start tag creates body and lands there), 3 (the rewrite produces an ordinary body-level `br` start tag, void), 9

Status: Design complete
