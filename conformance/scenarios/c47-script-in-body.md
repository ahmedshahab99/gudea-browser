# c47 — Tree: script in body with raw text

Scope: tree construction for `script` elements opened in body context: RAWTEXT tokenization boundaries, verbatim retention of raw-text content, implied structure, and error recovery on malformed script tags.

Oracle conventions:

- Token stream lists one token per line; names are ASCII-lowercased as the tokenizer emits them; attributes are name=value.
- DOM outline: two spaces of indent per depth, one node per line, text nodes in double quotes (an embedded double quote is written `\"`), attributes as name=value.
- Serialization is the fixed point: parsing the "Expected serialization" block again and re-serializing yields the identical string.
- No input contains a head-only element. Under rule 2, creating `body` creates an empty `head` first (as in real browsers), so each outline carries an empty `head` and each serialization carries `<head></head>` before `<body>`.

Coverage:

| Scenario | Focus | Rules |
|---|---|---|
| basic-script-rawtext | markup-looking characters stay verbatim in RAWTEXT | 1, 2, 4, 5, 6, 9 |
| script-rawtext-entities-and-case | entity text undecoded in RAWTEXT vs decoded in normal text; case-insensitive end tag; attribute name lowercasing | 1, 2, 4, 7, 9 |
| script-rawtext-end-tag-boundary | `</scriptx>` does not terminate RAWTEXT; `</div>` inside RAWTEXT does not close the div | 1, 2, 4, 6, 9 |
| script-parse-errors | self-closing slash on script; stray end tag script | 1, 2, 4, 6, 8, 9 |

### basic-script-rawtext
Input (HTML):
```html
<!DOCTYPE html><body><p>before</p><script>var x = 1 < 2 && 3 > 2; // </p> <b>still script</script><p>after</p></body>
```
Expected token stream summary:
Doctype "html"
StartTag body
StartTag p
Character "before"
EndTag p
StartTag script
Character "var x = 1 < 2 && 3 > 2; // </p> <b>still script"
EndTag script
StartTag p
Character "after"
EndTag p
EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "before"
      script
        "var x = 1 < 2 && 3 > 2; // </p> <b>still script"
      p
        "after"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>before</p><script>var x = 1 < 2 && 3 > 2; // </p> <b>still script</script><p>after</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the Doctype node, name lowercased), 2 (html and body exist from the explicit tags), 4 (script is RAWTEXT: `<`, `&`, `</p>` and `<b>` inside its content are literal characters, content ends only at `</script>`), 5 (end tag body closes every element above body), 6 (end tags match by truncating the stack), 9 (RAWTEXT children serialize verbatim; no escaping inside raw text)

### script-rawtext-entities-and-case
Input (HTML):
```html
<!DOCTYPE html><p>x &amp; y</p><!--c--><SCRIPT TYPE="text/javascript">a &amp; b &lt;/script&gt; c</SCRIPT><p>z</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "x & y"
EndTag p
Comment "c"
StartTag script type=text/javascript
Character "a &amp; b &lt;/script&gt; c"
EndTag script
StartTag p
Character "z"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "x & y"
      <!--c-->
      script type=text/javascript
        "a &amp; b &lt;/script&gt; c"
      p
        "z"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>x &amp; y</p><!--c--><script type="text/javascript">a &amp; b &lt;/script&gt; c</script><p>z</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (body is created by the first body-level content; the comment attaches to body), 4 (RAWTEXT keeps `&amp;` and `&lt;/script&gt;` verbatim, so the entity-looking text is never decoded and never terminates the raw text; `</SCRIPT>` terminates it case-insensitively), 7 (tag names lowercased to `script`; attribute name `TYPE` lowercased to `type`, value `text/javascript` unchanged), 9 (normal text `x & y` escapes `&` to `&amp;` on serialization while raw text stays verbatim; comment serializes as `<!--c-->`)

### script-rawtext-end-tag-boundary
Input (HTML):
```html
<!DOCTYPE html><div id="wrap"><script>var s = "</div><p>q</p>"; // </scriptx> not an end</script><p>tail</p></div>
```
Expected token stream summary:
Doctype "html"
StartTag div id=wrap
StartTag script
Character "var s = \"</div><p>q</p>\"; // </scriptx> not an end"
EndTag script
StartTag p
Character "tail"
EndTag p
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div id=wrap
        script
          "var s = \"</div><p>q</p>\"; // </scriptx> not an end"
        p
          "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div id="wrap"><script>var s = "</div><p>q</p>"; // </scriptx> not an end</script><p>tail</p></div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (html, head and body as needed; div and script go to body), 4 (RAWTEXT ends only at `</script` followed by whitespace, `/` or `>`: the embedded `</div>`, `<p>q</p>` and `</scriptx>` — followed by `x` — are literal characters), 6 (the end tag `</div>` after the raw text truncates the stack to the open div), 9 (RAWTEXT emitted verbatim, so the embedded quotes and angle brackets need no escaping; attribute value `wrap` needs none either)

### script-parse-errors
Input (HTML):
```html
<!DOCTYPE html><p>a<script/>var t = 1;</script></p><script>x</script></script>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "a"
StartTag script (self-closing flag set)
Character "var t = 1;"
EndTag script
EndTag p
StartTag script
Character "x"
EndTag script
EndTag script (stray, dropped)
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "a"
        script
          "var t = 1;"
      script
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>a<script>var t = 1;</script></p><script>x</script></body></html>
```
Expected parse errors: self-closing slash on non-void element script; stray end tag script dropped
Rules applied: 1, 2, 4 (`script` is not void, so `<script/>` still opens RAWTEXT running to `</script>`; the raw text nests inside the open p because script is not in the implied-end-tag list), 6 (the end tag `p` truncates the stack to the open p; the final end tag script matches no open element, is dropped with a parse error and inserts no node), 8 (a self-closing slash on a non-void element is a parse error and the tag is processed as a plain start tag), 9 (serialization carries no self-closing slash and no stray end tag, which is why re-parsing the serialization reproduces the same string)

Status: Design complete
