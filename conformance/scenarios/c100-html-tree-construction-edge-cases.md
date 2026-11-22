# C100 — HTML contract: tree-construction edge cases from the spec

Scenario kind: tree-construction

Oracle: the real `gudea_html::parse` → `gudea_dom::Document`. `dom-serialize`
checks the canonical fixed point (WHATWG HTML fragment serialization); `dom-tree`
checks the element tree in preorder as `depth:tag` pairs starting at depth 1 for
`<html>` (the `#document` node itself is not an element). Every row calls the
real parser; a wrong expected value is a hard failure.

Table notation: `name :: <mode> :: HTML :: <expected digest>`.

| Section | Tree rule |
|---|---|
| implied-end-tags | a block start tag closes an open `p`; a repeated `p` closes the first |
| tables | implied `tbody`; misplaced text is foster-parented before the table |

### implied-end-tags
Expected result table:
```text
# name :: mode :: input :: expected
block-closes-p :: dom-serialize :: <!DOCTYPE html><p>one<div>two</div> :: <!DOCTYPE html><html><head></head><body><p>one</p><div>two</div></body></html>
repeated-p-closes-p :: dom-serialize :: <!DOCTYPE html><p>one<p>two :: <!DOCTYPE html><html><head></head><body><p>one</p><p>two</p></body></html>
block-closes-p-tree :: dom-tree :: <!DOCTYPE html><p>one<div>two</div> :: 1:html;2:head;2:body;3:p;3:div
repeated-p-tree :: dom-tree :: <!DOCTYPE html><p>one<p>two :: 1:html;2:head;2:body;3:p;3:p
```
Oracle: the "has an element in button scope" / special-element rules close an
open `p` before starting `div` or a second `p`, so the two paragraphs are
siblings rather than nested and the serialization is a fixed point.
Status: Design complete — machine verified against gudea-html + gudea-dom

### tables
Expected result table:
```text
# name :: mode :: input :: expected
implied-tbody :: dom-serialize :: <!DOCTYPE html><table><tr><td>one<td>two<tr><th>h<th>i</table> :: <!DOCTYPE html><html><head></head><body><table><tbody><tr><td>one</td><td>two</td></tr><tr><th>h</th><th>i</th></tr></tbody></table></body></html>
implied-tbody-tree :: dom-tree :: <!DOCTYPE html><table><tr><td>x</td></tr></table> :: 1:html;2:head;2:body;3:table;4:tbody;5:tr;6:td
fostered-text :: dom-serialize :: <!DOCTYPE html><table>stray</table> :: <!DOCTYPE html><html><head></head><body>stray<table></table></body></html>
fostered-formatting :: dom-serialize :: <!DOCTYPE html><table><b>bold</table> :: <!DOCTYPE html><html><head></head><body><b>bold</b><table></table></body></html>
fostered-text-tree :: dom-tree :: <!DOCTYPE html><table>stray</table> :: 1:html;2:head;2:body;3:table
```
Oracle: a `<tr>` directly inside `<table>` gets an implied `tbody`, and a cell
gets an implied `tr`. Non-whitespace character data and formatting elements in
`in table` insertion mode are inserted before the table (foster parenting),
which the `dom-tree` digest shows as a `table` sibling under `body` with no
element child.
Status: Design complete — machine verified against gudea-html + gudea-dom
