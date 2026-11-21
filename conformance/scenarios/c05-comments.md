# C05 — Tokenizer: Comment Forms and Termination

Conformance oracle for comment tokens: every shape `<!--` can produce, every way a comment terminates, and where the comment node attaches. Comment data is never entity-decoded and serializes verbatim as `<!--`+data+`-->` (Rule 9); comments attach to the current node — top of the open-element stack, or the document node before html exists (Rule 2). Each expected serialization is a fixed point: parsing it again and re-serializing yields the identical string. Conventions: a Doctype token line is `Doctype "html"`; comment nodes in the DOM outline are printed in their serialized form; `head` appears only because each input contains head-only content (Rule 2).

| Form | Comment data | Parse error |
|---|---|---|
| `<!--a-->` | `a` | none |
| `<!---->` | (empty) | none |
| `<!-->` | (empty) | abrupt-closing-of-empty-comment |
| `<!--->` | (empty) | abrupt-closing-of-empty-comment |
| `<!--a--!>` | `a` | incorrectly-closed-comment |
| `<!--a--->` | `a-` | none |
| `<!--a-- >b-->` | `a-- >b` | none |
| `<!--a` at end of file | `a` | eof-in-comment |

`-- >` is not a terminator: the space breaks the dash run and the content continues. Extra `-` before the closing `>` beyond the `-->` terminator are appended to the data. On end of file the pending comment is emitted with eof-in-comment. Because serialization is always `<!--`+data+`-->`, an empty comment is `<!---->` no matter which form produced it.

| Scenario | Rules | Focus |
|---|---|---|
| comment-forms | 2, 9 | normal, empty, and abruptly closed comment forms |
| comment-termination | 2, 9 | `-->`, `--!>`, non-terminators, end of file |
| comment-attachment | 2, 6, 9 | document, head, p, and body attachment points |
| comment-content-verbatim | 2, 4, 9 | raw comment data vs decoded-and-re-escaped text |

### comment-forms
Input (HTML):
```html
<!DOCTYPE html><title>t</title>x<!-- a --><!----><!--><!---><!-- --></body></html>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "t"
EndTag title
Character "x"
Comment " a "
Comment ""
Comment ""
Comment ""
Comment " "
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      "x"
      <!-- a -->
      <!---->
      <!---->
      <!---->
      <!-- -->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body>x<!-- a --><!----><!----><!----><!-- --></body></html>
```
Expected parse errors: abrupt-closing-of-empty-comment (for `<!-->`); abrupt-closing-of-empty-comment (for `<!--->`)
Rules applied: 2, 9 — the text "x" opens body and all five comments attach to it; `<!-- a -->` keeps data " a " and `<!-- -->` keeps data " "; `<!---->` is a well-formed empty comment; `<!-->` and `<!--->` each emit an empty comment plus abrupt-closing-of-empty-comment. All three empty comments serialize as `<!---->`, so the serialization re-parses to identical data.

### comment-termination
Input (HTML):
```html
<!DOCTYPE html><title>t</title>q<!--a--><!--b--!><!--c-- >d---><!-- open at eof
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "t"
EndTag title
Character "q"
Comment "a"
Comment "b"
Comment "c-- >d-"
Comment " open at eof"
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "t"
    body
      "q"
      <!--a-->
      <!--b-->
      <!--c-- >d--->
      <!-- open at eof-->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body>q<!--a--><!--b--><!--c-- >d---><!-- open at eof--></body></html>
```
Expected parse errors: incorrectly-closed-comment (for `<!--b--!>`); eof-in-comment (unterminated `<!-- open at eof` at end of file)
Rules applied: 2, 9 — `-->` ends the first comment with data "a"; `--!>` ends the second with data "b" and records incorrectly-closed-comment; in `<!--c-- >d--->` the `-- >` is data (the space breaks the dash run, so the `>` is content) and the trailing `--->` leaves one `-` in the data, giving "c-- >d-"; the last comment runs to end of file and is emitted with eof-in-comment. Each serializes as `<!--`+data+`-->`, which re-parses to the identical data.

### comment-attachment
Input (HTML):
```html
<!DOCTYPE html><!-- top --><title>t</title><!-- h --><p>x<!-- in p --></p><!-- b --></body></html>
```
Expected token stream summary:
Doctype "html"
Comment " top "
StartTag title
Character "t"
EndTag title
Comment " h "
StartTag p
Character "x"
Comment " in p "
EndTag p
Comment " b "
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  <!-- top -->
  html
    head
      title
        "t"
      <!-- h -->
    body
      p
        "x"
        <!-- in p -->
      <!-- b -->
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><!-- top --><html><head><title>t</title><!-- h --></head><body><p>x<!-- in p --></p><!-- b --></body></html>
```
Expected parse errors: none
Rules applied: 2, 6, 9 — `<!-- top -->` arrives before html exists and attaches to the document node after the doctype; `<!-- h -->` sees head at the top of the stack (title already closed), so it lands in head; `<!-- in p -->` attaches to p; `<!-- b -->` lands in body after `</p>` truncated p (Rule 6). Serialization preserves document order, and re-parsing reproduces every attachment point identically.

### comment-content-verbatim
Input (HTML):
```html
<!DOCTYPE html><title>t</title><p>a&amp;b</p><!-- &amp; <b> --><!-- <!-- inner -->&lt;b&gt;</body></html>
```
Expected token stream summary:
Doctype "html"
StartTag title
Character "t"
EndTag title
StartTag p
Character "a&b"
EndTag p
Comment " &amp; <b> "
Comment " <!-- inner "
Character "<b>"
EndTag body
EndTag html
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
        "a&b"
      <!-- &amp; <b> -->
      <!-- <!-- inner -->
      "<b>"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>t</title></head><body><p>a&amp;b</p><!-- &amp; <b> --><!-- <!-- inner -->&lt;b&gt;</body></html>
```
Expected parse errors: none
Rules applied: 2, 4, 9 — comment data is raw: `&amp;` is not decoded and `<b>` inside the first comment is content, not a tag; the second comment ends at the first `-->` even though its content contains `<!--`, giving data " <!-- inner ". The surrounding text is decoded on input ("a&b", "<b>") and re-escaped on output ("a&amp;b", "&lt;b&gt;") per Rule 9, while comment data passes through verbatim — the two behaviors are directly contrasted here.

Status: Design complete
