# C31 — Tree: `thead`, `tbody` and `tfoot` mutual closes

Conformance oracle for the rule-5 implied end tags among table section tags: a `thead`, `tbody` or `tfoot` start tag closes whichever of the three is currently open — including one of its own name — before inserting the new section, and a section tag also closes an open `caption` or `colgroup`. Closing follows the rule-6 truncation model, so a still-open `tr`, `td`, `th` or inline element inside the closed section ends implicitly and stays nested there. Implied closes are not parse errors. Conventions (as in C21/C29/C30): creating `body` implies an empty `head` first; inputs contain no whitespace, so no incidental text nodes appear; serializations carry explicit end tags on one line and are fixed points — re-parsing and re-serializing yields the identical string.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| thead-closed-by-tbody-start-tag | `tbody` start closes the open `thead` | 1, 2, 5, 6, 8, 9 |
| tbody-closed-by-tfoot-through-open-cell | `tfoot` start closes the open `tbody`, truncating through the open cell | 1, 2, 5, 6, 8, 9 |
| three-section-cycle-restarts-thead | `tbody` closes `thead`, `tfoot` closes `tbody`, `thead` closes `tfoot` | 1, 2, 5, 6, 8, 9 |
| explicit-section-end-tags-and-stray-thead-end-tag | explicit `</thead>`/`</tbody>` close their sections; a second `</thead>` is dropped | 1, 2, 5, 6, 8, 9 |
| thead-closes-caption-and-colgroup-before-tbody | section tag closes `caption`/`colgroup`, then the mutual close continues | 1, 2, 3, 5, 6, 8, 9 |

### thead-closed-by-tbody-start-tag
Input (HTML):
```html
<!DOCTYPE html><table><thead><tr><th>A</th></tr><tbody><tr><td>B</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag thead
StartTag tr
StartTag th
Character "A"
EndTag th
EndTag tr
StartTag tbody
StartTag tr
StartTag td
Character "B"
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
        thead
          tr
            th
              "A"
        tbody
          tr
            td
              "B"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><thead><tr><th>A</th></tr></thead><tbody><tr><td>B</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (implied `html`, empty `head`, `body`), 5 (the `tbody` start tag closes the open `thead` before inserting the new section, so `thead` and `tbody` are siblings under `table`), 6 (the `</table>` truncation closes the still-open `tbody` and its row), 8 (rows attach to their section as written — no `tbody` is invented around the `thead` row), 9 (each cell has a single text child and serializes inline)

### tbody-closed-by-tfoot-through-open-cell
Input (HTML):
```html
<!DOCTYPE html><table><tbody><tr><td>B<tfoot><tr><td>F</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tbody
StartTag tr
StartTag td
Character "B"
StartTag tfoot
StartTag tr
StartTag td
Character "F"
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
              "B"
        tfoot
          tr
            td
              "F"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>B</td></tr></tbody><tfoot><tr><td>F</td></tr></tfoot></table></body></html>
```
Expected parse errors: none (implied closes are not parse errors)
Rules applied: 1, 2, 5 (the `tfoot` start tag closes the open `tbody`; per the rule-6 truncation model the still-open `td` and `tr` above it close implicitly and stay nested inside `tbody`), 6 (the `</table>` truncation closes the open `tfoot` and its row), 8 (the second row attaches to `tfoot` as written), 9

### three-section-cycle-restarts-thead
Input (HTML):
```html
<!DOCTYPE html><table><thead><tr><th>H</th></tr><tbody><tr><td>B</td></tr><tfoot><tr><td>F</td></tr><thead><tr><th>H2</th></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag thead
StartTag tr
StartTag th
Character "H"
EndTag th
EndTag tr
StartTag tbody
StartTag tr
StartTag td
Character "B"
EndTag td
EndTag tr
StartTag tfoot
StartTag tr
StartTag td
Character "F"
EndTag td
EndTag tr
StartTag thead
StartTag tr
StartTag th
Character "H2"
EndTag th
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
        thead
          tr
            th
              "H"
        tbody
          tr
            td
              "B"
        tfoot
          tr
            td
              "F"
        thead
          tr
            th
              "H2"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><thead><tr><th>H</th></tr></thead><tbody><tr><td>B</td></tr></tbody><tfoot><tr><td>F</td></tr></tfoot><thead><tr><th>H2</th></tr></thead></table></body></html>
```
Expected parse errors: none (the second `thead` start tag is a section restart, not a rule-7 repeated-container error — rule 7 covers only `html`, `head` and `body`)
Rules applied: 1, 2, 5 (each section start tag closes the previously open one: `tbody` closes `thead`, `tfoot` closes `tbody`, and the restart `thead` closes `tfoot`), 6 (the `</table>` truncation closes the second `thead` and its row), 8, 9

### explicit-section-end-tags-and-stray-thead-end-tag
Input (HTML):
```html
<!DOCTYPE html><table><thead><tr><th>H</th></tr></thead><tbody><tr><td>B</td></tr></tbody></thead></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag thead
StartTag tr
StartTag th
Character "H"
EndTag th
EndTag tr
EndTag thead
StartTag tbody
StartTag tr
StartTag td
Character "B"
EndTag td
EndTag tr
EndTag tbody
EndTag thead
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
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
              "H"
        tbody
          tr
            td
              "B"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><thead><tr><th>H</th></tr></thead><tbody><tr><td>B</td></tr></tbody></table></body></html>
```
Expected parse errors: one: stray end tag `</thead>` with no matching open `thead` (dropped, rule 6; it inserts no empty `thead`)
Rules applied: 1, 2, 5 (with no section open when `tbody` arrives there is nothing to close, so it is simply inserted), 6 (`</thead>` and `</tbody>` close their matching sections by truncation; the second `</thead>` matches no open element and is dropped), 9 (the fixed point is the canonical form, which re-parses with no errors)

### thead-closes-caption-and-colgroup-before-tbody
Input (HTML):
```html
<!DOCTYPE html><table><caption>C<colgroup><col><thead><tr><th>H</th></tr><tbody><tr><td>B</td></tr></table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag caption
Character "C"
StartTag colgroup
StartTag col
StartTag thead
StartTag tr
StartTag th
Character "H"
EndTag th
EndTag tr
StartTag tbody
StartTag tr
StartTag td
Character "B"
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
        caption
          "C"
        colgroup
          col
        thead
          tr
            th
              "H"
        tbody
          tr
            td
              "B"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><caption>C</caption><colgroup><col></colgroup><thead><tr><th>H</th></tr></thead><tbody><tr><td>B</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3 (`col` is void and takes no children), 5 (`colgroup` closes the open `caption`; the `thead` start tag closes the open `colgroup`, since `caption` and `colgroup` are closed by section tags, and then `tbody` closes `thead` — the mutual close is unaffected by the preceding caption/colgroup tokens), 6 (the `</table>` truncation closes the open `tbody` and its row), 9

Status: Design complete
