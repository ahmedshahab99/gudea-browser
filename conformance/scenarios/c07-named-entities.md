# C07 — Tokenizer: common named character references

Conformance oracle for the common named character references `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;` and `&nbsp;` in the three contexts where the subset decodes them (ordinary character tokens, RCDATA content, attribute values) and in the one context where it does not (RAWTEXT, rule 4). Unmatched names are out of scope here and covered by c09. Every expected serialization is a fixed point: re-parsing it and re-serializing yields the identical string, so the blocks are compact (no newlines, which would re-parse as text nodes).

Notation inside the token-stream and DOM listings: `\"` stands for one U+0022 character and `\u00A0` for one U+00A0 (non-breaking space) character; every other character shown is literal. Each contiguous character run is one text node and is summarized by one `Character` line. Attribute values in DOM outlines are double-quoted and use the same escapes. Rule 2 creates `html`, `head` and `body` as needed: creating `body` creates an empty `head` first when no `head` exists, so the body-only scenarios carry an empty `<head></head>`; the scenarios with `title`/`style` fill that `head` with content.

| Scenario | Rules | Focus |
|---|---|---|
| named-references-in-text | 1, 2, 9 | all six names decoded in text; text re-escapes `&`, `<`, `>` and U+00A0 only |
| named-references-in-attribute-values | 1, 2, 7, 9 | decoded in attribute values; output escapes `&`, `"`, U+00A0 and keeps `<`, `>`, `'` literal |
| rcdata-vs-rawtext-decoding | 1, 2, 4, 9 | `title` (RCDATA) decodes; `style` and `script` (RAWTEXT) keep references verbatim |
| double-escaped-and-unmatched-ampersand | 1, 2, 9 | `&amp;amp;` round trip and an unmatched `&` emitted literally |
| entity-encoded-end-tag-in-rcdata | 1, 2, 4, 9 | `&lt;/title&gt;` is content, not an end tag |

### named-references-in-text
Input (HTML):
```html
<!DOCTYPE html><p>&amp; &lt; &gt; &quot; &apos; &nbsp;</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "& < > \" ' \u00A0"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "& < > \" ' \u00A0"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>&amp; &lt; &gt; " ' &nbsp;</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 9 — each name decodes to its one character (`&amp;`→U+0026, `&lt;`→U+003C, `&gt;`→U+003E, `&quot;`→U+0022, `&apos;`→U+0027, `&nbsp;`→U+00A0). Rule 9 re-escapes only U+0026, U+003C, U+003E and U+00A0 in text, so `"` and `'` are emitted literally while the rest round-trip as `&amp; &lt; &gt; … &nbsp;`. Re-parsing the serialization decodes the same six names back to the identical text node — fixed point.

### named-references-in-attribute-values
Input (HTML):
```html
<!DOCTYPE html><a href="?a=1&amp;b=2" title="&quot;&apos;&amp;&nbsp;&lt;&gt;">link</a>
```
Expected token stream summary:
Doctype "html"
StartTag a [href="?a=1&b=2", title="\"'&\u00A0<>"]
Character "link"
EndTag a
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      a href="?a=1&b=2" title="\"'&\u00A0<>"
        "link"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><a href="?a=1&amp;b=2" title="&quot;'&amp;&nbsp;<>">link</a></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 7 (attribute names lowercased), 9 — the six names decode inside attribute values exactly as in text, giving `href` the value `?a=1&b=2` and `title` the value `"'\u00A0<>`. Output escaping differs from text: rule 9 escapes U+0026, U+0022 and U+00A0 in attribute values but leaves `<`, `>` and `'` literal, so `&quot;&apos;&amp;&nbsp;&lt;&gt;` serializes as `&quot;'&amp;&nbsp;<>`. Re-parsing that value restores `"'\u00A0<>` — fixed point.

### rcdata-vs-rawtext-decoding
Input (HTML):
```html
<!DOCTYPE html><title>Tom &amp; Jerry</title><style>a{content:"&nbsp;"}</style><p>&amp;</p><script>if (a &lt; b) c();</script>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "Tom & Jerry"
EndTag title
StartTag style
Character "a{content:\"&nbsp;\"}"
EndTag style
StartTag p
Character "&"
EndTag p
StartTag script
Character "if (a &lt; b) c();"
EndTag script
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Tom & Jerry"
      style
        "a{content:\"&nbsp;\"}"
    body
      p
        "&"
      script
        "if (a &lt; b) c();"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Tom &amp; Jerry</title><style>a{content:"&nbsp;"}</style></head><body><p>&amp;</p><script>if (a &lt; b) c();</script></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`title` and `style` are head-only and land in `head` while body is not open; `p` creates body, and `script` is not head-only, so it is body-level and follows `p` into body), 4 (RCDATA `title` decodes `&amp;` to `&`; RAWTEXT `style` and `script` are verbatim, so `&nbsp;` stays six characters and `&lt;` stays four), 9 (the RCDATA-derived text node re-escapes `&` to `&amp;` on output, while RAWTEXT children are emitted verbatim). Re-parsing the serialization reproduces all four text nodes identically — fixed point.

### double-escaped-and-unmatched-ampersand
Input (HTML):
```html
<!DOCTYPE html><p>&amp;amp; AT&amp;T &am</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "&amp; AT&T &am"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "&amp; AT&T &am"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>&amp;amp; AT&amp;T &amp;am</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 9 — `&amp;amp;` matches only its first reference and produces the text `&amp;` (five literal characters); `AT&amp;T` produces `AT&T`; `&am` matches no name and is emitted as the three literal characters `&am` (the subset records no parse error for an unmatched reference, as established by c09). Rule 9 re-escapes every U+0026 in the text node (`&amp;`→`&amp;amp;`, `AT&T`→`AT&amp;T`, `&am`→`&amp;am`), so re-parsing the serialization decodes `&amp;`, `&amp;` and `&amp;` back to the identical text node — fixed point.

### entity-encoded-end-tag-in-rcdata
Input (HTML):
```html
<!DOCTYPE html><title>&lt;/title&gt; x</title><p>&amp;</p>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "</title> x"
EndTag title
StartTag p
Character "&"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "</title> x"
    body
      p
        "&"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>&lt;/title&gt; x</title></head><body><p>&amp;</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4 (RCDATA content runs to the literal `</title` in the input stream; `&lt;/title&gt;` contains no `<` character, so it is ordinary content and decodes to `</title> x`; only the following literal `</title>` ends the element), 9 (the text node re-escapes `<` and `>` as `&lt;` and `&gt;`, so the emitted title content is exactly the raw RCDATA that re-parses to the same text node — fixed point).

Status: Design complete
