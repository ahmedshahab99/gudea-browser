# C19 — Tokenizer: whitespace runs and newlines

Scope: character tokens whose data is a whitespace run (spaces, newlines) and the behavior of newlines across tokenization, tree construction, and serialization. The parser subset is the only authority: it defines no whitespace collapsing or trimming, so every character of a character token survives into the DOM and out through serialization.

Block conventions: consecutive character data forms a single `Character` token; token summaries and text nodes show `\n` for a line break; every other character, including spaces, is literal. A fenced block contains exactly the shown characters, so the line break before a closing fence is not part of it.

### leading-whitespace-attaches-to-html
Input (HTML):
```html
<!DOCTYPE html>
<p>  x  </p>
```
Expected token stream summary:
Doctype "html"
Character "\n"
StartTag p
Character "  x  "
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    "\n"
    head
    body
      p
        "  x  "
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html>
<head></head><body><p>  x  </p></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the Doctype node), 2 (whitespace-only text before body exists attaches to html; the p creates body), 9 (single text child stays inline)

### whitespace-run-in-text-preserved
Input (HTML):
```html
<!DOCTYPE html><p>a

    b</p>
```
Expected token stream summary:
Doctype "html"
StartTag p
Character "a\n\n    b"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "a\n\n    b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>a

    b</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (body-level start tag creates body), 9 (text escapes only &, <, > and non-breaking space, so the internal newline run and the four-space indent are emitted verbatim)

### whitespace-only-text-between-blocks
Input (HTML):
```html
<!DOCTYPE html>
<div>a</div>

<div>b</div>
```
Expected token stream summary:
Doctype "html"
Character "\n"
StartTag div
Character "a"
EndTag div
Character "\n\n"
StartTag div
Character "b"
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    "\n"
    head
    body
      div
        "a"
      "\n\n"
      div
        "b"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html>
<head></head><body><div>a</div>

<div>b</div></body></html>
```
Expected parse errors: none
Rules applied: 2 (the first whitespace-only text attaches to html; once body exists a whitespace-only character token becomes its own body text node and is not dropped), 9 (text children serialize verbatim)

### attribute-value-whitespace-preserved
Input (HTML):
```html
<!DOCTYPE html><p title="a  b
c" data-note="  end  ">x</p>
```
Expected token stream summary:
Doctype "html"
StartTag p title="a  b\nc" data-note="  end  "
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        title="a  b\nc"
        data-note="  end  "
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p title="a  b
c" data-note="  end  ">x</p></body></html>
```
Expected parse errors: none
Rules applied: 7 (attribute names lowercased, written order kept), 9 (attribute values escape only &, " and non-breaking space; spaces and the newline stay literal, so the serialization reparse yields the identical attribute strings)

### rcdata-textarea-newlines-preserved
Input (HTML):
```html
<!DOCTYPE html><textarea>
  a &amp; b
  c</textarea>
```
Expected token stream summary:
Doctype "html"
StartTag textarea
Character "\n  a & b\n  c"
EndTag textarea
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      textarea
        "  a & b\n  c"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><textarea>  a &amp; b
  c</textarea></body></html>
```
Expected parse errors: none
Rules applied: 4 (RCDATA: character references are decoded into the text node; the tokenizer emits the leading LF, but the tree builder ignores the first LF character token after `<textarea>` per WHATWG, so the DOM text starts with the spaces), 9 (the serializer emits an extra LF when a textarea's first text character is an LF, restoring the newline and keeping the fixed point; & is re-emitted as &amp;)

Status: Design complete
