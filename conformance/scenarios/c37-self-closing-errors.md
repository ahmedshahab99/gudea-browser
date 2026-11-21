# C37 — Tree: self-closing slash on non-void elements

Scope: rule 8 — a `/>` on a non-void HTML element is a parse error and the tag is
processed as a plain start tag: the element opens, keeps its attributes, and takes
following content until a real or implied end tag closes it. Void elements (rule 3)
are unaffected and are out of scope here. Every Expected serialization below is a
fixed point: parsing that string again yields the identical tree and string. The
implied `html`, empty `head` and `body` containers are written explicitly in every
serialization (rule 2: creating `body` creates an empty `head` first).

| Scenario | What it pins down |
|---|---|
| div-self-close-attribute | error fires; attributes kept; attribute name lowercased |
| p-self-close-block-follows | "self-closed" p still holds its text; a block start tag closes it |
| script-self-close-rawtext | slash neither closes script nor terminates RAWTEXT |
| table-self-close-row-structure | slash does not close table; implied `tbody` wraps the row |
| li-self-close-implied-end-tag | slash does not make li empty; a later li start closes the first |

### div-self-close-attribute
Input (HTML):
```html
<!DOCTYPE html><div ID="a"/>x</div>
```
Expected token stream summary:
Doctype html
StartTag div id=a (self-closing)
Character "x"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div id=a
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div id="a">x</div></body></html>
```
Expected parse errors: self-closing slash on non-void element (div)
Rules applied: 1, 2, 6, 7, 8, 9

### p-self-close-block-follows
Input (HTML):
```html
<!DOCTYPE html><p/>a<div>b</div>
```
Expected token stream summary:
Doctype html
StartTag p (self-closing)
Character "a"
StartTag div
Character "b"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "a"
      div
        "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>a</p><div>b</div></body></html>
```
Expected parse errors: self-closing slash on non-void element (p)
Rules applied: 1, 2, 5, 6, 8, 9

### script-self-close-rawtext
Input (HTML):
```html
<!DOCTYPE html><script/>a &amp; b</script>
```
Expected token stream summary:
Doctype html
StartTag script (self-closing)
Character "a &amp; b"
EndTag script
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "a &amp; b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>a &amp; b</script></body></html>
```
Expected parse errors: self-closing slash on non-void element (script)
Rules applied: 1, 2, 4, 6, 8, 9

### table-self-close-row-structure
Input (HTML):
```html
<!DOCTYPE html><table/><tr><td>x</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table (self-closing)
StartTag tr
StartTag td
Character "x"
EndTag td
EndTag tr
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        tbody
          tr
            td
              "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>
```
Expected parse errors: self-closing slash on non-void element (table)
Rules applied: 1, 2, 6, 8, 9 — the slash on `<table/>` is a parse error (rule 8) but the table opens normally; the following `<tr>` is a bare row, so the `in table` insertion mode inserts an implied `tbody` around it, and `td` attaches to that row. The serialization writes the implied `tbody` explicitly.

### li-self-close-implied-end-tag
Input (HTML):
```html
<!DOCTYPE html><ul><li/>a<li>b</li></ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li (self-closing)
Character "a"
StartTag li
Character "b"
EndTag li
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li
          "a"
        li
          "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>a</li><li>b</li></ul></body></html>
```
Expected parse errors: self-closing slash on non-void element (li)
Rules applied: 1, 2, 5, 6, 8, 9

Status: Planned
