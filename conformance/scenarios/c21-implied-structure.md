# C21 — Tree Construction: Implied `html`, `head` and `body`

Conformance oracle for the GUDEA tokenizer and tree-construction subset (rules 1–9). Each scenario is a fixed-point test: parsing the Expected serialization and serializing again must produce the identical string. The Input and Expected serialization blocks are machine-extracted; their labels must not be altered.

Conventions these oracles rely on:

- Creating `body` creates an empty `head` first when no `head` exists (rule 2 "created as needed").
- Merged attributes (rule 7) append after the element's existing attributes, in encounter order; duplicates within one tag keep the first value.
- `head` and `body` serialize with explicit end tags even when empty; doctype serializes as `<!DOCTYPE name>`.
- DOM outlines print comments as `<!--content-->`, text nodes in double quotes (`\n` shown escaped).

| Scenario | Focus |
| --- | --- |
| minimal-implied-structure | doctype plus bare text implies html/head/body |
| head-then-body-whitespace | head-only content in head; whitespace before body attaches to html |
| pre-html-comment-repeated-containers | comment before html; repeated head/body tags merge attributes and error |
| head-element-after-body-open | `title` after body is open goes into body |
| void-head-element-and-early-close | void `meta` in head; `</body>` and `</html>` close open elements |

### minimal-implied-structure
Input (HTML):
```html
<!DOCTYPE html>hello
```
Expected token stream summary:
Doctype name=html
Character "hello"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      "hello"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body>hello</body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 9 (text creates body; body creation implies an empty head first)

### head-then-body-whitespace
Input (HTML):
```html
<!DOCTYPE html><head><title>T</title></head>
<p>x</p>
```
Expected token stream summary:
Doctype name=html
StartTag head
StartTag title
Character "T"
EndTag title
EndTag head
Character "\n"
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
        "T"
    "\n"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>T</title></head>
<body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4 (title is RCDATA), 6 (end tags head closes nearest matching head), 9

### pre-html-comment-repeated-containers
Input (HTML):
```html
<!--c--><title>t</title><head a="2"><body b="3"><p>x</p><body c="4">
```
Expected token stream summary:
Comment "c"
StartTag title
Character "t"
EndTag title
StartTag head a="2"
StartTag body b="3"
StartTag p
Character "x"
EndTag p
StartTag body c="4"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!--c-->
  html
    head a="2"
      title
        "t"
    body b="3" c="4"
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!--c--><html><head a="2"><title>t</title></head><body b="3" c="4"><p>x</p></body></html>
```
Expected parse errors: repeated head start tag (attributes merged); repeated body start tag (attributes merged)
Rules applied: 2 (comment before html attaches to the document node; title creates head), 7 (repeated head/body start tags merge attributes and record an error), 9

### head-element-after-body-open
Input (HTML):
```html
<body><title>a &amp; b</title>x
```
Expected token stream summary:
StartTag body
StartTag title
Character "a & b"
EndTag title
Character "x"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html
    head
    body
      title
        "a & b"
      "x"
```
Expected serialization (the fixed point):
```html
<html><head></head><body><title>a &amp; b</title>x</body></html>
```
Expected parse errors: none
Rules applied: 2 (head-only elements go to head only while body is not open, so this title goes to body; body creation implies an empty head first), 4 (title content is RCDATA, `&amp;` decodes to `&`), 9 (text escapes ampersand on output)

### void-head-element-and-early-close
Input (HTML):
```html
<meta charset="utf-8"><div><p>y</body></html>
```
Expected token stream summary:
StartTag meta charset="utf-8"
StartTag div
StartTag p
Character "y"
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html
    head
      meta charset="utf-8"
    body
      div
        p
          "y"
```
Expected serialization (the fixed point):
```html
<html><head><meta charset="utf-8"></head><body><div><p>y</p></div></body></html>
```
Expected parse errors: none
Rules applied: 2 (meta is head-only and creates head before body), 3 (meta is void, never takes children and serializes without an end tag), 5 (end tags body and html close every element above body, here p and div), 9

Status: Planned
