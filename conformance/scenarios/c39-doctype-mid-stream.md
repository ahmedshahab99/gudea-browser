# C39 — Tree: Doctype Appearing Mid-Stream

Scope: parser behavior when a doctype token arrives after content has already been tokenized. Under subset rule 1 the **first** doctype token always becomes the document's Doctype node, inserted as the **first child of `#document`** regardless of stream position, with its name ASCII-lowercased; every later doctype token is dropped with one parse error; `force_quirks` is ignored. All Expected serialization blocks below are fixed points: re-parsing them reproduces the identical string.

| Scenario | Coverage |
| --- | --- |
| doctype-after-body-content | mid-stream doctype hoisted to first child of the document; second doctype dropped with an error |
| doctype-between-head-and-body | hoist across the implied head; title RCDATA unaffected |
| doctype-string-in-rawtext | a `<!DOCTYPE html>` string inside RAWTEXT is character data, not a doctype token |
| doctype-after-pre-html-comment | insertion at position 0 ahead of an earlier document-level comment |

### doctype-after-body-content
Input (HTML):
```html
<p>hello</p><!DOCTYPE html><p>world</p><!DOCTYPE html PUBLIC "pub" "sys"><p>end</p>
```
Expected token stream summary:
StartTag p
Character "hello"
EndTag p
Doctype "html"
StartTag p
Character "world"
EndTag p
Doctype "html" PUBLIC "pub" "sys"
StartTag p
Character "end"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "hello"
      p
        "world"
      p
        "end"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>hello</p><p>world</p><p>end</p></body></html>
```
Expected parse errors: one: the second doctype token is dropped
Rules applied: Rules 1, 2, 9 (first doctype becomes the first child of the document even mid-stream; the later doctype is dropped with a parse error despite its PUBLIC/SYSTEM ids; implied html and body; doctype serializes as `!DOCTYPE name`)

### doctype-between-head-and-body
Input (HTML):
```html
<title>Doc</title><!DOCTYPE html><p>x</p>
```
Expected token stream summary:
StartTag title
Character "Doc"
EndTag title
Doctype "html"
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
        "Doc"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Doc</title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 4, 9 (title is head-only and fills the implied head while body is not open; the doctype token still becomes the first child of the document, ahead of html; title is RCDATA; `</head>` is an ordinary end tag closing the nearest matching head)

### doctype-string-in-rawtext
Input (HTML):
```html
<xmp><!DOCTYPE html></xmp><p>x</p>
```
Expected token stream summary:
StartTag xmp
Character "<!DOCTYPE html>"
EndTag xmp
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html
    head
    body
      xmp
        "<!DOCTYPE html>"
      p
        "x"
```
Expected serialization (the fixed point):
```html
<html><head></head><body><xmp><!DOCTYPE html></xmp><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 4, 9 (no doctype token is ever produced: `xmp` is RAWTEXT, so the markup-looking string is verbatim character data and no Doctype node exists; xmp is not head-only, so it creates body; RAWTEXT children serialize verbatim)

### doctype-after-pre-html-comment
Input (HTML):
```html
<!--c--><!DOCTYPE html><p>x</p>
```
Expected token stream summary:
Comment "c"
Doctype "html"
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!--c-->
  html
    head
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!--c--><html><head></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 9 (before html exists the comment attaches to the document node; the doctype is then inserted as the first child of the document, ahead of the already-present comment; comments serialize as `<!--c-->`; re-parsing this serialization yields the same order because the comment then appends after the doctype)

Status: Planned
