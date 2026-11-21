# C50 — Tree: div, section and article Nesting

Conformance scenarios for the GUDEA tree-construction subset. Every expectation below is derived
only from parser subset rules 1–9 as stated in the harness specification; no engine run was
performed and nothing here is empirical. The scenarios exercise how `div`, `section` and
`article` nest, how block-level start tags imply end tags around them, and how end tags and
self-closing syntax affect their containers.

## Conventions

- The token stream summary lists one token per line in `StartTag name`, `EndTag name`,
  `Character "text"`, `Comment "text"`, `Doctype name` form. Tag and doctype names are shown
  ASCII-lowercased (rule 7); tokens dropped by the tree builder (stray end tags) still appear,
  since the tokenizer emits them. Attributes are carried by the DOM outline and serialization.
- "Expected parse errors" lists the errors produced when parsing the Input (HTML) block only.
- Each "Expected serialization" is the fixed point: parsing that string and serializing again
  yields the identical string. In every serialization `html`, an empty `head` and `body` are
  emitted because the tree always contains them (rule 2: creating `body` creates an empty `head`
  first); re-parsing those explicit start tags creates the elements, so no repeated-start-tag
  error occurs.

## Coverage

| Scenario | Rules | Focus |
|---|---|---|
| div-section-article-basic-nesting | 1, 2, 6, 9 | plain three-level nesting with text |
| block-start-tag-implies-p-end | 2, 5, 6, 9 | `section` start tag closes an open `p` |
| crossing-end-tag-truncates-stack | 6, 9 | crossing end tag truncates; later stray end tag is dropped |
| self-closing-section-is-not-void | 2, 6, 8, 9 | `<section/>` is a plain start tag with a parse error |

### div-section-article-basic-nesting
Input (HTML):
```html
<!DOCTYPE html><div class="outer"><section><article><p>Hello world</p></article></section></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag section
StartTag article
StartTag p
Character "Hello world"
EndTag p
EndTag article
EndTag section
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div class=outer
        section
          article
            p
              "Hello world"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div class="outer"><section><article><p>Hello world</p></article></section></div></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes a Doctype node, first child of #document, name lowercased); 2 (`div` is body-level, so `body` is created as needed and `html` wraps it); 5 (no `p`/`dt`/`dd` is open when each block-level start tag arrives, so no implied end tags fire); 6 (each end tag closes the nearest matching open element); 9 (single text child stays inline: `<p>Hello world</p>`; doctype serializes as `!DOCTYPE html`).

### block-start-tag-implies-p-end
Input (HTML):
```html
<!DOCTYPE html><div><p>one<section><article>two</article></section></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag p
Character "one"
StartTag section
StartTag article
Character "two"
EndTag article
EndTag section
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        p
          "one"
        section
          article
            "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><p>one</p><section><article>two</article></section></div></body></html>
```
Expected parse errors: none
Rules applied: 2 (body created as needed for the body-level `div`); 5 (`section` is in the block-level list and closes the open `p` before insertion, so `p` is a sibling of `section` inside `div`; `article`, also block-level, finds no open `p`/`dt`/`dd` and closes nothing); 6 (matching end tags close nearest open elements — `</article>`, `</section>`, `</div>` unwind in order); 9 (the fixed point keeps the implied `</p>` explicit, so re-parsing reproduces the same tree).

### crossing-end-tag-truncates-stack
Input (HTML):
```html
<!DOCTYPE html><div><section><article>text</section></div></article>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag section
StartTag article
Character "text"
EndTag section
EndTag div
EndTag article
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        section
          article
            "text"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><section><article>text</article></section></div></body></html>
```
Expected parse errors: stray end tag article (no matching open element remains; the token is dropped)
Rules applied: 6 (`</section>` matches the open `section` two levels down and truncates the stack, closing `article` first — no scope boundaries, no adoption agency, so `article` stays nested inside `section`; the final `</article>` then finds no open `article` and is dropped as a stray end tag); 9 (the serialization closes `article` explicitly before `</section>`, which re-parses to the identical tree).

### self-closing-section-is-not-void
Input (HTML):
```html
<!DOCTYPE html><div><section/><article>x<!--done--></article></section></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag section
StartTag article
Character "x"
Comment "done"
EndTag article
EndTag section
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        section
          article
            "x"
            <!--done-->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><section><article>x<!--done--></article></section></div></body></html>
```
Expected parse errors: self-closing slash on non-void element section (the `StartTag section` token carries a self-closing flag; per rule 8 it is processed as a plain start tag)
Rules applied: 8 (`section` is not a void element, so `<section/>` opens a real container and the following `article` nests inside it; the fixed point contains no self-closing slash and therefore re-parses without that error); 2 (the comment attaches to the current node, which is `article`, and sits after its text child); 6 (`</article>`, `</section>`, `</div>` close their nearest matching open elements); 9 (comment serializes as less-than-bang-dash-dash content dash-dash-greater-than: `<!--done-->`).

Status: Planned
