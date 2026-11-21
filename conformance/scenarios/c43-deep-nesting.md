# C43 — Tree: deep element nesting

Conformance oracle for deep element stacks: depth growth under matched end tags, adoption-agency reconstruction of active formatting elements after a crossing end tag (rule 6), implied end tags cutting down through open descendants (rule 5), `</body>` switching to the strict after-body mode without unwinding the stack, and RAWTEXT/void content held at depth. Expected results are derived mechanically from the parser subset rules 1–9; no implementation results are claimed. Every Expected serialization is the fixed point of parse∘serialize under rules 1–9: reparsing it and serializing reproduces the identical string. Every tree carries the implied `html`/empty `head`/`body` skeleton (rule 2). Token streams list one token per line (`Doctype html`, `StartTag …`, `Character "…"`, `EndTag …`). Implied closes are never parse errors; stray end tags, a self-closing solidus on a non-void element and non-whitespace character data in the after-body mode are. Unclosed elements at EOF close implicitly without error.

| Scenario | Focus | Rules |
| --- | --- | --- |
| ten-level-div-matched-nesting | matched nesting at depth 10, depth-preserving serialization | 1, 2, 6, 9 |
| five-deep-formatting-chain-truncation | `</b>` truncates 4 deeper elements at once | 2, 6, 9 |
| body-end-tag-unwinds-deep-stack | `</body>` switches to "after body" without popping the stack | 2, 9 |
| rawtext-and-voids-at-depth | RAWTEXT text and void siblings inside deep nesting | 2, 3, 4, 6, 9 |
| li-implied-close-truncates-deep-branch | `li` start tag truncates through `div`/`span`; self-closing `div/` error | 5, 8, 9 |

### ten-level-div-matched-nesting
Input (HTML):
```html
<!DOCTYPE html><div><div><div><div><div><div><div><div><div><div>core</div></div></div></div></div></div></div></div></div></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
StartTag div
Character "core"
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        div
          div
            div
              div
                div
                  div
                    div
                      div
                        div
                          "core"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><div><div><div><div><div><div><div><div><div>core</div></div></div></div></div></div></div></div></div></div></body></html>
```
Expected parse errors: none
Rules applied: 1 (the doctype becomes the `Doctype` node, name lowercased), 2 (implied `html`/`head`/`body`; the div start tags open inside `body` and each nests into the current node), 6 (each end tag `div` closes the nearest matching open `div` — the innermost first — so the ten levels nest exactly as written and unwind in reverse), 9 (the innermost `div` has a single text child and serializes inline as `<div>core</div>`; the outer `div`s have a single element child and serialize with explicit end tags)

### five-deep-formatting-chain-truncation
Input (HTML):
```html
<!DOCTYPE html><b><i><u><s><em>deep</em></b>after</b>
```
Expected token stream summary:
Doctype html
StartTag b
StartTag i
StartTag u
StartTag s
StartTag em
Character "deep"
EndTag em
EndTag b
Character "after"
EndTag b
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      b
        i
          u
            s
              em
                "deep"
      i
        u
          s
            "after"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><b><i><u><s><em>deep</em></s></u></i></b><i><u><s>after</s></u></i></body></html>
```
Expected parse errors: 2 errors: adoption-agency misnesting for the crossing end tag `</b>`; stray end tag `</b>` dropped
Rules applied: 1, 2, 6 (the `</b>` end tag runs the adoption agency algorithm: the stack is truncated through `b` (closing `s`, `u` and `i`), and the still-active `i`, `u` and `s` are reconstructed around "after"; the final `</b>` then finds no matching open element and is dropped with one error), 9

### body-end-tag-unwinds-deep-stack
Input (HTML):
```html
<!DOCTYPE html><div><div><p>deep<em>text</body>tail
```
Expected token stream summary:
Doctype html
StartTag div
StartTag div
StartTag p
Character "deep"
StartTag em
Character "text"
EndTag body
Character "tail"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        div
          p
            "deep"
            em
              "texttail"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><div><p>deep<em>texttail</em></p></div></div></body></html>
```
Expected parse errors: one unexpected character token after `</body>` (parse error; reprocessed in the "in body" insertion mode)
Rules applied: 1, 2 (text and body-level content create and go to `body`; the two `div`s, the `p` and the `em` are still open when `</body>` arrives), 9 (strict WHATWG: `</body>` only switches the insertion mode to "after body" — it does not pop the stack, so active formatting elements stay active; the non-whitespace "tail" is a parse error reprocessed in "in body" and is inserted at the current node, the open `em`, where it merges with "text" into one text node; the implicitly closed `em`, `p` and `div`s serialize with explicit end tags). Verified against html5lib/parse5.

### rawtext-and-voids-at-depth
Input (HTML):
```html
<!DOCTYPE html><div><div><span><script>if (a<b) { x = '</div>'; }</script></span><br><img></div></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag div
StartTag span
StartTag script
Character "if (a<b) { x = '</div>'; }"
EndTag script
EndTag span
StartTag br
StartTag img
EndTag div
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        div
          span
            script
              "if (a<b) { x = '</div>'; }"
          br
          img
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><div><span><script>if (a<b) { x = '</div>'; }</script></span><br><img></div></div></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (implied skeleton; the `span`, `script`, `br`, `img` all nest into the deep `div`s), 3 (`br` and `img` are void: no children, no closing tag), 4 (`script` is RAWTEXT: the content `if (a<b) { x = '</div>'; }` is taken verbatim with no entity decoding and no tag recognition — the embedded `</div>` is text and does not close anything; content ends only at the matching `</script>`), 6 (the two end tags `div` close the two open `div`s innermost-first after `span` was closed), 9 (RAWTEXT children serialize verbatim, so the fixed point reparses to the identical text node; void elements serialize without closing tags)

### li-implied-close-truncates-deep-branch
Input (HTML):
```html
<!DOCTYPE html><ul><li>one<li><div/><span>two<li>three</li></ul>
```
Expected token stream summary:
Doctype html
StartTag ul
StartTag li
Character "one"
StartTag li
StartTag div
StartTag span
Character "two"
StartTag li
Character "three"
EndTag li
EndTag ul
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      ul
        li
          "one"
        li
          div
            span
              "two"
        li
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><ul><li>one</li><li><div><span>two</span></div></li><li>three</li></ul></body></html>
```
Expected parse errors: self-closing solidus on non-void element div (1 error; processed as a plain start tag)
Rules applied: 5 (the third `li` start tag closes the nearest open `li` — the second one — by truncating the stack through the two deeper open elements `span` then `div`; those stay in the tree as descendants of the closed `li`, and the new `li` becomes a sibling in `ul`; the second `li` start tag likewise closed the first), 8 (the `/` on `<div/>` is a parse error on a non-void element and the tag is processed as a plain start tag, so `div` opens normally and nests inside `li`), 6 (the end tag `li` closes the third `li`, and the end tag `ul` closes the `ul`), 9 (`div` serializes with an explicit end tag and no solidus, which is why the fixed point reparse yields no error)

Status: Design complete
