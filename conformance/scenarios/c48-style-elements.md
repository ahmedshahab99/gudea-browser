# C48 — Tree: style elements and raw text content

Scope: the `style` element as a head-only element whose content is RAWTEXT (rule 4). RAWTEXT is tokenized verbatim — no character-reference decoding, no comment or tag recognition inside — and is terminated only by a case-insensitive `</style` followed by whitespace, `/` or `>`. Inputs are written without layout whitespace so every Character token is intentional; token-stream lines use `Kind data`, one line per token.

| Scenario | Rules exercised |
|---|---|
| style-basic-rawtext-verbatim | 1, 2, 4, 9 |
| style-end-tag-boundary-matching | 2, 4, 9 |
| style-self-closing-slash-is-error | 4, 8, 9 |
| style-rawtext-vs-title-rcdata | 2, 4, 9 |
| style-implied-structure-and-literal-markup | 2, 4, 9 |

### style-basic-rawtext-verbatim
Input (HTML):
```html
<!DOCTYPE html><html><head><style>p > .a { color: red; } /* &amp; <tag> */</style></head><body><p>x</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag style
Character "p > .a { color: red; } /* &amp; <tag> */"
EndTag style
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "p > .a { color: red; } /* &amp; <tag> */"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>p > .a { color: red; } /* &amp; <tag> */</style></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype becomes first document child, name lowercased); 2 (style is head-only and body is not open, so it is created inside head); 4 (RAWTEXT verbatim: `&amp;` is not decoded and `<tag>` is not tokenized); 9 (RAWTEXT child emitted verbatim; body text `x` needs no escaping)

### style-end-tag-boundary-matching
Input (HTML):
```html
<!DOCTYPE html><html><head><style>a { } </stylex>b</STYLE ></head><body></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag style
Character "a { } </stylex>b"
EndTag style
EndTag head
StartTag body
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "a { } </stylex>b"
    body
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>a { } </stylex>b</style></head><body></body></html>
```
Expected parse errors: none
Rules applied: 4 (RAWTEXT end-tag boundary: `</stylex>` is literal text because `x` follows the name instead of whitespace, `/` or `>`; `</STYLE >` terminates the content because the name match is case-insensitive and a space follows); 2 (style and head before body); 9 (RAWTEXT verbatim, EndTag serialized as `</style>`)

### style-self-closing-slash-is-error
Input (HTML):
```html
<!DOCTYPE html><html><head><style/>a &amp; b</style></head><body><p>x</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag style
Character "a &amp; b"
EndTag style
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "a &amp; b"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>a &amp; b</style></head><body><p>x</p></body></html>
```
Expected parse errors: self-closing slash on non-void element `style` (one error; the tag is processed as a plain start tag)
Rules applied: 8 (self-closing slash on a non-void HTML element is an error and the tag becomes a plain start tag); 4 (RAWTEXT verbatim: `&amp;` stays undecoded); 9 (RAWTEXT emitted verbatim, no closing tag omitted — style is not a void element)

### style-rawtext-vs-title-rcdata
Input (HTML):
```html
<!DOCTYPE html><html><head><style>a &amp; b</style><title>t &amp; u</title></head><body></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag style
Character "a &amp; b"
EndTag style
StartTag title
Character "t & u"
EndTag title
EndTag head
StartTag body
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "a &amp; b"
      title
        "t & u"
    body
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>a &amp; b</style><title>t &amp; u</title></head><body></body></html>
```
Expected parse errors: none
Rules applied: 4 (same literal input differs by mode: `style` is RAWTEXT so `&amp;` stays five characters; `title` is RCDATA so `&amp;` decodes to `&`); 2 (both are head-only and land in head); 9 (RAWTEXT verbatim vs. text-node escaping, which re-encodes `&` as `&amp;` in the title, making the string a fixed point)

### style-implied-structure-and-literal-markup
Input (HTML):
```html
<!DOCTYPE html><style><!-- <script>x</script> --></style><title>T</title><p>x</p>
```
Expected token stream summary:
Doctype html
StartTag style
Character "<!-- <script>x</script> -->"
EndTag style
StartTag title
Character "T"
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
      style
        "<!-- <script>x</script> -->"
      title
        "T"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style><!-- <script>x</script> --></style><title>T</title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure: html and head are created for the head-only `style` and `title`; the body-level `p` start tag creates body and attaches there); 4 (inside RAWTEXT neither `<!--` nor `<script>`/`</script>` is recognized — the whole span is one Character token); 9 (RAWTEXT verbatim, so comment- and tag-looking text round-trips unchanged)

Status: Design complete
