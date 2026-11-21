# C04 — Tokenizer: Self-Closing Syntax

Conformance oracle for the `/>` self-closing slash on start tags. The tokenizer sets the self-closing flag whenever a tag ends in `/>`, including on void elements where the flag is harmless; rule 8 turns the flag into a parse error only on non-void HTML elements, and there the tag is processed as a plain start tag. The scenarios cover void elements (flag accepted), non-void elements in body position (error, element opens normally and takes content), RAWTEXT and RCDATA elements (error, content still follows), and table rows (error on the slash; the rows still get the WHATWG implied `tbody`).

Conventions used in the blocks below:

- Token stream lines name one token per line; a Doctype token line is `Doctype "html"`, and a start tag whose source form ends in `/>` carries the suffix `(self-closing flag set)` after its attributes, e.g. `StartTag img src="x" (self-closing flag set)`. Attribute values appear decoded, as the tokenizer emits them.
- DOM outlines list attributes as `name=value` and text in double quotes; rule 2 creates `head` with the body (creating `body` creates an empty `head` first), so `head` appears either empty or wherever the `meta` elements fill it.
- Each expected serialization is the compact fixed point of the whole tree (doctype node, then the html/head/body wrappers): parsing it again and re-serializing yields the identical string. Void elements carry no closing tag and no slash; RAWTEXT children are emitted verbatim (rule 9).

| Scenario | Focus | Rules |
|---|---|---|
| self-closing-slash-on-void-elements | flag accepted on void elements | 1, 2, 3, 8, 9 |
| self-closing-slash-on-non-void-p | error, plain start tag, implied end tags | 1, 2, 5, 6, 8, 9 |
| self-closing-slash-on-rawtext-script | error, RAWTEXT content verbatim | 1, 2, 4, 6, 8, 9 |
| self-closing-slash-on-rcdata-textarea | error, RCDATA decode and re-escape | 1, 2, 4, 8, 9 |
| self-closing-slash-on-table-rows | error on tr/td; implied `tbody` wraps the rows | 1, 2, 5, 6, 8, 9 |

### self-closing-slash-on-void-elements
Input (HTML):
```html
<!DOCTYPE html><meta charset="utf-8"/><br/><hr /><img src="x"/><input/>
```
Expected token stream summary:
Doctype "html"
StartTag meta charset="utf-8" (self-closing flag set)
StartTag br (self-closing flag set)
StartTag hr (self-closing flag set)
StartTag img src="x" (self-closing flag set)
StartTag input (self-closing flag set)
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta charset=utf-8
    body
      br
      hr
      img src=x
      input
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><br><hr><img src="x"><input></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3, 8, 9 — the doctype becomes the first document child; `meta` goes to head while body is not open, and the four body-level void tags create body; all five tags are void, so their self-closing flags are accepted with no error (rule 8 errors only on non-void elements). The slash after the quoted value in `<img src="x"/>` and the space-separated slash in `<hr />` both sit in attribute-name position and set the flag; serialization emits each void element as an empty open tag with no slash.

### self-closing-slash-on-non-void-p
Input (HTML):
```html
<!DOCTYPE html><meta/><p/>one<p/>two</p>
```
Expected token stream summary:
Doctype "html"
StartTag meta (self-closing flag set)
StartTag p (self-closing flag set)
Character "one"
StartTag p (self-closing flag set)
Character "two"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      p
        "one"
      p
        "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><p>one</p><p>two</p></body></html>
```
Expected parse errors: self-closing slash on non-void element <p/> treated as a plain start tag; self-closing slash on non-void element <p/> treated as a plain start tag
Rules applied: 1, 2, 5, 6, 8, 9 — each `<p/>` is a parse error processed as a plain start tag, so no empty p is produced and each following character run goes inside the open p; the second p start tag closes the first p (rule 5, block-level start tag closes an open p) and `</p>` closes the second (rule 6). The two p elements are siblings, and the serialization re-parses to the identical tree.

### self-closing-slash-on-rawtext-script
Input (HTML):
```html
<!DOCTYPE html><meta/><div><script/>a<b>&amp;</script>z</div>
```
Expected token stream summary:
Doctype "html"
StartTag meta (self-closing flag set)
StartTag div
StartTag script (self-closing flag set)
Character "a<b>&amp;"
EndTag script
Character "z"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      div
        script
          "a<b>&amp;"
        "z"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><div><script>a<b>&amp;</script>z</div></body></html>
```
Expected parse errors: self-closing slash on non-void element <script/> treated as a plain start tag
Rules applied: 1, 2, 4, 6, 8, 9 — script is not in the head-only list, so it goes to body; the slash on `<script/>` is an error and the element opens as RAWTEXT despite the flag. The run `a<b>&amp;` is verbatim RAWTEXT content: no entity decoding, the embedded `<b>` is text, and rule 9 emits the run unchanged, so the serialization re-parses to the identical string. `</script>` closes the script by rule 6 (nearest matching open element), after which `z` attaches to the div.

### self-closing-slash-on-rcdata-textarea
Input (HTML):
```html
<!DOCTYPE html><meta/><textarea/>a&amp;b&lt;c&gt;d</textarea>
```
Expected token stream summary:
Doctype "html"
StartTag meta (self-closing flag set)
StartTag textarea (self-closing flag set)
Character "a&b<c>d"
EndTag textarea
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      textarea
        "a&b<c>d"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><textarea>a&amp;b&lt;c&gt;d</textarea></body></html>
```
Expected parse errors: self-closing slash on non-void element <textarea/> treated as a plain start tag
Rules applied: 1, 2, 4, 8, 9 — the slash on `<textarea/>` is an error and the element opens as RCDATA until `</textarea>`. Character references decode on input: `&amp;`, `&lt;`, `&gt;` become `&`, `<`, `>` in the character token and the DOM text. Rule 9 escapes `&`, `<`, `>` in text on output, so re-parsing the serialization yields the identical tree and the identical string.

### self-closing-slash-on-table-rows
Input (HTML):
```html
<!DOCTYPE html><meta/><table><tr/><td/>x</td></tr></table>
```
Expected token stream summary:
Doctype "html"
StartTag meta (self-closing flag set)
StartTag table
StartTag tr (self-closing flag set)
StartTag td (self-closing flag set)
Character "x"
EndTag td
EndTag tr
EndTag table
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta
    body
      table
        tbody
          tr
            td
              "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta></head><body><table><tbody><tr><td>x</td></tr></tbody></table></body></html>
```
Expected parse errors: self-closing slash on non-void element <tr/> treated as a plain start tag; self-closing slash on non-void element <td/> treated as a plain start tag
Rules applied: 1, 2, 5, 6, 8, 9 — both slashes are parse errors (rule 8) and both tags are processed as plain start tags. The `in table` insertion mode inserts an implied `tbody` for the bare `<tr>` and the `in row` mode attaches `td` to it, exactly as the WHATWG tree-construction algorithm does; the self-closing flags do not suppress that implied section. `</td>`, `</tr>` and `</table>` each close their nearest matching open element (rule 6), and the serialization writes the implied `tbody` explicitly and re-parses to the identical tree.

Status: Planned
