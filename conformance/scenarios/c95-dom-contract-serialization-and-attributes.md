# C95 — DOM contract: serialization escaping and attribute case

Scenario kind: dom-contract

Oracle: the real `gudea-html` → `gudea-dom` pipeline. `dom-serialize` runs
`gudea_html::parse` and `Document::serialize` (the same verifier the legacy
corpus uses); `dom-attr` parses real HTML and queries `Document::attribute` on
the element carrying `id=<target>`. Every row calls that real engine path and a
wrong expected value is a hard failure. Expectations follow the WHATWG HTML
fragment-serialization rules (`&`, `<`, `>` and NBSP escaped in text; only `&`,
`"` and NBSP escaped in attribute values) and DOM's case-insensitive attribute
names in HTML documents.

Table notation (fields are `::`-separated by the harness):

* `dom-serialize`: `name :: dom-serialize :: HTML :: canonical serialization`.
* `dom-attr`: `name :: dom-attr :: html=...|attr=<name>|target=<id> ::
  value=<v|->;count=<n>;attrs=<name=value,...|->`, where `attrs` is the stored
  attribute list in document order.

| Section | Property |
|---|---|
| escaping | text vs attribute escaping, RAWTEXT verbatim emission, comments |
| attribute-names | parser lowercases names; lookup is ASCII case-insensitive |

### escaping
Expected result table:
```text
# name :: mode :: input :: expected
text-escaping :: dom-serialize :: <!DOCTYPE html><p>1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p> :: <!DOCTYPE html><html><head></head><body><p>1 &lt; 2 &amp; 3 &gt; 4&nbsp;</p></body></html>
attribute-escaping :: dom-serialize :: <!DOCTYPE html><p title="&quot;&amp;&nbsp;&lt;&gt;">x</p> :: <!DOCTYPE html><html><head></head><body><p title="&quot;&amp;&nbsp;<>">x</p></body></html>
rawtext-verbatim :: dom-serialize :: <!DOCTYPE html><body><script>a<b && c>d</script></body> :: <!DOCTYPE html><html><head></head><body><script>a<b && c>d</script></body></html>
comment-not-escaped :: dom-serialize :: <!DOCTYPE html><!--a & b--><p>x &amp; y</p> :: <!DOCTYPE html><!--a & b--><html><head></head><body><p>x &amp; y</p></body></html>
```
Oracle: the tree builder decodes references into text/attribute values; the
serializer re-escapes text (`&` → `&amp;`, `<` → `&lt;`, `>` → `&gt;`, NBSP →
`&nbsp;`) and attributes (`&` → `&amp;`, `"` → `&quot;`, NBSP → `&nbsp;`), while
RAWTEXT (`script`) is emitted verbatim and comment data is never escaped.
Implied `html`/empty `head`/`body` wrappers are made explicit.
Status: Design complete — machine verified against gudea-html + gudea-dom

### attribute-names
Expected result table:
```text
# name :: mode :: input :: expected
lowercase-query :: dom-attr :: html=<!DOCTYPE html><input CLASS="X" ID="t" DATA-Z="1">|attr=class|target=t :: value=X;count=3;attrs=class=X,id=t,data-z=1
uppercase-query :: dom-attr :: html=<!DOCTYPE html><input CLASS="X" ID="t" DATA-Z="1">|attr=CLASS|target=t :: value=X;count=3;attrs=class=X,id=t,data-z=1
mixedcase-query :: dom-attr :: html=<!DOCTYPE html><input CLASS="X" ID="t" DATA-Z="1">|attr=DaTa-Z|target=t :: value=1;count=3;attrs=class=X,id=t,data-z=1
missing-query :: dom-attr :: html=<!DOCTYPE html><input CLASS="X" ID="t" DATA-Z="1">|attr=absent|target=t :: value=-;count=3;attrs=class=X,id=t,data-z=1
value-case-preserved :: dom-attr :: html=<!DOCTYPE html><input ID="t" CLASS="MiXeD">|attr=class|target=t :: value=MiXeD;count=2;attrs=id=t,class=MiXeD
```
Oracle: the tokenizer ASCII-lowercases attribute **names** (`CLASS` → `class`,
`DATA-Z` → `data-z`), never attribute **values** (`X`/`MiXeD` stay unchanged),
and `Document::attribute` matches names case-insensitively.
Status: Design complete — machine verified against gudea-html + gudea-dom
