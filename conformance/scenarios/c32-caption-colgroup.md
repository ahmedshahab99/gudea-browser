# C32 — Tree: `caption` and `colgroup` closes

Conformance oracle for rule 5's `caption`/`colgroup` clause: the two close one another, and both are closed by row (`tr`) and section (`thead`, `tbody`, `tfoot`) tags. Inputs contain no whitespace, so no incidental text nodes appear; per the C21 convention, creating `body` implies an empty `head` first. Every Expected serialization is the fixed point: parsing it again and serializing reproduces the identical string. Implied end tags are not parse errors, so every scenario below expects `none`.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| caption-start-tag-closes-colgroup | `caption` start tag closes the open `colgroup` | 1, 2, 3, 5, 8, 9 |
| colgroup-start-tag-closes-caption | `colgroup` start tag closes the open `caption` | 1, 2, 3, 5, 6, 8, 9 |
| tr-start-tag-closes-colgroup | row tag `tr` closes the open `colgroup`, then gets an implied `tbody` | 1, 2, 3, 5, 6, 9 |
| section-tags-close-caption-and-colgroup | `thead` closes `caption`, `tbody` closes `colgroup` | 1, 2, 3, 5, 6, 8, 9 |

### caption-start-tag-closes-colgroup

Input (HTML):
```html
<!DOCTYPE html><table><colgroup><col><caption>cap</caption></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag colgroup
StartTag col
StartTag caption
Character "cap"
EndTag caption
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        colgroup
          col
        caption
          "cap"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><colgroup><col></colgroup><caption>cap</caption></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3 (`col` is void, so `colgroup` holds one child and never nested content), 5 (the `caption` start tag closes the open `colgroup`, making `caption` the next child of `table`; the implied close is not a parse error), 8 (`colgroup` and `caption` attach to `table` as written — no `tbody` is invented), 9 (single text child serializes inline; `col` gets no closing tag)

### colgroup-start-tag-closes-caption

Input (HTML):
```html
<!DOCTYPE html><table><caption>cap<colgroup><col></colgroup></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag caption
Character "cap"
StartTag colgroup
StartTag col
EndTag colgroup
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        caption
          "cap"
        colgroup
          col
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><caption>cap</caption><colgroup><col></colgroup></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 5 (the `colgroup` start tag closes the open `caption` even though no `</caption>` was written, so `colgroup` becomes its sibling under `table`), 6 (`</colgroup>` and `</table>` each close their nearest matching open element), 8 (no `tbody` is invented), 9 (the re-parsed fixed point uses an explicit `</caption>`, which yields the identical tree)

### tr-start-tag-closes-colgroup

Input (HTML):
```html
<!DOCTYPE html><table><colgroup><col><tr><td>a</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag colgroup
StartTag col
StartTag tr
StartTag td
Character "a"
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
        colgroup
          col
        tbody
          tr
            td
              "a"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><colgroup><col></colgroup><tbody><tr><td>a</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 5 (`tr` is a row tag, so its start tag closes the open `colgroup`; `td` closes only `td`/`th`, none open here), 6 (`</td>`, `</tr>`, `</table>` close their nearest matching open elements), 9; after `colgroup` is closed, the `in table` mode inserts an implied `tbody` for the bare `<tr>`, so the row and its cell are nested under it rather than being direct children of `table`.

### section-tags-close-caption-and-colgroup

Input (HTML):
```html
<!DOCTYPE html><table><caption>c<thead><tr><th>h</th></tr></thead><colgroup><col><tbody><tr><td>d</td></tr></tbody></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag caption
Character "c"
StartTag thead
StartTag tr
StartTag th
Character "h"
EndTag th
EndTag tr
EndTag thead
StartTag colgroup
StartTag col
StartTag tbody
StartTag tr
StartTag td
Character "d"
EndTag td
EndTag tr
EndTag tbody
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        caption
          "c"
        thead
          tr
            th
              "h"
        colgroup
          col
        tbody
          tr
            td
              "d"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><caption>c</caption><thead><tr><th>h</th></tr></thead><colgroup><col></colgroup><tbody><tr><td>d</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 5 (the `thead` start tag is a section tag and closes the open `caption`; the `tbody` start tag closes the open `colgroup`; section tags also close one another, but no section is open when `tbody` starts), 6 (`</thead>`, `</tbody>`, `</table>` close their nearest matching open elements), 8 (rows and cells nest as written, and the `tbody` here is written rather than invented), 9 (the fixed point writes `</caption>` explicitly and reproduces the identical tree)

Status: Design complete
