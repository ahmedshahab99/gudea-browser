# C44 — Basic Form Controls: Conformance Scenarios

Scope: tree construction for basic form controls (form, label, input, select/optgroup/option, textarea, button) under the documented parser subset. Every expected result below is derived only from the subset rules. Inputs are whitespace-free between markup, so no whitespace text nodes arise; adjacent Character tokens from one text region are summarized on one `Character` line and appear as one text node.

| Scenario | Exercises |
|---|---|
| basic-form-controls | form/label/input/button tree, void input, implied structure |
| select-option-optgroup | implied end tags for option and optgroup |
| textarea-rcdata-entities | RCDATA decoding, case-insensitive end tag, escaping |
| form-formatting-crossing | crossing formatting tags, self-closing slash on button |

## Scenarios

### basic-form-controls
Input (HTML):
```html
<!DOCTYPE html><html><head><title>Form</title></head><body><form action="/s" method="get"><label for="u">User</label><input type="text" id="u" name="q"><button type="submit">Go</button></form></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag title
Character "Form"
EndTag title
EndTag head
StartTag body
StartTag form action=/s method=get
StartTag label for=u
Character "User"
EndTag label
StartTag input type=text id=u name=q
StartTag button type=submit
Character "Go"
EndTag button
EndTag form
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Form"
    body
      form action=/s method=get
        label for=u
          "User"
        input type=text id=u name=q
        button type=submit
          "Go"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Form</title></head><body><form action="/s" method="get"><label for="u">User</label><input type="text" id="u" name="q"><button type="submit">Go</button></form></body></html>
```
Expected parse errors: none
Rules applied: 1 (doctype node as first child of #document, name lowercased), 2 (title forces head; form/label/input/button go to body), 3 (void input has no children and no end tag), 7 (tag and attribute names lowercased), 9 (attribute values quoted on serialization; output is the fixed point).

### select-option-optgroup
Input (HTML):
```html
<!DOCTYPE html><html><head><title>Pick</title></head><body><form><select name="s"><optgroup label="A"><option>one<option>two</optgroup><optgroup label="B"><option>three</select></form></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag title
Character "Pick"
EndTag title
EndTag head
StartTag body
StartTag form
StartTag select name=s
StartTag optgroup label=A
StartTag option
Character "one"
StartTag option
Character "two"
EndTag optgroup
StartTag optgroup label=B
StartTag option
Character "three"
EndTag select
EndTag form
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Pick"
    body
      form
        select name=s
          optgroup label=A
            option
              "one"
            option
              "two"
          optgroup label=B
            option
              "three"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Pick</title></head><body><form><select name="s"><optgroup label="A"><option>one</option><option>two</option></optgroup><optgroup label="B"><option>three</option></optgroup></select></form></body></html>
```
Expected parse errors: none
Rules applied: 2 (implied structure), 5 (each option start tag closes the open option; optgroup start tags close open option and optgroup), 6 (the end tags optgroup and select truncate the stack above their nearest matching open element), 9 (option with a single text child serializes inline as option then text then close-option).

### textarea-rcdata-entities
Input (HTML):
```html
<!DOCTYPE html><html><head><title>Area</title></head><body><form><textarea name="t" rows="2">a &amp; b &lt;c&gt;</TEXTAREA><input name="q" value="x&amp;y"></form></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag title
Character "Area"
EndTag title
EndTag head
StartTag body
StartTag form
StartTag textarea name=t rows=2
Character "a & b <c>"
EndTag textarea
StartTag input name=q value=x&y
EndTag form
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Area"
    body
      form
        textarea name=t rows=2
          "a & b <c>"
        input name=q value=x&y
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Area</title></head><body><form><textarea name="t" rows="2">a &amp; b &lt;c&gt;</textarea><input name="q" value="x&amp;y"></form></body></html>
```
Expected parse errors: none
Rules applied: 4 (textarea is RCDATA: character references decode, and the content ends at `</TEXTAREA>` because end-tag matching is case-insensitive), 7 (the end tag name is lowercased in the token), 9 (text escapes ampersand, less-than and greater-than; attribute values escape ampersand and double-quote; the listed serialization reparses to the same text and value, so it is the fixed point).

### form-formatting-crossing
Input (HTML):
```html
<!DOCTYPE html><html><head><title>Cross</title></head><body><form><label><b>bold<i>both</b>after</i></label><input type="checkbox" checked="checked"><button type="submit" />Send</button></form></body></html>
```
Expected token stream summary:
Doctype html
StartTag html
StartTag head
StartTag title
Character "Cross"
EndTag title
EndTag head
StartTag body
StartTag form
StartTag label
StartTag b
Character "bold"
StartTag i
Character "both"
EndTag b
Character "after"
EndTag i
EndTag label
StartTag input type=checkbox checked=checked
StartTag button type=submit
Character "Send"
EndTag button
EndTag form
EndTag body
EndTag html
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
      title
        "Cross"
    body
      form
        label
          b
            "bold"
            i
              "both"
          i
            "after"
        input type=checkbox checked=checked
        button type=submit
          "Send"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head><title>Cross</title></head><body><form><label><b>bold<i>both</i></b><i>after</i></label><input type="checkbox" checked="checked"><button type="submit">Send</button></form></body></html>
```
Expected parse errors: 2 errors: adoption-agency misnesting for the crossing end tag `</b>`; self-closing slash on non-void element button (parsed as a plain start tag)
Rules applied: 6 (the `</b>` end tag runs the adoption agency algorithm: the stack is truncated through `b`, closing `i` first, and the still-active `i` is reconstructed around "after" under `label`; the later `</i>` closes that reconstruction instead of being dropped), 8 (a self-closing slash on button is an error and the tag is processed as a plain start tag), 3 (void input never takes children), 9 (reparsing the serialization yields the identical tree and string).

Status: Design complete
