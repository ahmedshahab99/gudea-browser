# C02 — Tokenizer: Attributes with Double and Single Quoting

Test oracle for attribute-value tokenization under the parser subset. Each scenario pins the token stream, the resulting DOM, and the serialization fixed point for values delimited by `"` and `'`, including character-reference decoding inside values, duplicate attribute names, and void elements with quoted attributes. All expectations derive strictly from the parser subset rules; nothing outside that subset is assumed.

Conventions used in the blocks below:

- Token stream lines name one token per line (`Doctype`, `StartTag`, `Character`, `EndTag`); attributes appear in source order as `name="value"` with character references already decoded, as the tokenizer emits them.
- DOM outlines list attributes in source order as `name="value"`; text nodes are wrapped in double quotes.
- Serializations always quote attribute values with double quotes. Each is a fixed point: parsing that string and serializing again yields the identical string.

| Scenario | Quoting exercised | Extra rules covered |
|---|---|---|
| double-quoted-attribute-values | `"` | entity decoding in values, spaces in values |
| single-quoted-attribute-values | `'` | `>` and `&` in values, duplicate attribute name |
| mixed-quoting-on-void-element | `"` and `'` on one tag | void element, `&` in one value |
| quoted-attributes-in-head-and-body | `"` and `'` across head/body | implied structure, RCDATA decoding |

### double-quoted-attribute-values
Input (HTML):
```html
<!DOCTYPE html><p class="a b" title="x &amp; y">text</p>
```
Expected token stream summary:
Doctype html
StartTag p class="a b" title="x & y"
Character "text"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p class="a b" title="x & y"
        "text"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p class="a b" title="x &amp; y">text</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the Doctype node, name lowercased), 2 (html and body implied; p is body-level), 7 (attribute names lowercased), 9 (`&amp;` decodes to `&` in the double-quoted value; serialization re-escapes the ampersand; a single text child stays inline).

### single-quoted-attribute-values
Input (HTML):
```html
<!DOCTYPE html><a href='https://example.test/?a=1&amp;b=2' title='x > y' class='first' class='second'>link</a>
```
Expected token stream summary:
Doctype html
StartTag a href="https://example.test/?a=1&b=2" title="x > y" class="first"
Character "link"
EndTag a
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      a href="https://example.test/?a=1&b=2" title="x > y" class="first"
        "link"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><a href="https://example.test/?a=1&amp;b=2" title="x > y" class="first">link</a></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 9 (single-quoted values decode `&amp;` to `&` and keep `>` literal; serialization re-escapes only `&`, `"` and non-breaking space, so `>` stays literal and the value is re-quoted with `"`), 7 (the duplicate `class` attribute silently keeps the first value `first`; no parse error is specified for duplicates).

### mixed-quoting-on-void-element
Input (HTML):
```html
<!DOCTYPE html><img src="a &amp; b.png" alt='company logo' width="48">
```
Expected token stream summary:
Doctype html
StartTag img src="a & b.png" alt="company logo" width="48"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      img src="a & b.png" alt="company logo" width="48"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><img src="a &amp; b.png" alt="company logo" width="48"></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3 (img is void: no children, no closing tag in the serialization), 7, 9 (double- and single-quoted values tokenize identically apart from the delimiter; each value keeps its internal spaces and `/`-free text verbatim; the ampersand is decoded on parse and re-escaped on serialize).

### quoted-attributes-in-head-and-body
Input (HTML):
```html
<!DOCTYPE html><meta charset="utf-8"><title>Hi &amp; Bye</title><p class='x'>t</p>
```
Expected token stream summary:
Doctype html
StartTag meta charset="utf-8"
StartTag title
Character "Hi & Bye"
EndTag title
StartTag p class="x"
Character "t"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset="utf-8"
      title
        "Hi & Bye"
    body
      p class="x"
        "t"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"><title>Hi &amp; Bye</title></head><body><p class="x">t</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (meta and title are head-only and arrive before body opens, so head is implied and they attach there; p is body-level and creates body), 3 (meta is void), 4 (title is RCDATA: `&amp;` decodes to `&` in its text), 7 (attributes on `meta` double-quoted and on `p` single-quoted both lowercase to the same names), 9 (text escapes `&` on serialize; attribute values escape `&`, `"` and non-breaking space only).

Status: Planned
