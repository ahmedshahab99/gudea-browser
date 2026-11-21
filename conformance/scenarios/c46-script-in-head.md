# Tree: style and script handling in head — conformance scenarios

Scope: tree construction for `style` and `script` around the head boundary under the parser subset. All expectations follow the subset rules literally. Rule 2's head-only list is `title base link meta style head`; `script` is **not** in that list, so a script token reached while body is not open creates body and is inserted there, whereas `style` enters head only while body is not open. RAWTEXT content (Rule 4) is never entity-decoded and is serialized verbatim (Rule 9); this is what makes the expected serializations fixed points. Token stream notation: one token per line — `Doctype name`, `StartTag name`, `Character "data"`, `EndTag name`.

| Scenario | Focus | Rules |
|---|---|---|
| style-rawtext-in-head | style in head, RAWTEXT verbatim round trip | 1, 2, 4, 9 |
| style-rawtext-terminator | terminator matching, case folding, self-closing slash, attribute casing | 2, 4, 7, 8, 9 |
| style-placement-head-vs-body | whitespace text to html; style moves to body once body is open | 2, 4, 9 |
| script-rawtext-in-body | script RAWTEXT with `</p>` and `&amp;` | 1, 2, 4, 9 |
| script-head-context-opens-body | script in head context creates body (head stays empty) | 1, 2, 4, 9 |

### style-rawtext-in-head
Input (HTML):
```html
<!DOCTYPE html><html><head><style>p>b{color:red}/*a&b*/</style></head><body><p>x</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag style
Character "p>b{color:red}/*a&b*/"
EndTag style
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      style
        "p>b{color:red}/*a&b*/"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style>p>b{color:red}/*a&b*/</style></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — doctype becomes the first document child; `style` is head-only while body is not open; its content is RAWTEXT, so `>` and `&` survive verbatim in both the DOM text node and the serialization; `p`'s single text child stays inline.

### style-rawtext-terminator
Input (HTML):
```html
<!DOCTYPE html><head><style TYPE="text/css"/>/* </stylex> &amp; */</STYLE ></head><body></body></html>
```
Expected token stream summary:
Doctype html
StartTag head
StartTag style
Character "/* </stylex> &amp; */"
EndTag style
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
      style type=text/css
        "/* </stylex> &amp; */"
    body
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><style type="text/css">/* </stylex> &amp; */</style></head><body></body></html>
```
Expected parse errors: self-closing slash on non-void element style
Rules applied: 2, 4, 7, 8, 9 — `html` and `head` are implied by the head-only `style`; the slash in `<style ... />` is an error and the tag is a plain start tag; `</stylex>` is not the matching end tag so it stays in the RAWTEXT, while `</STYLE >` matches case-insensitively followed by whitespace; the attribute name is lowercased to `type`, and the end tag name is lowercased to `style`; RAWTEXT children serialize verbatim.

### style-placement-head-vs-body
Input (HTML):
```html
<!DOCTYPE html> <style>a{color:red}</style>text<style>b{color:blue}</style>
```
Expected token stream summary:
Doctype html
Character " "
StartTag style
Character "a{color:red}"
EndTag style
Character "text"
StartTag style
Character "b{color:blue}"
EndTag style
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    " "
    head
      style
        "a{color:red}"
    body
      "text"
      style
        "b{color:blue}"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html> <head><style>a{color:red}</style></head><body>text<style>b{color:blue}</style></body></html>
```
Expected parse errors: none
Rules applied: 2, 4, 9 — the whitespace-only text before body exists attaches to `html` (hence the space between `<html>` and `<head>` in the serialization); the first `style` is head-only while body is not open; the non-whitespace text creates body; the second `style` then goes to body; both contents are RAWTEXT and serialize verbatim.

### script-rawtext-in-body
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>x('</p>&amp;')</script></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "x('</p>&amp;')"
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
        "x('</p>&amp;')"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>x('</p>&amp;')</script></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — body is explicitly open, so the script attaches to body; `</p>` is not the matching end tag and `&amp;` is not decoded because the content is RAWTEXT; the input is already in serialization form, so it is its own fixed point.

### script-head-context-opens-body
Input (HTML):
```html
<!DOCTYPE html><head><script>x('</p>&amp;')</script>
```
Expected token stream summary:
Doctype html
StartTag head
StartTag script
Character "x('</p>&amp;')"
EndTag script
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "x('</p>&amp;')"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>x('</p>&amp;')</script></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4, 9 — `head` is created by the explicit head-only `head` start tag; `script` is absent from Rule 2's head-only list, so it is a body-level element: body is created, head is closed implicitly and stays empty, and the script is inserted into body; the content is RAWTEXT (`</p>` does not terminate it, `&amp;` stays literal); the resulting serialization is the input of scenario script-rawtext-in-body, and re-parsing it yields the identical serialization.

Status: Design complete
