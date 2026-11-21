# C41 — Tree: whitespace-only text before body

Scope: whitespace-only character tokens encountered while `body` is not yet open. Governing rule (subset rule 2): whitespace-only text before `body` exists attaches to `html` — not to `head`, not to the document node — with `html` created as needed. Once a `body` node exists (explicit `<body>` tag, or implied by the first text or body-level element), normal insertion resumes and whitespace attaches to the current node inside `body`. Comments ignore the whitespace rule: they attach to the current node (top of the open-element stack, or the document node before `html` exists), so a comment inside `head` stays in `head` while the whitespace beside it moves to `html`.

Every serialization below is a fixed point: re-parsing it and re-serializing yields the identical string. The fixtures avoid adjacent whitespace-only text nodes, so node identity is also stable across the round trip.

### whitespace-inside-head-attaches-to-html
Input (HTML):
```html
<!DOCTYPE html><html><head> <title>t</title></head><body><p>x</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
Character " "
StartTag title
Character "t"
EndTag title
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    " "
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head> <body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (the space between `<head>` and `<title>` is whitespace-only text before body exists, so it attaches to `html` and lands after `head` in child order), 9

### whitespace-before-html-and-between-head-elements
Input (HTML):
```html
<!DOCTYPE html> <title>t</title> <p>x</p>
```
Expected token stream summary:
Doctype html
Character " "
StartTag title
Character "t"
EndTag title
Character " "
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    " "
    head
      title
        "t"
    " "
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html> <head><title>t</title></head> <body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (`html` is created as needed to hold the leading whitespace; `head` is created for `title`; `body` is created by the body-level `p`; both spaces land on `html` in source order), 9

### whitespace-before-body-vs-whitespace-after-body
Input (HTML):
```html
<!DOCTYPE html><head></head> <p>x</p> <p>y</p>
```
Expected token stream summary:
Doctype html
StartTag head
EndTag head
Character " "
StartTag p
Character "x"
EndTag p
Character " "
StartTag p
Character "y"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    " "
    body
      p
        "x"
      " "
      p
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head> <body><p>x</p> <p>y</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (the space before `body` exists attaches to `html`; the identical space after `body` exists attaches to `body`, because normal text insertion applies), 6, 9

### comment-before-html-then-whitespace-before-body
Input (HTML):
```html
<!DOCTYPE html><!--c--> <head></head> <body> </body>
```
Expected token stream summary:
Doctype html
Comment "c"
Character " "
StartTag head
EndTag head
Character " "
StartTag body
Character " "
EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!--c-->
  html
    " "
    head
    " "
    body
      " "
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!--c--><html> <head></head> <body> </body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (the comment precedes `html`, so it attaches to the document node; the two spaces before `body` exists attach to `html` in source order; the space inside `<body>` attaches to `body`), 9

### comment-in-head-stays-while-whitespace-moves-to-html
Input (HTML):
```html
<!DOCTYPE html><head><!--h--> <title>t</title></head><body></body>
```
Expected token stream summary:
Doctype html
StartTag head
Comment "h"
Character " "
StartTag title
Character "t"
EndTag title
EndTag head
StartTag body
EndTag body
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      <!--h-->
      title
        "t"
    " "
    body
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><!--h--><title>t</title></head> <body></body></html>
```
Expected parse errors: none
Rules applied: 2 (the comment attaches to the current node, `head`; the adjacent space is whitespace-only text before body exists and attaches to `html`, appended after `head`), 9

Status: Planned
