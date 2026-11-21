# C38 — Tree: repeated `html`, `head` and `body` tags merge attributes

Scope: rule 7 for the three container tags. After the first `html`, `head` or `body` element
exists (whether created by an explicit tag or implied by rule 2), any further start tag of the
same name — matched ASCII-case-insensitively after rule-7 lowercasing — never creates a node,
never pushes the stack and never disturbs the current insertion point; its attributes merge
into the already-created element and exactly one parse error is recorded per repeated tag.

Merge semantics pinned by these oracles: an attribute whose lowercased name already exists on
the element is NOT merged (first value wins — the same principle rule 7 applies to duplicates
within one tag); new names append after the existing attributes in encounter order; a name
repeated within the repeated tag itself is deduplicated by the tokenizer (first value) and that
drop is silent.

Conventions (same block layout as the sibling scenario files): after `Expected token stream
summary:` one token per line — `Doctype html`, `StartTag name attr="value"` (names lowercased,
values decoded), `EndTag name`, `Character "text"`; DOM outlines print elements as
`name attr="value"` with double-quoted values, text in double quotes; every Expected
serialization is the fixed point of parse → serialize under rules 1–9 (no inter-tag
whitespace, implied structure emitted explicitly).

| Scenario | Focus |
| --- | --- |
| repeated-html-merges-new-attributes | two `html` repeats append attributes in encounter order |
| repeated-html-attribute-collision-keeps-existing | colliding name keeps the existing value |
| repeated-head-and-body-merge-into-existing | `Head`/`BODY` repeats fold case and merge |
| repeated-head-after-body-open-is-ignored | `head` tag after body open is ignored with its attributes, inserts nothing in `body` |
| repeated-containers-leave-open-stack-untouched | repeats deep in the stack merge without changing insertion point |

### repeated-html-merges-new-attributes
Input (HTML):
```html
<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><p>x</p></body><html dir="rtl"><html id="top"></html>
```
Expected token stream summary:
Doctype html
StartTag html lang="en"
StartTag head
StartTag title
Character "T"
EndTag title
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
StartTag html dir="rtl"
StartTag html id="top"
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html lang="en" dir="rtl" id="top"
    head
      title
        "T"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html lang="en" dir="rtl" id="top"><head><title>T</title></head><body><p>x</p></body></html>
```
Expected parse errors: two errors — repeated `html` start tag (its `dir` merges into the existing `html`); repeated `html` start tag (its `id` merges). Each repeat adds no node.
Rules applied: 1, 2, 7, 9 — the first `html` tag creates the element; each later `html` start tag is a rule-7 repeat: its attributes append after the existing ones in encounter order (`lang`, then `dir`, then `id` in the outline and the serialization), one parse error is recorded, and the open-element stack is untouched, so `</html>` still closes body and html normally.

### repeated-html-attribute-collision-keeps-existing
Input (HTML):
```html
<!DOCTYPE html><html lang="en"><head><title>t</title></head><body><p>x</p></body><html lang="fr" class="wide" id="a" id="b"></html>
```
Expected token stream summary:
Doctype html
StartTag html lang="en"
StartTag head
StartTag title
Character "t"
EndTag title
EndTag head
StartTag body
StartTag p
Character "x"
EndTag p
EndTag body
StartTag html lang="fr" class="wide" id="a"
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html lang="en" class="wide" id="a"
    head
      title
        "t"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html lang="en" class="wide" id="a"><head><title>t</title></head><body><p>x</p></body></html>
```
Expected parse errors: one error — repeated `html` start tag. The dropped colliding `lang="fr"` and the dropped duplicate `id="b"` are not themselves parse errors.
Rules applied: 7, 1, 2, 9 — the repeated tag's `lang="fr"` is not merged because `lang` already exists on `html` (first value `en` wins, matching rule 7's duplicate-attribute principle); `class` and `id` are new names and append in encounter order. The within-tag duplicate `id` is resolved in the tokenizer (`id="a"` survives, listed in the token stream) and is silently dropped (rule 7), so the tree carries one `id`.

### repeated-head-and-body-merge-into-existing
Input (HTML):
```html
<!DOCTYPE html><html><head lang="en"><title>T</title><Head dir="rtl"><meta charset="utf-8"></head><body id="b"><BODY class="c"><p>x</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head lang="en"
StartTag title
Character "T"
EndTag title
StartTag head dir="rtl"
StartTag meta charset="utf-8"
EndTag head
StartTag body id="b"
StartTag body class="c"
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
    head lang="en" dir="rtl"
      title
        "T"
      meta charset="utf-8"
    body id="b" class="c"
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head lang="en" dir="rtl"><title>T</title><meta charset="utf-8"></head><body id="b" class="c"><p>x</p></body></html>
```
Expected parse errors: two errors — repeated `head` start tag (`<Head dir="rtl">`, attributes merged into the open `head`); repeated `body` start tag (`<BODY class="c">`, attributes merged into the existing `body`).
Rules applied: 2, 3, 4, 6, 7, 9 — the first `head` and `body` tags create the elements; `<Head>` and `<BODY>` fold to `head`/`body` (rule 7 name lowercasing) and are therefore repeats: each merges its attributes into the existing element, records one error, and adds no node — the following `meta` and `p` land exactly where the open stack says. `meta` is void (rule 3); `title` is RCDATA (rule 4); `</head>` closes the nearest `head`, `</body>`/`</html>` close above body (rule 6/5); merged attributes serialize in merge order after the originals (rule 9).

### repeated-head-after-body-open-is-ignored
Input (HTML):
```html
<!DOCTYPE html><title>t</title><p>x</p><body id="one"><head lang="en"><span>y</span>
```
Expected token stream summary:
Doctype html
StartTag title
Character "t"
EndTag title
StartTag p
Character "x"
EndTag p
StartTag body id="one"
StartTag head lang="en"
StartTag span
Character "y"
EndTag span
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body id="one"
      p
        "x"
      span
        "y"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body id="one"><p>x</p><span>y</span></body></html>
```
Expected parse errors: two errors — repeated `body` start tag (the body was created implicitly when `<p>` arrived; `id="one"` merges into it); stray `head` start tag after body open (the token is ignored with its attributes — `lang` never reaches the DOM).
Rules applied: 2, 4, 6, 7, 9 — `title` creates `head` and the first body-level tag `p` creates `body`; rule 7 governs the later `<body>` repeat: it merges `id` into the implicitly created body (same behavior as c22). The `<head>` tag after body is open is **not** a merge: once body is open there is no head element to merge into from the tokenizer's point of view (rule 2's head-only routing applies only while body is not open), and the tag is dropped entirely — the standard ignores a `head` start tag in the body with a parse error, and Edge discards `lang="en"` exactly this way (verified). Neither tag inserts a node, so `span` follows `p` in `body`.

### repeated-containers-leave-open-stack-untouched
Input (HTML):
```html
<!DOCTYPE html><body><div><span>deep<html dir="rtl"><head LANG="en"><i>more</i></span></div>
```
Expected token stream summary:
Doctype html
StartTag body
StartTag div
StartTag span
Character "deep"
StartTag html dir="rtl"
StartTag head lang="en"
StartTag i
Character "more"
EndTag i
EndTag span
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html dir="rtl"
    head
    body
      div
        span
          "deep"
          i
            "more"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html dir="rtl"><head></head><body><div><span>deep<i>more</i></span></div></body></html>
```
Expected parse errors: two errors — repeated `html` start tag (`dir="rtl"` merges into the root `html`, not the current node `span`); stray `head` start tag after body open (ignored with its attributes — `LANG` is dropped, as in the standard's body rule and verified in Edge).
Rules applied: 2, 6, 7, 9 — body creation implies an empty `head` first (c21 convention). The `<html>` repeat merges into elements that are not the current node and leaves the open-element stack unchanged, so `i` and its text stay inside `span` and `</span>`/`</div>` close by nearest match (rule 6). The `<head>` tag arriving while body is open is dropped entirely (no attribute merge — the standard ignores a `head` start tag in the body; Edge discards `LANG` the same way), so the implied empty `head` keeps no attributes and serializes with an explicit end tag (rule 9). The fixed point holds: re-parsing the serialization produces no repeats and the identical string.

Status: Planned
