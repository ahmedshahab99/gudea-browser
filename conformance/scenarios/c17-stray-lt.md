# C17 — Tokenizer: Stray Less-Than Signs

Conformance oracle for the data-state rule that separates markup from text: after a `<` only an ASCII letter starts a tag, so any other following character — or end of file — leaves the `<` as literal text, coalesced into the surrounding character run, with one parse error per stray `<` (in RAWTEXT/RCDATA, covered by c13–c15, a `<` is always content and never an error). Notation matches the sibling scenario files: one token per line after `Expected token stream summary:`, each contiguous character run one `Character` line, no EOF line. Each expected serialization is a fixed point: re-parsing and re-serializing yields the identical string — the crux here is that the escaped `&lt;` must decode to the same text node without reopening a tag.

| Scenario | Rules | Focus |
|---|---|---|
| stray-lt-before-whitespace | 1, 2, 9 | `<` before a space is text; `<` and `>` escape |
| stray-lt-before-end-tag | 1, 2, 6, 9 | `<<`: one `<` is text, the second opens `</div>` |
| stray-lt-before-start-tag | 1, 2, 6, 9 | `<<b>`: one `<` is text, the second starts `b` |
| stray-lt-at-end-of-input | 1, 2, 9 | trailing `<` at EOF joins the text run |

### stray-lt-before-whitespace
Input (HTML):
```html
<!DOCTYPE html><p>1 < 2 > 1</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "1 < 2 > 1"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "1 < 2 > 1"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>1 &lt; 2 &gt; 1</p></body></html>
```
Expected parse errors: 1: invalid first character of a tag name (the `<` is treated as text)
Rules applied: 1, 2, 9 — the doctype becomes the document's doctype node; html, head and body are implied (creating body creates an empty head first, so the serialization carries `<head></head>` even with no head-only content); the `<` before a space opens no tag, so it is text plus one parse error, and "1 < 2 > 1" coalesces into a single Character token; rule 9 escapes `<` and `>` as `&lt;`/`&gt;`, which decode back to the same text node on re-parse — fixed point.

### stray-lt-before-end-tag
Input (HTML):
```html
<!DOCTYPE html><div>oops <</div>
```
Expected token stream summary:
Doctype "html"
StartTag div
Character "oops <"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        "oops <"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div>oops &lt;</div></body></html>
```
Expected parse errors: 1: invalid first character of a tag name (the first `<` of `<<` is treated as text)
Rules applied: 1, 2, 6, 9 — in `<<` the first `<` is literal text plus one parse error while the second opens the real end tag, so "oops <" coalesces into one Character token; end tag div closes its matching element (rule 6); rule 9 escapes the text `<` as `&lt;`, which re-parses as text — fixed point.

### stray-lt-before-start-tag
Input (HTML):
```html
<!DOCTYPE html><p><<b>x</b></p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "<"
StartTag b
Character "x"
EndTag b
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "<"
        b
          "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>&lt;<b>x</b></p></body></html>
```
Expected parse errors: 1: invalid first character of a tag name (the first `<` of `<<` is treated as text)
Rules applied: 1, 2, 6, 9 — in `<<b>` the first `<` is literal text plus one parse error while the second starts the real tag b, so p holds the text node "<" followed by the element b; the paired end tags close their matching elements (rule 6); the serialized `&lt;` decodes to text, not markup, on re-parse and re-serializes identically — fixed point.

### stray-lt-at-end-of-input
Input (HTML):
```html
<!DOCTYPE html><div>abc<
```
Expected token stream summary:
Doctype "html"
StartTag div
Character "abc<"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        "abc<"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div>abc&lt;</div></body></html>
```
Expected parse errors: 1: end of input after `<` (the `<` stays part of the text)
Rules applied: 1, 2, 9 — at end of file the trailing `<` joins the pending text run ("abc<") with one parse error; the open div closes implicitly at EOF, which is not an error; the serializer writes the balanced `</div>` and escapes the `<` to `&lt;`, so re-parsing yields the identical tree.

Status: Design complete
