# C29 — Tree: `option` and `optgroup` closes

Conformance oracle for the rule-5 implied end tags `option` closes `option` and `optgroup` closes `option` and `optgroup`, exercised against the rule-6 truncation model. Every Expected serialization is a fixed point: re-parsing and re-serializing yields the identical string. Conventions: serializations carry no inter-tag whitespace (whitespace between tags would become text on re-parse) and include the implied `html`/`head`/`body` structure (creating `body` implies an empty `head` first); comments render as `<!--content-->`; text in double quotes; attributes as name=value. Implied closes are not parse errors; only stray end tags are.

### consecutive-option-start-tags
Input (HTML):
```html
<!DOCTYPE html><select><option>one<option>two</select>
```
Expected token stream summary:
Doctype html
StartTag select
StartTag option
Character "one"
StartTag option
Character "two"
EndTag select
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      select
        option
          "one"
        option
          "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><select><option>one</option><option>two</option></select></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the second `option` start tag closes the open `option` before it, so the two options are siblings in `select`), 6 (the `</select>` truncation closes the still-open second `option`), 9 (each `option` has a single text child and serializes inline)

### optgroup-closes-option-and-optgroup
Input (HTML):
```html
<!DOCTYPE html><select><optgroup label="A"><option>one<optgroup label="B"><option>two</select>
```
Expected token stream summary:
Doctype html
StartTag select
StartTag optgroup label="A"
StartTag option
Character "one"
StartTag optgroup label="B"
StartTag option
Character "two"
EndTag select
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      select
        optgroup label="A"
          option
            "one"
        optgroup label="B"
          option
            "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><select><optgroup label="A"><option>one</option></optgroup><optgroup label="B"><option>two</option></optgroup></select></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (the second `optgroup` start tag closes the open `option` first, then the open `optgroup`, so both `optgroup`s become siblings under `select` and each `option` stays inside its own group), 6 (the `</select>` truncation closes the open `option` and `optgroup`), 9

### option-end-tag-truncates-open-inline
Input (HTML):
```html
<!DOCTYPE html><select><optgroup label="A"><option><b>one</option><option>two</optgroup><option>three</select>
```
Expected token stream summary:
Doctype html
StartTag select
StartTag optgroup label="A"
StartTag option
StartTag b
Character "one"
EndTag option
StartTag option
Character "two"
EndTag optgroup
StartTag option
Character "three"
EndTag select
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      select
        optgroup label="A"
          option
            b
              "one"
          option
            "two"
        option
          "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><select><optgroup label="A"><option><b>one</b></option><option>two</option></optgroup><option>three</option></select></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5, 6 (`</option>` truncates the stack through the open `b`, closing it implicitly with no adoption agency, so `b` nests inside `option`; `</optgroup>` truncates through the open second `option`; the third `option` therefore attaches to `select`, not to the already-closed `optgroup`), 9

### stray-optgroup-end-tag-dropped
Input (HTML):
```html
<!DOCTYPE html><select><optgroup label="A"><option>one</select></optgroup>
```
Expected token stream summary:
Doctype html
StartTag select
StartTag optgroup label="A"
StartTag option
Character "one"
EndTag select
EndTag optgroup
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      select
        optgroup label="A"
          option
            "one"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><select><optgroup label="A"><option>one</option></optgroup></select></body></html>
```
Expected parse errors: one stray end tag optgroup (dropped; no empty `optgroup` is inserted)
Rules applied: 1, 2, 5, 6 (the `</select>` truncation already closed the `option` and the `optgroup`, so the trailing `</optgroup>` finds no matching open element and is dropped with a parse error), 9 (the fixed point omits the dropped token and re-serializes identically)

### optgroup-closes-option-through-open-inline
Input (HTML):
```html
<!DOCTYPE html><select><option>a<b>bold<optgroup label="A"><!--g--><option>two</select>
```
Expected token stream summary:
Doctype html
StartTag select
StartTag option
Character "a"
StartTag b
Character "bold"
StartTag optgroup label="A"
Comment "g"
StartTag option
Character "two"
EndTag select
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      select
        option
          "a"
          b
            "bold"
        optgroup label="A"
          <!--g-->
          option
            "two"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><select><option>a<b>bold</b></option><optgroup label="A"><!--g--><option>two</option></optgroup></select></body></html>
```
Expected parse errors: none
Rules applied: 1, 2 (the comment attaches to the current node, the new `optgroup`), 5 (the `optgroup` start tag closes the open `option`; no `optgroup` is open yet), 6 (that truncation closes the open `b` implicitly, so `b` stays nested inside the first `option`), 9

Status: Design complete
