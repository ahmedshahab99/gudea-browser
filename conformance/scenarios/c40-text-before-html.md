# C40 — Tree: Text Before Any Element

Scope: character tokens that arrive before any start tag — before `html`, `head` or `body` exists, and in one case before the doctype. Rule 2 routes every non-whitespace character run to a `body` created for it (creating an empty `head` first), while whitespace-only text before `body` exists attaches to `html`; rule 1 places even a late doctype as the first child of `#document`; rule 7 turns a container start tag that follows its implied element into a repeat. Conventions match the sibling files: one token per line after `Expected token stream summary:` (`Doctype "html"`, `Character "x"`, no EOF line), `\n` escaped inside text, DOM outlines print attributes inline as `name="value"`, and every Expected serialization is the fixed point of parse → serialize under rules 1–9.

| Scenario | Focus |
| --- | --- |
| text-before-any-tag | bare text with no markup implies html/head/body |
| text-before-doctype | doctype arriving after text hoists to first child of `#document` |
| text-before-explicit-containers | implied `html`/`body`, then explicit tags: rule-7 repeats with attribute merge |
| whitespace-before-explicit-html | whitespace-only text attaches to `html`, preceding head and body in child order |
| leading-space-run-goes-to-body | a mixed whitespace+text run is not whitespace-only and goes wholly to body |

### text-before-any-tag
Input (HTML):
```html
hello
```
Expected token stream summary:
Character "hello"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html
    head
    body
      "hello"
```
Expected serialization (the fixed point):
```html
<html><head></head><body>hello</body></html>
```
Expected parse errors: none
Rules applied: 2 (the first non-whitespace character run creates body, and body creation creates an empty head first; there is no doctype token, so no Doctype node), 9 (a single text child stays inline; the text has no escapable characters)

### text-before-doctype
Input (HTML):
```html
hello<!DOCTYPE html>
```
Expected token stream summary:
Character "hello"
Doctype "html"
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
Rules applied: 1 (this is the first doctype token, so it becomes the Doctype node inserted as the first child of `#document` despite the text that preceded it — no error, and no later doctype exists to drop), 2, 9 (the result converges exactly with c21's `<!DOCTYPE html>hello`, and re-parsing this serialization reproduces it)

### text-before-explicit-containers
Input (HTML):
```html
hello<html lang="en"><body class="b"><p>x</p></body>
```
Expected token stream summary:
Character "hello"
StartTag html lang="en"
StartTag body class="b"
StartTag p
Character "x"
EndTag p
EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html lang="en"
    head
    body class="b"
      "hello"
      p
        "x"
```
Expected serialization (the fixed point):
```html
<html lang="en"><head></head><body class="b">hello<p>x</p></body></html>
```
Expected parse errors: two errors — repeated `html` start tag (its `lang` merges into the implied `html`); repeated `body` start tag (its `class` merges into the implied `body`)
Rules applied: 2 (the leading text run already created html, an empty head and body), 7 (the later `<html>` and `<body>` tags repeat the implied elements: they create no node and push nothing, but each appends its attributes and records one parse error; head stays empty because body is already open), 9 (text and element children serialize in source order; "hello" and the p remain separate nodes)

### whitespace-before-explicit-html
Input (HTML):
```html
<!DOCTYPE html> <html><body>x</body></html>
```
Expected token stream summary:
Doctype "html"
Character " "
StartTag html
StartTag body
Character "x"
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    " "
    head
    body
      "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html> <head></head><body>x</body></html>
```
Expected parse errors: one error — repeated `html` start tag (it carries no attributes, so nothing merges)
Rules applied: 1, 2 (the space is whitespace-only text before body exists, so it attaches to `html`, creating `html` as needed; body creation then inserts the empty head after the text, giving the html child order text, head, body), 7 (the explicit `<html>` repeats the implied element: no node, one parse error, insertion point untouched), 9 (the space is emitted verbatim between `<html>` and `<head>`)

### leading-space-run-goes-to-body
Input (HTML):
```html
&#32;&#32;hello<div>x</div>
```
Expected token stream summary:
Character "  hello"
StartTag div
Character "x"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  html
    head
    body
      "  hello"
      div
        "x"
```
Expected serialization (the fixed point):
```html
<html><head></head><body>  hello<div>x</div></body></html>
```
Expected parse errors: none
Rules applied: 2 (the run "  hello" is one contiguous character token and is not whitespace-only, so the whole run — leading spaces included — creates body and goes there; only whitespace-only text before body exists attaches to html), 9 (the two leading spaces are emitted verbatim, and re-parsing coalesces them back into the same run). The two leading spaces are spelled `&#32;&#32;` in the input block on purpose: literal leading whitespace on a block's first line is indistinguishable from markdown indentation and is stripped by the harness's documented common-indent normalization, while the references decode to the same U+0020 U+0020 character run `  hello` (token stream and DOM text unchanged).

Status: Planned
