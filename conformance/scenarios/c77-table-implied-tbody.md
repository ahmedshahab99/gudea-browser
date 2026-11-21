# C77 — Tree: table-family insertion modes with implied `tbody`

This file supersedes the "no implicit `tbody`" expectations recorded in c04,
c30 and c37: a bare `<tr>`/`<td>`/`<th>` now gets an implied `tbody` (and a bare
cell gets an implied `tr`) exactly as the WHATWG algorithm and real browsers
do. Those earlier files need their table oracle blocks updated accordingly.

Conformance oracle for the table-family insertion modes (`in table`, `in table
text`, `in caption`, `in column group`, `in table body`, `in row`, `in cell`). A
`<tr>`, `<td>` or `<th>` written directly inside `<table>` now gets an implied
`tbody` (and an implied `tr` for a bare cell), as in the WHATWG algorithm and
real browsers. Explicit sections, captions and column groups remain direct
children of the table and are closed by the following structural token. Every
Expected serialization is the fixed point: parsing it again and serializing
reproduces the identical string.

| Scenario | Exercises | Modes |
| --- | --- | --- |
| implied-tbody-and-cell-nesting | two rows, several cells, implied closes | in table, in table body, in row, in cell |
| bare-cell-implies-tbody-and-row | `<td>` directly under `<table>` | in table, in table body, in row, in cell |
| explicit-sections-keep-their-own-children | `thead` and `tbody` written explicitly | in table body, in row, in cell |
| caption-and-colgroup-before-the-implied-tbody | caption and colgroup, then a bare row | in caption, in column group, in table |

### implied-tbody-and-cell-nesting

Input (HTML):
```html
<!DOCTYPE html><table><tr><td>one<td>two<tr><th>h<th>i</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
Character "one"
StartTag td
Character "two"
StartTag tr
StartTag th
Character "h"
StartTag th
Character "i"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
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
              "one"
            td
              "two"
          tr
            th
              "h"
            th
              "i"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>one</td><td>two</td></tr><tr><th>h</th><th>i</th></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: implied `html`/empty `head`/`body`; the `in table` mode inserts an implied `tbody` for the first `<tr>`; a second `<td>` closes the first cell; a second `<tr>` closes the first row; both rows are children of the single implied `tbody`.

### bare-cell-implies-tbody-and-row

Input (HTML):
```html
<!DOCTYPE html><table><td>x</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag td
Character "x"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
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
Expected parse errors: none
Rules applied: `in table` sees `<td>` and inserts an implied `tbody`; `in table body` inserts an implied `tr`; `in row` inserts the `td`; `</table>` implicitly closes the row, section and cell.

### explicit-sections-keep-their-own-children

Input (HTML):
```html
<!DOCTYPE html><table><thead><tr><th>h<tbody><tr><td>b</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag thead
StartTag tr
StartTag th
Character "h"
StartTag tbody
StartTag tr
StartTag td
Character "b"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        thead
          tr
            th
              "h"
        tbody
          tr
            td
              "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><thead><tr><th>h</th></tr></thead><tbody><tr><td>b</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: an explicit `thead` enters `in table body`; a following `tbody` start tag closes the open section before inserting the new one; no extra implied `tbody` is added because the sections were written explicitly.

### caption-and-colgroup-before-the-implied-tbody

Input (HTML):
```html
<!DOCTYPE html><table><caption>c<colgroup><col><tr><td>x</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag caption
Character "c"
StartTag colgroup
StartTag col
StartTag tr
StartTag td
Character "x"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        caption
          "c"
        colgroup
          col
        tbody
          tr
            td
              "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><caption>c</caption><colgroup><col></colgroup><tbody><tr><td>x</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: `in caption` closes the caption on `<colgroup>`; `in column group` inserts the void `<col>` and leaves on `<tr>`; `in table` then inserts the implied `tbody`; `<col>` has no children and serializes as a void element.

Status: Design complete
