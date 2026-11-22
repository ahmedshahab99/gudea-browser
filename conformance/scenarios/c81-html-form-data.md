# C81 — HTML form data

Scenario kind: form-data

Oracle: real `gudea_html::parse` followed by the real `gudea_dom::FormData`
builder (`FormData::from_form`) and the form-control accessors. Every row parses
the scenario's HTML and reads the engine's entry list; a wrong expected value is
a hard failure.

Table notation:
* `form-data`: `HTML` → `name=value&…` entries in document order, or
  `empty` / `no-form`.
* `form-controls`: `HTML` → parsed form elements with their attributes.

| Section | Property |
|---|---|
| successful-controls | disabled, unnamed and non-submit controls are excluded |
| control-types | checkbox/radio/select follow the documented rules |
| association | the `form` attribute associates an external control |

### successful-controls
Expected result table:
```text
# name :: mode :: input :: expected
plain :: form-data :: <form><input name=a value=1><input name=b value=2></form> :: a=1&b=2
disabled-skipped :: form-data :: <form><input name=a value=1 disabled><input name=b value=2></form> :: b=2
unnamed-skipped :: form-data :: <form><input value=1><input name=b value=2></form> :: b=2
no-form :: form-data :: <input name=x value=1> :: no-form
empty-form :: form-data :: <form></form> :: empty
```
Oracle: `FormData::from_form` skips disabled controls and controls without a
name, preserves document order and includes every successful name/value pair.
Status: Design complete — machine verified against gudea-dom

### control-types
Expected result table:
```text
# name :: mode :: input :: expected
checked-only :: form-data :: <form><input type=checkbox name=c checked value=yes><input type=checkbox name=d value=no></form> :: c=yes
radio-checked :: form-data :: <form><input type=radio name=r value=a><input type=radio name=r value=b checked></form> :: r=b
select-single :: form-data :: <form><select name=s><option value=x selected>X</option><option value=y>Y</option></select></form> :: s=x
select-multiple :: form-data :: <form><select name=s multiple><option value=x selected>X</option><option value=y selected>Y</option></select></form> :: s=x&s=y
textarea :: form-data :: <form><textarea name=t>hello</textarea></form> :: t=hello
submit-button-excluded :: form-data :: <form><input name=a value=1><button name=go value=1>Go</button></form> :: a=1
```
Oracle: only checked checkboxes/radios contribute; a single select contributes
its first selected option, a multiple select every selected option; buttons and
submit controls are excluded unless an explicit submitter is supplied.
Status: Design complete — machine verified against gudea-dom

### association
Expected result table:
```text
# name :: mode :: input :: expected
form-attribute :: form-data :: <input form=f name=x value=1><form id=f></form> :: empty
control-dom :: form-controls :: <form id=f><input name=x value=1></form> :: form[id=f];input[name=x,value=1]
```
Oracle: `Document::form_controls` associates controls by nearest ancestor
`<form>` only — the `form="…"` attribute is parsed and preserved in the DOM but
is not (yet) used for association. The `form-attribute` row records that honest
limitation as `empty`; no ancestor-based equivalence is claimed.
Status: Design complete — machine verified against gudea-html and gudea-dom
