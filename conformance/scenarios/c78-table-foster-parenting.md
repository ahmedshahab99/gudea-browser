# C78 — Tree: foster parenting of misplaced table content

Conformance oracle for the "appropriate place for inserting a node" override.
In the table-family insertion modes, misplaced character data and start tags
are inserted **before the table** (in the table's parent) rather than inside
it. Whitespace-only character data stays in the table, and content inside a
cell or caption follows the ordinary in-body rules — it is not foster-parented.
Every Expected serialization is the fixed point: parsing it again and
serializing reproduces the identical string.

| Scenario | Exercises | Modes |
| --- | --- | --- |
| text-before-table | non-whitespace text directly in a table | in table, in table text |
| formatting-element-before-table | a misplaced `<b>` and its text | in table, in table text |
| whitespace-stays-in-table | whitespace-only text stays at the current node | in table, in table text |
| text-in-cell-is-not-fostered | text inside `<td>` stays in the cell | in cell |
| foster-parenting-inside-a-div | the table's parent is the insertion target | in table, in table text |

### text-before-table

Input (HTML):
```html
<!DOCTYPE html><table>stray</table>
```
Expected token stream summary:
Doctype html
StartTag table
Character "stray"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      "stray"
      table
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body>stray<table></table></body></html>
```
Expected parse errors: none
Rules applied: `in table` enters the transient `in table text` mode; the next token (`</table>`) flushes the non-whitespace run, which is foster-parented before the table; the empty table is then closed normally.

### formatting-element-before-table

Input (HTML):
```html
<!DOCTYPE html><table><b>bold</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag b
Character "bold"
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      b
        "bold"
      table
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b>bold</b><table></table></body></html>
```
Expected parse errors: none
Rules applied: the `in table` mode routes a formatting start tag through the in-body rules with foster parenting enabled, so `<b>` is inserted before the table; its text follows the ordinary in-body rule because the current node is now `<b>`; `</table>` implicitly closes the fostered element's stack entry but leaves the node before the table.

### whitespace-stays-in-table

Input (HTML):
```html
<!DOCTYPE html><table>  </table>
```
Expected token stream summary:
Doctype html
StartTag table
Character "  "
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      table
        "  "
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table>  </table></body></html>
```
Expected parse errors: none
Rules applied: the `in table text` flush keeps whitespace-only runs at the current node (the table); no foster parenting occurs.

### text-in-cell-is-not-fostered

Input (HTML):
```html
<!DOCTYPE html><table><tr><td>kept</table>
```
Expected token stream summary:
Doctype html
StartTag table
StartTag tr
StartTag td
Character "kept"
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
              "kept"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><table><tbody><tr><td>kept</td></tr></tbody></table></body></html>
```
Expected parse errors: none
Rules applied: `in cell` uses the ordinary in-body rules, so text stays inside the cell; the implied `tbody` is inserted by `in table`; `</table>` closes the cell, row, section and table.

### foster-parenting-inside-a-div

Input (HTML):
```html
<!DOCTYPE html><div><table>x</table></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag table
Character "x"
EndTag table
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        "x"
        table
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div>x<table></table></div></body></html>
```
Expected parse errors: none
Rules applied: the foster-parenting target is the table's parent (the `<div>`), and the text is inserted immediately before the table, preserving sibling order.

Status: Design complete
