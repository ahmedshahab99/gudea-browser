# C23 — Tree: Comment Placement

Conformance oracle for comment-node attachment (rule 2); complements C05's comment token forms — data never affects placement. Each Expected serialization is a fixed point: re-parsing and re-serializing yields the identical string. Conventions: comments render as `<!--content-->` in outlines, the doctype node as `<!DOCTYPE html>`, text in double quotes; serialization adds no whitespace and these inputs contain none, so each serialization is one line; each input pre-creates `head` so attachment is unambiguous.

| Scenario | Focus |
|---|---|
| comment-placement-across-containers | document, nested-element, and `html` attachment points |
| comment-in-head-among-head-content | comments between head-only elements stay in `head` |
| comment-before-implied-p-close | comment stays in `p` when a block tag implies `</p>` |

### comment-placement-across-containers
Input (HTML):
```html
<!DOCTYPE html><!--pre--><html><head></head><body><div><!--in--></div></body><!--after--></html>
```
Expected token stream summary:
Doctype html
Comment "pre"
StartTag html
StartTag head
EndTag head
StartTag body
StartTag div
Comment "in"
EndTag div
EndTag body
Comment "after"
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!--pre-->
  html
    head
    body
      div
        <!--in-->
    <!--after-->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!--pre--><html><head></head><body><div><!--in--></div></body><!--after--></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 6, 9 — `<!--pre-->` attaches to the document node (before `html` exists); `<!--in-->` attaches to the current node `div`; `</body>` closes everything above body, so `<!--after-->` lands on `html` before `</html>`; re-parsing reproduces all three attachment points.

### comment-in-head-among-head-content
Input (HTML):
```html
<!DOCTYPE html><title>a</title><!--m1--><meta><!--m2--><p>x</p>
```
Expected token stream summary:
Doctype html
StartTag title
Character "a"
EndTag title
Comment "m1"
StartTag meta
Comment "m2"
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "a"
      <!--m1-->
      meta
      <!--m2-->
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>a</title><!--m1--><meta><!--m2--></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 2, 3, 4, 9 — `title` creates `head` while body is not open (RCDATA); both comments see `head` atop the stack and land in `head` (`<!--m2-->` even though body content follows); `meta` is void; `p` then creates `body`.

### comment-before-implied-p-close
Input (HTML):
```html
<!DOCTYPE html><title>t</title><p>a<!--c--><div>d</div>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag p
Character "a"
Comment "c"
StartTag div
Character "d"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      p
        "a"
        <!--c-->
      div
        "d"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><p>a<!--c--></p><div>d</div></body></html>
```
Expected parse errors: none
Rules applied: 2, 5, 9 — `title` pre-creates `head`; `<!--c-->` attaches to `p` while `p` is current; the block-level `div` start tag closes the open `p` (rule 5, implied — not an error) and appends `div` to `body`, so the comment stays inside `p`.

Status: Design complete
