# C03 — Tokenizer: Unquoted Attribute Values

Conformance oracle for attribute values written without quotes (`name=value`). An unquoted value begins at the first character after `=` and ends at the first HTML whitespace or at `>`; character references inside it are decoded on input. A `/` is **not** a value terminator: it is absorbed into the value when it directly follows value text; only a `/` in attribute-name position sets the self-closing flag that rule 8 governs.

Conventions: one token per line with decoded values (`StartTag p id="foo"`); DOM outlines use `name=value` and double-quoted text; serializations double-quote attribute values (rule 9) and are fixed points — parsing them again and re-serializing yields the identical string. Rule 2 creates `head` with the body: creating `body` creates an empty `head` first when no `head` exists, so these body-only scenarios carry an explicit empty `<head></head>`.

| Scenario | Focus | Rules |
|---|---|---|
| unquoted-values-basic | two unquoted values, ending at whitespace and at `>` | 1, 2, 6, 9 |
| unquoted-value-abutting-gt-on-void | value directly before `>` on a void element | 1, 2, 3, 9 |
| unquoted-value-character-reference | `&amp;` decodes inside an unquoted value, re-escapes on output | 1, 2, 6, 9 |
| unquoted-value-before-self-closing-slash | whitespace before `/` leaves a self-closing slash (error) | 1, 2, 6, 8, 9 |
| slash-after-unquoted-value-is-absorbed | `/` glued to value text is part of the value | 1, 2, 3, 9 |

### unquoted-values-basic
Input (HTML):
```html
<!DOCTYPE html><p id=foo class=bar>x</p>
```
Expected token stream summary:
Doctype "html"
StartTag p id="foo" class="bar"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p id=foo class=bar
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p id="foo" class="bar">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — doctype first; html and body implied; `id=foo` ends at the space before `class`, `class=bar` ends at the `>`; each value serializes double-quoted.

### unquoted-value-abutting-gt-on-void
Input (HTML):
```html
<!DOCTYPE html><img src=logo.png alt=Logo>
```
Expected token stream summary:
Doctype "html"
StartTag img src="logo.png" alt="Logo"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      img src=logo.png alt=Logo
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><img src="logo.png" alt="Logo"></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 9 — `src=logo.png` ends at the space before `alt`; `alt=Logo` ends directly at `>`; img is void: no children, no closing tag.

### unquoted-value-character-reference
Input (HTML):
```html
<!DOCTYPE html><p title=A&amp;B>x</p>
```
Expected token stream summary:
Doctype "html"
StartTag p title="A&B"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p title=A&B
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="A&amp;B">x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6, 9 — attribute character references decode on input (`&amp;` becomes `&` in the token and DOM); serialization re-escapes the ampersand, so the fixed point re-parses to the same value.

### unquoted-value-before-self-closing-slash
Input (HTML):
```html
<!DOCTYPE html><div class=box />x</div>
```
Expected token stream summary:
Doctype "html"
StartTag div class="box" (self-closing flag set)
Character "x"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div class=box
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div class="box">x</div></body></html>
```
Expected parse errors: self-closing syntax on non-void element <div/> treated as a plain start tag
Rules applied: 1, 2, 6, 8, 9 — the value `box` ends at the whitespace before `/`, so the `/` sits in attribute-name position and sets the self-closing flag; rule 8 errors and processes a plain start tag, leaving one div holding "x".

### slash-after-unquoted-value-is-absorbed
Input (HTML):
```html
<!DOCTYPE html><img src=logo.png/>
```
Expected token stream summary:
Doctype "html"
StartTag img src="logo.png/"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      img src=logo.png/
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><img src="logo.png/"></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 9 — a `/` directly after value text is absorbed as the value's last character (`logo.png/`); no self-closing flag is set, so rule 8 does not apply; img is void.

Status: Design complete
