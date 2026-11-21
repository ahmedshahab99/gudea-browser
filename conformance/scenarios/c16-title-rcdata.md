# C16 — RCDATA: title with decoded references

Conformance oracle for the RCDATA element `title` (rule 4): character references in its content are decoded to characters, markup-looking text stays character data, and content runs to the matching end tag. `title` is head-only, so while body is not open it lands in `head` (rule 2); once body is open, a later `title` is an ordinary body-level element whose content is still RCDATA. Every Expected serialization is a fixed point: re-parsing it and re-serializing yields the identical string.

Notation (as in c07 and c15): `\"` stands for one U+0022 and `\u00A0` for one U+00A0; every other character shown is literal. Each contiguous character run is one text node, summarized by one `Character` line. Rule 2 creates `html` and `body` only when content requires them; every scenario below forces body with body-level content, so both `head` and `body` appear.

| Scenario | Rules | Focus |
|---|---|---|
| title-references-decoded | 1, 2, 4, 9 | named + numeric references decoded in head `title`; text re-escaping on output |
| title-decoded-markup-is-text | 1, 2, 4, 9 | decoded `<b>`, `</b>`, `</title>` stay text; `&amp;amp;` round trip |
| title-end-tag-delimiters | 1, 2, 4, 9 | `</titleX>` and `</titl>` do not end content; `</TITLE >` does |
| title-in-body-still-rcdata | 1, 2, 4, 9 | second `title` after body opens sits in body but is still RCDATA |
| title-attributes-and-empty-content | 1, 2, 4, 7, 9 | attribute references decoded and re-escaped; empty RCDATA content |

### title-references-decoded
Input (HTML):
```html
<!DOCTYPE html><title>Tom &amp; Jerry &#38; &#x3C;G&#x75;&nbsp;A</title><p>x</p>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "Tom & Jerry & <Gu\u00A0A"
EndTag title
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
        "Tom & Jerry & <Gu\u00A0A"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Tom &amp; Jerry &amp; &lt;Gu&nbsp;A</title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — `title` content is RCDATA, so named (`&amp;`, `&nbsp;`) and numeric (`&#38;` decimal, `&#x3C;` and `&#x75;` hexadecimal) references decode into one text node: U+0026, U+0026, U+003C, `G`, `u`, U+00A0. `title` is head-only and lands in `head` while body is not open; the body-level `p` creates `body`. Rule 9 re-escapes only U+0026, U+003C, U+003E and U+00A0 in text, so the node serializes as `Tom &amp; Jerry &amp; &lt;Gu&nbsp;A`; re-parsing decodes the same references back to the identical text node — fixed point.

### title-decoded-markup-is-text
Input (HTML):
```html
<!DOCTYPE html><title>&lt;b&gt;x&lt;/b&gt; &amp;amp; &lt;/title&gt;y</title><p>z</p>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "<b>x</b> &amp; </title>y"
EndTag title
StartTag p
Character "z"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "<b>x</b> &amp; </title>y"
    body
      p
        "z"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>&lt;b&gt;x&lt;/b&gt; &amp;amp; &lt;/title&gt;y</title></head><body><p>z</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — the decoded `<b>`, `</b>` and `</title>` are character data, never elements or an end tag: the raw input stream contains no `<` before them (only `&lt;` spellings), so exactly one literal `</title>` — the one after `y` — ends the element. `&amp;amp;` matches only its first reference and yields the five characters `&amp;` (U+0026, a, m, p, ;), with no parse error (as established by c07 and c09). Rule 9 escapes every U+0026, U+003C and U+003E in the node, and re-parsing the serialization decodes those escapes back to the identical text node with no premature end tag — fixed point.

### title-end-tag-delimiters
Input (HTML):
```html
<!DOCTYPE html><title>a</titleX>b</titl>c</TITLE >tail
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "a</titleX>b</titl>c"
EndTag title
Character "tail"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "a</titleX>b</titl>c"
    body
      "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>a&lt;/titleX&gt;b&lt;/titl&gt;c</title></head><body>tail</body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — content ends only at the matching end tag, case-insensitively, followed by whitespace, slash or greater-than. `</titleX>` (name `titlex`) and `</titl>` (name `titl`) match no open element and remain literal characters — they are RCDATA content, not stray end tags, so no parse error; `</TITLE >` matches case-insensitively and its whitespace delimiter ends the element (names are lowercased, rule 7). The trailing `tail` is body-level text and creates `body`. Rule 9 escapes the `<` and `>` characters inside the title text, so the re-parse sees no literal `</title` until the real end tag — fixed point.

### title-in-body-still-rcdata
Input (HTML):
```html
<!DOCTYPE html><title>a &amp; b</title><p>x</p><title>&lt;i&gt; &nbsp;</title>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "a & b"
EndTag title
StartTag p
Character "x"
EndTag p
StartTag title
Character "<i> \u00A0"
EndTag title
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "a & b"
    body
      p
        "x"
      title
        "<i> \u00A0"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>a &amp; b</title></head><body><p>x</p><title>&lt;i&gt; &nbsp;</title></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — the first `title` is head-only and lands in `head` while body is not open; the body-level `p` creates `body` and closes `head`, so the second `title` attaches to `body`. Rule 4 keys RCDATA tokenization off the tag name, not the position, so the second title still decodes `&lt;i&gt;` to `<i>` and `&nbsp;` to U+00A0. Rule 9 re-escapes the two text nodes as `a &amp; b` and `&lt;i&gt; &nbsp;`; re-parsing the serialization re-opens body before the second title (so it lands in `body` again) and decodes the same references — fixed point.

### title-attributes-and-empty-content
Input (HTML):
```html
<!DOCTYPE html><title LANG="en">&amp;</title><title data-x="a &amp; &lt;b&gt;"></title><p>x</p>
```
Expected token stream summary:
Doctype "html"
StartTag title [lang="en"]
Character "&"
EndTag title
StartTag title [data-x="a & <b>"]
EndTag title
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title lang="en"
        "&"
      title data-x="a & <b>"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title lang="en">&amp;</title><title data-x="a &amp; <b>"></title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 7, 9 — rule 7 lowercases the `LANG` name to `lang` (silent, as in c01). Attribute values decode references like text (`data-x` becomes `a & <b>`), but rule 9 escapes only U+0026, U+0022 and U+00A0 there and leaves `<` and `>` literal, so the value serializes as `a &amp; <b>` and re-parses to the same string. The second `title` has empty RCDATA content: no Character token, no text node, and `<title></title>` (title is not void, so it keeps its closing tag) is its own fixed point.

Status: Design complete
