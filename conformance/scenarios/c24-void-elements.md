# C24 — Tree construction: void elements

Conformance oracle for the parser subset's void-element handling (rule 3) and its
interactions with implied structure, end-tag handling, self-closing syntax, and
serialization. Inputs contain no whitespace, so no incidental text nodes appear;
each input begins with one head-only element so the implied `head` node exists in
every expected tree. Every expected serialization is the fixed point of
parse∘serialize under the subset rules.

| Scenario | Exercises | Rules |
| --- | --- | --- |
| void-elements-complete-set | all thirteen void elements; head vs body placement | 2, 3, 9 |
| void-elements-never-have-children | content after a void element is a sibling | 2, 3, 6, 9 |
| br-end-tag-reparsed-as-start-tag | `</br>` becomes `<br>` plus one error | 3, 9 |
| self-closing-slash-void-vs-nonvoid | `/` on void is inert; on non-void it errors | 3, 8, 9 |
| stray-end-tags-for-void-elements | `</img>`, `</hr>` are stray and dropped | 3, 6, 9 |

### void-elements-complete-set

Input (HTML):
```html
<!DOCTYPE html><base href=x><link rel=stylesheet><meta charset=utf-8><area><br><col><embed><hr><img src=x><input><param><source><track><wbr>
```
Expected token stream summary:
Doctype html
StartTag base
StartTag link
StartTag meta
StartTag area
StartTag br
StartTag col
StartTag embed
StartTag hr
StartTag img
StartTag input
StartTag param
StartTag source
StartTag track
StartTag wbr
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      base href=x
      link rel=stylesheet
      meta charset=utf-8
    body
      area
      br
      col
      embed
      hr
      img src=x
      input
      param
      source
      track
      wbr
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><base href="x"><link rel="stylesheet"><meta charset="utf-8"></head><body><area><br><col><embed><hr><img src="x"><input><param><source><track><wbr></body></html>
```
Expected parse errors: none
Rules applied: 2 (base, link, meta enter head because body is not open; the rest create body), 3 (all thirteen void elements, never children), 9 (void elements serialize without end tags)

### void-elements-never-have-children

Input (HTML):
```html
<!DOCTYPE html><meta charset=utf-8><div><img src=x><br>text</div>tail
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag div
StartTag img
StartTag br
Character "text"
EndTag div
Character "tail"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset=utf-8
    body
      div
        img src=x
        br
        "text"
      "tail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><div><img src="x"><br>text</div>tail</body></html>
```
Expected parse errors: none
Rules applied: 2 (meta goes to head; div, text create body), 3 (img and br are void, so `text` is their sibling, not their child), 6 (`</div>` closes the nearest matching open element), 9 (text serializes inline, void elements have no end tag)

### br-end-tag-reparsed-as-start-tag

Input (HTML):
```html
<!DOCTYPE html><base href=x><br></br>
```
Expected token stream summary:
Doctype html
StartTag base
StartTag br
EndTag br
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      base href=x
    body
      br
      br
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><base href="x"></head><body><br><br></body></html>
```
Expected parse errors: end tag br treated as a br start tag (1 error)
Rules applied: 3 (the end tag br is treated as a br start tag plus an error, yielding two br elements), 9

### self-closing-slash-void-vs-nonvoid

Input (HTML):
```html
<!DOCTYPE html><meta charset=utf-8><br/><img src="x"/><div/>x
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag br
StartTag img
StartTag div
Character "x"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset=utf-8
    body
      br
      img src=x
      div
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><br><img src="x"><div>x</div></body></html>
```
Expected parse errors: self-closing slash on non-void element div (1 error)
Rules applied: 3 (br and img are void; the slash is inert and no error is recorded), 8 (the self-closing slash on the non-void div is a parse error and the tag is processed as a plain start tag, so `x` becomes its child), 9 (void elements serialize without end tags; the div serializes with its end tag)

### stray-end-tags-for-void-elements

Input (HTML):
```html
<!DOCTYPE html><meta charset=utf-8><img src=x></img><hr></hr>
```
Expected token stream summary:
Doctype html
StartTag meta
StartTag img
EndTag img
StartTag hr
EndTag hr
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset=utf-8
    body
      img src=x
      hr
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><img src="x"><hr></body></html>
```
Expected parse errors: stray end tag img dropped (1 error); stray end tag hr dropped (1 error)
Rules applied: 3 (img and hr are void and never stay on the open-element stack, and only the end tag br is special-cased), 6 (an end tag with no matching open element is dropped with a parse error), 9 (the dropped end tags do not appear in the serialization)

Status: Design complete
