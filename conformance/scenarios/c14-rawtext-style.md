# C14 — RAWTEXT: `style` content

## Purpose

Pins the RAWTEXT contract for the `style` element: element and attribute names are lowercased, content is copied verbatim (no character-reference decoding; comment-like sequences stay text), the element terminates only at `</style` followed by whitespace, `/`, or `>` (case-insensitive), and its content serializes verbatim. All results assume the implied `html`/`head`/`body` structure and the fixed-point serialization rules of the parser subset.

## Coverage

| Scenario | Focus | Rules |
|---|---|---|
| basic-style-rawtext | verbatim CSS containing `&`, `<`, `>`, comment-like text | 1, 2, 4, 9 |
| style-name-case-and-termination | lowercased names; `</styleX>` near-miss vs `</STYLE >` terminator | 1, 2, 4, 7, 9 |
| style-self-closing-slash-error | `/>` on a non-void element: parse error, plain start tag | 2, 4, 8, 9 |
| style-rawtext-vs-title-rcdata | `&amp;` literal in style (RAWTEXT) vs decoded in title (RCDATA) | 2, 4, 9 |

### basic-style-rawtext
Input (HTML):
```html
<!DOCTYPE html><style>p > q { color: red; /* <b> &amp; */ }</style><p>ok</p>
```
Expected token stream summary:
Doctype html
StartTag style
Character "p > q { color: red; /* <b> &amp; */ }"
EndTag style
StartTag p
Character "ok"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "p > q { color: red; /* <b> &amp; */ }"
    body
      p
        "ok"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>p > q { color: red; /* <b> &amp; */ }</style></head><body><p>ok</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (style into head; p creates body), 4 (RAWTEXT verbatim, no entity decoding, comment markup inert), 9 (RAWTEXT children emitted verbatim; single text child stays inline)

### style-name-case-and-termination
Input (HTML):
```html
<!DOCTYPE HTML><STYLE TYPE="text/css">a{}</styleX></STYLE >b
```
Expected token stream summary:
Doctype html
StartTag style type="text/css"
Character "a{}</styleX>"
EndTag style
Character "b"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style type=text/css
        "a{}</styleX>"
    body
      "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style type="text/css">a{}</styleX></style></head><body>b</body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype name lowercased to html), 2 (style into head; trailing text creates body), 4 (`</styleX>` is not a matching end tag so it stays text; `</STYLE >` matches case-insensitively with a whitespace terminator), 7 (tag and attribute names lowercased), 9 (RAWTEXT verbatim; end tag serialized without the extra space)

### style-self-closing-slash-error
Input (HTML):
```html
<!DOCTYPE html><style media="screen"/>/* <!-- --> */</style><p>after</p>
```
Expected token stream summary:
Doctype html
StartTag style media="screen"
Character "/* <!-- --> */"
EndTag style
StartTag p
Character "after"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style media=screen
        "/* <!-- --> */"
    body
      p
        "after"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style media="screen">/* <!-- --> */</style></head><body><p>after</p></body></html>
```
Expected parse errors: self-closing slash on non-void element style (rule 8); the token is processed as a plain start tag
Rules applied: 2, 4 (RAWTEXT is verbatim: `<!-- -->` is character data, not a comment), 8 (self-closing slash is a parse error and does not close the element), 9 (RAWTEXT verbatim; attribute value serialized quoted)

### style-rawtext-vs-title-rcdata
Input (HTML):
```html
<!DOCTYPE html><style>&amp;</style><title>&amp;</title><p>&amp; &lt;</p>
```
Expected token stream summary:
Doctype html
StartTag style
Character "&amp;"
EndTag style
StartTag title
Character "&"
EndTag title
StartTag p
Character "& <"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "&amp;"
      title
        "&"
    body
      p
        "& <"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>&amp;</style><title>&amp;</title></head><body><p>&amp; &lt;</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (style and title both go into head before body exists), 4 (style is RAWTEXT: `&amp;` stays literal; title is RCDATA: `&amp;` decodes to `&`), 9 (RAWTEXT emitted verbatim; text nodes escape `&` and `<`, so both serializations read `&amp;` while their DOM text differs)

Status: Design complete
