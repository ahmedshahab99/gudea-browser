# C20 — Tokenizer: Attribute Edge Values and Empty Values

Conformance oracle for the edges of the attribute-value grammar: empty values in both quote styles, values made entirely of characters that rule 9 escapes, values containing angle brackets and quote characters, and the difference between an empty value and a whitespace-only value. Every "Expected serialization" block is the fixed point of parse → serialize: parsing it again and serializing yields the identical string.

Notation (as in c07): `\"` is one U+0022 and `\u00A0` is one U+00A0 inside token-stream and DOM lines; every other character is literal. Serializations double-quote attribute values and escape only `&`, `"` and U+00A0 there. Rule 2 creates `html`, `head` and `body` as needed: creating `body` creates an empty `head` first when no `head` exists, so the body-only scenarios carry an explicit empty `<head></head>`.

| Scenario | Value edge exercised | Rules |
|---|---|---|
| empty-quoted-attribute-values | empty `""` and `''` values | 1, 2, 6, 9 |
| value-of-only-escaped-characters | value is entirely `&quot;&amp;&nbsp;` | 1, 2, 6, 9 |
| angle-brackets-literal-in-values | `<`, `>`, `/` literal in a value | 1, 2, 6, 8, 9 |
| quote-characters-in-values | literal `"` and `&#34;` in a value | 1, 2, 6, 9 |
| empty-and-whitespace-values | empty vs U+0020-only values; void and head | 1, 2, 3, 6, 9 |

### empty-quoted-attribute-values
Input (HTML):
```html
<!DOCTYPE html><p class="" title=''>x</p><div id=''>y</div>
```
Expected token stream summary:
Doctype html
StartTag p class="" title=""
Character "x"
EndTag p
StartTag div id=""
Character "y"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p class="" title=""
        "x"
      div id=""
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p class="" title="">x</p><div id="">y</div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — `""` and `''` both yield an empty value; an empty value stays on its element and serializes as `name=""` (rule 9 always double-quotes values), so the attribute is never dropped or abbreviated; `</p>` and `</div>` close their nearest matching elements and each single text child stays inline.

### value-of-only-escaped-characters
Input (HTML):
```html
<!DOCTYPE html><p title="&quot;&amp;&nbsp;">x</p>
```
Expected token stream summary:
Doctype html
StartTag p title="\"&\u00A0"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p title="\"&\u00A0"
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="&quot;&amp;&nbsp;">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — `&quot;`, `&amp;` and `&nbsp;` decode in the attribute value to U+0022, U+0026 and U+00A0; those are exactly the three characters rule 9 escapes in attribute values, so the value re-serializes character-for-character as `&quot;&amp;&nbsp;` and the value text is itself a fixed point.

### angle-brackets-literal-in-values
Input (HTML):
```html
<!DOCTYPE html><p title="a<b/>c>d">x</p>
```
Expected token stream summary:
Doctype html
StartTag p title="a<b/>c>d"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p title="a<b/>c>d"
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="a<b/>c>d">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 8, 9 — inside a quoted value `<`, `>` and `/` are ordinary value characters: no nested tag starts and the `/` sits inside the value, not in attribute-name position, so no self-closing flag is set and rule 8 does not fire; rule 9 leaves `<` and `>` literal inside attribute values, so the value round-trips unchanged.

### quote-characters-in-values
Input (HTML):
```html
<!DOCTYPE html><p title='say "hi" &#34;bye&#34;'>x</p>
```
Expected token stream summary:
Doctype html
StartTag p title="say \"hi\" \"bye\""
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p title="say \"hi\" \"bye\""
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="say &quot;hi&quot; &quot;bye&quot;">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — the single-quoted value holds literal U+0022 characters plus two `&#34;` references, and both spellings decode to U+0022, giving the value `say "hi" "bye"`; serialization re-quotes the value with `"` and escapes every U+0022 as `&quot;`, which re-parses to the identical value.

### empty-and-whitespace-values
Input (HTML):
```html
<!DOCTYPE html><meta content=""><p class="" title="  ">x</p>
```
Expected token stream summary:
Doctype html
StartTag meta content=""
StartTag p class="" title="  "
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta content=""
    body
      p class="" title="  "
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta content=""></head><body><p class="" title="  ">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 6, 9 — `meta` is head-only and void (no closing tag in the serialization) and the body-level `p` creates body; `content=""` is empty while `title` holds two U+0020 spaces, and the two values remain distinct in the DOM; rule 9 escapes only `&`, `"` and U+00A0 in attribute values, so ordinary spaces serialize verbatim and empty values serialize as `name=""` on void elements too.

Status: Design complete
