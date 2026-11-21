# C30 — Tree: `tr` and `td` nesting as written

Conformance oracle for rule 8's "no implicit `tbody`": `tr` attaches directly to `table` and `td`/`th` directly to `tr`, exactly as the tokens spell them, plus the rule-5/6 end-tag semantics that close rows and cells. Inputs contain no whitespace, so no incidental text nodes appear; per the C21 convention, creating `body` implies an empty `head` first. Every Expected serialization is the fixed point: parsing it again and serializing reproduces the identical string.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| table-tr-td-no-implicit-tbody | `table > tr > td` with no `tbody` layer | 1, 2, 8, 9 |
| td-th-implied-end-tags-per-row | several cells per row, several rows per table | 2, 5, 6, 8, 9 |
| nested-table-inside-td | row/cell nesting written again at a deeper depth | 1, 2, 8, 9 |
| tr-self-closing-and-stray-row-end-tag | `/` on `tr` is an error; stray `</tr>` is dropped | 1, 2, 6, 8, 9 |
| cell-end-tag-truncates-open-inline | `</td>` truncates the stack through open inline tags | 1, 2, 6, 8, 9 |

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
        tr
          td
            "one"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tr><td>one</td></tr></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (implied `html`, empty `head`, `body`), 8 (`tr` attaches to `table` and `td` to `tr` as written — no `tbody` is invented), 9 (single text child serializes inline)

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
<!DOCTYPE html><html><head></head><body><table><tr><td>1</td><td>2</td></tr><tr><th>h</th><td>3</td></tr></table></body></html>
```
Expected parse errors: none
Rules applied: 2, 5 (each `td`/`th` start tag closes the open `td` or `th` before inserting the new cell; both rows are siblings under `table`), 6 (`</tr>` closes the nearest open `tr` by truncating the stack through the still-open cell), 8 (still no `tbody`), 9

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
        tr
          td
            table
              tr
                td
                  "inner"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tr><td><table><tr><td>inner</td></tr></table></td></tr></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 8 (the inner `table > tr > td` chain nests as written inside the outer cell; no `tbody` at either depth), 9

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
        tr
          td
            "a"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tr><td>a</td></tr></table></body></html>
```
Expected parse errors: two: self-closing slash on non-void element `tr` (processed as a plain start tag, rule 8); stray end tag `</tr>` with no matching open element (dropped, rule 6, and it inserts no empty `tr`)
Rules applied: 1, 2, 6 (the first `</tr>` closes the row opened by `<tr/>`; the second `</tr>` finds no open `tr` and is dropped), 8 (`<tr/>` is a plain `tr` start tag, so the `td` still attaches under it as written), 9 (the fixed point is the canonical form, which re-parses with no errors)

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
<!DOCTYPE html><html><head></head><body><table><tr><td><b><i>x</i></b></td><td>y</td></tr></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 6 (`</td>` closes the nearest open `td` by truncating the stack through `i` and `b`, so both inline elements are closed implicitly and the second `td` is a sibling of the first), 8 (cells attach to `tr` as written; no `tbody`), 9 (the inline pair serializes with explicit end tags in nesting order)

Status: Design complete
