# C10 — Tokenizer: EOF Recovery in Every Open Construct

Conformance oracle for end-of-file arrival while the tokenizer still holds an unterminated construct. Each scenario truncates the input at a different open construct — a tag, a comment, a doctype, a RAWTEXT context, an RCDATA context — and pins three things: the token recovered from the pending construct, the tree produced by implicit closure at end of file, and the recorded parse errors. Each expected serialization is a fixed point: parsing it again and re-serializing yields the identical string. Rule 2 creates `html`, `head` and `body` as needed: creating `body` creates an empty `head` first when no `head` exists, so every outline below shows an empty `head` even though none of these inputs has head-only content. Under the subset, end of file never fabricates tokens beyond the pending construct (an unterminated tag is dropped entirely, like the standard's end-of-file token in tag states) and never errors for elements left open: the stack is closed implicitly.

Notation (same block layout as the sibling scenario files): after `Expected token stream summary:` one token per line — `Doctype "name"`, `StartTag name attr="value" …`, `EndTag name`, `Character "text"`, `Comment "data"` — stopping at the last token the tokenizer emits (no EOF line). Each contiguous character run is one text node and one `Character` line. DOM outlines print `#document`, the doctype in its serialized form, elements as `name attr="value"` with values double-quoted, text in double quotes, and comments in their serialized form.

Tokenizer-side EOF recovery, which the parser subset relies on but does not itself define:

| Open construct at EOF | Recovery | Parse error |
|---|---|---|
| Tag name, before/after attribute name, attribute name, attribute value (double-quoted, single-quoted, or unquoted), self-closing start tag | The pending tag token is **dropped**: the standard emits an end-of-file token in every tag state, so an unterminated tag never reaches tree construction (verified against Edge; the tokenizer's own contract says "unterminated tags are dropped") | `eof-in-tag` |
| Comment (`<!-- ...`) | Emit the comment token with the data gathered so far | `eof-in-comment` |
| DOCTYPE name or identifiers | Emit the doctype token with name/ids gathered so far; force_quirks ignored (Rule 1) | `eof-in-doctype` |
| RAWTEXT content (script style xmp iframe noembed noframes) | Remaining characters emitted verbatim as one `Character` token (Rule 4) | none |
| RCDATA content (textarea title) | Remaining characters emitted as one `Character` token with character references decoded (Rule 4) | none |
| Elements still open on the stack | Closed implicitly; no tokens and no errors | none |

| Scenario | Rules | Focus |
|---|---|---|
| eof-in-attribute-value | 1, 2, 7, 9 | pending start tag dropped at EOF; case folding; implicit closure |
| eof-in-comment | 2, 9 | pending comment emitted; comment attaches to the current node |
| eof-in-doctype-name | 1, 2, 7, 9 | pending doctype emitted, then dropped as a later doctype |
| eof-in-rawtext-script | 2, 4, 9 | verbatim RAWTEXT remainder emitted; no error |
| eof-in-rcdata-textarea | 2, 4, 9 | decoded RCDATA remainder emitted; re-escaped output |

### eof-in-attribute-value
Input (HTML):
```html
<!DOCTYPE html><p>alpha <b>beta <I CLASS="imp"
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "alpha "
StartTag b
Character "beta "
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "alpha "
        b
          "beta "
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>alpha <b>beta </b></p></body></html>
```
Expected parse errors: eof-in-tag (truncated start tag `<I CLASS="imp"` reaches end of file before `>`)
Rules applied: 1, 2, 7, 9 — the doctype becomes the document's doctype node; html, head and body are implied (creating body creates an empty head first, so the serialization carries `<head></head>`). EOF after the truncated start tag `<I CLASS="imp"` records eof-in-tag and **drops** the pending tag token — tag states emit an end-of-file token at EOF and the unfinished tag never reaches tree construction (Edge/WHATWG behave identically: the `i` element is not created) — so the still-open p and b close implicitly with no further error and rule 7 applies to the surviving tokens only. The serialization re-parses to the identical tree.

### eof-in-comment
Input (HTML):
```html
<!DOCTYPE html><div><p>x<!-- unterminated comment
```
Expected token stream summary:
Doctype "html"
StartTag div
StartTag p
Character "x"
Comment " unterminated comment"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        p
          "x"
          <!-- unterminated comment-->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><p>x<!-- unterminated comment--></p></div></body></html>
```
Expected parse errors: eof-in-comment (unterminated `<!-- unterminated comment` reaches end of file)
Rules applied: 2, 9 — the comment attaches to p, the top of the open-element stack; EOF in the comment state emits the comment token with the data gathered so far (the leading space included) and records eof-in-comment, then the open div and p close implicitly. Rule 9 serializes the node as `<!--` + data + `-->`, and comment data is never entity-decoded, so re-parsing recovers the identical data " unterminated comment" — fixed point.

### eof-in-doctype-name
Input (HTML):
```html
<!DOCTYPE html><p>x<!DOCTYPE HTM
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "x"
Doctype "htm"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>x</p></body></html>
```
Expected parse errors: eof-in-doctype (second doctype reaches end of file inside its name); second doctype token dropped (Rule 1)
Rules applied: 1, 2, 7, 9 — EOF in the doctype name state emits the pending doctype token with the name gathered so far (`HTM`, ASCII-lowercased to `htm` by rule 7), no identifiers, and force_quirks ignored; eof-in-doctype is recorded. The first doctype already became the document's doctype node, so the later token is dropped with a parse error (rule 1) and leaves no trace in the DOM — the recovered token is visible only in the token stream. The tree serializes without it, and re-parsing that string reproduces it exactly.

### eof-in-rawtext-script
Input (HTML):
```html
<!DOCTYPE html><p>a<script>if (x < 3 && y > 2) { s = 1; }
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "a"
StartTag script
Character "if (x < 3 && y > 2) { s = 1; }"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "a"
        script
          "if (x < 3 && y > 2) { s = 1; }"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>a<script>if (x < 3 && y > 2) { s = 1; }</script></p></body></html>
```
Expected parse errors: none
Rules applied: 2, 4, 9 — script is not head-only, so it nests inside the open p; rule 4 makes the content RAWTEXT: `<`, `>` and `&` are verbatim content and never start markup. With no matching end tag the content runs to end of file, where the remainder is emitted as one Character token and the open script and p close implicitly — the subset records no error for this. Rule 9 emits RAWTEXT children verbatim inside `<script>...</script>`, so re-parsing returns the identical content and no entity is double-escaped.

### eof-in-rcdata-textarea
Input (HTML):
```html
<!DOCTYPE html><textarea>a<b&gt;c
```
Expected token stream summary:
Doctype "html"
StartTag textarea
Character "a<b>c"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea
        "a<b>c"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea>a&lt;b&gt;c</textarea></body></html>
```
Expected parse errors: none
Rules applied: 2, 4, 9 — textarea is body-level and not head-only, so it creates body; rule 4 makes the content RCDATA: character references decode (`&gt;`→`>`) but the raw `<` is text, since `</` never appears to open an end tag. At end of file the decoded remainder is emitted as one Character token ("a<b>c") and textarea closes implicitly, with no parse error. Rule 9 re-escapes `&`, `<` and `>` in text, so the serialization (`a&lt;b&gt;c`) is intentionally not byte-identical to the input text region (`a<b&gt;c`); re-parsing it decodes back to the same text node — fixed point.

Status: Design complete
