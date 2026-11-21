# C15 — RCDATA: textarea with decoded references

Conformance oracle for the RCDATA element `textarea` (rule 4): character references are decoded in its content, markup-looking text is literal character data, and content runs to the matching end tag. Every input is a single line, so no newline handling is exercised, and every Expected serialization is a fixed point: re-parsing it and re-serializing yields the identical string.

Notation (as in c07): `\"` stands for one U+0022 and `\u00A0` for one U+00A0; every other character shown is literal. Each contiguous character run is one text node, summarized by one `Character` line. Rule 2 creates `html`, `head` and `body` as needed: creating `body` creates an empty `head` first when no `head` exists, so these body-level scenarios carry an explicit empty `<head></head>`.

| Scenario | Rules | Focus |
|---|---|---|
| rcdata-references-decoded | 1, 2, 4, 9 | named + numeric references decoded in content; text re-escaping on output |
| rcdata-markup-is-character-data | 1, 2, 4, 9 | `<b>`, `</b>`, `<!--x-->` stay text; `&amp;amp;` round trip; unmatched `&` literal |
| rcdata-end-tag-delimiters | 1, 2, 4, 9 | `</textareaX>` and `</text>` do not end content; `</TEXTAREA >` does |
| textarea-attributes-and-self-closing | 1, 2, 4, 7, 8, 9 | attribute references decoded and re-escaped; self-closing slash is an error |

### rcdata-references-decoded
Input (HTML):
```html
<!DOCTYPE html><textarea>&amp; &lt; &gt; &quot; &apos; &nbsp; &#65;&#x42;</textarea>
```
Expected token stream summary:
Doctype "html"
StartTag textarea
Character "& < > \" ' \u00A0 AB"
EndTag textarea
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea
        "& < > \" ' \u00A0 AB"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea>&amp; &lt; &gt; " ' &nbsp; AB</textarea></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — `textarea` content is RCDATA, so every reference decodes into one text node (`&amp;`→U+0026, `&lt;`→U+003C, `&gt;`→U+003E, `&quot;`→U+0022, `&apos;`→U+0027, `&nbsp;`→U+00A0, `&#65;`→A, `&#x42;`→B). Rule 9 re-escapes only U+0026, U+003C, U+003E and U+00A0 in text, so `"` and `'` are emitted literally while the rest round-trip as references; re-parsing the serialization decodes back to the identical text node — fixed point.

### rcdata-markup-is-character-data
Input (HTML):
```html
<!DOCTYPE html><textarea><b>&amp;amp; &am</b><!--x--></textarea>
```
Expected token stream summary:
Doctype "html"
StartTag textarea
Character "<b>&amp; &am</b><!--x-->"
EndTag textarea
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea
        "<b>&amp; &am</b><!--x-->"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea>&lt;b&gt;&amp;amp; &amp;am&lt;/b&gt;&lt;!--x--&gt;</textarea></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — in RCDATA only the matching end tag ends content, so `<b>`, `</b>` and `<!--x-->` are literal characters: no elements and no comment node are created. `&amp;amp;` matches only its first reference and yields the text `&amp;` (five characters: U+0026, a, m, p, ;), and the unmatched `&am` stays three literal characters with no parse error (established by c09). Rule 9 escapes `<`, `>` and `&` in the text node; re-parsing the serialization decodes those escapes back and sees no literal `</textarea` until the real end tag — fixed point.

### rcdata-end-tag-delimiters
Input (HTML):
```html
<!DOCTYPE html><textarea>a</textareaX>b</text>c</TEXTAREA >tail
```
Expected token stream summary:
Doctype "html"
StartTag textarea
Character "a</textareaX>b</text>c"
EndTag textarea
Character "tail"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea
        "a</textareaX>b</text>c"
      "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea>a&lt;/textareaX&gt;b&lt;/text&gt;c</textarea>tail</body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — content ends only at the matching end tag, case-insensitively, followed by whitespace, slash or greater-than. `</textareaX>` (name `textareax`) and `</text>` (name `text`) match nothing and remain literal content; `</TEXTAREA >` matches case-insensitively and its whitespace delimiter ends the element. The trailing `tail` becomes its own body-level text node after the textarea. Rule 9 escapes the `<` and `>` characters inside the text node, so the re-parse sees no literal `</textarea` until the real end tag — fixed point.

### textarea-attributes-and-self-closing
Input (HTML):
```html
<!DOCTYPE html><textarea ROWS="1" title="a &amp; &lt;b&gt;">x</textarea><textarea/>y</textarea>
```
Expected token stream summary:
Doctype "html"
StartTag textarea [rows="1", title="a & <b>"]
Character "x"
EndTag textarea
StartTag textarea
Character "y"
EndTag textarea
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea rows="1" title="a & <b>"
        "x"
      textarea
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea rows="1" title="a &amp; <b>">x</textarea><textarea>y</textarea></body></html>
```
Expected parse errors: self-closing slash on non-void `<textarea/>`
Rules applied: 1, 2, 4, 7, 8, 9 — attribute values decode references exactly like text (`title` becomes `a & <b>`) and rule 7 lowercases the `ROWS` name to `rows`. Rule 8: the self-closing slash on the non-void `textarea` is a parse error and the tag is processed as a plain start tag, so its content `y` runs to the following `</textarea>`. Rule 9 escapes U+0026, U+0022 and U+00A0 in attribute values but leaves `<` and `>` literal, so `title` serializes as `a &amp; <b>` and re-parses to the same value — fixed point.

Status: Design complete
