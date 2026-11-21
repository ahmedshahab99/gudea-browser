# C06 — Tokenizer: doctype with public and system identifiers

Scope: doctype tokens carrying PUBLIC and SYSTEM identifiers — tokenizer output, tree construction, and serialization — under the parser subset. Block conventions:

- After `Expected token stream summary:` one token per line; a Doctype token line is `Doctype name=<name> public="<id>" system="<id>"`, omitting identifiers the input lacks. Identifier values appear exactly as tokenized: case and spacing preserved (Rule 7 lowercases names only).
- The DOM outline prints the doctype node in its serialized form; text nodes in double quotes; attributes as name=value.
- `Expected serialization (the fixed point)` is the compact serialization of the whole tree (doctype node, then the html/head/body wrappers). Parsing it again and serializing must return the identical string, so no pretty-printing: newlines would re-parse as whitespace-only text nodes.

| Scenario | Doctype shape |
|---|---|
| doctype-public-system | name + PUBLIC + SYSTEM |
| doctype-system-only | name + SYSTEM |
| doctype-duplicate-dropped | two doctype tokens; second dropped |
| doctype-name-only | name only, no identifiers |

### doctype-public-system
Input (HTML):
```html
<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN" "http://www.w3.org/TR/html4/strict.dtd"><title>Doc</title><p>Hi</p>
```
Expected token stream summary:
Doctype name=html public="-//W3C//DTD HTML 4.01//EN" system="http://www.w3.org/TR/html4/strict.dtd"
StartTag title
Character "Doc"
EndTag title
StartTag p
Character "Hi"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN" "http://www.w3.org/TR/html4/strict.dtd">
  html
    head
      title
        "Doc"
    body
      p
        "Hi"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01//EN" "http://www.w3.org/TR/html4/strict.dtd"><html><head><title>Doc</title></head><body><p>Hi</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (first doctype becomes the document's doctype node as first child; name ASCII-lowercased, identifiers verbatim), 2 (implied html/head/body; title goes to head, p to body), 4 (title is RCDATA), 9 (doctype serializes as !DOCTYPE html with both PUBLIC and SYSTEM identifiers).

### doctype-system-only
Input (HTML):
```html
<!DOCTYPE html SYSTEM "about:legacy-compat"><meta><p>x</p>
```
Expected token stream summary:
Doctype name=html system="about:legacy-compat"
StartTag meta
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html SYSTEM "about:legacy-compat">
  html
    head
      meta
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html SYSTEM "about:legacy-compat"><html><head><meta></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype node keeps only its SYSTEM identifier; no PUBLIC id is produced), 2 (meta goes to head while body is not open; p creates body), 3 (meta is a void element), 9 (doctype serializes as !DOCTYPE html SYSTEM "about:legacy-compat"; void elements carry no closing tag).

### doctype-duplicate-dropped
Input (HTML):
```html
<!DOCTYPE html PUBLIC "-//IETF//DTD HTML 2.0//EN" "http://www.ietf.org/rfc/rfc1866.dtd"><!DOCTYPE html SYSTEM "about:legacy-compat"><meta><p>x</p>
```
Expected token stream summary:
Doctype name=html public="-//IETF//DTD HTML 2.0//EN" system="http://www.ietf.org/rfc/rfc1866.dtd"
Doctype name=html system="about:legacy-compat"
StartTag meta
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html PUBLIC "-//IETF//DTD HTML 2.0//EN" "http://www.ietf.org/rfc/rfc1866.dtd">
  html
    head
      meta
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html PUBLIC "-//IETF//DTD HTML 2.0//EN" "http://www.ietf.org/rfc/rfc1866.dtd"><html><head><meta></head><body><p>x</p></body></html>
```
Expected parse errors: second doctype token dropped (Rule 1)
Rules applied: 1 (only the first doctype token becomes a node; every later doctype token is dropped with a parse error), 2 (implied structure), 3 (meta void), 9 (only the surviving doctype is serialized, with its PUBLIC and SYSTEM identifiers).

### doctype-name-only
Input (HTML):
```html
<!DOCTYPE html><title>D</title><p>x</p>
```
Expected token stream summary:
Doctype name=html
StartTag title
Character "D"
EndTag title
StartTag p
Character "x"
EndTag p
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "D"
    body
      p
        "x"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>D</title></head><body><p>x</p></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype node, name lowercased — already lowercase here), 2 (implied html/head/body), 4 (title RCDATA, single text child stays inline), 9 (no PUBLIC/SYSTEM identifiers present, so the doctype serializes as !DOCTYPE html).

Status: Planned
