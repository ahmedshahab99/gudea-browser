# C12 — Tokenizer: ASCII case folding of names

Scope: ASCII case folding of *names* — doctype names, start/end tag names, and attribute names — and the case-insensitive matching that depends on it (RAWTEXT/RCDATA end-tag recognition, end-tag matching against the open-element stack, void-element handling of `</BR>`). Attribute *values* and text content are never folded. Every expectation below is derived strictly from the parser subset; each scenario's `Rules applied` line names the subset rules that determine the result. Every `Expected serialization` block is the fixed point of its input: parsing that string again and re-serializing yields the identical string.

| Scenario | Folding surface exercised | Key invariant |
| --- | --- | --- |
| s1 | doctype name, structure tag names, attribute name | names fold to lowercase; attribute values keep their case |
| s2 | end-tag name matching in RAWTEXT | `</SCRIPT>` closes the script case-insensitively; RAWTEXT stays verbatim |
| s3 | end-tag name matching in RCDATA | character references decode; decoded text re-escapes on serialization |
| s4 | end-tag name matching against the open stack | `</DiV>` truncates the stack; a later stray `</b>` is dropped |
| s5 | void-element name in an end tag | `</BR>` folds to `br`, acts as a start tag, and errors |

### s1-mixed-case-doctype-structure-attribute-names
Input (HTML):
```html
<!DOCTYPE HTML><HTML><HEAD><TITLE>Hi</TITLE></HEAD><BODY><P CLASS="X">x</P></BODY></HTML>
```
Expected token stream summary: Doctype html, StartTag html, StartTag head, StartTag title, Character "Hi", EndTag title, EndTag head, StartTag body, StartTag p class="X", Character "x", EndTag p, EndTag body, EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Hi"
    body
      p class="X"
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Hi</title></head><body><p class="X">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype name `HTML` folds to `html`; first doctype, so no error), 2 (the head-only `title` goes into an implied `head`; the body-level `p` and its text go into an implied `body`), 4 (`title` is RCDATA), 7 (tag names `HTML`/`HEAD`/`TITLE`/`BODY`/`P` and attribute name `CLASS` fold to lowercase; the attribute *value* `X` is untouched, and `p class="X"` keeps that value), 9 (doctype serializes as `!DOCTYPE html`; the single text child of `p` stays inline)

### s2-rawtext-end-tag-recognition-case-insensitive
Input (HTML):
```html
<!DOCTYPE html><BODY><SCRIPT>if (a<b) a&=b; // &amp; <B></SCRIPT><DIV>x</DIV></BODY>
```
Expected token stream summary: Doctype html, StartTag body, StartTag script, Character "if (a<b) a&=b; // &amp; <B>", EndTag script, StartTag div, Character "x", EndTag div, EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "if (a<b) a&=b; // &amp; <B>"
      div
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>if (a<b) a&=b; // &amp; <B></script><div>x</div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`script` is body-level here since it appears with `body` already open), 4 (`script` is RAWTEXT: the content is taken verbatim with no entity decoding — `&amp;` stays six literal characters — and it ends only at the matching end tag recognized case-insensitively, so `</SCRIPT>` terminates it while the embedded `<B>` does not), 7 (tag names fold to lowercase, so `</SCRIPT>` compares equal to `script`), 9 (RAWTEXT children are emitted verbatim; the sibling text `x` is escaped normally)

### s3-rcdata-decoding-and-case-insensitive-end-tag
Input (HTML):
```html
<!DOCTYPE html><HEAD><TITLE>a &amp; b <C></TITLE><STYLE>D{}</STYLE></HEAD><BODY>t</BODY>
```
Expected token stream summary: Doctype html, StartTag head, StartTag title, Character "a & b <C>", EndTag title, StartTag style, Character "D{}", EndTag style, EndTag head, StartTag body, Character "t", EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "a & b <C>"
      style
        "D{}"
    body
      "t"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>a &amp; b &lt;C&gt;</title><style>D{}</style></head><body>t</body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (both `title` and `style` are head-only and land in the implied `head` because `body` is not open), 4 (`title` is RCDATA: `&amp;` decodes to one `&` and the unmatched `<C>` is plain text; `style` is RAWTEXT and stays verbatim as `D{}`; both contents end at their end tags matched case-insensitively, `</TITLE>` and `</STYLE>`), 7 (names fold to lowercase), 9 (text escapes `&`, `<`, `>` — hence `a &amp; b &lt;C&gt;` — while RAWTEXT `D{}` is emitted verbatim; re-parsing the serialization decodes the same text, so it is the fixed point)

### s4-end-tag-name-match-truncates-stack
Input (HTML):
```html
<!DOCTYPE html><BODY><DIV><B><I>x</I></DiV><SPAN>y</SPAN></b></BODY>
```
Expected token stream summary: Doctype html, StartTag body, StartTag div, StartTag b, StartTag i, Character "x", EndTag i, EndTag div, StartTag span, Character "y", EndTag span, EndTag b, EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        b
          i
            "x"
      b
        span
          "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><b><i>x</i></b></div><b><span>y</span></b></body></html>
```
Expected parse errors: none — the trailing `</b>` is consumed by the adoption agency reconstruction of the active `b`
Rules applied: 2, 6 (`</DiV>` matches the open `div` case-insensitively and truncates the stack through `i`, `b` and `div`; the `b` remains in the list of active formatting elements, so the `<SPAN>` start tag reconstructs it around the new `span`, and the later `</b>` closes that reconstructed element instead of being dropped), 7 (names fold to lowercase, so `</DiV>` compares equal to `div` and `</b>` to `b`), 9 (the nested formatting elements serialize with explicit balanced end tags, which is the fixed point)

### s5-void-element-name-folding-in-end-tags
Input (HTML):
```html
<!DOCTYPE html><BODY>a</BR>b</BODY>
```
Expected token stream summary: Doctype html, StartTag body, Character "a", EndTag br, Character "b", EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      "a"
      br
      "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body>a<br>b</body></html>
```
Expected parse errors: end tag `</BR>` treated as a `<br>` start tag (rule 3)
Rules applied: 3 (the end tag `br` is processed as a `br` start tag plus a parse error), 2 (`body` is created as needed and receives the two text nodes and the `br`), 7 (`</BR>` folds to end tag `br`, which is what triggers rule 3), 9 (`br` is void: no children and no closing tag in the serialization, so `a<br>b` re-parses to the identical tree and string)

Status: Design complete
