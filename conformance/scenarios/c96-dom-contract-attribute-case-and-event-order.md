# C96 — DOM contract: attribute mutation and event dispatch order

Scenario kind: dom-contract

Oracle: `Document::set_attribute` in `gudea-dom` and `Runtime::dispatch_event`
in `gudea-webapi` (which uses the real `gudea-dom` event registry). The event
fixture is built with the real arena DOM API (`html > head, body > div#outer >
p#note`); the script registers real JS listeners and the host dispatches one
`ping` event. Console output is the observable listener order. A wrong expected
value is a hard failure.

Table notation:

* `dom-attr-set`: `name :: dom-attr-set :: html=...|attr=<set-name>|value=<v>|target=<id>|query=<name> :: value=<v|->;count=<n>;attrs=<stored list>`.
* `dom-event`: `name :: dom-event :: <script> ~ <target-id> ~ <bubbles> :: count=<listeners>;console=<lines joined with +, - when empty>`.

| Section | Property |
|---|---|
| attribute-mutation | setting under a different case replaces, never duplicates |
| event-order | target listeners precede ancestors; non-bubbling skips ancestors; registration order within a node |

### attribute-mutation
Expected result table:
```text
# name :: mode :: input :: expected
replace-different-case :: dom-attr-set :: html=<!DOCTYPE html><input id="t" class="a">|attr=CLASS|value=b|target=t|query=class :: value=b;count=2;attrs=id=t,class=b
replace-same-case :: dom-attr-set :: html=<!DOCTYPE html><input id="t" class="a">|attr=class|value=b|target=t|query=CLASS :: value=b;count=2;attrs=id=t,class=b
add-new-lowercase :: dom-attr-set :: html=<!DOCTYPE html><input id="t">|attr=type|value=text|target=t|query=TYPE :: value=text;count=2;attrs=id=t,type=text
```
Oracle: `set_attribute` is ASCII case-insensitive: a second spelling of an
existing name updates its value in place, so the attribute count stays stable;
a genuinely new lowercase name is appended and is readable under any case.
Status: Design complete — machine verified against gudea-dom

### event-order
Expected result table:
```text
# name :: mode :: input :: expected
target-only :: dom-event :: document.getElementById('note').addEventListener('ping', function(){ console.log('note1'); }); ~ note ~ false :: count=1;console=note1
bubble-reaches-ancestor :: dom-event :: document.getElementById('note').addEventListener('ping', function(){ console.log('note'); }); document.getElementById('outer').addEventListener('ping', function(){ console.log('outer'); }); ~ note ~ true :: count=2;console=note+outer
nonbubbling-skips-ancestor :: dom-event :: document.getElementById('note').addEventListener('ping', function(){ console.log('note'); }); document.getElementById('outer').addEventListener('ping', function(){ console.log('outer'); }); ~ note ~ false :: count=1;console=note
registration-order :: dom-event :: var n = document.getElementById('note'); n.addEventListener('ping', function(){ console.log('first'); }); n.addEventListener('ping', function(){ console.log('second'); }); ~ note ~ false :: count=2;console=first+second
path-beats-registration :: dom-event :: document.getElementById('outer').addEventListener('ping', function(){ console.log('outer'); }); document.getElementById('note').addEventListener('ping', function(){ console.log('note'); }); ~ note ~ true :: count=2;console=note+outer
ancestor-target :: dom-event :: document.getElementById('outer').addEventListener('ping', function(){ console.log('outer'); }); ~ outer ~ true :: count=1;console=outer
```
Oracle: DOM dispatch runs the capture phase, then all target listeners in
registration order, then the bubble phase for a bubbling event. The event path
(`note` before `outer`) takes precedence over the order in which listeners were
registered on different nodes; a non-bubbling event never visits ancestors.
Status: Design complete — machine verified against gudea-webapi + gudea-dom
