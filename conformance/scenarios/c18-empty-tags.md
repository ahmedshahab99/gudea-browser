# C18 — Tokenizer: empty and degenerate tags

Conformance scenarios for empty and degenerate tag forms under the parser subset (rules 1–9): empty elements with immediate end tags, an end tag for a void element, self-closing slashes on non-void elements, a nameless end tag, and tag-like text inside RAWTEXT. Token stream lines list one token per line (kind then payload; tag names bare, text in double quotes). Expected serializations include the implied html/head/body elements and are fixed points: parsing the serialization and serializing again yields the identical string.

| Scenario | Degenerate form exercised | Key rules |
|---|---|---|
| empty-element-immediate-end-tag | empty `p`, `div`, `title` | 1, 2, 4, 6, 9 |
| void-end-tag-and-stray-end-tag | `</br>`, stray `</p>` | 2, 3, 6, 9 |
| self-closing-non-void-tags | `<div/>`, `<p/>` | 2, 5, 6, 8, 9 |
| nameless-end-tag | `</>` | 2, 6, 7, 9 |
| tag-like-text-in-rawtext | `<p></p>` inside RAWTEXT `style` | 2, 4, 6, 9 |

### empty-element-immediate-end-tag
Input (HTML):
```html
<!DOCTYPE html><title></title><p></p><div></div>
```
Expected token stream summary:
Doctype html
StartTag title
EndTag title
StartTag p
EndTag p
StartTag div
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
    body
      p
      div
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title></title></head><body><p></p><div></div></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the Doctype node, name lowercased), 2 (title goes to head while body is not open; p and div create body), 4 (title is RCDATA and its empty content ends at the matching end tag), 6 (each end tag closes the nearest matching open element), 9 (empty non-void elements serialize with both tags).

### void-end-tag-and-stray-end-tag
Input (HTML):
```html
<!DOCTYPE html><title></title><br></br></p><p>x</p>
```
Expected token stream summary:
Doctype html
StartTag title
EndTag title
StartTag br
EndTag br
EndTag p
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
    body
      br
      br
      p
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title></title></head><body><br><br><p></p><p>x</p></body></html>
```
Expected parse errors: end tag `</br>` is processed as a br start tag (rule 3); stray end tag `</p>` inserts an empty p and records a parse error (rule 6)
Rules applied: 2 (br creates body and attaches there), 3 (br is void and never has children; the end tag br is treated as a br start tag plus an error), 6 (a stray end tag is dropped with a parse error; a stray `</p>` inserts an empty p and closes it), 9 (void elements serialize without an end tag).

### self-closing-non-void-tags
Input (HTML):
```html
<!DOCTYPE html><title></title><div/><p/>x</p></div>
```
Expected token stream summary:
Doctype html
StartTag title
EndTag title
StartTag div
StartTag p
Character "x"
EndTag p
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
    body
      div
        p
          "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title></title></head><body><div><p>x</p></div></body></html>
```
Expected parse errors: self-closing slash on non-void element `div` (rule 8); self-closing slash on non-void element `p` (rule 8)
Rules applied: 2 (body created by the first body-level tag), 5 (the p start tag closes an open p, dt or dd; none is open, so p nests in div), 6 (end tags close the nearest matching open element), 8 (a self-closing slash on a non-void HTML element is a parse error and the tag is processed as a plain start tag), 9 (serialization emits plain start/end tags).

### nameless-end-tag
Input (HTML):
```html
<!DOCTYPE html><title></title><p>x</></p>
```
Expected token stream summary:
Doctype html
StartTag title
EndTag title
StartTag p
Character "x"
EndTag ""
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title></title></head><body><p>x</p></body></html>
```
Expected parse errors: nameless end tag `</>` matches no open element and is dropped as a stray end tag (rule 6)
Rules applied: 2 (title to head; p creates body), 6 (stray end tags are dropped with a parse error), 7 (names are ASCII-lowercased; the empty name matches no open element), 9 (serialization).

### tag-like-text-in-rawtext
Input (HTML):
```html
<!DOCTYPE html><style><p></p></style><title></title><p>y</p>
```
Expected token stream summary:
Doctype html
StartTag style
Character "<p></p>"
EndTag style
StartTag title
EndTag title
StartTag p
Character "y"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "<p></p>"
      title
    body
      p
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style><p></p></style><title></title></head><body><p>y</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (style and title are head-only and go into head while body is not open; p creates body), 4 (style is RAWTEXT: `<p></p>` is verbatim character data, not tokens, and content ends at the matching `</style>`; title is RCDATA and empty), 6 (the `</style>` end tag closes the style element), 9 (RAWTEXT children are emitted verbatim; the single text child of p stays inline).

Status: Design complete
