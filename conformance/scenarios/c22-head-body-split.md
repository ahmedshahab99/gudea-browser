# C22 — Tree: head-only elements vs body content

Scope: placement of the head-only set (`title base link meta style head`) relative to
body creation, plus the text/comment placement rules that decide when `html`, `head`
and `body` appear. Notation: `"\n"` in token and outline blocks is exactly one newline
text character; comment nodes render as `<!--content-->`; serialization writes attribute
values double-quoted (rule 9 escaping — no scenario input contains escapable characters,
so escaping is never exercised here).

### head-only-elements-enter-head

Input (HTML):
```html
<!DOCTYPE html><html><head><title>Guide</title><base href="https://e.example/"><meta charset="utf-8"></head><body><h1>Hi</h1></body></html>
```
Expected token stream summary: Doctype html, StartTag html, StartTag head, StartTag title, Character "Guide", EndTag title, StartTag base href=https://e.example/, StartTag meta charset=utf-8, EndTag head, StartTag body, StartTag h1, Character "Hi", EndTag h1, EndTag body, EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Guide"
      base href=https://e.example/
      meta charset=utf-8
    body
      h1
        "Hi"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Guide</title><base href="https://e.example/"><meta charset="utf-8"></head><body><h1>Hi</h1></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 4, 5, 6, 9 — doctype node first; `title base meta` route into `head` because body is not open; `base`/`meta` are void (no end tag in the tree or the serialization); `title` is RCDATA ("Guide" verbatim); `</head>` truncates the stack to `head`, `</body>`/`</html>` close above body; explicit `html`/`body` start tags create the elements and are not "repeated".

### whitespace-and-comment-before-head

Input (HTML):
```html
<!DOCTYPE html>
<!--lead-->
<title>Hi</title></head>
<p>body</p>
```
Expected token stream summary: Doctype html, Character "\n", Comment "lead", Character "\n", StartTag title, Character "Hi", EndTag title, EndTag head, Character "\n", StartTag p, Character "body", EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    "\n"
    <!--lead-->
    "\n"
    head
      title
        "Hi"
    "\n"
    body
      p
        "body"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html>
<!--lead-->
<head><title>Hi</title></head>
<body><p>body</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 6, 9 — each whitespace-only text run before body exists attaches to `html` (creating it on the first one); the comment attaches to the current node, which is `html` (top of the open-element stack); `title` creates `head` and is appended after the two text nodes and the comment; `</head>` matches the open `head`; the post-`</head>` newline again attaches to `html`; `<p>` creates `body`. Serialization re-parses to the identical tree, so the string is a fixed point.

### head-only-elements-after-body-open

Input (HTML):
```html
<!DOCTYPE html><p>one</p><meta charset="x"><title>two</title>
```
Expected token stream summary: Doctype html, StartTag p, Character "one", EndTag p, StartTag meta charset=x, StartTag title, Character "two", EndTag title
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      meta charset=x
      title
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><meta charset="x"><title>two</title></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 4, 9 — the first body-level start tag `p` creates `html`, an empty `head` and `body` (creating `body` creates the head first); once body is open the head-only routing no longer applies, so `meta` and `title` are ordinary elements appended to `body` (the current node); `meta` stays void; `title` keeps RCDATA content "two"; no end tag is stray, so no errors.

### text-creates-body-and-repeated-body-start-tag

Input (HTML):
```html
<!DOCTYPE html><meta name="x" content="y">plain text<body id="b"><title>T</title>
```
Expected token stream summary: Doctype html, StartTag meta name=x content=y, Character "plain text", StartTag body id=b, StartTag title, Character "T", EndTag title
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta name=x content=y
    body id=b
      "plain text"
      title
        "T"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta name="x" content="y"></head><body id="b">plain text<title>T</title></body></html>
```
Expected parse errors: one error — repeated `body` start tag; its attributes are merged into the existing `body` element (the already-created body is not reopened and the tag adds no node)
Rules applied: 1, 2, 4, 7, 9 — `meta` goes to `head` because body is not open; the non-whitespace text run "plain text" creates `body` and becomes its text child (contrast with the whitespace runs of the previous scenario, which attach to `html`); the later `<body id="b">` is a repeated body start tag, so `id=b` merges into the existing body and one parse error is recorded (rule 7); with body open, `title` lands in `body` as RCDATA. The serialization is the fixed point: re-parsing it creates `body` directly from the explicit tag, merges nothing, and yields the same string.

Status: Planned
