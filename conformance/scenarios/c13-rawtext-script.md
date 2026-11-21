# C13 — RAWTEXT: script content with lt and ampersand

Scope: `script` content parsed in the RAWTEXT state (subset rule 4). RAWTEXT is taken
verbatim: character references are NOT decoded (`&amp;` remains `&amp;`), `<` and `&` are
ordinary characters, and content ends only at `</script` (ASCII case-insensitive) followed
by whitespace, `/`, or `>`. Serialization emits RAWTEXT children verbatim (rule 9), so each
expected serialization below is a fixed point of parse-then-serialize. Per rule 2, `script`
is not a head-only element, so every scenario places it in `body` to keep attachment
unambiguous.

| # | Scenario | Exercises |
|---|----------|-----------|
| 1 | rawtext-script-lt-amp-verbatim | `<`, `&&`, `>` stay literal in script content |
| 2 | rawtext-script-entities-undecoded | `&amp;` `&lt;` `&#65;` `&` never decoded in RAWTEXT |
| 3 | rawtext-script-terminator-delimiters | `</scripting>` and `</scriptX>` are content; `</SCRIPT >` terminates |
| 4 | rawtext-script-embedded-end-tag | `</script>` inside content terminates early; stray end tag dropped |

### rawtext-script-lt-amp-verbatim
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>if (a < b && c > d) ok();</script></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "if (a < b && c > d) ok();"
EndTag script
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "if (a < b && c > d) ok();"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>if (a < b && c > d) ok();</script></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype node, name lowercased), 2 (implied html/head/body; script is body-level), 4 (RAWTEXT verbatim; `</script>` terminates), 9 (RAWTEXT children serialized verbatim, so `<`, `&`, `>` are not escaped)

### rawtext-script-entities-undecoded
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>var s = '&amp;&lt;&#65;' && x < y;</script></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "var s = '&amp;&lt;&#65;' && x < y;"
EndTag script
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "var s = '&amp;&lt;&#65;' && x < y;"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>var s = '&amp;&lt;&#65;' && x < y;</script></body></html>
```
Expected parse errors: none
Rules applied: 2 (script attaches to body), 4 (RAWTEXT does not decode `&amp;`, `&lt;`, `&#65;`; bare `&` and `<` are ordinary characters), 9 (RAWTEXT emitted verbatim, so the entity-looking sequences survive a serialization round trip)

### rawtext-script-terminator-delimiters
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>a < b &amp; c; s = '</scripting>'; t = '</scriptX>';</SCRIPT ><p>after</p></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "a < b &amp; c; s = '</scripting>'; t = '</scriptX>';"
EndTag script
StartTag p
Character "after"
EndTag p
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "a < b &amp; c; s = '</scripting>'; t = '</scriptX>';"
      p
        "after"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>a < b &amp; c; s = '</scripting>'; t = '</scriptX>';</script><p>after</p></body></html>
```
Expected parse errors: none
Rules applied: 2 (p is body-level, attaches to body after the script), 4 (only `</script` followed by whitespace, `/` or `>` terminates: `</scripting>` and `</scriptX>` are literal content; `</SCRIPT >` terminates), 7 (end tag name lowercased to `script`), 9 (end tag serializes in lowercase as `</script>`, making the output a fixed point)

### rawtext-script-embedded-end-tag
Input (HTML):
```html
<!DOCTYPE html><html><head></head><body><script>var s = '</script>';</script></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
EndTag head
StartTag body
StartTag script
Character "var s = '"
EndTag script
Character "';"
EndTag script
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      script
        "var s = '"
      "';"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><script>var s = '</script>';</body></html>
```
Expected parse errors: 1: stray end tag script (the second `</script>`) dropped
Rules applied: 4 (the `</script>` inside the string literal terminates RAWTEXT, so the script text stops at `var s = '`), 6 (the second `</script>` matches no open element and is dropped with a parse error; no empty element is inserted), 9 (the trailing `';` is ordinary text, serialized with no escaping needed, and the RAWTEXT part is emitted verbatim)

Status: Planned
