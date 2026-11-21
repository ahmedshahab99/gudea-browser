# C49 — Tree: heading blocks close p

Scope: how `h1`–`h6` start tags interact with an open `p` during tree
construction. All expectations are derived strictly from the parser subset
rules; this file is a test oracle for the automated harness, not measured
results.

## Invariants under test

| # | Invariant | Subset rule |
|---|-----------|-------------|
| 1 | A heading start tag closes an open `p` before the heading is inserted | 5 |
| 2 | The heading is inserted as a sibling of that `p`, not inside it | 2, 5 |
| 3 | Elements left open above `p` (e.g. inline `b`) are closed with it — the stack truncates at `p` | 5, 6 |
| 4 | A heading start tag with no open `p` is an ordinary body-level element | 2 |
| 5 | Tag and attribute names are ASCII-lowercased; heading attributes survive | 7 |
| 6 | Implicit closure of `p` by a heading start tag is not a parse error in this subset (errors are enumerated only in rules 1, 3, 6, 7, 8) | 5 |

Subset rule 5 applies the same close behaviour to an open `dt` or `dd`; the
scenarios below concentrate on `p`.

### h1-closes-open-p
Input (HTML):
```html
<!DOCTYPE html><p>one<h1>two</h1>
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag h1
Character "two"
EndTag h1
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      h1
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><h1>two</h1></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the doctype node), 2 (implied html/head/body), 5 (h1 closes the open p), 9 (serialization; empty head keeps both tags)

### heading-closes-p-through-open-inline
Input (HTML):
```html
<!DOCTYPE html><p>one<b>bold<h1>head</h1>
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag b
Character "bold"
StartTag h1
Character "head"
EndTag h1
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
        b
          "bold"
      h1
        b
          "head"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one<b>bold</b></p><h1><b>head</b></h1></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure), 5 (`h1` closes the open `p` and the stack truncates at `p`, closing the intervening `b` first), 6 (`b` stays in the active formatting list; the `h1` start tag has no reconstruction step, so the character token "head" reconstructs `b` inside the heading), 9 (serialization)

### p-start-tag-and-heading-chain
Input (HTML):
```html
<!DOCTYPE html><p>one<p>two<h2>three</h2><h4>four</h4>
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag p
Character "two"
StartTag h2
Character "three"
EndTag h2
StartTag h4
Character "four"
EndTag h4
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      p
        "two"
      h2
        "three"
      h4
        "four"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><p>two</p><h2>three</h2><h4>four</h4></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure), 5 (the second p start tag closes the first p; h2 closes nothing because no p/dt/dd is open; the end tag h2 closes h2 under rule 6), 9 (serialization)

### heading-closes-p-inside-blockquote
Input (HTML):
```html
<!DOCTYPE html><blockquote><p>one<h3>two</h3></blockquote>
```
Expected token stream summary:
Doctype html
StartTag blockquote
StartTag p
Character "one"
StartTag h3
Character "two"
EndTag h3
EndTag blockquote
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      blockquote
        p
          "one"
        h3
          "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><blockquote><p>one</p><h3>two</h3></blockquote></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure), 5 (h3 closes the open p inside the blockquote; the heading attaches to blockquote, the current node), 6 (the end tag blockquote closes the nearest open blockquote), 9 (serialization)

### uppercase-heading-with-attribute-closes-p
Input (HTML):
```html
<!DOCTYPE html><P>one<H1 CLASS="x">two</H1>
```
Expected token stream summary:
Doctype html
StartTag p
Character "one"
StartTag h1 class="x"
Character "two"
EndTag h1
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "one"
      h1 class="x"
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>one</p><h1 class="x">two</h1></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure), 5 (H1 closes the open p case-insensitively), 7 (tag and attribute names ASCII-lowercased), 9 (serialization)

Status: Planned
