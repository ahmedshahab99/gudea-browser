# c109 — SVG / MathML tree shape

Scenario kind: foreign-tree

The `foreign-tree` mode parses the input with the real `gudea_html::parse` and
walks the DOM, reporting `<depth>:<stored tag>:<namespace>` for every element
(namespace `html`/`svg`/`mathml`, from `Document::namespace`). The stored tag
is the case-adjusted DOM tag name, so SVG/MathML adjustment (e.g.
`foreignObject`, `linearGradient`, `feGaussianBlur`) is observable directly.

## Foreign-content insertion modes

The rows below pin integration points (`foreignObject`,
`annotation-xml encoding=text/html`), breakout recovery (an HTML tag inside
foreign content pops back to the body), and SVG tag-name adjustment.

### SVG integration point and breakout

Status: verified — real `gudea_html::parse` + `Document::namespace` oracle

Result table:

```
foreignObject is an HTML integration point :: foreign-tree :: <svg><foreignObject><div id='x'>hi</div></foreignObject></svg> :: 1:html:html;2:head:html;2:body:html;3:svg:svg;4:foreignObject:svg;5:div:html
HTML breakout tag pops out of foreign content :: foreign-tree :: <svg><g><div>x</div></svg> :: 1:html:html;2:head:html;2:body:html;3:svg:svg;4:g:svg;3:div:html
breakout preserves earlier SVG siblings :: foreign-tree :: <svg><circle/><span>x</span></svg> :: 1:html:html;2:head:html;2:body:html;3:svg:svg;4:circle:svg;3:span:html
SVG tag names are case-adjusted :: foreign-tree :: <svg><linearGradient><feGaussianBlur/></linearGradient></svg> :: 1:html:html;2:head:html;2:body:html;3:svg:svg;4:linearGradient:svg;5:feGaussianBlur:svg
```

## MathML text integration points

`mi`/`mo` stay in the MathML namespace (text integration points only accept
character tokens), while `annotation-xml` with an HTML encoding switches its
children back to HTML.

### MathML `<mi>` / `<mo>` character tokens

Status: verified — real `gudea_html::parse` + `Document::namespace` oracle

Result table:

```
MathML token elements stay in the MathML namespace :: foreign-tree :: <math><mi>x</mi><mo>+</mo></math> :: 1:html:html;2:head:html;2:body:html;3:math:mathml;4:mi:mathml;4:mo:mathml
annotation-xml text/html is an HTML integration point :: foreign-tree :: <math><annotation-xml encoding='text/html'><div>x</div></annotation-xml></math> :: 1:html:html;2:head:html;2:body:html;3:math:mathml;4:annotation-xml:mathml;5:div:html
```
