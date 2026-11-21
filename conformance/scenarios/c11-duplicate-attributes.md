# C11 — Tokenizer: duplicate attribute names

Scope: what the tokenizer does when one start tag repeats an attribute name (after lowercasing). Five scenarios exercise rule 7's first-value-wins behavior across plain, void, head-only, entity-bearing and erroneous tags.

Governing rules:

| Rule | Effect on this feature |
|------|------------------------|
| 7 | Attribute names are lowercased; a name repeated within one tag keeps the first value and drops later occurrences. The drop is silent (no parse error) — only a repeated `html`, `head` or `body` start tag records an error. The surviving attribute keeps the first occurrence's position in the attribute list. |
| 9 | Attribute values decode character references at parse time and re-escape `&`, `"` and U+00A0 on serialization (`<` and `>` stay literal inside values). |

Deduplication runs while the start-tag token is built, so each token stream below lists only the surviving attributes. Every "Expected serialization" block is the fixed point of parse → serialize under rules 1–9: parsing it again and re-serializing yields the identical string. Serialization omits nothing except closing tags of void elements (rule 9), so implied `html`, `head` and `body` elements are emitted explicitly.

### basic-duplicate-keeps-first-value
Input (HTML):
```html
<!DOCTYPE html><p a="1" b="2" a="3">x</p>
```
Expected token stream summary:
Doctype html
StartTag p a="1" b="2"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p a="1" b="2"
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p a="1" b="2">x</p></body></html>
```
Expected parse errors: none
Rules applied: 7 (second `a` dropped; first value `1` wins; non-duplicate `b` survives and keeps its slot), 2 (body-level content creates body), 9 (attribute and text serialization).

### duplicate-names-differing-only-in-case
Input (HTML):
```html
<!DOCTYPE html><div ID="a" id="b" Id="c"></div>
```
Expected token stream summary:
Doctype html
StartTag div id="a"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div id="a"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div id="a"></div></body></html>
```
Expected parse errors: none
Rules applied: 7 (names lowercase to `id` before comparison, so all three collide; first value `a` is kept; `div` name lowercased).

### duplicate-on-void-element-in-head
Input (HTML):
```html
<!DOCTYPE html><meta name="a" content="x" name="b">y
```
Expected token stream summary:
Doctype html
StartTag meta name="a" content="x"
Character "y"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      meta name="a" content="x"
    body
      "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><meta name="a" content="x"></head><body>y</body></html>
```
Expected parse errors: none
Rules applied: 7 (second `name` dropped, first value `a` kept), 2 (head-only `meta` goes into head while body is not open; the text creates body), 3 (void element: no end tag, never a parent), 9 (void element serializes without a closing tag).

### duplicate-with-character-references
Input (HTML):
```html
<!DOCTYPE html><p a="x&amp;y" a="&lt;z">t</p>
```
Expected token stream summary:
Doctype html
StartTag p a="x&y"
Character "t"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p a="x&y"
        "t"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p a="x&amp;y">t</p></body></html>
```
Expected parse errors: none
Rules applied: 7 (duplicate `a` dropped; the kept value is the decoded first occurrence `x&y`, not the second value), 9 (attribute values decode character references at parse; `&` re-escapes to `&amp;` on serialization — with decoded storage this round-trips to a fixed point), 2.

### duplicate-on-self-closing-non-void
Input (HTML):
```html
<!DOCTYPE html><p a="1" a="2"/>x</p>
```
Expected token stream summary:
Doctype html
StartTag p a="1"
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p a="1"
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p a="1">x</p></body></html>
```
Expected parse errors:
- Self-closing slash on non-void element p (rule 8); the tag is processed as a plain start tag.
Rules applied: 7 (second `a` dropped silently — the drop itself is never a parse error), 8 (the `/` raises an error but does not make `p` void or self-close it), 6 (`</p>` matches the open `p` and closes it normally), 9.

Status: Design complete
