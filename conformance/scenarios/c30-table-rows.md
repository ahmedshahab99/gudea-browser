# C30 — Tree: `tr` and `td` nesting with implied `tbody`

Conformance oracle for the table-family insertion modes: a bare `<tr>` (or `<td>`/`<th>`) written directly inside `<table>` gets an implied `tbody` (and an implied `tr` for a bare cell), exactly as the WHATWG tree-construction algorithm and real browsers do. `td`/`th` still nest under their row, plus the rule-5/6 end-tag semantics that close rows and cells. Inputs contain no whitespace, so no incidental text nodes appear; per the C21 convention, creating `body` implies an empty `head` first. Every Expected serialization is the fixed point: parsing it again and serializing reproduces the identical string.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| table-tr-td-no-implicit-tbody | `table > tbody > tr > td` with an implied `tbody` | 1, 2, 9 |
| td-th-implied-end-tags-per-row | several cells per row, several rows sharing one implied `tbody` | 2, 5, 6, 9 |
| nested-table-inside-td | row/cell nesting written again at a deeper depth; each table gets an implied `tbody` | 1, 2, 9 |
| tr-self-closing-and-stray-row-end-tag | `/` on `tr` is an error; stray `</tr>` is dropped | 1, 2, 6, 8, 9 |
| cell-end-tag-truncates-open-inline | `</td>` truncates the stack through open inline tags | 1, 2, 6, 9 |

### table-tr-td-no-implicit-tbody

Input (HTML):
```html
<!DOCTYPE html><table><tr><td>one</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
Character "one"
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
              "one"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>one</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (implied `html`, empty `head`, `body`), 9 (single text child serializes inline); the `in table` insertion mode inserts an implied `tbody` for the bare `<tr>` and `td` attaches to that row, as required by the WHATWG algorithm. The serialization writes the implied `tbody` explicitly.

### td-th-implied-end-tags-per-row

Input (HTML):
```html
<!DOCTYPE html><table><tr><td>1<td>2</tr><tr><th>h<td>3</tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
Character "1"
StartTag td
Character "2"
EndTag tr
StartTag tr
StartTag th
Character "h"
StartTag td
Character "3"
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
              "1"
            td
              "2"
          tr
            th
              "h"
            td
              "3"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>1</td><td>2</td></tr><tr><th>h</th><td>3</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 2, 5 (each `td`/`th` start tag closes the open `td` or `th` before inserting the new cell), 6 (`</tr>` closes the nearest open `tr` by truncating the stack through the still-open cell), 9; the `in table` mode inserts a single implied `tbody` on the first `<tr>`, and both rows are siblings under it.

### nested-table-inside-td

Input (HTML):
```html
<!DOCTYPE html><table><tr><td><table><tr><td>inner</td></tr></table></td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
StartTag table
StartTag tr
StartTag td
Character "inner"
EndTag td
EndTag tr
EndTag table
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
              table
                tbody
                  tr
                    td
                      "inner"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td><table><tbody><tr><td>inner</td></tr></tbody></table></td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 9; the inner `table > tr > td` chain nests as written inside the outer cell, and each table independently gets its own implied `tbody` from the `in table` insertion mode.

### tr-self-closing-and-stray-row-end-tag

Input (HTML):
```html
<!DOCTYPE html><table><tr/><td>a</td></tr></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
Character "a"
EndTag td
EndTag tr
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
              "a"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>a</td></tr></tbody></table></body></html>
```
Expected parse errors: two: self-closing slash on non-void element `tr` (processed as a plain start tag, rule 8); stray end tag `</tr>` with no matching open element (dropped, rule 6, and it inserts no empty `tr`)
Rules applied: 1, 2, 6 (the first `</tr>` closes the row opened by `<tr/>`; the second `</tr>` finds no open `tr` and is dropped), 8 (`<tr/>` is a plain `tr` start tag, so the `td` still attaches under it), 9 (the fixed point is the canonical form, which re-parses with no errors). The `in table` mode still inserts the implied `tbody` around the row; the self-closing flag does not suppress it.

### cell-end-tag-truncates-open-inline

Input (HTML):
```html
<!DOCTYPE html><table><tr><td><b><i>x</td><td>y</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
StartTag b
StartTag i
Character "x"
EndTag td
StartTag td
Character "y"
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
              b
                i
                  "x"
            td
              "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td><b><i>x</i></b></td><td>y</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6 (`</td>` closes the nearest open `td` by truncating the stack through `i` and `b`, so both inline elements are closed implicitly and the second `td` is a sibling of the first), 9 (the inline pair serializes with explicit end tags in nesting order); the implied `tbody` from the `in table` mode wraps the row and its cells.

Status: Design complete
