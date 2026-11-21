# C51 — Serialization: Basic Document

Conformance oracle for rule 9 applied to a basic document: the compact serialization of the whole tree from `#document` down — doctype form, implied `html`/`head`/`body` wrappers made explicit, void elements, RAWTEXT verbatim emission, comment form, and text vs attribute escaping. Each "Expected serialization (the fixed point)" block satisfies parse → serialize → identical string; parsing that block again and serializing must return the byte-identical string.

Conventions used in the blocks below:

- Token stream lines name one token per line (`Doctype`, `StartTag`, `Character`, `EndTag`, `Comment`); a doctype line is `Doctype html` (adding `public="..."` and `system="..."` when present); attributes appear in source order as `name="value"` with character references already decoded.
- DOM outlines print the doctype node and comments in their serialized form, text nodes in double quotes, attributes as `name="value"`. In token-stream and DOM lines `\"` is one U+0022 and `\u00A0` is one U+00A0; every other character is literal.
- Expected serializations are compact — no pretty-printing, because added newlines would re-parse as whitespace-only text nodes and break the fixed point. Attribute values are always double-quoted. A single text child stays inline (`<li>one</li>`).
- Rule 2 creates `html`, `head` and `body` as needed; creating `body` creates an empty `head` first when no `head` exists, so body-only scenarios carry an explicit empty `<head></head>`.

| Scenario | Rules | Serialization aspect |
|---|---|---|
| canonical-document-identity | 1, 2, 4, 6, 9 | already-canonical document round-trips to itself |
| implied-structure-canonicalization | 1, 2, 4, 6, 9 | serialization makes implied html/head/body explicit |
| text-and-attribute-escaping | 1, 2, 6, 9 | text vs attribute escaping; empty element keeps end tag |
| void-rawtext-comment-round-trip | 1, 2, 3, 4, 6, 9 | void tags, RAWTEXT verbatim, comment form |

### canonical-document-identity
Input (HTML):
```html
<!DOCTYPE html><html><head><title>Home</title></head><body><p>Welcome</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag title
Character "Home"
EndTag title
EndTag head
StartTag body
StartTag p
Character "Welcome"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Home"
    body
      p
        "Welcome"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Home</title></head><body><p>Welcome</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 6, 9 — the doctype is the document's first child (name ASCII-lowercased); `title` is RCDATA so `Home` is one decoded text child; each end tag closes its nearest matching element. The input is already canonical, so the serialization is byte-identical to it; each single text child stays inline (`<title>Home</title>`, `<p>Welcome</p>`).

### implied-structure-canonicalization
Input (HTML):
```html
<!DOCTYPE html><title>Docs</title><p>Intro</p><div>Block</div>
```
Expected token stream summary:
Doctype html
StartTag title
Character "Docs"
EndTag title
StartTag p
Character "Intro"
EndTag p
StartTag div
Character "Block"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Docs"
    body
      p
        "Intro"
      div
        "Block"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Docs</title></head><body><p>Intro</p><div>Block</div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 6, 9 — `title` is head-only and lands in head while body is not open; the p start tag creates body (rule 2). Serialization emits the implied `html`, `head` and `body` wrappers explicitly with end tags; re-parsing that output yields the identical tree, so the added wrappers are the fixed point of the canonicalization.

### text-and-attribute-escaping
Input (HTML):
```html
<!DOCTYPE html><p title="&quot;&amp;&nbsp;&lt;&gt;">1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p><div></div>
```
Expected token stream summary:
Doctype html
StartTag p title="\"&\u00A0<>"
Character "1 < 2 & 3 > 4\u00A0"
EndTag p
StartTag div
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p title="\"&\u00A0<>"
        "1 < 2 & 3 > 4\u00A0"
      div
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="&quot;&amp;&nbsp;<>">1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p><div></div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — text escapes `&`, `<`, `>` and U+00A0 as `&amp;`, `&lt;`, `&gt;`, `&nbsp;`; attribute values escape only `&`, `"` and U+00A0, so the decoded value `"&\u00A0<>` re-serializes as `&quot;&amp;&nbsp;<>` with `<` and `>` literal inside the quotes and round-trips character-for-character. The empty `div` is not a void element (rule 3), so it keeps its end tag and serializes as `<div></div>`.

### void-rawtext-comment-round-trip
Input (HTML):
```html
<!DOCTYPE html><!--top--><style>h1 > p { color: red; }</style><body><!--note--><br><script>if (x < 1 && y > 2) {}</script></body>
```
Expected token stream summary:
Doctype html
Comment "top"
StartTag style
Character "h1 > p { color: red; }"
EndTag style
StartTag body
Comment "note"
StartTag br
StartTag script
Character "if (x < 1 && y > 2) {}"
EndTag script
EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!--top-->
  html
    head
      style
        "h1 > p { color: red; }"
    body
      <!--note-->
      br
      script
        "if (x < 1 && y > 2) {}"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!--top--><html><head><style>h1 > p { color: red; }</style></head><body><!--note--><br><script>if (x < 1 && y > 2) {}</script></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 4, 6, 9 — the comment before html attaches to the document node and serializes as `<!--`+data+`-->`; `style` is head-only RAWTEXT and `script` is body-level RAWTEXT, and RAWTEXT children are emitted verbatim (`>`, `<`, `&` are not escaped), so both re-parse to identical data; the body start tag closes the open head (rule 2); `br` is void and serializes without a closing tag; the comment after `<body>` attaches to body.

Status: Design complete
