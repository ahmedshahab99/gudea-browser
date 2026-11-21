# C09 — Tokenizer: unknown named references stay literal

Scope: named character references the tokenizer cannot match (`&bogus;`, `&realish;`, …). Under the parser subset an unmatched name is never partially consumed: the `&`, the name and any trailing `;` are emitted as ordinary characters. The subset defines **no parse error** for an unknown named reference (unlike the HTML Standard); the only parse errors in this document would come from unrelated rules, and none apply here. Serialization re-escapes the ampersand in text and in attribute values (rule 9), so every expected serialization below is a fixed point: re-parsing it and re-serializing yields the identical string.

The four scenarios isolate the four tokenizer contexts in which a named reference can appear. Known references (`&amp;`) and numeric references (`&#65;`) appear alongside the unknown ones to prove the tokenizer distinguishes matched from unmatched references.

| # | Scenario | Context | Reference handling | Result of `&bogus;` |
|---|----------|---------|--------------------|---------------------|
| 1 | unknown-named-reference-in-text | body text | decoded, then re-escaped on output | literal `&bogus;` |
| 2 | unknown-named-reference-in-rcdata | `title` (RCDATA) | decoded (rule 4) | literal `&bogus;` |
| 3 | unknown-named-reference-in-rawtext | `script` (RAWTEXT) | none — verbatim (rule 4) | verbatim `&bogus;` |
| 4 | unknown-named-reference-in-attribute | attribute value | decoded, re-escaped on output (rule 9) | literal `&bogus;` |

All inputs write `html`, `head` and `body` explicitly so the DOM outline is fully determined by the subset's placement rules without relying on implied-structure timing.

### unknown-named-reference-in-text
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><p>&bogus; &amp; &#65;</p></body></html>
```
Expected token stream summary:
Doctype "html"
StartTag html
StartTag head
EndTag head
StartTag body
StartTag p
Character "&bogus; & A"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "&bogus; & A"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>&amp;bogus; &amp; A</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype node, name lowercased), 2 (html/head/body placement), 7 (element names lowercased), 9 (text escaping: `&` → `&amp;`); the subset records no parse error for an unknown named reference. Re-parsing `&amp;bogus; &amp; A` decodes `&amp;` to `&` and leaves `bogus;` literal, restoring the same text node — fixed point.

### unknown-named-reference-in-rcdata
Input (HTML):
```html
<!DOCTYPE html><html><head><title>&realish; &amp;</title></head><body></body></html>
```
Expected token stream summary:
Doctype "html"
StartTag html
StartTag head
StartTag title
Character "&realish; &"
EndTag title
EndTag head
StartTag body
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "&realish; &"
    body
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>&amp;realish; &amp;</title></head><body></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`title` is head-only and stays in `head` while body is not open), 4 (RCDATA decodes character references; the unmatched `&realish;` stays literal while `&amp;` becomes `&`), 7, 9 (RCDATA content is an ordinary text node at output time, so text escaping applies). Re-parsing `&amp;realish; &amp;` in RCDATA reproduces the text node — fixed point.

### unknown-named-reference-in-rawtext
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>&bogus; &amp; x < y</script></body></html>
```
Expected token stream summary:
Doctype "html"
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "&bogus; &amp; x < y"
EndTag script
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "&bogus; &amp; x < y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>&bogus; &amp; x < y</script></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`script` attaches to the open `body`), 4 (RAWTEXT is verbatim: no entity decoding, so `&amp;` stays the five characters `&amp;`; content runs to the matching `</script>` because `< y` is not an end tag), 7, 9 (RAWTEXT children are emitted verbatim, so no escaping is applied). The emitted content reparses to the identical text — fixed point.

### unknown-named-reference-in-attribute
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><a title="x &bogus; y">link</a></body></html>
```
Expected token stream summary:
Doctype "html"
StartTag html
StartTag head
EndTag head
StartTag body
StartTag a title="x &bogus; y"
Character "link"
EndTag a
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      a title="x &bogus; y"
        "link"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><a title="x &amp;bogus; y">link</a></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 7 (attribute names lowercased), 9 (attribute values escape ampersand, double-quote and non-breaking space; `<` and `>` would stay literal). The unknown `&bogus;` is not matched, so the attribute value is the literal string `x &bogus; y`; re-parsing `x &amp;bogus; y` decodes `&amp;` to `&` and leaves `bogus;` literal, and rule 9 re-escapes it to the same string — fixed point.

Status: Planned
