# C08 — Tokenizer: decimal and hexadecimal numeric references

Conformance scenarios for numeric character references (`&#DDDD;` and `&#xHHHH;` / `&#XHHHH;`) in GUDEA's tokenizer, checked against the parser subset rules listed in the scenario brief. Conventions: every input is a single line, so no whitespace-only text nodes occur; in token and outline lines attributes appear as `name=value` with the raw decoded value (unquoted), and decoded text appears in double quotes; U+FFFD is written literally wherever it occurs; serialization escapes use the Rule 9 forms `&amp;` `&lt;` `&gt;` `&nbsp;` `&quot;`.

### decimal-and-hex-same-code-point
Input (HTML):
```html
<!DOCTYPE html><meta><p>&#65;&#x41;&#88;&#X58;&#000090;&#x00005a;&#00000105;&#x00000069;</p>
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag p
Character "AAXXZZii"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      p
        "AAXXZZii"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><p>AAXXZZii</p></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 3, 9; tokenizer decimal and hexadecimal character-reference states — the `x`/`X` marker is case-insensitive (`&#X58;`), leading zeros are ordinary digits, and each decimal/hex pair decodes to the same character (`&#65;`=`&#x41;`→A, `&#88;`=`&#X58;`→X, `&#000090;`=`&#x00005a;`→Z, `&#00000105;`=`&#x00000069;`→i; note decimal 00000105 is 105 = U+0069, matching hex 0x69). Rule 9 leaves every decoded character other than `&`, `<`, `>` and U+00A0 literal, so the serialization is a fixed point.

### attribute-value-and-text-escaping
Input (HTML):
```html
<!DOCTYPE html><meta><p title="&#65;&#38;&#66;&#60;&#34;&#39;">&#38;&#60;&#62;</p>
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag p title=A&B<"'
Character "&<>"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      p title=A&B<"'
        "&<>"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><p title="A&amp;B<&quot;'">&amp;&lt;&gt;</p></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 3, 7, 9; character references are decoded both in attribute values and in text (Rule 4 suppresses decoding only in RAWTEXT). Rule 9 escaping: text escapes `&` `<` `>` as `&amp;` `&lt;` `&gt;`; attribute values escape `&` and `"` as `&amp;` `&quot;` while `<` `>` `'` stay literal inside the quoted value. Re-parsing the serialization therefore yields the same attribute value `A&B<"'` and the same text `&<>`.

### invalid-code-points-map-to-replacement
Input (HTML):
```html
<!DOCTYPE html><meta><p>&#0;&#xD800;&#55296;&#x110000;&#1114112;</p>
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag p
Character "�����"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      p
        "�����"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><p>�����</p></body></html>
```
Expected parse errors: 5 — `&#0;` null character reference; `&#xD800;` and `&#55296;` (decimal form of U+D800) surrogate character reference; `&#x110000;` and `&#1114112;` (decimal form of 0x110000) character reference outside the Unicode range
Rules applied: Rules 1, 2, 3, 9; tokenizer numeric-reference end state: code point 0, surrogate code points, and values above 0x10FFFF each consume as a single U+FFFD REPLACEMENT CHARACTER with a parse error, identically in both radixes. Rule 9 does not escape U+FFFD, so the five literal characters (written literally in the blocks above) serialize verbatim and the serialization is a fixed point.

### rawtext-versus-rcdata
Input (HTML):
```html
<!DOCTYPE html><title>&#84;&#x49;</title><textarea>&#38;&#62;</textarea><script>&#38;&#62;</script>
```
Expected token stream summary:
Doctype html
StartTag title
Character "TI"
EndTag title
StartTag textarea
Character "&>"
EndTag textarea
StartTag script
Character "&#38;&#62;"
EndTag script
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "TI"
    body
      textarea
        "&>"
      script
        "&#38;&#62;"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>TI</title></head><body><textarea>&amp;&gt;</textarea><script>&#38;&#62;</script></body></html>
```
Expected parse errors: none
Rules applied: Rules 1, 2, 4, 9; `title` and `textarea` are RCDATA, so both radixes decode there (`&#84;&#x49;` → "TI", `&#38;&#62;` → "&>"), while `script` is RAWTEXT and keeps `&#38;&#62;` verbatim. Rule 9 escapes the RCDATA text as `&amp;&gt;` but emits RAWTEXT children verbatim; reparsing the serialization decodes `&amp;`/`&gt;` only inside RCDATA, giving the identical tree.

### unterminated-and-malformed-references
Input (HTML):
```html
<!DOCTYPE html><meta><p>&#65&#x42;&#38&#xZ&#A</p>
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag p
Character "AB&&#xZ&#A"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      p
        "AB&&#xZ&#A"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><p>AB&amp;&amp;#xZ&amp;#A</p></body></html>
```
Expected parse errors: 4 — `&#65` and `&#38` missing semicolon (both still decode); `&#xZ` and `&#A` absence of digits (emitted literally)
Rules applied: Rules 1, 2, 3, 9; tokenizer: a numeric reference not terminated by `;` is a parse error but still decodes in text (`&#65` → A, `&#38` → &), whereas a reference with no digits at all (`&#xZ`, `&#A`) is a parse error and **all** of its characters — including the leading `&` — are emitted literally into the data state. The text node is therefore `AB&&#xZ&#A`: the decoded A and B, the `&` from `&#38`, then the literal `&#xZ` and `&#A` (Edge produces the identical text). Rule 9 escapes every text `&` as `&amp;`, giving `AB&amp;&amp;#xZ&amp;#A`, which is the fixed point.

Status: Design complete
