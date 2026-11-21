# C45 — Tree: link and meta elements in head

Conformance oracle for `link` and `meta` (the void, head-routed elements) around implied
structure: placement into `head` while body is not open, placement into `body` once it is,
void-element handling of stray end tags and self-closing slashes, attribute name folding
and duplicate-attribute retention, and rule 9 escaping of attribute values.

Conventions these oracles rely on (as in c07/c11/c21):

- Each token-stream line is one token; attribute values are double-quoted and shown after
  character-reference decoding. Duplicate attribute names are already dropped while the
  token is built, so only the surviving attributes are listed.
- DOM outlines print attributes as `name="value"`, text in double quotes, comments as
  `<!--content-->`.
- Every fixture carries body-level content, so `body` is created and serializes explicitly;
  `head` is created by the first `link`/`meta` (rule 2: creating `body` creates an empty
  `head` first when no `head` exists).
- Every Expected serialization is the fixed point of parse∘serialize under rules 1–9.

| Scenario | Focus | Rules |
| --- | --- | --- |
| link-meta-implied-head | implied `html`/`head` creation; void serialization | 1, 2, 3, 9 |
| link-meta-after-body-open | head-only routing stops once `body` is open | 2, 3, 9 |
| link-meta-case-and-duplicate-attributes | name folding; first value wins silently | 2, 3, 7, 9 |
| pre-html-comment-and-stray-link-end-tag | document-level comment; `</link>` is stray | 2, 3, 6, 9 |
| link-meta-attribute-escaping | `&` re-escaped, `<` literal in attribute values | 2, 3, 9 |

### link-meta-implied-head
Input (HTML):
```html
<!DOCTYPE html><link rel="stylesheet" href="style.css"><meta charset="utf-8"><p>ok</p>
```
Expected token stream summary:
Doctype name=html
StartTag link rel="stylesheet" href="style.css"
StartTag meta charset="utf-8"
StartTag p
Character "ok"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      link rel="stylesheet" href="style.css"
      meta charset="utf-8"
    body
      p
        "ok"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><link rel="stylesheet" href="style.css"><meta charset="utf-8"></head><body><p>ok</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (the doctype becomes the first document child), 2 (`link` and `meta` are head-only and body is not open, so they create `html` and `head` and attach there; the body-level `p` then creates `body`), 3 (`link` and `meta` are void: no children, no end tags), 9 (void elements serialize without a closing tag).

### link-meta-after-body-open
Input (HTML):
```html
<!DOCTYPE html><meta charset="utf-8"><p>one</p><link rel="icon" href="i.png"><meta name="viewport" content="width=1">
```
Expected token stream summary:
Doctype name=html
StartTag meta charset="utf-8"
StartTag p
Character "one"
EndTag p
StartTag link rel="icon" href="i.png"
StartTag meta name="viewport" content="width=1"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset="utf-8"
    body
      p
        "one"
      link rel="icon" href="i.png"
      meta name="viewport" content="width=1"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><p>one</p><link rel="icon" href="i.png"><meta name="viewport" content="width=1"></body></html>
```
Expected parse errors: none
Rules applied: 2 (the leading `meta` goes to `head` because body is not open; `p` creates `body`; once body is open the head-only routing no longer applies, so the trailing `link` and `meta` append to `body`, the current node), 3 (both stay void inside `body`), 9 (void elements serialize without end tags; `p` keeps its single text child inline).

### link-meta-case-and-duplicate-attributes
Input (HTML):
```html
<!DOCTYPE html><META NAME="viewport" CONTENT="width=device-width" name="dropped"><link REL="icon" HREF="a.png"><p>ok</p>
```
Expected token stream summary:
Doctype name=html
StartTag meta name="viewport" content="width=device-width"
StartTag link rel="icon" href="a.png"
StartTag p
Character "ok"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta name="viewport" content="width=device-width"
      link rel="icon" href="a.png"
    body
      p
        "ok"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta name="viewport" content="width=device-width"><link rel="icon" href="a.png"></head><body><p>ok</p></body></html>
```
Expected parse errors: none — the duplicate attribute is dropped silently; only a repeated `html`, `head` or `body` start tag records an error (rule 7)
Rules applied: 7 (tag names fold to `meta`/`link` and attribute names fold to lowercase before comparison, so `NAME` and `name` collide; the first value `viewport` is kept and `dropped` is discarded with no error; `REL`/`HREF` fold and survive), 2 (both elements land in the implied `head`), 3, 9 (attribute values serialize double-quoted).

### pre-html-comment-and-stray-link-end-tag
Input (HTML):
```html
<!DOCTYPE html><!--pre--><link rel="preload" href="f.woff2"></link><meta charset="utf-8"><p>ok</p>
```
Expected token stream summary:
Doctype name=html
Comment "pre"
StartTag link rel="preload" href="f.woff2"
EndTag link
StartTag meta charset="utf-8"
StartTag p
Character "ok"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!--pre-->
  html
    head
      link rel="preload" href="f.woff2"
      meta charset="utf-8"
    body
      p
        "ok"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!--pre--><html><head><link rel="preload" href="f.woff2"><meta charset="utf-8"></head><body><p>ok</p></body></html>
```
Expected parse errors: stray end tag link dropped (1 error)
Rules applied: 2 (the comment precedes `html`, so it attaches to the document node; `link` and `meta` then create `html` and `head` and attach to `head`), 3 (`link` is void and never occupies the open-element stack), 6 (an end tag with no matching open element is dropped with a parse error, so `</link>` produces no node and nothing in the serialization), 9 (the comment serializes as `<!--pre-->`).

### link-meta-attribute-escaping
Input (HTML):
```html
<!DOCTYPE html><link rel="stylesheet" href="s.css" title="a&amp;b"><meta name="q" content="1<2"><p>ok</p>
```
Expected token stream summary:
Doctype name=html
StartTag link rel="stylesheet" href="s.css" title="a&b"
StartTag meta name="q" content="1<2"
StartTag p
Character "ok"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      link rel="stylesheet" href="s.css" title="a&b"
      meta name="q" content="1<2"
    body
      p
        "ok"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><link rel="stylesheet" href="s.css" title="a&amp;b"><meta name="q" content="1<2"></head><body><p>ok</p></body></html>
```
Expected parse errors: none
Rules applied: 9 (attribute values decode character references at parse time — `a&amp;b` becomes `a&b` in the token and the DOM — and serialization re-escapes ampersand, double-quote and U+00A0 but leaves less-than and greater-than literal inside values, so `content="1<2"` round-trips unchanged), 2 (`link` and `meta` create the implied `head`; `p` creates `body`), 3 (void elements keep their attributes and serialize without end tags).

Status: Design complete
