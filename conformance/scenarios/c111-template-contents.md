# C111 — HTML contract: template contents

Scenario kind: tree-construction

Oracle: the real `gudea_html::parse` → `gudea_dom::Document`. `dom-serialize`
checks the canonical fixed point (WHATWG HTML fragment serialization);
`dom-tree` checks the element tree in preorder as `depth:tag` pairs starting
at depth 1 for `<html>` (the `#document` node itself is not an element).
Every row calls the real parser; a wrong expected value is a hard failure.

Table notation: `name :: <mode> :: HTML :: <expected digest>`.

| Section | Tree rule |
|---|---|
| contents | a template's children live in its template contents fragment, not in the element; the element serializes them as its content |
| tables | a template opened inside a table is foster-parented before it while its contents keep table insertion modes |

### contents
Expected result table:
```text
# name :: mode :: input :: expected
template-serializes-contents :: dom-serialize :: <!DOCTYPE html><body><template><p>a</p><b>c</b></template></body> :: <!DOCTYPE html><html><head></head><body><template><p>a</p><b>c</b></template></body></html>
template-is-a-tree-leaf :: dom-tree :: <!DOCTYPE html><body><template><p>a</p></template></body> :: 1:html;2:head;2:body;3:template
nested-template :: dom-serialize :: <!DOCTYPE html><body><template><template><i>x</i></template></template></body> :: <!DOCTYPE html><html><head></head><body><template><template><i>x</i></template></template></body></html>
empty-template :: dom-serialize :: <!DOCTYPE html><body><template></template></body> :: <!DOCTYPE html><html><head></head><body><template></template></body></html>
```
Oracle: a `<template>` start tag inserts the element and routes subsequent
content into a separate document-fragment container owned by the element
(the `HTMLTemplateElement.content` model). The element itself therefore has
no children: the `dom-tree` digest shows it as a leaf, while `dom-serialize`
serializes the contents as the element's content.
Status: Design complete

### tables
Expected result table:
```text
# name :: mode :: input :: expected
template-in-table-fostered :: dom-tree :: <!DOCTYPE html><body><table><template></template></table></body> :: 1:html;2:head;2:body;3:template;3:table
template-row-in-contents :: dom-serialize :: <!DOCTYPE html><body><table><template><tr><td>x</td></tr></template></table></body> :: <!DOCTYPE html><html><head></head><body><template><tr><td>x</td></tr></template><table></table></body></html>
```
Oracle: in the table modes a template start tag is processed by the "in
head" rule, which foster-parents it before the table (the element becomes a
table sibling while staying on the open stack). Structural tags inside the
template switch its insertion mode to the matching table mode, so the row
and cell are built inside the template contents rather than being
foster-parented.
Status: Design complete
